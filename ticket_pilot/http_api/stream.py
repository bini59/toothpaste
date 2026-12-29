"""Dashboard Server-Sent Events (SSE) stream hub and endpoint (Python stdlib only)."""
from __future__ import annotations

import hashlib
import json
import os
import select
import socket
import sqlite3
import threading
import time
from pathlib import Path
from typing import Any

from .. import runtime
from ..storage import config_io
from .. import lan as L

TOPICS = ("state", "projects", "monitoring", "chat", "automations")
MAX_CONNECTIONS = 32
POLL_INTERVAL = 0.2
HEARTBEAT_INTERVAL = 20.0
WRITE_TIMEOUT = 5.0
RETRY_MS = 3000

_TOPIC_QUERIES: dict[str, tuple[str, ...]] = {
    "state": (
        "SELECT gid, key, name, section, due_on, deps_json, stage, skip, completed, assigned, repo_override, "
        "reply, approve_requested_at, approve_error, ms_done_at, milestone_error, check_override, "
        "check_override_sha, review_override, review_override_sha, done_at, open_deps, in_milestone, "
        "last_seen, asana_modified_at FROM tickets ORDER BY gid",
        "SELECT id, ticket_gid, repo, state, ws_status, ws_comment, block_reason, updated_at, removed_at FROM runs ORDER BY id",
        "SELECT url, title, state, is_draft, head_sha, base, merged_at, mergeable, prod_at, prod_note, "
        "conflict_sha, updated_at FROM prs ORDER BY url",
        "SELECT id, pr_url, head_sha, name, status, finished_at, attempt FROM checks ORDER BY id",
        "SELECT COUNT(*), COALESCE(MAX(id), 0), COALESCE(MAX(rework_at), '') FROM reviews",
        "SELECT id, repo, status, step, mode, version, release_pr_url, prs_json, merged_at, finished_at, "
        "reason FROM releases ORDER BY id DESC LIMIT 100",
        "SELECT repo, staging_head, ahead, hotfixes, via_ahead, pipeline, verdict, checked_at "
        "FROM staging_diffs ORDER BY repo",
        "SELECT k, v FROM meta WHERE k IN ('last_sync', 'last_scan', 'release_hold', 'last_diff_scan', "
        "'update_check', 'automations', 'dev_servers') ORDER BY k",
        "SELECT k, v FROM meta WHERE k LIKE 'stall_state:%' ORDER BY k",
        "SELECT COUNT(*), COALESCE(MAX(id), 0) FROM settings_history",
        "SELECT ns, k, v FROM config_global ORDER BY ns, k",
        "SELECT name, updated_at FROM config_repos ORDER BY name",
        "SELECT id, name, source, asana_gid, extra FROM config_projects ORDER BY id",
        "SELECT COUNT(*), COALESCE(MAX(id), 0) FROM events WHERE kind != 'view' AND ticket_gid IS NOT NULL",
    ),
    "projects": (
        "SELECT id, name, source, asana_gid, extra FROM config_projects ORDER BY id",
        "SELECT project_id, repo, pos, role, is_default FROM config_project_repos ORDER BY project_id, pos",
        "SELECT name, updated_at FROM config_repos ORDER BY name",
        "SELECT COUNT(*), COALESCE(MAX(id), 0), SUM(CASE WHEN read_at IS NULL THEN 1 ELSE 0 END), "
        "COALESCE(MAX(read_at), '') FROM notifications",
        "SELECT v FROM config_global WHERE ns = 'settings' AND k = 'notifications'",
        "SELECT id, project_id, repo, title, updated_at, read_id FROM chat_conversations ORDER BY id",
        "SELECT COUNT(*), COALESCE(MAX(id), 0), SUM(CASE WHEN text IS NULL THEN 1 ELSE 0 END), "
        "COALESCE(MAX(finished_at), '') FROM chat_messages",
    ),
    "monitoring": (
        "SELECT COUNT(*), COALESCE(MAX(id), 0) FROM events WHERE kind != 'view'",
        "SELECT COUNT(*), COALESCE(MAX(id), 0), COALESCE(MAX(created_at), ''), COALESCE(MAX(rework_at), ''), "
        "SUM(CASE WHEN posted != 0 THEN 1 ELSE 0 END) FROM reviews",
        "SELECT k, v FROM meta WHERE k IN ('automations', 'automation_runs', 'gardener_runs') ORDER BY k",
        "SELECT COUNT(*), COALESCE(MAX(id), 0), SUM(CASE WHEN status = 'running' THEN 1 ELSE 0 END), "
        "COALESCE(MAX(finished_at), '') FROM gardener_runs",
        "SELECT COUNT(*), COALESCE(MAX(id), 0), SUM(CASE WHEN status = 'pending' THEN 1 ELSE 0 END), "
        "COALESCE(MAX(decided_at), '') FROM gardener_proposals",
        "SELECT COUNT(*), COALESCE(MAX(id), 0), SUM(CASE WHEN status = 'open' THEN 1 ELSE 0 END), "
        "SUM(CASE WHEN status = 'encoded' THEN 1 ELSE 0 END) FROM review_findings",
    ),
    "chat": (
        "SELECT id, project_id, repo, title, updated_at, read_id FROM chat_conversations ORDER BY id",
        "SELECT COUNT(*), COALESCE(MAX(id), 0), SUM(CASE WHEN text IS NULL THEN 1 ELSE 0 END), "
        "COALESCE(MAX(finished_at), '') FROM chat_messages",
        "SELECT id, title, draft_json, is_main, updated_at FROM global_chat_conversations ORDER BY id",
        "SELECT COUNT(*), COALESCE(MAX(id), 0), SUM(CASE WHEN text IS NULL THEN 1 ELSE 0 END), "
        "COALESCE(MAX(finished_at), ''), SUM(CASE WHEN failed != 0 THEN 1 ELSE 0 END) "
        "FROM global_chat_messages",
        "SELECT COUNT(*), COALESCE(MAX(id), 0), SUM(CASE WHEN read_at IS NULL THEN 1 ELSE 0 END), "
        "COALESCE(MAX(read_at), '') FROM notifications",
        "SELECT v FROM config_global WHERE ns = 'settings' AND k = 'notifications'",
    ),
    "automations": (
        "SELECT id, name, description, enabled, schedule_kind, schedule_spec, timezone, prompt, "
        "project_id, repo, agent_json, timeout_min, notify_mode, builder_chat_id, "
        "last_run_at, next_run_at, last_status, updated_at FROM routines ORDER BY id",
        "SELECT COUNT(*), COALESCE(MAX(id), 0), SUM(CASE WHEN status = 'running' THEN 1 ELSE 0 END), "
        "COALESCE(MAX(finished_at), '') FROM routine_runs",
        "SELECT id, routine_id, status, started_at, finished_at, summary, error, notify_skipped "
        "FROM routine_runs ORDER BY id DESC LIMIT 50",
        "SELECT id, routine_id, title, draft_json, updated_at FROM routine_builder_chats ORDER BY id",
        "SELECT COUNT(*), COALESCE(MAX(id), 0), SUM(CASE WHEN text IS NULL THEN 1 ELSE 0 END), "
        "COALESCE(MAX(finished_at), ''), SUM(CASE WHEN failed != 0 THEN 1 ELSE 0 END) "
        "FROM routine_builder_messages",
    ),
}

