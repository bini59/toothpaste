"""Select queued work and start or resume its agent."""
from __future__ import annotations

import json
import os
from http.client import HTTPException
from itertools import count
from pathlib import Path
from subprocess import TimeoutExpired

from . import agent_fallback
from . import milestone_state as M
from . import notion, notion_tickets, review
from . import runner as R
from .briefs import render_agent_brief, write_brief
from .config_runtime import repo_rules, settings
from .domain import RunOrigin, TicketSource, WorkspaceStatus, issue_ref, slug, ticket_source
from .effects import Effects, use_effects
from .integrations.asana import asana_comments
from .integrations.github import GitHubNotConnected, gh_json, github_token
from .pr_tracking import latest_run, repo_paths
from .runtime import ROOT
from .staging import chosen_repo, compute_stage, deps_status, restage, resume_staging_error  # noqa: F401
from .storage.db import db, dispatch_lock, repos_for_project
from .storage.queries import find_ticket_row
from .storage.records import event, meta_get, meta_set
from .worktrees import insert_run, prepare_worktree


def build_brief(con, t, repo: dict) -> str:
    tpl = (ROOT / "prompts" / "work_brief.md").read_text()
    ref = issue_ref(t["gid"])
    is_notion = ticket_source(t["gid"]) == TicketSource.NOTION
    if is_notion:
        if err := M.staging_config_error(t, repo["repo"]):
            raise notion.NotionError(err)  # deploy settings may have changed since the ticket was queued
        t, markdown = notion_tickets.queued_page(
            con, t, repo, compute_stage_fn=compute_stage, chosen_repo_fn=chosen_repo
        )
        notes = "\n\n".join(filter(None, (t["notes"], markdown)))
    else:
        notes = t["notes"] or ""
    try:
        if ref:
            j = gh_json(["issue", "view", ref[1], "--repo", ref[0], "--json", "comments"])
            comments = [{"created_by": {"name": (c.get("author") or {}).get("login")}, "created_at": c.get("createdAt"),
                         "text": c.get("body") or ""} for c in j.get("comments") or []]
        elif is_notion:
            comments = []
        else:
            comments = asana_comments(t["gid"])
    except (HTTPException, OSError, RuntimeError, TimeoutExpired, ValueError):
        comments = []
    ctext = "\n".join(
        f"- {(c.get('created_by') or {}).get('name', '?')} ({(c.get('created_at') or '')[:10]}): {c.get('text', '').strip()}"
        for c in comments[-20:]) or "(no comments)"
    siblings = [r for r in repos_for_project(con, t["project_gid"]) if r["repo"] != repo["repo"]]
    stext = "\n".join(f"- {r['repo']} ({r['role']}): {r['path']} — {r['description']}" for r in siblings) or "(none)"
    deps = deps_status(con, t)
    dstate = lambda d: "done" if d["completed"] else f"merged into {d['landed']}" if d["landed"] else "OPEN"  # noqa: E731
    dtext = "\n".join(f"- {d['name']} ({dstate(d)})" for d in deps) or "(none)"
    vals = {
        "KEY": t["key"], "TITLE": t["name"], "URL": t["url"], "PROJECT": t["project_name"] or "",
        "SECTION": t["section"] or "", "PARENT": t["parent_name"] or "(none)", "DUE": t["due_on"] or "(none)",
        "NOTES": (notes or "(empty)").strip(), "COMMENTS": ctext, "DEPS": dtext,
        "REPO": repo["repo"], "ROLE": repo.get("role") or "", "REPO_DESC": repo.get("description") or "",
        "GITHUB": repo.get("github") or "", "SIBLINGS": stext,
    }
    # train repos (and pr_into_staging repos, e.g. main + dev) take feature PRs into their staging branch only
    # (or, for a milestone subtask, into the milestone branch)
    fb = M.base_for(t, repo["repo"])
    if fb:
        prod = repo_rules(repo["repo"])["target"]
        vals["BASE_FLAG"] = f"--base {fb} "
        vals["BASE_NOTE"] = (f"The PR base must be `{fb}` (never `{prod}`); "
                             f"branch from `origin/{fb}` if you have not committed yet.")
        if fb.startswith(M.PREFIX):
            vals["BASE_NOTE"] = (f"This ticket belongs to the milestone {t['parent_name']}. The PR base must be `{fb}` "
                                 f"(never `{M.staging_of(repo['repo'])}` or `{prod}`). Branch from `origin/{fb}` "
                                 f"if you have not committed yet. ticket-pilot merges it into `{fb}` "
                                 f"after the review, and the milestone goes to staging as a whole.")
    else:
        vals["BASE_FLAG"], vals["BASE_NOTE"] = "", ""
    for k, v in vals.items():
        tpl = tpl.replace("{{" + k + "}}", str(v))
    return render_agent_brief(tpl, t)


