"""Track ticket PRs and run status from worktrees, agents and GitHub."""
from __future__ import annotations

import contextvars
import os
import time
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime

from . import agent_fallback
from . import contracts
from . import metrics_usage as MU
from . import milestone_state as M
from . import notifications as N
from . import runner as R
from . import stall
from . import wake
from .config_runtime import feature_base, repo_rules, settings
from .effects import active_effects
from .integrations.github import gh_json
from .proc import run
from .storage.db import db
from .storage.queries import latest_run, repo_paths, run_pr  # noqa: F401
from .storage.records import event, is_run_transitioning, meta_get, meta_set, now
from .domain import (
    VIOLATION_PREFIX,
    BlockReason,
    PRState,
    RunState,
    Stage,
    WorkspaceStatus,
    infer_block_reason,
)


def _now_time() -> float:
    eff = active_effects()
    return eff.clock.time() if eff is not None else time.time()

# ws_comment prefix of a run that broke a brief rule (_audit_repo_pushes / merged during the agent); shows as 막힘
VIOLATION = VIOLATION_PREFIX
SCAN_MAX_WORKERS = 6


def scan(log=print, *, restage, ticket_gids=None, run_ids=None, ticket_keys=None) -> dict:
    con = db()
    clauses = []
    params: list = []
    if ticket_gids:
        gids = list(ticket_gids)
        clauses.append(f"r.ticket_gid IN ({','.join('?' * len(gids))})")
        params.extend(gids)
    if run_ids:
        rids = [int(x) for x in run_ids]
        clauses.append(f"r.id IN ({','.join('?' * len(rids))})")
        params.extend(rids)
    if ticket_keys:
        keys = [str(k).lower() for k in ticket_keys]
        clauses.append(f"lower(t.key) IN ({','.join('?' * len(keys))})")
        params.extend(keys)
    scoped = bool(clauses)
    where_scope = f" AND ({' OR '.join(clauses)})" if scoped else ""
    runs = con.execute(
        f"SELECT r.*, rp.github, rp.path repo_path, t.key ticket_key "
        f"FROM runs r LEFT JOIN repos rp ON rp.name=r.repo LEFT JOIN tickets t ON t.gid=r.ticket_gid "
        f"WHERE (r.state='active' OR (r.state='finished' AND EXISTS ("
        f"SELECT 1 FROM prs p WHERE p.run_id=r.id AND p.state='OPEN'"
        f"))){where_scope}",
        params,
    ).fetchall()
    if not runs:
        if not scoped:
            agent_exits(con)
            meta_set(con, "last_scan", now())
        restage(con)
        con.commit()
        res = {"active_runs": 0, "prs": 0}
        log(f"scan: {res}")
        return res

    wt_need_repos = {
        r["repo"] for r in runs
        if r["repo"] and (r["state"] == RunState.ACTIVE or (r["worktree_path"] and not r["branch"]))
    }
    wt_repos = [(name, path) for name, path in repo_paths(con) if name in wt_need_repos]
    by_path = {w["path"]: w for w in R.worktrees(wt_repos)} if wt_repos else {}
    live_runs = []
    for r in runs:
        path = os.path.realpath(r["worktree_path"]) if r["worktree_path"] else None
        w = by_path.get(path) if path else None
        if r["state"] == RunState.FINISHED:
            branch = (w["branch"] if w else None) or r["branch"]
            if branch and branch != r["branch"]:
                con.execute("UPDATE runs SET branch=?, updated_at=? WHERE id=?", (branch, now(), r["id"]))
            live_runs.append((r, branch))
            continue
        if not w:
            con.execute("UPDATE runs SET state=?, updated_at=? WHERE id=?", (RunState.ABANDONED, now(), r["id"]))
            stall.clear_state(con, r["id"])
            event(con, "abandoned", f"run {r['id']} worktree gone ({r['worktree_name']})", r["ticket_gid"],
                  run_id=r["id"], data={"reason": "worktree_gone", "repo": r["repo"], "worktree": r["worktree_name"]})
            continue
        branch = w["branch"] or r["branch"]
        con.execute("UPDATE runs SET branch=?, updated_at=? WHERE id=?", (branch, now(), r["id"]))
        live_runs.append((r, branch))
    con.commit()

    # Phase 1: parallel GitHub PR queries (no SQLite access in worker threads)
    pr_tasks: list[tuple[int, str, str | None, tuple[str, ...]]] = []
    for r, branch in live_runs:
        if not r["github"]:
            continue
        if branch:
            pr_tasks.append((r["id"], r["github"], branch, ()))
        elif r["state"] == RunState.FINISHED:
            open_urls = tuple(
                row["url"]
                for row in con.execute("SELECT url FROM prs WHERE run_id=? AND state='OPEN'", (r["id"],)).fetchall()
            )
            if open_urls:
                pr_tasks.append((r["id"], r["github"], None, open_urls))
    fetched_prs: dict[int, object] = {}
    eff = active_effects()
    if len(pr_tasks) == 1 or (len(pr_tasks) > 1 and eff is not None and eff.deterministic):
        for rid, gh, br, urls in pr_tasks:
            try:
                fetched_prs[rid] = _fetch_run_prs(gh, br, urls)
            except Exception as exc:  # noqa: BLE001
                fetched_prs[rid] = exc
    elif len(pr_tasks) > 1:
        parent_ctx = contextvars.copy_context()

        def fetch_one_pr(spec):
            rid, gh, br, urls = spec
            try:
                return rid, parent_ctx.copy().run(_fetch_run_prs, gh, br, urls)
            except Exception as exc:  # noqa: BLE001
                return rid, exc

        with ThreadPoolExecutor(max_workers=min(SCAN_MAX_WORKERS, len(pr_tasks))) as pool:
            for rid, val in pool.map(fetch_one_pr, pr_tasks):
                fetched_prs[rid] = val

    # Phase 2: single-thread DB updates & retargeting
    found_prs = 0
    for r, branch in live_runs:
        if r["id"] in fetched_prs:
            found_prs += refresh_prs(con, r, branch, prefetched=fetched_prs.get(r["id"]))
    con.commit()

    # Phase 3: deduplicate git ls-remote/fetch per repo checkout and run across repos in parallel
    audit_groups: dict[str, dict] = {}
    for r, branch in live_runs:
        if r["state"] != RunState.ACTIVE:
            continue
        pr = run_pr(con, r["id"])
        if pr and pr["state"] == "MERGED":
            continue
        rp = r["repo_path"]
        if not (r["ticket_key"] and rp and os.path.isdir(rp)):
            continue
        real_rp = os.path.realpath(rp)
        grp = audit_groups.setdefault(real_rp, {"path": rp, "bases": set(), "runs": [], "specs": []})
        grp["bases"].update(_base_branches(r["repo"]))
        grp["runs"].append(r)
        grp["specs"].append((r["id"], branch, r["ticket_key"], r["created_at"]))

    audit_results: dict[str, tuple[dict | None, Exception | None]] = {}
    if len(audit_groups) == 1 or (len(audit_groups) > 1 and eff is not None and eff.deterministic):
        for key, grp in audit_groups.items():
            try:
                audit_results[key] = (_audit_repo_pushes(grp["path"], grp["bases"], grp["specs"]), None)
            except Exception as exc:  # noqa: BLE001
                audit_results[key] = (None, exc)
    elif len(audit_groups) > 1:
        parent_ctx = contextvars.copy_context()

        def audit_one_repo(item):
            key, grp = item
            try:
                return key, (parent_ctx.copy().run(_audit_repo_pushes, grp["path"], grp["bases"], grp["specs"]), None)
            except Exception as exc:  # noqa: BLE001
                return key, (None, exc)

        with ThreadPoolExecutor(max_workers=min(SCAN_MAX_WORKERS, len(audit_groups))) as pool:
            for key, res_pair in pool.map(audit_one_repo, audit_groups.items()):
                audit_results[key] = res_pair

    for key, grp in audit_groups.items():
        hits, err = audit_results.get(key, ({}, None))
        if err is not None:
            for r in grp["runs"]:
                event(con, "error", f"audit {r['worktree_name']}: {str(err)[:300]}", r["ticket_gid"])
            continue
        for r in grp["runs"]:
            if hit := (hits or {}).get(r["id"]):
                b, sha7 = hit
                flag_violation(con, r, f"[{r['ticket_key']}] 커밋 {sha7}이 PR 없이 {b} 브랜치에 바로 올라갔어요", sha7)
    con.commit()

    # Phase 4: single-thread agent exits, restage, and commit
    active_run_ids = [r["id"] for r in runs if r["state"] == RunState.ACTIVE]
    if not scoped or active_run_ids:
        agent_exits(con, run_ids=active_run_ids if scoped else None)
    restage(con)
    if not scoped:
        meta_set(con, "last_scan", now())
    con.commit()
    res = {"active_runs": len(active_run_ids), "prs": found_prs}
    log(f"scan: {res}")
    return res


