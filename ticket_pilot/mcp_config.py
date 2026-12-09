"""Edit the MCP entries in the files the agent CLIs already load."""
from __future__ import annotations

import hashlib
import io
import json
import os
import re
import stat
import tempfile
import threading
import tomllib
from datetime import date, time
from pathlib import Path
from urllib.parse import urlsplit

from .config_runtime import project_map

WORKSPACE_FILES = {
    "codex": ".codex/config.toml",
    "claude": ".mcp.json",
    "agy": ".agents/mcp_config.json",
}
EDIT_LOCK = threading.Lock()
TOML_INT_MAX = 2**63 - 1
CODEX_APPROVAL_MODES = ("auto", "prompt", "writes", "approve")


class MCPError(Exception):
    def __init__(self, message: str, status: int = 400):
        super().__init__(message)
        self.status = status


def _location(tool: str, repo: str, claude_local: bool) -> tuple[Path, tuple[str, ...]]:
    if tool not in WORKSPACE_FILES:
        raise MCPError("지원하는 CLI를 선택해 주세요.")
    if claude_local and (tool != "claude" or not repo):
        raise MCPError("Claude Code의 로컬 MCP 설정에는 레포를 선택해 주세요.")
    keys = ("mcp_servers" if tool == "codex" else "mcpServers",)
    if repo:
        location = (project_map()["repos"].get(repo) or {}).get("path")
        if not location or not Path(location).expanduser().is_dir():
            raise MCPError("등록된 레포의 체크아웃을 찾을 수 없어요.", 404)
        root = Path(location).expanduser().resolve()
        if claude_local:
            return _claude_profile(), ("projects", str(root), *keys)
        path = (root / WORKSPACE_FILES[tool]).resolve()
        if not path.is_relative_to(root):
            raise MCPError("MCP 설정 파일이 레포 밖을 가리켜요.")
        return path, keys
    home = Path.home()
    if tool == "codex":
        return (Path(os.environ.get("CODEX_HOME") or home / ".codex").expanduser() / "config.toml").resolve(), keys
    if tool == "claude":
        return _claude_profile(), keys
    return (home / ".gemini/config/mcp_config.json").resolve(), keys


def _claude_profile() -> Path:
    folder = Path(os.environ.get("CLAUDE_CONFIG_DIR") or Path.home()).expanduser()
    return (folder / ".claude.json").resolve()


def _read(path: Path) -> tuple[bytes, int | None]:
    try:
        mode = path.stat().st_mode
    except FileNotFoundError:
        return b"", None
    if not stat.S_ISREG(mode):
        raise MCPError("MCP 설정 경로가 일반 파일이 아니에요.")
    return path.read_bytes(), stat.S_IMODE(mode)


def _table(doc: dict, parents: tuple[str, ...], create: bool = False) -> dict:
    for key in parents:
        if not isinstance(doc, dict):
            raise ValueError
        doc = doc.setdefault(key, {}) if create else doc.get(key, {})
    if not isinstance(doc, dict):
        raise ValueError
    return doc


def _document(raw: bytes, tool: str, keys: tuple[str, ...]) -> tuple[str, dict, dict]:
    try:
        source = raw.decode("utf-8-sig")
        doc = tomllib.loads(source) if tool == "codex" else json.loads(source) if raw else {}
        servers = _table(doc, keys[:-1]).get(keys[-1], {})
        if not isinstance(servers, dict) or not all(isinstance(v, dict) for v in servers.values()):
            raise ValueError
    except (ValueError, RecursionError):
        raise MCPError("CLI의 MCP 설정 파일 형식을 읽을 수 없어요.") from None
    return source, doc, servers


def _revision(path: Path, keys: tuple[str, ...], raw: bytes) -> str:
    target = json.dumps([str(path), *keys]).encode()
    return hashlib.sha256(target + b"\0" + raw).hexdigest()


def _summary(tool: str, path: Path, keys: tuple[str, ...], raw: bytes, servers: dict) -> dict:
    return {
        "path": str(path),
        "revision": _revision(path, keys, raw),
        "servers": [
            {
                "name": name,
                "transport": config.get("type") if config.get("type") in ("stdio", "http", "sse", "ws")
                else "stdio" if "command" in config else "http" if ("url" in config or "serverUrl" in config) else None,
                "enabled": config.get("enabled") is not False if tool == "codex"
                else config.get("disabled") is not True if tool == "agy" else None,
            }
            for name, config in sorted(servers.items())
        ],
    }