def _start_guard(con, t, repo, base):
    notion_guard = notion_tickets.worktree_guard(
        con, t, repo, compute_stage_fn=compute_stage, chosen_repo_fn=chosen_repo
    )

    def check(*, lock=True):
        if notion_guard:
            notion_guard(lock=lock)
        elif lock and not con.in_transaction:
            con.execute("BEGIN IMMEDIATE")
        current = con.execute("SELECT * FROM tickets WHERE gid=?", (t["gid"],)).fetchone()
        repo_name = repo["repo"]
        if (not current or current["project_gid"] != t["project_gid"] or current["parent_gid"] != t["parent_gid"]
                or (not notion_guard and (compute_stage(con, current) != "queued" or chosen_repo(con, current) != repo))
                or (M.base_for(current, repo_name) or R.worktree_base(repo_name)) != base):
            raise RuntimeError("워크트리를 준비하는 동안 대기열이나 기준 브랜치가 바뀌었어요")

    return check


def dispatch(dry_run=False, log=print, only: str | None = None, *, effects: Effects | None = None) -> list[str]:
    """Run a dispatch pass and return the ticket keys it handled."""
    with use_effects(effects):
        con = db()
        # Serialize manual and scheduled dispatch from slot selection through run registration.
        if dry_run:
            return _dispatch(con, dry_run, log, only)
        with dispatch_lock(con):
            return _dispatch(con, dry_run, log, only)


def _worktree_for(con, t, repo, name, base, existing):
    """Return the name, existing checkout (if any), and checkout ID for a reserved retry."""
    retry_prefix = f"{name}--retry-"
    matches = {n: w for w in existing if w["repo"] == repo["repo"]
               and ((n := Path(w["path"]).name) == name or n.startswith(retry_prefix))}
    reservations = {n: meta_get(con, f"dispatch_pending:{w['path']}") for n, w in matches.items()}
    owned = {}
    for n, pending in reservations.items():
        wt = matches[n]
        if (pending and pending.get("repo") == repo["repo"] and pending["branch"] == wt["branch"]
                and R.owns_checkout(wt["path"], wt["branch"], pending.get("checkout_id"))):
            owned[n] = pending
            if pending["ticket_gid"] == t["gid"] and pending["base"] == base:
                return n, wt, pending["checkout_id"]
    clash = matches.get(name)
    if clash and not reservations[name]:
        return name, clash, None  # adopt the existing worktree as usual
    if (pending := owned.get(name)) and pending["ticket_gid"] != t["gid"]:
        owner = con.execute("SELECT * FROM tickets WHERE gid=?", (pending["ticket_gid"],)).fetchone()
        if (owner and owner["milestone_error"] is None and compute_stage(con, owner) == "queued"
                and owner["key"] and slug(owner["key"]) == name
                and (owner_repo := chosen_repo(con, owner)) and owner_repo["repo"] == repo["repo"]):
            owner_base = M.base_for(owner, repo["repo"]) or R.worktree_base(repo["repo"])
            if pending["base"] == owner_base:
                raise RuntimeError("다른 작업이 이 워크트리에서 시작을 재시도할 예정이에요")
    # A local branch can outlive its worktree. Also skip directories in the ref namespace (e.g. tp/a/topic blocks tp/a).
    prefix = R.branch_prefix()
    occupied = set(matches)
    occupied.update(branch.removeprefix(prefix).partition("/")[0] for branch in R.local_branches(repo["path"])
                    if branch.startswith(prefix))
    parent = R.root() / repo["repo"]
    candidate = name
    for i in count(1):
        if candidate not in occupied and not os.path.lexists(parent / candidate):
            return candidate, None, None
        candidate = f"{retry_prefix}{i}"


