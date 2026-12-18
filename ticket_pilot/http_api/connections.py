"""Dashboard login, account connections and LAN sharing HTTP handlers."""
import copy
import json
import os
import re
import shutil
import subprocess
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

from .. import accounts as A
from .. import antigravity as AGY
from .. import codex_usage as CU
from .. import config as G
from .. import lan as L
from .. import runner
from .. import setup as SU
from .. import update as UP
from .. import usage as U
from .. import web_push
from ..config_runtime import settings
from ..integrations.asana import AsanaError, asana_token
from ..integrations.github import GITHUB_KEYCHAIN, github_token  # noqa: F401
from ..integrations.github_oauth import (  # noqa: F401
    DEVICE_ERRORS,
    GITHUB_CLIENT_ID,
    GITHUB_OAUTH_FILE,
    GITHUB_OAUTH_KEYCHAIN,
    _client_id,
    _device,
    _github_form,
    _store_github_token,
    github_device_poll,
    github_device_start,
    github_disconnect,
    github_status,
)
from ..runtime import DATA, DOCKER_OFF, ROOT, docker  # noqa: F401
from ..secrets import secret_delete, secret_get, secret_set  # noqa: F401
from ..storage.db import db
from ..storage.records import current_actor, event, set_actor


AGENT_USAGE_TTL_S = 60.0
_agent_usage_lock = threading.Lock()
_agent_usage_cache: tuple[float, dict] | None = None
_agent_usage_gen = 0


def clear_agent_usage_cache() -> None:
    """Invalidate the cached /api/agents/usage payload."""
    global _agent_usage_cache, _agent_usage_gen
    with _agent_usage_lock:
        _agent_usage_cache = None
        _agent_usage_gen += 1


def _fetch_agent_usage(*, refresh: bool = False) -> dict:
    accounts = A.detect(versions=False, refresh=refresh)["tools"]
    out = {}
    if accounts["agy"]["logged_in"]:
        exe = shutil.which("agy", path=runner.agent_path())
        if exe:
            out["agy"] = AGY.usage(exe, accounts["agy"]["method"])
    con = db()
    try:
        if accounts["claude"]["logged_in"]:
            supported = accounts["claude"]["method"] == "cli" and not any(
                label.startswith(("API 키", "토큰", "Amazon Bedrock", "Google Vertex AI"))
                for label in accounts["claude"]["account"])
            out["claude"] = U.cached(con) if supported else {"error": "unsupported_auth"}
        if accounts["codex"]["logged_in"]:
            out["codex"] = {"error": "unsupported_auth"} if "API 키" in accounts["codex"]["account"] else CU.cached(con)
    finally:
        con.close()
    return out


def agent_usage(*, refresh: bool = False) -> dict:
    """Use the same current authentication check as 활성 계정 before reading any cached quota."""
    global _agent_usage_cache, _agent_usage_gen
    with _agent_usage_lock:
        if refresh:
            _agent_usage_gen += 1
        gen = _agent_usage_gen
        if not refresh and _agent_usage_cache is not None:
            cached_at, cached_data = _agent_usage_cache
            if time.monotonic() - cached_at < AGENT_USAGE_TTL_S:
                return copy.deepcopy(cached_data)
    out = _fetch_agent_usage(refresh=refresh)
    with _agent_usage_lock:
        if _agent_usage_gen == gen:
            _agent_usage_cache = (time.monotonic(), copy.deepcopy(out))
    return out


# GitHub OAuth helpers moved to ..integrations.github_oauth and re-exported above.


# Asana 연결 (TP-115): the PAT the owner pastes on the 설정 page goes to the keychain service asana_keychain_service, account
# asana (where core.asana_token reads it; ASANA_PAT still wins). Like the GitHub token it never goes into a response,
# log or event.
_ASANA_PAT_RE = re.compile(r"[A-Za-z0-9][A-Za-z0-9/:_.-]{15,255}")  # Asana PATs look like 2/<gid>/<gid>:<hex>