def _retarget_pr(con, r, t, pr) -> None:
    repo, old_base = r["repo"], pr.get("baseRefName")
    if pr["state"] != "OPEN" or (t and (t["milestone_error"] or M.staging_config_error(t, repo))):
        return
    target = M.base_for(t, repo)
    into_milestone = (target or "").startswith(M.PREFIX)
    from_milestone = t and M.on_milestone_branch(t, old_base)
    if from_milestone and not target:
        # Unlinked tasks on repos without a feature base can still use staging. When that route is
        # disabled, ordinary PRs use the GitHub default branch (which can differ from prod).
        target = M.staging_of(repo, notion=True) or gh_json(
            ["repo", "view", r["github"], "--json", "defaultBranchRef"])["defaultBranchRef"]["name"]
    if not target or target == old_base:
        return
    if not from_milestone:
        # Correct PRs opened on the default branch, or on staging before a task joined a milestone.
        rr = repo_rules(repo)
        since = (rr and rr.get("retarget_since")) or settings().get("release", {}).get("retarget_since", "")
        from_default = rr and old_base == rr["target"] and pr["createdAt"] >= since
        if not from_default and not (into_milestone and old_base == M.staging_of(repo)):
            return
    if into_milestone:
        M.ensure(con, t, repo)
        con.commit()
    if from_milestone:
        M.check_retarget(r["github"], old_base, target, pr["headRefOid"])
    # Use REST because gh pr edit can fail on the Projects (classic) GraphQL deprecation.
    run(["gh", "api", "-X", "PATCH", f"repos/{r['github']}/pulls/{pr['number']}", "-f", f"base={target}"], timeout=120)
    pr["baseRefName"] = target
    pr["mergeable"] = None  # GitHub computed it against the old base.
    event(con, "retarget", f"PR #{pr['number']} base {old_base} -> {target}", r["ticket_gid"],
          run_id=r["id"], data={"pr_number": pr["number"], "old_base": old_base, "new_base": target})