def _dispatch(con, dry_run, log, only):
    st = settings()
    active = con.execute("SELECT count(*) c FROM tickets WHERE stage IN ('dispatched','in_progress')").fetchone()["c"]
    slots = max(0, st["max_active_runs"] - active)
    if only:
        found = find_ticket_row(con, only)
        only_ref = found["gid"] if found is not None else only
        where = " AND (gid=? OR lower(key)=lower(?))"
        params = (only_ref, only_ref)
    else:
        where = ""
        params = ()
    cands = con.execute("SELECT * FROM tickets WHERE stage IN ('conflict','rework','queued') AND milestone_error IS NULL"
                        + where + " ORDER BY stage='queued', due_on IS NULL, due_on", params).fetchall()
    done = []
    existing = None
    answered = con.execute(
        "SELECT * FROM tickets WHERE stage='blocked' AND reply IS NOT NULL AND milestone_error IS NULL"
        + where + """
        ORDER BY COALESCE(
            (SELECT MAX(e.ts) FROM events e WHERE e.ticket_gid = tickets.gid AND e.kind = 'reply'),
            (SELECT MAX(r.updated_at) FROM runs r WHERE r.ticket_gid = tickets.gid),
            first_seen,
            ''
        ) ASC,
        COALESCE(
            (SELECT MAX(e.id) FROM events e WHERE e.ticket_gid = tickets.gid AND e.kind = 'reply'),
            0
        ) ASC,
        gid ASC""",
        params,
    ).fetchall()
    log(f"dispatch: active={active} slots={slots} answered={len(answered)} "
        f"conflict={sum(t['stage'] == 'conflict' for t in cands)} "
        f"rework={sum(t['stage'] == 'rework' for t in cands)} "
        f"queued={sum(t['stage'] == 'queued' for t in cands)}")
    # no agent starts without tp's own GitHub token (TP-112); escalation to the owner and triage still run.
    # The error event is written once per disconnect, not every precheck.
    gh_ok = dry_run or github_token() is not None
    with con:
        if not gh_ok and (cands or answered):
            log(f"dispatch: {GitHubNotConnected()}")
            if not meta_get(con, "github_missing_logged"):
                event(con, "error", f"dispatch: {GitHubNotConnected()}")
                meta_set(con, "github_missing_logged", True)
        elif not dry_run and gh_ok and meta_get(con, "github_missing_logged"):
            meta_set(con, "github_missing_logged", False)

    def retry_error(t):
        return notion_tickets.retry_error(con, t) or resume_staging_error(con, t)

    # answered BLOCKED tickets take highest priority when slots are available
    for t in answered if gh_ok else ():
        if not slots:
            break
        if err := retry_error(t):
            log(f"{t['key']}: {err}")
            continue
        if review.unblock(con, t, dry_run=dry_run, log=log):
            done.append(t["key"])
            slots -= 1
        elif dry_run:
            slots -= 1
    # rework past the round cap goes to the owner instead of the agent; that needs no slot
    def cap_of(t):
        r = latest_run(con, t["gid"])
        return review.max_rework_rounds(r["repo"] if r else None)
    escalated = {t["gid"] for t in cands if t["stage"] == "rework" and (cap := cap_of(t))
                 and review.escalate_rework(con, t, cap, dry_run=dry_run, log=log)}
    done += [t["key"] for t in cands if t["gid"] in escalated]
    cands = [t for t in cands if t["gid"] not in escalated]
    for t in cands if gh_ok else ():
        if not slots:
            break
        if t["stage"] != "queued":
            if err := retry_error(t):
                log(f"{t['key']}: {err}")
                continue
            handler = review.resolve_conflict if t["stage"] == "conflict" else review.rework
            slots -= 1
            if handler(con, t, dry_run=dry_run, log=log):
                done.append(t["key"])
            continue
        # A stored queue entry can outlive a dependency, repo or run update.
        t = con.execute("SELECT * FROM tickets WHERE gid=?", (t["gid"],)).fetchone()
        if not t:
            continue
        repo = chosen_repo(con, t)
        if not repo:
            continue
        if err := M.staging_config_error(t, repo["repo"]):
            log(f"{t['key']}: {err}")
            continue
        if compute_stage(con, t) != "queued":
            continue
        if not dry_run and con.in_transaction:
            con.commit()  # release earlier writes before reading the ticket body and comments
        pr_base = M.base_for(t, repo["repo"])
        base = pr_base or R.worktree_base(repo["repo"])
        try:
            guard = _start_guard(con, t, repo, base)
            brief = build_brief(con, t, repo)
        except notion.NotionError as e:
            log(f"{t['key']}: {e}")
            if not dry_run:
                event(con, "error", f"{t['key']}: {e}", t["gid"])
            continue
        name = slug(t["key"])
        if dry_run:
            slots -= 1
            log(f"--- would create {repo['repo']}/{name}\n{brief}")
            continue
        agent = R.repo_extra(repo["repo"]).get("agent")
        primary_tool = R.resolve(agent)["tool"]
        sel = agent_fallback.select_agent(
            con,
            conf=agent,
            role="work",
            primary_tool=primary_tool,
        )
        if sel.exhausted:
            wait_msg = f"{t['key']}: 모든 에이전트 제공사가 한도에 도달했어요"
            if sel.earliest_reset:
                wait_msg += f" (가장 빠른 복귀 시각: {sel.earliest_reset})"
            log(wait_msg)
            event(con, "agent_fallback_exhausted", wait_msg, t["gid"],
                  data={"repo": repo["repo"], "earliest_reset": sel.earliest_reset, "reason": sel.reason})
            con.commit()
            continue
        launch_agent = sel.agent
        pinned_agent_json = json.dumps(sel.agent, ensure_ascii=False) if sel.from_pool and sel.agent else None
        if existing is None:
            existing = R.worktrees(repo_paths(con))
        wt = None
        checkout_id = None
        try:
            worktree_name, clash, checkout_id = _worktree_for(con, t, repo, name, base, existing)
            adopt = clash and not checkout_id
            guard(lock=bool(clash))
            if clash and con.execute("SELECT 1 FROM runs WHERE state='active' AND removed_at IS NULL AND worktree_path=?",
                                     (clash["path"],)).fetchone():
                raise RuntimeError("다른 작업이 이미 이 워크트리를 사용 중이에요")
            if not adopt:
                if checkout_id:
                    if not R.owns_checkout(clash["path"], clash["branch"], checkout_id):
                        raise RuntimeError("시작을 재시도하는 동안 워크트리가 바뀌었어요")
                    wt = clash
                else:
                    if (pr_base or "").startswith(M.PREFIX):
                        M.ensure(con, t, repo["repo"])  # created on the first subtask
                        con.commit()  # release milestone.ensure's writes before the remote fetch
                    wt = R.create(repo["repo"], repo["path"], worktree_name, base, before_add=guard)
                    existing.append(wt)
                    checkout_id = R.mark_checkout(wt["path"])
                write_brief(ROOT, t["gid"], brief)
                setup, prep = prepare_worktree(repo["repo"], repo["path"], wt["path"])
                description = R.describe(launch_agent)
                handle = R.launch(wt["path"], brief, name, setup=setup, repo_path=repo["path"], agent=launch_agent,
                                  capture_final=True, repo=repo["repo"], wake_targets=("review",),
                                  stream_events=True, split_stderr=True)
        except notion.NotionError as e:
            event(con, "error", f"{t['key']}: {e}", t["gid"])
            con.commit()
            log(f"{t['key']}: {e}")
            continue
        except Exception as e:  # noqa: BLE001
            if wt:
                # Keep a worktree created by dispatch eligible for launch on the next attempt.
                meta_set(con, f"dispatch_pending:{wt['path']}", {
                    "ticket_gid": t["gid"], "repo": repo["repo"], "branch": wt["branch"], "base": base,
                    "checkout_id": checkout_id,
                })
            event(con, "error", f"{t['key']}: worktree {'start' if wt else 'create'} failed: {e}", t["gid"])
            con.commit()
            log(f"ERROR {t['key']}: {e}")
            continue
        if adopt:
            run_id = insert_run(con, t, repo, clash, None, RunOrigin.ADOPT)
            event(con, "adopt", f"{t['key']}: existing worktree {name} linked", t["gid"],
                  run_id=run_id, data={"repo": repo["repo"], "worktree": name, "branch": clash.get("branch")})
        else:
            run_id = insert_run(
                con, t, repo,
                wt | {"workspaceStatus": WorkspaceStatus.IN_PROGRESS, "comment": f"{t['key']} {t['name']}"[:120]},
                handle, RunOrigin.DISPATCH,
                agent_json=pinned_agent_json,
            )
            con.execute("DELETE FROM meta WHERE k=?", (f"dispatch_pending:{wt['path']}",))
            if sel.switched and sel.tool:
                switched_from = sel.switched_from or primary_tool
                meta_set(con, f"run_fallback_tried:{run_id}", [switched_from, sel.tool])
                agent_fallback.record_fallback_event(
                    con, switched_from, sel.tool, sel.reason or "preflight",
                    scope="dispatch", ticket_gid=t["gid"], run_id=run_id,
                    extra={"repo": repo["repo"]},
                )
            resolved_launch = R.resolve(launch_agent)
            dispatch_data = {
                "repo": repo["repo"],
                "worktree": worktree_name,
                "branch": wt.get("branch"),
                "base": base,
                "agent": {
                    "tool": resolved_launch["tool"],
                    "model": resolved_launch["model"],
                    "effort": resolved_launch["effort"],
                    "ultracode": resolved_launch["ultracode"],
                },
            }
            if sel.from_pool:
                dispatch_data["from_pool"] = True
            event(con, "dispatch", f"{t['key']} -> {repo['repo']}/{worktree_name} ({description}, "
                                   f"{wt['branch']}{'; ' + prep if prep else ''})", t["gid"],
                  run_id=run_id, data=dispatch_data)
        restage(con, ticket_gid=t["gid"])
        con.commit()
        if not adopt:
            log(f"dispatched {t['key']} -> {repo['repo']}/{worktree_name} agent={handle}")
        done.append(t["key"])
        slots -= 1
    if not dry_run:
        restage(con)
        con.commit()
    return done
