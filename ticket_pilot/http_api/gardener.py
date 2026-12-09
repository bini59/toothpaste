"""HTTP handlers for the codebase gardener dashboard, proposals, runs, and review_findings."""
from __future__ import annotations

from contextlib import closing

from ..storage import config_io
from .. import gardener as GA
from .. import review_findings as RF
from .. import ticket_write as TW
from ..storage.db import db
from ..storage.records import event


def _respond(req, operation):
    try:
        result = operation()
    except GA.GardenerError as error:
        return req._send(error.status, {"error": str(error)})
    except RF.FindingError as error:
        status = 404 if "not found" in str(error).lower() else 400
        return req._send(status, {"error": str(error)})
    except TW.CreateError as error:
        status = 502 if error.result.get("code") == "upstream_error" else 400
        return req._send(status, {"error": error.result.get("message") or str(error), **error.result})
    return req._send(200, result)


def _require_dict(body) -> dict:
    if not isinstance(body, dict):
        raise GA.GardenerError("요청 본문은 JSON 객체여야 해요")
    return body


def _query_opt(query: dict, key: str) -> str | None:
    vals = query.get(key)
    if not vals:
        return None
    val = vals[0].strip()
    return val or None


def _parse_int(raw: str, name: str, lo: int, hi: int) -> int:
    try:
        val = int(raw)
    except ValueError:
        raise GA.GardenerError(f"{name}는 정수여야 해요") from None
    if val < lo or val > hi:
        raise GA.GardenerError(f"{name}는 {lo}~{hi} 사이 정수여야 해요")
    return val


def _parse_bool_query(raw: str, name: str) -> bool:
    low = raw.lower()
    if low in ("true", "1"):
        return True
    if low in ("false", "0"):
        return False
    raise GA.GardenerError(f"{name}는 true 또는 false여야 해요")


def _body_str(body: dict, key: str, *, fallback: str | None = None, message: str) -> str:
    val = body.get(key)
    if val is None and fallback is not None:
        val = body.get(fallback)
    if not isinstance(val, str) or not val.strip():
        raise GA.GardenerError(message)
    return val.strip()


def _body_pos_int(body: dict, key: str, *, fallback: str | None = None, message: str) -> int:
    val = body.get(key)
    if val is None and fallback is not None:
        val = body.get(fallback)
    if isinstance(val, bool) or not isinstance(val, int) or val < 1 or val > 2**63 - 1:
        raise GA.GardenerError(message)
    return val


def get_overview(req):
    def read():
        q = req.query()
        repo = _query_opt(q, "repo")
        status = _query_opt(q, "status")
        raw_limit = _query_opt(q, "limit")
        limit = _parse_int(raw_limit, "limit", 1, 200) if raw_limit is not None else 30
        raw_window = _query_opt(q, "window_days")
        window_days = (
            _parse_int(raw_window, "window_days", 1, 365)
            if raw_window is not None
            else GA.DEFAULT_RECURRENCE_WINDOW_DAYS
        )
        with closing(db()) as con:
            return GA.overview(con, repo=repo, proposal_status=status, runs_limit=limit, window_days=window_days)

    return _respond(req, read)


def get_recurrence(req):
    def read():
        q = req.query()
        repo = _query_opt(q, "repo")
        raw_window = _query_opt(q, "window_days")
        window_days = (
            _parse_int(raw_window, "window_days", 1, 365)
            if raw_window is not None
            else GA.DEFAULT_RECURRENCE_WINDOW_DAYS
        )
        with closing(db()) as con:
            if repo is not None:
                doc = config_io.effective_config(config_io.read_config(con))
                repos_map = (doc.get("project_map") or {}).get("repos") or {}
                if repo not in repos_map:
                    raise GA.GardenerNotFound(f"설정에 없는 레포예요: {repo}")
            return GA.recurrence_metrics(con, repo=repo, window_days=window_days)

    return _respond(req, read)


def get_runs(req):
    def read():
        q = req.query()
        raw_id = _query_opt(q, "id") or _query_opt(q, "run_id")
        if raw_id is not None:
            run_id = _parse_int(raw_id, "id", 1, 2**63 - 1)
            raw_tail = _query_opt(q, "tail_bytes")
            tail_bytes = (
                _parse_int(raw_tail, "tail_bytes", 1, GA.MAX_LOG_TAIL_BYTES)
                if raw_tail is not None
                else GA.DEFAULT_LOG_TAIL_BYTES
            )
            with closing(db()) as con:
                GA.finalize_running(con)
                run = GA.get_run(con, run_id)
                log_tail = GA.read_run_log(con, run_id, tail_bytes=tail_bytes)
                return {"run": run, "log_tail": log_tail}

        repo = _query_opt(q, "repo")
        status = _query_opt(q, "status")
        raw_limit = _query_opt(q, "limit")
        raw_offset = _query_opt(q, "offset")
        limit = _parse_int(raw_limit, "limit", 1, 500) if raw_limit is not None else 50
        offset = _parse_int(raw_offset, "offset", 0, 1_000_000) if raw_offset is not None else 0
        with closing(db()) as con:
            runs = GA.list_runs(con, repo=repo, status=status, limit=limit, offset=offset)
            total = GA.count_runs(con, repo=repo, status=status)
            return {"runs": runs, "total": total}

    return _respond(req, read)


