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

import json
import os
import shutil
import sqlite3
import sys
import time
import urllib.error
import urllib.request
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

from . import config_runtime, migrate, runtime
from . import mode_agents as MA
from . import mode_env as ME
from . import secrets as tp_secrets
from . import setup as S
from .mode_agents import agents
from .mode_env import ADMINS_RE, UP_WAIT_S, WAIT_POLL_S, check, current, host_secrets, log_path, mounts, read_state as _state, state_path
from .storage import connection, db as storage_db, records

__all__ = [
    "ADMINS_RE",
    "UP_WAIT_S",
    "WAIT_POLL_S",
    "_state",
    "agents",
    "check",
    "current",
    "host_secrets",
    "log_path",
    "main",
    "mounts",
    "state_path",
    "switch",
]


def _wait(port: int, want: int, secs: float = UP_WAIT_S) -> None:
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


def _stop_services() -> None:
    if ME.MAC:
        migrate._launchd_stop()
    else:
        ME._sh(["systemctl", "--user", "disable", "--now", "ticket-pilot-tick.timer", "ticket-pilot-dashboard.service"],
               check=False)


def _install() -> None:
    ME._sh([str(runtime.ROOT / "launchd" / "install.sh")], quiet=False, cwd=runtime.ROOT)


def _services_installed() -> bool:
    return bool(S.installed())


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


def _plan_docker(j: dict[str, Any], admins: str | None) -> tuple[list[str], list[str], list[str]]:
    """(lines, problems, warnings) for host -> Docker; fills j with what the steps need."""
    s = config_runtime.settings()
    if not j.get("done"):
        j["mounts"] = ME.mounts()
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
        refused = MA._docker_home(j)
    if not j.get("legacy"):
        j["mounts"] = MA._host_mounts(j)
    roots = {os.path.abspath(os.path.expanduser(s.get(k) or "")) for k in ("worktree_root", "clone_root")}
    missing = [p for p in j["mounts"] if not os.path.exists(p) and p not in roots]
    j["admins"] = admins or j.get("admins") or ME.env_get("TP_ADMINS") or ME.github_login() or ""
    lines = ["같은 절대경로로 연결 (docker/compose.override.yaml):"] + [
        f"  {p}" + ("   (없어요: 건너뜀)" if p in missing else "") for p in j["mounts"]]
    if j["gitconfig"]:
        lines.append(f"  {j['gitconfig']}   (읽기 전용: 에이전트 커밋의 이름과 이메일)")
    lines += (["에이전트 설정: 이전 방식으로 이어서 해요 (~/.claude, ~/.codex 전체). 끝난 뒤 bin/tp mode agents --apply로 "
               "설정만 연결하고 로그인을 나눠요"] if j.get("legacy") else MA._agent_lines(j["agent"]))
    lines += [f"컨테이너 사용자: uid {os.getuid()}, gid {os.getgid()}, HOME {Path.home()}"
              + (f" ({ME.HOME_VOLUME} volume)" if j["home_volume"] else ""),
              f"관리자 (TP_ADMINS): {j['admins'] or '(없음)'}",
              f"주소: http://127.0.0.1:{j['port']} (모든 접속에 GitHub 로그인)",
              f"DB: {runtime.DB_PATH} → 백업 → tp-data volume, 이후 호스트 DB는 읽기 전용",
              "토큰: " + (", ".join(sorted(ME.host_secrets())) or "(없음)") + " → volume의 비밀값 파일",
              "서비스: " + ("launchd" if ME.MAC else "systemd") + (" 멈춤" if j["services"] else " (설치돼 있지 않아요)")]
    problems: list[str] = []
    if not ME.ADMINS_RE.fullmatch(j["admins"]):
        problems.append("관리자 GitHub 아이디가 없어요: --admins <아이디,아이디> (GitHub 연결이 있으면 그 계정이 기본값)")
    if "up" not in j.get("done", []):  # once the DB is in the volume, the host one is not the live one anymore
        problems += [
            f"실행 중: {b}"
            for b in migrate.wait_busy(storage_db.db(), timeout=ME.MAINTENANCE_WAIT_S, poll=ME.MAINTENANCE_POLL_S)
        ]
    if not j.get("legacy") and "files" not in j.get("done", []):
        problems += MA._overlap_problems(j["mounts"])
    problems += [f"Docker 환경: {c['title']}: {c['detail']} → {c['fix']}"
                 for c in ME.check(j["mounts"] + [src for src, _ in j["agent"]]) if not c["ok"]]
    warns = [f"{p}가 없어 연결하지 않아요" for p in missing] + MA._refused_warning(refused)
    return lines, problems, warns + ME.warnings(j["agent"], str(Path.home()))