_PR_JSON_FIELDS = "number,url,state,isDraft,headRefOid,title,createdAt,updatedAt,baseRefName,mergedAt,mergeCommit,mergeable"


def _fetch_prs(github: str, branch: str):
    return gh_json(["pr", "list", "--repo", github, "--head", branch, "--state", "all",
                    "--json", _PR_JSON_FIELDS])


def _fetch_run_prs(github: str, branch: str | None, urls: tuple[str, ...]):
    if branch:
        return _fetch_prs(github, branch)
    return [gh_json(["pr", "view", url, "--json", _PR_JSON_FIELDS]) for url in urls]


def refresh_prs(con, r, branch, *, prefetched=None) -> int:
    """Refresh the run's PRs from GitHub, retargeting open PRs as their ticket's base changes."""
    if not r["github"] or (not branch and prefetched is None):
        return 0
    found_prs = 0
    if isinstance(prefetched, Exception):
        event(con, "error", f"gh pr list {r['github']} {branch}: {prefetched}", r["ticket_gid"])
        return 0
    try:
        prs = prefetched if prefetched is not None else _fetch_prs(r["github"], branch)
    except Exception as e:  # noqa: BLE001
        event(con, "error", f"gh pr list {r['github']} {branch}: {e}", r["ticket_gid"])
        return 0
    t = con.execute("SELECT * FROM tickets WHERE gid=?", (r["ticket_gid"],)).fetchone()
    for p in prs or []:
        found_prs += 1
        if p["state"] == "MERGED" and p.get("mergedAt"):
            old = con.execute("SELECT state FROM prs WHERE url=?", (p["url"],)).fetchone()
            if (not old or old["state"] != "MERGED") and _during_agent(r["terminal"], p["mergedAt"]):
                flag_violation(con, r, f"PR #{p['number']}이 에이전트 실행 중에 머지됐어요 (tp 승인 머지가 아님)",
                               f"PR #{p['number']} merged")
        try:
            if con.in_transaction:
                con.commit()
            _retarget_pr(con, r, t, p)
        except Exception as e:  # noqa: BLE001
            event(con, "error", f"retarget PR #{p['number']}: {e}", r["ticket_gid"])
        con.execute("""INSERT INTO prs(url,run_id,ticket_gid,repo,github,number,title,state,is_draft,head_sha,created_at,updated_at,
                       base,merged_at,merge_sha,mergeable)
                       VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(url) DO UPDATE SET title=excluded.title,
                       state=excluded.state,is_draft=excluded.is_draft,updated_at=excluded.updated_at,
                       base=excluded.base,merged_at=excluded.merged_at,merge_sha=excluded.merge_sha,
                       -- GitHub computes mergeability lazily: UNKNOWN now (the query itself starts the computation),
                       -- a real answer next scan. Keep the last known value for the same head and base.
                       mergeable=CASE WHEN excluded.state='OPEN' AND excluded.mergeable IS NULL
                                           AND prs.head_sha=excluded.head_sha AND prs.base IS excluded.base
                                      THEN prs.mergeable ELSE excluded.mergeable END,
                       head_sha=excluded.head_sha""",
                    (p["url"], r["id"], r["ticket_gid"], r["repo"], r["github"], p["number"], p["title"], p["state"],
                     1 if p["isDraft"] else 0, p["headRefOid"], p["createdAt"], p["updatedAt"], p.get("baseRefName"),
                     p.get("mergedAt"), (p.get("mergeCommit") or {}).get("oid"),
                     p.get("mergeable") if p["state"] == "OPEN" and p.get("mergeable") in ("MERGEABLE", "CONFLICTING") else None))
        if p["state"] == "OPEN" and p.get("mergeable") == "CONFLICTING":
            was = con.execute("SELECT 1 FROM events WHERE kind='conflict' AND ticket_gid=? AND message LIKE ?",
                              (r["ticket_gid"], f"%{p['headRefOid'][:7]}%")).fetchone()
            if t and not was:  # one event per head commit, not one per scan
                event(con, "conflict", f"{t['key']}: PR #{p['number']} ({p['headRefOid'][:7]}) conflicts with "
                                       f"{p.get('baseRefName')}; resolve it, re-review, then approve again", r["ticket_gid"],
                      run_id=r["id"], data={"pr_number": p["number"], "head_sha": p["headRefOid"], "base": p.get("baseRefName")})
        con.commit()
    has_open = any(p["state"] == PRState.OPEN for p in prs or ())
    latest_pr = run_pr(con, r["id"])
    if not has_open and latest_pr is not None and latest_pr["state"] in (PRState.MERGED, PRState.CLOSED):
        con.execute(
            "UPDATE runs SET state=?, updated_at=? WHERE id=? AND state=?",
            (RunState.FINISHED, now(), r["id"], RunState.ACTIVE),
        )
        stall.clear_state(con, r["id"])
        con.commit()
    return found_prs


