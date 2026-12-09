"""Runtime invariant checker (`tp doctor`) and periodic tick health guard."""
from __future__ import annotations

from collections import Counter
from collections.abc import Callable, Mapping, Sequence
from dataclasses import asdict, dataclass, field
import os
import sqlite3
from typing import Any, Literal, cast

from . import milestone_state as M
from . import notifications as N
from . import runner as R
from .domain import DONE_STAGES, PRState, RunState, Stage, is_milestone_gid
from .effects import active_clock
from .integrations.github import gh_json
from .staging import compute_stage
from .storage.queries import latest_run, repo_paths, run_pr
from .storage.records import event, meta_get, meta_set, now  # pyright: ignore[reportUnknownVariableType]

DOCTOR_INTERVAL_MIN = 5

Severity = Literal["error", "warning"]
WorktreeLister = Callable[[Sequence[tuple[str, str]]], list[dict[str, Any]]]
PrFetcher = Callable[[str, int], dict[str, Any] | None]


def _empty_details() -> dict[str, Any]:
    return {}


@dataclass(frozen=True, slots=True)
class DoctorFinding:
    code: str
    severity: Severity
    message: str
    ticket_gid: str | None = None
    run_id: int | None = None
    pr_url: str | None = None
    repo: str | None = None
    details: dict[str, Any] = field(default_factory=_empty_details)

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


@dataclass(frozen=True, slots=True)
class DoctorReport:
    checked_at: str
    ok: bool
    summary: dict[str, int]
    findings: tuple[DoctorFinding, ...]
    counts_by_severity: dict[str, int]
    counts_by_code: dict[str, int]

    def to_dict(self) -> dict[str, Any]:
        return {
            "checked_at": self.checked_at,
            "ok": self.ok,
            "summary": dict(self.summary),
            "counts_by_severity": dict(self.counts_by_severity),
            "counts_by_code": dict(self.counts_by_code),
            "findings": [f.to_dict() for f in self.findings],
        }


def _default_pr_fetcher(github: str, number: int) -> dict[str, Any] | None:
    try:
        res = gh_json(
            ["pr", "view", str(number), "--repo", github, "--json", "state,headRefOid,baseRefName"]
        )
        return cast(dict[str, Any], res) if isinstance(res, dict) else None
    except Exception:  # noqa: BLE001
        return None


def _default_worktree_lister(repos: Sequence[tuple[str, str]]) -> list[dict[str, Any]]:
    return cast(list[dict[str, Any]], R.worktrees(list(repos)))  # pyright: ignore[reportUnknownMemberType]


def _prod_pr_for_ticket(con: sqlite3.Connection, t: sqlite3.Row) -> sqlite3.Row | None:
    r = latest_run(con, str(t["gid"]))
    if not r or r["state"] == RunState.ABANDONED.value:
        return None
    pr = run_pr(con, int(r["id"]))
    if not pr:
        return None
    if pr["prod_at"] or pr["release_id"] is not None:
        return pr
    if pr["state"] == PRState.MERGED.value and (pr["base"] or "").startswith(M.PREFIX):
        mpr = M.carrying_pr(con, t, pr)
        if mpr and (mpr["prod_at"] or mpr["release_id"] is not None):
            return mpr
    return None


