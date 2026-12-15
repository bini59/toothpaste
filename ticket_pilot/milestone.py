"""An Asana task or GitHub issue tagged with milestone_tag, or a related Notion milestone page, collects its
subtasks on a branch per repo and ships to staging once, as one ticket.

  subtask (tagged asana_tag, parent tagged milestone_tag)
      worktree from origin/milestone/<parent gid>, PR base milestone/<parent gid> (open PRs on staging are retargeted)
      AI review approve (+ tp checks) -> tick() requests the merge itself -> process_approvals merges it into the
      milestone branch (no dashboard button)                                  stage: reviewed -> approving -> milestone
  milestone ticket, one per (parent, repo): gid ms:<parent gid>:<repo>, created together with the branch
      while subtasks are open: stage collecting; the feature base is merged into the branch (GitHub merges API) so
      it does not drift; a conflict there is left for the milestone PR's conflict flow
      every tagged subtask finished (merged into the milestone, or done / closed / skipped): the host checks the
      branch out in a worktree and opens milestone/<parent gid> -> staging. From here it is an ordinary ticket:
      AI review, rework / conflict agents in that worktree, the owner's staging approval, the weekday train
      live in production: complete() completes the milestone ticket, the subtasks merged into it and, once every
      repo of the milestone is live, the parent

Milestones apply in every repo that merges approved PRs into a staging branch: feature-base repos (train repos,
pr_into_staging repos) and staging-mode repos with a via branch (staging -> main -> production via the 배포 page).
"""
from __future__ import annotations

import json

from . import asana_write
from . import notifications as N
from . import notion_stages, notion_tickets, wake
from . import runner as R
from .briefs import slug, write_brief
from .domain import RunOrigin, WorkspaceStatus
from .effects import Effects, use_effects
from .milestone_state import (  # noqa: F401
    FINISHED,
    LANDED_PRS,
    PREFIX,
    _MERGED_SUBTASKS,
    _ahead,
    _gh,
    _github,
    all_repos_live,
    awaiting_next_round,
    base_for,
    branch,
    carrying_pr,
    check_retarget,
    commits,
    detail,
    ensure,
    github_milestone,
    has_tag,
    in_milestone,
    is_ms,
    landed_parents,
    last_pr,
    merged_since,
    ms_gid,
    notion_milestone,
    on_milestone_branch,
    parse,
    ready,
    refresh_parent,
    short,
    stage,
    staging_config_error,
    staging_of,
    subtasks,
    supported,
    tag,
    ticket_detail,
    unfinished,
    unshipped,
)
from .proc import run
from .pr_tracking import latest_run, refresh_prs, run_pr
from .release_ops import approval_target
from .runtime import ROOT
from .staging import chosen_repo, restage
from .storage.db import db
from .storage.records import event, meta_get, meta_set, now
from .worktrees import insert_run


class OtherSubtasksInProgress(RuntimeError):
    """Raised when Notion has unfinished subtasks for other assignees (or untracked by tp)."""

    def __init__(self, items: list[dict[str, object]], message: str):
        super().__init__(message)
        self.items = list(items)
        self.count = len(self.items)


