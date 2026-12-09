"""TP-165 tp mode: the Docker environment check and the host <-> Docker switch. docker is a fake (FakeDocker keeps the
"volume": its tp.db and secrets); launchd / systemd, the 401 wait and the tick lock are mocks; the host secrets use the
file store. Run: python3 -m unittest discover tests"""
import contextlib
import fcntl
import io
import json
import os
import re
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

import _fast_db
from ticket_pilot import mode as M, mode_agents as MA, mode_env as ME, server as S
from ticket_pilot.integrations import github
from ticket_pilot import runtime
from ticket_pilot import secrets
from ticket_pilot.storage import config_io
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import connection

TOKEN = "ghp_SECRETvalue123"


def done(cmd, out=""):
    return subprocess.CompletedProcess(cmd, 0, out, "")


def _close_test_connection():
    con = connection._main_connections.get(os.getpid())
    if con is not None:
        connection.close_db(con)


class FakeDocker:
    """`docker compose ...` as tp mode calls it, against a folder that stands in for the tp-data volume."""

    def __init__(self, vol: Path):
        self.vol, self.calls, self.secrets, self.running, self.busy, self.fail = vol, [], {}, False, [], set()

    def __call__(self, cmd, check=True, quiet=True, input=None, timeout=0, cwd=None):
        self.calls.append((cmd, input))
        sub = cmd[2] if cmd[:2] == ["docker", "compose"] else None
        if sub in self.fail:
            self.fail.discard(sub)
            raise RuntimeError(f"docker compose {sub} 실패 (fake)")
        if sub == "ps":
            return done(cmd, "abc\n" if self.running else "")
        if sub == "exec":
            return done(cmd, "\n".join(self.busy))
        if sub in ("up", "stop", "down"):
            self.running = sub == "up"
        if sub == "run":
            script = cmd[-1]
            if "--mount" in cmd:  # the real CLI: unknown flag (compose run only takes -v)
                raise RuntimeError("docker compose run 실패 (1): unknown flag: --mount")
            mnt = next((cmd[i + 1] for i, x in enumerate(cmd) if x == "-v"), "")
            src = mnt.split(":")[0]
            if "/import" in mnt:  # the DB into the volume
                name = re.search(r'/import/([^"]+)"', script).group(1)
                (self.vol / "tp.db").write_bytes(Path(src, name).read_bytes())
            elif "/export" in mnt:  # the volume's DB out
                (Path(src) / "tp.db").write_bytes((self.vol / "tp.db").read_bytes())
            elif script == ME.SECRETS_IN:
                self.secrets = json.loads(input)
                return done(cmd, "ok\n")
            elif script == ME.SECRETS_OUT:
                return done(cmd, json.dumps(self.secrets) + "\n")
        return done(cmd)

    def subs(self):
        return [c[2] for c, _ in self.calls if c[:2] == ["docker", "compose"]]


class ModeTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        t = self.t = Path(os.path.realpath(tmp.name))
        self.home, self.dock, vol = t / "home", t / "docker", t / "vol"
        for d in (self.home / ".claude", self.dock, vol, t / "app" / "data", t / "repoA"):
            d.mkdir(parents=True)
        self.db = _fast_db.seed_empty_db(t / "app" / "data" / "tp.db")
        self.docker = FakeDocker(vol)
        self.addCleanup(mock.patch.stopall)
        for p in (mock.patch.object(runtime, "DB_PATH", self.db), mock.patch.object(connection, "_main_connections", {}),
                  mock.patch.dict(os.environ, {"HOME": str(self.home), "TP_MODE": "", "TP_LOG_DIR": str(t / "logs")}),
                  mock.patch.object(secrets, "KEYCHAIN", False),
                  mock.patch.object(secrets, "SECRETS_FILE", self.home / ".config" / "ticket-pilot" / "secrets.json"),
                  mock.patch.object(ME, "DOCKER_DIR", self.dock), mock.patch.object(ME, "OVERRIDE", self.dock / "compose.override.yaml"),
                  mock.patch.object(ME, "ENV_FILE", self.dock / ".env"), mock.patch.object(ME, "MAC", False),
                  mock.patch.object(ME, "_sh", self.docker), mock.patch.object(M, "_wait"),
                  mock.patch.object(ME, "github_login", return_value="octo"),
                  mock.patch.object(M, "_services_installed", return_value=True),
                  mock.patch.object(M.migrate, "tick_lock", return_value=None)):
            p.start()
        self.stop = mock.patch.object(M, "_stop_services").start()
        self.install = mock.patch.object(M, "_install").start()
        self.check = mock.patch.object(ME, "check", return_value=[{"id": "docker", "title": "docker", "ok": True}]).start()
        self.addCleanup(_close_test_connection)  # runs first
        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)
        con = storage_db.db()
        config_io.write_config(con, {"settings": {"worktree_root": str(t / "wts"), "clone_root": "~/repos", "dashboard_port": 4100},
                                "project_map": {"repos": {"a": {"path": str(t / "repoA"), "github": "o/a"},
                                                          "sub": {"path": str(t / "repoA" / "x"), "github": "o/b"}},
                                                "projects": []}})
        storage_db.load_map(con)
        con.commit()
        secrets.secret_set(github.GITHUB_KEYCHAIN, "github", TOKEN)

    def run_mode(self, *a, **kw) -> str:
        with contextlib.redirect_stdout(io.StringIO()) as out:
            try:
                M.switch(*a, **kw)
            except SystemExit as e:
                raise SystemExit(out.getvalue() + str(e.code)) from None
        return out.getvalue()

    def to_docker(self) -> str:
        return self.run_mode("docker", apply=True)

    def test_preview_changes_nothing(self):
        out = self.run_mode("docker")
        self.assertIn("미리보기", out)
        self.assertIn(str(self.t / "repoA"), out)
        self.assertIn("관리자 (TP_ADMINS): octo", out)
        self.assertNotIn(TOKEN, out)
        self.assertFalse(M.state_path().exists())
        self.assertEqual(list(self.dock.iterdir()), [])
        self.assertEqual(self.docker.subs(), [])
        self.stop.assert_not_called()
        self.assertTrue(os.access(self.db, os.W_OK))
        self.assertEqual(M.current(), "linux")

    def test_running_agent_or_failed_check_refuses(self):
        with mock.patch.object(M.migrate, "busy", return_value=["티켓 에이전트 T-1 (/w)"]):
            with self.assertRaises(SystemExit) as e:
                self.run_mode("docker", apply=True)
        self.assertIn("실행 중: 티켓 에이전트 T-1", str(e.exception))
        self.check.return_value = [{"id": "daemon", "title": "Docker 실행 중", "ok": False, "detail": "꺼짐", "fix": "켜세요"}]
        with self.assertRaises(SystemExit) as e:
            self.run_mode("docker", apply=True)
        self.assertIn("Docker 실행 중: 꺼짐 → 켜세요", str(e.exception))
        self.assertFalse(M.state_path().exists())
        self.assertEqual(self.docker.subs(), [])
        self.stop.assert_not_called()

    def test_no_admins_refuses(self):
        with mock.patch.object(ME, "github_login", return_value=None), self.assertRaises(SystemExit) as e:
            self.run_mode("docker", apply=True)
        self.assertIn("--admins", str(e.exception))
        with self.assertRaises(SystemExit):
            self.run_mode("docker", admins="bad name;rm")

    def agent_files(self):
        """The host's agent folders: settings to mount, logins and state to leave out."""
        h = self.home
        files = {".claude/CLAUDE.md": "# me", ".claude/.credentials.json": TOKEN, ".claude/projects/p/s.jsonl": "x",
                 ".claude/agents/a.md": "a", ".claude/skills/s/SKILL.md": "s",
                 ".claude/settings.json": json.dumps({"hooks": {"Stop": [{"hooks": [{"command": "say done"}]}]}}),
                 ".codex/config.toml": f'model = "o3"\n[mcp_servers.x]\nurl = "http://localhost:9/{TOKEN}"\n',
                 ".codex/AGENTS.md": "# a", ".codex/auth.json": TOKEN, ".codex/sessions/1.jsonl": "x",
                 ".gemini/settings.json": json.dumps({"mcpServers": {"m": {"command": f"{h}/bin/m"}}}),
                 ".gemini/config/mcp_config.json": "{}", ".gemini/oauth_creds.json": TOKEN,
                 ".gemini/antigravity-cli/state.db": "x", ".gemini/antigravity-cli/skills/s/SKILL.md": "s"}
        for rel, text in files.items():
            (h / rel).parent.mkdir(parents=True, exist_ok=True)
            (h / rel).write_text(text)

    def assert_settings_only(self, y, home):
        """The override mounts the settings read-only under the container's home, never a login or state."""
        for rel in (".claude/CLAUDE.md", ".claude/settings.json", ".claude/agents", ".claude/skills", ".codex/config.toml",
                    ".codex/AGENTS.md", ".gemini/settings.json", ".gemini/config/mcp_config.json",
                    ".gemini/antigravity-cli/skills"):
            self.assertIn(f'source: "{self.home / rel}"\n        target: "{home}/{rel}"\n        read_only: true', y, rel)
        for bad in ("credentials", "auth.json", "oauth_creds", "projects", "sessions", "state.db",
                    f'"{self.home / ".claude"}"', f'"{self.home / ".codex"}"', f'"{self.home / ".gemini"}"'):
            self.assertNotIn(bad, y)

    def test_to_docker_mounts_tokens_and_readonly_db(self):
        self.agent_files()
        out = self.to_docker()
        self.assertEqual(self.docker.subs(), ["build", "run", "run", "up", "exec"])
        self.stop.assert_called_once()
        # the override: every folder at the same path (repoA/x is under repoA), host uid / gid / home
        y = ME.OVERRIDE.read_text()
        for p in (self.t / "repoA", self.t / "wts", self.home / "repos"):
            self.assertIn(f'source: "{p}"\n        target: "{p}"', y, p)
        self.assertNotIn("repoA/x", y)
        # TOOTHPASTE-141: HOME on its own volume (the container's logins), the agents' settings only, read-only
        self.assertIn(f'type: volume\n        source: tp-host-home\n        target: "{self.home}"', y)
        self.assertIn("volumes:\n  tp-host-home:\n# tp-sha256: ", y)
        self.assertTrue(ME.unedited(y))
        self.assert_settings_only(y, self.home)
        self.assertNotIn(".agents", y)  # missing on the host: not mounted
        # the folders holding them belong to the container user again (root made them for the mounts), one by one
        cmd = [c for c, _ in self.docker.calls if c[2:3] == ["exec"]][-1]
        self.assertEqual(cmd[3:7], ["-T", "--user", "0", "tp"])
        self.assertNotIn("-R", cmd[9])
        dirs, stale = cmd[11:cmd.index("--")], cmd[cmd.index("--") + 1:]
        self.assertEqual(dirs, [str(self.home / d) for d in ("", ".claude", ".codex", ".gemini", ".gemini/config",
                                                            ".gemini/antigravity-cli")])
        # mount points no longer mounted: emptied root leftovers go; what is mounted now is not touched
        self.assertIn(str(self.home / ".claude/commands"), stale)
        self.assertIn(str(self.home / ".agents/skills"), stale)
        self.assertNotIn(str(self.home / ".claude/CLAUDE.md"), stale)
        self.assertIn("-user root -empty -delete", cmd[9])
        self.assertIn("에이전트 로그인: 호스트와 따로예요", out)
        self.assertIn("훅 명령 1개", out)
        self.assertIn("~/.codex/config.toml에 localhost나 호스트 경로를 쓰는 값 1개 (url)", out)
        self.assertIn("~/.gemini/settings.json에 localhost나 호스트 경로를 쓰는 값 1개 (mcpServers.m.command)", out)
        self.assertIn(f'TP_UID: "{os.getuid()}"', y)
        self.assertIn(f'HOME: "{self.home}"', y)
        self.assertTrue((self.home / "repos").is_dir())  # clone_root made before mounting
        self.assertEqual(ME.ENV_FILE.read_text(), "TP_ADMINS=octo\nTP_PORT=4100\n")
        # the DB went into the volume; the host one is read-only now
        self.assertEqual(sqlite3.connect(self.docker.vol / "tp.db").execute(
            "SELECT path FROM repos WHERE name='a'").fetchone()[0], str(self.t / "repoA"))
        self.assertFalse(os.stat(self.db).st_mode & 0o222)
        # the token: over stdin only, never in argv, output, the state file or the log
        self.assertEqual(self.docker.secrets, {github.GITHUB_KEYCHAIN: {"github": TOKEN}})
        self.assertFalse(any(TOKEN in " ".join(c) for c, _ in self.docker.calls))
        self.assertNotIn(TOKEN, out)
        self.assertNotIn(TOKEN, M.state_path().read_text())
        self.assertIn("http://127.0.0.1:4100", out)
        self.assertEqual(M.current(), "docker")
        self.assertIn("이미 Docker", self.run_mode("docker", apply=True))

    def test_failure_then_resume(self):
        self.docker.fail.add("up")
        with self.assertRaises(SystemExit) as e:
            self.to_docker()
        msg = str(e.exception)
        self.assertIn("끝난 단계: stop, backup, files, build, db, secrets", msg)
        self.assertIn("bin/tp mode docker --apply", msg)
        self.assertIn("docker compose down", msg)
        self.assertIn("launchd/install.sh", msg)  # the services were stopped: how to start them again
        self.assertTrue(os.access(self.db, os.W_OK))  # not read-only before the container runs
        # the other direction is refused while this one is unfinished
        with self.assertRaises(SystemExit) as e2:
            self.run_mode("host", apply=True)
        self.assertIn("먼저 끝내세요", str(e2.exception))
        out = self.to_docker()
        self.assertIn("이어서 실행", out)
        self.assertIn("이미지 빌드 (docker compose build): 이미 끝남", out)
        # the failed up is followed by a stop: a container that came up must not write the volume's copy
        self.assertEqual(self.docker.subs(), ["build", "run", "run", "up", "stop", "up", "exec"])
        self.assertEqual(M.current(), "docker")

    def test_second_run_refused_while_one_runs(self):
        lock = M.state_path().with_name("mode.lock")
        lock.parent.mkdir(parents=True, exist_ok=True)
        with open(lock, "w") as f:
            fcntl.flock(f, fcntl.LOCK_EX)
            with self.assertRaises(SystemExit) as e:
                self.to_docker()
        self.assertIn("다른 tp mode가 실행 중", str(e.exception))
        self.assertEqual(self.docker.subs(), [])

    def test_back_to_host(self):
        self.to_docker()
        # the container worked on: a new row in its DB, a new Asana token in its secrets file
        vdb = sqlite3.connect(self.docker.vol / "tp.db")
        vdb.execute("INSERT INTO events(ts,kind,message) VALUES('t','x','from docker')")
        vdb.commit()
        vdb.close()
        self.docker.secrets["ticket-pilot-asana"] = {"asana": "1/asana-tok"}
        self.docker.busy = ["티켓 에이전트 T-9"]
        with self.assertRaises(SystemExit) as e:
            self.run_mode("host", apply=True)
        self.assertIn("실행 중 (컨테이너): 티켓 에이전트 T-9", str(e.exception))
        self.docker.busy = []
        self.docker.calls.clear()
        out = self.run_mode("host", apply=True)
        self.assertEqual(self.docker.subs(), ["ps", "exec", "stop", "run", "run", "down"])
        self.install.assert_called_once()
        self.assertTrue(os.access(self.db, os.W_OK))
        con = sqlite3.connect(self.db)
        self.assertEqual(con.execute("SELECT COUNT(*) FROM events WHERE message='from docker'").fetchone()[0], 1)
        con.close()
        self.assertEqual(secrets.secret_get("ticket-pilot-asana", "asana"), "1/asana-tok")
        self.assertNotIn("asana-tok", out)
        self.assertEqual(M.current(), "linux")
        self.assertTrue(list((self.db.parent / "backups").glob("tp-*-host.db")))

    def test_update_and_setup_refused_after_switch(self):
        self.to_docker()  # deploy.yml -> tp update -> install.sh would start a second, host tick
        from ticket_pilot import cli
        ran = mock.Mock()
        with mock.patch.dict(os.environ, {"TP_MODE": ""}), self.assertRaises(SystemExit) as e:
            cli._not_docker(ran)(None)
        self.assertIn("docker compose up -d --build", str(e.exception))
        ran.assert_not_called()

    def run_agents(self, apply=False) -> str:
        with contextlib.redirect_stdout(io.StringIO()) as out:
            try:
                M.main("agents", apply)
            except SystemExit as e:
                raise SystemExit(out.getvalue() + str(e.code)) from None
        return out.getvalue()

    def test_agents_for_a_compose_install(self):
        """No tp mode docker: the override holds only the settings, under the image's /home/node."""
        self.agent_files()
        out = self.run_agents()
        self.assertIn("미리보기", out)
        self.assertIn(f"{self.home / '.claude/CLAUDE.md'} → /home/node/.claude/CLAUDE.md", out)
        self.assertNotIn(TOKEN, out)
        self.assertFalse(ME.OVERRIDE.exists())
        self.assertEqual(self.docker.subs(), [])
        # --apply with no container yet: only the file
        out = self.run_agents(apply=True)
        y = ME.OVERRIDE.read_text()
        self.assertTrue(y.startswith(ME.AGENTS_HEAD))
        self.assertNotIn("HOME", y.split("services:")[1])  # the image's user and home stay
        self.assertNotIn("build", y)
        self.assert_settings_only(y, "/home/node")
        self.assertIn("컨테이너를 시작하면 연결돼요", out)
        self.assertEqual(self.docker.subs(), ["ps"])
        # a running container with an agent: written, not recreated
        self.docker.running, self.docker.busy = True, ["티켓 에이전트 T-1"]
        self.assertIn("다시 시작하지 않았어요 (티켓 에이전트 T-1)", self.run_agents(apply=True))
        self.assertNotIn("up", self.docker.subs())
        # idle: recreated, then the folders are the user's again; the update manager's files when it runs the install
        self.docker.busy, self.docker.calls = [], []
        (self.dock / ".update").mkdir()
        self.run_agents(apply=True)
        up = next(c for c, _ in self.docker.calls if "up" in c)
        self.assertEqual(up[2:], ["-f", "compose.yaml", "-f", "compose.override.yaml", "-f", "compose.update.yaml",
                                  "up", "-d", "--no-deps", "tp"])
        own = self.docker.calls[-1][0]
        self.assertIn("compose.update.yaml", own)
        self.assertEqual(own[own.index(MA._OWN_SH) + 2:own.index("--")],
                         ["/home/node", "/home/node/.claude", "/home/node/.codex", "/home/node/.gemini",
                          "/home/node/.gemini/config", "/home/node/.gemini/antigravity-cli"])
        self.assertEqual(M.current(), "linux")  # still a compose install, no mode state

    def test_agents_leaves_a_hand_written_override(self):
        self.agent_files()
        ME.OVERRIDE.write_text("services:\n  tp:\n    volumes:\n      - /x:/x\n")
        with self.assertRaises(SystemExit) as e:
            self.run_agents(apply=True)
        self.assertIn("직접 만들거나 고친 것 같아", str(e.exception))
        self.assertIn('target: "/home/node/.claude/CLAUDE.md"', str(e.exception))
        self.assertEqual(ME.OVERRIDE.read_text(), "services:\n  tp:\n    volumes:\n      - /x:/x\n")

    def test_agents_after_an_older_switch(self):
        """A tp mode docker from before TOOTHPASTE-141 mounted the whole ~/.claude, ~/.codex (the host's logins)."""
        self.to_docker()
        j = json.loads(M.state_path().read_text())
        j["mounts"] += [str(self.home / ".claude"), str(self.home / ".codex")]
        for k in ("agent", "home_volume"):
            j.pop(k)
        M.state_path().write_text(json.dumps(j))
        self.agent_files()
        self.docker.calls = []
        self.run_agents(apply=True)
        y = ME.OVERRIDE.read_text()
        self.assertIn(f'TP_HOME: "{self.home}"', y)
        self.assertIn(f'source: "{self.t / "repoA"}"', y)
        self.assertIn("tp-host-home", y)
        self.assert_settings_only(y, self.home)
        self.assertEqual(self.docker.subs(), ["ps", "ps", "exec", "up", "exec"])
        self.assertNotIn(str(self.home / ".claude"), json.loads(M.state_path().read_text())["mounts"])
        self.assertEqual(M.current(), "docker")

    def test_agents_failed_recreate_restores_the_override(self):
        self.agent_files()
        self.run_agents(apply=True)
        first = ME.OVERRIDE.read_text()
        (self.home / ".codex" / "prompts").mkdir()
        self.docker.running, self.docker.calls = True, []
        self.docker.fail.add("up")
        with self.assertRaises(SystemExit) as e:
            self.run_agents(apply=True)
        self.assertIn("전으로 되돌렸어요", str(e.exception))
        self.assertEqual(ME.OVERRIDE.read_text(), first)
        self.assertEqual(self.docker.subs()[-2:], ["up", "up"])  # the container again, with the old override

    def test_agents_refuses_the_leftover_of_tp_mode_docker(self):
        ME.OVERRIDE.write_text("# Written by `tp mode docker` (TP-165), gitignored.\nservices: {}\n")
        with self.assertRaises(SystemExit) as e:
            self.run_agents(apply=True)
        self.assertIn("tp mode docker가 쓴 것", str(e.exception))

    def test_resume_of_a_switch_started_before_agent_settings(self):
        """Its override (whole ~/.claude, ~/.codex) is written: finish it as it was, never chown those host folders."""
        self.agent_files()
        (self.home / ".codex").mkdir(exist_ok=True)
        self.docker.fail.add("up")
        with self.assertRaises(SystemExit):
            self.to_docker()
        j = json.loads(M.state_path().read_text())
        j["mounts"] += [str(self.home / ".claude"), str(self.home / ".codex")]
        for k in ("agent", "home_volume"):
            j.pop(k)
        M.state_path().write_text(json.dumps(j))
        out = self.to_docker()
        self.assertIn("이전 방식으로 이어서 해요", out)
        self.assertNotIn("로그인도 호스트와 같이", out)
        self.assertNotIn("exec", self.docker.subs())
        j = json.loads(M.state_path().read_text())
        self.assertIn(str(self.home / ".claude"), j["mounts"])
        # tp mode agents afterwards: settings only, the container's own home
        self.run_agents(apply=True)
        y = ME.OVERRIDE.read_text()
        self.assertIn("tp-host-home", y)
        self.assert_settings_only(y, self.home)
        self.assertNotIn("legacy", json.loads(M.state_path().read_text()))

    def set_repo(self, path):
        con = storage_db.db()
        config_io.write_config(con, {"settings": {"worktree_root": str(self.t / "wts"), "dashboard_port": 4100},
                                "project_map": {"repos": {"a": {"path": str(path), "github": "o/a"}}, "projects": []}})
        storage_db.load_map(con)
        con.commit()
        config_io.config_cache_clear()

    def test_registered_folder_with_the_logins_refuses(self):
        """A registered folder holding the home or an agent folder, or inside one, would bring the host's logins in:
        the switch and tp mode agents name it and change nothing."""
        self.agent_files()
        for path in (self.t, self.home / ".codex" / "work"):
            self.set_repo(path)
            with self.assertRaises(SystemExit) as e:
                self.run_mode("docker", apply=True)
            self.assertIn(f"등록된 경로 {path}가 홈", str(e.exception))
            self.assertFalse(ME.OVERRIDE.exists())
            self.assertEqual(self.docker.subs(), [])
        # after a switch: tp mode agents --apply refuses the same way, the override stays
        self.set_repo(self.t / "repoA")
        self.to_docker()
        first = ME.OVERRIDE.read_text()
        self.set_repo(self.t)
        j = json.loads(M.state_path().read_text())
        j["mounts"] = [str(self.t)]
        M.state_path().write_text(json.dumps(j))
        with self.assertRaises(SystemExit) as e:
            self.run_agents(apply=True)
        self.assertIn(f"등록된 경로 {self.t}가 홈", str(e.exception))
        self.assertEqual(ME.OVERRIDE.read_text(), first)

    def test_links_to_logins_are_not_mounted(self):
        """The mount source is the link's real path: a login file, another place in an agent folder, or a folder
        holding one is left out and named; a link to the user's own dotfiles is fine."""
        self.agent_files()
        h = self.home
        (h / ".claude" / "CLAUDE.md").unlink()
        (h / ".claude" / "CLAUDE.md").symlink_to(h / ".codex" / "auth.json")
        (h / ".codex" / "AGENTS.md").unlink()
        (h / ".codex" / "AGENTS.md").symlink_to(h / ".claude" / "projects" / "p" / "s.jsonl")
        (h / ".gemini" / "GEMINI.md").symlink_to(h / "dot" / "auth.json")
        (h / "dot").mkdir()
        (h / "dot" / "auth.json").write_text(TOKEN)
        (h / ".agents").mkdir()
        (h / ".agents" / "skills").symlink_to(h)
        # a folder with a login file anywhere in it: docker would show that file too
        (h / ".gemini" / "skills").symlink_to(h / "dot")
        (h / "dot2" / "deep" / "x").mkdir(parents=True)
        (h / "dot2" / "deep" / "x" / ".credentials.json").write_text(TOKEN)
        (h / ".gemini" / "config" / "skills").symlink_to(h / "dot2")
        (h / ".claude" / "commands").symlink_to(h / "clean")  # the user's own dotfiles, no login: fine
        (h / "clean" / "review").mkdir(parents=True)
        (h / "clean" / "review" / "SKILL.md").write_text("x")
        (h / ".codex" / "skills").symlink_to(h / ".claude" / "skills")  # another allowed entry: fine
        out = self.run_agents()
        self.assertIn("연결하지 않은 항목 6개", out)
        for a in (".claude/CLAUDE.md", ".codex/AGENTS.md", ".gemini/GEMINI.md", ".agents/skills"):
            self.assertIn(f"{h / a} → ", out)
        self.assertIn(f"{h / '.gemini/skills'} → {h / 'dot'} (로그인 파일 auth.json)", out)
        self.assertIn("(로그인 파일 deep/x/.credentials.json)", out)
        self.assertIn(f"{h / 'clean'} → /home/node/.claude/commands", out)
        self.assertIn(f"{h / '.claude/skills'} → /home/node/.codex/skills", out)
        self.run_agents(apply=True)
        y = ME.OVERRIDE.read_text()
        for bad in ("auth.json", "projects", f'source: "{h}"\n', "CLAUDE.md", "GEMINI.md", ".agents", f'"{h / "dot"}"',
                    f'"{h / "dot2"}"', ".gemini/skills", ".gemini/config/skills"):
            self.assertNotIn(bad, y)
        self.assertIn(f'source: "{h / "clean"}"', y)
        # the same through tp mode docker
        ME.OVERRIDE.unlink()
        out = self.run_mode("docker")
        self.assertIn("연결하지 않은 항목 6개", out)

    def test_folder_too_big_or_unreadable_is_not_mounted(self):
        self.agent_files()
        h = self.home
        (h / ".codex" / "prompts").mkdir()
        for i in range(4):
            (h / ".codex" / "prompts" / f"p{i}.md").write_text("x")
        with mock.patch.object(ME, "DIR_SCAN_MAX", 3):
            self.assertIn("다 확인하지 못함", self.run_agents())
        self.assertNotIn("다 확인하지 못함", self.run_agents())
        if os.getuid() != 0:  # root reads everything
            (h / ".codex" / "prompts" / "locked").mkdir(mode=0)
            try:
                out = self.run_agents()
            finally:
                (h / ".codex" / "prompts" / "locked").chmod(0o755)
            self.assertIn("읽지 못한 폴더", out)

    def test_agents_keeps_an_edited_override_of_a_switch(self):
        """The override tp mode docker wrote and the user changed (a port, an env value): never replaced."""
        self.agent_files()
        self.to_docker()
        edited = ME.OVERRIDE.read_text().replace("    environment:\n", "    environment:\n      FOO: \"1\"\n")
        ME.OVERRIDE.write_text(edited)
        (self.home / ".codex" / "prompts").mkdir()
        self.docker.calls = []
        for running in (False, True):
            self.docker.running = running
            with self.assertRaises(SystemExit) as e:
                self.run_agents(apply=True)
            self.assertIn("고친 것 같아 바꾸지 않았어요", str(e.exception))
            self.assertIn(f'target: "{self.home}/.codex/prompts"', str(e.exception))
            self.assertEqual(ME.OVERRIDE.read_text(), edited)
        self.assertEqual(self.docker.subs(), [])
        # the manual step names the compose files of the install: the update manager's compose.update.yaml too
        (ME.DOCKER_DIR / ".update").mkdir()
        with self.assertRaises(SystemExit) as e:
            self.run_agents(apply=True)
        self.assertIn("docker compose -f compose.yaml -f compose.override.yaml -f compose.update.yaml up -d --no-deps tp",
                      str(e.exception))
        (ME.DOCKER_DIR / ".update").rmdir()
        # an override from before the signature (unedited): recognized from the state and rewritten
        st = json.loads(M.state_path().read_text())
        ME.OVERRIDE.write_text(ME.override_yaml(st["mounts"], os.getuid(), os.getgid(), str(self.home), None,
                                              [tuple(m) for m in st["agent"]], True).rsplit(ME.SIG, 1)[0])
        self.docker.running = False
        self.run_agents(apply=True)
        self.assertIn(f'target: "{self.home}/.codex/prompts"', ME.OVERRIDE.read_text())

    def test_unsigned_override_with_a_folder_made_after_the_switch(self):
        """An override from before the signature left out a registered folder missing at the switch: recognized while
        the folder is still missing. Once it exists the gap may as well be a block the user deleted: kept, with the
        manual step. A real edit of that file is always kept."""
        self.agent_files()
        self.set_repo(self.t / "later")
        self.to_docker()
        st = json.loads(M.state_path().read_text())
        self.assertIn(str(self.t / "later"), st["mounts"])
        unsigned = ME.OVERRIDE.read_text().rsplit(ME.SIG, 1)[0]
        self.assertNotIn(str(self.t / "later"), unsigned)
        edited = unsigned.replace("    environment:\n", "    environment:\n      FOO: \"1\"\n")
        ME.OVERRIDE.write_text(edited)
        with self.assertRaises(SystemExit) as e:
            self.run_agents(apply=True)
        self.assertIn("고친 것 같아", str(e.exception))
        self.assertEqual(ME.OVERRIDE.read_text(), edited)
        ME.OVERRIDE.write_text(unsigned)
        self.run_agents(apply=True)
        y = ME.OVERRIDE.read_text()
        self.assertTrue(ME.unedited(y))
        self.assertNotIn(str(self.t / "later"), y)
        # the folder exists now: an unsigned file without it is unclear (missing then, or deleted by the user)
        (self.t / "later").mkdir()
        ME.OVERRIDE.write_text(unsigned)
        self.docker.calls = []
        with self.assertRaises(SystemExit) as e:
            self.run_agents(apply=True)
        self.assertIn("알 수 없어요", str(e.exception))
        self.assertIn(str(self.t / "later"), str(e.exception))
        self.assertEqual(ME.OVERRIDE.read_text(), unsigned)
        self.assertEqual(self.docker.subs(), [])

    def test_unsigned_override_with_a_deleted_mount_is_kept(self):
        """An override from before the signature where the user deleted a mount block of a folder that exists: never
        rewritten (that would mount the folder again)."""
        self.agent_files()
        self.to_docker()
        unsigned = ME.OVERRIDE.read_text().rsplit(ME.SIG, 1)[0]
        repo = str(self.t / "repoA")
        block = f'      - type: bind\n        source: "{repo}"\n        target: "{repo}"\n'
        self.assertIn(block, unsigned)
        removed = unsigned.replace(block, "")
        ME.OVERRIDE.write_text(removed)
        self.docker.calls = []
        for running in (False, True):
            self.docker.running = running
            with self.assertRaises(SystemExit) as e:
                self.run_agents(apply=True)
            self.assertIn("알 수 없어요", str(e.exception))
            self.assertIn(repo, str(e.exception))
            self.assertEqual(ME.OVERRIDE.read_text(), removed)
        self.assertEqual(self.docker.subs(), [])

    def test_agents_keeps_an_edited_override_of_a_compose_install(self):
        self.agent_files()
        self.run_agents(apply=True)
        edited = ME.OVERRIDE.read_text().replace("services:\n  tp:\n", "services:\n  tp:\n    ports: [\"9:9\"]\n")
        ME.OVERRIDE.write_text(edited)
        with self.assertRaises(SystemExit) as e:
            self.run_agents(apply=True)
        self.assertIn("직접 만들거나 고친 것 같아", str(e.exception))
        self.assertEqual(ME.OVERRIDE.read_text(), edited)

    def test_back_to_host_skips_services_that_were_not_there(self):
        with mock.patch.object(M, "_services_installed", return_value=False):
            self.to_docker()
        self.stop.assert_not_called()
        self.run_mode("host", apply=True)
        self.install.assert_not_called()

    def test_to_docker_waits_for_transient_maintenance_and_times_out(self):
        lock_path = self.db.parent / "maintenance.lock"
        with mock.patch.object(runtime, "DATA", self.db.parent):
            with mock.patch.object(ME, "MAINTENANCE_WAIT_S", 0.08), mock.patch.object(ME, "MAINTENANCE_POLL_S", 0.02):
                with lock_path.open("w") as held:
                    fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
                    with self.assertRaises(SystemExit) as e:
                        self.run_mode("docker", apply=True)
                self.assertIn("실행 중: 백그라운드 유지보수", str(e.exception))

            with mock.patch.object(ME, "MAINTENANCE_WAIT_S", 2.0), mock.patch.object(ME, "MAINTENANCE_POLL_S", 0.02):
                lock = lock_path.open("w")
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                release = threading.Timer(0.1, lock.close)
                release.start()
                try:
                    self.to_docker()
                finally:
                    release.cancel()
                    lock.close()
                self.assertEqual(M.current(), "docker")

    def test_container_busy_passes_wait_args_and_handles_timeout(self):
        self.to_docker()
        self.docker.running = True
        self.docker.busy = []
        self.docker.calls.clear()
        self.assertEqual(MA._container_busy(), [])
        self.assertEqual(
            self.docker.calls[-1][0],
            ["docker", "compose", "exec", "-T", "tp", "python3", "-P", "-c", ME.BUSY_PY,
             str(ME.MAINTENANCE_WAIT_S), str(ME.MAINTENANCE_POLL_S)],
        )
        self.docker.busy = ["백그라운드 유지보수"]
        with self.assertRaises(SystemExit) as e:
            self.run_mode("host", apply=True)
        self.assertIn("실행 중 (컨테이너): 백그라운드 유지보수", str(e.exception))


