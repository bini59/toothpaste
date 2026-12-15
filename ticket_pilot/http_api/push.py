"""Web Push VAPID key and subscription HTTP handlers."""
from __future__ import annotations

from contextlib import closing
from typing import Any, Protocol, cast

from .. import web_push
from ..storage.db import db


class _Req(Protocol):
    login: str | None
    actor: str | None

    def query(self, *, keep_blank_values: bool = False) -> dict[str, list[str]]: ...

    def send(self, code: int, body: Any, ctype: str = ..., headers: Any = ...) -> Any: ...


def get_vapid_key(req: _Req) -> Any:
    """GET /api/push/vapid-key: return VAPID public key and optional endpoint subscription status."""
    q = req.query()
    endpoint = (q.get("endpoint") or [""])[0].strip() or None
    try:
        with closing(db()) as con:
            status = web_push.subscription_status(con, endpoint)
    except web_push.WebPushError as e:
        return req.send(500, {"error": str(e)})
    return req.send(200, status)


def post_subscribe(req: _Req, body: Any) -> Any:
    """POST /api/push/subscribe: validate and store a browser Web Push subscription."""
    try:
        sub = web_push.validate_subscription(body)
    except ValueError as e:
        return req.send(400, {"error": str(e)})
    try:
        pub = web_push.vapid_public_key()
        with closing(db()) as con:
            saved = web_push.save_subscription(con, sub, login=req.login, actor=req.actor)
            con.commit()
    except web_push.WebPushError as e:
        return req.send(500, {"error": str(e)})
    return req.send(200, {"ok": True, **saved, "public_key": pub})


def post_unsubscribe(req: _Req, body: Any) -> Any:
    """POST /api/push/unsubscribe: remove a browser Web Push subscription by endpoint."""
    endpoint = cast(dict[str, Any], body).get("endpoint") if isinstance(body, dict) else None
    if not isinstance(endpoint, str) or not endpoint.strip():
        return req.send(400, {"error": "endpoint가 필요해요"})
    with closing(db()) as con:
        removed = web_push.delete_subscription(con, endpoint.strip())
        con.commit()
    return req.send(200, {"ok": True, "removed": removed > 0})