def mark_done(parent_gid: str, cancel: bool = False, *, force: bool = False) -> None:
    """Dashboard 마일스톤 작업 완료 (or its 취소): only records it; tick opens the milestone PRs. Refused while a
    subtask is still in progress, and cleared by tick as soon as one comes in again (reset_done)."""
    con = db()
    rows = con.execute("SELECT * FROM tickets WHERE gid LIKE 'ms:%' AND parent_gid=? AND completed=0 AND assigned=1", (parent_gid,)).fetchall()
    if not rows:
        raise SystemExit("진행할 마일스톤 티켓이 없어요 (아직 투입된 하위작업이 없거나 이미 배포됐어요)")
    busy = unfinished(con, parent_gid)
    if busy and not cancel:
        raise SystemExit(f"하위작업 {len(busy)}개가 아직 진행 중이에요: " + ", ".join(s["key"] for s in busy[:3]))
    if not cancel and not force and parent_gid.startswith("notion:"):
        other = notion_tickets.external_unfinished_milestone_subtasks(con, parent_gid)
        if other["count"] > 0:
            raise OtherSubtasksInProgress(other["items"], other["warning"])
    con.execute("UPDATE tickets SET ms_done_at=? WHERE gid LIKE 'ms:%' AND parent_gid=? AND completed=0 AND assigned=1",
                (None if cancel else now(), parent_gid))
    if not cancel:
        N.read_ms_ready(con, parent_gid)
    name = rows[0]["parent_name"] or parent_gid
    note = "완료 (타 담당자 작업 확인 후 진행)" if force and not cancel else ("완료 취소" if cancel else "완료")
    event(con, "milestone", f"{name}: 마일스톤 작업 {note} (dashboard)", rows[0]["gid"])
    restage(con)
    con.commit()
    if not cancel:
        wake.notify(("release", "review"), reason="milestone:done", con=con)


def reset_done(con, log=print) -> int:
    """Safety net: a subtask in progress again (new, reopened, sent back) undoes 마일스톤 작업 완료, so the milestone
    waits in 대기 for the owner's next press instead of shipping without it."""
    n = 0
    for p in con.execute("SELECT parent_gid, parent_name, min(gid) gid FROM tickets WHERE gid LIKE 'ms:%' AND completed=0 "
                         "AND assigned=1 AND ms_done_at IS NOT NULL GROUP BY parent_gid").fetchall():
        busy = unfinished(con, p["parent_gid"])
        if not busy:
            continue
        con.execute("UPDATE tickets SET ms_done_at=NULL WHERE gid LIKE 'ms:%' AND parent_gid=?", (p["parent_gid"],))
        event(con, "milestone", f"{p['parent_name'] or p['parent_gid']}: 하위작업이 다시 진행 중이라 마일스톤 작업 완료를 "
                                f"취소했어요 ({', '.join(s['key'] for s in busy[:3])})", p["gid"])
        log(f"milestone {p['parent_gid']}: done mark cleared")
        n += 1
    return n


def notify_ready(con) -> int:
    """수신함 alert (TP-105), once per milestone: every subtask is in and the owner has not pressed 마일스톤 작업 완료.
    meta ms_notified = parents already alerted; a subtask in progress again (reset_done's condition) or a round that
    went live takes the parent out, so the next time it is ready alerts again."""
    notified = set(meta_get(con, "ms_notified", []))
    n = 0
    for p in con.execute("""SELECT parent_gid, max(parent_name) name, min(gid) gid,
                                   max(completed=0 AND assigned=1 AND skip=0) open,
                                   max(completed=0 AND assigned=1 AND skip=0 AND ms_done_at IS NULL) waiting
                            FROM tickets WHERE gid LIKE 'ms:%' GROUP BY parent_gid""").fetchall():
        pg = p["parent_gid"]
        if not p["open"] or unfinished(con, pg):
            if pg in notified:
                N.read_ms_ready(con, pg)
                notified.discard(pg)
        elif p["waiting"] and pg not in notified and ready(con, pg):
            N.add(con, "ms_ready", f"{p['name'] or pg}: 마일스톤 작업 완료 처리 필요",
                  f"하위작업 {len(subtasks(con, pg))}개가 모두 끝났어요. 마일스톤 페이지에서 마일스톤 작업 완료를 눌러 주세요.",
                  N.milestone_href(pg), p["gid"], priority="action")
            notified.add(pg)
            n += 1
    meta_set(con, "ms_notified", sorted(notified))
    return n


