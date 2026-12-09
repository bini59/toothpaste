"""GitHub OAuth Device Flow credentials, token storage, and status checks."""
from __future__ import annotations

import json
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Any, cast

from ..runtime import DATA
from ..secrets import secret_delete, secret_get, secret_set
from .github import GITHUB_KEYCHAIN, github_token

GITHUB_CLIENT_ID = "Ov23ctfLeH7Zm9ZDeT3p"  # not a secret
GITHUB_OAUTH_KEYCHAIN = "ticket-pilot-github-oauth"
GITHUB_OAUTH_FILE: Path = DATA / "github-oauth.json"
# shortcut: one pending login in memory; a dashboard restart drops it (press 연결 again)
_device: dict[str, Any] = {}

DEVICE_ERRORS: dict[str, str] = {
    "expired_token": "코드가 만료됐어요. 다시 연결해 주세요",
    "access_denied": "GitHub에서 연결을 거부했어요. 다시 연결해 주세요",
}


def _client_id() -> str:
    try:
        raw: object = json.loads(GITHUB_OAUTH_FILE.read_text())
        cid: object = cast(dict[str, Any], raw).get("client_id") if isinstance(raw, dict) else None
    except (OSError, ValueError, AttributeError):
        cid = None
    return str(cid) if isinstance(cid, str) and cid else (secret_get(GITHUB_OAUTH_KEYCHAIN, "client_id") or GITHUB_CLIENT_ID)


def _github_form(url: str, data: dict[str, str]) -> dict[str, Any]:
    req = urllib.request.Request(
        url,
        method="POST",
        headers={"Accept": "application/json"},
        data=urllib.parse.urlencode(data).encode(),
    )
    with urllib.request.urlopen(req, timeout=30) as r:
        return cast(dict[str, Any], json.loads(r.read()))


def _store_github_token(tok: str) -> None:
    if not tok:
        raise RuntimeError("GitHub가 토큰을 보내지 않았어요")
    if not tok.replace("_", "").isalnum():  # it goes into a `security -i` command line (secret_set)
        raise RuntimeError("GitHub가 예상과 다른 형식의 토큰을 보냈어요")
    secret_set(GITHUB_KEYCHAIN, "github", tok)


def github_device_start() -> dict[str, Any]:
    """POST /api/github/device: asks GitHub for a user code; the device_code stays here."""
    cid = _client_id()
    j = _github_form("https://github.com/login/device/code", {"client_id": cid, "scope": "repo workflow"})
    if not j.get("device_code") or not j.get("user_code"):
        raise RuntimeError(f"GitHub가 코드를 주지 않았어요: {j.get('error_description') or j.get('error') or '알 수 없음'}")
    expires, interval = int(j.get("expires_in") or 900), int(j.get("interval") or 5)
    _device.clear()
    _device.update(cid=cid, code=j["device_code"], interval=interval, exp=time.time() + expires)
    return {
        "user_code": j["user_code"],
        "verification_uri": j.get("verification_uri") or "https://github.com/login/device",
        "expires_in": expires,
        "interval": interval,
    }


def github_device_poll() -> dict[str, Any]:
    """POST /api/github/device/poll: {"pending": True, "interval"} until GitHub hands out the token, then stores it
    and returns {"connected": True}. Expired / denied / other errors end the login and raise."""
    d = dict(_device)
    if not d:
        raise RuntimeError("진행 중인 연결이 없어요. 다시 연결해 주세요")
    if float(d["exp"]) < time.time():
        _device.clear()
        raise RuntimeError(DEVICE_ERRORS["expired_token"])
    try:
        j = _github_form(
            "https://github.com/login/oauth/access_token",
            {
                "client_id": str(d["cid"]),
                "device_code": str(d["code"]),
                "grant_type": "urn:ietf:params:oauth:grant-type:device_code",
            },
        )
    except OSError:  # a network blip must not drop a code the owner may already have entered; the expiry above ends it
        return {"pending": True, "interval": d["interval"]}
    same = _device.get("code") == d["code"]  # 새 코드 받기 during this call replaced it: leave the new one alone
    err = j.get("error")
    if err in ("authorization_pending", "slow_down"):
        if err == "slow_down":  # GitHub sends the new interval; RFC 8628 says +5s otherwise
            d["interval"] = int(j.get("interval") or int(d["interval"]) + 5)
            if same:
                _device["interval"] = d["interval"]
        return {"pending": True, "interval": d["interval"]}
    if same:
        _device.clear()
    if err:
        raise RuntimeError(DEVICE_ERRORS.get(str(err)) or f"연결하지 못했어요: {j.get('error_description') or err}")
    _store_github_token(str(j.get("access_token") or ""))
    return {"connected": True}


def github_status() -> dict[str, Any]:
    """Connected account login and scopes; never the token."""
    try:
        tok = github_token()
    except RuntimeError as e:  # secrets.json unreadable: show why on 설정
        return {"connected": True, "error": str(e)}
    if not tok:
        return {"connected": False}
    req = urllib.request.Request(
        "https://api.github.com/user",
        headers={"Authorization": f"Bearer {tok}", "Accept": "application/vnd.github+json"},
    )
    try:
        with urllib.request.urlopen(req, timeout=30) as r:
            body = cast(dict[str, Any], json.loads(r.read()))
            return {
                "connected": True,
                "login": body.get("login"),
                "scopes": [x.strip() for x in (r.headers.get("X-OAuth-Scopes") or "").split(",") if x.strip()],
            }
    except urllib.error.HTTPError as e:
        return {"connected": True, "error": f"GitHub가 토큰을 거절했어요 ({e.code}). 다시 연결해 주세요"}
    except OSError as e:
        return {"connected": True, "error": f"GitHub에 닿지 못했어요: {e}"}


def github_disconnect() -> None:
    secret_delete(GITHUB_KEYCHAIN, "github")