def agent_exits(con, *, run_ids=None) -> None:
    """An agent whose process ended while its run is still in-progress never ran `tp ws-set`: exit 0 with an open
    PR counts as in-review, anything else as BLOCKED (with the agent's last message) so the owner sees it on the dashboard.
    An agent still running after settings agent_max_min, agent_max_tool_calls, or agent_max_tokens is stopped and
    counts as BLOCKED too."""
    cfg = settings()
    limit = int(cfg.get("agent_max_min") or 0)
    max_tool_calls = int(cfg.get("agent_max_tool_calls") or 0)
    max_tokens = int(cfg.get("agent_max_tokens") or 0)
    where_ids = f" AND id IN ({','.join('?' * len(run_ids))})" if run_ids else ""
    params = tuple(int(x) for x in run_ids) if run_ids else ()
    for r in con.execute("SELECT * FROM runs WHERE state='active' AND (ws_status='in-progress' OR ws_status IS NULL) "
                         f"AND terminal IS NOT NULL{where_ids}", params).fetchall():
        if not R.is_handle(r["terminal"]):
            continue  # ignore non-runner terminal handles
        if is_run_transitioning(con, r["id"], now_ts=_now_time()):
            continue
        alive, code = R.agent_state(r["terminal"])
        stopped_at = None
        timed_out = False
        exceeded: list[str] = []
        usage_calls: int | None = None
        usage_tokens: int | None = None
        if alive:
            started = R.started_at(r["terminal"])
            now_ts = _now_time()
            if limit and started and now_ts - started > limit * 60:
                timed_out = True
            elif max_tool_calls or max_tokens:
                usage_calls, usage_tokens = MU.live_usage(r["terminal"], start=started, end=now_ts)
                if max_tool_calls and usage_calls is not None and usage_calls > max_tool_calls:
                    exceeded.append(f"tool calls {usage_calls:,}/{max_tool_calls:,} (agent_max_tool_calls)")
                if max_tokens and usage_tokens is not None and usage_tokens > max_tokens:
                    exceeded.append(f"tokens {usage_tokens:,}/{max_tokens:,} (agent_max_tokens)")
            if not (timed_out or exceeded):
                snap = R.run_activity_snapshot(r["terminal"])
                if snap.get("started_at") is None and started is not None:
                    snap["started_at"] = started

                def _notify_stall(signal, _state, *, _run=r):
                    N.agent_stalled(con, _run["ticket_gid"], _run["repo"], reason=signal.reason, detail=signal.detail)
                    event(
                        con,
                        "agent_stalled",
                        f"{_run['worktree_name']}: 정체 의심 · {signal.reason} ({signal.detail})",
                        _run["ticket_gid"],
                        run_id=_run["id"],
                        data={
                            "repo": _run["repo"],
                            "kind": signal.kind,
                            "reason": signal.reason,
                            "detail": signal.detail,
                            "terminal": _run["terminal"],
                        },
                    )

                stall.check_and_record(
                    con,
                    run_id=r["id"],
                    terminal=r["terminal"],
                    snapshot=snap,
                    now_ts=now_ts,
                    cfg=cfg.get("stall"),
                    on_new_stall=_notify_stall,
                )
                con.commit()
                continue
            R.stop(r["terminal"])
            stall.clear_state(con, r["id"])
            stopped_at, code = _now_time(), None
        else:
            stall.clear_state(con, r["id"])
        limit_exceeded = bool(exceeded)
        pr = run_pr(con, r["id"])
        log_path = r["terminal"].split(" ", 1)[-1]
        if code == 0 and pr and pr["state"] == PRState.OPEN and not timed_out and not limit_exceeded:
            st, msg, reason = WorkspaceStatus.IN_REVIEW, f"PR #{pr['number']} ready (agent exited)", None
        else:
            exhausted_reset: str | None = None
            if not timed_out and not limit_exceeded and agent_fallback.is_enabled():
                is_rl, rl_code, reset_dt = agent_fallback.detect_rate_limit_handle(r["terminal"])
                if is_rl:
                    repo_agent = R.repo_extra(r["repo"]).get("agent")
                    pinned_raw = r["agent_json"] if "agent_json" in r.keys() else None
                    pinned = agent_fallback.parse_pinned_agent(pinned_raw)
                    failed_tool = (
                        R.settings_of(r["terminal"]).get("agent")
                        or (pinned["tool"] if pinned else None)
                        or R.resolve(repo_agent)["tool"]
                    )
                    agent_fallback.set_cooldown(con, failed_tool, until=reset_dt, reason=rl_code or "rate_limit")
                    tried_key = f"run_fallback_tried:{r['id']}"
                    tried = list(meta_get(con, tried_key) or [])
                    if failed_tool not in tried:
                        tried.append(failed_tool)
                    sel = agent_fallback.select_agent(
                        con,
                        conf=repo_agent,
                        role="work",
                        pinned=pinned,
                        primary_tool=failed_tool,
                        exclude=set(tried),
                        force_switch=True,
                        reason=rl_code or "rate_limit",
                    )
                    if sel.switched and sel.agent and sel.tool:
                        saved_prompt = agent_fallback.read_saved_prompt(r["terminal"])
                        if saved_prompt and r["worktree_path"] and os.path.isdir(r["worktree_path"]):
                            rp = con.execute("SELECT path FROM repos WHERE name=?", (r["repo"],)).fetchone()
                            new_handle = R.launch(
                                r["worktree_path"], saved_prompt, r["worktree_name"],
                                repo_path=rp["path"] if rp else None, agent=sel.agent,
                                capture_final=True, repo=r["repo"], wake_targets=("review",),
                                stream_events=True, split_stderr=True,
                            )
                            tried.append(sel.tool)
                            meta_set(con, tried_key, tried)
                            con.execute(
                                "UPDATE runs SET terminal=?, updated_at=? WHERE id=?",
                                (new_handle, now(), r["id"]),
                            )
                            MU.register(con, new_handle, "work", r["ticket_gid"], track_ws_set=True)
                            extra = {"repo": r["repo"]}
                            if sel.from_pool:
                                extra["from_pool"] = True
                                extra["model"] = sel.agent.get("model")
                                extra["effort"] = sel.agent.get("effort")
                                extra["ultracode"] = bool(sel.agent.get("ultracode"))
                            agent_fallback.record_fallback_event(
                                con, failed_tool, sel.tool, rl_code or "rate_limit",
                                scope="ticket_retry", ticket_gid=r["ticket_gid"], run_id=r["id"],
                                extra=extra,
                            )
                            continue
                    if sel.exhausted:
                        exhausted_reset = sel.earliest_reset or ""
            said = R.last_message(r["terminal"], final_only=True, end=stopped_at)
            if timed_out:
                how = f"agent stopped after {limit} min (agent_max_min) without marking the PR ready; log {log_path}"
                reason = BlockReason.AGENT_TIMEOUT
            elif limit_exceeded:
                how = f"agent stopped after exceeding {', '.join(exceeded)} without marking the PR ready; log {log_path}"
                reason = BlockReason.AGENT_LIMIT
            elif exhausted_reset is not None:
                reset_note = f" (가장 빠른 복귀 시각: {exhausted_reset})" if exhausted_reset else ""
                how = f"모든 에이전트 제공사가 한도에 도달했어요{reset_note}; log {log_path}"
                reason = BlockReason.AGENT_LIMIT
            else:
                how = f"agent exited (code {code}) without marking the PR ready; log {log_path}"
                reason = BlockReason.AGENT_EXIT
            st = WorkspaceStatus.TODO
            msg = f"BLOCKED: {said}" + "\n" + f"({how})" if said else f"BLOCKED: {how}"
        con.execute(
            "UPDATE runs SET ws_status=?, ws_comment=?, block_reason=?, updated_at=? WHERE id=?",
            (st, msg, reason, now(), r["id"]),
        )
        block_id = N.blocked(con, r["ticket_gid"], msg, r["repo"]) if st == WorkspaceStatus.TODO else None
        ev_kind = "agent_timeout" if timed_out else "agent_limit" if limit_exceeded else "agent_exit"
        ev_data = {"repo": r["repo"], "ws_status": st, "block_reason": reason, "exit_code": code,
                   "timed_out": timed_out}
        if limit_exceeded:
            ev_data.update(limit_exceeded=True, tool_calls=usage_calls, tokens=usage_tokens,
                           max_tool_calls=max_tool_calls, max_tokens=max_tokens)
        event(con, ev_kind, f"{r['worktree_name']}: {msg[:300]}", r["ticket_gid"],
              block_id=block_id, run_id=r["id"], data=ev_data)
        MU.workspace_signal(con, r["terminal"], exit_event=True)


