"""Live model evaluation scorecard over completed agent runs, reviews, checks, and findings."""

from __future__ import annotations

import re
import sqlite3
import time
from collections import defaultdict
from collections.abc import Callable
from datetime import datetime, timedelta, timezone
from statistics import mean
from typing import Any, cast

from .agents import timestamp
from .domain import is_milestone_gid
from .metrics import INTERVENTIONS
from .metrics import _reported_block as _metrics_reported_block  # pyright: ignore[reportPrivateUsage, reportUnknownVariableType]
from .metrics_usage import _review_windows as _usage_review_windows  # pyright: ignore[reportPrivateUsage, reportUnknownVariableType]
from .metrics_usage import review_saves as _usage_review_saves  # pyright: ignore[reportUnknownVariableType]
from .milestone_attribution import attribute_milestone_work, is_unflagged_blocked_review

_reported_block_fn = cast(Callable[[str], bool], _metrics_reported_block)
_review_windows_fn = cast(
    Callable[..., tuple[tuple[float, ...], tuple[str, ...]] | tuple[list[Any], list[Any]]],
    _usage_review_windows,
)
_review_saves_fn = cast(Callable[[sqlite3.Connection], Any], _usage_review_saves)

ROLES = ("work", "review")
DEFAULT_DAYS = 30
MAX_DAYS = 3650
LOW_SAMPLE_THRESHOLD = 15

_UTC = timezone.utc
_OK_CHECKS = frozenset({"pass", "flaky"})
_FAIL_CHECKS = frozenset({"fail", "timeout"})
_EVAL_CHECKS = _OK_CHECKS | _FAIL_CHECKS
_OK_CI_CONCLUSIONS = frozenset({"success", "neutral", "skipped"})
_FAIL_CI_CONCLUSIONS = frozenset({"failure", "timed_out", "action_required"})
_IGNORED_CI_CONCLUSIONS = frozenset({"cancelled"})
_SHA7_RE = re.compile(r"\(([0-9a-f]{7,40})\)")

_WORK_AXES: tuple[dict[str, Any], ...] = (
    {
        "key": "quality",
        "label": "1회 통과",
        "weight": 0.30,
        "direction": "higher",
        "metric": "first_pass_rate",
        "method": "rate",
    },
    {
        "key": "autonomy",
        "label": "자율성",
        "weight": 0.20,
        "direction": "higher",
        "metric": "intervention_rate",
        "method": "inverse_rate",
    },
    {
        "key": "ci",
        "label": "CI 통과",
        "weight": 0.20,
        "direction": "higher",
        "metric": "ci_pass_rate",
        "method": "rate",
    },
    {
        "key": "speed",
        "label": "속도",
        "weight": 0.15,
        "direction": "lower",
        "metric": "duration_s_mean",
        "method": "min_ratio",
    },
    {
        "key": "efficiency",
        "label": "토큰 효율",
        "weight": 0.15,
        "direction": "lower",
        "metric": "new_tokens_mean",
        "method": "min_ratio",
    },
)

_REVIEW_AXES: tuple[dict[str, Any], ...] = (
    {
        "key": "precision",
        "label": "정밀도",
        "weight": 0.30,
        "direction": "lower",
        "metric": "override_rate",
        "method": "inverse_rate",
    },
    {
        "key": "recall",
        "label": "검출률",
        "weight": 0.30,
        "direction": "lower",
        "metric": "miss_rate",
        "method": "inverse_rate",
    },
    {
        "key": "depth",
        "label": "지적 밀도",
        "weight": 0.15,
        "direction": "higher",
        "metric": "findings_per_review",
        "method": "max_ratio",
    },
    {
        "key": "speed",
        "label": "속도",
        "weight": 0.10,
        "direction": "lower",
        "metric": "duration_s_mean",
        "method": "min_ratio",
    },
    {
        "key": "efficiency",
        "label": "토큰 효율",
        "weight": 0.15,
        "direction": "lower",
        "metric": "new_tokens_mean",
        "method": "min_ratio",
    },
)