def _check_ticket_invariants(con: sqlite3.Connection, findings: list[DoctorFinding]) -> None:
    done_values = {s.value for s in DONE_STAGES}
    tickets = con.execute("SELECT * FROM tickets ORDER BY gid").fetchall()
    for t in tickets:
        gid = str(t["gid"])
        key = str(t["key"] or gid)
        stage_val = cast(str | None, t["stage"])
        completed = bool(t["completed"])
        done_at = t["done_at"]
        prod_pr = _prod_pr_for_ticket(con, t)

        if stage_val == Stage.DONE.value and not completed and prod_pr is None:
            findings.append(
                DoctorFinding(
                    code="done_without_prod_or_completed",
                    severity="error",
                    message=f"{key}: stage='done'이지만 completed=0이고 prod_at/release_id 근거가 없어요",
                    ticket_gid=gid,
                    details={"stage": stage_val, "completed": 0},
                )
            )

        if stage_val != Stage.DONE.value:
            is_next_round = False
            if not completed and prod_pr is not None and is_milestone_gid(gid):
                r_latest = latest_run(con, gid)
                live_r = r_latest if r_latest and r_latest["state"] != RunState.ABANDONED.value else None
                live_pr = run_pr(con, int(live_r["id"])) if live_r else None
                is_next_round = bool(M.stage(con, t, live_pr))
            if completed or (prod_pr is not None and not is_next_round):
                findings.append(
                    DoctorFinding(
                        code="prod_or_completed_not_done",
                        severity="error",
                        message=f"{key}: prod_at/completed 완료 근거가 있는데 stage='{stage_val}'에요",
                        ticket_gid=gid,
                        pr_url=str(prod_pr["url"]) if prod_pr is not None else None,
                        details={"stage": stage_val, "completed": int(completed)},
                    )
                )

        if stage_val is not None:
            is_done_stage = stage_val in done_values
            if is_done_stage != bool(done_at):
                findings.append(
                    DoctorFinding(
                        code="done_at_mismatch",
                        severity="warning",
                        message=f"{key}: stage='{stage_val}'와 done_at={done_at!r}가 불일치해요",
                        ticket_gid=gid,
                        details={"stage": stage_val, "done_at": done_at},
                    )
                )

        expected_stage = compute_stage(con, t).value
        if stage_val != expected_stage:
            findings.append(
                DoctorFinding(
                    code="stage_drift",
                    severity="warning",
                    message=f"{key}: 저장된 stage='{stage_val}'와 계산된 stage='{expected_stage}'가 달라요",
                    ticket_gid=gid,
                    details={"stored_stage": stage_val, "expected_stage": expected_stage},
                )
            )


def _check_duplicate_active_runs(con: sqlite3.Connection, findings: list[DoctorFinding]) -> None:
    rows = con.execute(
        """SELECT r.ticket_gid, COALESCE(t.key, r.ticket_gid) AS tkey, COUNT(*) AS cnt,
                  GROUP_CONCAT(r.id) AS run_ids
           FROM runs r LEFT JOIN tickets t ON t.gid = r.ticket_gid
           WHERE r.state = 'active' AND r.ticket_gid IS NOT NULL
           GROUP BY r.ticket_gid HAVING COUNT(*) > 1
           ORDER BY r.ticket_gid"""
    ).fetchall()
    for row in rows:
        run_ids = [int(x) for x in str(row["run_ids"]).split(",") if x]
        findings.append(
            DoctorFinding(
                code="duplicate_active_runs",
                severity="error",
                message=f"{row['tkey']}: active run이 {row['cnt']}개 중복 존재해요 (runs={run_ids})",
                ticket_gid=str(row["ticket_gid"]),
                run_id=run_ids[-1] if run_ids else None,
                details={"run_ids": run_ids, "count": int(row["cnt"])},
            )
        )


