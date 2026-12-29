"""AI review queue, saved verdicts and retries in an existing ticket worktree."""
from __future__ import annotations

import base64
import json
import os
import re
import subprocess
import sys
import tempfile
import uuid
from pathlib import Path

from . import agent_fallback
from . import checks as K
from . import contracts
from . import metrics_usage as MU
from . import milestone_state as M
from . import notifications as N
from . import notion, notion_tickets
from . import review_context as RC
from . import review_findings as RF
from . import runner as R
from . import stall
from . import wake
from .briefs import (
    HANDOFF_MAX_CHARS,
    collect_worktree_snapshot,
    find_brief,
    format_handoff_snapshot,
    render_agent_brief,
    row_field,
    slug,
    write_brief,
)
from .config_runtime import project_map, settings
from .domain import BlockReason, ReviewVerdict, RunState, WorkspaceStatus, review_overridden, run_block_reason  # noqa: F401
from .effects import active_clock, active_effects
from .integrations.github import gh_api
from .proc import run
from .pr_tracking import latest_run, run_pr
from . import runtime
from .runtime import ROOT
from .secrets import visible_text
from .staging import restage
from .storage.db import db
from .storage.records import event, meta_set, now, preserve_pending_reply


def review_queue(con=None, *, pr_url: str | None = None) -> list[dict]:
    """PRs waiting for an AI review of their head. Repos with tp checks (checks.py) only enter once every check of
    the head passed (or tp could not run it: 'error'); a failed head goes back to the agent instead, unless the owner
    overrode its checks with a reason (check_override)."""
    con = con or db()
    sql = """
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
    """
    params: tuple[str, ...] = ()
    if pr_url:
        sql += " AND p.url = ?"
        params = (pr_url,)
    rows = con.execute(sql, params).fetchall()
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
        item = {
            "pr_url": p["url"], "github": p["github"], "number": p["number"], "title": p["title"],
            "head_sha": p["head_sha"], "ticket": p["key"], "ticket_gid": p["ticket_gid"],
            "ticket_title": p["tname"], "asana_url": p["turl"],
            "worktree_path": p["worktree_path"], "repo_path": p["repo_path"],
            "repo_instructions": (repos.get(p["repo"]) or {}).get("agent_instructions"),
            "brief_file": str(brief) if brief else None,
            "round": rounds + 1,  # 1 = first review; later rounds review the diff since previous_review.head_sha
            "previous_review": dict(prev) if prev else None,
            # tp's own results for this head ([] = the repo has no checks: run its tests yourself as before)
            "checks": [{k: c[k] for k in ("name", "status", "cmd", "log_path")} for c in cs["rows"]],
            # The owner's reason for ignoring the checks of this head (they did not pass); null otherwise
            "check_override": p["check_override"] if over else None,
        }
        item["context_file"] = RC.prepare_review_context(item, data_dir=runtime.DATA)
        out.append(item)
    return out


VERDICT_LABEL = {
    ReviewVerdict.APPROVE: "Looks good",
    ReviewVerdict.CHANGES: "Changes requested",
    ReviewVerdict.BLOCKED: "Blocked",
}
VERDICT_KO = {
    ReviewVerdict.APPROVE: "승인",
    ReviewVerdict.CHANGES: "수정 요청",
    ReviewVerdict.BLOCKED: "막힘",
}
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


_PLAYWRIGHT_SUBDIRS = ("web", "frontend", "app")
_PLAYWRIGHT_SKIP_DIRS = frozenset({"node_modules", "__pycache__", "dist", "build", "target", "venv"})


def _iter_subdirs(base: Path) -> list[Path]:
    try:
        entries = sorted(base.iterdir(), key=lambda p: p.name)
    except OSError:
        return []
    out: list[Path] = []
    for entry in entries:
        if entry.name.startswith(".") or entry.name in _PLAYWRIGHT_SKIP_DIRS:
            continue
        try:
            is_dir = entry.is_dir()
        except OSError:
            continue
        if is_dir:
            out.append(entry)
    return out