# ---------------------------------------------------------------- audit (brief rules the agent could still break)

def flag_violation(con, r, what: str, ref: str) -> bool:
    """An agent broke a brief rule (merge, push to a base branch): stop it, block the ticket, log a 'violation'
    event. Once per ref (commit sha / PR), so a later reply from the owner is not undone by the next scan."""
    if con.execute("SELECT 1 FROM events WHERE kind='violation' AND ticket_gid=? AND message LIKE ?",
                   (r["ticket_gid"], f"%({ref})%")).fetchone():
        return False
    if R.running(r["terminal"]):
        R.stop(r["terminal"])
    t = con.execute("SELECT key FROM tickets WHERE gid=?", (r["ticket_gid"],)).fetchone()
    msg = f"{VIOLATION}: {what}. 확인한 뒤 답장(이어서 진행)하거나 그만두기를 눌러 주세요."
    con.execute(
        "UPDATE runs SET ws_status=?, ws_comment=?, block_reason=?, updated_at=? WHERE id=?",
        (WorkspaceStatus.TODO, msg, BlockReason.VIOLATION, now(), r["id"]),
    )
    stall.clear_state(con, r["id"])
    block_id = N.blocked(con, r["ticket_gid"], msg, r["repo"])
    event(con, "violation", f"{t['key'] if t else r['worktree_name']}: {what} ({ref})", r["ticket_gid"],
          block_id=block_id, run_id=r["id"], data={"repo": r["repo"], "ref": ref})
    return True