def _steps_docker(j: dict[str, Any]) -> list[tuple[str, str, Any]]:
    uid, gid = os.getuid(), os.getgid()

    def files() -> None:
        s = config_runtime.settings()
        for k in ("worktree_root", "clone_root"):  # mounted, so they must exist (docker would make them root's)
            os.makedirs(os.path.expanduser(s[k]), exist_ok=True)
        paths = [p for p in j["mounts"] if os.path.exists(p)]
        agent = [(src, t) for src, t in j["agent"] if os.path.exists(src)]
        ME.OVERRIDE.write_text(ME.override_yaml(paths, uid, gid, str(Path.home()), j["gitconfig"], agent, j["home_volume"]))
        old = ME.ENV_FILE.read_text() if ME.ENV_FILE.exists() else ""
        ME.ENV_FILE.write_text(ME.env_text(old, {"TP_ADMINS": j["admins"], "TP_PORT": j["port"]}))
        print(f"  {ME.OVERRIDE}\n  {ME.ENV_FILE}")

    def db_in() -> None:
        name = os.path.basename(j["backup"])
        # as root: a tp-data volume from an earlier Docker install may belong to another uid; an older tp.db stays
        ME.dc("run", "--rm", "--no-deps", "-T", "--user", "0", "-v", ME.vol(os.path.dirname(j['backup']), "/import:ro"),
               "tp", "sh", "-c",
               f'set -e; cd {ME.DATA_IN}; mkdir -p backups; '
               f'if [ -f tp.db ]; then '
               f'python3 -c "import sqlite3; c=sqlite3.connect(\'tp.db\'); c.execute(\'PRAGMA wal_checkpoint(TRUNCATE)\'); c.close()" 2>/dev/null || true; '
               f'mv tp.db "backups/tp-before-mode-$(date +%s).db"; fi; '
               f'rm -f tp.db-journal tp.db-wal tp.db-shm; '
               f'cp "/import/{name}" tp.db; chown -R {uid}:{gid} {ME.DATA_IN}')

    def secrets() -> None:
        d = ME.host_secrets()
        if d:
            ME.dc("run", "--rm", "--no-deps", "-T", "tp", "python3", "-P", "-c", ME.SECRETS_IN,
                  input=json.dumps(d))
        print(f"  {len(d)}개")

    def up() -> None:
        ME.dc("up", "-d", quiet=False)
        _wait(j["port"], 401)

    def readonly() -> None:
        os.chmod(runtime.DB_PATH, 0o444)  # TP-8: from now on only the container writes a tp.db

    def own() -> None:
        if j["home_volume"]:  # otherwise (legacy) the home is the host's old whole folders: nothing to chown
            MA._own_parents(j["agent"], str(Path.home()))

    def stop() -> None:
        if j["services"]:
            _stop_services()
        con = storage_db.db()
        again = migrate.wait_busy(con, timeout=ME.MAINTENANCE_WAIT_S, poll=ME.MAINTENANCE_POLL_S)  # the last tick may have started one
        connection.close_db(con)  # nothing below writes the host DB
        if again:
            raise RuntimeError("그 사이에 시작된 작업이 있어요: " + ", ".join(again))

    return [("stop", "서비스 멈춤" + ("" if j["services"] else " (설치돼 있지 않아요)"), stop),
            ("backup", "DB 백업", lambda: (j.__setitem__("backup", _backup_db()), print(f"  {j['backup']}"))),
            ("files", "compose override, docker/.env", files),
            ("build", "이미지 빌드 (docker compose build)", lambda: ME.dc("build", quiet=False)),
            ("db", "DB를 tp-data volume으로", db_in),
            ("secrets", "토큰을 volume의 비밀값 파일로", secrets),
            ("up", "docker compose up -d (/api/state가 401로 답하기를 기다림)", up),
            ("agent_dirs", "에이전트 설정을 담는 컨테이너 폴더를 컨테이너 사용자 것으로", own),
            ("readonly", "호스트 DB를 읽기 전용으로", readonly)]