def _find_playwright_node_modules(repo: str | Path) -> tuple[Path | None, list[str]]:
    """Locate a `node_modules` directory containing `playwright`.

    Search order:
    1. `<repo>/node_modules/playwright`
    2. `<repo>` common frontend subdirs (`web/`, `frontend/`, `app/`) and other 1-2 level subdirs
    3. ticket-pilot's own installation (`ROOT/node_modules`, `ROOT/web/node_modules`)
    """
    repo_root = Path(repo).resolve()
    tp_root = ROOT.resolve()
    searched: list[str] = []
    seen_dirs: set[Path] = set()

    def _check(mods: Path, *, record: bool = True) -> bool:
        if mods in seen_dirs:
            return False
        seen_dirs.add(mods)
        if record:
            searched.append(str(mods))
        return (mods / "playwright").is_dir()

    root_mods = repo_root / "node_modules"
    if _check(root_mods):
        return root_mods, searched

    for sub in _PLAYWRIGHT_SUBDIRS:
        sub_mods = repo_root / sub / "node_modules"
        if _check(sub_mods):
            return sub_mods, searched

    searched.append(str(repo_root / "*" / "node_modules"))
    searched.append(str(repo_root / "*" / "*" / "node_modules"))
    level1 = _iter_subdirs(repo_root) if repo_root.is_dir() else []
    for d1 in level1:
        d1_mods = d1 / "node_modules"
        if _check(d1_mods, record=False):
            return d1_mods, searched
    for d1 in level1:
        for d2 in _iter_subdirs(d1):
            d2_mods = d2 / "node_modules"
            if _check(d2_mods, record=False):
                return d2_mods, searched

    for fallback in (tp_root / "node_modules", tp_root / "web" / "node_modules"):
        if _check(fallback):
            return fallback, searched

    return None, searched


def screenshot(url: str, out: str, wait_ms: int = 3000, device: str | None = None, js: str | None = None,
               repo: str = "."):
    Path(out).parent.mkdir(parents=True, exist_ok=True)
    mods, searched = _find_playwright_node_modules(repo)
    if mods is None:
        raise SystemExit(
            f"no Playwright in {', '.join(searched)} (pass --repo <worktree with Playwright installed>)"
        )
    p = subprocess.run(["node", str(Path(__file__).with_name("shot.cjs")), url, out, device or "Desktop Chrome HiDPI",
                        str(wait_ms), js or ""],
                       env={**os.environ, "NODE_PATH": str(mods)}, capture_output=True, text=True, timeout=180)
    if p.returncode:
        raise SystemExit(f"screenshot failed: {p.stderr.strip()[-800:]}")
    print(json.dumps({"saved": out}))


def review_save(pr_url: str, sha: str, verdict: str, file: str, summary: str, post: bool = True, shots: list[str] = (),
                findings_file: str | None = None, *, manual=False, restage):
    if verdict not in VERDICT_LABEL:
        raise SystemExit("verdict must be approve|changes|blocked")
    if not re.fullmatch(r"[0-9a-f]{40}", sha or ""):  # a bad sha (e.g. "undefined") hides the approve button
        raise SystemExit(f"--sha must be the full 40-char head sha from review-queue, got {sha!r}")
    contracts.check_review_save_pre(pr_url, sha, verdict)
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
            links = upload_shots(p["github"], f"pr-{p['number']}/{sha[:7]}-{int(active_clock().time())}", list(shots))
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
    event(con, "review", f"{p['key']} PR #{p['number']}: {verdict}", p["ticket_gid"],
          run_id=p["run_id"],
          data={"pr_number": p["number"], "verdict": verdict, "head_sha": sha, "manual": bool(manual)})
    if manual and verdict == "changes":
        event(con, "manual_rework", f"{p['key']} PR #{p['number']}: 수정 요청", p["ticket_gid"],
              run_id=p["run_id"], data={"pr_number": p["number"], "head_sha": sha})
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


def max_parallel_reviews() -> int:
    """Maximum concurrent per-PR AI review processes (global review.max_parallel, default 2)."""
    val = (settings().get("review") or {}).get("max_parallel", 2)
    try:
        n = int(val)
    except (TypeError, ValueError):
        return 2
    return max(1, n)