def _check_runs_prs_and_worktrees(
    con: sqlite3.Connection,
    findings: list[DoctorFinding],
    *,
    check_worktrees: bool,
    check_prs: bool,
    worktree_lister: WorktreeLister | None,
    pr_fetcher: PrFetcher | None,
) -> dict[str, int]:
    active_runs = con.execute(
        """SELECT r.*, rp.github AS repo_github, rp.path AS repo_path, t.key AS ticket_key
           FROM runs r
           LEFT JOIN repos rp ON rp.name = r.repo
           LEFT JOIN tickets t ON t.gid = r.ticket_gid
           WHERE r.state = 'active'
           ORDER BY r.id"""
    ).fetchall()

    for r in active_runs:
        pr = run_pr(con, int(r["id"]))
        if pr and pr["state"] in (PRState.MERGED.value, PRState.CLOSED.value):
            findings.append(
                DoctorFinding(
                    code="db_pr_run_state_mismatch",
                    severity="error",
                    message=(
                        f"{r['ticket_key'] or r['ticket_gid']}: run #{r['id']}가 active인데 "
                        f"PR #{pr['number']}는 {pr['state']} 상태예요"
                    ),
                    ticket_gid=cast(str | None, r["ticket_gid"]),
                    run_id=int(r["id"]),
                    pr_url=str(pr["url"]),
                    repo=cast(str | None, r["repo"]),
                    details={"pr_state": str(pr["state"]), "run_state": str(r["state"])},
                )
            )

    listed_wt_count = 0
    if check_worktrees:
        repos = repo_paths(con)
        lister = _default_worktree_lister if worktree_lister is None else worktree_lister
        listed = lister(repos) if repos else []
        listed_wt_count = len(listed)
        by_real_path: dict[str, dict[str, Any]] = {}
        for wt in listed:
            raw_p = wt.get("path")
            if isinstance(raw_p, str) and raw_p:
                by_real_path[os.path.realpath(raw_p)] = wt

        for r in active_runs:
            wt_path = cast(str | None, r["worktree_path"])
            if not wt_path:
                findings.append(
                    DoctorFinding(
                        code="db_worktree_missing",
                        severity="error",
                        message=f"{r['ticket_key'] or r['ticket_gid']}: active run #{r['id']}에 worktree_path가 없어요",
                        ticket_gid=cast(str | None, r["ticket_gid"]),
                        run_id=int(r["id"]),
                        repo=cast(str | None, r["repo"]),
                    )
                )
                continue
            real_p = os.path.realpath(wt_path)
            wt_info = by_real_path.get(real_p)
            if wt_info is None and not os.path.isdir(real_p):
                findings.append(
                    DoctorFinding(
                        code="db_worktree_missing",
                        severity="error",
                        message=f"{r['ticket_key'] or r['ticket_gid']}: active run #{r['id']}의 worktree가 디스크에 없어요 ({wt_path})",
                        ticket_gid=cast(str | None, r["ticket_gid"]),
                        run_id=int(r["id"]),
                        repo=cast(str | None, r["repo"]),
                        details={"worktree_path": wt_path},
                    )
                )
            elif wt_info is not None:
                actual_branch = str(wt_info.get("branch") or "").replace("refs/heads/", "")
                db_branch = str(r["branch"] or "").replace("refs/heads/", "")
                if actual_branch and db_branch and actual_branch != db_branch:
                    findings.append(
                        DoctorFinding(
                            code="db_worktree_branch_mismatch",
                            severity="warning",
                            message=(
                                f"{r['ticket_key'] or r['ticket_gid']}: run #{r['id']} DB 브랜치({db_branch})와 "
                                f"실제 worktree 브랜치({actual_branch})가 달라요"
                            ),
                            ticket_gid=cast(str | None, r["ticket_gid"]),
                            run_id=int(r["id"]),
                            repo=cast(str | None, r["repo"]),
                            details={"db_branch": db_branch, "actual_branch": actual_branch},
                        )
                    )

        known_live_paths: set[str] = set()
        for row in con.execute(
            "SELECT worktree_path FROM runs WHERE removed_at IS NULL AND worktree_path IS NOT NULL AND worktree_path != ''"
        ):
            raw_wt = str(row["worktree_path"])
            if raw_wt:
                known_live_paths.add(os.path.realpath(raw_wt))
        pending_paths: set[str] = set()
        for row in con.execute("SELECT k FROM meta WHERE k LIKE 'dispatch_pending:%'"):
            p = str(row["k"]).removeprefix("dispatch_pending:")
            if p:
                pending_paths.add(os.path.realpath(p))

        for real_p, wt in sorted(by_real_path.items()):
            if real_p not in known_live_paths and real_p not in pending_paths:
                findings.append(
                    DoctorFinding(
                        code="orphan_worktree",
                        severity="warning",
                        message=f"{wt.get('repo') or '?'}: DB 활성 실행과 연결되지 않은 고아 worktree가 있어요 ({wt.get('path')})",
                        repo=cast(str | None, wt.get("repo")),
                        details={"worktree_path": wt.get("path"), "branch": wt.get("branch")},
                    )
                )

    if check_prs:
        fetcher = _default_pr_fetcher if pr_fetcher is None else pr_fetcher
        open_prs = con.execute(
            """SELECT p.*, t.key AS ticket_key FROM prs p
               LEFT JOIN tickets t ON t.gid = p.ticket_gid
               WHERE p.state = 'OPEN' AND p.github IS NOT NULL AND p.number IS NOT NULL
               ORDER BY p.url"""
        ).fetchall()
        for p in open_prs:
            live = fetcher(str(p["github"]), int(p["number"]))
            if not live:
                continue
            gh_state = cast(str | None, live.get("state"))
            gh_sha = cast(str | None, live.get("headRefOid"))
            if gh_state and gh_state != str(p["state"]):
                findings.append(
                    DoctorFinding(
                        code="db_pr_github_mismatch",
                        severity="error",
                        message=f"{p['ticket_key'] or p['ticket_gid']}: PR #{p['number']} DB state={p['state']} != GitHub {gh_state}",
                        ticket_gid=cast(str | None, p["ticket_gid"]),
                        run_id=cast(int | None, p["run_id"]),
                        pr_url=str(p["url"]),
                        repo=cast(str | None, p["repo"]),
                        details={"db_state": p["state"], "github_state": gh_state},
                    )
                )
            elif gh_sha and p["head_sha"] and gh_sha != str(p["head_sha"]):
                findings.append(
                    DoctorFinding(
                        code="db_pr_github_mismatch",
                        severity="warning",
                        message=f"{p['ticket_key'] or p['ticket_gid']}: PR #{p['number']} DB head_sha({str(p['head_sha'])[:7]}) != GitHub({gh_sha[:7]})",
                        ticket_gid=cast(str | None, p["ticket_gid"]),
                        run_id=cast(int | None, p["run_id"]),
                        pr_url=str(p["url"]),
                        repo=cast(str | None, p["repo"]),
                        details={"db_head_sha": p["head_sha"], "github_head_sha": gh_sha},
                    )
                )

    return {"active_runs": len(active_runs), "worktrees_checked": listed_wt_count}


