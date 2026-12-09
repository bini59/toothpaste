"""Release configuration helpers, approval gate checks, and AWS/GitHub CLI wrappers."""
from __future__ import annotations

import json
import os
import sqlite3
import subprocess
from collections.abc import Mapping, Sequence
from datetime import datetime, timedelta
from typing import Any, cast
from zoneinfo import ZoneInfo

from . import checks as K
from . import milestone_state as M
from .config_runtime import repo_rules, settings
from .domain import (
    PRState,
    ReviewVerdict,
    TicketSource,
    is_milestone_gid,
    review_overridden,
    ticket_source,
)
from .effects import active_clock
from .proc import run
from .project_layout import staged_by_repo, staged_pr_urls
from .storage.queries import latest_run, run_pr

__all__ = [
    "CONFLICT_MSG",
    "NO_AI_OK",
    "_aws",
    "_execution_for",
    "_gh",
    "_tz",
    "approval_target",
    "cfg",
    "deploy_timeout_min",
    "next_release_at",
    "staged_by_repo",
    "staged_pr_urls",
    "staging_branch",
]

NO_AI_OK = "최신 커밋에 AI '괜찮음' 판정이 없어요"
CONFLICT_MSG = "{branch}와 충돌해요. 충돌을 풀고 재리뷰를 받은 뒤 다시 승인해 주세요"


def cfg() -> dict[str, Any]:
    return cast(dict[str, Any], settings()["release"])


def _tz() -> ZoneInfo:
    return ZoneInfo(str(cfg().get("timezone", "Asia/Seoul")))


def _gh(args: Sequence[str], cwd: str | None = None, timeout: int = 180) -> subprocess.CompletedProcess[str]:
    return run(["gh", *args], cwd=cwd, timeout=timeout)


def _aws(args: Sequence[str]) -> dict[str, Any]:
    env = {k: v for k, v in os.environ.items() if k not in ("PYTHONHOME", "PYTHONPATH")}  # aws CLI ships its own Python
    p = run(["aws", *args, "--region", "us-east-1", "--output", "json"], timeout=120, env=env)
    return cast(dict[str, Any], json.loads(p.stdout or "{}"))


def next_release_at(t: datetime | None = None) -> datetime:
    c = cfg()
    cur = t or active_clock().now(_tz())
    hh, mm = map(int, str(c["at"]).split(":"))
    d = cur.replace(hour=hh, minute=mm, second=0, microsecond=0)
    if d <= cur:
        d += timedelta(days=1)
    while d.weekday() not in c["weekdays"]:
        d += timedelta(days=1)
    return d


def staging_branch(repo: str | None) -> str | None:
    rr = repo_rules(repo) if repo else None
    return str(rr["staging"]["branch"]) if rr and rr["staging"] and "staging" in rr["modes"] else None


def approval_target(
    con: sqlite3.Connection,
    t: Mapping[str, Any] | sqlite3.Row,
) -> tuple[sqlite3.Row | None, str | None]:
    """Return (pr, error). Shared by the dashboard (validation) and the host merge."""
    gid = str(t["gid"])
    if ticket_source(gid) == TicketSource.NOTION and t["milestone_error"]:
        return None, str(t["milestone_error"])
    r = latest_run(con, gid)
    pr = run_pr(con, int(r["id"])) if r else None
    if not pr or pr["state"] != PRState.OPEN:
        return None, "열린 PR이 없어요"
    repo = str(pr["repo"])
    if err := M.staging_config_error(t, repo):
        return None, err
    stg = staging_branch(repo)
    if not stg:
        return None, f"{repo}는 staging 머지를 쓰지 않아요 (배포 규칙)"
    # a milestone subtask merges into its milestone branch (milestone.py), everything else into staging
    ms = M.base_for(t, repo)
    want = ms if ms and ms.startswith(M.PREFIX) else stg
    if pr["base"] != want:
        return None, f"PR base가 {pr['base'] or '?'}예요 ({want}만 가능)"
    if is_milestone_gid(gid):
        busy = M.unfinished(con, str(t["parent_gid"]))
        if busy:
            return None, (
                f"하위작업 {len(busy)}개가 아직 진행 중이에요 ({', '.join(s['key'] for s in busy[:3])}). "
                "모두 마일스톤에 들어오면 다시 승인해 주세요"
            )
        if not t["ms_done_at"]:
            return None, "마일스톤 화면에서 '마일스톤 작업 완료'를 먼저 눌러 주세요"
    # the AI review of the head; a tp check failure (source='check') is the check gate's business below
    rv = con.execute(
        "SELECT verdict FROM reviews WHERE pr_url=? AND head_sha=? AND source IS NULL ORDER BY id DESC LIMIT 1",
        (pr["url"], pr["head_sha"]),
    ).fetchone()
    if not rv or rv["verdict"] != ReviewVerdict.APPROVE and not review_overridden(t, pr):
        return None, NO_AI_OK
    if pr["mergeable"] == "CONFLICTING":
        return None, CONFLICT_MSG.format(branch=want)
    # tp's own checks on the head (checks.py); repos without checks are not gated. Kept last: request_approval
    # lets the owner override exactly this error with a reason.
    override_sha: Any = t.get("check_override_sha") if isinstance(t, Mapping) else (
        t["check_override_sha"] if "check_override_sha" in t.keys() else None
    )
    err: Any = K.gate_error(con, pr, override_sha=override_sha)  # pyright: ignore[reportUnknownMemberType]
    if err:
        return None, str(err)
    return pr, None


def _execution_for(pipeline: str, sha: str) -> dict[str, Any] | None:
    ex = _aws(["codepipeline", "list-pipeline-executions", "--pipeline-name", pipeline, "--max-items", "10"])
    for e in cast(Sequence[dict[str, Any]], ex.get("pipelineExecutionSummaries", [])):
        if any(s.get("revisionId") == sha for s in e.get("sourceRevisions", [])):
            return e
    return None


def deploy_timeout_min() -> int:
    return int(settings().get("deploy", {}).get("deploy_timeout_min", 45))