class CheckTest(unittest.TestCase):
    def check(self, which="/usr/bin/docker", info=0, compose="2.29.1", free=100, arch="x86_64", mac=False, shared=None,
              paths=()):
        def sh(cmd, **kw):
            if cmd[1] == "info":
                return subprocess.CompletedProcess(cmd, info, "27.0" if not info else "", "Cannot connect" if info else "")
            return subprocess.CompletedProcess(cmd, 0 if compose else 1, compose or "", "")
        with mock.patch.object(ME.shutil, "which", return_value=which), mock.patch.object(ME, "_sh", sh), \
                mock.patch.object(ME.shutil, "disk_usage", return_value=mock.Mock(free=free * 2**30)), \
                mock.patch.object(ME.platform, "machine", return_value=arch), mock.patch.object(ME, "MAC", mac), \
                mock.patch.object(ME, "_mac_shared", return_value=shared or ME.MAC_SHARED):
            return {c["id"]: c for c in ME.check(paths)}

    def test_all_pass(self):
        r = self.check()
        self.assertTrue(all(c["ok"] for c in r.values()), r)
        self.assertNotIn("sharing", r)  # Linux has no Docker Desktop file sharing

    def test_each_failure_says_why_and_how(self):
        r = self.check(which=None)
        self.assertEqual([k for k, c in r.items() if not c["ok"]], ["docker", "daemon", "compose"])
        self.assertIn("docs.docker.com/engine/install", r["docker"]["fix"])
        self.assertIn("확인하지 못했어요", r["daemon"]["detail"])
        r = self.check(info=1)
        self.assertFalse(r["daemon"]["ok"])
        self.assertIn("Cannot connect", r["daemon"]["detail"])
        self.assertIn("systemctl start docker", r["daemon"]["fix"])
        self.assertFalse(self.check(compose="1.29.2")["compose"]["ok"])
        self.assertIn("compose/install", self.check(compose="")["compose"]["fix"])
        r = self.check(free=1)
        self.assertFalse(r["disk"]["ok"])
        self.assertIn("1.0GB 남음", r["disk"]["detail"])
        self.assertFalse(self.check(arch="riscv64")["arch"]["ok"])
        self.assertTrue(self.check(arch="aarch64")["arch"]["ok"])
        r = self.check(mac=True, shared=["/home"], paths=["/home/u/repo", "/Volumes/ext/repo"])
        self.assertFalse(r["sharing"]["ok"])
        self.assertIn("/Volumes/ext/repo", r["sharing"]["fix"])
        self.assertNotIn("/home/u/repo", r["sharing"]["detail"])
        self.assertIn("Docker Desktop을 실행", self.check(mac=True, info=1)["daemon"]["fix"])