def _during_agent(handle: str | None, merged_at: str) -> bool:
    """Was the PR merged while tp's agent for this run was running? tp's own approval merge and the owner's manual
    merges come after the agent marked the PR ready (and exited)."""
    start, end = R.window(handle)
    if not start:
        return False
    try:
        ts = datetime.fromisoformat(merged_at.replace("Z", "+00:00")).timestamp()
    except ValueError:
        return False
    return start <= ts <= (end or _now_time()) + 60


BASE_NAMES = {"main", "master", "staging", "dev", "develop", "production"}


def _base_branches(repo: str) -> set[str]:
    """Branches only tp's merges (or the owner) may change: the usual names plus the repo's deploy branches."""
    rr = repo_rules(repo) or {}
    names = set(BASE_NAMES)
    for b in ((rr.get("staging") or {}).get("branch"), rr.get("via"), (rr.get("prod") or {}).get("branch"),
              feature_base(repo), R.worktree_base(repo)):
        if b:
            names.add(b)
    return names


def _audit_repo_pushes(repo_path: str, base_branches: set[str],
                       run_specs: list[tuple[int, str | None, str, str]]) -> dict[int, tuple[str, str] | None]:
    heads = run(["git", "-C", repo_path, "ls-remote", "--heads", "origin"], timeout=60).stdout
    remote = {ln.split("refs/heads/", 1)[1] for ln in heads.splitlines() if "refs/heads/" in ln}
    # milestone branches take subtask PRs through tp's merge only, like a staging branch
    targets_by_run = {
        rid: sorted(((base_branches & remote) | {h for h in remote if h.startswith(M.PREFIX)}) - {branch or ""})
        for rid, branch, _, _ in run_specs
    }
    all_targets = sorted({b for ts in targets_by_run.values() for b in ts})
    if not all_targets:
        return {}
    run(["git", "-C", repo_path, "fetch", "-q", "--no-tags", "origin",
         *[f"+refs/heads/{b}:refs/remotes/origin/{b}" for b in all_targets]], timeout=120)
    hits: dict[int, tuple[str, str] | None] = {}
    for rid, _, ticket_key, created_at in run_specs:
        tag = f"[{ticket_key}]"
        hit = None
        for b in targets_by_run[rid]:
            out = run(["git", "-C", repo_path, "log", "--format=%H%x1f%s", "-F", f"--grep={tag}", "-i",
                       f"--since={created_at}", f"refs/remotes/origin/{b}"], timeout=60).stdout
            for ln in out.splitlines():
                sha, _, subj = ln.partition("\x1f")
                if subj.lower().startswith(tag.lower()):
                    hit = (b, sha[:7])
                    break
            if hit:
                break
        hits[rid] = hit
    return hits


