"""AI review queue, saved verdicts and retries in an existing ticket worktree."""
from __future__ import annotations

import base64
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import uuid
from pathlib import Path

from . import metrics_usage as MU
from . import milestone as M
from . import notifications as N
from . import notion, notion_tickets
from . import review_findings as RF
from . import runner as R
from . import wake
from .briefs import find_brief, render_agent_brief, slug, write_brief
from .storage.records import preserve_pending_reply
from .core import ROOT, db, event, gh_api, now, orca_json, project_map, run, settings
from .pr_tracking import latest_run, mirror_orca, run_pr


def review_overridden(t, pr) -> bool:
    """The owner approved this head despite an AI 'blocked'/'changes' verdict, with a reason (TP-99; that commit only)."""
    return bool("review_override" in t.keys() and t["review_override"] and t["review_override_sha"] == pr["head_sha"])


def review_queue(con=None) -> list[dict]:
    """PRs waiting for an AI review of their head. Repos with tp checks (checks.py) only enter once every check of
    the head passed (or tp could not run it: 'error'); a failed head goes back to the agent instead, unless the owner
    overrode its checks with a reason (check_override)."""
    from . import checks as K
    con = con or db()
    rows = con.execute("""
      SELECT p.*, t.key, t.name tname, t.url turl, t.check_override, t.check_override_sha,
             r.worktree_path, r.ws_status, r.branch, rp.path repo_path
      FROM prs p JOIN runs r ON r.id=p.run_id JOIN tickets t ON t.gid=p.ticket_gid LEFT JOIN repos rp ON rp.name=p.repo
      WHERE p.state='OPEN' AND r.ws_status IN ('in-review','completed') AND r.state != 'abandoned'
        -- a milestone PR whose subtasks are still coming in is reviewed once they are all in
        AND COALESCE(t.stage, '') NOT IN ('collecting', 'ms_hold')
        AND NOT EXISTS (SELECT 1 FROM reviews v WHERE v.pr_url=p.url AND v.head_sha=p.head_sha
                        -- a reworked review whose agent marked in-review again without pushing needs a new pass
                        AND NOT (v.rework_at IS NOT NULL
                                 AND v.id=(SELECT max(id) FROM reviews WHERE pr_url=p.url)))
    """).fetchall()
    repos = project_map()["repos"]
    out = []
    for p in rows:
        cs = K.check_state(con, p)
        over = K.overridden(con, p)
        if cs["state"] in ("pending", "fail") and not over:
            continue
        # rounds and the previous review count AI reviews only; a tp check failure is not a review of the code
        prev = con.execute("SELECT verdict, summary, head_sha, body FROM reviews WHERE pr_url=? AND source IS NULL "
                           "ORDER BY id DESC LIMIT 1", (p["url"],)).fetchone()
        rounds = con.execute("SELECT count(*) c FROM reviews WHERE pr_url=? AND source IS NULL", (p["url"],)).fetchone()["c"]
        brief = find_brief(ROOT, p["ticket_gid"], p["key"], p["turl"])
        out.append({
            "pr_url": p["url"], "github": p["github"], "number": p["number"], "title": p["title"],
            "head_sha": p["head_sha"], "ticket": p["key"], "ticket_title": p["tname"], "asana_url": p["turl"],
            "worktree_path": p["worktree_path"], "repo_path": p["repo_path"],
            "repo_instructions": (repos.get(p["repo"]) or {}).get("agent_instructions"),
            "brief_file": str(brief) if brief else None,
            "round": rounds + 1,  # 1 = first review; later rounds review the diff since previous_review.head_sha
            "previous_review": dict(prev) if prev else None,
            # tp's own results for this head ([] = the repo has no checks: run its tests yourself as before)
            "checks": [{k: c[k] for k in ("name", "status", "cmd", "log_path")} for c in cs["rows"]],
            # The owner's reason for ignoring the checks of this head (they did not pass); null otherwise
            "check_override": p["check_override"] if over else None,
        })
    return out