_FORMULAS: dict[str, str] = {
    "work": (
        "5축 0~100 정규화 가중 평균 (결측 축은 가중치 재정규화): "
        "1회 통과(0.30)=first_pass_rate×100, 자율성(0.20)=(1-intervention_rate)×100, "
        "CI 통과(0.20)=ci_pass_rate×100, 속도(0.15)=100×min(duration_s_mean)/duration_s_mean, "
        "토큰 효율(0.15)=100×min(new_tokens_mean)/new_tokens_mean. "
        "신규 토큰=input+cache_write+output. "
        "마일스톤(ms:) 티켓은 표본(n)에서 빼고, 마일스톤 반려와 수정 토큰·시간은 변경 파일·줄 기준 책임 하위 티켓"
        "(또는 문제를 만든 마일스톤 수정 모델)에 집계(티켓당 실패 1회, 책임 티켓이 여럿이면 비용 균등 분배, "
        "공동·통합 비용·미확인은 별도 집계). 리뷰 지적이 없는 blocked는 1회 통과 실패에서 제외. "
        f"표본 부족 기준: n < {LOW_SAMPLE_THRESHOLD}."
    ),
    "review": (
        "5축 0~100 정규화 가중 평균 (결측 축은 가중치 재정규화): "
        "정밀도(0.30)=(1-override_rate)×100, 검출률(0.30)=(1-miss_rate)×100, "
        "지적 밀도(0.15)=100×findings_per_review/max(findings_per_review), "
        "속도(0.10)=100×min(duration_s_mean)/duration_s_mean, "
        "토큰 효율(0.15)=100×min(new_tokens_mean)/new_tokens_mean. "
        f"신규 토큰=input+cache_write+output. 표본 부족 기준: n < {LOW_SAMPLE_THRESHOLD}."
    ),
}

ComboKey = tuple[str | None, str | None, str | None, bool | None]


def _ts(value: object) -> float | None:
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        return float(value)
    if isinstance(value, str):
        return timestamp(value)
    return None


def _iso(at: float) -> str:
    return datetime.fromtimestamp(at, _UTC).isoformat()


def _is_human_block(body: object) -> bool:
    return bool(_reported_block_fn(body if isinstance(body, str) else ""))


def _combo_of(row: sqlite3.Row) -> ComboKey:
    tool_raw = row["tool"]
    model_raw = row["model"]
    effort_raw = row["effort"]
    ultra_raw = row["ultracode"]
    tool = str(tool_raw) if isinstance(tool_raw, str) and tool_raw else None
    model = str(model_raw) if isinstance(model_raw, str) and model_raw else None
    effort = str(effort_raw) if isinstance(effort_raw, str) and effort_raw else None
    if ultra_raw is None:
        ultracode: bool | None = None
    else:
        ultracode = bool(ultra_raw)
    return (tool, model, effort, ultracode)


def _combo_key(combo: ComboKey) -> str:
    tool, model, effort, ultracode = combo
    ultra_str = "na" if ultracode is None else ("1" if ultracode else "0")
    return f"{tool or 'unknown'}/{model or 'default'}/{effort or 'default'}/{ultra_str}"


def _combo_label(combo: ComboKey) -> str:
    tool, model, effort, ultracode = combo
    head = tool or "unknown"
    detail = "/".join(part for part in (model, effort) if part)
    parts = [head]
    if detail:
        parts.append(detail)
    else:
        parts.append("(default)")
    if ultracode:
        parts.append("ultracode")
    return " ".join(parts)


def _new_tokens(row: sqlite3.Row) -> int | None:
    inp = row["input_tokens"]
    cw = row["cache_write_tokens"]
    out = row["output_tokens"]
    if inp is None or cw is None or out is None:
        return None
    return int(inp) + int(cw) + int(out)


def _round_rate(num: int, den: int) -> float | None:
    return round(num / den, 4) if den > 0 else None


def _round_mean(values: list[float], digits: int = 1) -> float | None:
    return round(float(mean(values)), digits) if values else None


def parse_days(raw: str | int | None) -> int | str:
    """Parse days parameter: positive integer (1..MAX_DAYS) or 'all'."""
    if raw is None or raw == "":
        return DEFAULT_DAYS
    if isinstance(raw, bool):
        raise ValueError(f"기간은 1~{MAX_DAYS}일 또는 all이어야 해요")
    if isinstance(raw, int):
        if 1 <= raw <= MAX_DAYS:
            return raw
        raise ValueError(f"기간은 1~{MAX_DAYS}일 또는 all이어야 해요")
    text = raw.strip().lower()
    if text == "all":
        return "all"
    try:
        val = int(text)
    except ValueError as exc:
        raise ValueError(f"기간은 1~{MAX_DAYS}일 또는 all이어야 해요") from exc
    if not 1 <= val <= MAX_DAYS:
        raise ValueError(f"기간은 1~{MAX_DAYS}일 또는 all이어야 해요")
    return val


def _in_window(ts: float | None, start: float | None, end: float) -> bool:
    if ts is None:
        return False
    if start is not None and ts < start:
        return False
    return ts < end