def _repo_has_work(con, parent, repo, gid):
    # An existing PR follows its actual branch until it is retargeted, closed or verified live.
    if con.execute("""SELECT 1 FROM prs WHERE repo=? AND (ticket_gid=? OR (ticket_gid NOT LIKE 'ms:%' AND base=?))
                      AND (state='OPEN' OR (state='MERGED' AND prod_at IS NULL AND release_id IS NULL)) LIMIT 1""",
                   (repo, gid, branch(parent))).fetchone():
        return True
    for t in unfinished(con, parent):
        run = latest_run(con, t["gid"])
        owner = run if run and run["state"] != "abandoned" else chosen_repo(con, t)
        if owner and owner["repo"] == repo:
            return True
    return False


def reopen(con, log=print) -> int:
    """Reopen milestones with new work. A Notion relation can also move all work out of a repo."""
    n = 0
    for t in con.execute("""SELECT * FROM tickets WHERE gid LIKE 'ms:%' AND assigned=1
                            AND (completed=1 OR gid LIKE 'ms:notion:%' OR gid LIKE 'ms:gh:%')""").fetchall():
        if t["gid"].startswith(("ms:notion:", "ms:gh:")):
            parent, repo = parse(t["gid"])
            needed = _repo_has_work(con, parent, repo, t["gid"])
            if needed == (not t["completed"]):
                continue
            if not needed:
                con.execute("UPDATE tickets SET completed=1,ms_done_at=NULL WHERE gid=?", (t["gid"],))
                event(con, "milestone", f"{t['key']}: {repo}에 남은 하위 작업이나 배포할 PR이 없어요", t["gid"])
                # Another repo may have gone live before this last, empty repo dropped out.
                if all_repos_live(con, parent) and con.execute("""SELECT 1 FROM prs p JOIN tickets ms ON ms.gid=p.ticket_gid
                        WHERE ms.gid LIKE 'ms:%' AND ms.parent_gid=? AND p.state='MERGED'
                        AND (p.prod_at IS NOT NULL OR p.release_id IS NOT NULL) LIMIT 1""", (parent,)).fetchone():
                    if parent.startswith("gh:"):
                        con.commit()
                        _close_github_family(con, parent, {})
                    else:
                        notion_stages.enqueue(con, t, notion_stages.MILESTONE_DONE)
                continue
        else:
            pr = last_pr(con, t["gid"])
            if pr and pr["state"] == "MERGED":
                more = unfinished(con, t["parent_gid"]) or merged_since(con, t["gid"], pr["merged_at"])
            else:  # completed without a PR (nothing to ship): only a subtask in progress brings it back
                more = not pr and unfinished(con, t["parent_gid"])
            if not more:
                continue
        con.execute("UPDATE tickets SET completed=0, ms_done_at=NULL WHERE gid=?", (t["gid"],))
        event(con, "milestone", f"{t['key']}: new subtasks after the last milestone PR; collecting the next round",
              t["gid"])
        log(f"milestone {t['key']}: next round")
        n += 1
    return n


# ---------------------------------------------------------------- tick (host, before process_approvals)

def tick(log=print, *, effects: Effects | None = None) -> dict:
    with use_effects(effects):
        return _tick_impl(log=log)


def _tick_impl(log=print) -> dict:
    con = db()
    for parent in meta_get(con, "github_milestone_close_retries", {}):
        for err in _close_github_family(con, parent, {}):
            log(f"milestone {parent}: {err}")
    res = {"auto_merge": request_merges(con, log), "reopened": reopen(con, log), "reset": reset_done(con, log),
           "synced": 0, "opened": 0}
    restage(con)
    res["notified"] = notify_ready(con)
    con.commit()
    for t in con.execute("SELECT * FROM tickets WHERE gid LIKE 'ms:%' AND completed=0 "
                         "AND stage IN ('collecting', 'ms_hold')").fetchall():
        try:
            if t["ms_done_at"] and ready(con, t["parent_gid"]):
                res["opened"] += open_pr(con, t, log)
            else:
                res["synced"] += sync_base(con, t, log)
        except Exception as e:  # noqa: BLE001  (GitHub trouble: the next tick retries)
            con.rollback()
            event(con, "error", f"{t['key']}: milestone: {str(e)[:300]}", t["gid"])
        con.commit()
    restage(con)
    con.commit()
    return res


