"""tp mode (TP-165): how ticket-pilot runs, host (launchd on macOS, systemd on Linux) <-> Docker (docker/, TP-164).

  tp mode [check]               the Docker environment check (also 설정 → 실행 방식)
  tp mode docker [--apply]      host -> Docker; without --apply only the plan, nothing changes
  tp mode host [--apply]        Docker -> host
  tp mode agents [--apply]      the host's agent settings into the container (also for a plain compose install)

Host -> Docker: stop the services (tick lock held, nothing may run) -> back up tp.db -> docker/compose.override.yaml
(gitignored: the DB's repos.path, worktree_root, clone_root mounted at the same absolute paths, the container user =
the host uid/gid, HOME = the host home on its own tp-host-home volume, so no DB path changes; the agents' settings read-only,
never their logins: agent_mounts()) and docker/.env (TP_ADMINS, TP_PORT)
-> build -> the DB into the tp-data volume -> the tokens into the volume's secrets file (over stdin, never printed)
-> compose up, /api/state answers 401 -> the host tp.db becomes read-only (TP-8: one writer only).
Docker -> host does the reverse: compose stop -> the volume's DB and tokens back to the host -> compose down (volumes
stay) -> the services again (launchd/install.sh, what tp setup runs).
Progress goes to ~/tp-work/mode-state.json: a failure prints the finished steps and how to undo them, the same command
again resumes. The finished state also tells the host checkout that it runs in Docker now (current()).
"""
from __future__ import annotations

import fcntl
import hashlib
import json
import os
import platform
import re
import shutil
import sqlite3
import subprocess
import sys
import time
import urllib.error
import urllib.request
from datetime import datetime, timezone
from pathlib import Path