_HUB_LOCK = threading.Lock()


class _Client:
    """Per-connection SSE event queue and wakeup flag."""

    def __init__(self) -> None:
        self.lock = threading.Lock()
        self.wakeup = threading.Event()
        self.topics: set[str] = set()
        self.version = 0
        self.closed = False

    def push(self, topics: tuple[str, ...], version: int) -> None:
        with self.lock:
            if self.closed:
                return
            self.topics.update(topics)
            self.version = version
            self.wakeup.set()

    def pop(self) -> tuple[tuple[str, ...], int, bool]:
        with self.lock:
            ordered = tuple(topic for topic in TOPICS if topic in self.topics)
            self.topics.clear()
            version = self.version
            closed = self.closed
            if not closed:
                self.wakeup.clear()
            return ordered, version, closed

    def close(self) -> None:
        with self.lock:
            self.closed = True
            self.wakeup.set()


def _open_ro(path: Path) -> sqlite3.Connection | None:
    if not path.is_file():
        return None
    con = sqlite3.connect(str(path), timeout=1.0)
    try:
        con.execute("PRAGMA query_only = ON")
        con.execute("PRAGMA busy_timeout = 1000")
    except Exception:
        con.close()
        raise
    return con


def _hash_queries(con: sqlite3.Connection, queries: tuple[str, ...]) -> bytes:
    h = hashlib.blake2b(digest_size=8)
    for idx, query in enumerate(queries):
        h.update(f"#{idx}:".encode())
        try:
            rows = con.execute(query).fetchall()
        except sqlite3.OperationalError as exc:
            h.update(f"ERR:{exc}".encode())
            continue
        for row in rows:
            h.update(repr(row).encode())
            h.update(b"\n")
    return h.digest()