def request_merges(con, log=print) -> int:
    """Since 2026-10-30, subtask PRs merge into their milestone branch once the AI review approves (no button).
    Once per head: a failed merge (approve_error) waits for a new commit or the owner's own approval."""
    n = 0
    for t in con.execute("SELECT * FROM tickets WHERE in_milestone=1 AND stage='reviewed' "
                         "AND approve_requested_at IS NULL").fetchall():
        pr, err = approval_target(con, t)
        if err or not (pr["base"] or "").startswith(PREFIX) or t["auto_approved_sha"] == pr["head_sha"]:
            continue
        con.execute("UPDATE tickets SET approve_requested_at=?, approve_error=NULL, auto_approved_sha=? WHERE gid=?",
                    (now(), pr["head_sha"], t["gid"]))
        event(con, "approve", f"{t['key']}: AI approved, merging PR #{pr['number']} into {pr['base']} (milestone)",
              t["gid"])
        log(f"milestone {t['key']}: auto-merge PR #{pr['number']} into {pr['base']}")
        n += 1
    con.commit()
    return n


def sync_base(con, t, log=print) -> int:
    """Merge the feature base into the milestone branch while subtasks still work on it (GitHub merges API).
    Returns 1 when it merged. A conflict is logged once per base head and left for the milestone PR."""
    parent, repo = parse(t["gid"])
    gh, fb, b = _github(con, repo), staging_of(repo, notion=parent.startswith("notion:")), branch(parent)
    if not (gh and fb) or not _ahead(gh, b, fb):
        return 0
    p = _gh(["api", "-X", "POST", f"repos/{gh}/merges", "-f", f"base={b}", "-f", f"head={fb}",
             "-f", f"commit_message=Merge {fb} into {b} (ticket-pilot milestone sync)"], check=False)
    if p.returncode:
        head = _gh(["api", f"repos/{gh}/commits/{fb}", "--jq", ".sha"]).stdout.strip()[:7]
        msg = f"{t['key']}: {fb} {head} conflicts with {b}"
        if not con.execute("SELECT 1 FROM events WHERE kind='milestone' AND ticket_gid=? AND message LIKE ?",
                           (t["gid"], msg + "%")).fetchone():
            event(con, "milestone", msg + "; the milestone PR's conflict flow resolves it once the subtasks are done",
                  t["gid"])
        return 0
    event(con, "milestone", f"{t['key']}: merged {fb} into {b}", t["gid"])
    log(f"milestone {t['key']}: merged {fb} into {b}")
    return 1


def merged_subtasks(con, t) -> list:
    parent, repo = parse(t["gid"])
    return con.execute("SELECT s.key, s.name, p.number, p.url" + _MERGED_SUBTASKS + "ORDER BY p.merged_at",
                       {"parent": parent, "repo": repo, "base": branch(parent)}).fetchall()


def _brief(t, b: str, fb: str, subs: str) -> str:
    return (f"# {t['key']}: {t['parent_name']} (milestone)\n\n"
            f"Milestone {t['parent_name']} ({t['url'] or t['parent_gid']}) in "
            f"{t['repo_override']}. Each subtask below was reviewed on its own PR and merged into `{b}`; this PR ships "
            f"them to `{fb}` together. Review it as an integration: do the subtasks work together, and did merging "
            f"them (or `{fb}`) break anything.\n"
            f"The PR head is `{b}` (this worktree); commit fixes there with the subject prefix [{t['key']}].\n\n"
            f"## Subtasks\n{subs}\n")