def render_review_prompt(prompt_text: str, target: dict) -> str:
    """Append a single-PR assignment block to prompts/automation_review.md for per-PR parallel execution."""
    pr_url = target.get("pr_url") or ""
    head_sha = target.get("head_sha") or ""
    ticket = target.get("ticket") or ""
    number = target.get("number")
    context_file = target.get("context_file")
    lines = [
        "",
        "## Assigned PR (review ONLY this PR)",
        f"- PR URL: `{pr_url}`",
    ]
    if head_sha:
        lines.append(f"- Head SHA: `{head_sha}`")
    if ticket:
        label = f"{ticket} (PR #{number})" if number is not None else str(ticket)
        lines.append(f"- Ticket: {label}")
    if context_file:
        lines.append(f"- Context file: `{context_file}`")
    lines.append(
        f"- Run `bin/tp review-queue --json --pr {pr_url}` and `bin/tp review-start --pr {pr_url}`. "
        "Review and save ONLY this PR; do not pick up other PRs in the queue."
    )
    return prompt_text.rstrip() + "\n" + "\n".join(lines) + "\n"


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
    ts = now()
    # rework_at marks this review handled, so the reply relaunches only one agent (unblock), not a rework too
    con.execute("UPDATE reviews SET rework_at=? WHERE id=?", (ts, rv["id"]))
    con.execute(
        "UPDATE runs SET ws_status=?, ws_comment=?, block_reason=?, updated_at=? WHERE id=?",
        (WorkspaceStatus.TODO, q, BlockReason.REWORK_CAP, ts, r["id"]),
    )
    stall.clear_state(con, r["id"])
    block_id = N.blocked(con, t["gid"], q, pr["repo"])
    event(con, "rework_cap", f"{t['key']}: PR #{pr['number']} still needs changes after {cap} rounds -> asked the owner",
          t["gid"], block_id=block_id, run_id=r["id"], data={"pr_number": pr["number"], "cap": cap})
    con.commit()
    log(f"rework cap {t['key']}: asked the owner")
    return True


HANDOFF_AGENT_MSG_MAX_CHARS = 800
BLOCK_REASON_LABEL = {
    BlockReason.AGENT_TIMEOUT: "agent_timeout",
    BlockReason.AGENT_LIMIT: "agent_limit",
    BlockReason.AGENT_EXIT: "agent_exit",
    BlockReason.REWORK_CAP: "rework_cap",
    BlockReason.CHECK_FAIL: "check_fail",
    BlockReason.VIOLATION: "violation",
    BlockReason.BLOCKED: "ws_set_blocked",
    BlockReason.PAUSED: "paused",
}


def _default_base(t, run) -> str | None:
    repo = row_field(run, "repo")
    if not repo:
        return None
    try:
        return M.base_for(t, repo) or R.worktree_base(repo)
    except (KeyError, IndexError, TypeError):
        return None


def _failed_check_names(con, pr, *, rv=None) -> list[str]:
    if con is not None and pr is not None and row_field(pr, "ticket_gid") and K.overridden(con, pr):
        return []
    names: list[str] = []
    if con is not None and pr is not None:
        url = row_field(pr, "url")
        sha = row_field(pr, "head_sha")
        if url and sha:
            for row in K.head_rows(con, url, sha):
                if row.get("status") in K.FAILED and (name := row.get("name")):
                    label = f"{name} (timeout)" if row.get("status") == "timeout" else str(name)
                    if clean := visible_text(label):
                        names.append(clean)
    if not names and rv is not None and row_field(rv, "source") == "check":
        summary = (row_field(rv, "summary") or "").strip()
        prefix = "tp 검사 실패:"
        raw = summary.removeprefix(prefix).strip() if summary.startswith(prefix) else summary
        for part in raw.split(","):
            if clean := visible_text(part.strip()):
                names.append(clean)
    return names


