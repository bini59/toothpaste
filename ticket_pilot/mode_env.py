"""Docker environment detection, mount/safety validation, and compose override generation for `tp mode`."""
from __future__ import annotations

import hashlib
import json
import os
import platform
import re
import shutil
import subprocess
import sys
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Any, cast

from . import config_runtime, notion, runtime
from . import secrets as tp_secrets
from .integrations import github
from .integrations.github_oauth import GITHUB_OAUTH_KEYCHAIN, github_status
from .storage import db as storage_db

DOCKER_DIR = runtime.ROOT / "docker"
OVERRIDE = DOCKER_DIR / "compose.override.yaml"
ENV_FILE = DOCKER_DIR / ".env"
DATA_IN = "/opt/tp/data"  # the tp-data volume in the container (Dockerfile)
DISK_NEED = 6 * 2**30  # the image (~3GB: node, gh, claude, codex) and its build cache, plus room for the DB
MAC_SHARED = ["/Users", "/Volumes", "/private", "/tmp", "/var/folders"]  # Docker Desktop's default file sharing
ADMINS_RE = re.compile(r"[A-Za-z0-9][A-Za-z0-9-]*(,[A-Za-z0-9][A-Za-z0-9-]*)*")  # GitHub logins
UP_WAIT_S = 120
WAIT_POLL_S = 0.2
MAINTENANCE_WAIT_S = 15.0
MAINTENANCE_POLL_S = 0.2
MAC = sys.platform == "darwin"
CONTAINER_HOME = "/home/node"  # HOME in the image (Dockerfile); tp mode docker sets the host home instead
HOME_VOLUME = "tp-host-home"  # HOME after tp mode docker: the container's own agent logins, apart from the host's
AGENTS_HEAD = "# Written by `tp mode agents` (TOOTHPASTE-141)"
# TOOTHPASTE-141: the agents' settings (instructions, skills, settings) the container sees read-only, and only these:
# never a login (.claude/.credentials.json, .codex/auth.json, agy's), projects/, sessions/, sqlite, caches. Two
# processes refreshing one token log each other out; the container logs in by itself (설정 → 에이전트).
# (home folder, env var that moves it on the host, entries)
AGENT_CONFIG: tuple[tuple[str, str | None, tuple[str, ...]], ...] = (
    (".claude", "CLAUDE_CONFIG_DIR", ("CLAUDE.md", "settings.json", "agents", "skills", "commands")),
    (".codex", "CODEX_HOME", ("config.toml", "AGENTS.md", "AGENTS.override.md", "skills", "prompts")),
    (".agents", None, ("skills",)),  # Codex's user skills (skills.py)
    (".gemini", None, ("GEMINI.md", "AGENTS.md", "settings.json", "commands", "skills", "config/GEMINI.md",
                       "config/AGENTS.md", "config/mcp_config.json", "config/skills", "antigravity-cli/settings.json",
                       "antigravity-cli/skills")),  # skills.py's Antigravity CLI location
)
# never a mount source, wherever a link leads (agent_mounts): the agents' login files
LOGIN_NAMES = {".credentials.json", "auth.json", "oauth_creds.json", "google_accounts.json", ".claude.json",
               "credentials.json", ".netrc", ".git-credentials", "id_rsa", "id_ed25519", "id_ecdsa", ".env"}
DIR_SCAN_MAX = 5000  # a folder to mount is read whole for login files; a bigger one is not mounted (agent_mounts)
SIG = "# tp-sha256: "  # the last line of an override tp writes: an edited file no longer matches it (_unedited)
HOST_VALUE_RE = r"localhost|127\.0\.0\.1|/Users/|/opt/homebrew|/Applications/"

# reads {service: {account: value}} from stdin and stores each in the container's secrets file
SECRETS_IN = ("import json, sys\nfrom ticket_pilot import secrets\n"
              "for s, a in json.load(sys.stdin).items():\n    for k, v in a.items():\n        secrets.secret_set(s, k, v)\n"
              "print('ok')")