VERDICT_LABEL = {"approve": "Looks good", "changes": "Changes requested", "blocked": "Blocked"}
VERDICT_KO = {"approve": "승인", "changes": "수정 요청", "blocked": "막힘"}
SHOT_BRANCH = "ticket-pilot-screenshots"


def upload_shots(github: str, prefix: str, files: list[str]) -> list[tuple[str, str]]:
    """Commit images to an orphan branch (PR branch untouched) and return (name, url) for Markdown embeds."""
    if run(["gh", "api", f"repos/{github}/branches/{SHOT_BRANCH}"], check=False).returncode != 0:
        tree = gh_api("POST", f"repos/{github}/git/trees", {"tree": [{"path": "README.md", "mode": "100644", "type": "blob",
                      "content": "Screenshots attached to ticket-pilot AI reviews.\n"}]})
        commit = gh_api("POST", f"repos/{github}/git/commits",
                        {"message": "ticket-pilot screenshots [skip ci]", "tree": tree["sha"], "parents": []})
        gh_api("POST", f"repos/{github}/git/refs", {"ref": f"refs/heads/{SHOT_BRANCH}", "sha": commit["sha"]})
    out = []
    for f in files:
        path = f"{prefix}/{Path(f).name}"
        gh_api("PUT", f"repos/{github}/contents/{path}", {"message": f"screenshot {path} [skip ci]", "branch": SHOT_BRANCH,
               "content": base64.b64encode(Path(f).read_bytes()).decode()})
        out.append((Path(f).stem, f"https://github.com/{github}/blob/{SHOT_BRANCH}/{path}?raw=true"))
    return out


def screenshot(url: str, out: str, wait_ms: int = 3000, device: str | None = None, js: str | None = None,
               repo: str = "."):
    Path(out).parent.mkdir(parents=True, exist_ok=True)
    mods = Path(repo).resolve() / "node_modules"
    if (mods / "playwright").is_dir():
        p = subprocess.run(["node", str(Path(__file__).with_name("shot.cjs")), url, out, device or "Desktop Chrome HiDPI",
                            str(wait_ms), js or ""],
                           env={**os.environ, "NODE_PATH": str(mods)}, capture_output=True, text=True, timeout=180)
        if p.returncode:
            raise SystemExit(f"screenshot failed: {p.stderr.strip()[-800:]}")
        print(json.dumps({"saved": out}))
        return
    if device:
        raise SystemExit(f"--device needs Playwright installed in {mods} (pass --repo <worktree>)")
    if not shutil.which("orca"):
        raise SystemExit(f"no Playwright in {mods} (pass --repo <worktree with Playwright installed>)")
    # shortcut: Orca fallback is desktop-only and subject to CORS; install Playwright in the repo for more
    page = orca_json(["tab", "create", "--url", url])["browserPageId"]
    try:
        orca_json(["wait", "--page", page, "--timeout", str(wait_ms)])
        if js:  # e.g. scroll to the area under review
            orca_json(["eval", "--expression", js, "--page", page])
            orca_json(["wait", "--page", page, "--timeout", "1000"])
        data = orca_json(["screenshot", "--format", "png", "--page", page])["data"]
        Path(out).write_bytes(base64.b64decode(data))
    finally:
        orca_json(["tab", "close", "--page", page])
    print(json.dumps({"saved": out}))