def _check_sqlite_and_releases(con: sqlite3.Connection, findings: list[DoctorFinding]) -> None:
    fk_rows = con.execute("PRAGMA foreign_key_check").fetchall()
    if fk_rows:
        findings.append(
            DoctorFinding(
                code="sqlite_integrity",
                severity="error",
                message=f"SQLite foreign_key_check 위반 {len(fk_rows)}건",
                details={"violations": [tuple(r) for r in fk_rows[:10]]},
            )
        )
    qc = con.execute("PRAGMA quick_check").fetchone()
    if not qc or str(qc[0]).lower() != "ok":
        findings.append(
            DoctorFinding(
                code="sqlite_integrity",
                severity="error",
                message=f"SQLite quick_check 실패: {qc[0] if qc else 'unknown'}",
            )
        )

    dup_releases = con.execute(
        """SELECT repo, COUNT(*) AS cnt, GROUP_CONCAT(id) AS ids
           FROM releases
           WHERE repo != '' AND (mode IS NULL OR mode != 'preview') AND status IN ('running', 'deploying')
           GROUP BY repo HAVING COUNT(*) > 1"""
    ).fetchall()
    for row in dup_releases:
        ids = [int(x) for x in str(row["ids"]).split(",") if x]
        findings.append(
            DoctorFinding(
                code="release_active_duplicate",
                severity="warning",
                message=f"{row['repo']}: 동시 진행 중인 release 행이 {row['cnt']}개예요 (ids={ids})",
                repo=str(row["repo"]),
                details={"release_ids": ids},
            )
        )


def check_all(
    con: sqlite3.Connection,
    *,
    check_worktrees: bool = True,
    check_prs: bool = False,
    worktree_lister: WorktreeLister | None = None,
    pr_fetcher: PrFetcher | None = None,
) -> DoctorReport:
    """Run all runtime invariant checks against the SQLite DB (and optionally worktrees/GitHub PRs)."""
    findings: list[DoctorFinding] = []
    _check_ticket_invariants(con, findings)
    _check_duplicate_active_runs(con, findings)
    wt_stats = _check_runs_prs_and_worktrees(
        con,
        findings,
        check_worktrees=check_worktrees,
        check_prs=check_prs,
        worktree_lister=worktree_lister,
        pr_fetcher=pr_fetcher,
    )
    _check_sqlite_and_releases(con, findings)

    sev_counts = dict(Counter(f.severity for f in findings))
    code_counts = dict(Counter(f.code for f in findings))
    error_count = sev_counts.get("error", 0)
    warning_count = sev_counts.get("warning", 0)
    ticket_count = int(con.execute("SELECT COUNT(*) FROM tickets").fetchone()[0])

    return DoctorReport(
        checked_at=now(),
        ok=error_count == 0,
        summary={
            "tickets": ticket_count,
            "active_runs": wt_stats["active_runs"],
            "worktrees_checked": wt_stats["worktrees_checked"],
            "errors": error_count,
            "warnings": warning_count,
        },
        findings=tuple(findings),
        counts_by_severity={"error": error_count, "warning": warning_count},
        counts_by_code=code_counts,
    )