SECRETS_OUT = "import json\nfrom ticket_pilot import secrets\nprint(json.dumps(secrets._secrets_read()))"
BUSY_PY = """
import sys, time
from ticket_pilot import migrate
from ticket_pilot.storage import connection, db as storage_db

wait_s = float(sys.argv[1]) if len(sys.argv) > 1 else 15.0
poll_s = float(sys.argv[2]) if len(sys.argv) > 2 else 0.2

def _check_busy():
    con = storage_db.db()
    try:
        return migrate.busy(con)
    finally:
        connection.close_db(con)

busy = _check_busy()
if busy == ['백그라운드 유지보수'] and wait_s > 0:
    from ticket_pilot import tick
    deadline = time.monotonic() + wait_s
    while busy == ['백그라운드 유지보수']:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            if not tick.maintenance_running():
                busy = _check_busy()
            break
        if not tick.maintenance_running():
            busy = _check_busy()
            if busy != ['백그라운드 유지보수']:
                break
        time.sleep(min(poll_s, remaining))
print('\\n'.join(busy))
"""


def state_path() -> Path:
    return Path.home() / "tp-work" / "mode-state.json"


def log_path() -> Path:
    """The dashboard's 전환 button writes the run here (update.log's folder)."""
    return Path(os.environ.get("TP_LOG_DIR") or Path.home() / "tp-work" / "logs") / "mode.log"


def read_state() -> dict[str, Any]:
    try:
        loaded: object = json.loads(state_path().read_text())
        return cast(dict[str, Any], loaded) if isinstance(loaded, dict) else {}
    except (OSError, ValueError):
        return {}


def current() -> str:
    """'docker', 'macos' or 'linux'. On the host checkout: docker after a finished `tp mode docker`, and while a
    switch back to the host has not finished."""
    if runtime.docker():
        return "docker"
    j = read_state()
    if (j.get("to") == "docker" and j.get("finished")) or (j.get("to") == "host" and not j.get("finished")):
        return "docker"
    return "macos" if MAC else "linux"


def _sh(
    cmd: list[str],
    check: bool = True,
    quiet: bool = True,
    input: str | None = None,
    timeout: int = 1800,
    cwd: str | Path | None = None,
) -> subprocess.CompletedProcess[str]:
    """Every docker / systemctl call. quiet: capture the output (always for anything carrying a token); otherwise it
    goes to this process's stdout (mode.log when the dashboard started it). RuntimeError when check and it fails."""
    sys.stdout.flush()
    try:
        p = subprocess.run(cmd, cwd=cwd or DOCKER_DIR, input=input, text=True, timeout=timeout,
                           capture_output=quiet, stdin=None if input is not None else subprocess.DEVNULL)
    except (OSError, subprocess.TimeoutExpired) as e:
        p = subprocess.CompletedProcess(cmd, 127, "", str(e))
    if check and p.returncode:
        raise RuntimeError(f"{' '.join(cmd[:4])} 실패 ({p.returncode}): {((p.stderr or '') + (p.stdout or '')).strip()[-500:]}")
    return p


def vol(src: str | os.PathLike[str], target: str) -> str:
    """-v for docker compose run (it has no --mount): the short syntax splits on ':'."""
    if ":" in str(src):
        raise RuntimeError(f"경로에 ':'가 있어 docker compose run -v로 연결할 수 없어요: {src}")
    return f"{src}:{target}"


def dc(*args: str, check: bool = True, quiet: bool = True, input: str | None = None,
       timeout: int = 1800, cwd: str | Path | None = None) -> subprocess.CompletedProcess[str]:
    """docker compose in docker/: compose.yaml + the compose.override.yaml this writes (compose loads both)."""
    return _sh(["docker", "compose", *args], check=check, quiet=quiet, input=input, timeout=timeout, cwd=cwd)


# ---------------------------------------------------------------- the Docker environment check

def _mac_shared() -> list[str]:
    """Docker Desktop's file sharing folders (Settings > Resources > File sharing), its defaults when unreadable."""
    base = Path.home() / "Library" / "Group Containers" / "group.com.docker"
    for name, key in (("settings-store.json", "FilesharingDirectories"), ("settings.json", "filesharingDirectories")):
        try:
            raw: object = json.loads((base / name).read_text())
            v: Any = cast(dict[str, Any], raw).get(key) if isinstance(raw, dict) else None
        except (OSError, ValueError, AttributeError):
            continue
        if isinstance(v, list) and v:
            return [str(x) for x in cast(list[Any], v)]
    return MAC_SHARED


