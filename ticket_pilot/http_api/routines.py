"""HTTP handlers for user-defined automations (routines), run monitoring, and the conversational builder."""
from __future__ import annotations

from contextlib import closing
from datetime import datetime, timedelta, timezone

from .. import routine_builder as RB
from .. import routines as R
from ..storage.db import db


def _respond(req, operation):
    try:
        result = operation()
    except R.RoutineError as error:
        return req._send(error.status, {"error": str(error)})
    return req._send(200, result)


def _require_dict(body) -> dict:
    if not isinstance(body, dict):
        raise R.RoutineError("요청 본문은 JSON 객체여야 해요")
    return body


def _query_opt(query: dict, key: str) -> str | None:
    vals = query.get(key)
    if not vals:
        return None
    val = vals[0].strip()
    return val or None


def _query_req_str(query: dict, key: str, message: str) -> str:
    val = _query_opt(query, key)
    if not val:
        raise R.RoutineError(message)
    return val


def _parse_int(raw: str, name: str, lo: int, hi: int) -> int:
    try:
        val = int(raw)
    except ValueError:
        raise R.RoutineError(f"{name}는 정수여야 해요") from None
    if val < lo or val > hi:
        raise R.RoutineError(f"{name}는 {lo}~{hi} 사이 정수여야 해요")
    return val


def _parse_bool_query(raw: str, name: str) -> bool:
    low = raw.lower()
    if low in ("true", "1"):
        return True
    if low in ("false", "0"):
        return False
    raise R.RoutineError(f"{name}는 true 또는 false여야 해요")


def _body_str(body: dict, key: str, *, fallback: str | None = None, message: str) -> str:
    val = body.get(key)
    if val is None and fallback is not None:
        val = body.get(fallback)
    if not isinstance(val, str) or not val.strip():
        raise R.RoutineError(message)
    return val.strip()


def _body_opt_str(body: dict, key: str) -> str | None:
    val = body.get(key)
    if val is None:
        return None
    if not isinstance(val, str):
        raise R.RoutineError(f"{key}은 문자열 또는 null이어야 해요")
    return val.strip() or None


def _body_pos_int(body: dict, key: str, *, fallback: str | None = None, message: str) -> int:
    val = body.get(key)
    if val is None and fallback is not None:
        val = body.get(fallback)
    if isinstance(val, bool) or not isinstance(val, int) or val < 1 or val > 2**63 - 1:
        raise R.RoutineError(message)
    return val


def _normalize_optional_fields(fields: dict) -> dict:
    out = dict(fields)
    for k in ("project_id", "repo", "builder_chat_id"):
        if k in out and out[k] is not None:
            if not isinstance(out[k], str):
                raise R.RoutineError(f"{k}은 문자열 또는 null이어야 해요")
            out[k] = out[k].strip() or None
    return out


def _tokens_dict(run: dict) -> dict:
    in_tok = run.get("input_tokens")
    cache_read = run.get("cache_read_input_tokens")
    cache_create = run.get("cache_creation_input_tokens")
    out_tok = run.get("output_tokens")
    vals = [v for v in (in_tok, cache_read, cache_create, out_tok) if v is not None]
    return {
        "input": in_tok,
        "cache_read_input": cache_read,
        "cache_creation_input": cache_create,
        "output": out_tok,
        "total": sum(vals) if vals else None,
    }


