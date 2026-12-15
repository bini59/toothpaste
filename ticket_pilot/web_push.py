"""Web Push (VAPID ES256 + RFC 8291 aes128gcm) key management, encryption, and async delivery."""
from __future__ import annotations

import base64
import binascii
import fcntl
import http.client
import json
import os
import shutil
import socket
import sqlite3
import subprocess
import tempfile
import threading
import urllib.error
import urllib.parse
import urllib.request
from collections.abc import Iterable
from pathlib import Path
from typing import Any, cast

from . import lan, runtime
from .agent_env import agent_path
from .config_runtime import settings
from .storage.connection import close_db
from .storage.db import db
from .storage.records import now

CRYPTO_SCRIPT: Path = Path(__file__).with_name("web_push_crypto.mjs")
DEFAULT_SUBJECT: str = "mailto:noreply@example.com"
DEFAULT_TTL_S: int = 86400
MAX_ENDPOINT_LEN: int = 2048
MAX_PAYLOAD_BYTES: int = 3072
URGENCY_BY_PRIORITY: dict[str, str] = {
    "urgent": "high",
    "action": "normal",
    "info": "low",
}

_threads_lock = threading.Lock()
_pending_threads: set[threading.Thread] = set()


class WebPushError(RuntimeError):
    """Raised when VAPID key storage, crypto invocation, or push preparation fails."""


def _b64url_decode(raw: str) -> bytes:
    if not raw or any(ch.isspace() for ch in raw):
        raise ValueError("invalid base64url")
    pad = "=" * (-len(raw) % 4)
    standard = raw.replace("-", "+").replace("_", "/") + pad
    try:
        return base64.b64decode(standard, validate=True)
    except binascii.Error as e:
        raise ValueError("invalid base64url") from e


def _node_executable() -> str:
    exe = shutil.which("node", path=agent_path())
    if not exe:
        raise WebPushError("Node.js(node) 실행 파일을 찾지 못했어요")
    return exe


def _run_crypto(command: str, payload: dict[str, Any]) -> dict[str, Any]:
    if not CRYPTO_SCRIPT.is_file():
        raise WebPushError(f"Web Push 암호화 헬퍼가 없어요: {CRYPTO_SCRIPT}")
    try:
        proc = subprocess.run(
            [_node_executable(), str(CRYPTO_SCRIPT), command],
            input=json.dumps(payload),
            capture_output=True,
            text=True,
            timeout=15,
        )
    except (OSError, subprocess.TimeoutExpired) as e:
        raise WebPushError(f"Web Push 암호화 실행에 실패했어요: {e}") from None
    if proc.returncode != 0:
        err = (proc.stderr or proc.stdout or "").strip()
        raise WebPushError(f"Web Push 암호화 오류 ({command}): {err or proc.returncode}")
    try:
        out: Any = json.loads(proc.stdout)
    except ValueError as e:
        raise WebPushError(f"Web Push 암호화 응답을 읽지 못했어요: {e}") from None
    if not isinstance(out, dict):
        raise WebPushError("Web Push 암호화 응답 형식이 올바르지 않아요")
    return cast(dict[str, Any], out)


def instance_name() -> str:
    """Display name of this ticket-pilot instance for manifest, /api/meta, and push payloads."""
    st = settings()
    name = str(st.get("instance_name") or "").strip()
    if name:
        return name
    owner = str(st.get("owner_name") or "").strip()
    if owner and owner != "the user":
        return owner
    return socket.gethostname() or "toothpaste"


def default_server_url() -> str:
    """Fallback backend server origin when a push subscription did not record server_url."""
    pub = lan.normalize_origin(os.environ.get("TP_PUBLIC_URL"))
    if pub:
        return pub
    port = int(os.environ.get("TP_PORT") or settings()["dashboard_port"])
    return f"http://127.0.0.1:{port}"


def vapid_subject() -> str:
    """RFC 8292 `sub` claim (https:// public origin or mailto:)."""
    pub = lan.public_url()
    if pub:
        return pub
    env_sub = os.environ.get("TP_VAPID_SUBJECT", "").strip()
    if env_sub.startswith(("mailto:", "https://")):
        return env_sub
    return DEFAULT_SUBJECT