def review_save(pr_url: str, sha: str, verdict: str, file: str, summary: str, post: bool = True, shots: list[str] = (),
                findings_file: str | None = None, *, manual=False, restage):
    if verdict not in VERDICT_LABEL:
        raise SystemExit("verdict must be approve|changes|blocked")
    if not re.fullmatch(r"[0-9a-f]{40}", sha or ""):  # a bad sha (e.g. "undefined") hides the approve button
        raise SystemExit(f"--sha must be the full 40-char head sha from review-queue, got {sha!r}")
    con = db()
    p = con.execute("SELECT p.*, t.key FROM prs p JOIN tickets t ON t.gid=p.ticket_gid WHERE p.url=?", (pr_url,)).fetchone()
    if not p:
        raise SystemExit(f"unknown PR {pr_url}; run `tp scan` first")
    raw_body = Path(file).read_text(encoding="utf-8").strip()
    body, raw_blocks = RF.extract_findings_blocks(raw_body)
    for f in shots:
        if not Path(f).is_file():
            raise SystemExit(f"screenshot not found: {f}")
    if findings_file is not None and not Path(findings_file).is_file():
        raise SystemExit(f"findings file not found: {findings_file}")
    is_auto_review = os.environ.get("TP_AGENT") == "auto-review"
    has_findings_input = (findings_file is not None) or bool(raw_blocks)
    if not manual and not has_findings_input:
        if is_auto_review:
            raise SystemExit(
                "missing ```findings block (or --findings file) in auto-review output: "
                "append a ```findings fenced JSON array at the end of the review markdown "
                "(use ```findings\n[]\n``` when there are no new findings, excluding pre-existing) "
                "and re-run `tp review-save`"
            )
        if RF.has_findings_section_items(body):
            raise SystemExit(
                "review markdown lists items under `## Findings` without a ```findings block (or --findings file): "
                "append a ```findings fenced JSON array at the end of the review markdown "
                "(or pass --findings <json>; use [] if only pre-existing) and re-run `tp review-save`"
            )
    if findings_file is not None:
        try:
            findings_text = Path(findings_file).read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError) as e:
            parsed_findings, warnings = [], [f"cannot read findings file {findings_file}: {e}"]
        else:
            parsed_findings, warnings = RF.parse_findings_payload(findings_text)
    else:
        parsed_findings, warnings = RF.parse_findings_blocks(raw_blocks)
    warn_msg = "; ".join(warnings) if warnings else None
    if warn_msg:
        print(f"warning: review findings parse issue: {warn_msg}", file=sys.stderr)
    comment_url = None
    if post:
        if shots:  # upload before posting so a failure leaves the PR unreviewed and the next run retries
            links = upload_shots(p["github"], f"pr-{p['number']}/{sha[:7]}-{int(time.time())}", list(shots))
            body += "\n\n## 스크린샷\n\n" + "\n\n".join(f"**{n}**\n\n![{n}]({u})" for n, u in links)
        text = (f"## AI review (ticket-pilot): {VERDICT_LABEL[verdict]}\n\n**Summary:** {summary}\n\n{body}\n\n---\n"
                f"<sub>Automated review for {p['key']} at `{sha[:7]}`. Not a merge approval; a human decides.</sub>\n")
        with tempfile.NamedTemporaryFile("w", suffix=".md", delete=False) as f:
            f.write(text)
        out = run(["gh", "pr", "comment", pr_url, "--body-file", f.name], timeout=120)
        comment_url = out.stdout.strip().splitlines()[-1] if out.stdout.strip() else None
    review_log = os.environ.get("TP_REVIEW_LOG") if os.environ.get("TP_AGENT") == "auto-review" else None
    ts = now()
    cur = con.execute("""INSERT INTO reviews(pr_url,ticket_gid,head_sha,verdict,summary,body,comment_url,posted,created_at,
                                           manual,agent_log) VALUES(?,?,?,?,?,?,?,?,?,?,?)""",
                      (pr_url, p["ticket_gid"], sha, verdict, summary, body, comment_url, int(bool(comment_url)), ts,
                       int(manual), review_log))
    saved_info = RF.save_findings(con, cur.lastrowid, parsed_findings, repo=p["repo"] or "", pr_url=pr_url,
                                  head_sha=sha, created_at=ts)
    event(con, "review", f"{p['key']} PR #{p['number']}: {verdict}", p["ticket_gid"])
    if manual and verdict == "changes":
        event(con, "manual_rework", f"{p['key']} PR #{p['number']}: 수정 요청", p["ticket_gid"])
    t = con.execute("SELECT * FROM tickets WHERE gid=?", (p["ticket_gid"],)).fetchone()
    if not (M.is_ms(t["gid"]) or M.in_milestone(t)):  # milestone work merges / waits on its own (TP-105)
        review_kind, review_priority = {
            "approve": ("review_approved", "action"),
            "changes": ("review_changes", "info"),
            "blocked": ("review_changes", "urgent"),
        }[verdict]
        N.add(con, review_kind, f"{p['key']} PR #{p['number']} AI 리뷰: {VERDICT_KO[verdict]}",
              summary, pr_url, t["gid"], priority=review_priority)
    restage(con)
    con.commit()
    wake_target = {"approve": "release", "changes": "dispatch", "blocked": "review"}[verdict]
    wake.notify((wake_target,), reason=f"review:{verdict}", con=con,
                ticket_gids=[p["ticket_gid"]], run_ids=[p["run_id"]])
    result = {"saved": True, "comment_url": comment_url, "findings_saved": saved_info["saved"]}
    if saved_info["skipped_duplicate"]:
        result["findings_skipped_duplicate"] = saved_info["skipped_duplicate"]
    if warn_msg:
        result["findings_warning"] = warn_msg
    print(json.dumps(result))


