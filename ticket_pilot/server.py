"""Local dashboard: http://127.0.0.1:<port> (read-mostly view over the SQLite DB)."""
from __future__ import annotations

import fcntl
import json
import mimetypes
import os
import sqlite3
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlsplit

from . import docker_update as DU
from . import lan as L
from . import wake
from .config import ConfigError
from .config_runtime import settings
from .runtime import DATA, ROOT, docker
from .storage.records import set_actor
from .http_api import Forbidden, routes, stream
from .http_api.connections import manifest_payload
from .notion import NotionError

# Existing Python entry points used by the CLI, integrations and tests.
from .http_api.connections import (  # noqa: F401
    DEVICE_ERRORS, GITHUB_CLIENT_ID, GITHUB_OAUTH_FILE, GITHUB_OAUTH_KEYCHAIN, _client_id, _github_form,
    agent_usage, asana_disconnect, asana_save, asana_status, github_device_poll, github_device_start,
    github_disconnect, github_status, lan_share_set, lan_status,
)
from .http_api.operations import (  # noqa: F401
    DOCKER_UPDATE, _mode_argv, check_update, mode_info, mode_preview, start_mode, start_update, update_info,
)
from .http_api.tickets import _state, factory_repo, state, version  # noqa: F401

MAX_BODY = 64 * 1024 * 1024
MAINTENANCE_ERROR = "Docker 업데이트 중이에요. 잠시 뒤 다시 시도하세요"
DB_BUSY_ERROR = "데이터베이스가 일시적으로 바빠요. 잠시 뒤 다시 시도해 주세요"
_SECURITY_HEADERS = (
    ("X-Content-Type-Options", "nosniff"),
    ("X-Frame-Options", "DENY"),
    ("Referrer-Policy", "no-referrer"),
)


def _is_db_lock(exc: sqlite3.Error) -> bool:
    return isinstance(exc, sqlite3.OperationalError) and any(h in str(exc).lower() for h in ("locked", "busy"))