def _asana_me(tok: str) -> dict:
    req = urllib.request.Request("https://app.asana.com/api/1.0/users/me?opt_fields=name,email,workspaces.name",
                                 headers={"Authorization": f"Bearer {tok}", "Accept": "application/json"})
    with urllib.request.urlopen(req, timeout=30) as r:
        d = json.loads(r.read()).get("data") or {}
    return {"connected": True, "name": d.get("name"), "email": d.get("email"),
            "workspaces": [{"gid": str(w["gid"]), "name": w.get("name") or ""} for w in d.get("workspaces") or []]}


def asana_status() -> dict:
    """Connected account name and email, its workspaces and the chosen one (TP-148); never the token."""
    if not settings().get("asana_enabled", True):
        return {"connected": False, "enabled": False}
    try:
        tok = asana_token()
    except AsanaError:
        return {"connected": False}
    extra = {"env": True} if os.environ.get("ASANA_PAT") else {}  # disconnect cannot clear an env token
    extra["workspace"] = settings()["asana_workspace_gid"]
    try:
        return {**_asana_me(tok), **extra}
    except urllib.error.HTTPError as e:
        return {"connected": True, **extra, "error": f"Asana가 토큰을 거절했어요 ({e.code}). PAT를 교체해 주세요"}
    except (OSError, ValueError) as e:  # ValueError: a non-JSON reply (proxy, captive portal)
        return {"connected": True, **extra, "error": f"Asana에 닿지 못했어요: {e}"}


def _asana_svc() -> str:
    svc = settings()["asana_keychain_service"]
    if not re.fullmatch(r"[\w.-]+", svc):  # it goes into a `security -i` command line (secret_set)
        raise RuntimeError(f"asana_keychain_service 값이 이상해요: {svc!r}")
    return svc


def asana_save(tok) -> dict:
    """Checks the PAT against users/me first; only a working one replaces the stored token."""
    tok = (tok or "").strip() if isinstance(tok, str) else ""
    if not _ASANA_PAT_RE.fullmatch(tok):  # it goes into a `security -i` command line (secret_set); never echo it back
        raise RuntimeError("Asana PAT 형식이 아니에요. 발급받은 토큰을 그대로 붙여넣어 주세요")
    try:
        me = _asana_me(tok)
    except urllib.error.HTTPError as e:
        raise RuntimeError(f"Asana가 이 PAT를 거절했어요 ({e.code}). 저장하지 않았어요") from None
    except (OSError, ValueError) as e:
        raise RuntimeError(f"Asana에 닿지 못해 PAT를 확인하지 못했어요: {e}") from None
    svc = _asana_svc()
    secret_set(svc, "asana", tok)
    # TP-148: one workspace and none chosen yet -> choose it; a chosen one is never replaced (more: picked on screen)
    # (not with ASANA_PAT set: that token, maybe another account's, is the one tp uses)
    if len(me["workspaces"]) == 1 and not settings()["asana_workspace_gid"] and not os.environ.get("ASANA_PAT"):
        G.update("global", {"asana_workspace_gid": me["workspaces"][0]["gid"]}, actor=current_actor() or "dashboard")
    return {**me, "workspace": settings()["asana_workspace_gid"]}


def asana_disconnect():
    secret_delete(_asana_svc(), "asana")


# ---------------------------------------------------------------- 로컬망 공유 (TP-152, sessions and login: lan.py)

def _plist_dir() -> Path:
    return Path.home() / "Library" / "LaunchAgents"


def lan_status(local: bool, admin: bool = False) -> dict:
    """local: may change the sharing and force logouts (127.0.0.1; Docker mode: an admin, sharing itself is off)."""
    ls = settings()["lan_share"]
    if docker():
        return {**ls, "enabled": False, "local": admin, "docker": True, "address": None, "sessions": L.sessions()}
    ip = L.address()
    port = int(os.environ.get("TP_PORT") or settings()["dashboard_port"])
    return {**ls, "local": local, "address": ip and f"http://{ip}:{port}", "sessions": L.sessions()}


