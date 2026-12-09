"""Synchronize host agent settings into Docker overrides (`tp mode agents`) and manage container runtime state."""
from __future__ import annotations

import fcntl
import json
import os
import sys
from collections.abc import Callable, Sequence
from pathlib import Path
from typing import Any, TypeVar, cast

from . import mode_env as ME

_T = TypeVar("_T")

# the folders before "--": made and given to the container user one by one (never -R: under them are the host's
# read-only files); the paths after it: an empty root-owned leftover of a mount that is gone (the agents run as node,
# so only docker made those) is removed, else the agent could not write its own settings file there
_OWN_SH = ('set -e; while [ "$1" != "--" ]; do mkdir -p "$1"; chown node:node "$1"; shift; done; shift; '
           'for p in "$@"; do [ ! -e "$p" ] || find "$p" -maxdepth 0 -user root -empty -delete; done')


def _one_run(fn: Callable[..., _T], *a: Any) -> _T:
    # one run at a time: a second one (double click, CLI) would redo finished steps over the live DB
    ME.state_path().parent.mkdir(parents=True, exist_ok=True)
    with open(ME.state_path().with_name("mode.lock"), "w") as run_lock:
        try:
            fcntl.flock(run_lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise SystemExit("다른 tp mode가 실행 중이에요. 끝난 뒤 다시 실행하세요 (기록: ~/tp-work/logs/mode.log)") from None
        return fn(*a)


def _container_running() -> bool:
    return bool(ME.dc("ps", "--status", "running", "-q", "tp", check=False).stdout.strip())


def _container_busy() -> list[str]:
    if not _container_running():
        return []
    wait_s = max(0.0, float(ME.MAINTENANCE_WAIT_S))
    poll_s = max(0.01, float(ME.MAINTENANCE_POLL_S))
    p = ME.dc("exec", "-T", "tp", "python3", "-P", "-c", ME.BUSY_PY, str(wait_s), str(poll_s))
    return [ln for ln in p.stdout.splitlines() if ln.strip()]


def _own_parents(agent: Sequence[tuple[str, str]], home: str, files: Sequence[str] = ()) -> None:
    """In the running container, as root: the folders holding the agent mounts belong to the container user again,
    and the mount points no longer mounted are cleared (_OWN_SH)."""
    mounted = {t for _, t in agent}
    stale = [f"{home.rstrip('/')}/{rel}/{n}" for rel, _, names in ME.AGENT_CONFIG for n in names]
    ME.dc(*files, "exec", "-T", "--user", "0", "tp", "sh", "-c", _OWN_SH, "sh", *ME.agent_parents(agent, home), "--",
          *[t for t in stale if t not in mounted])


def _host_mounts(j: dict[str, Any]) -> list[str]:
    """j's mounts without the whole ~/.claude, ~/.codex a switch before TOOTHPASTE-141 recorded (their logins)."""
    whole = {os.path.abspath(ME.agent_folders(rel, env)) for rel, env, _ in ME.AGENT_CONFIG}
    whole |= {os.path.abspath(Path.home() / rel) for rel, _, _ in ME.AGENT_CONFIG}
    return [str(p) for p in j["mounts"] if p not in whole]


def _docker_home(j: dict[str, Any]) -> list[str]:
    """j["home_volume"], j["agent"] for tp mode docker: HOME on its own volume and the agents' settings under it.
    Returns the agent entries left out (agent_mounts' refused)."""
    refused: list[str] = []
    j["home_volume"] = True
    j["agent"] = [list(m) for m in ME.agent_mounts(str(Path.home()), refused)]
    return refused


def _overlap_problems(paths: Sequence[str]) -> list[str]:
    """login_overlap() as problems: the switch keeps the host's logins apart, or it does not run."""
    return [f"등록된 경로 {p}가 홈({Path.home()})이나 에이전트 폴더(~/.claude, ~/.codex, ~/.gemini, ~/.agents)를 담거나 "
            "그 안에 있어 컨테이너에 호스트의 로그인·세션도 보여요. 설정에서 그 아래의 저장소 폴더로 바꾸세요 "
            "(저장소 경로, worktree_root, clone_root)" for p in ME.login_overlap(paths)]


def _refused_warning(refused: Sequence[str]) -> list[str]:
    if not refused:
        return []
    return [f"연결하지 않은 항목 {len(refused)}개: 실제 위치가 설정 파일이 아니에요(로그인 파일, 에이전트 폴더의 다른 곳, "
            f"에이전트 폴더를 담은 폴더, 로그인 파일이 든 폴더) ({'; '.join(refused[:8])}" + ("; …" if len(refused) > 8 else "")
            + "). 쓰려면 그 링크를 설정 파일·폴더로 바꾸세요"]


def _agent_lines(agent: Sequence[tuple[str, str]]) -> list[str]:
    if not agent:
        return ["에이전트 설정: 호스트에 연결할 것이 없어요"]
    return (["에이전트 설정 (읽기 전용, 로그인·세션은 빼고):"] + [f"  {src} → {t}" for src, t in agent]
            + ["에이전트 로그인: 호스트와 따로예요. 컨테이너에서 대시보드 설정 → 에이전트 → 활성 계정으로 로그인하세요"])


def _compose_files() -> list[str]:
    """-f of the installed container: an install the update manager runs uses compose.update.yaml too."""
    if not (ME.DOCKER_DIR / ".update").is_dir():
        return []
    return ["-f", "compose.yaml", *(["-f", "compose.override.yaml"] if ME.OVERRIDE.is_file() else []),
            "-f", "compose.update.yaml"]


def _up_again() -> str:
    """The command that recreates the installed container with its compose files (_compose_files)."""
    return f"cd {ME.DOCKER_DIR} && docker compose {' '.join(_compose_files() + ['up', '-d', '--no-deps', 'tp'])}"


def _unsigned_ours(old: str, st: dict[str, Any], uid: int, gid: int, home: str) -> tuple[bool, list[str]]:
    """Whether old is an override tp mode docker wrote before the signature (SIG), unchanged since: the text
    override_yaml makes from the state's entries that old binds (the switch left out what did not exist then).
    An entry old leaves out that exists now is unclear: missing at the switch, or a block the user deleted. Those come
    back as the second value, and old does not count as ours then (rewriting it would mount what the user removed)."""
    j = json.dumps

    def there(p: str) -> bool:
        return f"        source: {j(p)}\n" in old

    gc_raw: Any = st.get("gitconfig")
    gc = gc_raw if isinstance(gc_raw, str) else None
    mounts_raw = [str(x) for x in cast(list[Any], st.get("mounts") or [])]
    agent_raw = [cast(tuple[Any, Any], m) for m in cast(list[Any], st.get("agent") or [])]
    srcs: list[str] = [*mounts_raw, *([gc] if gc else []), *(str(m[0]) for m in agent_raw)]
    agent_pairs: list[tuple[str, str]] = [(str(m[0]), str(m[1])) for m in agent_raw if there(str(m[0]))]
    if old != ME.override_yaml([p for p in mounts_raw if there(p)], uid, gid, home,
                               gc if gc and there(gc) else None,
                               agent_pairs,
                               bool(st.get("home_volume"))).rsplit(ME.SIG, 1)[0]:
        return False, []
    unclear = list(dict.fromkeys(p for p in srcs if not there(p) and os.path.lexists(p)))
    return not unclear, unclear


def agents(apply: bool = False) -> None:
    """tp mode agents (TOOTHPASTE-141): the host's agent settings into the container, read-only, logins apart.
    After tp mode docker: the whole override again (HOME on its own volume). A compose-only install: an override with
    only these mounts under /home/node. With --apply it writes the override and recreates a running, idle container."""
    if apply:
        _one_run(_agents, apply)
    else:
        _agents(apply)


def _agents(apply: bool) -> None:
    st = ME.read_state()
    if st and not st.get("finished"):
        raise SystemExit(f"{'Docker' if st.get('to') == 'docker' else '호스트'}로 바꾸던 중이에요 ({ME.state_path()}). "
                         f"먼저 끝내세요: bin/tp mode {st.get('to')} --apply")
    switched = ME.current() == "docker"
    refused: list[str] = []
    old = ME.OVERRIDE.read_text() if ME.OVERRIDE.is_file() else ""
    j: dict[str, Any] = {}
    agent: list[tuple[str, str]]
    if switched:  # tp mode docker wrote the override: write it again from its state
        uid, gid, home = os.getuid(), os.getgid(), str(Path.home())
        unclear: list[str] = []
        ours = not old or ME.unedited(old)
        if not ours:
            ours, unclear = _unsigned_ours(old, st, uid, gid, home)
        j = dict(st)
        j.pop("legacy", None)
        refused = _docker_home(j)
        j["mounts"] = _host_mounts(j)
        overlap = _overlap_problems(j["mounts"])
        if overlap:
            raise SystemExit("바꿀 수 없어요 (아무것도 바꾸지 않았어요):\n" + "\n".join(f"  - {p}" for p in overlap))
        agent = [(str(m[0]), str(m[1])) for m in j["agent"]]
        text: str | None = ME.override_yaml(
            [p for p in j["mounts"] if os.path.exists(p)],
            uid,
            gid,
            home,
            j.get("gitconfig"),
            agent,
            bool(j["home_volume"]),
        )
        assert text is not None
        if unclear:
            raise SystemExit(f"{ME.OVERRIDE}은 서명 없는 예전 파일이라 바꾸지 않았어요. 이 경로가 빠진 것이 전환 때 없어서인지 "
                             "직접 지워서인지 알 수 없어요: " + ", ".join(unclear) + "\n지운 것이면 아래 내용에서도 빼고, "
                             f"아래 내용으로 그 파일을 바꾼 뒤 컨테이너를 다시 만드세요 ({_up_again()}):\n\n"
                             + text.rsplit(ME.SIG, 1)[0])
        if not ours:
            raise SystemExit(f"{ME.OVERRIDE}을 tp mode docker가 쓴 뒤 고친 것 같아 바꾸지 않았어요. 고친 부분(포트, 환경, "
                             "마운트 등)을 아래 내용에 옮겨 그 파일을 바꾼 뒤 컨테이너를 다시 만드세요 "
                             f"({_up_again()}):\n\n" + text.rsplit(ME.SIG, 1)[0])
    else:
        home = ME.CONTAINER_HOME
        agent = ME.agent_mounts(home, refused)
        text = ME.agents_yaml(agent) if agent else None
        if old.startswith("# Written by `tp mode docker`"):
            raise SystemExit(f"{ME.OVERRIDE}은 tp mode docker가 쓴 것이에요 (호스트로 돌아온 뒤 남음). 이 설치가 compose만 "
                             f"쓴다면 지우고 다시 실행하세요: rm {ME.OVERRIDE}")
        if old and not (old.startswith(ME.AGENTS_HEAD) and ME.unedited(old)):
            if not text:
                print("에이전트 설정: 호스트에 연결할 것이 없어요")
                return
            raise SystemExit(f"{ME.OVERRIDE}을 직접 만들거나 고친 것 같아 바꾸지 않았어요. services.tp.volumes에 이것을 "
                             "넣으세요:\n\n" + "\n".join(text.rsplit(ME.SIG, 1)[0].splitlines()[5:]))
    print("호스트의 에이전트 설정 → 컨테이너" + (" (tp mode docker로 바꾼 설치)" if switched else ""))
    for ln in _agent_lines(agent):
        print(ln)
    print(f"파일: {ME.OVERRIDE}" + ("" if text else " (연결할 것이 없어 지워요)" if ME.OVERRIDE.is_file() else " (만들지 않아요)"))
    warns = _refused_warning(refused) + ME.warnings(agent, home)
    if not switched and os.getuid() != 1000:  # the image's node user; compose-only keeps it
        hidden = [src for src, _ in agent if not os.stat(src).st_mode & 0o004]
        if hidden:
            warns.append(f"컨테이너 사용자(uid 1000)가 못 읽는 파일·폴더 {len(hidden)}개 (호스트 uid {os.getuid()}, "
                         f"다른 사용자 읽기 권한 없음): {', '.join(hidden[:5])}")
    for w in warns:
        print(f"주의: {w}")
    problems = [f"Docker 환경: {c['title']}: {c['detail']} → {c['fix']}"
                for c in ME.check([src for src, _ in agent]) if not c["ok"] and c["id"] == "sharing"]
    if problems:
        raise SystemExit("\n바꿀 수 없어요 (아무것도 바꾸지 않았어요):\n" + "\n".join(f"  - {p}" for p in problems))
    if not apply:
        print("\n미리보기예요. 바꾼 것은 없어요. 실제로 바꾸려면 --apply를 붙이세요.")
        return
    sys.stdout.flush()
    if not text and not ME.OVERRIDE.is_file():
        print("\n바꿀 것이 없어요.")
        return
    before = ME.OVERRIDE.read_text() if ME.OVERRIDE.is_file() else None

    def write(t: str | None) -> None:
        if t:
            ME.OVERRIDE.write_text(t)
        else:
            ME.OVERRIDE.unlink(missing_ok=True)
    write(text)
    if switched:
        ME.state_path().write_text(json.dumps(j, ensure_ascii=False, indent=1))
    files = _compose_files()
    again = _up_again()
    if not _container_running():
        print(f"\n{ME.OVERRIDE.name}를 썼어요. 컨테이너를 시작하면 연결돼요 (설치 중이면 docker_update_manager install이 "
              f"읽어요): {again}\n시작한 뒤 다시 bin/tp mode agents --apply (폴더 권한)")
        return
    busy = _container_busy()
    if busy:
        print(f"\n{ME.OVERRIDE.name}를 썼어요. 컨테이너에서 실행 중인 작업이 있어 다시 시작하지 않았어요 ("
              + ", ".join(busy[:3]) + f"). 끝난 뒤: {again}\n그 뒤 다시 bin/tp mode agents --apply (폴더 권한)")
        return
    print("- 컨테이너 다시 만들기 (docker compose up -d)", flush=True)
    try:
        ME.dc(*files, "up", "-d", "--no-deps", "tp", quiet=False)
    except RuntimeError as e:  # the old override back, and the container with it
        write(before)
        p = ME.dc(*_compose_files(), "up", "-d", "--no-deps", "tp", check=False)
        raise SystemExit(f"\n실패: {e}\n{ME.OVERRIDE.name}를 전으로 되돌렸어요"
                         + ("" if p.returncode == 0 else f". 컨테이너를 다시 시작하세요: {again}")) from None
    _own_parents(agent, home, files)
    print("\n끝났어요. 에이전트 로그인은 컨테이너에서 따로 해요: 대시보드 설정 → 에이전트 → 활성 계정")