def ws_set(status: str, comment: str, path: str = ".", *, restage) -> None:
    """Completion signal from the agent inside its worktree:
    in-review = PR ready for the AI review, todo + "BLOCKED: ..." = needs the owner."""
    top = os.path.realpath(run(["git", "-C", path, "rev-parse", "--show-toplevel"]).stdout.strip())
    con = db()
    with con:  # save the status and its history even if GitHub is slow or down below
        if not con.in_transaction:
            con.execute("BEGIN IMMEDIATE")
        rows = [r for r in con.execute("SELECT r.*, rp.github FROM runs r LEFT JOIN repos rp ON rp.name=r.repo "
                                       "WHERE r.state='active' AND r.worktree_path IS NOT NULL").fetchall()
                if os.path.realpath(r["worktree_path"]) == top]
        if not rows:
            raise SystemExit(f"no active ticket run for {top}")
        for r in rows:
            reason = infer_block_reason(comment) if status == WorkspaceStatus.TODO else None
            contracts.check_ws_set_contract(status, comment, reason)
            changed = (status, comment, reason) != (r["ws_status"], r["ws_comment"], r["block_reason"])
            if changed:
                N.preserve_block(con, r)
            con.execute(
                "UPDATE runs SET ws_status=?, ws_comment=?, block_reason=?, updated_at=? WHERE id=?",
                (status, comment, reason, now(), r["id"]),
            )
            stall.clear_state(con, r["id"])
            MU.workspace_signal(con, r["terminal"])
            if reason is not None:
                if changed or not N.matches_block(N.latest_block(con, r["ticket_gid"]), comment):
                    block_id = N.blocked(con, r["ticket_gid"], comment, r["repo"])
                    event(con, "ws_set_blocked", "ws-set --status todo: BLOCKED", r["ticket_gid"],
                          block_id=block_id, run_id=r["id"],
                          data={"repo": r["repo"], "ws_status": status, "block_reason": str(reason)})
            else:  # the agent moved on (e.g. in-review after the owner's answer): nothing waits for them
                N.read_blocked(con, r["ticket_gid"])
                if changed and comment:
                    event(con, "agent_message", f"ws-set --status {status}", r["ticket_gid"],
                          detail=comment, run_id=r["id"], data={"repo": r["repo"], "ws_status": status})
    # read the just-pushed head now: a stale head/mergeable would show the old review until the next scan
    for r in rows:
        try:
            refresh_prs(con, r, r["branch"] or run(["git", "-C", top, "branch", "--show-current"]).stdout.strip())
        except Exception:  # noqa: BLE001  (the next scan reads it)
            pass
    restage(con)
    con.commit()
    targets = ["review"]
    if any((row := con.execute("SELECT stage FROM tickets WHERE gid=?", (r["ticket_gid"],)).fetchone())
           and row["stage"] == Stage.CONFLICT for r in rows):
        targets.append("dispatch")
    wake.notify(targets, reason=f"ws-set:{status}", con=con,
                ticket_gids=[r["ticket_gid"] for r in rows], run_ids=[r["id"] for r in rows])
    print(f"{status}: {comment}")