def _latest_ci_head_status(con: sqlite3.Connection) -> dict[tuple[str, int, str], list[str]]:
    """Map (repo, pr_number, head_sha) to latest-attempt conclusions per workflow from metric_ci_runs."""
    latest: dict[tuple[str, int, str, str], tuple[tuple[float, int, int], str]] = {}
    for row in con.execute(
        """SELECT repo, pr_number, head_sha, workflow, run_id, run_attempt, updated_at, conclusion
           FROM metric_ci_runs
           WHERE repo IS NOT NULL AND pr_number IS NOT NULL AND head_sha IS NOT NULL
             AND conclusion IS NOT NULL"""
    ):
        conclusion = str(row["conclusion"]).lower()
        if conclusion in _IGNORED_CI_CONCLUSIONS:
            continue
        repo = str(row["repo"])
        pr_num = int(row["pr_number"])
        sha = str(row["head_sha"])
        wf = str(row["workflow"] or "")
        run_id = int(row["run_id"] or 0)
        attempt = int(row["run_attempt"] or 0)
        updated_raw = row["updated_at"]
        updated = float(updated_raw) if isinstance(updated_raw, (int, float)) else 0.0
        order_key = (updated, run_id, attempt)
        key = (repo, pr_num, sha, wf)
        prev = latest.get(key)
        if prev is None or order_key > prev[0]:
            latest[key] = (order_key, conclusion)
    out: dict[tuple[str, int, str], list[str]] = defaultdict(list)
    for (repo, pr_num, sha, _wf), (_order_key, conclusion) in latest.items():
        out[(repo, pr_num, sha)].append(conclusion)
    return out


def _interventions(con: sqlite3.Connection) -> set[str]:
    """Ticket gids that experienced a human intervention or human-reported blocked status."""
    hit: set[str] = set()
    placeholders = ",".join("?" for _ in INTERVENTIONS)
    for row in con.execute(
        f"SELECT kind, ticket_gid, message FROM events WHERE ticket_gid IS NOT NULL AND kind IN ({placeholders})",
        INTERVENTIONS,
    ):
        kind = str(row["kind"])
        gid = str(row["ticket_gid"])
        msg = str(row["message"] or "")
        if kind == "reply" and msg.endswith("answer cleared"):
            continue
        hit.add(gid)
    for row in con.execute(
        """SELECT ticket_gid, body FROM notifications WHERE kind='blocked' AND ticket_gid IS NOT NULL
           UNION ALL
           SELECT r.ticket_gid, r.ws_comment FROM runs r
           LEFT JOIN metric_agent_runs a ON a.handle=r.terminal
           WHERE r.ticket_gid IS NOT NULL AND r.ws_status='todo'
             AND (r.block_reason IS NOT NULL OR upper(r.ws_comment) LIKE 'BLOCKED%')
             AND a.has_ws_set IS NULL"""
    ):
        if _is_human_block(row["body"]):
            hit.add(str(row["ticket_gid"]))
    return hit


def _rework_caps(con: sqlite3.Connection) -> set[tuple[str, int, float]]:
    caps: set[tuple[str, int, float]] = set()
    for row in con.execute("SELECT ticket_gid, ts, message FROM events WHERE kind='rework_cap' AND ticket_gid IS NOT NULL"):
        at = _ts(row["ts"])
        msg = str(row["message"] or "")
        match = re.search(r"PR #(\d+)", msg)
        if at is not None and match is not None:
            caps.add((str(row["ticket_gid"]), int(match.group(1)), at))
    return caps