def open_pr(con, t, log=print) -> int:
    """Every subtask is finished: check the milestone branch out in a worktree, open its PR into the feature base and
    give the milestone ticket a run (in review). A branch with nothing to ship completes the ticket."""
    parent, repo = parse(t["gid"])
    r0 = latest_run(con, t["gid"])
    r0 = r0 if r0 and r0["state"] != "abandoned" else None
    p0 = run_pr(con, r0["id"]) if r0 else None
    if p0 and p0["state"] == "OPEN":
        return 0  # the milestone PR is already open (its head moves with each subtask merge)
    rp = con.execute("SELECT * FROM repos WHERE name=?", (repo,)).fetchone()
    fb, b = staging_of(repo, notion=parent.startswith("notion:")), branch(parent)
    if not (rp and rp["github"] and rp["path"] and fb):
        return 0
    gh = rp["github"]
    if not _ahead(gh, fb, b):
        con.execute("UPDATE tickets SET completed=1 WHERE gid=?", (t["gid"],))
        event(con, "milestone", f"{t['key']}: {b} has nothing {fb} lacks; nothing to ship", t["gid"])
        return 0
    name = slug(t["key"])
    subs = "\n".join(f"- [{s['key']}] {s['name']} (#{s['number']} {s['url']})" for s in merged_subtasks(con, t)) or "(none)"
    write_brief(ROOT, t["gid"], _brief(t, b, fb, subs))
    path = R.root() / repo / name
    if path.is_dir():  # next round, or a retry: the worktree of an earlier milestone PR is still there
        run(["git", "-C", str(path), "pull", "-q", "--ff-only"], timeout=180, check=False)
        wt = {"id": str(path), "path": str(path), "repo": repo, "displayName": name, "branch": b}
    else:
        wt = R.checkout(repo, rp["path"], name, b)
    if not json.loads(_gh(["pr", "list", "--repo", gh, "--head", b, "--base", fb, "--state", "open",
                           "--json", "url"]).stdout or "[]"):
        body = (f"Milestone {t['parent_name']} ({t['url'] or ''}) for {repo}, opened by ticket-pilot once every "
                f"subtask was merged into `{b}`.\n\n## Subtasks\n{subs}\n\nTickets: {t['key']}\n")
        _gh(["pr", "create", "--repo", gh, "--base", fb, "--head", b, "--title",
             f"[{t['key']}] {t['parent_name'] or t['key']}"[:200], "--body", body], timeout=180)
    if not (r0 and not p0):  # a run without a PR row (refresh failed last time) is reused
        insert_run(con, t, {"repo": repo}, wt | {"workspaceStatus": WorkspaceStatus.IN_REVIEW,
                                                "comment": f"milestone PR {b} -> {fb}"}, None, RunOrigin.MILESTONE)
        con.commit()
    r = con.execute("SELECT r.*, rp.github FROM runs r LEFT JOIN repos rp ON rp.name=r.repo WHERE r.ticket_gid=? "
                    "ORDER BY r.id DESC LIMIT 1", (t["gid"],)).fetchone()
    refresh_prs(con, r, b)
    event(con, "milestone", f"{t['key']}: every subtask is in {b}; PR {b} -> {fb} opened for review", t["gid"])
    log(f"milestone {t['key']}: opened {b} -> {fb}")
    return 1


# ---------------------------------------------------------------- production

def _close_parent(con, parent):
    if not con.execute("SELECT 1 FROM tickets WHERE gid=? AND completed=1", (parent,)).fetchone():
        if err := complete_asana(con, parent):
            return err
        event(con, "release", f"milestone {parent}: every repo is live; parent completed", parent)
        con.commit()