def _undo_docker(j: dict[str, Any]) -> list[str]:
    steps: list[str] = []
    if any(k in j["done"] for k in ("build", "db", "secrets", "up")):
        steps.append(f"cd {ME.DOCKER_DIR} && docker compose down   # volume은 남아요")
    if "readonly" in j["done"]:
        steps.append(f"chmod 644 {runtime.DB_PATH}")
    if "files" in j["done"]:
        steps.append(f"rm {ME.OVERRIDE}   # docker compose가 자동으로 읽어요")
    if "stop" in j["done"] and j.get("services"):
        steps.append(f"{runtime.ROOT}/launchd/install.sh   # 서비스 다시 켜기")
    return steps


def _plan_host(j: dict[str, Any]) -> tuple[list[str], list[str], list[str]]:
    if not j.get("done"):
        j["port"] = int(ME.env_get("TP_PORT") or 3032)
        j["services"] = j.get("services", True)
    lines = [f"DB: tp-data volume → {runtime.DB_PATH} (지금 호스트 DB는 백업)",
             "토큰: volume의 비밀값 파일 → " + tp_secrets.secret_store(),
             "compose: docker compose stop, down (volume은 남아요)",
             "서비스: " + (f"{runtime.ROOT}/launchd/install.sh ({'launchd' if ME.MAC else 'systemd'})" if j["services"]
                         else "설치하지 않아요 (Docker로 옮기기 전에도 없었어요)"),
             "주소: http://127.0.0.1:<dashboard_port> (127.0.0.1은 로그인 없이)"]
    problems = [f"Docker 환경: {c['title']}: {c['detail']} → {c['fix']}" for c in ME.check()
                if not c["ok"] and c["id"] in ("docker", "daemon", "compose")]
    if not problems and "stop" not in j.get("done", []):
        try:
            problems += [f"실행 중 (컨테이너): {b}" for b in MA._container_busy()]
        except RuntimeError as e:
            problems.append(f"컨테이너에서 실행 중인 작업을 확인하지 못했어요: {e}")
    return lines, problems, []


def _steps_host(j: dict[str, Any]) -> list[tuple[str, str, Any]]:
    uid, gid = os.getuid(), os.getgid()

    def backup() -> None:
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

    def db_out() -> None:
        out = runtime.DB_PATH.parent / "backups" / f"docker-{datetime.now(timezone.utc):%Y%m%dT%H%M%SZ}"
        out.mkdir(parents=True, exist_ok=True)
        ME.dc("run", "--rm", "--no-deps", "-T", "--user", "0", "-v", ME.vol(out, "/export"), "tp", "sh", "-c",
              f'set -e; python3 -c "import sqlite3; d = sqlite3.connect(\'/export/tp.db\'); '
              f'sqlite3.connect(\'{ME.DATA_IN}/tp.db\').backup(d); d.close()"; chown {uid}:{gid} /export/tp.db')
        tmp = runtime.DB_PATH.with_name("tp.db.from-docker")
        shutil.copyfile(out / "tp.db", tmp)
        os.chmod(tmp, 0o644)
        for x in ("-journal", "-wal", "-shm"):
            Path(f"{runtime.DB_PATH}{x}").unlink(missing_ok=True)
        os.replace(tmp, runtime.DB_PATH)
        print(f"  {runtime.DB_PATH} (volume의 사본: {out}/tp.db)")

    def secrets() -> None:
        p = ME.dc("run", "--rm", "--no-deps", "-T", "--user", "0", "tp", "python3", "-P", "-c", ME.SECRETS_OUT)
        d = json.loads(p.stdout.strip().splitlines()[-1] if p.stdout.strip() else "{}")
        n = 0
        for svc, accts in d.items():
            for acct, v in accts.items():
                tp_secrets.secret_set(svc, acct, v)
                n += 1
        print(f"  {n}개")

    return [("stop", "docker compose stop (돌던 tick이 끝나기를 기다림)", lambda: ME.dc("stop", quiet=False)),
            ("backup", "호스트 DB 백업", backup),
            ("db", "volume의 DB를 호스트로", db_out),
            ("secrets", "volume의 토큰을 " + tp_secrets.secret_store() + "로", secrets),
            ("down", "docker compose down (volume은 남아요)", lambda: ME.dc("down", quiet=False)),
            ("install", "서비스 다시 설치 (launchd/install.sh)",
             lambda: _install() if j["services"] else print("  건너뜀 (설치돼 있지 않았어요)"))]