def _aggregate_work(
    con: sqlite3.Connection,
    start: float | None,
    end: float,
) -> tuple[list[dict[str, Any]], dict[str, dict[str, Any]]]:
    # Assign each non-milestone ticket to its first work run (ORDER BY started_at IS NULL, started_at, rowid).
    # Milestone tickets (`ms:`) are excluded from sample size `n` and attributed via milestone_attribution.
    ticket_combo: dict[str, ComboKey] = {}
    ticket_first_fin: dict[str, float | None] = {}
    work_runs_by_ticket: dict[str, list[sqlite3.Row]] = defaultdict(list)
    ms_work_runs: dict[str, list[sqlite3.Row]] = defaultdict(list)

    for row in con.execute(
        """SELECT log, ticket_gid, tool, model, effort, ultracode, started_at, finished_at,
                  input_tokens, cache_write_tokens, output_tokens
           FROM metric_agent_runs
           WHERE kind='work' AND ticket_gid IS NOT NULL AND finished_at > 0
           ORDER BY started_at IS NULL, started_at, rowid"""
    ):
        gid = str(row["ticket_gid"])
        if is_milestone_gid(gid):
            ms_work_runs[gid].append(row)
            continue
        work_runs_by_ticket[gid].append(row)
        if gid not in ticket_combo:
            ticket_combo[gid] = _combo_of(row)
            fin = row["finished_at"]
            ticket_first_fin[gid] = float(fin) if isinstance(fin, (int, float)) else None

    cohort_by_combo: dict[ComboKey, list[str]] = defaultdict(list)
    for gid, combo in ticket_combo.items():
        if _in_window(ticket_first_fin[gid], start, end):
            cohort_by_combo[combo].append(gid)

    findings_by_review: dict[int, int] = {}
    for row in con.execute("SELECT review_id, COUNT(*) AS cnt FROM review_findings GROUP BY review_id"):
        findings_by_review[int(row["review_id"])] = int(row["cnt"])

    ms_adj = attribute_milestone_work(
        con,
        start=start,
        end=end,
        ms_work_runs=ms_work_runs,
        findings_by_review=findings_by_review,
    )
    unattributed_summary = {k: b.to_dict() for k, b in ms_adj.unattributed.items()}

    all_combos: list[ComboKey] = list(cohort_by_combo.keys())
    for combo in (
        *ms_adj.fix_run_failures_by_combo.keys(),
        *ms_adj.extra_tokens_by_combo.keys(),
        *ms_adj.extra_duration_by_combo.keys(),
    ):
        if combo not in cohort_by_combo and combo not in all_combos:
            all_combos.append(combo)

    if not all_combos:
        return [], unattributed_summary

    intervened = _interventions(con)
    caps = _rework_caps(con)

    prs_by_ticket: dict[str, list[sqlite3.Row]] = defaultdict(list)
    for row in con.execute("SELECT url, ticket_gid, repo, number, head_sha FROM prs WHERE ticket_gid IS NOT NULL"):
        prs_by_ticket[str(row["ticket_gid"])].append(row)

    checks_by_pr: dict[str, dict[str, list[str]]] = defaultdict(lambda: defaultdict(list))
    for row in con.execute("SELECT pr_url, head_sha, status FROM checks WHERE pr_url IS NOT NULL AND head_sha IS NOT NULL"):
        status = str(row["status"] or "")
        if status in _EVAL_CHECKS:
            checks_by_pr[str(row["pr_url"])][str(row["head_sha"])].append(status)
    ci_heads = _latest_ci_head_status(con)

    findings_by_pr: dict[str, int] = {}
    for row in con.execute("SELECT pr_url, COUNT(*) AS cnt FROM review_findings GROUP BY pr_url"):
        findings_by_pr[str(row["pr_url"])] = int(row["cnt"])

    ai_review_prs: set[str] = set()
    first_ai_verdict: dict[str, str] = {}
    reviewed_tickets: set[str] = set()
    rework_count_by_ticket: dict[str, int] = defaultdict(int)
    reworked_tickets: set[str] = set()

    for row in con.execute(
        """SELECT r.id, r.pr_url, r.ticket_gid, r.verdict, r.body, r.rework_at, r.source, r.manual, p.number
           FROM reviews r
           LEFT JOIN prs p ON p.url = r.pr_url
           ORDER BY r.id"""
    ):
        gid_raw = row["ticket_gid"]
        gid = str(gid_raw) if isinstance(gid_raw, str) and gid_raw else None
        if gid is not None and is_milestone_gid(gid):
            continue
        pr_url = str(row["pr_url"] or "")
        is_ai = row["source"] is None and not bool(row["manual"])
        if is_ai:
            if is_unflagged_blocked_review(row["verdict"], int(row["id"]), row["body"], findings_by_review):
                continue
            if pr_url:
                ai_review_prs.add(pr_url)
            if gid is not None:
                reviewed_tickets.add(gid)
                if gid not in first_ai_verdict and isinstance(row["verdict"], str):
                    first_ai_verdict[gid] = row["verdict"]
        rework_ts = _ts(row["rework_at"])
        if rework_ts is not None and gid is not None:
            pr_num = int(row["number"]) if isinstance(row["number"], int) else None
            is_cap = pr_num is not None and any((gid, pr_num, rework_ts + offset) in caps for offset in (0, 1))
            if not is_cap:
                rework_count_by_ticket[gid] += 1
                reworked_tickets.add(gid)

    results: list[dict[str, Any]] = []
    for combo in all_combos:
        gids = cohort_by_combo.get(combo, [])
        n = len(gids)
        first_pass_num = 0
        first_pass_den = 0
        rework_samples: list[float] = []
        intervened_count = 0
        ci_passed = 0
        ci_total = 0
        finding_sum = 0
        reviewed_pr_count = 0
        token_samples: list[float] = []
        dur_samples: list[float] = []

        for gid in gids:
            if gid in intervened:
                intervened_count += 1
            reworks = rework_count_by_ticket.get(gid, 0)
            ms_failed = gid in ms_adj.failed_tickets
            if gid in reviewed_tickets or gid in reworked_tickets or ms_failed:
                first_pass_den += 1
                if reworks == 0 and first_ai_verdict.get(gid) == "approve" and not ms_failed:
                    first_pass_num += 1
            prs = prs_by_ticket.get(gid, [])
            if prs or gid in reviewed_tickets or gid in reworked_tickets:
                rework_samples.append(float(reworks))

            for pr in prs:
                url = str(pr["url"])
                if url in ai_review_prs or url in findings_by_pr:
                    reviewed_pr_count += 1
                    finding_sum += findings_by_pr.get(url, 0)
                pr_heads = checks_by_pr.get(url)
                if pr_heads:
                    for statuses in pr_heads.values():
                        ci_total += 1
                        if all(s in _OK_CHECKS for s in statuses):
                            ci_passed += 1
                else:
                    repo = str(pr["repo"] or "")
                    pr_num = pr["number"]
                    head_sha = str(pr["head_sha"] or "")
                    if repo and isinstance(pr_num, int) and head_sha:
                        conclusions = ci_heads.get((repo, pr_num, head_sha))
                        if conclusions:
                            ci_total += 1
                            if all(c in _OK_CI_CONCLUSIONS for c in conclusions):
                                ci_passed += 1

            runs = work_runs_by_ticket[gid]
            tok_vals = [_new_tokens(run) for run in runs]
            if runs and all(tok is not None for tok in tok_vals):
                token_samples.append(
                    float(sum(tok for tok in tok_vals if tok is not None))
                    + ms_adj.extra_tokens_by_ticket.get(gid, 0.0)
                )
            dur_vals: list[float] = []
            for run in runs:
                r_start = run["started_at"]
                r_end = run["finished_at"]
                if isinstance(r_start, (int, float)) and isinstance(r_end, (int, float)) and r_end > r_start:
                    dur_vals.append(float(r_end) - float(r_start))
            if runs and len(dur_vals) == len(runs):
                dur_samples.append(sum(dur_vals) + ms_adj.extra_duration_by_ticket.get(gid, 0.0))

        # Apply milestone fix-run rejections attributed to this model combo.
        fix_failures = len(ms_adj.fix_run_failures_by_combo.get(combo, ()))
        if fix_failures:
            first_pass_den += fix_failures
        extra_combo_tok = ms_adj.extra_tokens_by_combo.get(combo, 0.0)
        if extra_combo_tok > 0:
            if token_samples:
                token_samples[0] += extra_combo_tok
            else:
                token_samples.append(extra_combo_tok)
        extra_combo_dur = ms_adj.extra_duration_by_combo.get(combo, 0.0)
        if extra_combo_dur > 0:
            if dur_samples:
                dur_samples[0] += extra_combo_dur
            else:
                dur_samples.append(extra_combo_dur)

        tool, model, effort, ultracode = combo
        results.append(
            {
                "key": _combo_key(combo),
                "label": _combo_label(combo),
                "tool": tool,
                "model": model,
                "effort": effort,
                "ultracode": ultracode,
                "n": n,
                "low_sample": n < LOW_SAMPLE_THRESHOLD,
                "first_pass_rate": _round_rate(first_pass_num, first_pass_den),
                "avg_rework": _round_mean(rework_samples, 3),
                "intervention_rate": _round_rate(intervened_count, n),
                "ci_pass_rate": _round_rate(ci_passed, ci_total),
                "findings_per_pr": round(finding_sum / reviewed_pr_count, 3) if reviewed_pr_count > 0 else None,
                "new_tokens_mean": _round_mean(token_samples, 1),
                "duration_s_mean": _round_mean(dur_samples, 1),
                "counts": {
                    "reviewed_tickets": first_pass_den,
                    "rework_tickets": len(rework_samples),
                    "ci_heads": ci_total,
                    "reviewed_prs": reviewed_pr_count,
                    "token_tickets": len(token_samples),
                    "duration_tickets": len(dur_samples),
                },
            }
        )
    return results, unattributed_summary