# ---------------------------------------------------------------- retries

def max_rework_rounds(repo: str | None = None) -> int:
    """Fix rounds the AI reviewer may send one PR back to the agent before the owner decides (0 = no cap).
    A repo's own review.max_rework_rounds (설정 page) overrides the global value."""
    own = ((project_map().get("repos") or {}).get(repo or "") or {}).get("review") or {}
    if own.get("max_rework_rounds") is not None:
        return int(own["max_rework_rounds"])
    return int((settings().get("review") or {}).get("max_rework_rounds", 3))


def rework_rounds(con, t, pr) -> int:
    """Fix rounds already sent back to the agent on this PR since the owner last answered a BLOCKED question."""
    since = con.execute("SELECT max(ts) m FROM events WHERE ticket_gid=? AND kind='unblock'", (t["gid"],)).fetchone()["m"]
    return con.execute("SELECT count(*) c FROM reviews WHERE pr_url=? AND rework_at IS NOT NULL AND rework_at > ?",
                       (pr["url"], since or "")).fetchone()["c"]


def escalate_rework(con, t, cap, dry_run=False, log=print) -> bool:
    """The review still wants changes after `cap` fix rounds: stop the agent/reviewer loop and ask the owner.

    An agent author and an agent reviewer can cycle forever, mostly re-finding old code. The workspace gets a
    BLOCKED comment, so the ticket shows as blocked; the owner's dashboard reply relaunches the agent (unblock())
    and restarts the count."""
    r = latest_run(con, t["gid"])
    pr = r and run_pr(con, r["id"])
    if not (r and pr and r["worktree_path"]) or rework_rounds(con, t, pr) < cap:
        return False
    rv = con.execute("SELECT * FROM reviews WHERE pr_url=? AND head_sha=? ORDER BY id DESC LIMIT 1",
                     (pr["url"], pr["head_sha"])).fetchone()
    if not rv:
        return False
    what = (f"{cap}번 고친 뒤에도 tp 검사 실패" if rv["source"] == "check" else f"AI 리뷰가 {cap}번 고친 뒤에도 수정 요청")
    q = (f"BLOCKED: {what} (PR #{pr['number']}). "
         f"계속 / 방향 변경 / 그만두기? 최근 {'검사' if rv['source'] == 'check' else '리뷰'}: {rv['summary'] or ''}")[:240]
    if dry_run:
        log(f"--- would ask the owner instead of rework round {cap + 1}: {q}")
        return False
    mirror_orca(r, "todo", q, unread=True)
    ts = now()
    # rework_at marks this review handled, so the reply relaunches only one agent (unblock), not a rework too
    con.execute("UPDATE reviews SET rework_at=? WHERE id=?", (ts, rv["id"]))
    con.execute("UPDATE runs SET ws_status='todo', ws_comment=?, updated_at=? WHERE id=?", (q, ts, r["id"]))
    block_id = N.blocked(con, t["gid"], q, pr["repo"])
    event(con, "rework_cap", f"{t['key']}: PR #{pr['number']} still needs changes after {cap} rounds -> asked the owner",
          t["gid"], block_id=block_id)
    con.commit()
    log(f"rework cap {t['key']}: asked the owner")
    return True