def lan_share_set(enabled, org, actor: str) -> dict:
    """POST /api/lan/share (127.0.0.1 only): save lan_share, then rerun launchd/install.sh (detached: it restarts
    this dashboard) so the dashboard listens on 0.0.0.0 or 127.0.0.1 again. Only when this dashboard is the launchd
    one of this checkout: a dev server in a worktree must not reinstall the host's agents."""
    if docker():
        raise SystemExit(DOCKER_OFF)
    if not isinstance(enabled, bool):
        raise SystemExit("enabled는 true 또는 false여야 해요")
    was = settings()["lan_share"]["enabled"]
    G.update("global", {"lan_share": {"enabled": enabled, "org": org.strip() if isinstance(org, str) else ""}}, actor=actor)
    if enabled == was:
        return {"ok": True, "restart": False}
    if not SU.installed(_plist_dir() / "com.ticket-pilot.dashboard.plist"):  # Linux: its systemd unit
        return {"ok": True, "restart": False,
                "note": "이 대시보드는 launchd(Linux: systemd)로 뜬 것이 아니라 다시 시작하지 않았어요. launchd/install.sh를 실행하세요"}
    log = Path(os.environ.get("TP_LOG_DIR") or Path.home() / "tp-work" / "logs") / "lan-share.log"
    log.parent.mkdir(parents=True, exist_ok=True)
    with open(log, "a") as out:
        subprocess.Popen(["/bin/sh", str(ROOT / "launchd" / "install.sh")], cwd=ROOT, stdin=subprocess.DEVNULL,
                         stdout=out, stderr=subprocess.STDOUT, start_new_session=True)
    return {"ok": True, "restart": True}


def _server_name() -> str:
    return web_push.instance_name()


def get_meta(req):
    return req._send(200, {
        "name": _server_name(),
        "version": UP.current(),
        "api_version": 1,
        "mode": "docker" if docker() else "host",
        "capabilities": ["bearer_auth", "fetch_sse", "file_token", "web_push"],
    })


def manifest_payload() -> dict:
    server = _server_name()
    default_only = not server or server == "toothpaste"
    return {
        "name": "toothpaste (치약)" if default_only else f"toothpaste · {server}",
        "short_name": "toothpaste" if default_only else server[:16],
        "description": "Squeeze a ticket, get a PR.",
        "start_url": "/",
        "scope": "/",
        "display": "standalone",
        "background_color": "#f8fafe",
        "theme_color": "#4e60c0",
        "icons": [
            {"src": "/icon-192.png", "sizes": "192x192", "type": "image/png", "purpose": "any"},
            {"src": "/icon-512.png", "sizes": "512x512", "type": "image/png", "purpose": "any maskable"},
            {"src": "/icon.svg", "sizes": "any", "type": "image/svg+xml", "purpose": "any"},
        ],
    }


def get_me(req):
    me = {"local": req.local, "login": req.login, "actor": req.actor}
    return req._send(200, {**me, "docker": True, "admin": req.admin, "public_url": L.public_url()} if docker() else me)


def get_lan_status(req):
    return req._send(200, lan_status(req.local, req.admin))


def get_tunnel(req):
    if not docker():
        return req._send(200, {"docker": False})
    return req._send(200, L.tunnel_status())


def get_github_status(req):
    return req._send(200, github_status())


def get_accounts(req):
    refresh = req.query().get("refresh", [""])[0] == "1"
    if refresh:
        clear_agent_usage_cache()
    d = A.detect(refresh=refresh)
    if not req.admin:  # LAN visitors: no owner email / plan
        for v in d["tools"].values():
            v["account"] = []
    return req._send(200, {**d, "admin": req.admin})


def get_agent_usage(req):
    refresh = req.query().get("refresh", [""])[0] == "1"
    return req._send(200, agent_usage(refresh=refresh))


def get_codex_login(req):
    try:
        st, done = A.codex_status()
    except (RuntimeError, subprocess.TimeoutExpired) as e:
        return req._send(400, {"state": "failed", "error": f"로그인 상태를 확인하지 못했어요: {e}"})
    if done:
        G.clear_models_cache()
        clear_agent_usage_cache()
        con = db()
        event(con, "agent_login", "codex 로그인 (CLI 로그인)")
        con.commit()
    return req._send(200, st)