class PiecesTest(unittest.TestCase):
    def test_env_text_keeps_other_lines(self):
        old = "# c\nTP_ADMINS=\nTP_ORG=acme\n"
        self.assertEqual(ME.env_text(old, {"TP_ADMINS": "a,b", "TP_PORT": 3032}),
                         "# c\nTP_ADMINS=a,b\nTP_ORG=acme\nTP_PORT=3032\n")

    def test_agent_parents_and_links(self):
        agent = [("/h/.claude/CLAUDE.md", "/home/node/.claude/CLAUDE.md"),
                 ("/h/.gemini/config/skills", "/home/node/.gemini/config/skills")]
        self.assertEqual(ME.agent_parents(agent, "/home/node"),
                         ["/home/node", "/home/node/.claude", "/home/node/.gemini", "/home/node/.gemini/config"])
        with tempfile.TemporaryDirectory() as d:
            d = Path(os.path.realpath(d))
            skills = d / "h" / ".claude" / "skills"
            (skills / "own").mkdir(parents=True)
            (d / "dotfiles" / "s").mkdir(parents=True)
            (skills / "out").symlink_to(d / "dotfiles" / "s")
            (skills / "in").symlink_to("own")
            with mock.patch.dict(os.environ, {"HOME": str(d / "h")}):
                w = ME.warnings([(str(skills), "/home/node/.claude/skills")])
        self.assertTrue(any("밖을 가리키는 링크 1개 (~/.claude/skills/out)" in x for x in w), w)

    def test_override_quotes_paths(self):
        y = ME.override_yaml(["/home/u/my repo: x"], 501, 20, "/home/u", "/home/u/.gitconfig")
        self.assertIn('source: "/home/u/my repo: x"', y)
        self.assertIn("read_only: true", y)

    def test_inside_docker_refused(self):
        with mock.patch.dict(os.environ, {"TP_MODE": "docker"}), self.assertRaises(SystemExit) as e:
            M.main("host", apply=True)
        self.assertIn("호스트의 checkout", str(e.exception))
        with mock.patch.dict(os.environ, {"TP_MODE": "docker"}), self.assertRaises(SystemExit):
            S.start_mode("host")

    def test_dashboard_argv(self):
        with mock.patch.dict(os.environ, {"TP_MODE": ""}):
            self.assertEqual(S._mode_argv("docker", "a,b")[-4:], ["mode", "docker", "--admins", "a,b"])
            for bad in (("x", None), ("docker", "a b"), ("docker", "--apply")):
                with self.assertRaises(SystemExit):
                    S._mode_argv(*bad)

    def test_wait_polls_with_short_interval_and_times_out(self):
        import urllib.error

        self.assertLessEqual(M.WAIT_POLL_S, 0.2)
        sleeps = []
        clock = iter([0.0, 0.2, 0.4])
        unauth = urllib.error.HTTPError("http://127.0.0.1:3032/api/state", 401, "Unauthorized", {}, None)
        with mock.patch.object(M.time, "monotonic", side_effect=lambda: next(clock)), \
             mock.patch.object(M.time, "sleep", side_effect=sleeps.append), \
             mock.patch.object(M.urllib.request, "urlopen", side_effect=[OSError("refused"), unauth]):
            M._wait(3032, 401, secs=1)
        self.assertEqual(sleeps, [M.WAIT_POLL_S])

        sleeps.clear()
        clock = iter([0.0, 0.2, 0.5])
        with mock.patch.object(M.time, "monotonic", side_effect=lambda: next(clock)), \
             mock.patch.object(M.time, "sleep", side_effect=sleeps.append), \
             mock.patch.object(M.urllib.request, "urlopen", side_effect=OSError("refused")):
            with self.assertRaisesRegex(RuntimeError, "401로 답하지 않았어요"):
                M._wait(3032, 401, secs=0.5)
        self.assertEqual(sleeps, [M.WAIT_POLL_S])