def _aggregate_review(
    con: sqlite3.Connection,
    start: float | None,
    end: float,
) -> list[dict[str, Any]]:
    rows = con.execute(
        """SELECT r.id, r.pr_url, r.ticket_gid, r.head_sha, r.verdict, r.created_at, r.agent_log,
                  p.repo, p.number AS pr_number,
                  t.review_override, t.review_override_sha,
                  a.tool, a.model, a.effort, a.ultracode,
                  a.started_at, a.finished_at,
                  a.input_tokens, a.cache_write_tokens, a.output_tokens
           FROM reviews r
           JOIN metric_agent_runs a ON a.log = r.agent_log
           LEFT JOIN prs p ON p.url = r.pr_url
           LEFT JOIN tickets t ON t.gid = r.ticket_gid
           WHERE a.kind = 'review'
             AND r.source IS NULL
             AND NOT COALESCE(r.manual, 0)
           ORDER BY r.id"""
    ).fetchall()

    selected: list[tuple[sqlite3.Row, float]] = []
    for row in rows:
        rev_ts = _ts(row["created_at"])
        if rev_ts is None:
            fin = row["finished_at"]
            rev_ts = float(fin) if isinstance(fin, (int, float)) and fin > 0 else None
        if rev_ts is not None and _in_window(rev_ts, start, end):
            selected.append((row, rev_ts))

    if not selected:
        return []

    # Count total AI reviews per agent_log (and per log+ticket) to avoid double-counting shared totals.
    reviews_per_log: dict[str, int] = defaultdict(int)
    reviews_per_log_ticket: dict[tuple[str, str], int] = defaultdict(int)
    next_review_ts_by_id: dict[int, float] = {}
    last_rev_by_pr: dict[str, list[tuple[int, float]]] = defaultdict(list)
    for row in con.execute(
        """SELECT id, pr_url, ticket_gid, created_at, agent_log FROM reviews
           WHERE source IS NULL AND NOT COALESCE(manual, 0)
           ORDER BY id"""
    ):
        log_val = row["agent_log"]
        if isinstance(log_val, str) and log_val:
            reviews_per_log[log_val] += 1
            gid_val = row["ticket_gid"]
            if isinstance(gid_val, str) and gid_val:
                reviews_per_log_ticket[(log_val, gid_val)] += 1
        pr_val = row["pr_url"]
        rev_at = _ts(row["created_at"])
        if isinstance(pr_val, str) and pr_val and rev_at is not None:
            last_rev_by_pr[pr_val].append((int(row["id"]), rev_at))
    for pr_reviews in last_rev_by_pr.values():
        pr_reviews.sort(key=lambda item: (item[1], item[0]))
        for idx in range(len(pr_reviews) - 1):
            cur_id = pr_reviews[idx][0]
            next_review_ts_by_id[cur_id] = pr_reviews[idx + 1][1]

    # Validated per-(log, ticket_gid) new token shares.
    share_tokens: dict[tuple[str, str], int] = {}
    for row in con.execute(
        """SELECT s.log, s.ticket_gid, s.input_tokens, s.cache_write_tokens, s.output_tokens
           FROM metric_review_token_split s
           JOIN metric_review_tokens t ON t.log = s.log AND t.ticket_gid = s.ticket_gid
           WHERE s.input_tokens + s.cache_read_tokens + s.cache_write_tokens + s.output_tokens = t.tokens"""
    ):
        share_tokens[(str(row["log"]), str(row["ticket_gid"]))] = (
            int(row["input_tokens"]) + int(row["cache_write_tokens"]) + int(row["output_tokens"])
        )

    findings_by_review: dict[int, int] = {}
    for row in con.execute("SELECT review_id, COUNT(*) AS cnt FROM review_findings GROUP BY review_id"):
        findings_by_review[int(row["review_id"])] = int(row["cnt"])

    override_events: dict[str, list[tuple[float, str]]] = defaultdict(list)
    merge_fail_events: dict[str, list[float]] = defaultdict(list)
    for row in con.execute(
        """SELECT kind, ticket_gid, ts, message FROM events
           WHERE ticket_gid IS NOT NULL AND (kind = 'review_override' OR kind = 'error')"""
    ):
        at = _ts(row["ts"])
        if at is None:
            continue
        gid = str(row["ticket_gid"])
        kind = str(row["kind"])
        msg = str(row["message"] or "")
        if kind == "review_override":
            override_events[gid].append((at, msg))
        elif kind == "error" and "staging merge failed" in msg:
            merge_fail_events[gid].append(at)

    failed_check_heads: set[tuple[str, str]] = {
        (str(r["pr_url"]), str(r["head_sha"]))
        for r in con.execute(
            "SELECT DISTINCT pr_url, head_sha FROM checks WHERE pr_url IS NOT NULL AND head_sha IS NOT NULL AND status IN ('fail', 'timeout')"
        )
    }
    ci_heads = _latest_ci_head_status(con)

    # Precompute per-(log, ticket_gid) review durations using existing window boundaries.
    saved: Any = _review_saves_fn(con)
    duration_cache: dict[str, dict[str, float]] = {}

    def _duration_for(row: sqlite3.Row) -> float | None:
        log = str(row["agent_log"])
        gid = str(row["ticket_gid"] or "")
        r_start = row["started_at"]
        r_end = row["finished_at"]
        if not isinstance(r_start, (int, float)) or not isinstance(r_end, (int, float)) or r_end <= r_start:
            return None
        cache_key = log if gid else f"{log}\0"
        if cache_key not in duration_cache:
            spans: dict[str, float] = defaultdict(float)
            boundaries, owners = _review_windows_fn(
                con,
                log,
                float(r_start),
                float(r_end),
                saved,
                charge_setup=False,
                ticket_gid=gid or None,
            )
            for i, owner in enumerate(owners):
                seg_end = float(boundaries[i + 1]) if i + 1 < len(boundaries) else float(r_end)
                if seg_end > float(boundaries[i]):
                    spans[str(owner)] += seg_end - float(boundaries[i])
            duration_cache[cache_key] = dict(spans)
        if gid and gid in duration_cache[cache_key]:
            divisor = max(1, reviews_per_log_ticket.get((log, gid), 1))
            return duration_cache[cache_key][gid] / divisor
        if reviews_per_log.get(log, 0) == 1:
            return float(r_end) - float(r_start)
        return None

    by_combo: dict[ComboKey, list[tuple[sqlite3.Row, float]]] = defaultdict(list)
    for row, rev_ts in selected:
        by_combo[_combo_of(row)].append((row, rev_ts))

    results: list[dict[str, Any]] = []
    for combo, items in by_combo.items():
        n = len(items)
        changes_den = 0
        changes_overridden = 0
        approve_den = 0
        approve_missed = 0
        finding_sum = 0
        token_samples: list[float] = []
        dur_samples: list[float] = []

        for row, rev_ts in items:
            rev_id = int(row["id"])
            finding_sum += findings_by_review.get(rev_id, 0)
            verdict = str(row["verdict"] or "")
            gid = str(row["ticket_gid"] or "")
            pr_url = str(row["pr_url"] or "")
            head_sha = str(row["head_sha"] or "")
            sha7 = head_sha[:7]
            log = str(row["agent_log"])

            if verdict == "changes":
                changes_den += 1
                overridden = bool(
                    row["review_override"] and head_sha and row["review_override_sha"] == head_sha
                )
                upper_ts = next_review_ts_by_id.get(rev_id)
                if not overridden and gid:
                    for ev_ts, ev_msg in override_events.get(gid, ()):
                        if ev_ts < rev_ts:
                            continue
                        sha_match = _SHA7_RE.search(ev_msg)
                        if sha_match is not None:
                            matched = sha_match.group(1)
                            if head_sha and (head_sha.startswith(matched) or matched.startswith(sha7)):
                                overridden = True
                                break
                        elif upper_ts is None or ev_ts < upper_ts:
                            overridden = True
                            break
                if overridden:
                    changes_overridden += 1
            elif verdict == "approve":
                approve_den += 1
                upper_ts = next_review_ts_by_id.get(rev_id)
                missed = bool(pr_url and head_sha and (pr_url, head_sha) in failed_check_heads)
                if not missed:
                    repo = str(row["repo"] or "")
                    pr_num = row["pr_number"]
                    if repo and isinstance(pr_num, int) and head_sha:
                        conclusions = ci_heads.get((repo, pr_num, head_sha), ())
                        if any(c in _FAIL_CI_CONCLUSIONS for c in conclusions):
                            missed = True
                if not missed and gid:
                    if any(
                        ev_ts >= rev_ts and (upper_ts is None or ev_ts < upper_ts)
                        for ev_ts in merge_fail_events.get(gid, ())
                    ):
                        missed = True
                if missed:
                    approve_missed += 1

            tok: float | None = None
            if gid and (log, gid) in share_tokens:
                divisor = max(1, reviews_per_log_ticket.get((log, gid), 1))
                tok = share_tokens[(log, gid)] / divisor
            elif reviews_per_log.get(log, 0) == 1:
                raw_tok = _new_tokens(row)
                tok = float(raw_tok) if raw_tok is not None else None
            if tok is not None:
                token_samples.append(tok)

            dur = _duration_for(row)
            if dur is not None and dur > 0:
                dur_samples.append(dur)

        tool, model, effort, ultracode = combo
        results.append(
            {
                "key": _combo_key(combo),
                "label": _combo_label(combo),
                "tool": tool,
                "model": model,
                "effort": effort,
                "ultracode": ultracode,
                "n": n,
                "low_sample": n < LOW_SAMPLE_THRESHOLD,
                "override_rate": _round_rate(changes_overridden, changes_den),
                "miss_rate": _round_rate(approve_missed, approve_den),
                "findings_per_review": round(finding_sum / n, 3) if n > 0 else None,
                "new_tokens_mean": _round_mean(token_samples, 1),
                "duration_s_mean": _round_mean(dur_samples, 1),
                "counts": {
                    "changes_reviews": changes_den,
                    "approve_reviews": approve_den,
                    "token_reviews": len(token_samples),
                    "duration_reviews": len(dur_samples),
                },
            }
        )
    return results