def list_servers(tool: str, repo: str = "", claude_local: bool = False) -> dict:
    path, keys = _location(tool, repo, claude_local)
    raw, _ = _read(path)
    _, _, servers = _document(raw, tool, keys)
    return _summary(tool, path, keys, raw, servers)


def _validate(tool: str, config: dict) -> None:
    for key in ("env", "headers", "http_headers", "env_http_headers"):
        if key in config and (not isinstance(config[key], dict) or
                              not all(isinstance(v, str) for v in config[key].values())):
            raise MCPError(f"{key}에는 문자열 값을 가진 JSON 객체를 입력해 주세요.")
    toggle = {"codex": "enabled", "agy": "disabled"}.get(tool)
    if toggle and toggle in config and not isinstance(config[toggle], bool):
        raise MCPError(f"{toggle}에는 true 또는 false를 입력해 주세요.")
    arrays = {"codex": ("scopes", "enabled_tools", "disabled_tools"),
              "claude": (), "agy": ("enabledTools", "disabledTools")}
    for key in ("args", *arrays[tool]):
        if key in config and (not isinstance(config[key], list) or
                              not all(isinstance(v, str) and "\0" not in v for v in config[key])):
            raise MCPError(f"{key}는 문자열 배열이어야 해요.")
    transports = ("command", "url", "serverUrl") if tool == "agy" else ("command", "url")
    selected = [k for k in transports if k in config]
    if len(selected) != 1:
        raise MCPError(f"{', '.join(transports)} 중 하나를 입력해 주세요.")
    transport = selected[0]
    if tool == "codex":
        _validate_codex(config, transport)
    if transport == "command":
        command = config["command"]
        if not isinstance(command, str) or not command.strip() or "\0" in command:
            raise MCPError("command는 비어 있지 않은 문자열이어야 해요.")
        if tool == "claude" and config.get("type", "stdio") != "stdio":
            raise MCPError('명령을 실행하는 Claude Code 서버에는 type: "stdio"를 사용해 주세요.')
        return
    url = config[transport]
    kind = config.get("type", "http")
    if tool == "claude" and kind not in ("http", "sse", "ws"):
        raise MCPError('Claude Code 서버에는 type: "http", "sse" 또는 "ws"를 사용해 주세요.')
    if tool == "claude" and "type" not in config:
        raise MCPError('URL을 사용하는 Claude Code 서버에는 type을 지정해 주세요.')
    schemes = ("http", "https")
    if tool == "claude" and kind == "ws":
        schemes = ("ws", "wss")
    try:
        parsed = urlsplit(url) if isinstance(url, str) else None
        valid = parsed and parsed.scheme in schemes and parsed.hostname
    except ValueError:
        valid = False
    # Claude supports environment substitution in its URL, including the entire URL.
    if not valid and not (tool == "claude" and isinstance(url, str) and "${" in url):
        raise MCPError(f"{transport}에 유효한 서버 URL을 입력해 주세요.")


def _validate_codex(config: dict, transport: str) -> None:
    # Match the known fields in Codex's RawMcpServerConfig and its transport conversion.
    for key in ("bearer_token_env_var", "cwd", "environment_id", "http_headers_helper", "name", "oauth_resource"):
        if key in config and not isinstance(config[key], str):
            raise MCPError(f"{key}는 문자열이어야 해요.")
    for key in ("required", "supports_parallel_tool_calls"):
        if key in config and not isinstance(config[key], bool):
            raise MCPError(f"{key}에는 true 또는 false를 입력해 주세요.")
    for key in ("startup_timeout_sec", "tool_timeout_sec"):
        if key in config:
            value = config[key]
            if type(value) not in (float, int) or not 0 <= value <= TOML_INT_MAX:
                raise MCPError(f"{key}에 0 이상의 제한 시간을 입력해 주세요.")
    for key, minimum in (("startup_timeout_ms", 0), ("tool_input_schema_max_bytes", 1)):
        if key in config and (type(config[key]) is not int or not minimum <= config[key] <= TOML_INT_MAX):
            raise MCPError(f"{key}에 {minimum} 이상의 TOML 정수를 입력해 주세요.")
    for key, choices in (
        ("auth", ("oauth", "chatgpt", "ema_auth")),
        ("startup_readiness", ("connection", "catalog")),
        ("default_tools_approval_mode", CODEX_APPROVAL_MODES),
    ):
        if key in config and config[key] not in choices:
            raise MCPError(f"{key}에는 {', '.join(choices)} 중 하나를 입력해 주세요.")
    if "omit_tools_from" in config:
        surfaces = config["omit_tools_from"]
        if not isinstance(surfaces, list) or any(v not in ("code_mode", "deferred", "direct") for v in surfaces):
            raise MCPError("omit_tools_from에는 code_mode, deferred, direct로 구성된 배열을 입력해 주세요.")

    env_vars = config.get("env_vars", [])
    if not isinstance(env_vars, list) or not all(
        isinstance(value, str) or (
            isinstance(value, dict) and value.keys() <= {"name", "source"}
            and isinstance(value.get("name"), str) and value.get("source", "local") in ("local", "remote")
        )
        for value in env_vars
    ):
        raise MCPError("env_vars에는 문자열 또는 name과 선택 항목 source(local, remote)를 가진 객체의 배열을 입력해 주세요.")
    _validate_codex_tools(config.get("tools", {}))
    if "oauth" in config:
        _validate_codex_oauth(config["oauth"], config.get("auth"))

    unsupported = (
        ("auth", "bearer_token_env_var", "http_headers_helper", "http_headers", "env_http_headers", "oauth", "oauth_resource")
        if transport == "command" else ("args", "env", "env_vars", "cwd")
    )
    for key in ("bearer_token", *unsupported):
        if key in config:
            raise MCPError(f"{key}는 Codex의 {transport} 연결에서 사용할 수 없어요.")
    if "http_headers_helper" in config and (
        not config["http_headers_helper"].strip() or config.get("environment_id", "local") != "local"
    ):
        raise MCPError("http_headers_helper는 로컬 환경에서 실행할 명령을 입력해 주세요.")