def _fingerprints(con: sqlite3.Connection | None) -> dict[str, bytes]:
    if con is None:
        return {topic: b"" for topic in TOPICS}
    started = not con.in_transaction
    if started:
        con.execute("BEGIN")
    try:
        return {topic: _hash_queries(con, queries) for topic, queries in _TOPIC_QUERIES.items()}
    finally:
        if started and con.in_transaction:
            try:
                con.rollback()
            except sqlite3.Error:
                pass


def _capture_baseline() -> dict[str, bytes]:
    try:
        con = _open_ro(Path(runtime.DB_PATH))
    except sqlite3.Error:
        return {topic: b"" for topic in TOPICS}
    if con is None:
        return {topic: b"" for topic in TOPICS}
    try:
        return _fingerprints(con)
    except sqlite3.Error:
        return {topic: b"" for topic in TOPICS}
    finally:
        con.close()


class StreamHub:
    """Broadcasts lightweight DB change topics to active SSE clients."""

    def __init__(self, srv: Any) -> None:
        self._server = srv
        self._lock = threading.Lock()
        self._clients: set[_Client] = set()
        self._extra_connections = 0
        self._version = 1
        self._closed = threading.Event()
        self._wake = threading.Event()
        self._poller: threading.Thread | None = None
        self._baseline: dict[str, bytes] | None = None

    @property
    def closed(self) -> bool:
        return self._closed.is_set()

    def server_is_stopping(self) -> bool:
        return self._server_is_stopping()

    def _server_is_stopping(self) -> bool:
        if self._closed.is_set():
            return True
        if getattr(self._server, "_BaseServer__shutdown_request", False):
            return True
        sock = getattr(self._server, "socket", None)
        if sock is not None:
            try:
                if sock.fileno() < 0:
                    return True
            except OSError:
                return True
        return False

    def subscribe(self) -> tuple[_Client, int] | None:
        with self._lock:
            if self._closed.is_set() or (len(self._clients) + self._extra_connections) >= MAX_CONNECTIONS:
                return None
            need_baseline = self._baseline is None
        baseline = _capture_baseline() if need_baseline else None
        with self._lock:
            if self._closed.is_set() or (len(self._clients) + self._extra_connections) >= MAX_CONNECTIONS:
                return None
            if self._baseline is None:
                self._baseline = baseline if baseline is not None else _capture_baseline()
            client = _Client()
            self._clients.add(client)
            version = self._version
            if self._poller is None or not self._poller.is_alive():
                self._poller = threading.Thread(target=self._poll_loop, daemon=True)
                self._poller.start()
            return client, version

    def acquire_slot(self) -> threading.Event | None:
        with self._lock:
            if self._closed.is_set() or (len(self._clients) + self._extra_connections) >= MAX_CONNECTIONS:
                return None
            self._extra_connections += 1
            return self._closed

    def release_slot(self) -> None:
        with self._lock:
            self._extra_connections = max(0, self._extra_connections - 1)

    def unsubscribe(self, client: _Client) -> None:
        client.close()
        with self._lock:
            self._clients.discard(client)
            if not self._clients:
                self._baseline = None
                self._wake.set()

    def notify(self) -> None:
        with self._lock:
            has_clients = bool(self._clients)
        if has_clients and not self._closed.is_set():
            self._wake.set()

    def close(self) -> None:
        self._closed.set()
        with self._lock:
            clients = list(self._clients)
            poller = self._poller
        for client in clients:
            client.close()
        self._wake.set()
        if poller is not None and poller is not threading.current_thread() and poller.is_alive():
            poller.join(timeout=1.0)

    def _broadcast_changes(self, current: dict[str, bytes]) -> None:
        with self._lock:
            if self._closed.is_set() or not self._clients:
                return
            baseline = self._baseline
            if baseline is None:
                self._baseline = current
                return
            changed = tuple(topic for topic in TOPICS if current.get(topic) != baseline.get(topic))
            if not changed:
                return
            self._baseline = current
            self._version += 1
            version = self._version
            clients = list(self._clients)
        if "state" in changed or "projects" in changed:
            config_io.config_cache_clear()
        for client in clients:
            client.push(changed, version)

    def _poll_loop(self) -> None:
        con: sqlite3.Connection | None = None
        con_key: tuple[str, int | None] | None = None
        last_data_version: int | None = None

        def close_conn() -> None:
            nonlocal con, con_key, last_data_version
            if con is not None:
                try:
                    con.close()
                except sqlite3.Error:
                    pass
                con = None
            con_key = None
            last_data_version = None

        try:
            while not self._server_is_stopping():
                self._wake.clear()
                with self._lock:
                    if not self._clients:
                        if self._poller is threading.current_thread():
                            self._poller = None
                        break
                try:
                    db_path = Path(runtime.DB_PATH)
                    try:
                        ino = os.stat(db_path).st_ino
                    except OSError:
                        ino = None
                    want_key = (str(db_path), ino)
                    if con is not None and con_key != want_key:
                        close_conn()
                    if con is None and ino is not None:
                        con = _open_ro(db_path)
                        if con is not None:
                            con_key = want_key
                            last_data_version = None
                    if con is not None:
                        dv_row = con.execute("PRAGMA data_version").fetchone()
                        dv = int(dv_row[0]) if dv_row else None
                        if last_data_version is None or dv != last_data_version:
                            last_data_version = dv
                            self._broadcast_changes(_fingerprints(con))
                except sqlite3.Error:
                    close_conn()
                self._wake.wait(POLL_INTERVAL)
        finally:
            close_conn()
            with self._lock:
                if self._poller is threading.current_thread():
                    self._poller = None
            if self._server_is_stopping():
                self.close()