class BusyPyTest(unittest.TestCase):
    def _run_busy_py(self, data: Path, wait_s: float, poll_s: float) -> subprocess.CompletedProcess[str]:
        wrapper = (
            "import pathlib, sys\n"
            "from ticket_pilot import runtime, tick\n"
            "data = pathlib.Path(sys.argv[1])\n"
            "runtime.DATA = data\n"
            "runtime.DB_PATH = data / 'tp.db'\n"
            "tick.DATA = data\n"
            "sys.argv = ['busy', *sys.argv[2:]]\n"
            + ME.BUSY_PY
        )
        env = {**os.environ, "TP_MODE": "", "PYTHONPATH": os.pathsep.join([str(runtime.ROOT), os.environ.get("PYTHONPATH", "")]).strip(os.pathsep)}
        return subprocess.run(
            [sys.executable, "-c", wrapper, str(data), str(wait_s), str(poll_s)],
            capture_output=True, text=True, env=env, timeout=15,
        )

    def test_busy_py_waits_for_transient_maintenance_and_times_out(self):
        with tempfile.TemporaryDirectory() as tmp:
            data = Path(tmp)
            _fast_db.seed_empty_db(data / "tp.db")
            lock = (data / "maintenance.lock").open("w")
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            release = threading.Timer(0.15, lock.close)
            release.start()
            try:
                proc = self._run_busy_py(data, 2.0, 0.03)
            finally:
                release.cancel()
                lock.close()
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertEqual(proc.stdout.strip(), "")

            with (data / "maintenance.lock").open("w") as held:
                fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
                proc = self._run_busy_py(data, 0.12, 0.03)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertEqual(proc.stdout.strip().splitlines(), ["백그라운드 유지보수"])

    def test_busy_py_returns_immediately_when_other_work_is_running(self):
        with tempfile.TemporaryDirectory() as tmp:
            data = Path(tmp)
            db_path = _fast_db.seed_empty_db(data / "tp.db")
            from datetime import datetime, timezone
            with sqlite3.connect(db_path) as con:
                con.execute(
                    "INSERT INTO checks(pr_url,head_sha,name,status,created_at) VALUES('u','s','lint','running',?)",
                    (datetime.now(timezone.utc).isoformat(timespec="seconds"),),
                )
                con.commit()
            with (data / "maintenance.lock").open("w") as held:
                fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
                started = time.monotonic()
                proc = self._run_busy_py(data, 10.0, 0.05)
                elapsed = time.monotonic() - started
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertLess(elapsed, 2.0)
            self.assertEqual(proc.stdout.strip().splitlines(), ["백그라운드 유지보수", "tp check (PR 1개)"])


if __name__ == "__main__":
    unittest.main()