def vapid_key_path() -> Path:
    """Where the persistent VAPID P-256 keypair JSON is stored (mode 600)."""
    override = os.environ.get("TP_VAPID_KEY_FILE", "").strip()
    if override:
        return Path(override).expanduser()
    if runtime.DATA != runtime.ROOT / "data":
        return runtime.DATA / "secrets" / "vapid.json"
    if str(runtime.DB_PATH) != ":memory:":
        return runtime.DB_PATH.parent / "secrets" / "vapid.json"
    return runtime.DATA / "secrets" / "vapid.json"


def _valid_vapid_pair(data: Any) -> dict[str, str] | None:
    if not isinstance(data, dict):
        return None
    d = cast(dict[str, Any], data)
    pub = d.get("public_key")
    priv = d.get("private_key")
    if not isinstance(pub, str) or not isinstance(priv, str) or not pub or not priv:
        return None
    try:
        pub_raw = _b64url_decode(pub)
        priv_raw = _b64url_decode(priv)
    except ValueError:
        return None
    if len(pub_raw) != 65 or pub_raw[0] != 0x04 or len(priv_raw) != 32:
        return None
    return {"public_key": pub, "private_key": priv}


def _read_vapid_file(path: Path) -> dict[str, str] | None:
    try:
        mode = path.stat().st_mode & 0o777
    except FileNotFoundError:
        return None
    if mode & 0o077:
        raise WebPushError(f"{path} 권한이 {mode:o}이라 읽지 않았어요. 600이어야 해요: chmod 600 {path}")
    try:
        parsed: Any = json.loads(path.read_text(encoding="utf-8"))
    except ValueError as e:
        raise WebPushError(f"{path}이 JSON이 아니에요: {e}") from None
    pair = _valid_vapid_pair(parsed)
    if pair is None:
        raise WebPushError(f"{path}의 VAPID 키 형식이 올바르지 않아요")
    return pair


def _write_vapid_file(path: Path, keys: dict[str, str]) -> None:
    folder = path.parent
    folder.mkdir(parents=True, exist_ok=True, mode=0o700)
    folder.chmod(0o700)
    fd, tmp = tempfile.mkstemp(dir=folder, prefix=".vapid-")
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            json.dump(keys, f, indent=1)
            f.write("\n")
            f.flush()
            os.fsync(f.fileno())
        os.replace(tmp, path)
    except BaseException:
        Path(tmp).unlink(missing_ok=True)
        raise


def get_vapid_keys(path: Path | None = None) -> dict[str, str]:
    """Load existing VAPID P-256 keypair or atomically generate and persist a new one."""
    target = path or vapid_key_path()
    existing = _read_vapid_file(target)
    if existing is not None:
        return existing

    target.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    target.parent.chmod(0o700)
    lock_path = target.with_name(target.name + ".lock")
    with lock_path.open("a", encoding="utf-8") as lock_file:
        fcntl.flock(lock_file, fcntl.LOCK_EX)
        existing = _read_vapid_file(target)
        if existing is not None:
            return existing
        generated = _run_crypto("generate-vapid", {})
        pair = _valid_vapid_pair(generated)
        if pair is None:
            raise WebPushError("생성된 VAPID 키 형식이 올바르지 않아요")
        _write_vapid_file(target, pair)
        return pair


def vapid_public_key(path: Path | None = None) -> str:
    """Return the URL-safe base64 VAPID P-256 uncompressed public key."""
    return get_vapid_keys(path)["public_key"]


def _normalize_server_url(raw: Any) -> str | None:
    if raw is None:
        return None
    if not isinstance(raw, str):
        raise ValueError("server_url은 문자열이어야 해요")
    s = raw.strip().rstrip("/")
    if not s:
        return None
    try:
        parsed = urllib.parse.urlsplit(s)
        port = parsed.port
    except ValueError:
        raise ValueError("server_url 형식이 올바르지 않아요") from None
    if (
        parsed.scheme not in ("http", "https")
        or not parsed.hostname
        or "@" in parsed.netloc
        or parsed.query
        or parsed.fragment
    ):
        raise ValueError("server_url은 http:// 또는 https:// 주소여야 해요")
    host = parsed.hostname.lower()
    host_fmt = f"[{host}]" if ":" in host else host
    default_port = 80 if parsed.scheme == "http" else 443
    suffix = "" if port in (None, default_port) else f":{port}"
    path = parsed.path.rstrip("/")
    return f"{parsed.scheme}://{host_fmt}{suffix}{path}"