def _undo_host(j: dict[str, Any]) -> list[str]:
    steps: list[str] = []
    if "db" in j["done"] and j.get("backup"):
        steps.append(f"cp {j['backup']} {runtime.DB_PATH} && rm -f {runtime.DB_PATH}-wal {runtime.DB_PATH}-shm && chmod 444 {runtime.DB_PATH}   # 호스트 DB를 전과 같이")
    if "install" in j["done"] and j.get("services"):
        steps.append("서비스 멈추기: " + ("launchctl bootout gui/$(id -u)/com.ticket-pilot.tick (dashboard도)" if ME.MAC
                                     else "systemctl --user disable --now ticket-pilot-tick.timer ticket-pilot-dashboard.service"))
    if "stop" in j["done"]:
        steps.append(f"cd {ME.DOCKER_DIR} && docker compose up -d")
    return steps


def switch(to: str, apply: bool = False, admins: str | None = None) -> None:
    if not apply:
        _switch(to, apply, admins)
        return
    MA._one_run(_switch, to, apply, admins)


def _switch(to: str, apply: bool, admins: str | None) -> None:
    sp = ME.state_path()
    prev = ME.read_state()
    if prev and not prev.get("finished") and prev.get("to") != to:
        raise SystemExit(f"{'Docker' if prev['to'] == 'docker' else '호스트'}로 바꾸던 중이에요 ({sp}). 먼저 끝내세요: "
                         f"bin/tp mode {prev['to']} --apply   (그만두려면 그 실행이 알려준 대로 되돌린 뒤 {sp}을 지우세요)")
    resumed = bool(prev) and not prev.get("finished") and prev.get("to") == to
    if not resumed and (ME.current() == "docker") == (to == "docker"):
        print(f"이미 {'Docker' if to == 'docker' else '호스트'}에서 돌고 있어요. 바꿀 것이 없어요.")
        return
    j: dict[str, Any] = prev if resumed else {"to": to, "done": [], "started": records.now(),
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

    def save() -> None:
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
            ME.dc("stop", check=False)  # a container that came up would write the volume's copy while the host one is live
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


def main(what: str, apply: bool = False, admins: str | None = None) -> None:
    if runtime.docker():
        raise SystemExit(f"{runtime.DOCKER_OFF}: 호스트의 checkout에서 실행하세요 (bin/tp mode {what})")
    if what == "agents":
        agents(apply)
        return
    if what == "check":
        print(f"지금 방식: {({'docker': 'Docker', 'macos': 'macOS 직접', 'linux': 'Linux 직접'})[ME.current()]}")
        items = ME.check(ME.mounts() if ME.current() != "docker" else [])
        for c in items:
            print(f"{'통과' if c['ok'] else '실패'}  {c['title']}: {c['detail']}" + (f"\n      → {c['fix']}" if c["fix"] else ""))
        raise SystemExit(0 if all(c["ok"] for c in items) else 1)
    switch(what, apply, admins)