def _validate_codex_tools(tools: dict) -> None:
    if not isinstance(tools, dict) or any(not isinstance(options, dict) for options in tools.values()):
        raise MCPError("tools에는 도구 이름별 설정을 JSON 객체로 입력해 주세요.")
    for options in tools.values():
        if "approval_mode" in options and options["approval_mode"] not in CODEX_APPROVAL_MODES:
            raise MCPError(f"tools의 approval_mode에는 {', '.join(CODEX_APPROVAL_MODES)} 중 하나를 입력해 주세요.")
        if "output_token_limit" in options:
            limit = options["output_token_limit"]
            if type(limit) is not int or not 1 <= limit <= TOML_INT_MAX:
                raise MCPError("tools의 output_token_limit에 1 이상의 TOML 정수를 입력해 주세요.")


def _validate_codex_oauth(oauth: dict, auth: str | None) -> None:
    if not isinstance(oauth, dict):
        raise MCPError("oauth에는 JSON 객체를 입력해 주세요.")
    for key in ("client_id", "client_secret", "callback_url", "authorization_server_issuer"):
        if key in oauth and not isinstance(oauth[key], str):
            raise MCPError(f"oauth.{key}는 문자열이어야 해요.")
    if "callback_port" in oauth:
        port = oauth["callback_port"]
        if type(port) is not int or not 0 <= port <= 65535:
            raise MCPError("oauth.callback_port에는 0부터 65535까지의 정수를 입력해 주세요.")
    if "client_secret" in oauth and (not oauth["client_secret"].strip() or not oauth.get("client_id", "").strip()):
        raise MCPError("oauth.client_secret을 사용하려면 비어 있지 않은 client_id와 client_secret을 입력해 주세요.")
    if "token_endpoint_auth_method" in oauth:
        if oauth["token_endpoint_auth_method"] not in ("client_secret_basic", "client_secret_post"):
            raise MCPError("oauth.token_endpoint_auth_method에는 client_secret_basic 또는 client_secret_post를 입력해 주세요.")
        if auth != "ema_auth" or "client_secret" not in oauth:
            raise MCPError("oauth.token_endpoint_auth_method에는 ema_auth와 client_secret이 필요해요.")
    if "authorization_server_issuer" in oauth and auth != "ema_auth":
        raise MCPError("oauth.authorization_server_issuer에는 ema_auth가 필요해요.")


def _toml_string(value: str) -> str:
    return json.dumps(value, ensure_ascii=False).replace("\x7f", r"\u007f")


def _toml_value(value) -> str:
    if isinstance(value, dict):
        return "{ " + ", ".join(f"{_toml_string(k)} = {_toml_value(v)}" for k, v in value.items()) + " }"
    if isinstance(value, list):
        return "[" + ", ".join(map(_toml_value, value)) + "]"
    if isinstance(value, str):
        return _toml_string(value)
    if isinstance(value, (date, time)):
        return value.isoformat()
    if isinstance(value, float):
        return repr(value)
    if type(value) is int and not -TOML_INT_MAX - 1 <= value <= TOML_INT_MAX:
        raise ValueError("integer outside TOML range")
    return json.dumps(value)