def validate_subscription(data: Any) -> dict[str, str | None]:
    """Validate and normalize a Web Push subscription payload from a browser."""
    if not isinstance(data, dict):
        raise ValueError("구독 정보는 JSON 객체여야 해요")
    body = cast(dict[str, Any], data)
    endpoint = body.get("endpoint")
    if not isinstance(endpoint, str) or not endpoint.strip():
        raise ValueError("endpoint가 필요해요")
    endpoint = endpoint.strip()
    if len(endpoint) > MAX_ENDPOINT_LEN:
        raise ValueError("endpoint 길이가 너무 길어요")
    try:
        parsed = urllib.parse.urlsplit(endpoint)
        _ = parsed.port
    except ValueError:
        raise ValueError("endpoint URL 형식이 올바르지 않아요") from None
    if parsed.scheme != "https" or not parsed.hostname or "@" in parsed.netloc:
        raise ValueError("endpoint는 https:// 주소여야 해요")

    keys_raw = body.get("keys")
    keys: dict[str, Any] = cast(dict[str, Any], keys_raw) if isinstance(keys_raw, dict) else body
    p256dh = keys.get("p256dh")
    auth = keys.get("auth")
    if not isinstance(p256dh, str) or not p256dh.strip():
        raise ValueError("keys.p256dh가 필요해요")
    if not isinstance(auth, str) or not auth.strip():
        raise ValueError("keys.auth가 필요해요")
    p256dh = p256dh.strip()
    auth = auth.strip()
    try:
        pub_raw = _b64url_decode(p256dh)
        auth_raw = _b64url_decode(auth)
    except ValueError:
        raise ValueError("p256dh 또는 auth base64url 형식이 올바르지 않아요") from None
    if len(pub_raw) != 65 or pub_raw[0] != 0x04:
        raise ValueError("p256dh는 비압축 P-256 공개키(65바이트)여야 해요")
    if len(auth_raw) != 16:
        raise ValueError("auth 시크릿은 16바이트여야 해요")

    server_url = _normalize_server_url(body.get("server_url") if "server_url" in body else body.get("serverUrl"))
    return {
        "endpoint": endpoint,
        "p256dh": p256dh,
        "auth": auth,
        "server_url": server_url,
    }


def save_subscription(
    con: sqlite3.Connection,
    sub: dict[str, str | None],
    *,
    login: str | None = None,
    actor: str | None = None,
) -> dict[str, Any]:
    """Insert or update a push subscription row."""
    ts = now()
    con.execute(
        """INSERT INTO push_subscriptions(endpoint, p256dh, auth, login, actor, server_url, created_at, updated_at)
           VALUES(?, ?, ?, ?, ?, ?, ?, ?)
           ON CONFLICT(endpoint) DO UPDATE SET
             p256dh=excluded.p256dh,
             auth=excluded.auth,
             login=excluded.login,
             actor=excluded.actor,
             server_url=excluded.server_url,
             updated_at=excluded.updated_at""",
        (sub["endpoint"], sub["p256dh"], sub["auth"], login, actor, sub.get("server_url"), ts, ts),
    )
    return {
        "endpoint": sub["endpoint"],
        "server_url": sub.get("server_url"),
        "updated_at": ts,
    }


def delete_subscription(con: sqlite3.Connection, endpoint: str) -> int:
    """Delete a subscription by endpoint and return deleted row count."""
    cur = con.execute("DELETE FROM push_subscriptions WHERE endpoint=?", (endpoint,))
    return cur.rowcount


def subscription_status(con: sqlite3.Connection, endpoint: str | None = None) -> dict[str, Any]:
    """Return VAPID public key, total subscription count, and optional endpoint subscription state."""
    pub = vapid_public_key()
    count_row = con.execute("SELECT COUNT(*) FROM push_subscriptions").fetchone()
    count = int(count_row[0]) if count_row is not None else 0
    out: dict[str, Any] = {"public_key": pub, "subscriptions_count": count}
    if endpoint:
        row = con.execute("SELECT endpoint, server_url, updated_at FROM push_subscriptions WHERE endpoint=?", (endpoint,)).fetchone()
        out["subscribed"] = row is not None
        if row is not None:
            out["server_url"] = row["server_url"]
            out["updated_at"] = row["updated_at"]
    return out