def get_asana_status(req):
    return req._send(200, asana_status())


def _login_peer(req):
    if req.local:
        raise SystemExit("이 맥(127.0.0.1)에서는 로그인하지 않아요")
    peer = req.client_address[0]
    return peer, L.seen_ip(peer, req.headers.get("Cf-Connecting-IP"))


def post_login(req, _body):
    peer, seen = _login_peer(req)
    return req._send(200, L.login_start(peer, seen))


def post_login_poll(req, body):
    peer, seen = _login_peer(req)
    r = L.login_poll(str(body.get("id") or ""), peer, L.org(), seen)
    if "sid" not in r:
        return req._send(200, r)
    set_actor(r["login"])
    con = db()
    event(con, "login", f"{r['login']} logged in from {seen}")
    con.commit()
    payload = {"login": r["login"]}
    if isinstance(body, dict) and (body.get("return_token") is True or body.get("token") is True):
        payload["token"] = r["sid"]
    return req._send(200, payload, headers=[("Set-Cookie", (
        f"{L.COOKIE}={r['sid']}; {req._cookie_attrs()}; Max-Age={L.MAX_DAYS * 86400}"))])


def post_logout(req, _body):
    L.end_session(sid=req._session_token())
    return req._send(200, {"ok": True}, headers=[("Set-Cookie", (
        f"{L.COOKIE}=; {req._cookie_attrs()}; Max-Age=0"))])


def post_lan_share(req, body):
    return req._send(200, lan_share_set(body.get("enabled"), body.get("org"), req.actor))


def post_session_delete(req, body):
    if not isinstance(body.get("id"), int):
        raise SystemExit("id")
    L.end_session(rowid=body["id"])
    return req._send(200, {"ok": True})


def post_agent_login(req, body, *, tool: str, act: str):
    """TP-179 에이전트 로그인 buttons: 127.0.0.1 only (Docker mode: TP_ADMINS). Codes, tokens and keys only go
    into accounts.py; the event says who logged which tool in or out, nothing else."""
    try:
        if act == "login/cancel":
            A.cancel(tool)
            return req._send(200, {"ok": True})
        if act == "login":
            res = {"codex": A.codex_start, "claude": A.claude_start, "agy": A.agy_start}[tool]()
            if isinstance(res, dict) and res.get("state") == "done":
                clear_agent_usage_cache()
            return req._send(200, res)
        if act == "logout":
            A.logout(tool)
            msg = f"{tool} 로그아웃" + (" (tp에 저장한 토큰·키만 지움)" if tool == "claude" else "")
        elif tool == "agy" and act in ("login/code", "apikey"):
            if act == "login/code":
                A.agy_code(body.get("code"))
            else:
                A.agy_save_key(body.get("key"))
            msg = f"agy 로그인 ({'API 키' if act == 'apikey' else 'Google 계정'})"
        elif tool != "claude":
            return req._send(404, {"error": "not found"})
        else:
            kind = {"login/code": A.claude_code, "token": A.claude_token, "apikey": A.claude_api_key}[act](
                body.get("key" if act == "apikey" else "code" if act == "login/code" else "token"))
            msg = f"claude 로그인 ({'API 키' if kind == A.API_KEY else 'tp 토큰'})"
    except RuntimeError as e:
        return req._send(400, {"error": str(e)})
    clear_agent_usage_cache()
    con = db()
    event(con, "agent_login", msg)
    con.commit()
    return req._send(200, {"ok": True})


def post_github_device(req, _body):
    return req._send(200, github_device_start())


def post_github_device_poll(req, _body):
    return req._send(200, github_device_poll())


def post_github_disconnect(req, _body):
    github_disconnect()
    return req._send(200, {"ok": True})


def post_asana_token(req, body):
    return req._send(200, asana_save(body.get("token")))


def post_asana_disconnect(req, _body):
    asana_disconnect()
    return req._send(200, {"ok": True})