def _replace_toml_servers(source: str, key: str, servers: dict) -> str:
    """Replace the MCP map while retaining every statement outside that map."""
    root = None
    kept = []
    statement = ""
    for line in io.StringIO(source, newline=""):
        if not statement and (not line.strip() or line.lstrip().startswith("#")):
            kept.append(line)
            continue
        statement += line
        try:
            parsed = tomllib.loads(statement)
        except tomllib.TOMLDecodeError:
            continue  # a multiline value or header; the full input was already parsed
        if statement.lstrip().startswith("["):
            root = next(iter(parsed))
            remove = root == key
        else:
            remove = root == key or (root is None and key in parsed)
        if not remove:
            kept.append(statement)
        statement = ""
    if statement:
        raise MCPError("MCP 설정의 TOML 구문을 편집할 수 없어요.")
    # Indicate empty maps by absence, as Codex does when the last server is removed.
    if servers:
        if kept and not kept[-1].endswith("\n"):
            kept.append("\n")
        for name, config in servers.items():
            kept.append(f'[{key}.{_toml_string(name)}]\n')
            kept.extend(f"{_toml_string(k)} = {_toml_value(v)}\n" for k, v in config.items())
    return "".join(kept)


def _serialize(tool: str, source: str, doc: dict, keys: tuple[str, ...], servers: dict) -> bytes:
    try:
        if tool == "codex":
            data = _replace_toml_servers(source, keys[-1], servers)
            expected = {k: v for k, v in doc.items() if k != keys[-1]}
            if servers:
                expected[keys[-1]] = servers
            # Compare the parsed semantics too, including unusual legal TOML values such as NaN.
            if repr(sorted(tomllib.loads(data).items())) != repr(sorted(expected.items())):
                raise ValueError
        else:
            _table(doc, keys[:-1], create=True)[keys[-1]] = servers
            data = json.dumps(doc, ensure_ascii=False, indent=2, allow_nan=False) + "\n"
        return data.encode("utf-8")
    except (ValueError, RecursionError):
        raise MCPError("이 설정 값을 CLI 파일 형식으로 저장할 수 없어요.") from None


def _write(path: Path, raw: bytes, mode: int | None, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent, prefix=".tp-mcp-", delete=False) as staged:
        target = Path(staged.name)
        try:
            staged.write(data)
            staged.flush()
            if mode is not None:
                os.fchmod(staged.fileno(), mode)
            os.fsync(staged.fileno())
            if _read(path) != (raw, mode):
                raise MCPError("CLI 설정 파일이 바뀌었어요. 다시 불러와 주세요.", 409)
            os.replace(target, path)
        finally:
            target.unlink(missing_ok=True)


def _patched(previous: dict, patch: dict) -> dict:
    result = previous.copy()
    for key, value in patch.items():
        if value is None:
            result.pop(key, None)
        elif isinstance(value, dict):
            original = result.get(key)
            result[key] = _patched(original if isinstance(original, dict) else {}, value)
        else:
            result[key] = value
    return result


def update(tool: str, repo: str, action: str, name: str, patch: dict, revision: str, claude_local: bool = False) -> dict:
    if action not in ("add", "edit", "remove"):
        raise MCPError("추가, 수정, 삭제 중 하나를 선택해 주세요.")
    if (not name.strip() or len(name) > 200 or (action == "add" and not re.fullmatch(r"[A-Za-z0-9_-]+", name))):
        raise MCPError("서버 이름에는 영문, 숫자, -, _를 사용해 주세요.")
    with EDIT_LOCK:
        path, keys = _location(tool, repo, claude_local)
        raw, mode = _read(path)
        if _revision(path, keys, raw) != revision:
            raise MCPError("CLI 설정 파일이 바뀌었어요. 다시 불러와 주세요.", 409)
        source, doc, servers = _document(raw, tool, keys)
        if action == "add" and name in servers:
            raise MCPError("같은 이름의 MCP 서버가 이미 있어요.", 409)
        if action != "add" and name not in servers:
            raise MCPError("MCP 서버를 찾을 수 없어요.", 404)
        if action == "remove":
            del servers[name]
        else:
            previous = servers.get(name)
            config = _patched(previous or {}, patch)
            _validate(tool, config)
            if config == previous:
                return _summary(tool, path, keys, raw, servers)
            servers[name] = config
        data = _serialize(tool, source, doc, keys, servers)
        if raw != data:
            _write(path, raw, mode, data)
        return _summary(tool, path, keys, data, servers)