def sign_vapid_jwt(
    endpoint: str,
    *,
    keys: dict[str, str] | None = None,
    subject: str | None = None,
    exp: int | None = None,
) -> dict[str, Any]:
    """Sign a VAPID ES256 JWT and return jwt + Authorization header value."""
    pair = keys or get_vapid_keys()
    payload: dict[str, Any] = {
        "endpoint": endpoint,
        "subject": subject or vapid_subject(),
        "public_key": pair["public_key"],
        "private_key": pair["private_key"],
    }
    if exp is not None:
        payload["exp"] = exp
    return _run_crypto("sign-vapid", payload)


def verify_vapid_jwt(jwt: str, public_key: str) -> dict[str, Any]:
    """Verify an ES256 VAPID JWT against an uncompressed P-256 public key."""
    return _run_crypto("verify-vapid", {"jwt": jwt, "public_key": public_key})


def encrypt_payload(
    payload: str,
    p256dh: str,
    auth: str,
    *,
    salt: str | None = None,
    as_private_key: str | None = None,
) -> dict[str, Any]:
    """Encrypt a UTF-8 Web Push payload using RFC 8291 aes128gcm."""
    req: dict[str, Any] = {"payload": payload, "p256dh": p256dh, "auth": auth}
    if salt is not None:
        req["salt"] = salt
    if as_private_key is not None:
        req["as_private_key"] = as_private_key
    return _run_crypto("encrypt-payload", req)


def decrypt_payload(body_b64: str, *, ua_private_key: str, ua_public_key: str, auth: str) -> dict[str, Any]:
    """Decrypt an RFC 8291 aes128gcm payload body (for verification and testing)."""
    return _run_crypto(
        "decrypt-payload",
        {
            "body_b64": body_b64,
            "ua_private_key": ua_private_key,
            "ua_public_key": ua_public_key,
            "auth": auth,
        },
    )


def build_payload(
    *,
    title: str,
    body: str,
    href: str,
    server_url: str,
    instance: str,
    priority: str,
    tag: str,
    notification_id: int | None = None,
) -> dict[str, Any]:
    """Build a size-bounded JSON notification payload for the Service Worker."""
    clean_title = (title or "toothpaste 알림").strip()[:200]
    clean_body = (body or "").strip()[:600]
    payload: dict[str, Any] = {
        "title": clean_title,
        "body": clean_body,
        "href": href or "#inbox",
        "serverUrl": server_url,
        "instanceName": instance,
        "priority": priority,
        "tag": tag,
    }
    if notification_id is not None:
        payload["id"] = notification_id

    while len(json.dumps(payload, ensure_ascii=False).encode("utf-8")) > MAX_PAYLOAD_BYTES and payload["body"]:
        cur_body = cast(str, payload["body"])
        next_len = max(0, len(cur_body) - 80)
        payload["body"] = (cur_body[:next_len] + "…") if next_len > 0 else ""
        if next_len == 0:
            break
    return payload


def send_http(endpoint: str, body: bytes, headers: dict[str, str], *, timeout: float = 10.0) -> int:
    """POST encrypted Web Push bytes to a push service endpoint and return HTTP status code."""
    req = urllib.request.Request(endpoint, data=body, headers=headers, method="POST")
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            return int(resp.status)
    except urllib.error.HTTPError as e:
        return int(e.code)


def _delete_expired_endpoints(endpoints: Iterable[str], db_path: Path | None = None) -> None:
    targets = [e for e in endpoints if e]
    if not targets:
        return
    if db_path is not None and str(db_path) != ":memory:":
        con = sqlite3.connect(db_path, timeout=30)
        try:
            con.execute("PRAGMA busy_timeout=30000")
            con.executemany("DELETE FROM push_subscriptions WHERE endpoint=?", [(e,) for e in targets])
            con.commit()
        finally:
            con.close()
        return
    con = db()
    try:
        con.executemany("DELETE FROM push_subscriptions WHERE endpoint=?", [(e,) for e in targets])
        con.commit()
    finally:
        close_db(con)


