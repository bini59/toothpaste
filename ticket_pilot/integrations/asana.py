"""Asana REST API client, workspace/token resolution, and offline fixture support."""
from __future__ import annotations

import json
import os
import threading
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Any, cast

from .. import config_runtime, secrets
from ..effects import active_effects


class AsanaError(RuntimeError):
    def __init__(self, message: str, status: int | None = None) -> None:
        super().__init__(message)
        self.status = status


NO_WORKSPACE: str = "Asana 워크스페이스가 비어 있어요. 설정 → Asana 연결에서 워크스페이스를 고르세요"


def asana_workspace() -> str:
    """The chosen Asana workspace gid (TP-148: picked on 설정 → Asana 연결), read fresh on every call."""
    st = config_runtime.settings()
    if not st.get("asana_enabled", True):
        raise AsanaError("Asana 사용이 꺼져 있어요. 설정 → Asana 연결에서 켜세요")
    ws = st.get("asana_workspace_gid")
    if not ws:
        raise AsanaError(NO_WORKSPACE)
    return cast(str, ws)


def asana_token() -> str:
    tok = os.environ.get("ASANA_PAT")
    if tok:
        return tok.strip()
    svc = cast(str, config_runtime.settings()["asana_keychain_service"])
    try:
        tok = secrets.secret_get(svc)
    except RuntimeError as e:  # secrets.json unreadable (mode, JSON): callers handle AsanaError
        raise AsanaError(str(e)) from None
    if not tok:
        raise AsanaError("Asana PAT가 없어요. 대시보드 설정에서 Asana PAT를 등록하세요 " + (
            f"(터미널: security add-generic-password -U -s {svc} -a asana -w)" if secrets.KEYCHAIN else "(또는 ASANA_PAT 환경변수)"))
    return tok


_FIXTURE: dict[str, Any] | None = None
_FIXTURE_LOCK: threading.Lock = threading.Lock()


def _fixture(path: str) -> dict[str, Any]:
    """Offline testing: TP_ASANA_FIXTURE=<json file mapping API path -> response>."""
    global _FIXTURE
    with _FIXTURE_LOCK:
        if _FIXTURE is None:
            _FIXTURE = cast(dict[str, Any], json.loads(Path(os.environ["TP_ASANA_FIXTURE"]).read_text()))  # pyright: ignore[reportConstantRedefinition]
        fixture = _FIXTURE
    if path in fixture:
        return cast(dict[str, Any], fixture[path])
    if path.endswith("/stories"):
        return {"data": []}
    raise AsanaError(f"fixture miss: {path}")


def _raw_asana(method: str, path: str, params: dict[str, Any] | None = None, body: dict[str, Any] | None = None) -> dict[str, Any]:
    if not config_runtime.settings().get("asana_enabled", True):
        raise AsanaError("Asana 사용이 꺼져 있어요. 설정 → Asana 연결에서 켜세요")
    if os.environ.get("TP_ASANA_FIXTURE"):
        return _fixture(path)
    url = "https://app.asana.com/api/1.0" + path
    if params:
        url += "?" + urllib.parse.urlencode(params)
    data = json.dumps({"data": body}).encode() if body is not None else None
    req = urllib.request.Request(url, data=data, method=method, headers={
        "Authorization": f"Bearer {asana_token()}", "Accept": "application/json",
        **({"Content-Type": "application/json"} if data else {}),
    })
    try:
        with urllib.request.urlopen(req, timeout=60) as r:
            return cast(dict[str, Any], json.loads(r.read()))
    except urllib.error.HTTPError as e:
        raise AsanaError(f"{method} {path} -> {e.code}: {e.read()[:400]!r}", e.code) from None


def _raw_asana_all(path: str, params: dict[str, Any], *, use_raw: bool = False) -> list[dict[str, Any]]:
    out: list[dict[str, Any]] = []
    query = dict(params, limit=100)
    while True:
        j = _raw_asana("GET", path, query) if use_raw else asana("GET", path, query)
        out += cast(list[dict[str, Any]], j.get("data", []))
        next_page = cast(dict[str, Any], j.get("next_page") or {})
        nxt: Any = next_page.get("offset")
        if not nxt:
            return out
        query["offset"] = nxt


def _raw_asana_comments(gid: str, *, use_raw: bool = False) -> list[dict[str, Any]]:
    params = {"opt_fields": "type,resource_subtype,text,created_by.name,created_at"}
    st = _raw_asana_all(f"/tasks/{gid}/stories", params, use_raw=True) if use_raw else asana_all(f"/tasks/{gid}/stories", params)
    return [s for s in st if s.get("type") == "comment" or s.get("resource_subtype") == "comment_added"]


class DefaultAsanaClient:
    """Default AsanaClient backed by urllib and settings/fixture resolution."""

    def request(
        self,
        method: str,
        path: str,
        params: dict[str, Any] | None = None,
        body: dict[str, Any] | None = None,
    ) -> dict[str, Any]:
        return _raw_asana(method, path, params=params, body=body)

    def paginate(self, path: str, params: dict[str, Any]) -> list[dict[str, Any]]:
        return _raw_asana_all(path, params, use_raw=True)

    def comments(self, gid: str) -> list[dict[str, Any]]:
        return _raw_asana_comments(gid, use_raw=True)


def asana(method: str, path: str, params: dict[str, Any] | None = None, body: dict[str, Any] | None = None) -> dict[str, Any]:
    if (eff := active_effects()) is not None:
        return eff.asana.request(method, path, params=params, body=body)
    return _raw_asana(method, path, params=params, body=body)


def asana_all(path: str, params: dict[str, Any]) -> list[dict[str, Any]]:
    if (eff := active_effects()) is not None:
        return eff.asana.paginate(path, params)
    return _raw_asana_all(path, params)


TASK_FIELDS: str = ",".join([
    "name", "notes", "due_on", "completed", "permalink_url", "modified_at",
    "projects.name", "tags.name", "memberships.project.gid", "memberships.section.name",
    "parent.name", "parent.projects.name", "parent.custom_fields.name", "parent.custom_fields.display_value", "parent.tags.name",
    "custom_fields.name", "custom_fields.display_value", "dependencies", "assignee",
])


def asana_comments(gid: str) -> list[dict[str, Any]]:
    if (eff := active_effects()) is not None:
        return eff.asana.comments(gid)
    return _raw_asana_comments(gid)