def get_routines(req):
    def read():
        q = req.query()
        raw_enabled = _query_opt(q, "enabled")
        enabled = _parse_bool_query(raw_enabled, "enabled") if raw_enabled is not None else None
        project_id = _query_opt(q, "project_id")
        with closing(db()) as con:
            R.finalize_running(con)
            items = R.list_routines(con, enabled=enabled, project_id=project_id)
            last_rows = con.execute(
                """SELECT rr.id, rr.routine_id, rr.trigger, rr.status, rr.handle, rr.log_path,
                          rr.started_at, rr.finished_at, rr.duration_s, rr.exit_code, rr.summary,
                          rr.error, rr.notify_skipped, rr.input_tokens, rr.cache_read_input_tokens,
                          rr.cache_creation_input_tokens, rr.output_tokens
                   FROM routine_runs rr
                   JOIN (SELECT routine_id, MAX(id) AS max_id FROM routine_runs GROUP BY routine_id) latest
                     ON latest.max_id = rr.id"""
            ).fetchall()
            last_by_routine = {r["routine_id"]: R._row_to_run(r, include_output=False) for r in last_rows}
            for item in items:
                item["last_run"] = last_by_routine.get(item["id"])

            cutoff = (datetime.now(timezone.utc) - timedelta(hours=24)).isoformat(timespec="seconds")
            r_stats = con.execute(
                """SELECT COUNT(*) AS total,
                          COALESCE(SUM(CASE WHEN enabled=1 THEN 1 ELSE 0 END), 0) AS enabled,
                          COALESCE(SUM(CASE WHEN EXISTS(
                              SELECT 1 FROM routine_runs rr WHERE rr.routine_id=r.id AND rr.status='running'
                          ) THEN 1 ELSE 0 END), 0) AS running
                   FROM routines r"""
            ).fetchone()
            run_stats = con.execute(
                """SELECT COALESCE(SUM(CASE WHEN status='completed' THEN 1 ELSE 0 END), 0) AS completed_24h,
                          COALESCE(SUM(CASE WHEN status IN ('failed', 'timeout') THEN 1 ELSE 0 END), 0) AS failed_24h
                   FROM routine_runs
                   WHERE status IN ('completed', 'failed', 'timeout')
                     AND datetime(COALESCE(finished_at, started_at)) >= datetime(?)""",
                (cutoff,),
            ).fetchone()
            stats = {
                "total": r_stats["total"],
                "enabled": r_stats["enabled"],
                "running": r_stats["running"],
                "recent_24h_completed": run_stats["completed_24h"],
                "recent_24h_failed": run_stats["failed_24h"],
            }
            return {"routines": items, "stats": stats}

    return _respond(req, read)


def get_routine_detail(req):
    def read():
        q = req.query()
        routine_id = _query_req_str(q, "id", "루틴 ID를 입력해 주세요")
        raw_limit = _query_opt(q, "limit")
        limit = _parse_int(raw_limit, "limit", 1, 200) if raw_limit is not None else 20
        with closing(db()) as con:
            R.finalize_running(con, routine_id=routine_id)
            routine = R.get_routine(con, routine_id)
            runs = R.list_runs(con, routine_id=routine_id, limit=limit, include_output=False)
            return {"routine": routine, "runs": runs}

    return _respond(req, read)


def get_routine_runs(req):
    def read():
        q = req.query()
        routine_id = _query_opt(q, "routine_id")
        status = _query_opt(q, "status")
        raw_limit = _query_opt(q, "limit")
        raw_offset = _query_opt(q, "offset")
        limit = _parse_int(raw_limit, "limit", 1, 500) if raw_limit is not None else 50
        offset = _parse_int(raw_offset, "offset", 0, 1_000_000) if raw_offset is not None else 0
        if status is not None and status not in R.RUN_STATUSES:
            raise R.RoutineError(f"status는 {', '.join(R.RUN_STATUSES)} 중 하나여야 해요")

        with closing(db()) as con:
            if routine_id is not None:
                R.get_routine(con, routine_id)
                R.finalize_running(con, routine_id=routine_id)
            else:
                R.finalize_running(con)

            where: list[str] = []
            params: list = []
            if routine_id is not None:
                where.append("rr.routine_id = ?")
                params.append(routine_id)
            if status is not None:
                where.append("rr.status = ?")
                params.append(status)
            clause = f"WHERE {' AND '.join(where)}" if where else ""

            total = con.execute(f"SELECT COUNT(*) FROM routine_runs rr {clause}", params).fetchone()[0]
            rows = con.execute(
                f"""SELECT rr.id, rr.routine_id, r.name AS routine_name, rr.trigger, rr.status,
                           rr.handle, rr.log_path, rr.started_at, rr.finished_at, rr.duration_s,
                           rr.exit_code, rr.summary, rr.error, rr.notify_skipped,
                           rr.input_tokens, rr.cache_read_input_tokens,
                           rr.cache_creation_input_tokens, rr.output_tokens
                    FROM routine_runs rr
                    JOIN routines r ON r.id = rr.routine_id
                    {clause}
                    ORDER BY rr.id DESC LIMIT ? OFFSET ?""",
                (*params, limit, offset),
            ).fetchall()
            runs = [R._row_to_run(row, include_output=False) for row in rows]
            return {"runs": runs, "total": total}

    return _respond(req, read)