def check(paths: Sequence[str] = ()) -> list[dict[str, Any]]:
    """[{id, title, ok, detail, fix}]: every item must pass before `tp mode docker --apply`."""
    out: list[dict[str, Any]] = []

    def item(id_: str, title: str, ok: object, detail: str, fix: str = "") -> None:
        out.append({"id": id_, "title": title, "ok": bool(ok), "detail": detail, "fix": "" if ok else fix})

    have = bool(shutil.which("docker"))
    item("docker", "docker 명령", have, "있어요" if have else "docker가 없어요",
         "Docker Desktop 설치: https://docs.docker.com/desktop/setup/install/mac-install/" if MAC
         else "Docker Engine 설치: https://docs.docker.com/engine/install/")
    skip = "docker가 없어서 확인하지 못했어요"
    p = _sh(["docker", "info", "--format", "{{.ServerVersion}}"], check=False, timeout=30) if have else None
    item("daemon", "Docker 실행 중", p and p.returncode == 0,
         f"Docker {p.stdout.strip()}" if p and p.returncode == 0 else
         (p.stderr.strip()[-200:] or "docker info 실패") if p else skip,
         "Docker Desktop을 실행하세요" if MAC else
         "sudo systemctl start docker (권한 오류면: sudo usermod -aG docker $USER 후 다시 로그인)")
    p = _sh(["docker", "compose", "version", "--short"], check=False, timeout=30) if have else None
    m = p and p.returncode == 0 and re.match(r"v?(\d+)", p.stdout.strip())
    item("compose", "docker compose v2", m and int(m.group(1)) >= 2,
         f"compose {p.stdout.strip()}" if p and m else "docker compose가 없어요" if p else skip,
         "Docker Desktop에 들어 있어요" if MAC else "compose 플러그인 설치: https://docs.docker.com/compose/install/linux/")
    free = shutil.disk_usage(Path.home()).free
    try:
        need = DISK_NEED + 2 * os.path.getsize(runtime.DB_PATH)  # the backup and the volume's copy
    except OSError:
        need = DISK_NEED
    item("disk", "디스크 여유 공간", free >= need, f"{free / 2**30:.1f}GB 남음, 필요 {need / 2**30:.1f}GB",
         "공간을 비우세요 (예: docker system prune, 오래된 worktree 정리)")
    arch = platform.machine().lower()
    item("arch", "CPU 아키텍처", arch in ("x86_64", "amd64", "arm64", "aarch64"), arch,
         "이미지가 x86_64(amd64)와 arm64만 지원해요")
    if MAC:
        shared = _mac_shared()
        outside = [pt for pt in paths if not any(pt == s or pt.startswith(s.rstrip("/") + "/") for s in shared)]
        item("sharing", "Docker Desktop 파일 공유", not outside,
             "연결할 경로가 모두 공유 범위 안에 있어요" if not outside else "공유 범위 밖: " + ", ".join(outside),
             "Docker Desktop > Settings > Resources > File sharing에 추가하세요: " + ", ".join(outside))
    return out


# ---------------------------------------------------------------- host -> Docker pieces

def mounts() -> list[str]:
    """The folders the container sees at the same absolute paths: every repos.path, worktree_root, clone_root.
    Children of another entry are left out (the parent's mount covers them). The agents' folders are not here
    (agent_mounts(): their settings only)."""
    s = config_runtime.settings()
    repos_map = cast(Mapping[str, Mapping[str, Any]], config_runtime.project_map().get("repos") or {})
    ps: list[str | None] = [cast(str | None, r.get("path")) for r in repos_map.values()]
    ps += [s.get("worktree_root"), s.get("clone_root")]
    out: list[str] = []
    for p in sorted({os.path.abspath(os.path.expanduser(p)) for p in ps if p}):
        if not any(p.startswith(o + "/") for o in out):
            out.append(p)
    return out


def agent_folders(rel: str, env: str | None) -> Path:
    home = Path.home()
    return Path(os.environ.get(env) or home / rel).expanduser() if env else home / rel