def _last_agent_message_supplement(run) -> str | None:
    terminal = row_field(run, "terminal")
    if not terminal:
        return None
    raw = ""
    for final_only in (False, True):
        try:
            raw = R.last_message(terminal, limit=HANDOFF_AGENT_MSG_MAX_CHARS, final_only=final_only) or ""
        except (OSError, ValueError, RuntimeError):
            raw = ""
        if raw.strip():
            break
    cleaned = visible_text(raw)
    if not cleaned:
        return None
    ws_comment = row_field(run, "ws_comment") or ""
    norm_cleaned = " ".join(cleaned.split())
    norm_tail = norm_cleaned.lstrip("… ")
    for candidate in (visible_text(ws_comment), visible_text(N.blocked_text(ws_comment))):
        if candidate:
            norm_cand = " ".join(candidate.split())
            if norm_cleaned == norm_cand or norm_cleaned in norm_cand or (norm_tail and norm_tail in norm_cand):
                return None
    return cleaned


def _recent_tool_summary(run) -> str | None:
    terminal = row_field(run, "terminal")
    if not terminal or not R.is_handle(terminal):
        return None
    try:
        activity = R.run_activity_summary(terminal)
    except Exception:  # noqa: BLE001
        return None
    tools = list(activity.get("recent_tools") or [])
    if current := activity.get("current_tool"):
        tools.append(current)
    lines: list[str] = []
    for item in tools[-5:]:
        name = visible_text(str(item.get("name") or "")).strip()
        summary = visible_text(str(item.get("summary") or "")).strip()
        if name:
            lines.append(f"- `{name}`" + (f": {summary}" if summary else ""))
    return "\n".join(lines) if lines else None


def _build_handoff_snapshot(
    mode: str,
    t,
    run,
    *,
    con=None,
    pr=None,
    rv=None,
    round_no: int | None = None,
    max_rounds: object = None,
    from_agent: str | None = None,
    to_agent: str | None = None,
    max_chars: int = HANDOFF_MAX_CHARS,
) -> str:
    base_hint = row_field(pr, "base") or _default_base(t, run)
    wt = collect_worktree_snapshot(row_field(run, "worktree_path"), base_branch=base_hint)
    metadata: list[str] = []
    if branch := wt.get("branch"):
        metadata.append(f"Branch: `{branch}`")
    num = row_field(pr, "number")
    sha7 = (row_field(pr, "head_sha") or "")[:7]

    if mode == "rework":
        if base := (wt.get("base") or visible_text(base_hint)):
            metadata.append(f"Base: `{base}`")
        if num and sha7:
            metadata.append(f"Target PR: #{num} (head `{sha7}`)")
        elif num:
            metadata.append(f"Target PR: #{num}")
        elif sha7:
            metadata.append(f"Target head: `{sha7}`")
        if round_no is not None:
            metadata.append(f"Rework round: {round_no} of {max_rounds}")
        if failed := _failed_check_names(con, pr, rv=rv):
            metadata.append(f"Failed tp checks: {', '.join(failed)}")
    elif mode == "conflict":
        target_base = wt.get("base") or visible_text(row_field(pr, "base")) or visible_text(base_hint)
        if num and sha7 and target_base:
            metadata.append(f"Conflict target: PR #{num} (head `{sha7}`) vs base `{target_base}`")
        elif num and target_base:
            metadata.append(f"Conflict target: PR #{num} vs base `{target_base}`")
        elif target_base:
            metadata.append(f"Conflict target: base `{target_base}`")
        elif num:
            metadata.append(f"Conflict target: PR #{num}")
    elif mode == "unblock":
        if base := wt.get("base"):
            metadata.append(f"Base: `{base}`")
        if reason := run_block_reason(run):
            metadata.append(f"Block reason: `{BLOCK_REASON_LABEL[reason]}`")
        if num and sha7:
            metadata.append(f"PR: #{num} (head `{sha7}`)")
        elif num:
            metadata.append(f"PR: #{num}")
        if failed := _failed_check_names(con, pr):
            metadata.append(f"Failed tp checks: {', '.join(failed)}")
    elif mode in ("steer", "handoff"):
        if base := wt.get("base"):
            metadata.append(f"Base: `{base}`")
        if num and sha7:
            metadata.append(f"PR: #{num} (head `{sha7}`)")
        elif num:
            metadata.append(f"PR: #{num}")
        if mode == "handoff" and (from_agent or to_agent):
            metadata.append(f"Agent switch: `{from_agent or 'unknown'}` -> `{to_agent or 'unknown'}`")

    blocks: list[tuple[str, str]] = []
    if wt.get("commits"):
        blocks.append((f"Recent commits (`{wt['commits_range']}`)", wt["commits"]))
    if wt.get("diff_stat"):
        blocks.append(("Changed files (`git diff --stat`)", wt["diff_stat"]))
    if wt.get("status"):
        blocks.append(("Working tree (`git status --short`)", wt["status"]))
    if mode in ("unblock", "steer", "handoff") and (msg := _last_agent_message_supplement(run)):
        blocks.append(("Last agent message", msg))
    if mode in ("steer", "handoff") and (tools_md := _recent_tool_summary(run)):
        blocks.append(("Recent tool calls", tools_md))
    return format_handoff_snapshot(metadata, blocks, max_chars=max_chars)