def get_routine_run_detail(req):
    def read():
        q = req.query()
        raw_id = _query_req_str(q, "id", "실행 ID를 입력해 주세요")
        run_id = _parse_int(raw_id, "id", 1, 2**63 - 1)
        raw_tail = _query_opt(q, "tail_bytes")
        tail_bytes = (
            _parse_int(raw_tail, "tail_bytes", 1, R.MAX_LOG_TAIL_BYTES)
            if raw_tail is not None
            else R.DEFAULT_LOG_TAIL_BYTES
        )
        with closing(db()) as con:
            row = con.execute("SELECT routine_id FROM routine_runs WHERE id=?", (run_id,)).fetchone()
            if row:
                R.finalize_running(con, routine_id=row["routine_id"])
            run = R.get_run(con, run_id)
            routine = R.get_routine(con, run["routine_id"])
            log_tail = R.read_run_log(con, run_id, tail_bytes=tail_bytes)
            run["routine_name"] = routine["name"]
            run["tokens"] = _tokens_dict(run)
            return {"run": run, "routine": routine, "log_tail": log_tail}

    return _respond(req, read)


def get_builder_messages(req):
    def read():
        q = req.query()
        chat_id = _query_req_str(q, "id", "빌더 대화 ID를 입력해 주세요")
        with closing(db()) as con:
            return RB.messages(con, chat_id)

    return _respond(req, read)


def post_create(req, body):
    def write():
        data = _require_dict(body)
        allowed = R._UPDATABLE_FIELDS | {"run_now"}
        unknown = set(data) - allowed
        if unknown:
            raise R.RoutineError(f"알 수 없는 필드예요: {', '.join(sorted(unknown))}")
        run_now = data.get("run_now", False)
        if not isinstance(run_now, bool):
            raise R.RoutineError("run_now는 true/false여야 해요")
        fields = _normalize_optional_fields({k: v for k, v in data.items() if k != "run_now"})
        with closing(db()) as con:
            routine = R.create_routine(
                con,
                name=fields.get("name"),
                prompt=fields.get("prompt"),
                schedule_kind=fields.get("schedule_kind"),
                schedule_spec=fields.get("schedule_spec"),
                description="" if fields.get("description") is None else fields.get("description"),
                enabled=True if fields.get("enabled") is None else fields.get("enabled"),
                timezone=R.DEFAULT_TIMEZONE if fields.get("timezone") is None else fields.get("timezone"),
                project_id=fields.get("project_id"),
                repo=fields.get("repo"),
                agent=fields.get("agent"),
                timeout_min=R.DEFAULT_TIMEOUT_MIN if fields.get("timeout_min") is None else fields.get("timeout_min"),
                notify_mode="always" if fields.get("notify_mode") is None else fields.get("notify_mode"),
                builder_chat_id=fields.get("builder_chat_id"),
            )
            if run_now:
                run = R.trigger_run(con, routine["id"], trigger="manual")
                routine = R.get_routine(con, routine["id"])
                return {"ok": True, "routine": routine, "run": run}
            return {"ok": True, "routine": routine}

    return _respond(req, write)