def agent_roots() -> list[Path]:
    """The host's agent folders (logins, sessions, state), real paths."""
    out = {Path(os.path.realpath(agent_folders(rel, env))) for rel, env, _ in AGENT_CONFIG}
    out |= {Path(os.path.realpath(Path.home() / rel)) for rel, _, _ in AGENT_CONFIG}
    return sorted(out)


def agent_mounts(home: str = CONTAINER_HOME, refused: list[str] | None = None) -> list[tuple[str, str]]:
    """[(host path, container path)] of the agents' settings that exist on the host (AGENT_CONFIG), the container
    path under the container's HOME (the image's /home/node, or the host home after tp mode docker).
    The source is the real path (a link resolved), and it must stay a settings entry: inside an agent folder only an
    allowed entry, never a folder holding an agent folder (~, ~/.codex), never a login file nor a folder with one
    anywhere in it (_login_inside: docker shows every file of a mounted folder). A link leading elsewhere is
    left out and goes to refused as "entry -> real path". Links inside a mounted folder resolve in the container (its
    own files there), so they cannot show the host's."""
    roots = agent_roots()
    allowed = [Path(os.path.realpath(agent_folders(rel, env))) / name for rel, env, names in AGENT_CONFIG
               for name in names]
    out: list[tuple[str, str]] = []
    for rel, env, names in AGENT_CONFIG:
        base = agent_folders(rel, env)
        for name in names:
            src = base / name
            if not (src.is_file() or src.is_dir()):  # a dangling link: nothing to mount
                continue
            real = Path(os.path.realpath(src))
            safe = (real.name not in LOGIN_NAMES and not any(r.is_relative_to(real) for r in roots)
                    and (not any(real.is_relative_to(r) for r in roots)
                         or any(real.is_relative_to(a) for a in allowed)))
            found = _login_inside(real) if safe and real.is_dir() else None
            if safe and not found:
                out.append((str(real), f"{home.rstrip('/')}/{rel}/{name}"))
            elif refused is not None:
                refused.append(f"{src} → {real}" + (f" ({found})" if found else ""))
    return out


def _login_inside(folder: Path) -> str | None:
    """Why a folder to mount read-only must not be (None: fine): a login file anywhere under it (docker shows every
    plain file in it), a subfolder it cannot read, or more entries than DIR_SCAN_MAX to check. Links are not followed:
    in the container they resolve to its own files."""
    n = 0
    errors: list[OSError] = []
    for top, dirs, files in os.walk(folder, onerror=errors.append):
        if errors:
            return f"읽지 못한 폴더 {errors[0].filename}"
        for name in files + dirs:
            n += 1
            if name in LOGIN_NAMES:
                return f"로그인 파일 {Path(top, name).relative_to(folder)}"
        if n > DIR_SCAN_MAX:
            return f"항목이 {DIR_SCAN_MAX}개보다 많아 다 확인하지 못함"
    return f"읽지 못한 폴더 {errors[0].filename}" if errors else None


def login_overlap(paths: Sequence[str]) -> list[str]:
    """The registered folders (mounts(), read-write at the same path) that hold the home or an agent folder, or lie in
    one: with them in the container the host's logins and sessions are there too."""
    home = Path(os.path.realpath(Path.home()))
    roots = agent_roots()
    out: list[str] = []
    for p in paths:
        real = Path(os.path.realpath(p))
        if home.is_relative_to(real) or any(r.is_relative_to(real) or real.is_relative_to(r) for r in roots):
            out.append(p)
    return out


def _signed(text: str) -> str:
    return text + SIG + hashlib.sha256(text.encode()).hexdigest() + "\n"


def unedited(text: str) -> bool:
    """text is an override tp wrote (_signed) and nobody changed since."""
    body, _, last = text.rstrip("\n").rpartition("\n")
    return last.startswith(SIG) and last[len(SIG):] == hashlib.sha256((body + "\n").encode()).hexdigest()


def agent_parents(agent: Sequence[tuple[str, str]], home: str) -> list[str]:
    """The container folders holding the agent mounts, top down from HOME: they live in the home volume, and a folder
    docker makes for a mount belongs to root, so the agents could not write their own login there (_own_parents)."""
    out: list[str] = []
    for _, target in agent:
        parts = Path(target).relative_to(home).parts[:-1]
        for i in range(len(parts) + 1):
            p = str(Path(home, *parts[:i]))
            if p not in out:
                out.append(p)
    return out