def _normalize_radar_and_score(
    models: list[dict[str, Any]],
    axes: tuple[dict[str, Any], ...],
) -> None:
    """Attach 0~100 normalized 5-axis radar dict and weighted composite score to each model row."""
    mins: dict[str, float] = {}
    maxs: dict[str, float] = {}
    for axis in axes:
        metric = str(axis["metric"])
        vals = [
            float(m[metric])
            for m in models
            if m.get(metric) is not None and isinstance(m[metric], (int, float))
        ]
        if vals:
            mins[metric] = min(vals)
            maxs[metric] = max(vals)

    for model in models:
        radar: dict[str, float | None] = {}
        weighted_sum = 0.0
        weight_total = 0.0
        for axis in axes:
            key = str(axis["key"])
            metric = str(axis["metric"])
            method = str(axis["method"])
            weight = float(axis["weight"])
            raw = model.get(metric)
            axis_score: float | None
            if raw is None or not isinstance(raw, (int, float)):
                axis_score = None
            else:
                val = float(raw)
                if method == "rate":
                    axis_score = max(0.0, min(100.0, val * 100.0))
                elif method == "inverse_rate":
                    axis_score = max(0.0, min(100.0, (1.0 - val) * 100.0))
                elif method == "min_ratio":
                    lo = mins[metric]
                    if val <= 0:
                        axis_score = 100.0
                    elif lo <= 0:
                        axis_score = 0.0
                    else:
                        axis_score = max(0.0, min(100.0, (lo / val) * 100.0))
                elif method == "max_ratio":
                    hi = maxs[metric]
                    axis_score = 0.0 if hi <= 0 else max(0.0, min(100.0, (val / hi) * 100.0))
                else:
                    axis_score = None
            if axis_score is not None:
                rounded = round(axis_score, 1)
                radar[key] = rounded
                weighted_sum += rounded * weight
                weight_total += weight
            else:
                radar[key] = None
        model["radar"] = radar
        model["score"] = round(weighted_sum / weight_total, 1) if weight_total > 0 else None