def hub_for(srv: Any) -> StreamHub:
    hub = getattr(srv, "stream_hub", None)
    if hub is not None:
        return hub
    with _HUB_LOCK:
        hub = getattr(srv, "_stream_hub", None)
        if hub is None:
            hub = StreamHub(srv)
            srv._stream_hub = hub
        return hub


def notify(srv: Any) -> None:
    if srv is None:
        return
    hub = getattr(srv, "stream_hub", None) or getattr(srv, "_stream_hub", None)
    if hub is not None:
        hub.notify()


def write_frame(req: Any, payload: bytes) -> None:
    req.wfile.write(payload)
    req.wfile.flush()


def _write_frame(req: Any, payload: bytes) -> None:
    write_frame(req, payload)


def peer_closed(sock: Any) -> bool:
    if not hasattr(sock, "fileno") or not hasattr(sock, "recv"):
        return False
    try:
        readable, _, _ = select.select([sock], [], [], 0)
    except (ValueError, OSError):
        return True
    if not readable:
        return False
    peek = getattr(socket, "MSG_PEEK", 0)
    if not peek:
        return False
    try:
        return sock.recv(1, peek) == b""
    except BlockingIOError:
        return False
    except OSError:
        return True


def _peer_closed(sock: Any) -> bool:
    return peer_closed(sock)


def get_stream(req) -> None:
    hub = hub_for(req.server)
    sub = hub.subscribe()
    if sub is None:
        if hub.closed:
            return req._send(503, {"error": "서버가 종료 중이에요"})
        return req._send(
            503,
            {"error": "실시간 연결 한도에 도달했어요. 잠시 뒤 다시 시도하세요"},
            headers=[("Retry-After", "5")],
        )

    client, initial_version = sub
    req.close_connection = True
    try:
        req.connection.settimeout(WRITE_TIMEOUT)
    except OSError:
        pass

    try:
        req.send_response(200)
        req.send_header("Content-Type", "text/event-stream; charset=utf-8")
        req.send_header("Cache-Control", "no-cache")
        req.send_header("Connection", "close")
        req.send_header("X-Accel-Buffering", "no")
        req.end_headers()
        _write_frame(
            req,
            f"retry: {RETRY_MS}\nevent: ready\n"
            f"data: {json.dumps({'topics': list(TOPICS), 'version': initial_version})}\n\n".encode(),
        )

        last_activity = time.monotonic()
        last_auth_check = last_activity
        while not client.closed and not hub.closed:
            remaining = max(0.01, HEARTBEAT_INTERVAL - (time.monotonic() - last_activity))
            signaled = client.wakeup.wait(timeout=min(remaining, 1.0))
            topics, version, closed = client.pop()
            if closed or hub.closed:
                break
            now = time.monotonic()
            if not req.local and now - last_auth_check >= HEARTBEAT_INTERVAL:
                try:
                    if L.session_login(req._session_token(), L.org()) is None:
                        break
                except sqlite3.Error:
                    pass
                last_auth_check = now
            if topics:
                _write_frame(
                    req,
                    f"id: {version}\nevent: update\n"
                    f"data: {json.dumps({'topics': list(topics), 'version': version})}\n\n".encode(),
                )
                last_activity = now
            elif not signaled:
                if _peer_closed(req.connection):
                    break
                if now - last_activity >= HEARTBEAT_INTERVAL:
                    _write_frame(req, b": keep-alive\n\n")
                    last_activity = now
    except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError, TimeoutError, OSError, ValueError):
        pass
    finally:
        hub.unsubscribe(client)