def post_update(req, body):
    def write():
        data = _require_dict(body)
        routine_id = _body_str(data, "id", fallback="routine_id", message="루틴 ID를 입력해 주세요")
        fields = _normalize_optional_fields({k: v for k, v in data.items() if k not in ("id", "routine_id")})
        with closing(db()) as con:
            routine = R.update_routine(con, routine_id, **fields)
            return {"ok": True, "routine": routine}

    return _respond(req, write)


def post_toggle(req, body):
    def write():
        data = _require_dict(body)
        routine_id = _body_str(data, "id", fallback="routine_id", message="루틴 ID를 입력해 주세요")
        has_enabled = "enabled" in data and data["enabled"] is not None
        if has_enabled and not isinstance(data["enabled"], bool):
            raise R.RoutineError("enabled는 true/false여야 해요")
        with closing(db()) as con:
            if has_enabled:
                enabled = data["enabled"]
            else:
                enabled = not R.get_routine(con, routine_id)["enabled"]
            routine = R.set_enabled(con, routine_id, enabled)
            return {"ok": True, "routine": routine}

    return _respond(req, write)


def post_delete(req, body):
    def write():
        data = _require_dict(body)
        routine_id = _body_str(data, "id", fallback="routine_id", message="루틴 ID를 입력해 주세요")
        with closing(db()) as con:
            R.delete_routine(con, routine_id)
            return {"ok": True, "id": routine_id}

    return _respond(req, write)


def post_run(req, body):
    def write():
        data = _require_dict(body)
        routine_id = _body_str(data, "id", fallback="routine_id", message="루틴 ID를 입력해 주세요")
        with closing(db()) as con:
            run = R.trigger_run(con, routine_id, trigger="manual")
            routine = R.get_routine(con, routine_id)
            return {"ok": True, "run": run, "routine": routine}

    return _respond(req, write)


def post_run_stop(req, body):
    def write():
        data = _require_dict(body)
        run_id = _body_pos_int(data, "id", fallback="run_id", message="실행 ID를 입력해 주세요")
        with closing(db()) as con:
            run = R.stop_run(con, run_id)
            return {"ok": True, "run": run}

    return _respond(req, write)


def post_builder_create(req, body):
    def write():
        data = _require_dict(body)
        routine_id = _body_opt_str(data, "routine_id")
        with closing(db()) as con:
            chat = RB.create_chat(con, routine_id=routine_id)
            return {"ok": True, "id": chat["id"], "chat": chat, "draft": chat["draft"]}

    return _respond(req, write)


def post_builder_send(req, body):
    def write():
        data = _require_dict(body)
        chat_id = _body_str(data, "id", fallback="chat_id", message="빌더 대화 ID를 입력해 주세요")
        text = data.get("text")
        if not isinstance(text, str):
            raise R.RoutineError(f"메시지는 1~{RB.MAX_TEXT}자로 입력해 주세요")
        with closing(db()) as con:
            res = RB.send(con, chat_id, text)
            return {"ok": True, "turn": res["turn"], "chat_id": res["chat_id"]}

    return _respond(req, write)


def post_builder_stop(req, body):
    def write():
        data = _require_dict(body)
        chat_id = _body_str(data, "id", fallback="chat_id", message="빌더 대화 ID를 입력해 주세요")
        with closing(db()) as con:
            chat = RB.stop(con, chat_id)
            return {"ok": True, "chat": chat}

    return _respond(req, write)


def post_builder_apply(req, body):
    def write():
        data = _require_dict(body)
        chat_id = _body_str(data, "id", fallback="chat_id", message="빌더 대화 ID를 입력해 주세요")
        overrides = data.get("overrides")
        run_now = data.get("run_now", False)
        with closing(db()) as con:
            res = RB.apply_draft(con, chat_id, overrides=overrides, run_now=run_now)
            return {"ok": True, "routine": res["routine"], "run": res["run"]}

    return _respond(req, write)