def _bind(src: str, target: str, read_only: bool = False) -> list[str]:
    j = json.dumps  # a JSON string is a YAML string: spaces, colons and quotes in paths stay intact
    return ["      - type: bind", f"        source: {j(src)}", f"        target: {j(target)}"] + (
        ["        read_only: true"] if read_only else [])


def override_yaml(
    paths: Sequence[str],
    uid: int,
    gid: int,
    home: str,
    gitconfig: str | None = None,
    agent: Sequence[tuple[str, str]] = (),
    home_volume: bool = False,
) -> str:
    j = json.dumps
    lines = ["# Written by `tp mode docker` (TP-165), gitignored. Host folders at the same absolute paths, so the DB's",
             "# paths stay valid; the container user has the host uid/gid and HOME is the host home.",
             "services:", "  tp:", "    build:", "      args:",
             f"        TP_UID: {j(str(uid))}", f"        TP_GID: {j(str(gid))}", f"        TP_HOME: {j(home)}",
             "    environment:", f"      HOME: {j(home)}", "    volumes:"]
    if home_volume:  # the container's own HOME: its agent logins stay apart from the host's (TOOTHPASTE-141)
        lines += ["      - type: volume", f"        source: {HOME_VOLUME}", f"        target: {j(home)}"]
    for p in paths:
        lines += _bind(p, p)
    if gitconfig:  # the agents' commit name / email
        lines += _bind(gitconfig, gitconfig, read_only=True)
    if agent:
        lines.append("      # the agents' settings, read-only (tp mode agents; logins stay in the container)")
    for src, target in agent:
        lines += _bind(src, target, read_only=True)
    if home_volume:
        lines += ["volumes:", f"  {HOME_VOLUME}:"]
    return _signed("\n".join(lines) + "\n")


def agents_yaml(agent: Sequence[tuple[str, str]]) -> str:
    """The override of a compose-only install (no tp mode docker): only the agents' settings under /home/node."""
    lines = [AGENTS_HEAD + ", gitignored. The host's agent settings, read-only; the",
             "# logins stay in the container (설정 → 에이전트). Again after changing what exists: bin/tp mode agents --apply",
             "services:", "  tp:", "    volumes:"]
    for src, target in agent:
        lines += _bind(src, target, read_only=True)
    return _signed("\n".join(lines) + "\n")


def env_text(old: str, values: dict[str, object]) -> str:
    """docker/.env with values set; other lines (TP_ORG, comments) stay."""
    out: list[str] = []
    seen: set[str] = set()
    for ln in old.splitlines():
        k = ln.split("=", 1)[0].strip()
        if "=" in ln and not ln.lstrip().startswith("#") and k in values:
            out.append(f"{k}={values[k]}")
            seen.add(k)
        else:
            out.append(ln)
    out += [f"{k}={v}" for k, v in values.items() if k not in seen]
    return "\n".join(out) + "\n"


def env_get(key: str) -> str:
    try:
        lines = ENV_FILE.read_text().splitlines()
    except OSError:
        return ""
    return next((ln.split("=", 1)[1].strip() for ln in lines if ln.split("=", 1)[0].strip() == key and "=" in ln), "")


def github_login() -> str | None:
    login: object = github_status().get("login")
    return login if isinstance(login, str) else None


def _secret_names() -> list[tuple[str, str]]:
    """Named credentials to carry alongside the DB when moving to Docker."""
    connections = storage_db.db().execute("SELECT id FROM notion_connections").fetchall()
    return [(github.GITHUB_KEYCHAIN, "github"), (config_runtime.settings()["asana_keychain_service"], "asana"),
            (GITHUB_OAUTH_KEYCHAIN, "client_id"), (str(notion.SERVICE), "oauth-app"),
            *((str(notion.SERVICE), str(r["id"])) for r in connections)]


def host_secrets() -> dict[str, dict[str, str]]:
    """{service: {account: value}} of the stored tokens. Never printed."""
    out: dict[str, dict[str, str]] = {}
    for svc, acct in _secret_names():
        # Legacy single-account services may use an older account name. Notion tokens belong to a specific user.
        v = tp_secrets.secret_get(svc, acct) if svc == notion.SERVICE else tp_secrets.secret_get(svc)
        if v:
            out.setdefault(svc, {})[acct] = v
    return out