def build_rework_brief(t, run, pr, rv, round_no=1) -> str:
    tpl = (ROOT / "prompts" / "rework_brief.md").read_text()
    brief = find_brief(ROOT, t["gid"], t["key"], t["url"])
    sha7 = (pr["head_sha"] or "")[:7]
    vals = {
        "OPENING": (f"ticket-pilot's own repo checks (`tp check`, run by the host on head `{sha7}`) failed on your draft "
                    f"PR {pr['url']} (#{pr['number']})." if rv["source"] == "check" else
                    f"The ticket-pilot AI review of your draft PR {pr['url']} (#{pr['number']}, head `{sha7}`) "
                    "requested changes."),
        "KEY": t["key"], "TITLE": t["name"], "URL": t["url"], "PR_URL": pr["url"], "PR_NUMBER": pr["number"],
        "HEAD_SHA": (pr["head_sha"] or "")[:7], "BRANCH": run["branch"] or "", "SUMMARY": rv["summary"] or "",
        "REVIEW": (rv["body"] or "").strip(), "BRIEF_FILE": str(brief) if brief else "(not available)",
        "ROUND": round_no, "MAX_ROUNDS": max_rework_rounds(pr["repo"]) or "unlimited",
    }
    for k, v in vals.items():
        tpl = tpl.replace("{{" + k + "}}", str(v))
    return render_agent_brief(tpl, t)


def rework(con, t, dry_run=False, log=print) -> bool:
    """'changes' verdict -> relaunch the agent in the same worktree/branch with the review as its brief."""
    r = latest_run(con, t["gid"])
    pr = r and run_pr(con, r["id"])
    rv = pr and con.execute("SELECT * FROM reviews WHERE pr_url=? AND head_sha=? ORDER BY id DESC LIMIT 1",
                            (pr["url"], pr["head_sha"])).fetchone()
    if not (r and pr and rv and r["worktree_path"]):
        log(f"rework {t['key']}: missing run/PR/review, skipped")
        return False
    brief = build_rework_brief(t, r, pr, rv, rework_rounds(con, t, pr) + 1)
    if dry_run:
        log(f"--- would relaunch {st_agent()} in {r['worktree_path']}\n{brief}")
        return False
    write_brief(ROOT, t["gid"], brief, name=f"rework-{(pr['head_sha'] or '')[:7]}")
    why = "tp checks failed" if rv["source"] == "check" else "AI review requested changes"
    comment = f"rework: {why} on PR #{pr['number']}"[:120]
    try:
        handle = relaunch(con, r, brief, f"{slug(t['key'])}-rework", ticket=t)
    except Exception as e:  # noqa: BLE001
        event(con, "error", f"{t['key']}: rework launch failed: {e}", t["gid"])
        con.commit()
        log(f"ERROR rework {t['key']}: {e}")
        return False
    ts = now()
    con.execute("UPDATE reviews SET rework_at=? WHERE id=?", (ts, rv["id"]))
    # back to in-progress so the review automation waits for the agent's in-review signal
    con.execute("UPDATE runs SET ws_status='in-progress', ws_comment=?, terminal=?, updated_at=? WHERE id=?",
                (comment, handle, ts, r["id"]))
    event(con, "rework", f"{t['key']}: PR #{pr['number']} {rv['summary'] if rv['source'] == 'check' else 'changes requested'}"
                         f" -> agent relaunched in {r['worktree_name']}", t["gid"])
    con.commit()
    mirror_orca(r, "in-progress", comment)
    log(f"rework {t['key']} -> {r['repo']}/{r['worktree_name']} terminal={handle}")
    return True


def build_conflict_brief(t, run, pr) -> str:
    tpl = (ROOT / "prompts" / "conflict_brief.md").read_text()
    vals = {
        "KEY": t["key"], "TITLE": t["name"], "URL": t["url"], "PR_URL": pr["url"], "PR_NUMBER": pr["number"],
        "HEAD_SHA": (pr["head_sha"] or "")[:7], "BRANCH": run["branch"] or "", "BASE": pr["base"] or "",
    }
    for k, v in vals.items():
        tpl = tpl.replace("{{" + k + "}}", str(v))
    return render_agent_brief(tpl, t)