class H(BaseHTTPRequestHandler):
    timeout = 60  # per socket read: a client that announces a body and sends nothing must not hold a thread forever
    local = True
    admin = True  # may do what only 127.0.0.1 does (Docker mode: TP_ADMINS)
    login = None
    actor = None
    _responded = False
    _cors_origin: str | None = None
    _cors_headers_sent = False
    _security_headers_sent = False
    _sent_header_names: set[str] | None = None
    _file_token_auth = False

    def send_response(self, code, message=None):
        self._responded = True
        super().send_response(code, message)

    def send_header(self, keyword, value):
        names = self.__dict__.get("_sent_header_names")
        if names is None:
            names = set()
            self._sent_header_names = names
        names.add(keyword.lower())
        super().send_header(keyword, value)

    def end_headers(self):
        if self._cors_origin and not self._cors_headers_sent:
            self._cors_headers_sent = True
            self.send_header("Access-Control-Allow-Origin", self._cors_origin)
            self.send_header("Access-Control-Allow-Headers", "Authorization, Content-Type")
            self.send_header("Access-Control-Allow-Methods", "GET, POST, PUT, DELETE, OPTIONS")
            self.send_header("Access-Control-Allow-Private-Network", "true")
            self.send_header("Access-Control-Expose-Headers", "Content-Disposition")
            self.send_header("Vary", "Origin")
        if not self._security_headers_sent:
            self._security_headers_sent = True
            sent = self.__dict__.get("_sent_header_names") or ()
            for k, v in _SECURITY_HEADERS:
                if k.lower() not in sent:
                    self.send_header(k, v)
        super().end_headers()

    def _send(self, code, body, ctype="application/json; charset=utf-8", headers=()):
        b = body if isinstance(body, bytes) else json.dumps(body, ensure_ascii=False, default=str).encode()
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Cache-Control", "no-store")
        for k, v in headers:
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(b)

    send = _send

    def log_message(self, *a):  # quiet
        pass

    def _static(self):
        """Serve the built React app (web/dist, `npm run build`); unknown paths fall back to index.html."""
        dist = (ROOT / "web" / "dist").resolve()
        rel = self.path.split("?", 1)[0].lstrip("/") or "index.html"
        f = (dist / rel).resolve()
        if not f.is_relative_to(dist) or not f.is_file():
            f = dist / "index.html"
        if not f.is_file():
            return self._send(503, b"web/dist missing: run `cd web && npm ci && npm run build`",
                              "text/plain; charset=utf-8")
        ctype = mimetypes.guess_type(f.name)[0] or "application/octet-stream"
        if ctype.startswith("text/") or ctype in ("application/javascript", "image/svg+xml"):
            ctype += "; charset=utf-8"
        try:
            b = f.read_bytes()
        except FileNotFoundError:
            return self._send(503, b"web/dist missing: run `cd web && npm ci && npm run build`",
                              "text/plain; charset=utf-8")
        self.send_response(200)
        self.send_header("Content-Type", ctype)
        # hashed assets are immutable; index.html must always revalidate
        self.send_header("Cache-Control", "public, max-age=31536000, immutable" if rel.startswith("assets/") else "no-store")
        self.end_headers()
        self.wfile.write(b)

    def _deny(self, code: int, msg: str) -> bool:
        if self.command in ("POST", "PUT", "DELETE"):  # drain first: closing with unread data resets the socket before the reply arrives
            try:
                self.rfile.read(max(0, min(int(self.headers.get("Content-Length") or 0), MAX_BODY)))
            except (ValueError, OSError):
                self.close_connection = True
        self._send(code, {"error": msg})
        return False

    def _cookie(self, key=L.COOKIE) -> str | None:
        # TP-178: not SimpleCookie, which silently drops every cookie after one it cannot parse (a JSON value
        # another service on the parent domain sets), so ours is looked up by name and the rest is ignored
        for part in (self.headers.get("Cookie") or "").split(";"):
            name, _, value = part.partition("=")
            if name.strip() == key:
                return value.strip() or None
        return None

    def _bearer(self) -> str | None:
        return L.bearer_token(self.headers.get("Authorization"))

    def _session_token(self) -> str | None:
        if L.has_bearer_header(self.headers.get("Authorization")):
            return self._bearer()
        return self._cookie()

    @staticmethod
    def _cookie_attrs() -> str:
        return "HttpOnly; SameSite=Strict; Path=/" + ("; Secure" if L.public_url() else "")  # TP-166: served over https

    def _set_cors_if_allowed(self) -> None:
        kind = L.classify(self.client_address[0])
        if kind is None:
            return
        try:
            if kind == "local" or docker() or settings()["lan_share"]["enabled"]:
                self._cors_origin = L.cors_allowed_origin(self.headers.get("Origin"))
        except sqlite3.Error:
            pass

    def _gate(self) -> bool:
        """TP-152 / TOOTHPASTE-356: authenticate local, LAN, or Docker visitors (Cookie or Bearer)."""
        try:
            kind = L.classify(self.client_address[0])
            dock = docker()
            self.local, self.login = kind == "local" and not dock, None
            self.admin = self.local
            self.actor = settings()["owner_name"] if self.local else None
            set_actor(self.actor)
            origin = self.headers.get("Origin")
            if self.local:
                host = self.headers.get("Host")
                if not L.host_is_local(host):
                    return self._deny(403, "forbidden")
                self._cors_origin = L.local_origin_allowed(origin, host)
                return True
            if kind is None or not (dock or settings()["lan_share"]["enabled"]):
                return self._deny(403, "forbidden")
            host = self.headers.get("Host")
            cors_origin = L.cors_allowed_origin(origin)
            same_origin = L.origin_ok(origin, host)
            self._cors_origin = cors_origin
            path = self.path.split("?", 1)[0]
            auth_header = self.headers.get("Authorization")
            via_bearer = L.has_bearer_header(auth_header)
            if self.command in ("POST", "PUT", "DELETE"):
                if via_bearer:
                    if origin and not (same_origin or cors_origin):
                        return self._deny(403, "forbidden")
                elif self.command == "POST" and path in routes.PUBLIC_POST_PATHS:
                    if origin is not None and not (same_origin or cors_origin):
                        return self._deny(403, "forbidden")
                elif not same_origin:
                    return self._deny(403, "forbidden")
            sid = self._bearer() if via_bearer else self._cookie()
            self.login = self.actor = L.session_login(sid, L.org())
            self.admin = L.is_admin(self.login)
            set_actor(self.actor)
            if self.login or path in routes.PUBLIC_PATHS or not path.startswith("/api/"):
                return True
            if self.command == "GET" and path in ("/api/chat/file", "/api/global-chat/file"):
                q = self.query()
                ft = (q.get("ft") or [""])[0]
                if ft:
                    scope = "global-chat" if path == "/api/global-chat/file" else "chat"
                    login = L.check_file_token(
                        ft,
                        (q.get("id") or [""])[0],
                        (q.get("name") or [""])[0],
                        L.org(),
                        scope=scope,
                    )
                    if login is not None:
                        self.login = self.actor = login
                        self.admin = L.is_admin(login)
                        self._file_token_auth = True
                        set_actor(self.actor)
                        return True
            return self._deny(401, "로그인이 필요해요")
        except sqlite3.Error as e:
            if _is_db_lock(e):
                return self._deny(503, DB_BUSY_ERROR)
            return self._deny(500, str(e))

    def handle_one_request(self):
        self._responded = False
        self._cors_origin = None
        self._cors_headers_sent = False
        self._security_headers_sent = False
        self._sent_header_names = set()
        self._file_token_auth = False
        try:
            super().handle_one_request()
        finally:
            # Keep the actor through dispatch, event writes and the response flush.
            set_actor(None)

    def query(self, *, keep_blank_values=False):
        return parse_qs(urlsplit(self.path).query, keep_blank_values=keep_blank_values)

    def _dispatch(self, *args):
        route = routes.match(self.command, self.path)
        if route is None or route.docker_probe:
            return self._send(404, {"error": "not found"})
        if not self.admin:
            error = route.admin_error
            if route.docker_admin_error and docker():
                error = route.docker_admin_error
            if error:
                return self._send(403, {"error": error})
        return route.handler(self, *args)

    def do_OPTIONS(self):
        try:
            kind = L.classify(self.client_address[0])
            dock = docker()
            local = kind == "local" and not dock
            if kind is None or (kind != "local" and not (dock or settings()["lan_share"]["enabled"])):
                return self._deny(403, "forbidden")
            host = self.headers.get("Host")
            if local and not L.host_is_local(host):
                return self._deny(403, "forbidden")
            origin = self.headers.get("Origin")
            allowed = L.local_origin_allowed(origin, host) if local else L.cors_allowed_origin(origin)
            pub = L.public_url()
            if not allowed and origin and pub and L.normalize_origin(origin) == pub:
                allowed = pub
            if not allowed:
                return self._deny(403, "forbidden")
            self._cors_origin = allowed
            self.send_response(204)
            self.send_header("Content-Length", "0")
            self.send_header("Access-Control-Max-Age", "600")
            self.end_headers()
        except sqlite3.Error as e:
            if _is_db_lock(e):
                return self._deny(503, DB_BUSY_ERROR)
            return self._deny(500, str(e))

    def do_GET(self):
        if docker():
            if self.client_address[0] == "127.0.0.1":
                probe = routes.ROUTES["GET"].get(self.path)
                if probe is not None and probe.docker_probe:
                    return probe.handler(self)
            if DU.maintenance():
                self._set_cors_if_allowed()
                return self._send(503, {"error": MAINTENANCE_ERROR})
        if not self._gate():
            return
        if self.path.split("?", 1)[0] == "/manifest.webmanifest":
            return self._send(200, manifest_payload(), "application/manifest+json; charset=utf-8")
        if not self.path.startswith("/api/"):
            return self._static()
        try:
            return self._dispatch()
        except sqlite3.Error as e:
            if not self._responded:
                if _is_db_lock(e):
                    return self._send(503, {"error": DB_BUSY_ERROR})
                return self._send(500, {"error": str(e)})

    def _handle_write(self):
        if docker() and DU.maintenance():
            self._set_cors_if_allowed()
            self._deny(503, MAINTENANCE_ERROR)
            return
        if not self._gate():
            return
        # same-origin / allowed-CORS guard on 127.0.0.1 (LAN/Docker requests passed _gate)
        raw_origin = self.headers.get("Origin")
        n = int(self.headers.get("Content-Length") or 0)
        if self.local and raw_origin is not None and not L.local_origin_allowed(raw_origin, self.headers.get("Host")):
            self.rfile.read(min(n, MAX_BODY))  # drain first: closing with unread data resets the socket before the 403 arrives
            return self._send(403, {"error": "forbidden"})
        if n > MAX_BODY:
            # chat attachments arrive base64 in the JSON body (chat.MAX_FILES x MAX_FILE is checked per file there)
            return self._send(413, {"error": f"요청이 너무 커요 ({n / 1048576:.0f}MB, 한 번에 {MAX_BODY // 1048576}MB까지)"})
        body = json.loads(self.rfile.read(n) or b"{}")
        if docker() and DU.directory():
            with (DATA / "docker-update.lock").open("a") as lock:
                fcntl.flock(lock, fcntl.LOCK_SH)
                if DU.maintenance():
                    return self._send(503, {"error": MAINTENANCE_ERROR})
                return self._post(body)
        return self._post(body)

    def do_POST(self):
        return self._handle_write()

    def do_PUT(self):
        return self._handle_write()

    def do_DELETE(self):
        return self._handle_write()

    def _post(self, body):
        try:
            out = self._dispatch(body)
        except ConfigError as e:
            return self._send(400, {"error": str(e), "errors": e.errors})
        except NotionError as e:
            return self._send(400, {"error": str(e)})
        except Forbidden as e:
            return self._send(403, {"error": str(e)})
        except L.LoginError as e:
            return self._send(400, {"error": str(e)})
        except SystemExit as e:
            return self._send(400, {"error": str(e)})
        except sqlite3.Error as e:
            if not self._responded:
                if _is_db_lock(e):
                    return self._send(503, {"error": DB_BUSY_ERROR})
                return self._send(500, {"error": str(e)})
            return None
        except Exception as e:  # noqa: BLE001
            if not self._responded:
                return self._send(500, {"error": str(e)})
            return None
        if self.path.split("?", 1)[0] not in (
            "/api/view",
            "/api/chat/file-token",
            "/api/global-chat/file-token",
            "/api/push/subscribe",
            "/api/push/unsubscribe",
        ):
            stream.notify(self.server)
        return out


