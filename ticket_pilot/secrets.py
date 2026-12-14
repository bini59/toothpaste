"""TP-162 secret store: macOS login keychain or mode-600 secrets.json."""
from __future__ import annotations

import fcntl
import json
import os
import re
import subprocess
import sys
import tempfile
from collections.abc import Generator
from contextlib import contextmanager
from pathlib import Path
from typing import Any, cast

# macOS: the login keychain (`security`). Elsewhere: SECRETS_FILE, {service: {account: value}}, mode 600 in a 700 folder.
KEYCHAIN: bool = sys.platform == "darwin"
# Docker mode: TP_SECRETS_FILE points into the data volume
SECRETS_FILE: Path = Path(os.environ.get("TP_SECRETS_FILE") or Path.home() / ".config" / "ticket-pilot" / "secrets.json")
_SECRET_RE: re.Pattern[str] = re.compile(r"[\w./:+=-]+")  # names and values go into a `security -i` command line on macOS
EXIT_PATH: re.Pattern[str] = re.compile(r"(without marking the PR ready); log [^\n]*", re.IGNORECASE)
PRIVATE_KEY: re.Pattern[str] = re.compile(
    r"-----BEGIN [^-\r\n]*PRIVATE KEY-----.*?(?:-----END [^-\r\n]*PRIVATE KEY-----|\Z)",
    re.DOTALL,
)
QUOTED_VALUE: str = r'''(?:"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|`(?:\\.|[^`\\])*`)'''
SECRET_VALUE: str = rf"(?:{QUOTED_VALUE}|[\"'`][\s\S]*\Z|[^\s,;\"'`]+)"
ENV_VARS: re.Pattern[str] = re.compile(
    rf"(?m)^[ \t]*(?:(?:export|declare -x)[ \t]+[\w-]+|[A-Z][A-Z0-9_]*)[ \t]*=[ \t]*(?:{SECRET_VALUE})?[^\r\n]*"
    rf"|[\"'][A-Z][A-Z0-9_]+[\"'][ \t]*:[ \t]*(?:{QUOTED_VALUE}|[\"'`][\s\S]*\Z|[^\s,;}}\]]+)"
)
SECRETS: re.Pattern[str] = re.compile(
    r"(?i)\b(?:authorization\s*[:=]\s*(?:bearer|basic|token)|bearer)\s+[\w./+=-]+"
    r"|(?P<label>\b[\w-]*(?:token|password|passwd|secret|(?:api|access|account|private)[-_]?key|credential)[\w-]*[\"'`]?[ \t]*[:=][ \t]*)"
    rf"{SECRET_VALUE}"
    r"|\b(?:gh[pousr]_|github_pat_|sk-(?:ant-)?|xox[baprs]-)[\w-]+"
    r"|(?<=://)[^/\s@]+:[^/\s@]+@"
)


def _mask_secret(match: re.Match[str]) -> str:
    label = match.group("label")
    return (label if isinstance(label, str) else "") + "[redacted]"


def visible_text(text: str | None) -> str | None:
    """Redact credentials, env assignments, private keys, and runner log paths from text."""
    if not text:
        return None
    text = EXIT_PATH.sub(r"\1", text)
    text = ENV_VARS.sub("[redacted]", PRIVATE_KEY.sub("[redacted]", text))
    text = SECRETS.sub(_mask_secret, text)
    return text.strip() or None


@contextmanager
def _secret_update() -> Generator[None, None, None]:
    if KEYCHAIN:
        yield
        return
    # Both the dashboard and tick update this JSON file. The lock stays in place across atomic replacements.
    SECRETS_FILE.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    with SECRETS_FILE.with_name(SECRETS_FILE.name + ".lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        yield


def secret_store() -> str:
    """Where secrets live, for messages."""
    return "keychain" if KEYCHAIN else str(SECRETS_FILE)


def _secrets_read() -> dict[str, Any]:
    try:
        mode = SECRETS_FILE.stat().st_mode & 0o777
    except FileNotFoundError:
        return {}
    if mode & 0o077:  # another user could have read it: refuse rather than keep using a leaked token
        raise RuntimeError(f"{SECRETS_FILE} 권한이 {mode:o}이라 읽지 않았어요. 600이어야 해요: chmod 600 {SECRETS_FILE}")
    try:
        d: Any = json.loads(SECRETS_FILE.read_text())
    except ValueError as e:
        raise RuntimeError(f"{SECRETS_FILE}이 JSON이 아니에요: {e}") from None
    if not isinstance(d, dict):
        raise RuntimeError(f"{SECRETS_FILE}이 JSON 객체가 아니에요")
    return cast(dict[str, Any], d)


def _secrets_write(d: dict[str, Any]) -> None:
    folder = SECRETS_FILE.parent
    folder.mkdir(parents=True, exist_ok=True, mode=0o700)
    folder.chmod(0o700)
    fd, tmp = tempfile.mkstemp(dir=folder, prefix=".secrets-")  # mode 600; same folder, so the rename is atomic
    try:
        with os.fdopen(fd, "w") as f:
            json.dump(d, f, indent=1)
            f.flush()
            os.fsync(f.fileno())
        os.replace(tmp, SECRETS_FILE)
    except BaseException:
        Path(tmp).unlink(missing_ok=True)
        raise


def secret_get(service: str, account: str | None = None) -> str | None:
    """The stored value, None when there is none. account None: any account of service."""
    if KEYCHAIN:
        p = subprocess.run(["security", "find-generic-password", "-s", service, *(["-a", account] if account else []),
                            "-w"], capture_output=True, text=True)
        return (p.stdout.strip() or None) if p.returncode == 0 else None
    accts_raw: Any = _secrets_read().get(service)
    if not isinstance(accts_raw, dict):
        return None
    accts = cast(dict[str, Any], accts_raw)
    v: Any = accts.get(account) if account else next(iter(accts.values()), None)
    return v if isinstance(v, str) and v else None


def _valid_secret_part(x: object) -> bool:
    return isinstance(x, str) and _SECRET_RE.fullmatch(x) is not None


def secret_set(service: str, account: str, value: str) -> None:
    """Store value (replacing the old one) and read it back; RuntimeError when that fails. Never logs the value."""
    if not all(_valid_secret_part(x) for x in (service, account, value)):
        raise RuntimeError("저장할 수 없는 형식이에요")
    with _secret_update():
        if KEYCHAIN:
            # through stdin (`security -i`) so the value never shows up in the process list
            subprocess.run(["security", "-i"], input=f"add-generic-password -U -s {service} -a {account} -w {value}\n",
                           capture_output=True, text=True, timeout=30)
        else:
            d = _secrets_read()
            svc = d.setdefault(service, {})
            if isinstance(svc, dict):
                cast(dict[str, Any], svc)[account] = value
            else:
                d[service] = {account: value}
            _secrets_write(d)
        if secret_get(service, account) != value:
            raise RuntimeError(f"{secret_store()}에 저장하지 못했어요")


def secret_delete(service: str, account: str) -> None:
    """Remove the value; RuntimeError when it is still there afterwards. Missing is fine."""
    with _secret_update():
        if KEYCHAIN:
            subprocess.run(["security", "delete-generic-password", "-s", service, "-a", account], capture_output=True,
                           timeout=30)
        else:
            d = _secrets_read()
            svc = d.get(service)
            if isinstance(svc, dict) and account in svc:
                svc_dict = cast(dict[str, Any], svc)
                del svc_dict[account]
                if not svc_dict:
                    del d[service]
                _secrets_write(d)
        if secret_get(service, account):
            raise RuntimeError(f"{secret_store()}에서 지우지 못했어요")