def live_scorecard(
    con: sqlite3.Connection,
    *,
    role: str = "work",
    days: int | str | None = DEFAULT_DAYS,
    at: float | None = None,
) -> dict[str, Any]:
    """Build live model evaluation scorecard for the requested role and time window."""
    if role not in ROLES:
        raise ValueError("역할(role)은 work 또는 review여야 해요")
    parsed_days = parse_days(days)
    now_ts = time.time() if at is None else at
    if parsed_days == "all":
        start: float | None = None
        window_start: str | None = None
    else:
        assert isinstance(parsed_days, int)
        start = (datetime.fromtimestamp(now_ts, _UTC) - timedelta(days=parsed_days)).timestamp()
        window_start = _iso(start)

    axes = _WORK_AXES if role == "work" else _REVIEW_AXES
    unattributed: dict[str, dict[str, Any]] | None = None
    if role == "work":
        models, unattributed = _aggregate_work(con, start, now_ts)
    else:
        models = _aggregate_review(con, start, now_ts)
    _normalize_radar_and_score(models, axes)
    models.sort(key=lambda m: (m["score"] is None, -(float(m["score"]) if m["score"] is not None else 0.0), -int(m["n"]), str(m["key"])))

    resp: dict[str, Any] = {
        "role": role,
        "days": parsed_days,
        "window": {
            "start": window_start,
            "end": _iso(now_ts),
        },
        "low_sample_threshold": LOW_SAMPLE_THRESHOLD,
        "formula": _FORMULAS[role],
        "axes": [dict(a) for a in axes],
        "models": models,
    }
    if unattributed is not None:
        resp["unattributed"] = unattributed
    return resp