def build_rework_brief(t, run, pr, rv, round_no=1, *, con=None) -> str:
    tpl = (ROOT / "prompts" / "rework_brief.md").read_text()
    gid = row_field(t, "gid")
    brief = find_brief(ROOT, gid, row_field(t, "key") or "", row_field(t, "url")) if gid else None
    sha7 = (pr["head_sha"] or "")[:7]
    max_rounds = max_rework_rounds(row_field(pr, "repo")) or "unlimited"
    handoff = _build_handoff_snapshot(
        "rework", t, run, con=con, pr=pr, rv=rv, round_no=round_no, max_rounds=max_rounds
    )
    vals = {
        "OPENING": (f"ticket-pilot's own repo checks (`tp check`, run by the host on head `{sha7}`) failed on your draft "
                    f"PR {pr['url']} (#{pr['number']})." if rv["source"] == "check" else
                    f"The ticket-pilot AI review of your draft PR {pr['url']} (#{pr['number']}, head `{sha7}`) "
                    "requested changes."),
        "KEY": t["key"], "TITLE": t["name"], "URL": t["url"], "PR_URL": pr["url"], "PR_NUMBER": pr["number"],
        "HEAD_SHA": sha7, "BRANCH": run["branch"] or "", "SUMMARY": rv["summary"] or "",
        "REVIEW": (rv["body"] or "").strip(), "BRIEF_FILE": str(brief) if brief else "(not available)",
        "ROUND": round_no, "MAX_ROUNDS": max_rounds,
    }
    for k, v in vals.items():
        tpl = tpl.replace("{{" + k + "}}", str(v))
    return render_agent_brief(tpl, t, handoff=handoff)


def rework(con, t, dry_run=False, log=print) -> bool:
    """'changes' verdict -> relaunch the agent in the same worktree/branch with the review as its brief."""
    r = latest_run(con, t["gid"])
    pr = r and run_pr(con, r["id"])
    rv = pr and con.execute("SELECT * FROM reviews WHERE pr_url=? AND head_sha=? ORDER BY id DESC LIMIT 1",
                            (pr["url"], pr["head_sha"])).fetchone()
    if not (r and pr and rv and r["worktree_path"]):
        log(f"rework {t['key']}: missing run/PR/review, skipped")
        return False
    brief = build_rework_brief(t, r, pr, rv, rework_rounds(con, t, pr) + 1, con=con)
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
    if handle is None:
        return False
    ts = now()
    con.execute("UPDATE reviews SET rework_at=? WHERE id=?", (ts, rv["id"]))
    # back to in-progress so the review automation waits for the agent's in-review signal
    con.execute(
        "UPDATE runs SET state=?, ws_status=?, ws_comment=?, block_reason=NULL, terminal=?, updated_at=? WHERE id=?",
        (RunState.ACTIVE, WorkspaceStatus.IN_PROGRESS, comment, handle, ts, r["id"]),
    )
    stall.clear_state(con, r["id"])
    event(con, "rework", f"{t['key']}: PR #{pr['number']} {rv['summary'] if rv['source'] == 'check' else 'changes requested'}"
                         f" -> agent relaunched in {r['worktree_name']}", t["gid"],
          run_id=r["id"], data={"pr_number": pr["number"], "source": rv["source"] or "review", "repo": r["repo"]})
    con.commit()
    log(f"rework {t['key']} -> {r['repo']}/{r['worktree_name']} terminal={handle}")
    return True