def _close_github_family(con, parent, children):
    """Retry failed source writes for verified PRs. An empty pending child map retries the parent alone."""
    retries = meta_get(con, "github_milestone_close_retries", {})
    pending, errors = {}, []
    for gid, url in {**retries.get(parent, {}), **children}.items():
        closed = con.execute("SELECT 1 FROM tickets WHERE gid=? AND completed=1", (gid,)).fetchone()
        if not closed and (err := complete_asana(con, gid, pr_url=url)):
            pending[gid] = url
            errors.append(f"{gid}: {err}")
    ready = not errors and all_repos_live(con, parent)
    if ready and (err := _close_parent(con, parent)):
        errors.append(f"parent: {err}")
    # An undispatched child can leave the milestone before its repo ever gets an ms: ticket.
    if not ready or errors:
        if retries.get(parent) != pending:
            retries[parent] = pending
            meta_set(con, "github_milestone_close_retries", retries)
            con.commit()
    elif parent in retries:
        del retries[parent]
        meta_set(con, "github_milestone_close_retries", retries)
        con.commit()
    return errors


def complete(con, gid: str, *, pr_url: str | None = None) -> str | None:
    """The milestone PR is live in production: complete the milestone ticket, the subtasks merged into it, and the
    parent once every milestone ticket of it is complete. Returns errors or None."""
    parent, repo = parse(gid)
    b = branch(parent)
    # only the subtasks this milestone PR carried; later ones ship with the next round
    latest = last_pr(con, gid)
    pr = latest
    if pr_url is not None and (not latest or latest["url"] != pr_url):
        pr = con.execute("SELECT * FROM prs WHERE url=? AND ticket_gid=?", (pr_url, gid)).fetchone()
        if not pr:
            return f"마일스톤 PR을 찾을 수 없어요 ({pr_url})"
    cut = (pr["merged_at"] if pr and pr["merged_at"] else None) or "9999"
    if not pr or (pr["url"] == latest["url"] and not merged_since(con, gid, pr["merged_at"])):
        con.execute("UPDATE tickets SET completed=1 WHERE gid=?", (gid,))
    errs, github_children = [], {}
    shipped = con.execute("SELECT s.gid, s.key, s.completed, p.url" + _MERGED_SUBTASKS +
                          """AND (s.completed=0 OR ((s.gid LIKE 'notion:%' OR s.gid LIKE 'gh:%') AND p.prod_at IS NULL))
                             AND (p.merged_at IS NULL OR p.merged_at <= :cut) ORDER BY p.merged_at, p.number""",
                          {"parent": parent, "repo": repo, "base": b, "cut": cut}).fetchall()
    shipped_rows = list({row["gid"]: row for row in shipped}.values())
    for s in shipped_rows:
        con.execute("UPDATE prs SET prod_at=COALESCE(prod_at, ?), prod_note=COALESCE(prod_note, ?) "
                    "WHERE ticket_gid=? AND state='MERGED' AND repo=? AND base=? AND (merged_at IS NULL OR merged_at <= ?)",
                    (now(), f"마일스톤 {gid}로 배포", s["gid"], repo, b, cut))
    con.commit()
    for s in shipped_rows:
        if s["completed"]:
            continue
        if parent.startswith("gh:"):
            github_children[s["gid"]] = s["url"]
        elif err := complete_asana(con, s["gid"]):
            errs.append(f"{s['key']}: {err}")
    if parent.startswith("gh:"):
        errs.extend(_close_github_family(con, parent, github_children))
    elif all_repos_live(con, parent):
        if parent.startswith("notion:"):
            ticket = con.execute("SELECT * FROM tickets WHERE gid=?", (gid,)).fetchone()
            notion_stages.enqueue(con, ticket, notion_stages.MILESTONE_DONE)
            con.commit()
        elif err := _close_parent(con, parent):
            errs.append(f"parent: {err}")
    return "; ".join(errs) or None


def complete_asana(con, ticket_gid: str, *, pr_url: str | None = None) -> str | None:
    """Complete a milestone ticket (with subtasks/parent) or an ordinary Asana/GitHub/Notion ticket."""
    if is_ms(ticket_gid):
        return complete(con, ticket_gid, pr_url=pr_url)
    return asana_write.complete_ticket(con, ticket_gid, pr_url=pr_url)