class DashboardHTTPServer(ThreadingHTTPServer):
    """ThreadingHTTPServer that closes active SSE streams cleanly on shutdown."""

    allow_reuse_address = True

    def __init__(self, *args, **kwargs):
        self.stream_hub = stream.StreamHub(self)
        super().__init__(*args, **kwargs)

    def shutdown(self):
        hub = getattr(self, "stream_hub", None)
        if hub is not None:
            hub.close()
        super().shutdown()

    def server_close(self):
        hub = getattr(self, "stream_hub", None)
        if hub is not None:
            hub.close()
        super().server_close()


def serve(port: int | None = None, block: bool = True, *, watch_wake: bool | None = None) -> ThreadingHTTPServer:
    """block False (tp run): serve in a daemon thread and return the server."""
    why = L.docker_problem()
    if why:
        raise SystemExit(why)
    port = port or int(os.environ.get("TP_PORT") or settings()["dashboard_port"])
    host = os.environ.get("TP_HOST", "127.0.0.1")
    srv = DashboardHTTPServer((host, port), H)
    print(f"ticket-pilot dashboard on http://{host}:{port}" + (" (Docker 모드: 모든 접속에 GitHub 로그인)" if docker() else ""),
          flush=True)
    if watch_wake is None:
        watch_wake = (not docker()) and block
    wake_stop = None
    if watch_wake:
        wake_stop = threading.Event()
        wake.start_watcher(wake_stop)
    if block:
        try:
            srv.serve_forever()
        finally:
            if wake_stop is not None:
                wake_stop.set()
                wake.nudge()
    else:
        if wake_stop is not None:
            orig_shutdown = srv.shutdown

            def shutdown_with_wake():
                wake_stop.set()
                wake.nudge()
                return orig_shutdown()

            srv.shutdown = shutdown_with_wake
        threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv
