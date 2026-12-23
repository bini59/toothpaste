"""Dashboard routing through real HTTP requests against a temporary database."""
import base64
import http.client
import io
import json
import os
import queue
import sqlite3
import stat
import subprocess
import tempfile
import threading
import time
import tomllib
import unittest
import zipfile
from contextlib import closing
from datetime import datetime
from http.server import ThreadingHTTPServer
from pathlib import Path
from types import SimpleNamespace
from unittest import mock
from urllib.parse import urlencode

import _fast_db
from ticket_pilot import (
    chat,
    config,
    dispatch,
    mcp_config,
    notifications,
    onboard,
    pipeline,
    pr_tracking,
    review,
    runner,
    server,
    ticket_history,
)
from ticket_pilot import runtime
from ticket_pilot.storage import config_io
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import migrations
from ticket_pilot.storage import records as storage_records
from ticket_pilot.briefs import write_brief
from ticket_pilot.http_api import operations, stream
from ticket_pilot.storage import connection


class DashboardHTTPTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        _fast_db.seed_empty_db(self.root / "tp.db")
        self.enterContext(mock.patch.dict(os.environ, TP_MODE="host"))
        self.enterContext(mock.patch.object(runtime, "DB_PATH", self.root / "tp.db"))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        self.enterContext(mock.patch.object(server, "ROOT", self.root))
        self.enterContext(mock.patch.object(operations, "ROOT", self.root))
        self.enterContext(mock.patch.object(chat, "DATA", self.root))
        self.enterContext(mock.patch.object(config, "backup_dir", return_value=self.root / "backups"))
        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)
        config.update_many([
            {"scope": "global", "value": {"owner_name": "Owner", "asana_enabled": False}},
            {"scope": "repo.dashboard", "value": {"path": str(self.root), "github": "example/dashboard"}},
            {"scope": "project.demo", "value": {"name": "Demo", "source": "github",
                                               "repos": [{"repo": "dashboard", "role": "app"}]}},
        ], actor="cli")
        self.con = storage_db.db()
        self.addCleanup(connection.close_db, self.con)

        self.actors = queue.Queue()
        actors = self.actors

        class Handler(server.H):
            def finish(self):
                actors.put(storage_records.current_actor())
                super().finish()

        self.srv = self.enterContext(ThreadingHTTPServer(("127.0.0.1", 0), Handler))
        threading.Thread(target=self.srv.serve_forever, args=(0.005,), daemon=True).start()
        self.addCleanup(self.srv.shutdown)

    def call(self, method, path, body=None, **headers):
        if body is not None:
            body = json.dumps(body)
            headers["Content-Type"] = "application/json"
        with closing(http.client.HTTPConnection("127.0.0.1", self.srv.server_port, timeout=5)) as conn:
            conn.request(method, path, body, headers)
            response = conn.getresponse()
            raw = response.read()
            data = json.loads(raw) if response.getheader("Content-Type", "").startswith("application/json") else raw
            return response.status, data, dict(response.getheaders())

    def skill(self, scope, *, method="GET", **values):
        path = "/api/agents/skills"
        if method == "POST":
            return self.call(method, path, {**scope, **values})[:2]
        query = {**scope, **values}
        if "enabled" in query:
            query["enabled"] = str(query["enabled"]).lower()
        return self.call(method, f"{path}?{urlencode(query)}")[:2]

    def test_skills_global_and_repository_lifecycle(self):
        home = self.root / "home"
        home.mkdir()
        claude_config = home / "accounts" / "claude"
        self.enterContext(mock.patch.dict(os.environ, HOME=str(home), CLAUDE_CONFIG_DIR=str(claude_config)))
        original = "---\nname: demo\ndescription: 예제 스킬\n---\nDo the first step.\n"
        for scope, active, location in (
            ({"agent": "codex"}, home / ".agents" / "skills", "agents"),
            ({"agent": "claude"}, claude_config / "skills", "claude"),
            ({"agent": "agy"}, home / ".gemini" / "config" / "skills", "config"),
            ({"agent": "codex", "repo": "dashboard"}, self.root / ".agents" / "skills", "agents"),
            ({"agent": "claude", "repo": "dashboard"}, self.root / ".claude" / "skills", "claude"),
            ({"agent": "agy", "repo": "dashboard"}, self.root / ".agent" / "skills", "agent"),
        ):
            with self.subTest(scope=scope):
                target = {"name": "demo", "location": location}
                installed = {**target, "enabled": True}
                disabled = {**target, "enabled": False}
                self.assertEqual(self.skill(scope, method="POST", action="install", content=original, **target)[0], 200)
                package = active / "demo"
                self.assertEqual((package / "SKILL.md").read_text(), original)
                reference = package / "reference.txt"
                reference.write_text("support")
                self.assertIn(installed, self.skill(scope)[1]["skills"])
                if scope == {"agent": "codex", "repo": "dashboard"}:
                    self.assertIn(installed, self.skill({"agent": "agy", "repo": "dashboard"})[1]["skills"])
                code, detail = self.skill(scope, **installed)
                self.assertEqual(code, 200)
                self.assertEqual(detail["content"], original)
                changed = original + "Then stop.\n"
                saved = {"method": "POST", "action": "save", "revision": detail["content_revision"], **installed}
                self.assertEqual(self.skill(scope, **saved, content=changed)[0], 200)
                self.assertEqual(self.skill(scope, **saved, content=original)[0], 409)
                self.assertEqual(reference.read_text(), "support")
                current = self.skill(scope, **installed)[1]
                self.assertEqual(current["content"], changed)
                self.assertEqual(self.skill(scope, method="POST", action="toggle", revision=current["revision"], **installed)[0], 200)
                self.assertFalse(package.exists())
                self.assertIn(disabled, self.skill(scope)[1]["skills"])
                self.assertEqual(self.skill(scope, method="POST", action="install", content=original, **target)[0], 409)
                parked = active.with_name("skills.disabled") / "demo"
                self.assertEqual((parked / "reference.txt").read_text(), "support")
                self.assertEqual(self.skill(scope, method="POST", action="toggle", revision=current["revision"], **disabled)[0], 200)
                self.assertEqual(reference.read_text(), "support")
                self.assertEqual(self.skill(scope, method="POST", action="delete", revision=current["revision"], **installed)[0], 200)
                self.assertFalse(package.exists())

    def test_skill_delete_rejects_stale_support_files(self):
        scope = {"agent": "claude", "repo": "dashboard"}
        target = {"location": "claude", "name": "demo", "enabled": True}
        package = self.root / ".claude" / "skills" / "demo"
        references = package / "references"
        references.mkdir(parents=True)
        manifest = package / "SKILL.md"
        manifest.write_text("# Demo\n")
        reference = references / "checks.txt"
        reference.write_text("before")
        outside = self.root / "outside"
        outside.mkdir()
        (references / "linked").symlink_to(outside, target_is_directory=True)

        def edit_reference():
            info = reference.stat()
            reference.write_text("edited")
            os.utime(reference, ns=(info.st_atime_ns, info.st_mtime_ns))

        added = references / "new.txt"
        for action, change, added_exists in (
            ("edit", edit_reference, False),
            ("add", lambda: added.write_text("new"), True),
            ("remove", added.unlink, False),
        ):
            with self.subTest(action=action):
                code, detail = self.skill(scope, **target)
                self.assertEqual(code, 200)
                change()
                self.assertEqual(self.skill(scope, **target)[1]["content_revision"], detail["content_revision"])
                code, response = self.skill(scope, method="POST", action="delete", revision=detail["revision"], **target)
                self.assertEqual(code, 409, response)
                self.assertEqual(reference.read_text(), "edited")
                self.assertEqual(manifest.read_text(), "# Demo\n")
                self.assertEqual(added.exists(), added_exists)

        code, detail = self.skill(scope, **target)
        self.assertEqual(code, 200)
        external_file = outside / "keep.txt"
        external_file.write_text("outside the package")
        self.assertEqual(self.skill(scope, method="POST", action="delete", revision=detail["revision"], **target)[0], 200)
        self.assertFalse(package.exists())
        self.assertEqual(external_file.read_text(), "outside the package")

    def test_skill_edit_with_unreadable_support_directory(self):
        scope = {"agent": "claude", "repo": "dashboard"}
        target = {"location": "claude", "name": "demo", "enabled": True}
        package = self.root / ".claude" / "skills" / "demo"
        references = package / "references"
        references.mkdir(parents=True)
        manifest = package / "SKILL.md"
        manifest.write_text("# Demo\n")
        support = references / "keep.txt"
        support.write_text("support")
        code, original = self.skill(scope, **target)
        self.assertEqual(code, 200, original)
        self.assertIsNotNone(original["revision"])

        references.chmod(0o000)
        self.addCleanup(references.chmod, 0o700)
        try:
            with os.scandir(references):
                self.skipTest("The test process can read directories with mode 000")
        except PermissionError:
            pass

        self.assertIn(target, self.skill(scope)[1]["skills"])
        code, detail = self.skill(scope, **target)
        self.assertEqual(code, 200, detail)
        self.assertEqual(detail["content"], "# Demo\n")
        self.assertEqual(detail["content_revision"], original["content_revision"])
        self.assertIsNone(detail["revision"])
        save = {"method": "POST", "action": "save", "revision": detail["content_revision"], **target}
        self.assertEqual(self.skill(scope, content="# Edited\n", **save)[0], 200)
        self.assertEqual(self.skill(scope, content="# Stale\n", **save)[0], 409)
        for action in ("toggle", "delete"):
            with self.subTest(action=action):
                self.assertEqual(self.skill(scope, method="POST", action=action, revision=original["revision"], **target)[0], 409)
        self.assertEqual(manifest.read_text(), "# Edited\n")
        references.chmod(0o700)
        self.assertEqual(support.read_text(), "support")

    def test_skill_zip_install_and_path_validation(self):
        scope = {"agent": "claude", "repo": "dashboard"}
        target = {"method": "POST", "action": "install", "location": "claude"}
        markdown = b"---\nname: example\ndescription: Sample\n---\nInstructions\n"

        def zipped(extra):
            buffer = io.BytesIO()
            with zipfile.ZipFile(buffer, "w") as archive:
                archive.writestr("example/SKILL.md", markdown)
                archive.writestr(extra, b"support")
                archive.writestr("__MACOSX/example/._SKILL.md", b"Finder metadata")
                archive.writestr("example/.DS_Store", b"Finder metadata")
            return base64.b64encode(buffer.getvalue()).decode()

        executable = zipfile.ZipInfo("example/scripts/check.sh")
        executable.create_system = 3
        executable.external_attr = (stat.S_IFREG | 0o755) << 16
        self.assertEqual(self.skill(scope, name="example", archive=zipped(executable), **target)[0], 200)
        active = self.root / ".claude" / "skills"
        script = active / "example" / "scripts" / "check.sh"
        self.assertEqual(script.read_bytes(), b"support")
        self.assertTrue(script.stat().st_mode & stat.S_IXUSR)
        self.assertFalse((active / "example" / ".DS_Store").exists())

        symlink = zipfile.ZipInfo("example/link")
        symlink.create_system = 3
        symlink.external_attr = (stat.S_IFLNK | 0o777) << 16
        for invalid in ("example/../escape", "/absolute", "example/.Git/config", symlink):
            with self.subTest(invalid=invalid):
                self.assertEqual(self.skill(scope, name="unsafe", archive=zipped(invalid), **target)[0], 400)
                self.assertFalse((active / "unsafe").exists())
        self.assertEqual(self.skill(scope, name="../escape", content=markdown.decode(), **target)[0], 400)
        self.assertEqual(self.skill(scope, location="claude", name="../example", enabled=True)[0], 400)
        self.assertEqual(self.skill({**scope, "repo": "unknown"})[0], 404)
        self.assertEqual(self.skill(scope, location="arbitrary", name="example", enabled=True)[0], 400)

        other = self.root / "outside"
        other.mkdir()
        (other / "SKILL.md").write_bytes(markdown)
        (active / "dir-link").symlink_to(other, target_is_directory=True)
        (active / "file-link").mkdir()
        (active / "file-link" / "SKILL.md").symlink_to(other / "SKILL.md")
        self.assertEqual(self.skill(scope, location="claude", name="file-link", enabled=True)[0], 409)
        linked = {"location": "claude", "name": "dir-link", "enabled": True}
        self.assertIn({**linked, "linked": True}, self.skill(scope)[1]["skills"])
        code, detail = self.skill(scope, **linked)
        self.assertEqual(code, 200)
        self.assertTrue(detail["linked"])
        self.assertIsNone(detail["content"])
        change = {**linked, "method": "POST", "revision": detail["revision"]}
        self.assertEqual(self.skill(scope, action="save", content=markdown.decode(),
                                    **{**change, "revision": detail["content_revision"]})[0], 409)
        self.assertEqual(self.skill(scope, action="toggle", **change)[0], 200)
        self.assertTrue((active.with_name("skills.disabled") / "dir-link").is_symlink())
        self.assertEqual(self.skill(scope, action="delete", **{**change, "enabled": False})[0], 200)
        self.assertEqual([skill["name"] for skill in self.skill(scope)[1]["skills"]], ["example"])
        (self.root / ".agents").symlink_to(other, target_is_directory=True)
        self.assertEqual(self.skill({"agent": "codex", "repo": "dashboard"}, name="unsafe", content=markdown.decode(),
                                    **{**target, "location": "agents"})[0], 409)
        self.assertEqual(list(other.iterdir()), [other / "SKILL.md"])

    def test_codex_nested_skills_and_invalid_content(self):
        scope = {"agent": "codex", "repo": "dashboard"}
        target = {"location": "agents", "name": "demo"}
        valid = "---\nname: demo\ndescription: >-\n  Do a task\n---\nInstructions\n"
        self.assertEqual(self.skill(scope, method="POST", action="install", content="# Missing metadata", **target)[0], 400)
        self.assertEqual(self.skill(scope, method="POST", action="install", content=valid, **target)[0], 200)
        direct = {**target, "enabled": True}
        first = self.skill(scope, **direct)[1]
        self.assertEqual(self.skill(scope, method="POST", action="delete", revision=first["revision"], **direct)[0], 200)
        self.assertEqual(self.skill(scope, method="POST", action="install", content=valid, **target)[0], 200)
        self.assertEqual(self.skill(scope, method="POST", action="delete", revision=first["revision"], **direct)[0], 409)

        active = self.root / ".agents" / "skills"
        group = active / "group"
        group.mkdir()
        (active / "demo").rename(group / "demo")
        nested = {**direct, "name": "group/demo"}
        self.assertIn(nested, self.skill(scope)[1]["skills"])
        (group / "demo" / "SKILL.md").write_bytes(b"\xffbroken")
        code, detail = self.skill(scope, **nested)
        self.assertEqual(code, 200)
        self.assertIn("UTF-8", detail["content_error"])
        self.assertEqual(self.skill(scope, method="POST", action="toggle", revision=detail["revision"], **nested)[0], 200)
        self.assertFalse((group / "demo").exists())
        self.assertTrue((active.with_name("skills.disabled") / "group" / "demo" / "SKILL.md").is_file())
        self.assertEqual(self.skill(scope, method="POST", action="delete", revision=detail["revision"],
                                    **{**nested, "enabled": False})[0], 200)

    def test_skill_routes_require_docker_admin(self):
        path = "/api/agents/skills"
        body = {"agent": "claude", "repo": "dashboard", "location": "claude", "name": "hello",
                "action": "install", "content": "# Hello"}
        headers = {"Origin": f"http://127.0.0.1:{self.srv.server_port}"}
        with mock.patch.dict(os.environ, TP_MODE="docker", TP_ADMINS="owner"), \
             mock.patch.object(server.DU, "maintenance", return_value=False):
            self.assertEqual(self.call("GET", f"{path}?agent=claude&repo=dashboard")[0], 401)
            with mock.patch.object(server.L, "session_login", return_value="member"):
                self.assertEqual(self.call("GET", f"{path}?agent=claude&repo=dashboard")[0], 403)
                self.assertEqual(self.call("POST", path, body, **headers)[0], 403)
            self.assertFalse((self.root / ".claude").exists())
            with mock.patch.object(server.L, "session_login", return_value="owner"):
                self.assertEqual(self.call("POST", path, body, **headers)[0], 200)
                self.assertEqual(self.call("GET", f"{path}?agent=claude&repo=dashboard")[0], 200)

    def test_chat_projects_tickets_and_monitoring(self):
        code, data, _ = self.call("GET", "/api/projects")
        self.assertEqual(code, 200)
        self.assertIn("demo", {project["id"] for project in data["projects"]})
        code, data, _ = self.call("POST", "/api/chat/new", {"project": "demo"})
        self.assertEqual(code, 200)
        ident = data["id"]
        code, data, _ = self.call("GET", f"/api/chat/messages?id={ident}")
        self.assertEqual(code, 200)
        self.assertEqual(data["conversation"]["id"], ident)
        self.assertEqual(data["messages"], [])

        self.con.execute("INSERT INTO tickets(gid,key,name,assigned) VALUES ('demo-1','DEMO-1','Sample',1)")
        self.con.commit()
        self.assertEqual(self.call("POST", "/api/skip", {"ticket": "DEMO-1"})[:2], (200, {"ok": True}))
        code, data, _ = self.call("GET", "/api/state")
        self.assertEqual(code, 200)
        self.assertEqual(next(row for row in data["tickets"] if row["gid"] == "demo-1")["skip"], 1)

        code, data, _ = self.call("POST", "/api/metrics/mark", {"label": "Snapshot"})
        self.assertEqual(code, 201)
        self.assertEqual(data["label"], "Snapshot")
        self.assertEqual(self.call("GET", "/api/metrics?days=7")[0], 200)
        self.assertEqual(self.call("GET", "/api/metrics?days=bad")[0], 400)
        code, day_rep, _ = self.call("GET", "/api/metrics?granularity=day")
        self.assertEqual(code, 200)
        self.assertEqual(day_rep["granularity"], "day")
        self.assertEqual(len(day_rep["buckets"]), 30)
        self.assertNotIn("weeks", day_rep)
        code, week_rep, _ = self.call("GET", "/api/metrics?granularity=week")
        self.assertEqual(code, 200)
        self.assertEqual(week_rep["granularity"], "week")
        self.assertEqual(len(week_rep["weeks"]), 12)
        self.assertEqual(len(week_rep["buckets"]), 12)
        self.assertEqual(self.call("GET", "/api/metrics?granularity=month")[0], 400)
        self.assertEqual(self.call("GET", "/api/metrics?granularity=")[0], 400)
        self.assertEqual(self.call("GET", "/api/reviews")[:2], (200, {"reviews": []}))

    def test_methods_and_query_matching(self):
        for method, path in (
            ("GET", "/api/chat/messages"), ("GET", "/api/state?unused=1"),
            ("GET", "/api/lan/me?unused=1"), ("GET", "/api/update/health"),
            ("GET", "/api/missing"), ("POST", "/api/reviews"),
            ("POST", "/api/chat/new?unused=1"), ("POST", "/api/notion/missing"),
            ("POST", "/notion/callback"),
        ):
            with self.subTest(method=method, path=path):
                self.assertEqual(self.call(method, path)[:2], (404, {"error": "not found"}))
        status, body, _ = self.call("GET", "/api/chat/compactions?")
        self.assertEqual(status, 200)
        self.assertEqual(body["rows"], [])
        self.assertEqual(body["resets"]["total"], 0)
        self.assertEqual(body["btw"]["total"], 0)
        self.assertEqual(self.call("GET", "/api/onboard/clone?id=bad")[:2], (404, {"error": "not found"}))

    def test_onboard_create_repo_endpoint(self):
        self.assertEqual(self.call("POST", "/api/onboard/create-repo?unused=1", {"name": "a"})[:2], (404, {"error": "not found"}))
        self.assertEqual(self.call("POST", "/api/onboard/create-repo", ["bad"])[0], 400)
        code, body, _ = self.call("POST", "/api/onboard/create-repo", {"name": "a", "template": "x/y"})
        self.assertEqual(code, 400)
        self.assertIn("template", body["error"])
        self.assertEqual(self.call("POST", "/api/onboard/create-repo", {"name": "a", "private": None})[0], 400)
        self.assertEqual(self.call("POST", "/api/onboard/create-repo", {"name": "a", "init_readme": None})[0], 400)
        payload = {"github": "example/new-app", "path": "/tmp/new-app",
                   "clone": {"id": 1, "github": "example/new-app", "path": "/tmp/new-app", "status": "running", "error": None}}
        with mock.patch.object(onboard, "create_repo", return_value=payload) as create:
            code, body, _ = self.call("POST", "/api/onboard/create-repo",
                                      {"name": "new-app", "owner": "example", "description": "demo", "init_readme": True})
        self.assertEqual((code, body), (200, payload))
        create.assert_called_once_with("new-app", owner="example", description="demo", private=True, init_readme=True)
        with mock.patch.object(onboard, "create_repo", return_value=payload) as create:
            code, _, _ = self.call("POST", "/api/onboard/create-repo", {"name": "pub", "private": False})
        self.assertEqual(code, 200)
        create.assert_called_once_with("pub", owner=None, description=None, private=False, init_readme=False)
        with mock.patch.object(onboard, "create_repo", side_effect=onboard.OnboardError("already exists", status=409)):
            code, body, _ = self.call("POST", "/api/onboard/create-repo", {"name": "dup"})
        self.assertEqual((code, body), (409, {"error": "already exists"}))

    def test_mcp_crud_uses_native_files_and_hides_values(self):
        profile = self.root / "profile"
        codex = self.root / "codex"
        claude = self.root / "claude"
        fixtures = (
            ("codex", "", codex / "config.toml", "mcp_servers", {"url": "https://example.test/mcp"}),
            ("claude", "", claude / ".claude.json", "mcpServers", {"type": "http", "url": "https://example.test/mcp"}),
            ("agy", "", profile / ".gemini/config/mcp_config.json", "mcpServers", {"serverUrl": "https://example.test/mcp"}),
            ("codex", "dashboard", self.root / ".codex/config.toml", "mcp_servers", {"url": "https://example.test/mcp"}),
            ("claude", "dashboard", self.root / ".mcp.json", "mcpServers", {"type": "http", "url": "https://example.test/mcp"}),
            ("agy", "dashboard", self.root / ".agents/mcp_config.json", "mcpServers", {"serverUrl": "https://example.test/mcp"}),
        )
        self.enterContext(mock.patch.dict(os.environ, CODEX_HOME=str(codex), CLAUDE_CONFIG_DIR=str(claude)))
        self.enterContext(mock.patch.object(Path, "home", return_value=profile))
        for tool, repo, path, key, replacement in fixtures:
            with self.subTest(tool=tool, repo=repo):
                other = {"command": "existing", "env": {"FIXTURE": "private-value"}}
                path.parent.mkdir(parents=True, exist_ok=True)
                if tool == "codex":
                    path.write_text('# keep this comment\nmodel = "model"\n'
                                    'mcp_servers."other" = { command = "existing", env = { FIXTURE = "private-value" } }\n'
                                    "[profile]\nnotes = '''\n[mcp_servers.not_a_header]\n'''\n")
                    parse = tomllib.loads
                else:
                    path.write_text(json.dumps({"unrelated": {"keep": True}, key: {"other": other}}))
                    parse = json.loads
                original = parse(path.read_text())
                url = "/api/agents/mcp?" + urlencode({"tool": tool, "repo": repo})
                code, listed, headers = self.call("GET", url)
                self.assertEqual((code, headers["Cache-Control"]), (200, "no-store"))
                self.assertEqual(listed["path"], str(path.resolve()))
                self.assertEqual([entry["name"] for entry in listed["servers"]], ["other"])
                self.assertNotIn("private-value", json.dumps(listed))
                req = {"tool": tool, "repo": repo, "name": "demo", "revision": listed["revision"],
                       "action": "add", "patch": {"command": "fixture", "args": ["one argument", "--flag"]}}
                code, added, _ = self.call("POST", "/api/agents/mcp", req)
                self.assertEqual(code, 200, added)
                self.assertEqual(self.call("POST", "/api/agents/mcp", req)[0], 409)
                self.assertEqual(parse(path.read_text())[key]["demo"], req["patch"])
                req.update(action="edit", revision=added["revision"], patch={"command": None, "args": None, **replacement})
                code, edited, _ = self.call("POST", "/api/agents/mcp", req)
                self.assertEqual(code, 200, edited)
                self.assertEqual(parse(path.read_text())[key]["demo"], replacement)
                self.assertNotIn("example.test", json.dumps(edited))
                req.update(action="remove", revision=edited["revision"])
                self.assertEqual(self.call("POST", "/api/agents/mcp", req)[0], 200)
                self.assertEqual(parse(path.read_text()), original)
                if tool == "codex":
                    self.assertTrue(path.read_text().startswith('# keep this comment\nmodel = "model"\n'))

    def test_mcp_rejects_members_invalid_input_and_external_file_changes(self):
        path = self.root / ".mcp.json"
        url = "/api/agents/mcp?tool=claude&repo=dashboard"
        code, empty, _ = self.call("GET", url)
        self.assertEqual(code, 200)
        req = {"tool": "claude", "repo": "dashboard", "action": "add", "name": "demo",
               "revision": empty["revision"], "patch": {"command": "fixture"}}
        with mock.patch.dict(os.environ, TP_MODE="docker", TP_ADMINS="admin"), \
             mock.patch.object(server.L, "session_login", return_value="member"):
            self.assertEqual(self.call("GET", url)[0], 403)
            self.assertEqual(self.call("POST", "/api/agents/mcp", req, Origin="http://dashboard.test",
                                       Host="dashboard.test")[0], 403)
        self.assertEqual(self.call("POST", "/api/agents/mcp", {**req, "patch": {"url": "file:///etc/passwd"}})[0], 400)
        self.assertFalse(path.exists())
        self.assertEqual(self.call("POST", "/api/agents/mcp", req)[0], 200)
        self.assertEqual(path.stat().st_mode & 0o777, 0o600)
        _, listed, _ = self.call("GET", url)
        content = b'{"mcpServers":{"demo":{"command":"new"}}}'
        path.write_bytes(content)
        self.assertEqual(self.call("POST", "/api/agents/mcp", {**req, "action": "remove", "revision": listed["revision"]})[0], 409)
        self.assertEqual(path.read_bytes(), content)
        self.assertEqual(self.call("GET", "/api/agents/mcp?tool=claude&repo=unknown")[0], 404)
        path.unlink()
        path.symlink_to(self.root.parent / "mcp-outside-repo")
        self.assertEqual(self.call("GET", url)[0], 400)

    def test_mcp_malformed_config_is_never_replaced(self):
        path = self.root / ".codex/config.toml"
        path.parent.mkdir()
        original = b"[broken"
        path.write_bytes(original)
        url = "/api/agents/mcp?tool=codex&repo=dashboard"
        self.assertEqual(self.call("GET", url)[0], 400)
        req = {"tool": "codex", "repo": "dashboard", "action": "add", "name": "demo",
               "revision": mcp_config._revision(path.resolve(), ("mcp_servers",), original),
               "patch": {"command": "fixture"}}
        self.assertEqual(self.call("POST", "/api/agents/mcp", req)[0], 400)
        self.assertEqual(path.read_bytes(), original)

    def test_mcp_claude_local_edits_default_cli_scope(self):
        profile = self.root / ".claude.json"
        self.enterContext(mock.patch.dict(os.environ, CLAUDE_CONFIG_DIR=str(self.root)))
        doc = {"mcpServers": {"global": {"command": "global"}},
               "projects": {str(self.root.resolve()): {"mcpServers": {"local": {
                   "command": "local", "env": {"KEEP": "private", "REMOVE": "old"}}},
                                                     "hasTrustDialogAccepted": True}}}
        profile.write_text(json.dumps(doc))
        _, local, _ = self.call("GET", "/api/agents/mcp?tool=claude&repo=dashboard&claude_local=1")
        self.assertEqual([entry["name"] for entry in local["servers"]], ["local"])
        _, glob, _ = self.call("GET", "/api/agents/mcp?tool=claude")
        self.assertEqual([entry["name"] for entry in glob["servers"]], ["global"])
        req = {"tool": "claude", "repo": "dashboard", "claude_local": True, "name": "local",
               "action": "edit", "revision": local["revision"],
               "patch": {"args": ["--example"], "env": {"NEW": "example", "REMOVE": None}}}
        self.assertEqual(self.call("POST", "/api/agents/mcp", {**req, "revision": glob["revision"]})[0], 409)
        self.assertEqual(self.call("POST", "/api/agents/mcp", req)[0], 200)
        doc["projects"][str(self.root.resolve())]["mcpServers"]["local"].update(
            args=["--example"], env={"KEEP": "private", "NEW": "example"})
        self.assertEqual(json.loads(profile.read_text()), doc)

    def test_mcp_native_transport_and_optional_field_validation(self):
        code, agy, _ = self.call("GET", "/api/agents/mcp?tool=agy&repo=dashboard")
        self.assertEqual(code, 200)
        req = {"tool": "agy", "repo": "dashboard", "name": "remote", "action": "add",
               "revision": agy["revision"], "patch": {"url": "https://example.test/mcp"}}
        self.assertEqual(self.call("POST", "/api/agents/mcp", {**req, "patch": {"serverUrl": "wss://example.test/mcp"}})[0], 400)
        _, added, _ = self.call("POST", "/api/agents/mcp", req)
        req.update(action="edit", revision=added["revision"], patch={"disabled": True})
        self.assertEqual(self.call("POST", "/api/agents/mcp", req)[1]["servers"][0]["enabled"], False)
        code, codex, _ = self.call("GET", "/api/agents/mcp?tool=codex&repo=dashboard")
        self.assertEqual(code, 200)
        req.update(tool="codex", action="add", revision=codex["revision"],
                   patch={"command": "fixture", "enabled_tools": "read_only"})
        self.assertEqual(self.call("POST", "/api/agents/mcp", req)[0], 400)

    def test_mcp_rejects_invalid_codex_options_without_replacing_config(self):
        profile = self.root / "codex"
        self.enterContext(mock.patch.dict(os.environ, CODEX_HOME=str(profile)))
        invalid = (
            ("tools", {"tools": {"example": "bad"}}),
            ("approval_mode", {"tools": {"example": {"approval_mode": "bad"}}}),
            ("output_token_limit", {"tools": {"example": {"output_token_limit": 0}}}),
            ("output_token_limit", {"tools": {"example": {"output_token_limit": True}}}),
            ("default_tools_approval_mode", {"default_tools_approval_mode": "bad"}),
            ("env_vars", {"env_vars": [{"source": "local"}]}),
            ("env_vars", {"env_vars": [{"name": "MCP_TEST", "source": "bad"}]}),
            ("env_vars", {"env_vars": [{"name": "MCP_TEST", "extra": True}]}),
            ("oauth.client_id", {"command": None, "url": "https://example.test/mcp",
                                 "oauth": {"client_id": False}}),
            ("oauth.callback_port", {"command": None, "url": "https://example.test/mcp",
                                     "oauth": {"callback_port": 65536}}),
            ("oauth.client_secret", {"command": None, "url": "https://example.test/mcp",
                                     "oauth": {"client_secret": "fixture"}}),
            ("omit_tools_from", {"omit_tools_from": ["bad"]}),
            ("startup_readiness", {"startup_readiness": "bad"}),
            ("tool_input_schema_max_bytes", {"tool_input_schema_max_bytes": 0}),
            ("http_headers", {"http_headers": {"X-Test": "fixture"}}),
            ("저장할 수 없어요", {"future_option": {"limit": 2**63}}),
        )
        original = b'# keep this comment\n[mcp_servers.demo]\ncommand = "fixture"\n'
        for repo, path in (("", profile / "config.toml"), ("dashboard", self.root / ".codex/config.toml")):
            path.parent.mkdir()
            url = "/api/agents/mcp?" + urlencode({"tool": "codex", "repo": repo})
            for field, patch in invalid:
                with self.subTest(repo=repo, field=field, patch=patch):
                    path.write_bytes(original)
                    code, listed, _ = self.call("GET", url)
                    self.assertEqual(code, 200)
                    req = {"tool": "codex", "repo": repo, "action": "edit", "name": "demo",
                           "revision": listed["revision"], "patch": patch}
                    code, response, _ = self.call("POST", "/api/agents/mcp", req)
                    self.assertEqual(code, 400, response)
                    self.assertIn(field, response["error"])
                    self.assertEqual(path.read_bytes(), original)

    def test_mcp_saves_valid_codex_options_and_preserves_nested_patch_semantics(self):
        profile = self.root / "codex"
        self.enterContext(mock.patch.dict(os.environ, CODEX_HOME=str(profile)))
        code, listed, _ = self.call("GET", "/api/agents/mcp?tool=codex")
        self.assertEqual(code, 200)
        patch = {"url": "https://example.test/mcp", "enabled": False,
                 "oauth": {"client_id": "fixture", "callback_port": 4567},
                 "default_tools_approval_mode": "auto",
                 "tools": {"example": {"approval_mode": "prompt", "output_token_limit": 100},
                           "remove": {"approval_mode": "writes"}}}
        req = {"tool": "codex", "repo": "", "action": "add", "name": "demo",
               "revision": listed["revision"], "patch": patch}
        path = profile / "config.toml"
        invalid = {**patch, "tools": {"example": "bad"}}
        self.assertEqual(self.call("POST", "/api/agents/mcp", {**req, "patch": invalid})[0], 400)
        self.assertFalse(path.exists())
        code, added, _ = self.call("POST", "/api/agents/mcp", req)
        self.assertEqual(code, 200, added)
        self.assertEqual(tomllib.loads(path.read_text())["mcp_servers"]["demo"], patch)
        req.update(action="edit", revision=added["revision"],
                   patch={"tools": {"example": {"output_token_limit": 200}, "remove": None}})
        code, edited, _ = self.call("POST", "/api/agents/mcp", req)
        self.assertEqual(code, 200, edited)
        expected = {**patch, "tools": {"example": {"approval_mode": "prompt", "output_token_limit": 200}}}
        self.assertEqual(tomllib.loads(path.read_text())["mcp_servers"]["demo"], expected)

    def test_agent_preview_uses_drafts_without_writing_settings(self):
        path = "/api/config/agent-preview"
        draft = {"agent": "codex", "agents": {
            "work": {"tool": "claude", "model": "opus", "effort": "high", "ultracode": True},
            "review": {"model": "review-model"},
        }}
        before = config.current(self.con)
        history = config.history(con=self.con)
        code, data, _ = self.call("POST", path, draft)
        self.assertEqual(code, 200)
        self.assertEqual(data, {
            "work": {"values": {"tool": "claude", "model": "opus", "effort": "high", "ultracode": True},
                     "sources": dict.fromkeys(("tool", "model", "effort", "ultracode"), "role")},
            "review": {"values": {"tool": "codex", "model": "review-model", "effort": None, "ultracode": False},
                       "sources": {"tool": "global", "model": "role", "effort": "cli", "ultracode": "cli"}},
            "check": {"values": {"tool": "codex", "model": None, "effort": None, "ultracode": False},
                      "sources": {"tool": "global", "model": "cli", "effort": "cli", "ultracode": "cli"}},
            "chat": {"values": {"tool": "codex", "model": None, "effort": None, "ultracode": False},
                     "sources": {"tool": "global", "model": "cli", "effort": "cli", "ultracode": "cli"}},
        })
        for empty in (None, {}, {"model": None, "ultracode": False}):
            with self.subTest(empty=empty):
                self.assertEqual(self.call("POST", path, {**draft, "repo_agent": empty})[:2],
                                 (200, {"work": data["work"]}))
        code, override, _ = self.call("POST", path, {**draft, "repo_agent": {"effort": "low"}})
        self.assertEqual((code, override), (200, {
            "work": {"values": {"tool": "claude", "model": None, "effort": "low", "ultracode": False},
                     "sources": {"tool": "role", "model": "cli", "effort": "repo", "ultracode": "cli"}},
        }))
        self.assertEqual(config.current(self.con), before)
        self.assertEqual(config.history(con=self.con), history)

    def test_agent_preview_rejects_malformed_drafts(self):
        path = "/api/config/agent-preview"
        cases = [[], {"agent": "missing", "agents": {}}, {"agent": "codex", "agents": []},
                 {"agent": "codex", "agents": {"work": {"model": []}}},
                 {"agent": "codex", "agents": {}, "repo_agent": "claude"}]
        for body in cases:
            with self.subTest(body=body):
                code, data, _ = self.call("POST", path, body)
                self.assertEqual(code, 400)
                self.assertTrue(data["errors"])

    def test_agent_preview_validates_the_inherited_tool_and_reports_model_effort(self):
        path = "/api/config/agent-preview"
        with mock.patch.object(config, "agent_models", side_effect=AssertionError("preview invoked the catalog loader")):
            code, data, _ = self.call("POST", path, {
                "agent": "agy", "agents": {"work": {"model": "gemini-4-neon-high"}},
            })
            self.assertEqual(code, 200)
            self.assertEqual(data["work"]["values"]["effort"], "high")
            self.assertEqual(data["work"]["sources"]["effort"], "model")

            for agent, card, field in (("codex", {"ultracode": True}, "ultracode"),
                                       ("claude", {"effort": "ultra"}, "effort")):
                with self.subTest(agent=agent):
                    code, data, _ = self.call("POST", path, {"agent": agent, "agents": {"work": card}})
                    self.assertEqual(code, 400)
                    self.assertIn(f"global.agents.work.{field}", data["errors"][0])

    def test_agent_preview_and_config_put_support_work_and_review_pools(self):
        pool = [
            {"tool": "claude", "model": "opus", "effort": "medium", "ultracode": False},
            {"tool": "codex", "model": "gpt-6.2-sol", "effort": "high"},
            {"tool": "agy", "model": "gemini-helium-high"},
        ]
        # Save via PUT /api/config (scope: global)
        with mock.patch.object(config, "agent_models", return_value={"codex": [], "claude": []}):
            g = config.global_view(config.current(self.con))
            g["agents"] = {"work": {"mode": "pool", "pool": pool}, "review": {"mode": "pool", "pool": pool[:2]}}
            code, saved, _ = self.call("PUT", "/api/config", {"scope": "global", "value": g})
            self.assertEqual(code, 200, saved)
            self.assertEqual(config.get("global.agents.work"), {"mode": "pool", "pool": pool})
            self.assertEqual(config.get("global.agents.review"), {"mode": "pool", "pool": pool[:2]})

            # Reject invalid pool via PUT /api/config
            bad_g = {**g, "agents": {"check": {"mode": "pool", "pool": pool}}}
            code, err_data, _ = self.call("PUT", "/api/config", {"scope": "global", "value": bad_g})
            self.assertEqual(code, 400)
            self.assertTrue(any("global.agents.check.mode" in e for e in err_data["errors"]))

        # Preview returns pool candidates with labels without launching catalog loaders
        path = "/api/config/agent-preview"
        draft = {"agent": "codex", "agents": {"work": {"mode": "pool", "pool": pool}}}
        with mock.patch.object(config, "agent_models", side_effect=AssertionError("preview invoked the catalog loader")):
            code, data, _ = self.call("POST", path, draft)
            self.assertEqual(code, 200, data)
            self.assertEqual(data["work"]["mode"], "pool")
            self.assertEqual(data["work"]["values"], {
                "tool": "codex", "model": None, "effort": None, "ultracode": False,
            })
            self.assertEqual(data["work"]["pool"], [
                {"tool": "claude", "model": "opus", "effort": "medium", "ultracode": False,
                 "effort_source": "pool", "label": "claude opus/medium"},
                {"tool": "codex", "model": "gpt-6.2-sol", "effort": "high", "ultracode": False,
                 "effort_source": "pool", "label": "codex gpt-6.2-sol/high"},
                {"tool": "agy", "model": "gemini-helium-high", "effort": "high", "ultracode": False,
                 "effort_source": "model", "label": "agy gemini-helium-high/high"},
            ])
            self.assertNotIn("mode", data["review"])
            self.assertNotIn("pool", data["review"])

            # Empty repo override keeps pool mode; non-empty repo override resolves as single
            code, empty_repo, _ = self.call("POST", path, {**draft, "repo_agent": {}})
            self.assertEqual(code, 200)
            self.assertEqual(empty_repo["work"]["mode"], "pool")

            code, override, _ = self.call("POST", path, {**draft, "repo_agent": {"effort": "low"}})
            self.assertEqual(code, 200)
            self.assertNotIn("mode", override["work"])
            self.assertNotIn("pool", override["work"])
            self.assertEqual(override["work"]["values"]["effort"], "low")

            # Single mode with preserved pool previews as single
            code, single, _ = self.call("POST", path, {
                "agent": "codex",
                "agents": {"work": {"tool": "claude", "model": "opus", "mode": "single", "pool": pool}},
            })
            self.assertEqual(code, 200)
            self.assertNotIn("mode", single["work"])
            self.assertNotIn("pool", single["work"])
            self.assertEqual(single["work"]["values"]["tool"], "claude")

            # Invalid pool draft returns 400
            for bad_draft in (
                {"agent": "codex", "agents": {"check": {"mode": "pool", "pool": pool}}},
                {"agent": "codex", "agents": {"work": {"mode": "pool", "pool": []}}},
                {"agent": "codex", "agents": {"work": {"mode": "pool", "pool": [pool[0], pool[0]]}}},
                {"agent": "codex", "agents": {"work": {"mode": "pool", "pool": [{**pool[0], "weight": 3}]}}},
            ):
                with self.subTest(bad_draft=bad_draft):
                    code, err_data, _ = self.call("POST", path, bad_draft)
                    self.assertEqual(code, 400)
                    self.assertTrue(err_data["errors"])

    def history(self, gid="gh:example/dashboard#1", project="demo"):
        return self.call("GET", "/api/tickets/history?" + urlencode({"project": project, "ticket": gid}))[:2]

    def test_inbox_blocked_alerts_resolve_existing_ticket_history(self):
        config.update_many([{
            "scope": "project.linked", "value": {"name": "Linked", "source": "asana", "asana_gid": "123",
                                                "repos": [{"repo": "dashboard", "role": "app"}]},
        }], actor="cli")
        subtask = "gh:example/dashboard#7"
        source_url = "https://github.com/example/removed/issues/1"
        with self.con:
            self.con.executemany("""INSERT INTO tickets(gid,key,project_gid,repo_override,assigned,stage,parent_gid,in_milestone,url)
                                    VALUES (?,?,?,'dashboard',?,?,?,?,?)""", [
                (subtask, "DEMO-7", None, 1, "blocked", "gh:example/dashboard#6", 1, None),
                ("setup", "DEMO-8", "123", 1, "milestone_error", None, 0, None),
                ("hidden", "DEMO-9", None, 0, "blocked", None, 0, source_url),
                ("unowned-subtask", "DEMO-11", None, 1, "blocked", "parent", 1, source_url),
            ])
            self.con.execute("UPDATE tickets SET milestone_error='Check the milestone link' WHERE gid='setup'")
            self.con.execute("UPDATE tickets SET repo_override='removed-repo' WHERE gid='unowned-subtask'")
            current = notifications.blocked(self.con, subtask, "BLOCKED: Which table?", "dashboard")
            legacy = notifications.add(self.con, "blocked", "DEMO-8 답변 필요: old question", "old question", "#board", "setup")
            hidden = notifications.add(self.con, "blocked", "DEMO-9 답변 필요: old question", "old question", "#board", "hidden")
            deleted = notifications.add(self.con, "blocked", "DEMO-10 답변 필요: old question", "old question", "#projects/deleted/board", "deleted")
            milestone = notifications.add(self.con, "blocked", "DEMO-11 답변 필요: old question", "old question", "#board", "unowned-subtask")

        def unread():
            code, data, _ = self.call("GET", "/api/chat/inbox")
            self.assertEqual(code, 200)
            return {row["id"]: row for row in data["notifications"]}

        alerts = unread()
        self.assertEqual(alerts[current]["href"], "#projects/demo/blocked/gh%3Aexample%2Fdashboard%237")
        self.assertEqual(alerts[legacy]["href"], "#projects/linked/blocked/setup")
        self.assertEqual(alerts[hidden]["href"], source_url)
        self.assertEqual(alerts[deleted]["href"], "#board")
        self.assertEqual(alerts[milestone]["href"], "#milestones/parent")
        self.assertEqual(self.history(subtask)[1]["current_block"]["record_id"], f"block:{current}")
        self.assertTrue(self.history("setup", "linked")[1]["current_block"]["configuration_error"])
        self.assertEqual(self.con.execute("SELECT href FROM notifications WHERE id=?", (legacy,)).fetchone()["href"], "#board")
        self.assertEqual(self.call("POST", "/api/notifications/read", {"id": legacy})[0], 200)
        self.assertEqual(set(unread()), {current, hidden, deleted, milestone})

    def test_ticket_history_scope_and_dashboard_session(self):
        (self.root / "solo").mkdir()
        config.update_many([
            {"scope": "project.shared", "value": {"name": "Shared", "source": "none",
                                                  "repos": [{"repo": "dashboard", "role": "app"}]}},
            {"scope": "project.linked", "value": {"name": "Linked", "source": "asana", "asana_gid": "123",
                                                  "repos": [{"repo": "dashboard", "role": "app"}]}},
            {"scope": "repo.solo", "value": {"path": str(self.root / "solo"), "github": "example/solo"}},
        ], actor="cli")
        self.con.executemany("INSERT INTO tickets(gid,key,project_gid,repo_override,stage) VALUES (?,?,?,?,?)", [
            ("gh:example/dashboard#1", "DEMO-1", None, "dashboard", "blocked"),
            ("linked", "T-2", "123", "dashboard", "open"),
            ("unsorted", "T-3", None, "solo", "open"),
            ("via-run", "T-4", None, None, "open"),
            ("ms:another:dashboard", "T-5", None, None, "open"),
        ])
        self.con.execute("INSERT INTO runs(ticket_gid,repo) VALUES ('via-run','dashboard')")
        self.con.execute("""INSERT INTO tickets(gid,key,project_gid,assigned,notes)
                            VALUES ('removed','T-6','123',0,'hidden source notes')""")
        self.con.commit()
        for gid, project, code in (("linked", "linked", 200), ("linked", "demo", 404),
                                   ("unsorted", migrations.UNSORTED, 200), ("unsorted", "demo", 404),
                                   ("via-run", "shared", 200), ("ms:another:dashboard", "demo", 200),
                                   ("missing", "demo", 404), ("linked", "missing", 404), ("removed", "linked", 404)):
            with self.subTest(gid=gid, project=project):
                self.assertEqual(self.history(gid, project)[0], code)
        code, data = self.history(project="shared")
        self.assertEqual(code, 200)
        self.assertEqual(data["timeline"], [])
        self.assertIsNone(data["current_block"]["record_id"])
        self.assertEqual(self.call("GET", "/api/tickets/history")[0], 400)
        self.assertEqual(self.call("GET", "/api/tickets/history?project=demo")[0], 400)
        self.assertEqual(self.call("GET", "/api/tickets/history?project=demo&project=shared&ticket=linked")[0], 400)
        self.assertEqual(self.call("GET", "/api/tickets/history?project=demo&project=&ticket=linked")[0], 400)
        with mock.patch.dict(os.environ, TP_MODE="docker"), mock.patch.object(server.DU, "maintenance", return_value=False):
            self.assertEqual(self.history()[0], 401)
            with mock.patch.object(server.L, "session_login", return_value="member"):
                self.assertEqual(self.history()[0], 200)

    def test_ticket_history_keeps_questions_answers_and_relaunches(self):
        gid = "gh:example/dashboard#1"
        self.con.execute("INSERT INTO tickets(gid,key,repo_override,stage) VALUES (?, 'DEMO-1','dashboard','in_progress')", (gid,))
        old_handle = f"456 {self.root}/first.log"
        self.con.execute("""INSERT INTO runs(ticket_gid,repo,worktree_path,worktree_name,state,ws_status,terminal)
                            VALUES (?,'dashboard',?,'demo-1','active','in-progress',?)""",
                         (gid, str(self.root), old_handle))
        self.con.commit()

        def block(text):
            with mock.patch.object(pr_tracking, "run", return_value=SimpleNamespace(stdout=str(self.root))), \
                 mock.patch.object(pr_tracking, "refresh_prs"):
                pipeline.ws_set("todo", text)

        def reply(text):
            self.assertEqual(self.call("POST", "/api/reply", {"ticket": gid, "text": text})[0], 200)

        block("BLOCKED: 어느 테이블인가요?\n둘 다 수정할까요?")
        block("BLOCKED: 어느 테이블인가요?\n둘 다 수정할까요?")
        first = self.history()[1]["current_block"]["record_id"]
        reply("첫 답장")
        reply("첫 답장")
        self.assertTrue(self.history()[1]["current_block"]["reply_pending"])
        stale = pipeline.find_ticket(self.con, gid)
        reply("")
        self.assertFalse(self.history()[1]["current_block"]["reply_pending"])
        with mock.patch.object(review.R, "running", return_value=True), mock.patch.object(review.R, "stop") as stop, \
             mock.patch.object(review.R, "launch") as launch:
            self.assertFalse(review.unblock(self.con, stale, log=lambda *_: None))
            stop.assert_not_called()
            launch.assert_not_called()
            self.assertEqual(review.latest_run(self.con, gid)["terminal"], old_handle)
        reply("두 번째 답장")
        new_handle = f"789 {self.root}/second.log"

        def stop_old(_):
            self.assertTrue(self.con.in_transaction)

        def launch_new(*_, **__):
            self.assertTrue(self.con.in_transaction)
            return new_handle

        with mock.patch.object(review.R, "running", return_value=True), \
             mock.patch.object(review.R, "stop", side_effect=stop_old) as stop, \
             mock.patch.object(review.R, "launch", side_effect=launch_new) as launch:
            self.assertFalse(review.unblock(self.con, stale, log=lambda *_: None))
            stop.assert_not_called()
            launch.assert_not_called()
            ticket = pipeline.find_ticket(self.con, gid)
            self.assertTrue(review.unblock(self.con, ticket, log=lambda *_: None))
            stop.assert_called_once_with(old_handle)
            launch.assert_called_once()
            pipeline.restage(self.con)
            self.con.commit()
        self.assertIsNone(self.history()[1]["current_block"])
        block("BLOCKED: 어느 테이블인가요?\n둘 다 수정할까요?")
        (self.root / "second.log.last").write_text("어느 테이블인가요?\n둘 다 수정할까요?")
        with mock.patch.object(runner, "LOGS", self.root):
            data = self.history()[1]
        self.assertNotEqual(data["current_block"]["record_id"], first)
        rows = [r for r in data["timeline"] if r["kind"] in {"block", "reply", "reply_cancelled", "unblock"}]
        self.assertEqual([r["kind"] for r in rows], ["block", "reply", "reply_cancelled", "reply", "unblock", "block"])
        self.assertEqual([r["text"] for r in rows if r["kind"] == "reply"], ["첫 답장", "두 번째 답장"])
        self.assertTrue(all(row["data"]["block_id"] == first for row in rows[1:-1]))
        self.assertIn("둘 다 수정할까요?", rows[0]["text"])
        self.assertEqual(rows[0]["data"]["cause"], "ws_set_blocked")
        self.assertFalse(any(row["kind"] == "agent_message" for row in data["timeline"]))
        self.assertEqual(len({r["id"] for r in data["timeline"]}), len(data["timeline"]))
        self.assertNotIn("두 번째 답장", json.dumps(self.call("GET", "/api/events")[1], ensure_ascii=False))

        reply("질문이 바뀌기 전 답장")
        stale = pipeline.find_ticket(self.con, gid)
        block("BLOCKED: 다른 질문")
        with mock.patch.object(review.R, "running", return_value=True), mock.patch.object(review.R, "stop") as stop, \
             mock.patch.object(review.R, "launch") as launch:
            self.assertFalse(review.unblock(self.con, stale, log=lambda *_: None))
            stop.assert_not_called()
            launch.assert_not_called()
        data = self.history()[1]
        self.assertFalse(data["current_block"]["reply_pending"])
        self.assertIn("질문이 바뀌기 전 답장", [r["text"] for r in data["timeline"] if r["kind"] == "reply"])

    def test_milestone_unblock_allows_writes_during_fetch_and_rechecks_reply(self):
        gid = "gh:example/dashboard#1"
        old = f"456 {self.root}/first.log"
        new = f"789 {self.root}/second.log"
        remote = self.root / "remote"
        remote.mkdir()
        worktree = self.root / "worktree"

        def git_at(repo, *args):
            return subprocess.run(["git", "-C", str(repo), *args], capture_output=True, text=True, check=True).stdout.strip()

        def commit(message):
            git_at(remote, "-c", "user.name=Fixture", "-c", "user.email=fixture@example.com",
                   "-c", "commit.gpgsign=false", "commit", "-qm", message, "--allow-empty")
            return git_at(remote, "rev-parse", "HEAD")

        git_at(remote, "init", "-qb", "milestone/parent")
        initial_sha = commit("initial milestone")
        git_at(self.root, "clone", "-q", str(remote), str(worktree))
        milestone_sha = commit("new milestone head")
        git_at(remote, "switch", "-qc", "other")
        other_sha = commit("other branch can also fast-forward")

        self.con.executemany("INSERT INTO tickets(gid,key,name,stage) VALUES (?, ?, 'Task','blocked')",
                             [(gid, "DEMO-1"), ("other", "DEMO-2")])
        self.con.execute("""INSERT INTO runs(ticket_gid,repo,worktree_path,branch,terminal,state,ws_status,ws_comment)
                            VALUES (?,'dashboard',?,'milestone/parent',?,'active','todo','BLOCKED: A or B?')""",
                         (gid, str(worktree), old))
        storage_records.meta_set(self.con, "github_missing_logged", True)
        self.con.commit()

        def reply(ticket, text):
            self.assertEqual(self.call("POST", "/api/reply", {"ticket": ticket, "text": text})[0], 200)

        fetch_count = 0
        dispatch_log = []
        git_run = review.run

        def interleave_fetch(args, **kwargs):
            nonlocal fetch_count
            step = args[3]
            if step == "fetch":
                fetch_count += 1
                self.assertFalse(self.con.in_transaction)
                if fetch_count == 1:
                    reply("other", "Go ahead")
                    reply(gid, "")  # A separate HTTP connection cancels the answer while Git is in flight.
                fetched = git_run(args, **kwargs)
                self.assertEqual(fetched.returncode, 0, fetched.stderr)
                # A real fetch from the same checkout lands between the milestone fetch and SHA lookup.
                git_at(worktree, "fetch", "-q", "origin", "refs/heads/other")
                self.assertEqual(git_at(worktree, "rev-parse", "FETCH_HEAD"), other_sha)
                return fetched
            elif step == "merge":
                self.assertTrue(self.con.in_transaction)
                stop.assert_called_once_with(old)
            return git_run(args, **kwargs)

        with mock.patch.object(dispatch, "github_token", return_value="fixture"), \
             mock.patch.object(review, "run", side_effect=interleave_fetch), \
             mock.patch.object(review.R, "running", return_value=True), \
             mock.patch.object(review.R, "stop") as stop, \
             mock.patch.object(review.R, "launch", return_value=new) as launch:
            reply(gid, "A")
            self.assertEqual(dispatch.dispatch(only=gid, log=dispatch_log.append), [])
            self.assertEqual(fetch_count, 1)
            self.assertEqual(git_at(worktree, "rev-parse", "HEAD"), initial_sha)
            self.assertEqual(git_at(worktree, "for-each-ref", "refs/ticket-pilot/relaunch"), "")
            self.assertIsNone(pipeline.find_ticket(self.con, gid)["reply"])
            self.assertEqual(pipeline.find_ticket(self.con, "other")["reply"], "Go ahead")
            self.assertEqual(review.latest_run(self.con, gid)["terminal"], old)
            stop.assert_not_called()
            launch.assert_not_called()

            reply(gid, "B")
            self.assertEqual(dispatch.dispatch(only=gid, log=dispatch_log.append), ["DEMO-1"], dispatch_log)
            self.assertEqual(fetch_count, 2)
            self.assertEqual(git_at(worktree, "rev-parse", "HEAD"), milestone_sha)
            self.assertEqual(git_at(worktree, "for-each-ref", "refs/ticket-pilot/relaunch"), "")
            self.assertEqual(review.latest_run(self.con, gid)["terminal"], new)
            self.assertIsNone(pipeline.find_ticket(self.con, gid)["reply"])
            launch.assert_called_once()

    def test_ticket_history_reads_legacy_block_and_configuration_error(self):
        self.con.executemany("""INSERT INTO tickets(gid,key,repo_override,stage,milestone_error,reply) VALUES
                                 (?,?,'dashboard',?,?,?)""", [
            ("legacy", "T-1", "blocked", None, "저장된 답장"), ("config", "T-2", "milestone_error", "관계 설정이 비었어요", None),
        ])
        self.con.execute("""INSERT INTO tickets(gid,key,repo_override,stage,parent_gid,in_milestone)
                            VALUES ('gh:example/dashboard#4','T-4','dashboard','needs_staging','gh:example/dashboard#3',1)""")
        self.con.execute("INSERT INTO runs(ticket_gid,repo,worktree_path,state,ws_comment,updated_at) "
                         "VALUES ('legacy','dashboard',?,'active','BLOCKED: 예전 메모','2026-11-28T10:00:00+00:00')", (str(self.root),))
        storage_records.event(self.con, "reply", "T-1: BLOCKED answered", "legacy")
        self.con.commit()
        _, data = self.history("legacy")
        anchor = data["current_block"]["record_id"]
        self.assertIn("예전 메모", [r["text"] for r in data["timeline"] if r["id"] == anchor])
        self.assertIn("저장된 답장", [r["text"] for r in data["timeline"]])
        self.assertEqual(self.call("POST", "/api/reply", {"ticket": "legacy", "text": ""})[0], 200)
        _, data = self.history("legacy")
        self.assertEqual(data["current_block"]["record_id"], anchor)
        self.assertIn("저장된 답장", [r["text"] for r in data["timeline"]])

        self.con.execute("UPDATE runs SET ws_comment='blocked: 다음 질문' WHERE ticket_gid='legacy'")
        self.con.commit()
        next_anchor = self.history("legacy")[1]["current_block"]["record_id"]
        self.assertNotEqual(next_anchor, anchor)
        self.assertEqual(self.call("POST", "/api/reply", {"ticket": "legacy", "text": "다음 답장"})[0], 200)
        _, data = self.history("legacy")
        self.assertEqual(data["current_block"]["record_id"], next_anchor)
        self.assertEqual({r["id"] for r in data["timeline"] if r["kind"] == "block"}, {anchor, next_anchor})

        _, data = self.history("config")
        current = data["current_block"]
        self.assertTrue(current["configuration_error"])
        self.assertFalse(current["can_reply"])
        [config_record] = data["timeline"]
        self.assertEqual((config_record["id"], config_record["text"]), (current["record_id"], "관계 설정이 비었어요"))
        _, data = self.history("gh:example/dashboard#4")
        self.assertTrue(data["current_block"]["configuration_error"])
        self.assertIn("staging 머지", data["timeline"][0]["text"])

    def test_ticket_history_orders_same_second_instructions_before_worktree_and_legacy_block(self):
        gid = "same-second"
        stamp = "2026-11-29T12:00:00+00:00"
        with self.con, mock.patch("ticket_pilot.storage.records.now", return_value=stamp):
            self.con.execute("""INSERT INTO tickets(gid,key,repo_override,stage,notes,first_seen)
                                VALUES (?,'T-1','dashboard','blocked','작업 지시',?)""", (gid, stamp))
            self.con.execute("""INSERT INTO runs(ticket_gid,repo,worktree_name,created_at)
                                VALUES (?,'dashboard','t-1',?)""", (gid, stamp))
            # Older notifications have no linked event to give them an insertion order.
            self.con.execute("""INSERT INTO notifications(ts,kind,ticket_gid,body)
                                VALUES (?,'blocked',?,'질문')""", (stamp, gid))
            storage_records.event(self.con, "stage", "T-1: in_progress -> blocked", gid)
        code, data = self.history(gid)
        self.assertEqual(code, 200)
        self.assertEqual([r["at"] for r in data["timeline"]], [stamp] * 4)
        self.assertEqual([r["kind"] for r in data["timeline"]], ["instruction", "run", "block", "stage"])

    def test_ticket_history_keeps_staging_errors_after_configuration_saves(self):
        gid = "gh:example/dashboard#4"
        stamp = "2026-11-29T12:00:00+00:00"
        later = "2026-11-29T12:10:00+00:00"
        # Simulate an existing blocked ticket that predates configuration history.
        with self.con:
            self.con.execute("""INSERT INTO tickets(gid,key,repo_override,stage,has_tag,parent_gid,in_milestone,notes,first_seen,last_seen)
                                VALUES (?,'T-4','dashboard','needs_staging',1,'gh:example/dashboard#3',1,'작업 지시',?,?)""",
                             (gid, stamp, stamp))

        def configure(deploy):
            self.assertEqual(self.call("POST", "/api/config", {"scope": "repo.dashboard", "value": {
                "path": str(self.root), "github": "example/dashboard", "deploy": deploy,
            }})[0], 200)

        valid = {"modes": ["staging"], "staging": {"branch": "staging"}, "prod": {"branch": "main"}}
        with mock.patch("ticket_pilot.storage.records.now", return_value=stamp):
            configure(valid)
            with self.con:
                pipeline.restage(self.con)
        code, data = self.history(gid)
        self.assertEqual((code, data["ticket"]["stage"], data["current_block"]), (200, "queued", None))
        self.assertEqual([r["kind"] for r in data["timeline"]], ["instruction", "configuration", "stage"])
        first = data["timeline"][1]
        self.assertEqual(first["at"], stamp)
        self.assertIn("staging 머지", first["text"])

        configure({"modes": ["direct"], "prod": {"branch": "main"}})
        with self.con, mock.patch("ticket_pilot.storage.records.now", return_value=later):
            pipeline.restage(self.con)
            pipeline.restage(self.con)
        code, data = self.history(gid)
        self.assertEqual(code, 200)
        first_again, second = [r for r in data["timeline"] if r["kind"] == "configuration"]
        self.assertEqual(first_again, first)
        self.assertEqual((second["text"], second["at"]), (first["text"], later))
        self.assertNotEqual(first["id"], second["id"])
        self.assertEqual(data["current_block"], {"record_id": second["id"], "configuration_error": True,
                                                 "reply_pending": False, "can_reply": False})

    def test_ticket_history_results_and_user_facing_text_only(self):
        gid = "gh:example/dashboard#1"
        log = self.root / "agent.log"
        log.write_text("full-runtime-output")
        Path(f"{log}.last").write_text('Retained agent message\nSECRET_TOKEN=env-value\n'
                                      '{"AWS_ACCESS_KEY_ID": "json-env-value"}\nexport TOKEN="multi-line\nsecond-line"\n'
                                      'DefaultEndpointsProtocol=https;AccountName=fixture;AccountKey=fixture-account-key\n')
        Path(f"{log}.exit").write_text("0")
        self.con.execute("INSERT INTO tickets(gid,key,repo_override,stage) VALUES (?,'DEMO-1','dashboard','blocked')", (gid,))
        pr = "https://github.com/example/dashboard/pull/8"
        self.con.execute("INSERT INTO prs(url,ticket_gid,title,state) VALUES (?,?,'Update docs','OPEN')", (pr, gid))
        self.con.execute("INSERT INTO checks(pr_url,ticket_gid,name,status,cmd,log_path) VALUES (?,?, 'unit','fail','private-cmd','private-path')", (pr, gid))
        self.con.executemany("INSERT INTO reviews(pr_url,ticket_gid,summary,body,source) VALUES (?,?,?,?,?)", [
            (pr, gid, "Checks failed", "private-check-tail", "check"), (pr, gid, "Review passed", "review details", None),
        ])
        self.con.execute("INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at,finished_at) VALUES (?,'work',?,1,2)", (str(log), gid))
        storage_records.event(self.con, "error", "private-exception", gid)
        storage_records.event(self.con, "stage", "out-of-scope-ticket", "other")
        for cause, msg, q in (
            ("agent_timeout", "job: BLOCKED: mixed-legacy-output",
             f"BLOCKED: mixed-legacy-output\n(agent stopped after 1 min (agent_max_min) without marking the PR ready; log {log})"),
            ("agent_exit", "job: BLOCKED: question", "BLOCKED: question"),
            ("rework_cap", "PR #8 still needs changes -> asked the owner", "BLOCKED: 계속 / 방향 변경 / 그만두기?"),
        ):
            if cause == "agent_timeout":  # older rows have no explicit event-to-question link
                storage_records.event(self.con, cause, msg, gid)
                notifications.blocked(self.con, gid, q, "dashboard")
            else:
                block_id = notifications.blocked(self.con, gid, q, "dashboard")
                storage_records.event(self.con, cause, msg, gid, block_id=block_id)
        self.con.commit()
        write_brief(self.root, gid, "# DEMO-1: Sample\n\n## Ticket\nTask and saved source comments\n"
                                    "## Where you are\nprivate-agent-prompt\n")
        with mock.patch.object(ticket_history, "ROOT", self.root), mock.patch.object(runner, "LOGS", self.root):
            code, data = self.history()
        self.assertEqual(code, 200)
        rows = data["timeline"]
        self.assertEqual([r["data"]["cause"] for r in rows if r["kind"] == "block"], ["agent_timeout", "agent_exit", "rework_cap"])
        self.assertTrue({"pr", "check", "review", "execution", "agent_message", "instruction"} <= {r["kind"] for r in rows})
        self.assertEqual(next(r["data"]["exit_code"] for r in rows if r["kind"] == "execution"), 0)
        payload = json.dumps(data)
        for allowed in ("Retained agent message", "review details", "Task and saved source comments"):
            self.assertIn(allowed, payload)
        for hidden in ("full-runtime-output", "mixed-legacy-output", "env-value", "second-line", "fixture-account-key", "private-",
                       "out-of-scope-ticket", str(log), "SECRET_TOKEN"):
            self.assertNotIn(hidden, payload)

    def test_ticket_runner_keeps_claude_answer_separate_from_runtime_output(self):
        popen = subprocess.Popen

        def run_wrapper(*args, **kwargs):
            process = popen(*args, **kwargs)
            process.wait(timeout=5)
            return process

        with mock.patch.object(runner, "LOGS", self.root), mock.patch.object(
            runner, "command", return_value=["sh", "-c", "echo 'agent answer'; echo 'stderr' >&2; exit 7"],
        ), mock.patch.object(runner, "gh_env", side_effect=lambda env, **_: env), mock.patch(
            "ticket_pilot.accounts.agent_env", return_value={},
        ), mock.patch.object(subprocess, "Popen", side_effect=run_wrapper):
            handle = runner.launch(str(self.root), "question", "ticket", setup="echo setup", agent={"tool": "claude"}, capture_final=True)
        self.assertEqual(runner.last_message(handle, final_only=True), "agent answer")
        self.assertEqual(runner.agent_state(handle), (False, 7))
        self.assertIn("stderr", runner.log_path(handle).read_text())

    def test_legacy_claude_exit_recovers_only_assistant_text(self):
        log = self.root / "old.log"
        log.write_text("--- agent\nmixed process output")
        folder = self.root / "claude-config" / "projects" / "old-project"
        folder.mkdir(parents=True)
        Path(f"{log}.json").write_text(json.dumps({"agent": "claude", "cwd": str(self.root), "session": "old-session",
                                                   "started": 1, "transcript_home": str(folder.parent.parent)}))
        transcript = folder / "old-session.jsonl"
        records = [
            {"type": "assistant", "timestamp": "2026-11-01T00:00:00Z", "message": {
                "content": [{"type": "text", "text": "Which table?"}, {"type": "tool_use", "input": "private-command"}]}},
            {"type": "assistant", "timestamp": "2026-11-02T00:00:00Z", "message": {
                "content": [{"type": "text", "text": "Resumed later"}]}},
        ]
        transcript.write_text("".join(json.dumps(record) + "\n" for record in records))
        end = datetime.fromisoformat("2026-11-01T00:00:03Z").timestamp()
        handle = f"789 {log}"
        self.assertEqual(runner.last_message(handle, final_only=True), "")
        self.assertEqual(runner.last_message(handle, final_only=True, end=end), "Which table?")
        marker = Path(f"{log}.exit")
        marker.write_text("1")
        os.utime(marker, (end, end))
        self.assertEqual(runner.last_message(handle, final_only=True), "Which table?")
        transcript.unlink()
        self.assertEqual(runner.last_message(handle, final_only=True), "")

    def test_ticket_history_recovers_legacy_claude_messages(self):
        logs = self.root / "agents"
        logs.mkdir()
        config_dir = self.root / "claude"
        folder = config_dir / "projects" / "old-project"
        folder.mkdir(parents=True)
        start = datetime.fromisoformat("2026-11-01T00:00:00Z").timestamp()
        self.con.executemany("INSERT INTO tickets(gid,key,repo_override,stage) VALUES (?,?,'dashboard','blocked')",
                             [("legacy", "T-1"), ("memo", "T-2"), ("timeout", "T-3"), ("unknown", "T-4")])

        def saved_run(log, answer):
            log.write_text("private-runtime-output")
            Path(f"{log}.json").write_text(json.dumps({"agent": "claude", "cwd": str(self.root), "session": log.stem,
                                                       "started": start, "transcript_home": str(config_dir)}))
            records = [
                {"type": "user", "timestamp": "2026-11-01T00:00:00Z", "message": {
                    "content": [{"type": "text", "text": "private-user-prompt"}]}},
                {"type": "assistant", "timestamp": "2026-11-01T00:00:01Z", "message": {
                    "content": [{"type": "text", "text": answer}, {"type": "tool_use", "input": "private-command"}]}},
                {"type": "assistant", "isSidechain": True, "timestamp": "2026-11-01T00:00:02Z", "message": {
                    "content": [{"type": "text", "text": "private-subagent"}]}},
                {"type": "assistant", "timestamp": "2026-11-02T00:00:00Z", "message": {
                    "content": [{"type": "text", "text": "private-after-run"}]}},
            ]
            transcript = folder / f"{log.stem}.jsonl"
            transcript.write_text("".join(json.dumps(record) + "\n" for record in records))
            return transcript

        reason = "agent exited (code 1) without marking the PR ready"
        blocked_log, message_log, memo_log = (logs / f"{name}.log" for name in ("blocked", "message", "memo"))
        blocked_transcript = saved_run(blocked_log, "Which table?")
        message_transcript = saved_run(message_log, "Earlier execution answer\nSECRET_TOKEN=private-secret")
        saved_run(memo_log, "Which column?")
        marker = Path(f"{memo_log}.exit")
        marker.write_text("1")
        os.utime(marker, (start + 2, start + 2))
        timeout_log = logs / "timeout.log"
        saved_run(timeout_log, "Retry the first check?")
        unknown_log = logs / "unbounded.log"
        saved_run(unknown_log, "private-unbounded-answer")
        unknown_message_log = logs / "unbounded-message.log"
        saved_run(unknown_message_log, "private-unbounded-execution")
        foreign_log = self.root / "foreign.log"
        saved_run(foreign_log, "private-outside-log")
        alias_log = logs / "alias.log"
        Path(f"{alias_log}.json").symlink_to(Path(f"{foreign_log}.json"))
        linked_log = logs / "linked.log"
        linked_transcript = saved_run(linked_log, "private-linked-transcript")
        linked_transcript.rename(self.root / linked_transcript.name)
        linked_transcript.symlink_to(self.root / linked_transcript.name)
        storage_records.event(self.con, "agent_exit", "old-job: BLOCKED: private-mixed-log", "legacy")
        exit_event = self.con.execute("SELECT last_insert_rowid()").fetchone()[0]
        notifications.blocked(self.con, "legacy", f"BLOCKED: private-mixed-log\n({reason}; log {blocked_log})", "dashboard")
        self.con.executemany("""INSERT INTO metric_agent_runs(log,kind,ticket_gid,exit_event,started_at,finished_at)
                                VALUES (?,'work','legacy',?,?,?)""",
                             [(str(log), exit_event if log == blocked_log else None, start, start + 2)
                              for log in (blocked_log, message_log, foreign_log, alias_log, linked_log)])
        self.con.execute("INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at) VALUES (?,'work','unknown',?)",
                         (str(unknown_message_log), start))
        timeout_reason = "agent stopped after 1 min (agent_max_min) without marking the PR ready"
        timeout_memo = f"BLOCKED: private-timeout-log\n({timeout_reason}; log {timeout_log})"
        ended_at = "2026-11-01T00:01:00+00:00"
        self.con.execute("INSERT INTO events(ts,kind,ticket_gid,message) VALUES (?,'agent_timeout','timeout',?)",
                         (ended_at, "old-job: BLOCKED: private-timeout-log"))
        notifications.blocked(self.con, "timeout", timeout_memo, "dashboard", ts=ended_at)
        self.con.executemany("""INSERT INTO runs(ticket_gid,repo,terminal,state,ws_comment,updated_at)
                                VALUES (?,'dashboard',?,'active',?,'2026-11-03T00:00:00+00:00')""", [
            ("memo", f"789 {memo_log}", f"BLOCKED: private-memo-log\n({reason}; log {memo_log})"),
            ("timeout", f"790 {timeout_log}", timeout_memo),
            ("unknown", f"791 {unknown_log}", f"BLOCKED: private-unknown-log\n({reason}; log {unknown_log})"),
        ])
        self.con.commit()

        with mock.patch.object(runner, "LOGS", logs):
            code, data = self.history("legacy")
            self.assertEqual(code, 200)
            self.assertEqual([r["text"] for r in data["timeline"] if r["kind"] == "block"], [f"Which table?\n{reason}"])
            self.assertEqual([r["text"] for r in data["timeline"] if r["kind"] == "agent_message"],
                             ["Earlier execution answer\n[redacted]"])
            self.assertNotIn("private-", json.dumps(data))
            code, data = self.history("memo")
            self.assertEqual(code, 200)
            self.assertEqual([r["text"] for r in data["timeline"] if r["category"] == "message"], [f"Which column?\n{reason}"])
            record_id = data["current_block"]["record_id"]
            self.assertEqual(self.call("POST", "/api/reply", {"ticket": "memo", "text": "Use the first column"})[0], 200)
            data = self.history("memo")[1]
            self.assertEqual(data["current_block"]["record_id"], record_id)
            self.assertEqual([r["text"] for r in data["timeline"] if r["kind"] == "block"], [f"Which column?\n{reason}"])
            data = self.history("timeout")[1]
            self.assertEqual([r["text"] for r in data["timeline"] if r["category"] == "message"],
                             [f"Retry the first check?\n{timeout_reason}"])
            data = self.history("unknown")[1]
            self.assertEqual([r["text"] for r in data["timeline"] if r["category"] == "message"], [reason])
            self.assertEqual(sum(r["kind"] == "execution" for r in data["timeline"]), 2)
            self.assertEqual(self.call("POST", "/api/reply", {"ticket": "unknown", "text": "Continue"})[0], 200)
            data = self.history("unknown")[1]
            self.assertEqual([r["text"] for r in data["timeline"] if r["kind"] == "block"], [reason])
            blocked_transcript.unlink()
            message_transcript.unlink()
            data = self.history("legacy")[1]
            self.assertEqual([r["text"] for r in data["timeline"] if r["category"] == "message"], [reason])

    def test_ticket_history_recovers_codex_final_answer_only(self):
        logs = self.root / "agents"
        logs.mkdir()
        codex_home = self.root / "codex"
        start = datetime.fromisoformat("2026-11-01T00:00:00Z").timestamp()
        reason = "agent exited (code 1) without marking the PR ready"
        self.con.executemany("INSERT INTO tickets(gid,key,repo_override,stage) VALUES (?,?,'dashboard','blocked')",
                             [("done", "T-1"), ("stopped", "T-2")])

        def saved_run(gid, sid, records):
            log = logs / f"{gid}.log"
            # setup output quotes another id; the CLI header follows the wrapper's agent marker
            mark = "0123456789abcdef"
            log.write_text(f"--- worktree setup ({mark})\nsession id: {'f' * 8}-0000-0000-0000-{'0' * 12}\n" + "x\n" * 12000
                           + f"--- agent ({mark})\nOpenAI Codex v0.172.0\n--------\nmodel: m\nsession id: {sid}\n--------\n")
            Path(f"{log}.json").write_text(json.dumps({"agent": "codex", "cwd": str(self.root), "session": None,
                                                       "started": start, "transcript_home": str(codex_home)}))
            folder = codex_home / "sessions" / "2026" / "11" / "01"
            folder.mkdir(parents=True, exist_ok=True)
            (folder / f"rollout-2026-11-01T00-00-00-{sid}.jsonl").write_text("".join(json.dumps(r) + "\n" for r in [
                {"type": "session_meta", "timestamp": "2026-11-01T00:00:00Z", "payload": {"id": sid}},
                *({"type": "response_item", "timestamp": f"2026-11-01T00:00:0{i + 1}Z", "payload": {
                    "type": "message", "role": "assistant", "phase": phase,
                    "content": [{"type": "output_text", "text": text}]}} for i, (phase, text) in enumerate(records))]))
            storage_records.event(self.con, "agent_exit", "job: BLOCKED: mixed log", gid)
            exit_event = self.con.execute("SELECT last_insert_rowid()").fetchone()[0]
            notifications.blocked(self.con, gid, f"BLOCKED: mixed log\n({reason}; log {log})", "dashboard")
            self.con.execute("""INSERT INTO metric_agent_runs(log,kind,ticket_gid,exit_event,started_at,finished_at)
                                VALUES (?,'work',?,?,?,?)""", (str(log), gid, exit_event, start, start + 5))

        saved_run("done", "01a22acf-8923-7d83-99f5-8adf0a5de93e",
                  [("commentary", "Checking the schema"), ("final_answer", "Which table?")])
        saved_run("stopped", "01a22acf-8923-7d83-99f5-8adf0a5de93f", [("commentary", "Checking the schema")])
        self.con.commit()
        with mock.patch.object(runner, "LOGS", logs):
            for gid, text in (("done", f"Which table?\n{reason}"), ("stopped", reason)):
                code, data = self.history(gid)
                self.assertEqual(code, 200)
                self.assertEqual([r["text"] for r in data["timeline"] if r["category"] == "message"], [text])
                self.assertNotIn("Checking the schema", json.dumps(data))

    def test_callbacks_static_assets_and_downloads(self):
        dist = self.root / "web" / "dist"
        self.assertEqual(self.call("GET", "/")[0], 503)
        (dist / "assets").mkdir(parents=True)
        (dist / "index.html").write_bytes(b"<html>dashboard</html>")
        (dist / "assets" / "app.js").write_bytes(b"console.log('dashboard');")
        (dist.parent / "private.txt").write_bytes(b"outside")
        for path in ("/", "/notion/callback?code=fixture&state=fixture", "/../private.txt"):
            code, raw, headers = self.call("GET", path)
            self.assertEqual((code, raw, headers["Cache-Control"]), (200, b"<html>dashboard</html>", "no-store"))
        code, raw, headers = self.call("GET", "/assets/app.js?v=1")
        self.assertEqual((code, raw), (200, b"console.log('dashboard');"))
        self.assertIn("immutable", headers["Cache-Control"])

        code, data, headers = self.call("GET", "/api/config/export")
        self.assertEqual((code, data), (200, config.export()))
        self.assertTrue(headers["Content-Disposition"].startswith('attachment; filename="ticket-pilot-config-'))
        self.assertEqual(headers["Cache-Control"], "no-store")

        ident = self.call("POST", "/api/chat/new", {"project": "demo"})[1]["id"]
        directory = chat._dir(ident)
        directory.mkdir(parents=True)
        for filename, content_type, disposition in (
            ("key-note.txt", "text/plain; charset=utf-8", "inline"),
            ("key-그림.svg", "application/octet-stream", "attachment"),
            ("key-index.html", "application/octet-stream", "attachment"),
            ("key-report.htm", "application/octet-stream", "attachment"),
        ):
            with self.subTest(filename=filename):
                (directory / filename).write_bytes(b"attachment bytes")
                code, data, headers = self.call("GET", "/api/chat/file?" + urlencode({"id": ident, "name": filename}))
                self.assertEqual((code, data), (200, b"attachment bytes"))
                self.assertEqual(headers["Content-Type"], content_type)
                self.assertTrue(headers["Content-Disposition"].startswith(f"{disposition}; filename*=UTF-8''"))
                self.assertEqual(headers["X-Content-Type-Options"], "nosniff")
                self.assertEqual(headers["Cache-Control"], "private, max-age=86400")
        self.assertEqual(self.call("GET", f"/api/chat/file?id={ident}&name=../private.txt")[0], 404)

    def test_docker_probe_precedes_maintenance_and_session_gate(self):
        with mock.patch.dict(os.environ, TP_MODE="docker"), mock.patch.object(server.DU, "maintenance", return_value=True):
            self.assertEqual(self.call("GET", "/api/update/health")[:2], (503, {"ready": False}))
            dist = self.root / "web" / "dist"
            dist.mkdir(parents=True)
            (dist / "index.html").touch()
            self.assertEqual(self.call("GET", "/api/update/health")[:2], (200, {"ready": True}))
            self.assertEqual(self.call("GET", "/api/update/health?unused=1")[0], 503)
            self.assertEqual(self.call("GET", "/api/lan/me")[0], 503)
            self.assertEqual(self.call("POST", "/api/lan/login", {})[0], 503)

    def test_actor_stays_through_event_and_clears_after_each_request(self):
        self.assertEqual(self.call("GET", "/api/lan/me")[1]["actor"], "Owner")
        self.assertIsNone(self.actors.get(timeout=2))
        self.assertEqual(self.call("POST", "/api/view", {"tab": "board"})[0], 200)
        self.assertIsNone(self.actors.get(timeout=2))
        self.assertEqual(self.call("POST", "/api/assign", {})[0], 500)
        self.assertIsNone(self.actors.get(timeout=2))
        self.assertEqual(self.call("POST", "/api/view", {"tab": "board"}, Origin="https://other.example")[0], 403)
        self.assertIsNone(self.actors.get(timeout=2))
        row = self.con.execute("SELECT message, actor FROM events WHERE kind='view'").fetchone()
        self.assertEqual(tuple(row), ("board", "Owner"))

    def test_project_reply_only_changes_the_displayed_block(self):
        from importlib.util import find_spec

        from ticket_pilot import notifications

        if find_spec("ticket_pilot.ticket_history") is None:
            self.skipTest("requires the ticket history API (TOOTHPASTE-91)")

        gid = "gh:example/dashboard#7"
        self.con.execute("INSERT INTO tickets(gid,key,name,repo_override,stage) VALUES (?,?,?,'dashboard','blocked')",
                         (gid, "DEMO-7", "Question"))
        self.con.execute("""INSERT INTO runs(ticket_gid,repo,worktree_name,worktree_path,state,ws_status)
                            VALUES (?,'dashboard','demo-7',?,'active','todo')""", (gid, str(self.root)))

        def block(question):
            comment = f"BLOCKED: {question}"
            with self.con:
                self.con.execute("UPDATE runs SET ws_comment=? WHERE ticket_gid=?", (comment, gid))
                notifications.blocked(self.con, gid, comment, "dashboard")

        def current_block():
            query = urlencode({"project": "demo", "ticket": gid})
            status, data, _ = self.call("GET", f"/api/tickets/history?{query}")
            self.assertEqual(status, 200)
            return data["current_block"]

        def reply(record, text, project="demo"):
            return self.call("POST", "/api/reply", {
                "project": project, "ticket": gid, "record_id": record, "text": text,
            })[0]

        def pending():
            return self.con.execute("SELECT reply FROM tickets WHERE gid=?", (gid,)).fetchone()["reply"]

        block("Which table?")
        first = current_block()["record_id"]
        block("Which field?")
        self.assertEqual(reply(first, "Answer to the first question"), 409)
        self.assertIsNone(pending())

        second = current_block()["record_id"]
        self.assertNotEqual(first, second)
        self.assertEqual(reply(second, "Answer to the second question"), 200)
        self.assertEqual(reply(first, ""), 409)
        self.assertEqual(pending(), "Answer to the second question")

        with self.con:
            self.con.execute("UPDATE tickets SET milestone_error='Check the milestone settings' WHERE gid=?", (gid,))
        configuration = current_block()
        self.assertTrue(configuration["configuration_error"])
        self.assertTrue(configuration["reply_pending"])
        self.assertFalse(configuration["can_reply"])
        self.assertNotEqual(configuration["record_id"], second)
        self.assertEqual(reply(second, "A new answer while settings are broken"), 409)
        self.assertEqual(reply(configuration["record_id"], ""), 409)
        self.assertEqual(reply(first, ""), 409)
        self.assertEqual(reply(second, "", project="other"), 409)
        self.assertEqual(pending(), "Answer to the second question")
        self.assertEqual(reply(second, ""), 200)
        self.assertIsNone(pending())
        self.assertFalse(current_block()["reply_pending"])
        self.assertEqual(reply(second, ""), 409)

        with self.con:
            self.con.execute("UPDATE tickets SET milestone_error=NULL WHERE gid=?", (gid,))
        self.assertEqual(current_block()["record_id"], second)
        self.assertEqual(reply(second, "Answer after fixing the settings"), 200)
        self.assertEqual(reply(second, ""), 200)
        self.assertIsNone(pending())

        self.assertEqual(reply(None, "Missing identity"), 400)
        with self.con:
            self.con.execute("UPDATE tickets SET stage='in_progress' WHERE gid=?", (gid,))
        self.assertEqual(reply(second, "Already resolved"), 409)
        self.assertIsNone(pending())

    def test_project_reply_cancels_legacy_answers_during_configuration_error(self):
        from importlib.util import find_spec

        if find_spec("ticket_pilot.ticket_history") is None:
            self.skipTest("requires the ticket history API (TOOTHPASTE-91)")

        for gid, has_event in (("legacy-event", True), ("legacy-no-event", False)):
            with self.subTest(gid=gid):
                with self.con:
                    self.con.execute("""INSERT INTO tickets(gid,key,repo_override,stage,milestone_error,reply)
                                        VALUES (?,?,'dashboard','blocked','Check settings','Legacy answer')""", (gid, gid))
                    self.con.execute("""INSERT INTO runs(ticket_gid,repo,worktree_path,state,ws_comment)
                                        VALUES (?,'dashboard',?,'active','BLOCKED: Which table?')""", (gid, str(self.root)))
                    if has_event:
                        storage_records.event(self.con, "reply", f"{gid}: BLOCKED answered", gid)

                query = urlencode({"project": "demo", "ticket": gid})
                status, data, _ = self.call("GET", f"/api/tickets/history?{query}")
                self.assertEqual(status, 200)
                [entry] = [row for row in data["timeline"] if row["kind"] == "reply"]
                record = entry["data"].get("block_id") or entry["id"]
                self.assertEqual(self.call("POST", "/api/reply", {
                    "project": "demo", "ticket": gid, "record_id": record, "text": "",
                })[:2], (200, {"ok": True}))
                self.assertIsNone(self.con.execute("SELECT reply FROM tickets WHERE gid=?", (gid,)).fetchone()["reply"])

    def test_config_is_lightweight_and_split_endpoints_serve_lazy_data(self):
        from ticket_pilot import antigravity

        (self.root / "REVIEW.md").write_text("# review\n")
        config.update("repo.dashboard", {
            "path": str(self.root), "github": "example/dashboard",
            "checks": [{"name": "lint", "cmd": "true"}], "links": [],
        }, actor="tester")
        config.update("global", {"max_active_runs": 4}, actor="tester")

        with mock.patch.object(config, "codex_models", side_effect=AssertionError("config called codex_models")), \
                mock.patch.object(antigravity, "account", side_effect=AssertionError("config called agy account")), \
                mock.patch.object(config, "base_ref", side_effect=AssertionError("config called base_ref")):
            code, data, _ = self.call("GET", "/api/config")
        self.assertEqual(code, 200)
        self.assertIn("config", data)
        self.assertIn("check_runs", data)
        for omitted in ("agent_models", "repo_info", "history"):
            self.assertNotIn(omitted, data)

        # /api/config/repo-info
        with mock.patch.object(config, "base_ref", return_value="origin/staging") as mocked_base:
            code, info, _ = self.call("GET", "/api/config/repo-info?repo=dashboard")
        self.assertEqual((code, info), (200, {
            "repo": "dashboard", "path_ok": True, "review_md": True, "base_ref": "origin/staging", "workflows": [],
        }))
        mocked_base.assert_called_once_with("dashboard")
        self.assertEqual(self.call("GET", "/api/config/repo-info?repo=missing")[0], 404)
        self.assertEqual(self.call("GET", "/api/config/repo-info?repo=")[0], 400)

        # /api/config/agent-models (cached and refreshable)
        codex_calls = []
        def fake_codex(*, refresh=False):
            codex_calls.append(refresh)
            return [{"id": f"gpt-test-{len(codex_calls)}", "name": "GPT Test", "efforts": ["high"], "default_effort": "high"}]

        with mock.patch.object(config, "codex_models", side_effect=fake_codex), \
                mock.patch.object(config.shutil, "which", return_value="/bin/agy"), \
                mock.patch.object(antigravity, "account", return_value={
                    "models": [{"id": "gemini-4-neon-high", "name": "Neon", "efforts": ["high"], "default_effort": "high"}],
                    "neon_reason": None,
                }) as agy_mock:
            code, first, _ = self.call("GET", "/api/config/agent-models")
            self.assertEqual(code, 200)
            self.assertEqual(first["agent_models"]["codex"][0]["id"], "gpt-test-1")
            self.assertEqual(first["agent_models"]["agy"][0]["id"], "gemini-4-neon-high")
            self.assertTrue(first["agent_models"]["claude"])
            self.assertEqual(codex_calls, [False])
            agy_mock.assert_called_with("/bin/agy", refresh=False)

            code, refreshed, _ = self.call("GET", "/api/config/agent-models?refresh=1")
            self.assertEqual(code, 200)
            self.assertEqual(refreshed["agent_models"]["codex"][0]["id"], "gpt-test-2")
            self.assertEqual(codex_calls, [False, True])
            agy_mock.assert_called_with("/bin/agy", refresh=True)

        # /api/config/history with optional scope and limit
        code, all_hist, _ = self.call("GET", "/api/config/history")
        self.assertEqual(code, 200)
        self.assertGreaterEqual(len(all_hist["rows"]), 2)
        code, scoped, _ = self.call("GET", "/api/config/history?scope=global&limit=1")
        self.assertEqual(code, 200)
        self.assertEqual(len(scoped["rows"]), 1)
        self.assertEqual(scoped["rows"][0]["scope"], "global")
        code, multi, _ = self.call("GET", "/api/config/history?scope=global&scope=dashboard")
        self.assertEqual(code, 200)
        self.assertEqual({r["scope"] for r in multi["rows"]}, {"global", "dashboard"})
        self.assertEqual(self.call("GET", "/api/config/history?limit=bad")[0], 400)

    def _open_stream(self, port=None, **headers):
        conn = http.client.HTTPConnection("127.0.0.1", port or self.srv.server_port, timeout=5)
        self.addCleanup(conn.close)
        conn.request("GET", "/api/stream", None, headers)
        resp = conn.getresponse()
        self.addCleanup(resp.close)
        return conn, resp

    @staticmethod
    def _read_sse_frame(resp):
        event = None
        data = None
        comments = []
        while True:
            line = resp.fp.readline()
            if not line:
                return None, None, comments
            text = line.decode("utf-8", errors="replace").rstrip("\r\n")
            if text == "":
                if event is not None or data is not None or comments:
                    return event or "message", data, comments
                continue
            if text.startswith(":"):
                comments.append(text)
            elif text.startswith("event:"):
                event = text[6:].strip()
            elif text.startswith("data:"):
                raw = text[5:].strip()
                data = json.loads(raw) if raw else None

    def test_sse_stream_pushes_topic_updates_and_ignores_view_events(self):
        conn, resp = self._open_stream()
        self.assertEqual(resp.status, 200)
        self.assertTrue(resp.getheader("Content-Type", "").startswith("text/event-stream"))
        self.assertEqual(resp.getheader("Cache-Control"), "no-cache")

        ev, data, _ = self._read_sse_frame(resp)
        self.assertEqual(ev, "ready")
        self.assertEqual(data["topics"], list(stream.TOPICS))

        # External DB ticket transition pushes "state" promptly (well below old polling).
        self.con.execute(
            "INSERT INTO tickets(gid, key, name, project_gid, assigned, completed, stage) "
            "VALUES('t1', 'DASH-1', 'Test ticket', 'p1', 1, 0, 'queued')"
        )
        self.con.execute(
            "INSERT INTO prs(url, ticket_gid, repo, number, state) "
            "VALUES('https://github.com/example/dashboard/pull/1', 't1', 'dashboard', 1, 'OPEN')"
        )
        self.con.commit()
        t0 = time.monotonic()
        ev, data, _ = self._read_sse_frame(resp)
        elapsed = time.monotonic() - t0
        self.assertEqual(ev, "update")
        self.assertIn("state", data["topics"])
        self.assertLess(elapsed, 2.0)

        # Tab view events (POST /api/view) must not trigger monitoring/state updates;
        # a subsequent non-view event arrives as the next update without view noise.
        self.assertEqual(self.call("POST", "/api/view", {"tab": "board"})[:2], (200, {"ok": True}))
        time.sleep(0.25)
        storage_records.event(self.con, "tick", "background tick completed")
        self.con.commit()
        ev, data, _ = self._read_sse_frame(resp)
        self.assertEqual(ev, "update")
        self.assertEqual(data["topics"], ["monitoring"])

        # A review insert affects both state and monitoring.
        self.con.execute(
            "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, summary) "
            "VALUES('https://github.com/example/dashboard/pull/1', 't1', 'abc', 'approve', 'ok')"
        )
        self.con.commit()
        ev, data, _ = self._read_sse_frame(resp)
        self.assertEqual(ev, "update")
        self.assertEqual(set(data["topics"]), {"state", "monitoring"})

        # A notification insert affects projects and chat.
        notifications.add(self.con, "review", "DASH-1", "approved", "#board", "t1")
        self.con.commit()
        ev, data, _ = self._read_sse_frame(resp)
        self.assertEqual(ev, "update")
        self.assertEqual(set(data["topics"]), {"projects", "chat"})

        # In-process POST mutation pushes immediately.
        t1 = time.monotonic()
        self.assertEqual(self.call("POST", "/api/skip", {"ticket": "t1", "skip": True})[:2], (200, {"ok": True}))
        ev, data, _ = self._read_sse_frame(resp)
        self.assertEqual(ev, "update")
        self.assertIn("state", data["topics"])
        self.assertLess(time.monotonic() - t1, 2.0)

    def test_sse_stream_automations_topic_and_routine_notifications(self):
        conn, resp = self._open_stream()
        self.assertEqual(resp.status, 200)
        ev, data, _ = self._read_sse_frame(resp)
        self.assertEqual(ev, "ready")
        self.assertIn("automations", data["topics"])

        ts = "2026-10-21T09:00:00+00:00"
        self.con.execute(
            """INSERT INTO routines
               (id, name, description, enabled, schedule_kind, schedule_spec, timezone,
                prompt, timeout_min, notify_mode, created_at, updated_at)
               VALUES (?,?,?,?,?,?,?,?,?,?,?,?)""",
            ("r_sse", "SSE 루틴", "", 1, "interval", '{"every_min":30}', "Asia/Seoul",
             "점검", 30, "always", ts, ts),
        )
        self.con.commit()
        ev, data, _ = self._read_sse_frame(resp)
        self.assertEqual(ev, "update")
        self.assertIn("automations", data["topics"])

        run_id = self.con.execute(
            "INSERT INTO routine_runs(routine_id, trigger, status, started_at) VALUES (?,?,?,?)",
            ("r_sse", "manual", "running", ts),
        ).lastrowid
        self.con.commit()
        ev, data, _ = self._read_sse_frame(resp)
        self.assertEqual(ev, "update")
        self.assertIn("automations", data["topics"])

        self.con.execute(
            "UPDATE routine_runs SET status='completed', finished_at=?, summary='이상 없음' WHERE id=?",
            ("2026-10-21T09:01:00+00:00", run_id),
        )
        self.con.commit()
        ev, data, _ = self._read_sse_frame(resp)
        self.assertEqual(ev, "update")
        self.assertIn("automations", data["topics"])

        self.con.execute(
            "INSERT INTO routine_builder_chats(id, routine_id, title, created_at, updated_at) VALUES (?,?,?,?,?)",
            ("rb_sse", "r_sse", "빌더 대화", ts, ts),
        )
        self.con.commit()
        ev, data, _ = self._read_sse_frame(resp)
        self.assertEqual(ev, "update")
        self.assertIn("automations", data["topics"])

        msg_id = self.con.execute(
            "INSERT INTO routine_builder_messages(chat_id, role, text, ts) VALUES (?,?,?,?)",
            ("rb_sse", "assistant", None, ts),
        ).lastrowid
        self.con.commit()
        ev, data, _ = self._read_sse_frame(resp)
        self.assertEqual(ev, "update")
        self.assertIn("automations", data["topics"])

        self.con.execute(
            "UPDATE routine_builder_messages SET text='초안을 만들었어요', finished_at=? WHERE id=?",
            ("2026-10-21T09:02:00+00:00", msg_id),
        )
        self.con.commit()
        ev, data, _ = self._read_sse_frame(resp)
        self.assertEqual(ev, "update")
        self.assertIn("automations", data["topics"])

        # Creating a routine notification updates projects/chat SSE topics, unread count, and inbox payload.
        alert_id = notifications.routine(
            self.con,
            {"id": "r_sse", "name": "SSE 루틴", "notify_mode": "always"},
            {"id": run_id, "status": "completed", "summary": "이상 없음", "output": "이상 없음"},
        )
        self.con.commit()
        ev, data, _ = self._read_sse_frame(resp)
        self.assertEqual(ev, "update")
        self.assertEqual(set(data["topics"]), {"projects", "chat"})

        code, proj_data, _ = self.call("GET", "/api/projects")
        self.assertEqual(code, 200)
        self.assertEqual(proj_data["notifications_unread"], 1)
        self.assertEqual(proj_data["notifications_summary"], {"total": 1, "urgent": 0, "action": 0, "info": 1, "actionable": 0})
        self.assertEqual(proj_data["notifications_push_min_priority"], "action")

        code, inbox_data, _ = self.call("GET", "/api/chat/inbox")
        self.assertEqual(code, 200)
        self.assertEqual(inbox_data["notifications_summary"], {"total": 1, "urgent": 0, "action": 0, "info": 1, "actionable": 0})
        self.assertEqual(inbox_data["notifications_push_min_priority"], "action")
        [alert] = inbox_data["notifications"]
        self.assertEqual(alert["id"], alert_id)
        self.assertEqual((alert["kind"], alert["priority"]), ("routine_done", "info"))
        self.assertEqual(alert["title"], "[자동화] SSE 루틴 완료")
        self.assertEqual(alert["body"], "이상 없음")
        self.assertEqual(alert["href"], f"#automations/r_sse/runs/{run_id}")

        # Marking read emits projects/chat update and clears unread count.
        self.assertEqual(self.call("POST", "/api/notifications/read", {"id": alert_id})[:2], (200, {"ok": True}))
        ev, data, _ = self._read_sse_frame(resp)
        self.assertEqual(ev, "update")
        self.assertEqual(set(data["topics"]), {"projects", "chat"})
        self.assertEqual(self.call("GET", "/api/projects")[1]["notifications_unread"], 0)

    def test_sse_stream_heartbeat_connection_cap_and_clean_shutdown(self):
        self.enterContext(mock.patch.object(stream, "HEARTBEAT_INTERVAL", 0.15))
        self.enterContext(mock.patch.object(stream, "MAX_CONNECTIONS", 2))
        srv = self.enterContext(server.DashboardHTTPServer(("127.0.0.1", 0), server.H))
        threading.Thread(target=srv.serve_forever, args=(0.05,), daemon=True).start()

        conn1, resp1 = self._open_stream(port=srv.server_port)
        self.assertEqual(resp1.status, 200)
        self.assertEqual(self._read_sse_frame(resp1)[0], "ready")

        conn2, resp2 = self._open_stream(port=srv.server_port)
        self.assertEqual(resp2.status, 200)
        self.assertEqual(self._read_sse_frame(resp2)[0], "ready")

        # Exceeding MAX_CONNECTIONS returns 503 with Retry-After instead of exhausting threads.
        with closing(http.client.HTTPConnection("127.0.0.1", srv.server_port, timeout=5)) as c3:
            c3.request("GET", "/api/stream")
            r3 = c3.getresponse()
            raw3 = r3.read()
            self.assertEqual(r3.status, 503)
            self.assertEqual(r3.getheader("Retry-After"), "5")
            self.assertIn("error", json.loads(raw3))

        # Idle stream emits keep-alive comment frames.
        ev, data, comments = self._read_sse_frame(resp1)
        self.assertEqual((ev, data, comments), ("message", None, [": keep-alive"]))

        # Closing one stream frees a slot for another subscriber.
        resp2.close()
        conn2.close()
        deadline = time.monotonic() + 2.0
        resp3 = None
        while time.monotonic() < deadline:
            _, candidate = self._open_stream(port=srv.server_port)
            if candidate.status == 200:
                resp3 = candidate
                break
            candidate.read()
            time.sleep(0.05)
        self.assertIsNotNone(resp3)
        self.assertEqual(self._read_sse_frame(resp3)[0], "ready")

        # Shutdown closes active SSE streams without hanging.
        t0 = time.monotonic()
        srv.shutdown()
        self.assertLess(time.monotonic() - t0, 2.0)
        # Drain any pending keep-alive until EOF.
        for resp in (resp1, resp3):
            eof = False
            for _ in range(5):
                ev, _, _ = self._read_sse_frame(resp)
                if ev is None:
                    eof = True
                    break
            self.assertTrue(eof)
        conn1.close()

    def test_stream_fingerprints_uses_clean_read_transaction(self):
        ro = stream._open_ro(self.root / "tp.db")
        self.assertIsNotNone(ro)
        self.addCleanup(ro.close)
        fps = stream._fingerprints(ro)
        self.assertEqual(set(fps), set(stream.TOPICS))
        self.assertFalse(ro.in_transaction)

        ro.execute("BEGIN")
        fps_in_tx = stream._fingerprints(ro)
        self.assertEqual(fps_in_tx, fps)
        self.assertTrue(ro.in_transaction)
        ro.rollback()

        empty_db = self.root / "empty.db"
        with closing(sqlite3.connect(empty_db)):
            pass
        ro_empty = stream._open_ro(empty_db)
        self.assertIsNotNone(ro_empty)
        self.addCleanup(ro_empty.close)
        fps_empty = stream._fingerprints(ro_empty)
        self.assertEqual(set(fps_empty), set(stream.TOPICS))
        self.assertFalse(ro_empty.in_transaction)

    def test_notifications_priority_summary_filtering_and_selective_read_all(self):
        # Create one chat reply and notifications across all three priorities (plus a legacy NULL-priority row).
        with self.con:
            self.con.execute("INSERT INTO chat_conversations(id, project_id, repo, title, updated_at, read_id) "
                             "VALUES ('c_note', 'demo', 'dashboard', 'Chat', '2026-10-21T09:00:00Z', 0)")
            msg_id = self.con.execute(
                "INSERT INTO chat_messages(conversation_id, role, text, ts, finished_at) "
                "VALUES ('c_note', 'assistant', 'reply', '2026-10-21T09:01:00Z', '2026-10-21T09:01:00Z')"
            ).lastrowid
            n_urg = notifications.add(self.con, "deploy_failed", "배포 실패", "boom", "#release")
            n_act = notifications.add(self.con, "gardener_proposal", "제안 1건", "detail", "#gardener")
            n_inf = notifications.add(self.con, "deploy_done", "배포 완료", "ok", "#release")
            n_leg = self.con.execute(
                "INSERT INTO notifications(ts, kind, priority, title, body, href) "
                "VALUES ('2026-10-21T09:02:00Z', 'review', NULL, 'DEMO-1 PR #1 AI 리뷰: 승인', 'ok', '#board')"
            ).lastrowid

        expected_summary = {"total": 4, "urgent": 1, "action": 2, "info": 1, "actionable": 3}
        code, proj, _ = self.call("GET", "/api/projects")
        self.assertEqual(code, 200)
        self.assertEqual(proj["notifications_unread"], 4)
        self.assertEqual(proj["notifications_summary"], expected_summary)
        self.assertEqual(proj["notifications_push_min_priority"], "action")

        code, inbox, _ = self.call("GET", "/api/chat/inbox")
        self.assertEqual(code, 200)
        self.assertEqual(inbox["notifications_summary"], expected_summary)
        self.assertEqual({n["id"]: n["priority"] for n in inbox["notifications"]},
                         {n_urg: "urgent", n_act: "action", n_inf: "info", n_leg: "action"})

        # Filtering by priority/kind returns matching rows while keeping full unread summary.
        code, urg_only, _ = self.call("GET", "/api/chat/inbox?priority=urgent")
        self.assertEqual(code, 200)
        self.assertEqual([n["id"] for n in urg_only["notifications"]], [n_urg])
        self.assertEqual(urg_only["notifications_summary"], expected_summary)
        code, multi, _ = self.call("GET", "/api/chat/inbox?priority=action,info&kind=gardener_proposal")
        self.assertEqual(code, 200)
        self.assertEqual([n["id"] for n in multi["notifications"]], [n_act])
        self.assertEqual(self.call("GET", "/api/chat/inbox?priority=bogus")[0], 400)

        # Updating push_min_priority via /api/config reflects on both /api/projects and /api/chat/inbox.
        self.assertEqual(
            self.call("POST", "/api/config", {"scope": "global", "value": {"notifications": {"push_min_priority": "urgent"}}})[0],
            200,
        )
        self.assertEqual(self.call("GET", "/api/projects")[1]["notifications_push_min_priority"], "urgent")
        self.assertEqual(self.call("GET", "/api/chat/inbox")[1]["notifications_push_min_priority"], "urgent")

        # Invalid notification priority in /api/chat/read-all must fail 400 before marking chat items read.
        self.assertEqual(
            self.call("POST", "/api/chat/read-all", {"items": [{"id": "c_note", "upto": msg_id}], "notifications_priority": "bad"})[0],
            400,
        )
        self.assertEqual(len(self.call("GET", "/api/chat/inbox")[1]["items"]), 1)

        # /api/notifications/read-all with priority=info clears only info, leaving urgent and action intact.
        code, res, _ = self.call("POST", "/api/notifications/read-all", {"priority": "info", "upto": n_leg})
        self.assertEqual((code, res), (200, {"ok": True, "marked": 1}))
        self.assertEqual(self.call("GET", "/api/projects")[1]["notifications_summary"],
                         {"total": 3, "urgent": 1, "action": 2, "info": 0, "actionable": 3})

        # Add a fresh info notification, then use /api/chat/read-all with notifications_priority=info.
        with self.con:
            n_inf2 = notifications.add(self.con, "routine_done", "[자동화] 완료", "ok", "#automations/r1")
        code, res, _ = self.call("POST", "/api/chat/read-all", {
            "items": [{"id": "c_note", "upto": msg_id}],
            "notifications_upto": n_inf2,
            "notifications_priority": "info",
        })
        self.assertEqual((code, res), (200, {"ok": True}))
        inbox_after = self.call("GET", "/api/chat/inbox")[1]
        self.assertEqual(inbox_after["items"], [])
        self.assertEqual({n["id"] for n in inbox_after["notifications"]}, {n_urg, n_act, n_leg})

        # Marking all remaining alerts read via /api/notifications/read-all with no priority clears the rest.
        code, res, _ = self.call("POST", "/api/notifications/read-all", {})
        self.assertEqual((code, res), (200, {"ok": True, "marked": 3}))
        self.assertEqual(self.call("GET", "/api/projects")[1]["notifications_summary"],
                         {"total": 0, "urgent": 0, "action": 0, "info": 0, "actionable": 0})
        self.assertEqual(self.call("POST", "/api/notifications/read-all", {"priority": "bad"})[0], 400)

    def test_local_mode_cors_host_validation_and_security_headers(self):
        same_origin = f"http://127.0.0.1:{self.srv.server_port}"

        def assert_security_headers(hdr_list):
            lower = [(k.lower(), v) for k, v in hdr_list]
            for name, expected in (
                ("x-content-type-options", "nosniff"),
                ("x-frame-options", "DENY"),
                ("referrer-policy", "no-referrer"),
            ):
                vals = [v for k, v in lower if k == name]
                self.assertEqual(vals, [expected], f"{name}: {vals}")

        def raw_call(method, path, body=None, **headers):
            if body is not None:
                body = json.dumps(body)
                headers["Content-Type"] = "application/json"
            with closing(http.client.HTTPConnection("127.0.0.1", self.srv.server_port, timeout=5)) as conn:
                conn.request(method, path, body, headers)
                resp = conn.getresponse()
                resp.read()
                return resp.status, resp.getheaders()

        # Other local ports are rejected in unauthenticated local mode (POST/PUT/DELETE/OPTIONS), and GET omits ACAO.
        for method in ("POST", "PUT", "DELETE"):
            code, hdrs = raw_call(method, "/api/view", {"tab": "board"}, Origin="http://localhost:3000")
            self.assertEqual(code, 403, method)
            self.assertNotIn("access-control-allow-origin", {k.lower() for k, _ in hdrs})
            assert_security_headers(hdrs)

        code, hdrs = raw_call("OPTIONS", "/api/state", Origin="http://localhost:3000")
        self.assertEqual(code, 403)
        self.assertNotIn("access-control-allow-origin", {k.lower() for k, _ in hdrs})
        assert_security_headers(hdrs)

        code, hdrs = raw_call("POST", "/api/view", {"tab": "board"}, Origin="")
        self.assertEqual(code, 403)
        assert_security_headers(hdrs)

        code, hdrs = raw_call("GET", "/api/state", Origin="http://localhost:3000")
        self.assertEqual(code, 200)
        self.assertNotIn("access-control-allow-origin", {k.lower() for k, _ in hdrs})
        assert_security_headers(hdrs)

        # Same-origin and Vite dev proxy (Host == Origin on localhost) pass.
        for host, origin in (
            (f"127.0.0.1:{self.srv.server_port}", same_origin),
            ("localhost:5173", "http://localhost:5173"),
            ("[::1]:43032", "http://[::1]:43032"),
        ):
            code, hdrs = raw_call("OPTIONS", "/api/state", Host=host, Origin=origin)
            self.assertEqual(code, 204, (host, origin))
            self.assertEqual(dict((k.lower(), v) for k, v in hdrs).get("access-control-allow-origin"), origin)
            assert_security_headers(hdrs)
            code, hdrs = raw_call("POST", "/api/view", {"tab": "board"}, Host=host, Origin=origin)
            self.assertEqual(code, 200, (host, origin))
            assert_security_headers(hdrs)

        # Explicitly configured TP_CORS_ORIGINS and global.cors_origins still work in local mode.
        with mock.patch.dict(os.environ, TP_CORS_ORIGINS="http://localhost:3000"):
            code, hdrs = raw_call("OPTIONS", "/api/state", Origin="http://localhost:3000")
            self.assertEqual(code, 204)
            self.assertEqual(dict((k.lower(), v) for k, v in hdrs).get("access-control-allow-origin"), "http://localhost:3000")
            code, hdrs = raw_call("POST", "/api/view", {"tab": "board"}, Origin="http://localhost:3000")
            self.assertEqual(code, 200)
        config.update("global", {"cors_origins": ["http://127.0.0.1:4173"]}, actor="cli")
        code, hdrs = raw_call("OPTIONS", "/api/state", Origin="http://127.0.0.1:4173")
        self.assertEqual(code, 204)
        self.assertEqual(dict((k.lower(), v) for k, v in hdrs).get("access-control-allow-origin"), "http://127.0.0.1:4173")

        # DNS rebinding: non-local Host headers are rejected with 403 on all methods.
        for bad_host in (
            "evil.example:43032",
            "evil.example",
            "127.0.0.1.evil.example:43032",
            "user@127.0.0.1:43032",
            "127.0.0.1:43032/path",
            "0.0.0.0:43032",
            "127.0.0.1:",
        ):
            for method in ("GET", "POST", "OPTIONS"):
                code, hdrs = raw_call(
                    method,
                    "/api/state" if method != "POST" else "/api/view",
                    {"tab": "board"} if method == "POST" else None,
                    Host=bad_host,
                    Origin=f"http://{bad_host}",
                )
                self.assertEqual(code, 403, (method, bad_host))
                assert_security_headers(hdrs)

        # Static HTML response includes security headers.
        dist = self.root / "web" / "dist"
        dist.mkdir(parents=True, exist_ok=True)
        (dist / "index.html").write_text("<!doctype html><html><body>ok</body></html>", encoding="utf-8")
        code, hdrs = raw_call("GET", "/")
        self.assertEqual(code, 200)
        assert_security_headers(hdrs)

        # SSE stream response includes security headers.
        with closing(http.client.HTTPConnection("127.0.0.1", self.srv.server_port, timeout=5)) as conn:
            conn.request("GET", "/api/stream")
            resp = conn.getresponse()
            self.addCleanup(resp.close)
            self.assertEqual(resp.status, 200)
            assert_security_headers(resp.getheaders())
            resp.close()