def _error_fingerprint(findings: Sequence[DoctorFinding]) -> list[list[Any]]:
    return sorted(
        [f.code, f.ticket_gid or "", f.run_id or 0, f.pr_url or "", f.repo or ""]
        for f in findings
        if f.severity == "error"
    )


def notify_findings(con: sqlite3.Connection, report: DoctorReport) -> bool:
    """Record an event and urgent inbox alert when new/changed error invariants appear."""
    fp = _error_fingerprint(report.findings)
    prev_fp = meta_get(con, "doctor_last_fingerprint")  # pyright: ignore[reportUnknownMemberType]
    if not fp:
        if prev_fp:
            con.execute(
                "UPDATE notifications SET read_at=? WHERE kind='doctor_alert' AND read_at IS NULL",
                (now(),),
            )
            event(con, "doctor_recovered", "tp doctor: 런타임 불변식 오류가 모두 해소됐어요")
            meta_set(con, "doctor_last_fingerprint", [])  # pyright: ignore[reportUnknownMemberType]
        return False

    if fp == prev_fp:
        return False

    errors = [f for f in report.findings if f.severity == "error"]
    preview = "\n".join(f"- [{f.code}] {f.message}" for f in errors[:5])
    if len(errors) > 5:
        preview += f"\n…외 {len(errors) - 5}건"
    title = f"[doctor] 런타임 불변식 오류 {len(errors)}건 탐지"
    event(
        con,
        "doctor",
        title,
        data={
            "errors": len(errors),
            "warnings": report.summary["warnings"],
            "codes": report.counts_by_code,
        },
    )
    con.execute(
        "UPDATE notifications SET read_at=? WHERE kind='doctor_alert' AND read_at IS NULL",
        (now(),),
    )
    N.add(con, "doctor_alert", title, preview, "#events", priority="urgent")  # pyright: ignore[reportUnknownMemberType]
    meta_set(con, "doctor_last_fingerprint", fp)  # pyright: ignore[reportUnknownMemberType]
    return True


def periodic_check(
    con: sqlite3.Connection,
    *,
    interval_min: int = DOCTOR_INTERVAL_MIN,
    now_ts: float | None = None,
    force: bool = False,
    check_worktrees: bool = True,
    worktree_lister: WorktreeLister | None = None,
) -> DoctorReport | None:
    """Run invariant checks at most once every `interval_min` minutes during regular ticks."""
    cur_ts = active_clock().time() if now_ts is None else float(now_ts)
    last_raw = meta_get(con, "doctor_last_check")  # pyright: ignore[reportUnknownMemberType]
    last_map = cast(Mapping[str, Any], last_raw) if isinstance(last_raw, Mapping) else None
    ts_val = last_map.get("ts_epoch") if last_map is not None else None
    last_ts = float(ts_val) if isinstance(ts_val, (int, float)) else None
    if not force and last_ts is not None and (cur_ts - last_ts) < interval_min * 60:
        return None

    report = check_all(con, check_worktrees=check_worktrees, worktree_lister=worktree_lister)
    notify_findings(con, report)
    meta_set(  # pyright: ignore[reportUnknownMemberType]
        con,
        "doctor_last_check",
        {"ts_epoch": cur_ts, "checked_at": report.checked_at, "ok": report.ok, "summary": report.summary},
    )
    return report


def format_report(report: DoctorReport) -> str:
    """Format a human-readable CLI summary for `tp doctor`."""
    status = "OK" if report.ok else "ERROR"
    lines = [
        (
            f"tp doctor: {status} (tickets={report.summary['tickets']}, "
            f"active_runs={report.summary['active_runs']}, "
            f"errors={report.summary['errors']}, warnings={report.summary['warnings']})"
        )
    ]
    for f in report.findings:
        lines.append(f"  [{f.severity.upper()}] {f.code}: {f.message}")
    return "\n".join(lines)