def build_conflict_brief(t, run, pr) -> str:
    tpl = (ROOT / "prompts" / "conflict_brief.md").read_text()
    gid = row_field(t, "gid")
    brief = find_brief(ROOT, gid, row_field(t, "key") or "", row_field(t, "url")) if gid else None
    handoff = _build_handoff_snapshot("conflict", t, run, pr=pr)
    vals = {
        "KEY": t["key"], "TITLE": t["name"], "URL": t["url"], "PR_URL": pr["url"], "PR_NUMBER": pr["number"],
        "HEAD_SHA": (pr["head_sha"] or "")[:7], "BRANCH": run["branch"] or "", "BASE": pr["base"] or "",
        "BRIEF_FILE": str(brief) if brief else "(not available)",
    }
    for k, v in vals.items():
        tpl = tpl.replace("{{" + k + "}}", str(v))
    return render_agent_brief(tpl, t, handoff=handoff)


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
    if handle is None:
        return False
    ts = now()
    con.execute("UPDATE prs SET conflict_sha=?, conflict_at=? WHERE url=?", (pr["head_sha"], ts, pr["url"]))
    con.execute(
        "UPDATE runs SET state=?, ws_status=?, ws_comment=?, block_reason=NULL, terminal=?, updated_at=? WHERE id=?",
        (RunState.ACTIVE, WorkspaceStatus.IN_PROGRESS, comment, handle, ts, r["id"]),
    )
    stall.clear_state(con, r["id"])
    # a pending dashboard approval cannot merge a conflicting head; the new head needs a fresh review + approval
    con.execute("UPDATE tickets SET approve_requested_at=NULL, approve_error=NULL WHERE gid=?", (t["gid"],))
    event(con, "conflict_rework", f"{t['key']}: PR #{pr['number']} ({(pr['head_sha'] or '')[:7]}) conflicts with "
                                  f"{pr['base']} -> agent relaunched in {r['worktree_name']}", t["gid"])
    con.commit()
    log(f"conflict {t['key']} -> {r['repo']}/{r['worktree_name']} terminal={handle}")
    return True


def build_steer_brief(t, run, instruction: str, *, con=None, pr=None) -> str:
    tpl = (ROOT / "prompts" / "steer_brief.md").read_text()
    gid = row_field(t, "gid")
    orig = find_brief(ROOT, gid, row_field(t, "key") or "", row_field(t, "url")) if gid else None
    if pr is None and con is not None and (run_id := row_field(run, "id")) is not None:
        pr = run_pr(con, run_id)
    handoff = _build_handoff_snapshot("steer", t, run, con=con, pr=pr)
    for k, v in {
        "KEY": t["key"],
        "TITLE": t["name"],
        "URL": t["url"],
        "BRANCH": run["branch"] or "",
        "BRIEF_FILE": str(orig) if orig else "(not available)",
        "INSTRUCTION": instruction,
    }.items():
        tpl = tpl.replace("{{" + k + "}}", str(v))
    return render_agent_brief(tpl, t, handoff=handoff)


def build_handoff_brief(
    t,
    run,
    note: str = "",
    *,
    con=None,
    pr=None,
    from_agent: str | None = None,
    to_agent: str | None = None,
) -> str:
    tpl = (ROOT / "prompts" / "handoff_brief.md").read_text()
    gid = row_field(t, "gid")
    orig = find_brief(ROOT, gid, row_field(t, "key") or "", row_field(t, "url")) if gid else None
    if pr is None and con is not None and (run_id := row_field(run, "id")) is not None:
        pr = run_pr(con, run_id)
    handoff = _build_handoff_snapshot(
        "handoff", t, run, con=con, pr=pr, from_agent=from_agent, to_agent=to_agent,
    )
    switch_label = f" ({from_agent or 'previous'} -> {to_agent})" if to_agent else ""
    for k, v in {
        "KEY": t["key"],
        "TITLE": t["name"],
        "URL": t["url"],
        "BRANCH": run["branch"] or "",
        "BRIEF_FILE": str(orig) if orig else "(not available)",
        "AGENT_SWITCH": switch_label,
        "NOTE": note.strip() or "(no extra note)",
    }.items():
        tpl = tpl.replace("{{" + k + "}}", str(v))
    return render_agent_brief(tpl, t, handoff=handoff)