from . import migrate
from . import config_runtime
from .integrations import github
from . import runtime
from . import secrets as tp_secrets
from .storage import connection
from .storage import db as storage_db
from .storage import records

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
AGENT_CONFIG = (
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


def state_path() -> Path:
    return Path.home() / "tp-work" / "mode-state.json"


def log_path() -> Path:
    """The dashboard's 전환 button writes the run here (update.log's folder)."""
    return Path(os.environ.get("TP_LOG_DIR") or Path.home() / "tp-work" / "logs") / "mode.log"


def _state() -> dict:
    try:
        return json.loads(state_path().read_text())
    except (OSError, ValueError):
        return {}


def current() -> str:
    """'docker', 'macos' or 'linux'. On the host checkout: docker after a finished `tp mode docker`, and while a
    switch back to the host has not finished."""
    if runtime.docker():
        return "docker"
    j = _state()
    if (j.get("to") == "docker" and j.get("finished")) or (j.get("to") == "host" and not j.get("finished")):
        return "docker"
    return "macos" if MAC else "linux"


def _sh(cmd: list[str], check=True, quiet=True, input: str | None = None, timeout=1800, cwd=None):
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


def _vol(src, target: str) -> str:
    """-v for docker compose run (it has no --mount): the short syntax splits on ':'."""
    if ":" in str(src):
        raise RuntimeError(f"경로에 ':'가 있어 docker compose run -v로 연결할 수 없어요: {src}")
    return f"{src}:{target}"


def _dc(*args, **kw):
    """docker compose in docker/: compose.yaml + the compose.override.yaml this writes (compose loads both)."""
    return _sh(["docker", "compose", *args], **kw)


# ---------------------------------------------------------------- the Docker environment check

def _mac_shared() -> list[str]:
    """Docker Desktop's file sharing folders (Settings > Resources > File sharing), its defaults when unreadable."""
    base = Path.home() / "Library" / "Group Containers" / "group.com.docker"
    for name, key in (("settings-store.json", "FilesharingDirectories"), ("settings.json", "filesharingDirectories")):
        try:
            v = json.loads((base / name).read_text()).get(key)
        except (OSError, ValueError, AttributeError):
            continue
        if isinstance(v, list) and v:
            return [str(x) for x in v]
    return MAC_SHARED


def check(paths=()) -> list[dict]:
    """[{id, title, ok, detail, fix}]: every item must pass before `tp mode docker --apply`."""
    out = []

    def item(id_, title, ok, detail, fix=""):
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
        outside = [p for p in paths if not any(p == s or p.startswith(s.rstrip("/") + "/") for s in shared)]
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
    ps = [r.get("path") for r in (config_runtime.project_map().get("repos") or {}).values()]
    ps += [s.get("worktree_root"), s.get("clone_root")]
    out: list[str] = []
    for p in sorted({os.path.abspath(os.path.expanduser(p)) for p in ps if p}):
        if not any(p.startswith(o + "/") for o in out):
            out.append(p)
    return out


def _agent_folders(rel: str, env: str | None) -> Path:
    home = Path.home()
    return Path(os.environ.get(env) or home / rel).expanduser() if env else home / rel


def agent_roots() -> list[Path]:
    """The host's agent folders (logins, sessions, state), real paths."""
    out = {Path(os.path.realpath(_agent_folders(rel, env))) for rel, env, _ in AGENT_CONFIG}
    out |= {Path(os.path.realpath(Path.home() / rel)) for rel, _, _ in AGENT_CONFIG}
    return sorted(out)


def agent_mounts(home: str = CONTAINER_HOME, refused: list | None = None) -> list[tuple[str, str]]:
    """[(host path, container path)] of the agents' settings that exist on the host (AGENT_CONFIG), the container
    path under the container's HOME (the image's /home/node, or the host home after tp mode docker).
    The source is the real path (a link resolved), and it must stay a settings entry: inside an agent folder only an
    allowed entry, never a folder holding an agent folder (~, ~/.codex), never a login file nor a folder with one
    anywhere in it (_login_inside: docker shows every file of a mounted folder). A link leading elsewhere is
    left out and goes to refused as "entry → real path". Links inside a mounted folder resolve in the container (its
    own files there), so they cannot show the host's."""
    roots = agent_roots()
    allowed = [Path(os.path.realpath(_agent_folders(rel, env))) / name for rel, env, names in AGENT_CONFIG
               for name in names]
    out = []
    for rel, env, names in AGENT_CONFIG:
        base = _agent_folders(rel, env)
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
    n, errors = 0, []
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


def login_overlap(paths) -> list[str]:
    """The registered folders (mounts(), read-write at the same path) that hold the home or an agent folder, or lie in
    one: with them in the container the host's logins and sessions are there too."""
    home = Path(os.path.realpath(Path.home()))
    roots = agent_roots()
    out = []
    for p in paths:
        real = Path(os.path.realpath(p))
        if home.is_relative_to(real) or any(r.is_relative_to(real) or real.is_relative_to(r) for r in roots):
            out.append(p)
    return out


def _signed(text: str) -> str:
    return text + SIG + hashlib.sha256(text.encode()).hexdigest() + "\n"


def _unedited(text: str) -> bool:
    """text is an override tp wrote (_signed) and nobody changed since."""
    body, _, last = text.rstrip("\n").rpartition("\n")
    return last.startswith(SIG) and last[len(SIG):] == hashlib.sha256((body + "\n").encode()).hexdigest()


def agent_parents(agent, home: str) -> list[str]:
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


def _bind(src: str, target: str, read_only=False) -> list[str]:
    j = json.dumps  # a JSON string is a YAML string: spaces, colons and quotes in paths stay intact
    return ["      - type: bind", f"        source: {j(src)}", f"        target: {j(target)}"] + (
        ["        read_only: true"] if read_only else [])


def override_yaml(paths, uid: int, gid: int, home: str, gitconfig: str | None = None, agent=(),
                  home_volume: bool = False) -> str:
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


def agents_yaml(agent) -> str:
    """The override of a compose-only install (no tp mode docker): only the agents' settings under /home/node."""
    lines = [AGENTS_HEAD + ", gitignored. The host's agent settings, read-only; the",
             "# logins stay in the container (설정 → 에이전트). Again after changing what exists: bin/tp mode agents --apply",
             "services:", "  tp:", "    volumes:"]
    for src, target in agent:
        lines += _bind(src, target, read_only=True)
    return _signed("\n".join(lines) + "\n")


def env_text(old: str, values: dict) -> str:
    """docker/.env with values set; other lines (TP_ORG, comments) stay."""
    out, seen = [], set()
    for ln in old.splitlines():
        k = ln.split("=", 1)[0].strip()
        if "=" in ln and not ln.lstrip().startswith("#") and k in values:
            out.append(f"{k}={values[k]}")
            seen.add(k)
        else:
            out.append(ln)
    out += [f"{k}={v}" for k, v in values.items() if k not in seen]
    return "\n".join(out) + "\n"


def _env_get(key: str) -> str:
    try:
        lines = ENV_FILE.read_text().splitlines()
    except OSError:
        return ""
    return next((ln.split("=", 1)[1].strip() for ln in lines if ln.split("=", 1)[0].strip() == key and "=" in ln), "")


def _github_login() -> str | None:
    from .server import github_status
    return github_status().get("login")


def _secret_names() -> list[tuple[str, str]]:
    """Named credentials to carry alongside the DB when moving to Docker."""
    from . import notion
    from .server import GITHUB_OAUTH_KEYCHAIN
    connections = storage_db.db().execute("SELECT id FROM notion_connections").fetchall()
    return [(github.GITHUB_KEYCHAIN, "github"), (config_runtime.settings()["asana_keychain_service"], "asana"),
            (GITHUB_OAUTH_KEYCHAIN, "client_id"), (notion.SERVICE, "oauth-app"),
            *((notion.SERVICE, r["id"]) for r in connections)]


def host_secrets() -> dict:
    """{service: {account: value}} of the stored tokens. Never printed."""
    out: dict = {}
    from . import notion
    for svc, acct in _secret_names():
        # Legacy single-account services may use an older account name. Notion tokens belong to a specific user.
        v = tp_secrets.secret_get(svc, acct) if svc == notion.SERVICE else tp_secrets.secret_get(svc)
        if v:
            out.setdefault(svc, {})[acct] = v
    return out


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


def _json_hits(v, pattern, key="") -> list[str]:
    """The keys of string values matching pattern (the keys only: a value may be a token)."""
    if isinstance(v, dict):
        return [h for k, x in v.items() for h in _json_hits(x, pattern, f"{key}.{k}" if key else str(k))]
    if isinstance(v, list):
        return [h for x in v for h in _json_hits(x, pattern, key)]
    return [key or "(값)"] if isinstance(v, str) and re.search(pattern, v) else []


def _keys(what: str, keys: list[str]) -> str:
    keys = list(dict.fromkeys(keys))
    return (f"{what}에 localhost나 호스트 경로를 쓰는 값 {len(keys)}개 ({', '.join(keys[:8])}"
            + (", …" if len(keys) > 8 else "") + "): 컨테이너에서는 안 닿을 수 있어요")


def warnings(agent=(), home: str = CONTAINER_HOME) -> list[str]:
    """What may fail in the container with the host's agent settings (agent_mounts(); shown, never changed)."""
    out = []
    host = str(Path.home()).rstrip("/") + "/"
    pattern = f"{HOST_VALUE_RE}|{re.escape(host)}"  # a host path outside the mounts does not exist in the container
    mounted = {Path(t).relative_to(home).as_posix(): Path(src) for src, t in agent}
    if ".claude/settings.json" in mounted:
        try:
            hooks = json.loads(mounted[".claude/settings.json"].read_text()).get("hooks") or {}
            n = sum(len(h.get("hooks") or []) for groups in hooks.values() for h in groups if isinstance(h, dict))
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
    links = []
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


def _wait(port: int, want: int, secs=UP_WAIT_S):
    url = f"http://127.0.0.1:{port}/api/state"
    code = None
    deadline = time.monotonic() + secs
    while True:
        try:
            with urllib.request.urlopen(url, timeout=5) as r:
                code = r.status
        except urllib.error.HTTPError as e:
            code = e.code
        except OSError:
            code = None
        if code == want:
            return
        if time.monotonic() >= deadline:
            break
        time.sleep(WAIT_POLL_S)
    raise RuntimeError(f"{url}이 {secs}초 안에 {want}로 답하지 않았어요 (마지막: {code}). cd docker && docker compose logs tp")


def _stop_services():
    if MAC:
        migrate._launchd_stop()
    else:
        _sh(["systemctl", "--user", "disable", "--now", "ticket-pilot-tick.timer", "ticket-pilot-dashboard.service"],
            check=False)


def _install():
    _sh([str(runtime.ROOT / "launchd" / "install.sh")], quiet=False, cwd=runtime.ROOT)


def _services_installed() -> bool:
    from . import setup as S
    return S.installed()


def _backup_db() -> str:
    dst = runtime.DB_PATH.parent / "backups" / f"tp-{datetime.now(timezone.utc):%Y%m%dT%H%M%SZ}.db"
    dst.parent.mkdir(parents=True, exist_ok=True)
    src = sqlite3.connect(f"file:{runtime.DB_PATH}?mode=ro", uri=True)
    out = sqlite3.connect(dst)
    try:
        src.backup(out)
    finally:
        out.close()
        src.close()
    return str(dst)


def _container_running() -> bool:
    return bool(_dc("ps", "--status", "running", "-q", "tp", check=False).stdout.strip())


def _container_busy() -> list[str]:
    if not _container_running():
        return []
    wait_s = max(0.0, float(MAINTENANCE_WAIT_S))
    poll_s = max(0.01, float(MAINTENANCE_POLL_S))
    p = _dc("exec", "-T", "tp", "python3", "-P", "-c", BUSY_PY, str(wait_s), str(poll_s))
    return [ln for ln in p.stdout.splitlines() if ln.strip()]


# the folders before "--": made and given to the container user one by one (never -R: under them are the host's
# read-only files); the paths after it: an empty root-owned leftover of a mount that is gone (the agents run as node,
# so only docker made those) is removed, else the agent could not write its own settings file there
_OWN_SH = ('set -e; while [ "$1" != "--" ]; do mkdir -p "$1"; chown node:node "$1"; shift; done; shift; '
           'for p in "$@"; do [ ! -e "$p" ] || find "$p" -maxdepth 0 -user root -empty -delete; done')


def _own_parents(agent, home: str, files=()) -> None:
    """In the running container, as root: the folders holding the agent mounts belong to the container user again,
    and the mount points no longer mounted are cleared (_OWN_SH)."""
    mounted = {t for _, t in agent}
    stale = [f"{home.rstrip('/')}/{rel}/{n}" for rel, _, names in AGENT_CONFIG for n in names]
    _dc(*files, "exec", "-T", "--user", "0", "tp", "sh", "-c", _OWN_SH, "sh", *agent_parents(agent, home), "--",
        *[t for t in stale if t not in mounted])


# ---------------------------------------------------------------- the switch

def _host_mounts(j: dict) -> list[str]:
    """j's mounts without the whole ~/.claude, ~/.codex a switch before TOOTHPASTE-141 recorded (their logins)."""
    whole = {os.path.abspath(_agent_folders(rel, env)) for rel, env, _ in AGENT_CONFIG}
    whole |= {os.path.abspath(Path.home() / rel) for rel, _, _ in AGENT_CONFIG}
    return [p for p in j["mounts"] if p not in whole]


def _docker_home(j: dict) -> list[str]:
    """j["home_volume"], j["agent"] for tp mode docker: HOME on its own volume and the agents' settings under it.
    Returns the agent entries left out (agent_mounts' refused)."""
    refused: list[str] = []
    j["home_volume"] = True
    j["agent"] = [list(m) for m in agent_mounts(str(Path.home()), refused)]
    return refused


def _overlap_problems(paths) -> list[str]:
    """login_overlap() as problems: the switch keeps the host's logins apart, or it does not run."""
    return [f"등록된 경로 {p}가 홈({Path.home()})이나 에이전트 폴더(~/.claude, ~/.codex, ~/.gemini, ~/.agents)를 담거나 "
            "그 안에 있어 컨테이너에 호스트의 로그인·세션도 보여요. 설정에서 그 아래의 저장소 폴더로 바꾸세요 "
            "(저장소 경로, worktree_root, clone_root)" for p in login_overlap(paths)]


def _refused_warning(refused) -> list[str]:
    if not refused:
        return []
    return [f"연결하지 않은 항목 {len(refused)}개: 실제 위치가 설정 파일이 아니에요(로그인 파일, 에이전트 폴더의 다른 곳, "
            f"에이전트 폴더를 담은 폴더, 로그인 파일이 든 폴더) ({'; '.join(refused[:8])}" + ("; …" if len(refused) > 8 else "")
            + "). 쓰려면 그 링크를 설정 파일·폴더로 바꾸세요"]


def _agent_lines(agent) -> list[str]:
    if not agent:
        return ["에이전트 설정: 호스트에 연결할 것이 없어요"]
    return (["에이전트 설정 (읽기 전용, 로그인·세션은 빼고):"] + [f"  {src} → {t}" for src, t in agent]
            + ["에이전트 로그인: 호스트와 따로예요. 컨테이너에서 대시보드 설정 → 에이전트 → 활성 계정으로 로그인하세요"])


def _plan_docker(j: dict, admins: str | None) -> tuple[list[str], list[str], list[str]]:
    """(lines, problems, warnings) for host -> Docker; fills j with what the steps need."""
    s = config_runtime.settings()
    if not j.get("done"):
        j["mounts"] = mounts()
        j["port"] = int(s["dashboard_port"])
        j["services"] = _services_installed()
        gc = Path.home() / ".gitconfig"
        j["gitconfig"] = str(gc) if gc.is_file() else None
    refused: list[str] = []
    if "agent" not in j and "files" in j.get("done", []):
        # a switch started before TOOTHPASTE-141, its override already written with the whole ~/.claude, ~/.codex:
        # finish it as it was (nothing here may chown those host folders), tp mode agents --apply changes it after
        j["agent"], j["home_volume"], j["legacy"] = [], False, True
    elif not j.get("done") or "agent" not in j:
        refused = _docker_home(j)
    if not j.get("legacy"):
        j["mounts"] = _host_mounts(j)
    roots = {os.path.abspath(os.path.expanduser(s.get(k) or "")) for k in ("worktree_root", "clone_root")}
    missing = [p for p in j["mounts"] if not os.path.exists(p) and p not in roots]
    j["admins"] = admins or j.get("admins") or _env_get("TP_ADMINS") or _github_login() or ""
    lines = ["같은 절대경로로 연결 (docker/compose.override.yaml):"] + [
        f"  {p}" + ("   (없어요: 건너뜀)" if p in missing else "") for p in j["mounts"]]
    if j["gitconfig"]:
        lines.append(f"  {j['gitconfig']}   (읽기 전용: 에이전트 커밋의 이름과 이메일)")
    lines += (["에이전트 설정: 이전 방식으로 이어서 해요 (~/.claude, ~/.codex 전체). 끝난 뒤 bin/tp mode agents --apply로 "
               "설정만 연결하고 로그인을 나눠요"] if j.get("legacy") else _agent_lines(j["agent"]))
    lines += [f"컨테이너 사용자: uid {os.getuid()}, gid {os.getgid()}, HOME {Path.home()}"
              + (f" ({HOME_VOLUME} volume)" if j["home_volume"] else ""),
              f"관리자 (TP_ADMINS): {j['admins'] or '(없음)'}",
              f"주소: http://127.0.0.1:{j['port']} (모든 접속에 GitHub 로그인)",
              f"DB: {runtime.DB_PATH} → 백업 → tp-data volume, 이후 호스트 DB는 읽기 전용",
              "토큰: " + (", ".join(sorted(host_secrets())) or "(없음)") + " → volume의 비밀값 파일",
              "서비스: " + ("launchd" if MAC else "systemd") + (" 멈춤" if j["services"] else " (설치돼 있지 않아요)")]
    problems = []
    if not ADMINS_RE.fullmatch(j["admins"]):
        problems.append("관리자 GitHub 아이디가 없어요: --admins <아이디,아이디> (GitHub 연결이 있으면 그 계정이 기본값)")
    if "up" not in j.get("done", []):  # once the DB is in the volume, the host one is not the live one anymore
        problems += [f"실행 중: {b}" for b in migrate.wait_busy(storage_db.db(), timeout=MAINTENANCE_WAIT_S, poll=MAINTENANCE_POLL_S)]
    if not j.get("legacy") and "files" not in j.get("done", []):
        problems += _overlap_problems(j["mounts"])
    problems += [f"Docker 환경: {c['title']}: {c['detail']} → {c['fix']}"
                 for c in check(j["mounts"] + [src for src, _ in j["agent"]]) if not c["ok"]]
    warns = [f"{p}가 없어 연결하지 않아요" for p in missing] + _refused_warning(refused)
    return lines, problems, warns + warnings(j["agent"], str(Path.home()))


def _steps_docker(j: dict) -> list:
    uid, gid = os.getuid(), os.getgid()

    def files():
        s = config_runtime.settings()
        for k in ("worktree_root", "clone_root"):  # mounted, so they must exist (docker would make them root's)
            os.makedirs(os.path.expanduser(s[k]), exist_ok=True)
        paths = [p for p in j["mounts"] if os.path.exists(p)]
        agent = [(src, t) for src, t in j["agent"] if os.path.exists(src)]
        OVERRIDE.write_text(override_yaml(paths, uid, gid, str(Path.home()), j["gitconfig"], agent, j["home_volume"]))
        old = ENV_FILE.read_text() if ENV_FILE.exists() else ""
        ENV_FILE.write_text(env_text(old, {"TP_ADMINS": j["admins"], "TP_PORT": j["port"]}))
        print(f"  {OVERRIDE}\n  {ENV_FILE}")

    def db_in():
        name = os.path.basename(j["backup"])
        # as root: a tp-data volume from an earlier Docker install may belong to another uid; an older tp.db stays
        _dc("run", "--rm", "--no-deps", "-T", "--user", "0", "-v", _vol(os.path.dirname(j['backup']), "/import:ro"),
            "tp", "sh", "-c",
            f'set -e; cd {DATA_IN}; mkdir -p backups; '
            f'if [ -f tp.db ]; then '
            f'python3 -c "import sqlite3; c=sqlite3.connect(\'tp.db\'); c.execute(\'PRAGMA wal_checkpoint(TRUNCATE)\'); c.close()" 2>/dev/null || true; '
            f'mv tp.db "backups/tp-before-mode-$(date +%s).db"; fi; '
            f'rm -f tp.db-journal tp.db-wal tp.db-shm; '
            f'cp "/import/{name}" tp.db; chown -R {uid}:{gid} {DATA_IN}')

    def secrets():
        d = host_secrets()
        if d:
            _dc("run", "--rm", "--no-deps", "-T", "tp", "python3", "-P", "-c", SECRETS_IN,
                input=json.dumps(d))
        print(f"  {len(d)}개")

    def up():
        _dc("up", "-d", quiet=False)
        _wait(j["port"], 401)

    def readonly():
        os.chmod(runtime.DB_PATH, 0o444)  # TP-8: from now on only the container writes a tp.db

    def own():
        if j["home_volume"]:  # otherwise (legacy) the home is the host's old whole folders: nothing to chown
            _own_parents(j["agent"], str(Path.home()))

    def stop():
        if j["services"]:
            _stop_services()
        con = storage_db.db()
        again = migrate.wait_busy(con, timeout=MAINTENANCE_WAIT_S, poll=MAINTENANCE_POLL_S)  # the last tick may have started one
        connection.close_db(con)  # nothing below writes the host DB
        if again:
            raise RuntimeError("그 사이에 시작된 작업이 있어요: " + ", ".join(again))

    return [("stop", "서비스 멈춤" + ("" if j["services"] else " (설치돼 있지 않아요)"), stop),
            ("backup", "DB 백업", lambda: (j.__setitem__("backup", _backup_db()), print(f"  {j['backup']}"))),
            ("files", "compose override, docker/.env", files),
            ("build", "이미지 빌드 (docker compose build)", lambda: _dc("build", quiet=False)),
            ("db", "DB를 tp-data volume으로", db_in),
            ("secrets", "토큰을 volume의 비밀값 파일로", secrets),
            ("up", "docker compose up -d (/api/state가 401로 답하기를 기다림)", up),
            ("agent_dirs", "에이전트 설정을 담는 컨테이너 폴더를 컨테이너 사용자 것으로", own),
            ("readonly", "호스트 DB를 읽기 전용으로", readonly)]


def _undo_docker(j: dict) -> list[str]:
    steps = []
    if any(k in j["done"] for k in ("build", "db", "secrets", "up")):
        steps.append(f"cd {DOCKER_DIR} && docker compose down   # volume은 남아요")
    if "readonly" in j["done"]:
        steps.append(f"chmod 644 {runtime.DB_PATH}")
    if "files" in j["done"]:
        steps.append(f"rm {OVERRIDE}   # docker compose가 자동으로 읽어요")
    if "stop" in j["done"] and j.get("services"):
        steps.append(f"{runtime.ROOT}/launchd/install.sh   # 서비스 다시 켜기")
    return steps


def _plan_host(j: dict) -> tuple[list[str], list[str], list[str]]:
    if not j.get("done"):
        j["port"] = int(_env_get("TP_PORT") or 3032)
        j["services"] = j.get("services", True)
    lines = [f"DB: tp-data volume → {runtime.DB_PATH} (지금 호스트 DB는 백업)",
             "토큰: volume의 비밀값 파일 → " + tp_secrets.secret_store(),
             "compose: docker compose stop, down (volume은 남아요)",
             "서비스: " + (f"{runtime.ROOT}/launchd/install.sh ({'launchd' if MAC else 'systemd'})" if j["services"]
                         else "설치하지 않아요 (Docker로 옮기기 전에도 없었어요)"),
             "주소: http://127.0.0.1:<dashboard_port> (127.0.0.1은 로그인 없이)"]
    problems = [f"Docker 환경: {c['title']}: {c['detail']} → {c['fix']}" for c in check()
                if not c["ok"] and c["id"] in ("docker", "daemon", "compose")]
    if not problems and "stop" not in j.get("done", []):
        try:
            problems += [f"실행 중 (컨테이너): {b}" for b in _container_busy()]
        except RuntimeError as e:
            problems.append(f"컨테이너에서 실행 중인 작업을 확인하지 못했어요: {e}")
    return lines, problems, []


def _steps_host(j: dict) -> list:
    uid, gid = os.getuid(), os.getgid()

    def backup():
        if runtime.DB_PATH.exists():
            dst = runtime.DB_PATH.parent / "backups" / f"tp-{datetime.now(timezone.utc):%Y%m%dT%H%M%SZ}-host.db"
            dst.parent.mkdir(parents=True, exist_ok=True)
            src = sqlite3.connect(f"file:{runtime.DB_PATH}?mode=ro", uri=True)
            out = sqlite3.connect(dst)
            try:
                src.backup(out)
            finally:
                out.close()
                src.close()
            j["backup"] = str(dst)
            print(f"  {dst}")

    def db_out():
        out = runtime.DB_PATH.parent / "backups" / f"docker-{datetime.now(timezone.utc):%Y%m%dT%H%M%SZ}"
        out.mkdir(parents=True, exist_ok=True)
        _dc("run", "--rm", "--no-deps", "-T", "--user", "0", "-v", _vol(out, "/export"), "tp", "sh", "-c",
            f'set -e; python3 -c "import sqlite3; d = sqlite3.connect(\'/export/tp.db\'); '
            f'sqlite3.connect(\'{DATA_IN}/tp.db\').backup(d); d.close()"; chown {uid}:{gid} /export/tp.db')
        tmp = runtime.DB_PATH.with_name("tp.db.from-docker")
        shutil.copyfile(out / "tp.db", tmp)
        os.chmod(tmp, 0o644)
        for x in ("-journal", "-wal", "-shm"):
            Path(f"{runtime.DB_PATH}{x}").unlink(missing_ok=True)
        os.replace(tmp, runtime.DB_PATH)
        print(f"  {runtime.DB_PATH} (volume의 사본: {out}/tp.db)")

    def secrets():
        p = _dc("run", "--rm", "--no-deps", "-T", "--user", "0", "tp", "python3", "-P", "-c", SECRETS_OUT)
        d = json.loads(p.stdout.strip().splitlines()[-1] if p.stdout.strip() else "{}")
        n = 0
        for svc, accts in d.items():
            for acct, v in accts.items():
                tp_secrets.secret_set(svc, acct, v)
                n += 1
        print(f"  {n}개")

    return [("stop", "docker compose stop (돌던 tick이 끝나기를 기다림)", lambda: _dc("stop", quiet=False)),
            ("backup", "호스트 DB 백업", backup),
            ("db", "volume의 DB를 호스트로", db_out),
            ("secrets", "volume의 토큰을 " + tp_secrets.secret_store() + "로", secrets),
            ("down", "docker compose down (volume은 남아요)", lambda: _dc("down", quiet=False)),
            ("install", "서비스 다시 설치 (launchd/install.sh)",
             lambda: _install() if j["services"] else print("  건너뜀 (설치돼 있지 않았어요)"))]


def _undo_host(j: dict) -> list[str]:
    steps = []
    if "db" in j["done"] and j.get("backup"):
        steps.append(f"cp {j['backup']} {runtime.DB_PATH} && rm -f {runtime.DB_PATH}-wal {runtime.DB_PATH}-shm && chmod 444 {runtime.DB_PATH}   # 호스트 DB를 전과 같이")
    if "install" in j["done"] and j.get("services"):
        steps.append("서비스 멈추기: " + ("launchctl bootout gui/$(id -u)/com.ticket-pilot.tick (dashboard도)" if MAC
                                     else "systemctl --user disable --now ticket-pilot-tick.timer ticket-pilot-dashboard.service"))
    if "stop" in j["done"]:
        steps.append(f"cd {DOCKER_DIR} && docker compose up -d")
    return steps


def _one_run(fn, *a):
    # one run at a time: a second one (double click, CLI) would redo finished steps over the live DB
    state_path().parent.mkdir(parents=True, exist_ok=True)
    with open(state_path().with_name("mode.lock"), "w") as run_lock:
        try:
            fcntl.flock(run_lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise SystemExit("다른 tp mode가 실행 중이에요. 끝난 뒤 다시 실행하세요 (기록: ~/tp-work/logs/mode.log)") from None
        return fn(*a)


def switch(to: str, apply: bool = False, admins: str | None = None):
    if not apply:
        return _switch(to, apply, admins)
    return _one_run(_switch, to, apply, admins)


def _compose_files() -> list[str]:
    """-f of the installed container: an install the update manager runs uses compose.update.yaml too."""
    if not (DOCKER_DIR / ".update").is_dir():
        return []
    return ["-f", "compose.yaml", *(["-f", "compose.override.yaml"] if OVERRIDE.is_file() else []),
            "-f", "compose.update.yaml"]


def _up_again() -> str:
    """The command that recreates the installed container with its compose files (_compose_files)."""
    return f"cd {DOCKER_DIR} && docker compose {' '.join(_compose_files() + ['up', '-d', '--no-deps', 'tp'])}"


def _unsigned_ours(old: str, st: dict, uid: int, gid: int, home: str) -> tuple[bool, list[str]]:
    """Whether old is an override tp mode docker wrote before the signature (SIG), unchanged since: the text
    override_yaml makes from the state's entries that old binds (the switch left out what did not exist then).
    An entry old leaves out that exists now is unclear: missing at the switch, or a block the user deleted. Those come
    back as the second value, and old does not count as ours then (rewriting it would mount what the user removed)."""
    j = json.dumps
    there = lambda p: f"        source: {j(p)}\n" in old  # noqa: E731
    gc = st.get("gitconfig")
    srcs = [*(st.get("mounts") or []), *([gc] if gc else []), *(m[0] for m in st.get("agent") or [])]
    if old != override_yaml([p for p in st.get("mounts") or [] if there(p)], uid, gid, home,
                            gc if gc and there(gc) else None,
                            [tuple(m) for m in st.get("agent") or [] if there(m[0])],
                            bool(st.get("home_volume"))).rsplit(SIG, 1)[0]:
        return False, []
    unclear = list(dict.fromkeys(p for p in srcs if not there(p) and os.path.lexists(p)))
    return not unclear, unclear


def agents(apply: bool = False):
    """tp mode agents (TOOTHPASTE-141): the host's agent settings into the container, read-only, logins apart.
    After tp mode docker: the whole override again (HOME on its own volume). A compose-only install: an override with
    only these mounts under /home/node. With --apply it writes the override and recreates a running, idle container."""
    return _one_run(_agents, apply) if apply else _agents(apply)


def _agents(apply: bool):
    st = _state()
    if st and not st.get("finished"):
        raise SystemExit(f"{'Docker' if st.get('to') == 'docker' else '호스트'}로 바꾸던 중이에요 ({state_path()}). "
                         f"먼저 끝내세요: bin/tp mode {st.get('to')} --apply")
    switched = current() == "docker"
    refused: list[str] = []
    old = OVERRIDE.read_text() if OVERRIDE.is_file() else ""
    if switched:  # tp mode docker wrote the override: write it again from its state
        uid, gid, home = os.getuid(), os.getgid(), str(Path.home())
        unclear: list[str] = []
        ours = not old or _unedited(old)
        if not ours:
            ours, unclear = _unsigned_ours(old, st, uid, gid, home)
        j = dict(st)
        j.pop("legacy", None)
        refused = _docker_home(j)
        j["mounts"] = _host_mounts(j)
        overlap = _overlap_problems(j["mounts"])
        if overlap:
            raise SystemExit("바꿀 수 없어요 (아무것도 바꾸지 않았어요):\n" + "\n".join(f"  - {p}" for p in overlap))
        agent = [tuple(m) for m in j["agent"]]
        text = override_yaml([p for p in j["mounts"] if os.path.exists(p)], uid, gid, home, j.get("gitconfig"), agent,
                             j["home_volume"])
        if unclear:
            raise SystemExit(f"{OVERRIDE}은 서명 없는 예전 파일이라 바꾸지 않았어요. 이 경로가 빠진 것이 전환 때 없어서인지 "
                             "직접 지워서인지 알 수 없어요: " + ", ".join(unclear) + "\n지운 것이면 아래 내용에서도 빼고, "
                             f"아래 내용으로 그 파일을 바꾼 뒤 컨테이너를 다시 만드세요 ({_up_again()}):\n\n"
                             + text.rsplit(SIG, 1)[0])
        if not ours:
            raise SystemExit(f"{OVERRIDE}을 tp mode docker가 쓴 뒤 고친 것 같아 바꾸지 않았어요. 고친 부분(포트, 환경, "
                             "마운트 등)을 아래 내용에 옮겨 그 파일을 바꾼 뒤 컨테이너를 다시 만드세요 "
                             f"({_up_again()}):\n\n" + text.rsplit(SIG, 1)[0])
    else:
        home = CONTAINER_HOME
        agent = agent_mounts(home, refused)
        text = agents_yaml(agent) if agent else None
        if old.startswith("# Written by `tp mode docker`"):
            raise SystemExit(f"{OVERRIDE}은 tp mode docker가 쓴 것이에요 (호스트로 돌아온 뒤 남음). 이 설치가 compose만 "
                             f"쓴다면 지우고 다시 실행하세요: rm {OVERRIDE}")
        if old and not (old.startswith(AGENTS_HEAD) and _unedited(old)):
            if not text:
                print("에이전트 설정: 호스트에 연결할 것이 없어요")
                return
            raise SystemExit(f"{OVERRIDE}을 직접 만들거나 고친 것 같아 바꾸지 않았어요. services.tp.volumes에 이것을 "
                             "넣으세요:\n\n" + "\n".join(text.rsplit(SIG, 1)[0].splitlines()[5:]))
    print("호스트의 에이전트 설정 → 컨테이너" + (" (tp mode docker로 바꾼 설치)" if switched else ""))
    for ln in _agent_lines(agent):
        print(ln)
    print(f"파일: {OVERRIDE}" + ("" if text else " (연결할 것이 없어 지워요)" if OVERRIDE.is_file() else " (만들지 않아요)"))
    warns = _refused_warning(refused) + warnings(agent, home)
    if not switched and os.getuid() != 1000:  # the image's node user; compose-only keeps it
        hidden = [src for src, _ in agent if not os.stat(src).st_mode & 0o004]
        if hidden:
            warns.append(f"컨테이너 사용자(uid 1000)가 못 읽는 파일·폴더 {len(hidden)}개 (호스트 uid {os.getuid()}, "
                         f"다른 사용자 읽기 권한 없음): {', '.join(hidden[:5])}")
    for w in warns:
        print(f"주의: {w}")
    problems = [f"Docker 환경: {c['title']}: {c['detail']} → {c['fix']}"
                for c in check([src for src, _ in agent]) if not c["ok"] and c["id"] == "sharing"]
    if problems:
        raise SystemExit("\n바꿀 수 없어요 (아무것도 바꾸지 않았어요):\n" + "\n".join(f"  - {p}" for p in problems))
    if not apply:
        print("\n미리보기예요. 바꾼 것은 없어요. 실제로 바꾸려면 --apply를 붙이세요.")
        return
    sys.stdout.flush()
    if not text and not OVERRIDE.is_file():
        print("\n바꿀 것이 없어요.")
        return
    before = OVERRIDE.read_text() if OVERRIDE.is_file() else None

    def write(t):
        if t:
            OVERRIDE.write_text(t)
        else:
            OVERRIDE.unlink(missing_ok=True)
    write(text)
    if switched:
        state_path().write_text(json.dumps(j, ensure_ascii=False, indent=1))
    files = _compose_files()
    again = _up_again()
    if not _container_running():
        print(f"\n{OVERRIDE.name}를 썼어요. 컨테이너를 시작하면 연결돼요 (설치 중이면 docker_update_manager install이 "
              f"읽어요): {again}\n시작한 뒤 다시 bin/tp mode agents --apply (폴더 권한)")
        return
    busy = _container_busy()
    if busy:
        print(f"\n{OVERRIDE.name}를 썼어요. 컨테이너에서 실행 중인 작업이 있어 다시 시작하지 않았어요 ("
              + ", ".join(busy[:3]) + f"). 끝난 뒤: {again}\n그 뒤 다시 bin/tp mode agents --apply (폴더 권한)")
        return
    print("- 컨테이너 다시 만들기 (docker compose up -d)", flush=True)
    try:
        _dc(*files, "up", "-d", "--no-deps", "tp", quiet=False)
    except RuntimeError as e:  # the old override back, and the container with it
        write(before)
        p = _dc(*_compose_files(), "up", "-d", "--no-deps", "tp", check=False)
        raise SystemExit(f"\n실패: {e}\n{OVERRIDE.name}를 전으로 되돌렸어요"
                         + ("" if p.returncode == 0 else f". 컨테이너를 다시 시작하세요: {again}")) from None
    _own_parents(agent, home, files)
    print("\n끝났어요. 에이전트 로그인은 컨테이너에서 따로 해요: 대시보드 설정 → 에이전트 → 활성 계정")


def _switch(to: str, apply: bool, admins: str | None):
    sp = state_path()
    prev = _state()
    if prev and not prev.get("finished") and prev.get("to") != to:
        raise SystemExit(f"{'Docker' if prev['to'] == 'docker' else '호스트'}로 바꾸던 중이에요 ({sp}). 먼저 끝내세요: "
                         f"bin/tp mode {prev['to']} --apply   (그만두려면 그 실행이 알려준 대로 되돌린 뒤 {sp}을 지우세요)")
    resumed = bool(prev) and not prev.get("finished") and prev.get("to") == to
    if not resumed and (current() == "docker") == (to == "docker"):
        print(f"이미 {'Docker' if to == 'docker' else '호스트'}에서 돌고 있어요. 바꿀 것이 없어요.")
        return
    j = prev if resumed else {"to": to, "done": [], "started": records.now(),
                              # going back: install the services only when they were there before Docker
                              **({"services": prev.get("services", True)} if to == "host" else {})}
    lines, problems, warns = _plan_docker(j, admins) if to == "docker" else _plan_host(j)
    print(("호스트 → Docker" if to == "docker" else "Docker → 호스트") + ("   (이어서 실행: 끝난 단계는 건너뛰어요)" if resumed else ""))
    for ln in lines:
        print(ln)
    for w in warns:
        print(f"주의: {w}")
    sys.stdout.flush()  # the plan before the reason on a shared terminal / log
    if problems:
        raise SystemExit("\n바꿀 수 없어요 (아무것도 바꾸지 않았어요):\n" + "\n".join(f"  - {p}" for p in problems))
    if not apply:
        print("\n미리보기예요. 바꾼 것은 없어요. 실제로 바꾸려면 --apply를 붙이세요.")
        return

    def save():
        sp.parent.mkdir(parents=True, exist_ok=True)
        sp.write_text(json.dumps(j, ensure_ascii=False, indent=1))

    lock = None
    try:
        if to == "docker" and "up" not in j["done"]:
            lock = migrate.tick_lock()  # held until the container runs: a host tick must not start an agent
        save()
        for key, title, fn in _steps_docker(j) if to == "docker" else _steps_host(j):
            if key in j["done"]:
                print(f"- {title}: 이미 끝남")
                continue
            print(f"- {title}", flush=True)
            fn()
            j["done"].append(key)
            save()
    except (Exception, KeyboardInterrupt) as e:  # noqa: BLE001
        sys.stdout.flush()
        if to == "docker" and "db" in j["done"] and "up" not in j["done"]:
            _dc("stop", check=False)  # a container that came up would write the volume's copy while the host one is live
        undo = (_undo_docker if to == "docker" else _undo_host)(j) + [f"rm {sp}   # 안 지우면 다음 실행이 끝난 단계를 건너뛰어요"]
        raise SystemExit(f"\n실패: {e}\n끝난 단계: {', '.join(j['done']) or '(없음)'}\n\n"
                         f"고친 뒤 이어서 하려면 (끝난 단계는 건너뛰어요):\n  {runtime.ROOT}/bin/tp mode {to} --apply\n\n"
                         "되돌리려면 (순서대로):\n" + "\n".join(f"  {i}. {s}" for i, s in enumerate(undo, 1))) from None
    finally:
        if lock:
            lock.close()
    j["finished"] = records.now()
    save()
    if to == "docker":
        print(f"\n끝났어요 (Docker). http://127.0.0.1:{j['port']} 에서 GitHub로 로그인하세요 (관리자: {j['admins']}).\n"
              f"  에이전트 로그인: 대시보드 설정 → 에이전트 → 활성 계정   업데이트: git pull && "
              f"(cd docker && docker compose up -d --build)\n"
              f"  호스트 DB {runtime.DB_PATH}는 이제 읽기 전용 백업이에요. 돌아가려면: bin/tp mode host --apply")
    else:
        print(f"\n끝났어요 (호스트). 대시보드: http://127.0.0.1:{j['port']} (로그인 없이). "
              "Docker volume(tp-data)은 남아 있어요: 필요 없으면 cd docker && docker compose down -v")


def main(what: str, apply: bool = False, admins: str | None = None):
    if runtime.docker():
        raise SystemExit(f"{runtime.DOCKER_OFF}: 호스트의 checkout에서 실행하세요 (bin/tp mode {what})")
    if what == "agents":
        return agents(apply)
    if what == "check":
        print(f"지금 방식: {({'docker': 'Docker', 'macos': 'macOS 직접', 'linux': 'Linux 직접'})[current()]}")
        items = check(mounts() if current() != "docker" else [])
        for c in items:
            print(f"{'통과' if c['ok'] else '실패'}  {c['title']}: {c['detail']}" + (f"\n      → {c['fix']}" if c["fix"] else ""))
        raise SystemExit(0 if all(c["ok"] for c in items) else 1)
    switch(what, apply, admins)