def _json_hits(v: object, pattern: str, key: str = "") -> list[str]:
    """The keys of string values matching pattern (the keys only: a value may be a token)."""
    if isinstance(v, dict):
        return [h for k, x in cast(dict[object, object], v).items()
                for h in _json_hits(x, pattern, f"{key}.{k}" if key else str(k))]
    if isinstance(v, list):
        return [h for x in cast(list[object], v) for h in _json_hits(x, pattern, key)]
    return [key or "(값)"] if isinstance(v, str) and re.search(pattern, v) else []


def _keys(what: str, keys: Sequence[str]) -> str:
    uniq = list(dict.fromkeys(keys))
    return (f"{what}에 localhost나 호스트 경로를 쓰는 값 {len(uniq)}개 ({', '.join(uniq[:8])}"
            + (", …" if len(uniq) > 8 else "") + "): 컨테이너에서는 안 닿을 수 있어요")


def warnings(agent: Sequence[tuple[str, str]] = (), home: str = CONTAINER_HOME) -> list[str]:
    """What may fail in the container with the host's agent settings (agent_mounts(); shown, never changed)."""
    out: list[str] = []
    host = str(Path.home()).rstrip("/") + "/"
    pattern = f"{HOST_VALUE_RE}|{re.escape(host)}"  # a host path outside the mounts does not exist in the container
    mounted = {Path(t).relative_to(home).as_posix(): Path(src) for src, t in agent}
    if ".claude/settings.json" in mounted:
        try:
            loaded_claude: object = json.loads(mounted[".claude/settings.json"].read_text())
            hooks_obj: Any = cast(dict[str, Any], loaded_claude).get("hooks") if isinstance(loaded_claude, dict) else None
            hooks_raw = cast(dict[str, list[Any]], hooks_obj) if isinstance(hooks_obj, dict) else {}
            n = sum(
                len(cast(list[Any], cast(dict[str, Any], h).get("hooks") or []))
                for groups in hooks_raw.values()
                for h in groups
                if isinstance(h, dict)
            )
        except (OSError, ValueError, AttributeError, TypeError):
            n = 0
        if n:
            out.append(f"~/.claude/settings.json에 훅 명령 {n}개: 컨테이너(Linux)에 없는 프로그램이나 호스트 경로를 쓰면 실패해요")
    if ".codex/config.toml" in mounted:
        try:
            toml = mounted[".codex/config.toml"].read_text()
        except OSError:
            toml = ""
        # [projects."<path>"] headers are trust entries, harmless
        keys = [ln.split("=", 1)[0].strip() for ln in toml.splitlines()
                if "=" in ln and not ln.lstrip().startswith(("#", "[")) and re.search(pattern, ln)]
        if keys:
            out.append(_keys("~/.codex/config.toml", keys))
    for rel in (".gemini/settings.json", ".gemini/config/mcp_config.json", ".gemini/antigravity-cli/settings.json"):
        if rel in mounted:
            try:
                keys = _json_hits(json.loads(mounted[rel].read_text()), pattern)
            except (OSError, ValueError):
                keys = []
            if keys:
                out.append(_keys(f"~/{rel}", keys))
    # a link in a mounted folder that leaves it points at nothing in the container
    links: list[str] = []
    for rel, src in mounted.items():
        if src.is_dir():
            for e in sorted(src.iterdir()):
                if e.is_symlink() and not e.resolve().is_relative_to(src):
                    links.append(f"~/{rel}/{e.name}")
    if links:
        out.append(f"폴더 밖을 가리키는 링크 {len(links)}개 ({', '.join(links[:5])}" + (", …" if len(links) > 5 else "")
                   + "): 컨테이너에서는 그 대상이 없어요")
    if agent:
        out.append("에이전트 설정 파일은 하나씩 연결돼요: 호스트에서 새 파일로 바꿔 쓰는 편집기(원자적 저장)로 고치면 "
                   "컨테이너를 다시 시작해야 보여요 (폴더 안의 변경은 바로 보여요)")
    return out