def build_unblock_brief(t, run, *, con=None, pr=None) -> str:
    tpl = (ROOT / "prompts" / "unblock_brief.md").read_text()
    gid = row_field(t, "gid")
    orig = find_brief(ROOT, gid, row_field(t, "key") or "", row_field(t, "url")) if gid else None
    if pr is None and con is not None and (run_id := row_field(run, "id")) is not None:
        pr = run_pr(con, run_id)
    handoff = _build_handoff_snapshot("unblock", t, run, con=con, pr=pr)
    for k, v in {"KEY": t["key"], "TITLE": t["name"], "URL": t["url"], "BRANCH": run["branch"] or "",
                 "BRIEF_FILE": str(orig) if orig else "(not available)",
                 "QUESTION": run["ws_comment"] or "", "REPLY": row_field(t, "reply") or ""}.items():
        tpl = tpl.replace("{{" + k + "}}", str(v))
    return render_agent_brief(tpl, t, handoff=handoff)


def unblock(con, t, dry_run=False, log=print) -> bool:
    """BLOCKED + the owner's dashboard reply -> relaunch the agent in the same worktree with their answer."""
    r = latest_run(con, t["gid"])
    if not (r and r["worktree_path"]):
        log(f"unblock {t['key']}: missing run, skipped")
        return False
    brief = build_unblock_brief(t, r, con=con)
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
                    "id", "repo", "worktree_path", "branch", "ws_status", "ws_comment", "block_reason", "terminal", "state"))):
            return True
        if own_transaction:
            con.rollback()
        return False

    comment = f"answered: {t['reply']}"[:120]
    resume_sid = None
    if run_block_reason(r) == BlockReason.PAUSED and r["terminal"]:
        sess_tool, sess_id = R.session(r["terminal"])
        if sess_id and (not sess_tool or sess_tool == resolve_run_agent_tool(r)):
            resume_sid = sess_id
    handle = None
    resume_failed = False
    try:
        if resume_sid:
            try:
                handle = relaunch(
                    con, r, str(t["reply"]), f"{slug(t['key'])}-resume",
                    ticket=t, before_relaunch=reply_still_pending, resume=resume_sid,
                )
            except Exception as e:  # noqa: BLE001
                resume_failed = True
                event(con, "error", f"{t['key']}: resume session failed, falling back to handoff: {e}", t["gid"], run_id=r["id"])
                handle = None
        if handle is None and (resume_sid is None or resume_failed):
            if resume_sid is not None and not reply_still_pending():
                return False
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
    con.execute(
        "UPDATE runs SET state=?, ws_status=?, ws_comment=?, block_reason=NULL, terminal=?, updated_at=? WHERE id=?",
        (RunState.ACTIVE, WorkspaceStatus.IN_PROGRESS, comment, handle, now(), r["id"]),
    )
    stall.clear_state(con, r["id"])
    con.execute("UPDATE tickets SET reply=NULL WHERE gid=?", (t["gid"],))
    event(con, "unblock", f"{t['key']}: the owner answered -> agent relaunched in {r['worktree_name']}", t["gid"],
          block_id=block_id, run_id=r["id"], data={"repo": r["repo"]})
    restage(con, ticket_gid=t["gid"])
    con.commit()
    log(f"unblock {t['key']} -> {r['repo']}/{r['worktree_name']} terminal={handle}")
    return True


def st_agent() -> str:
    return R.resolve(None)["tool"]


def _fetch_milestone_head(r) -> str | None:
    if not ((r["branch"] or "").startswith(M.PREFIX) and r["worktree_path"]):
        return None
    git = ["git", "-C", r["worktree_path"]]
    # Other Git commands in the same checkout can overwrite FETCH_HEAD.
    eff = active_effects()
    suffix = str(r["id"]) if eff is not None and eff.deterministic else uuid.uuid4().hex
    ref = f"refs/ticket-pilot/relaunch/{suffix}"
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