def get_run_log(req):
    def read():
        q = req.query()
        raw_id = _query_opt(q, "id") or _query_opt(q, "run_id")
        if not raw_id:
            raise GA.GardenerError("실행 ID를 입력해 주세요")
        run_id = _parse_int(raw_id, "id", 1, 2**63 - 1)
        raw_tail = _query_opt(q, "tail_bytes")
        tail_bytes = (
            _parse_int(raw_tail, "tail_bytes", 1, GA.MAX_LOG_TAIL_BYTES)
            if raw_tail is not None
            else GA.DEFAULT_LOG_TAIL_BYTES
        )
        with closing(db()) as con:
            GA.finalize_running(con)
            run = GA.get_run(con, run_id)
            log_tail = GA.read_run_log(con, run_id, tail_bytes=tail_bytes)
            return {"run": run, "log_tail": log_tail}

    return _respond(req, read)


def get_findings(req):
    def read():
        q = req.query()
        repo = _query_opt(q, "repo")
        raw_status = _query_opt(q, "status")
        if raw_status == "all":
            status = None
            summary_status = "all"
        elif raw_status is not None:
            if raw_status not in RF.FINDING_STATUSES:
                raise GA.GardenerError(f"status는 {', '.join(RF.FINDING_STATUSES)}, all 중 하나여야 해요")
            status = raw_status
            summary_status = raw_status
        else:
            status = None
            summary_status = "open"
        category = _query_opt(q, "category")
        pr_url = _query_opt(q, "pr_url")
        raw_dedup = _query_opt(q, "dedup_pr")
        dedup_pr = _parse_bool_query(raw_dedup, "dedup_pr") if raw_dedup is not None else False
        raw_limit = _query_opt(q, "limit")
        limit = _parse_int(raw_limit, "limit", 1, 500) if raw_limit is not None else 200

        with closing(db()) as con:
            findings = RF.list_findings(
                con,
                repo=repo,
                status=status,
                category=category,
                pr_url=pr_url,
                dedup_pr=dedup_pr,
                limit=limit,
            )
            summary = RF.summarize_findings(
                con,
                repo=repo,
                status=summary_status,
                min_occurrences=1,
            )
            where = "WHERE repo=?" if repo is not None else ""
            params = (repo,) if repo is not None else ()
            count_rows = con.execute(
                f"SELECT status, COUNT(*) AS cnt FROM review_findings {where} GROUP BY status",
                params,
            ).fetchall()
            counts = {s: 0 for s in RF.FINDING_STATUSES}
            for r in count_rows:
                if r["status"] in counts:
                    counts[r["status"]] = int(r["cnt"])
            counts["total"] = sum(counts.values())
            return {"findings": findings, "summary": summary, "counts": counts}

    return _respond(req, read)


def post_findings_update(req, body):
    def write():
        data = _require_dict(body)
        raw_ids = data.get("ids")
        if raw_ids is None and data.get("id") is not None:
            raw_ids = [data.get("id")]
        if not isinstance(raw_ids, list) or not raw_ids:
            raise GA.GardenerError("변경할 finding id 목록(ids)을 입력해 주세요")
        ids: list[int] = []
        for raw in raw_ids:
            if isinstance(raw, bool) or not isinstance(raw, int) or raw < 1 or raw > 2**63 - 1:
                raise GA.GardenerError(f"잘못된 finding id예요: {raw!r}")
            ids.append(raw)
        status = _body_str(data, "status", message="status를 입력해 주세요")
        encoded_by = data.get("encoded_by")
        if encoded_by is not None and not isinstance(encoded_by, str):
            raise GA.GardenerError("encoded_by는 문자열 또는 null이어야 해요")

        with closing(db()) as con:
            updated = RF.update_findings_status(con, ids, status, encoded_by=encoded_by)
            event(con, "gardener", f"review_findings {len(updated)}건 상태 변경 -> {status} · {req.actor or 'dashboard'}")
            con.commit()
            return {"ok": True, "findings": updated}

    return _respond(req, write)


def post_run(req, body):
    def write():
        data = _require_dict(body)
        repo = _body_str(data, "repo", message="repo가 필요해요")
        force = data.get("force", False)
        if not isinstance(force, bool):
            raise GA.GardenerError("force는 true/false여야 해요")
        with closing(db()) as con:
            return GA.trigger_manual_run(con, repo, actor=req.actor or "dashboard", force=force)

    return _respond(req, write)


def post_proposal_approve(req, body):
    def write():
        data = _require_dict(body)
        proposal_id = _body_pos_int(data, "id", fallback="proposal_id", message="제안 ID를 입력해 주세요")
        with closing(db()) as con:
            return GA.approve_proposal(con, proposal_id, actor=req.actor or "dashboard")

    return _respond(req, write)


def post_proposal_dismiss(req, body):
    def write():
        data = _require_dict(body)
        proposal_id = _body_pos_int(data, "id", fallback="proposal_id", message="제안 ID를 입력해 주세요")
        reason = data.get("reason", "")
        if reason is not None and not isinstance(reason, str):
            raise GA.GardenerError("reason은 문자열이어야 해요")
        mark_findings_wontfix = data.get("mark_findings_wontfix", False)
        if not isinstance(mark_findings_wontfix, bool):
            raise GA.GardenerError("mark_findings_wontfix는 true/false여야 해요")
        with closing(db()) as con:
            return GA.dismiss_proposal(
                con,
                proposal_id,
                reason=reason or "",
                mark_findings_wontfix=mark_findings_wontfix,
                actor=req.actor or "dashboard",
            )

    return _respond(req, write)


def post_prose_audit(req, body):
    def write():
        data = _require_dict(body)
        repo = _body_str(data, "repo", message="repo가 필요해요")
        with closing(db()) as con:
            return GA.trigger_prose_audit(
                con,
                repo,
                actor=req.actor or "dashboard",
                force=bool(data.get("force")),
            )

    return _respond(req, write)