def deliver_notification(
    *,
    subscriptions: list[dict[str, Any]],
    title: str,
    body: str,
    href: str,
    priority: str,
    tag: str,
    notification_id: int | None = None,
    instance: str | None = None,
    fallback_server_url: str | None = None,
    vapid_path: Path | None = None,
    db_path: Path | None = None,
) -> dict[str, int]:
    """Encrypt and send a notification to all provided subscriptions, pruning 404/410 endpoints."""
    if not subscriptions:
        return {"sent": 0, "failed": 0, "expired": 0}
    keys = get_vapid_keys(vapid_path)
    subject = vapid_subject()
    eff_instance = instance or instance_name()
    eff_fallback_url = fallback_server_url or default_server_url()

    grouped: dict[str, list[dict[str, Any]]] = {}
    for sub in subscriptions:
        s_url = str(sub.get("server_url") or "").strip() or eff_fallback_url
        grouped.setdefault(s_url, []).append(sub)

    sent = 0
    failed = 0
    expired_endpoints: list[str] = []
    urgency = URGENCY_BY_PRIORITY.get(priority, "normal")

    for s_url, group_subs in grouped.items():
        payload_json = json.dumps(
            build_payload(
                title=title,
                body=body,
                href=href,
                server_url=s_url,
                instance=eff_instance,
                priority=priority,
                tag=tag,
                notification_id=notification_id,
            ),
            ensure_ascii=False,
        )
        batch = _run_crypto(
            "prepare-batch",
            {
                "subject": subject,
                "public_key": keys["public_key"],
                "private_key": keys["private_key"],
                "payload": payload_json,
                "subscriptions": [
                    {
                        "endpoint": s["endpoint"],
                        "p256dh": s["p256dh"],
                        "auth": s["auth"],
                    }
                    for s in group_subs
                ],
            },
        )
        for raw_item in cast(list[Any], batch.get("results") or []):
            if not isinstance(raw_item, dict):
                continue
            item = cast(dict[str, Any], raw_item)
            endpoint = str(item.get("endpoint") or "")
            if not item.get("ok"):
                failed += 1
                continue
            try:
                raw_body = base64.b64decode(str(item["body_b64"]))
                headers = {
                    "Content-Type": "application/octet-stream",
                    "Content-Encoding": "aes128gcm",
                    "TTL": str(DEFAULT_TTL_S),
                    "Urgency": urgency,
                    "Authorization": str(item["authorization"]),
                }
                status = send_http(endpoint, raw_body, headers)
            except (OSError, ValueError, http.client.HTTPException):
                failed += 1
                continue
            if status in (404, 410):
                expired_endpoints.append(endpoint)
            elif 200 <= status < 300:
                sent += 1
            else:
                failed += 1

    if expired_endpoints:
        _delete_expired_endpoints(expired_endpoints, db_path=db_path)

    return {"sent": sent, "failed": failed, "expired": len(expired_endpoints)}


def _deliver_worker(kwargs: dict[str, Any]) -> None:
    try:
        deliver_notification(**kwargs)
    except Exception:  # noqa: BLE001  background push delivery must never raise unhandled thread exceptions
        pass
    finally:
        cur = threading.current_thread()
        with _threads_lock:
            _pending_threads.discard(cur)


def dispatch_notification(
    con: sqlite3.Connection,
    *,
    notification_id: int,
    title: str,
    body: str,
    href: str,
    priority: str,
) -> bool:
    """Queue asynchronous Web Push delivery if any push subscriptions exist."""
    try:
        rows = con.execute("SELECT endpoint, p256dh, auth, server_url FROM push_subscriptions").fetchall()
    except sqlite3.OperationalError:
        return False
    if not rows:
        return False

    subs = [dict(r) for r in rows]
    kwargs: dict[str, Any] = {
        "subscriptions": subs,
        "title": title,
        "body": body,
        "href": href,
        "priority": priority,
        "tag": f"tp-{notification_id}",
        "notification_id": notification_id,
        "instance": instance_name(),
        "fallback_server_url": default_server_url(),
        "vapid_path": vapid_key_path(),
        "db_path": runtime.DB_PATH,
    }
    t = threading.Thread(target=_deliver_worker, args=(kwargs,), daemon=False, name=f"tp-push-{notification_id}")
    with _threads_lock:
        _pending_threads.add(t)
    t.start()
    return True


def flush(timeout: float = 5.0) -> None:
    """Wait for any in-flight background Web Push threads (used in tests)."""
    while True:
        with _threads_lock:
            pending = list(_pending_threads)
        if not pending:
            return
        for t in pending:
            t.join(timeout=timeout)
            if t.is_alive():
                return