def resolve_run_agent_tool(r) -> str:
    """Return the effective agent tool for a run, honoring manual agent_json over repo overrides."""
    raw_agent = row_field(r, "agent_json")
    is_manual = agent_fallback.is_manual_pinned_agent(raw_agent)
    pinned = agent_fallback.parse_pinned_agent(raw_agent) if is_manual else None
    if pinned is not None:
        return pinned["tool"]
    agent = R.repo_extra(r["repo"]).get("agent")
    has_override = bool(agent and any(agent.values()))
    if not has_override:
        pinned = agent_fallback.parse_pinned_agent(raw_agent)
        if pinned is not None:
            return pinned["tool"]
    return R.resolve(agent)["tool"]


def relaunch(con, r, brief: str, tag: str, *, ticket=None, before_relaunch=None, resume: str | None = None) -> str | None:
    """Start the agent again in a run's worktree (rework / conflict / unblock / steer / handoff); returns the new handle.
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
    raw_agent = row_field(r, "agent_json")
    is_manual = agent_fallback.is_manual_pinned_agent(raw_agent)
    agent = None if is_manual else R.repo_extra(r["repo"]).get("agent")
    has_override = bool(agent and any(agent.values()))
    pinned = None if has_override else agent_fallback.parse_pinned_agent(raw_agent)
    primary_tool = pinned["tool"] if pinned else R.resolve(agent)["tool"]
    sel = agent_fallback.select_agent(
        con,
        conf=agent,
        role="work",
        pinned=pinned,
        primary_tool=primary_tool,
    )
    if sel.exhausted:
        wait_msg = f"{r['worktree_name']}: 모든 에이전트 제공사가 한도에 도달했어요"
        if sel.earliest_reset:
            wait_msg += f" (가장 빠른 복귀 시각: {sel.earliest_reset})"
        event(con, "agent_fallback_exhausted", wait_msg, r["ticket_gid"], run_id=r["id"],
              data={"repo": r["repo"], "earliest_reset": sel.earliest_reset, "reason": sel.reason})
        con.commit()
        return None
    if resume and sel.switched and sel.tool != primary_tool:
        raise RuntimeError(f"provider fallback switched {primary_tool} -> {sel.tool}; cannot resume session")
    if R.running(r["terminal"]):
        R.stop(r["terminal"])
    if head:
        run([*git, "merge", "-q", "--ff-only", head], timeout=10, check=False)
    rp = con.execute("SELECT path FROM repos WHERE name=?", (r["repo"],)).fetchone()
    launch_agent = sel.agent
    handle = R.launch(r["worktree_path"], brief, tag, repo_path=rp["path"] if rp else None,
                      agent=launch_agent, resume=resume, capture_final=True, repo=r["repo"],
                      wake_targets=("review",), stream_events=True, split_stderr=True)
    if pinned is None and sel.from_pool and sel.agent:
        con.execute(
            "UPDATE runs SET agent_json=? WHERE id=? AND agent_json IS NULL",
            (json.dumps(sel.agent, ensure_ascii=False), r["id"]),
        )
    if sel.switched and sel.tool:
        switched_from = sel.switched_from or primary_tool
        meta_set(con, f"run_fallback_tried:{r['id']}", [switched_from, sel.tool])
        extra = {"repo": r["repo"], "tag": tag}
        if sel.from_pool and sel.agent:
            extra["from_pool"] = True
            extra["model"] = sel.agent.get("model")
            extra["effort"] = sel.agent.get("effort")
            extra["ultracode"] = bool(sel.agent.get("ultracode"))
        agent_fallback.record_fallback_event(
            con, switched_from, sel.tool, sel.reason or "preflight",
            scope="relaunch", ticket_gid=r["ticket_gid"], run_id=r["id"],
            extra=extra,
        )
    else:
        con.execute("DELETE FROM meta WHERE k=?", (f"run_fallback_tried:{r['id']}",))
    MU.register(con, handle, "work", r["ticket_gid"], track_ws_set=True)
    return handle
