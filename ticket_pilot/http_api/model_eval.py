"""HTTP handlers for golden-set multi-model benchmark suites, runs, results, and stop control."""
from __future__ import annotations

from collections.abc import Callable
from contextlib import closing
from typing import Any, cast

from .. import model_eval as ME
from ..storage.db import db


def _respond(req: Any, operation: Callable[[], dict[str, Any]]) -> Any:
    try:
        result = operation()
    except ME.ModelEvalError as error:
        return req._send(error.status, {"error": str(error)})
    return req._send(200, result)


def _require_dict(body: object) -> dict[str, Any]:
    if not isinstance(body, dict):
        raise ME.ModelEvalError("요청 본문은 JSON 객체여야 해요")
    return cast(dict[str, Any], body)


def _query_opt(query: dict[str, list[str]], key: str) -> str | None:
    vals = query.get(key)
    if not vals:
        return None
    val = vals[0].strip()
    return val or None


def _parse_int(raw: str, name: str, lo: int, hi: int) -> int:
    try:
        val = int(raw)
    except ValueError:
        raise ME.ModelEvalError(f"{name}는 정수여야 해요") from None
    if val < lo or val > hi:
        raise ME.ModelEvalError(f"{name}는 {lo}~{hi} 사이 정수여야 해요")
    return val


def _body_pos_int(body: dict[str, Any], key: str, *, fallback: str | None = None, message: str) -> int:
    val = body.get(key)
    if val is None and fallback is not None:
        val = body.get(fallback)
    if isinstance(val, bool) or not isinstance(val, int) or val < 1 or val > 2**63 - 1:
        raise ME.ModelEvalError(message)
    return val


def get_suites(req: Any) -> Any:
    def read() -> dict[str, Any]:
        q = cast(dict[str, list[str]], req.query())
        refresh = _query_opt(q, "refresh") in ("1", "true")
        return ME.suites_and_catalog(refresh=refresh)

    return _respond(req, read)


def get_runs(req: Any) -> Any:
    def read() -> dict[str, Any]:
        q = cast(dict[str, list[str]], req.query())
        raw_limit = _query_opt(q, "limit")
        limit = _parse_int(raw_limit, "limit", 1, 200) if raw_limit is not None else 50
        with closing(db()) as con:
            runs = ME.list_runs(con, limit=limit)
            return {"runs": runs}

    return _respond(req, read)


def get_run(req: Any) -> Any:
    def read() -> dict[str, Any]:
        q = cast(dict[str, list[str]], req.query())
        raw_id = _query_opt(q, "id") or _query_opt(q, "run_id")
        if not raw_id:
            raise ME.ModelEvalError("실행 ID(id)를 입력해 주세요")
        run_id = _parse_int(raw_id, "id", 1, 2**63 - 1)
        with closing(db()) as con:
            return ME.get_run_detail(con, run_id)

    return _respond(req, read)


def post_run(req: Any, body: object) -> Any:
    def write() -> dict[str, Any]:
        data = _require_dict(body)
        actor = str(getattr(req, "actor", None) or "dashboard")
        with closing(db()) as con:
            run = ME.start_run(
                con,
                suites=data.get("suites"),
                candidates=data.get("candidates"),
                created_by=actor,
                spawn=True,
            )
            return {"ok": True, "run": run}

    return _respond(req, write)


def post_stop(req: Any, body: object) -> Any:
    def write() -> dict[str, Any]:
        data = _require_dict(body)
        run_id = _body_pos_int(data, "id", fallback="run_id", message="중지할 실행 ID(id)를 입력해 주세요")
        with closing(db()) as con:
            run = ME.stop_run(con, run_id)
            return {"ok": True, "run": run}

    return _respond(req, write)