def resolve_conflict(con, t, dry_run=False, log=print) -> bool:
    """충돌 대기 -> relaunch the agent in the same worktree to merge the PR's base branch in (prompts/conflict_brief.md).
    Stage 'conflict' is set mechanically by compute_stage for any open PR GitHub reports CONFLICTING (any repo/base);
    tp dispatch picks it up like rework (ahead of new tickets, within max_active_runs). Once per head commit."""
    r = latest_run(con, t["gid"])
    pr = r and run_pr(con, r["id"])
    if not (r and pr and r["worktree_path"] and pr["base"]):
        log(f"conflict {t['key']}: missing run/PR/base, skipped")
        return False
    brief = build_conflict_brief(t, r, pr)
    if dry_run:
        log(f"--- would relaunch {st_agent()} in {r['worktree_path']}\n{brief}")
        return False
    write_brief(ROOT, t["gid"], brief, name=f"conflict-{(pr['head_sha'] or '')[:7]}")
    comment = f"conflict: PR #{pr['number']} conflicts with {pr['base']}, merging it in"[:120]
    try:
        handle = relaunch(con, r, brief, f"{slug(t['key'])}-conflict", ticket=t)
    except Exception as e:  # noqa: BLE001
        event(con, "error", f"{t['key']}: conflict relaunch failed: {e}", t["gid"])
        con.commit()
        log(f"ERROR conflict {t['key']}: {e}")
        return False
    ts = now()
    con.execute("UPDATE prs SET conflict_sha=?, conflict_at=? WHERE url=?", (pr["head_sha"], ts, pr["url"]))
    con.execute("UPDATE runs SET ws_status='in-progress', ws_comment=?, terminal=?, updated_at=? WHERE id=?",
                (comment, handle, ts, r["id"]))
    # a pending dashboard approval cannot merge a conflicting head; the new head needs a fresh review + approval
    con.execute("UPDATE tickets SET approve_requested_at=NULL, approve_error=NULL WHERE gid=?", (t["gid"],))
    event(con, "conflict_rework", f"{t['key']}: PR #{pr['number']} ({(pr['head_sha'] or '')[:7]}) conflicts with "
                                  f"{pr['base']} -> agent relaunched in {r['worktree_name']}", t["gid"])
    con.commit()
    mirror_orca(r, "in-progress", comment)
    log(f"conflict {t['key']} -> {r['repo']}/{r['worktree_name']} terminal={handle}")
    return True


def unblock(con, t, dry_run=False, log=print) -> bool:
    """BLOCKED + the owner's dashboard reply -> relaunch the agent in the same worktree with their answer."""
    from .pipeline import restage

    r = latest_run(con, t["gid"])
    if not (r and r["worktree_path"]):
        log(f"unblock {t['key']}: missing run, skipped")
        return False
    brief = (ROOT / "prompts" / "unblock_brief.md").read_text()
    orig = find_brief(ROOT, t["gid"], t["key"], t["url"])
    for k, v in {"KEY": t["key"], "TITLE": t["name"], "URL": t["url"], "BRANCH": r["branch"] or "",
                 "BRIEF_FILE": str(orig) if orig else "(not available)",
                 "QUESTION": r["ws_comment"] or "", "REPLY": t["reply"]}.items():
        brief = brief.replace("{{" + k + "}}", str(v))
    brief = render_agent_brief(brief, t)
    if dry_run:
        log(f"--- would relaunch {st_agent()} in {r['worktree_path']}\n{brief}")
        return False

    def reply_still_pending():
        # Serialize stopping and relaunching the agent with edits to the queued reply.
        own_transaction = not con.in_transaction
        if own_transaction:
            con.execute("BEGIN IMMEDIATE")
        current = con.execute("SELECT stage,reply,milestone_error FROM tickets WHERE gid=?", (t["gid"],)).fetchone()
        current_run = latest_run(con, t["gid"])
        if (current and current["stage"] == "blocked" and current["milestone_error"] is None
                and current["reply"] and current["reply"] == t["reply"]
                and current_run and all(current_run[k] == r[k] for k in (
                    "id", "repo", "worktree_path", "branch", "ws_status", "ws_comment", "terminal", "state"))):
            return True
        if own_transaction:
            con.rollback()
        return False

    comment = f"answered: {t['reply']}"[:120]
    try:
        handle = relaunch(con, r, brief, f"{slug(t['key'])}-unblock", ticket=t, before_relaunch=reply_still_pending)
    except Exception as e:  # noqa: BLE001
        event(con, "error", f"{t['key']}: unblock launch failed: {e}", t["gid"])
        con.commit()
        log(f"ERROR unblock {t['key']}: {e}")
        return False
    if handle is None:
        return False
    block_id = N.preserve_block(con, r)
    preserve_pending_reply(con, t, block_id)
    N.read_blocked(con, t["gid"])
    con.execute("UPDATE runs SET ws_status='in-progress', ws_comment=?, terminal=?, updated_at=? WHERE id=?",
                (comment, handle, now(), r["id"]))
    con.execute("UPDATE tickets SET reply=NULL WHERE gid=?", (t["gid"],))
    event(con, "unblock", f"{t['key']}: the owner answered -> agent relaunched in {r['worktree_name']}", t["gid"], block_id=block_id)
    restage(con, ticket_gid=t["gid"])
    con.commit()
    mirror_orca(r, "in-progress", comment)
    log(f"unblock {t['key']} -> {r['repo']}/{r['worktree_name']} terminal={handle}")
    return True


def st_agent() -> str:
    return R.resolve(None)["tool"]


def _fetch_milestone_head(r) -> str | None:
    if not ((r["branch"] or "").startswith(M.PREFIX) and r["worktree_path"]):
        return None
    git = ["git", "-C", r["worktree_path"]]
    # Other Git commands in the same checkout can overwrite FETCH_HEAD.
    ref = f"refs/ticket-pilot/relaunch/{uuid.uuid4().hex}"
    try:
        fetched = run([*git, "fetch", "-q", "--no-recurse-submodules", "--no-tags", "--no-prune",
                       "--no-write-fetch-head", "--refmap=", "origin", f"refs/heads/{r['branch']}:{ref}"],
                      timeout=180, check=False)
        if fetched.returncode:
            return None
        head = run([*git, "rev-parse", "--verify", f"{ref}^{{commit}}"], timeout=10, check=False)
        return head.stdout.strip() if head.returncode == 0 else None
    finally:
        run([*git, "update-ref", "-d", ref], timeout=10, check=False)


def relaunch(con, r, brief: str, tag: str, *, ticket=None, before_relaunch=None) -> str | None:
    """Start the agent again in a run's worktree (rework / conflict / unblock); returns the new handle.
    An agent still running there is stopped first: two agents on one branch fight over it."""
    head = _fetch_milestone_head(r)
    if before_relaunch and not before_relaunch():
        return None
    if ticket is not None and (err := notion_tickets.retry_error(con, ticket, lock=True)):
        raise notion.NotionError(err)
    if head:
        git = ["git", "-C", r["worktree_path"]]
        branch = run([*git, "symbolic-ref", "--quiet", "HEAD"], timeout=10, check=False)
        if branch.stdout.strip() != f"refs/heads/{r['branch']}":
            raise RuntimeError("마일스톤 워크트리의 브랜치가 바뀌었어요")
    if R.running(r["terminal"]):
        R.stop(r["terminal"])
    if head:
        run([*git, "merge", "-q", "--ff-only", head], timeout=10, check=False)
    rp = con.execute("SELECT path FROM repos WHERE name=?", (r["repo"],)).fetchone()
    handle = R.launch(r["worktree_path"], brief, tag, repo_path=rp["path"] if rp else None,
                      agent=R.repo_extra(r["repo"]).get("agent"), capture_final=True, repo=r["repo"],
                      wake_targets=("review",))
    MU.register(con, handle, "work", r["ticket_gid"], track_ws_set=True)
    return handle
