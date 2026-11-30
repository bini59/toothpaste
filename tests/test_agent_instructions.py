"""Dashboard instruction files and extra guidance delivered to agent stdin."""
import os
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import mock

from ticket_pilot import accounts, agent_instructions as files, runner
from ticket_pilot.http_api import routes


class InstructionFilesTest(unittest.TestCase):
    def setUp(self):
        temp = self.enterContext(TemporaryDirectory())
        self.root = Path(temp).resolve()
        self.repo = self.root / "repo"
        self.repo.mkdir()
        self.codex = self.root / "codex-config"
        self.claude = self.root / "claude-config"
        self.enterContext(mock.patch.object(Path, "home", return_value=self.root))
        self.enterContext(mock.patch.dict(os.environ, CODEX_HOME=str(self.codex), CLAUDE_CONFIG_DIR=str(self.claude)))
        self.enterContext(mock.patch.object(files, "project_map", return_value={"repos": {"one": {"path": str(self.repo)}}}))

    def test_global_and_repo_files_are_independent(self):
        for repo, name, path in ((None, "Codex · AGENTS.md", self.codex / "AGENTS.md"),
                                 (None, "Claude · CLAUDE.md", self.claude / "CLAUDE.md"),
                                 (None, "Antigravity · config/GEMINI.md", self.root / ".gemini/config/GEMINI.md"),
                                 ("one", "AGENTS.md", self.repo / "AGENTS.md")):
            with self.subTest(name=name):
                self.assertIn(name, files.files(repo))
                doc = files.document(repo, name)
                self.assertFalse(doc["exists"])
                self.assertEqual(doc["path"], str(path))
                saved = files.save(repo, name, f"{name}\n한글\n", doc["revision"])
                self.assertEqual(saved, files.document(repo, name))
                self.assertEqual(path.read_text(encoding="utf-8"), f"{name}\n한글\n")

    def test_updates_keep_permissions_and_refuse_stale_version(self):
        path = self.repo / "AGENTS.md"
        path.write_text("old", encoding="utf-8")
        path.chmod(0o640)
        opened = files.document("one", "AGENTS.md")
        path.write_text("external edit", encoding="utf-8")
        with self.assertRaises(files.FileError) as e:
            files.save("one", "AGENTS.md", "mine", opened["revision"])
        self.assertEqual(e.exception.status, 409)
        self.assertEqual(path.read_text(encoding="utf-8"), "external edit")
        files.save("one", "AGENTS.md", "mine", files.document("one", "AGENTS.md")["revision"])
        self.assertEqual(path.stat().st_mode & 0o777, 0o640)

    def test_links_to_allowed_files_work_and_other_paths_are_refused(self):
        target = self.repo / "AGENTS.md"
        target.write_text("shared", encoding="utf-8")
        link = self.repo / "CLAUDE.md"
        link.symlink_to(target.name)
        opened = files.document("one", "CLAUDE.md")
        files.save("one", "CLAUDE.md", "updated", opened["revision"])
        self.assertTrue(link.is_symlink())
        self.assertEqual(target.read_text(encoding="utf-8"), "updated")

        (self.repo / ".claude").symlink_to(self.root, target_is_directory=True)
        for filename in ("../AGENTS.md", ".claude/CLAUDE.md", "auth.json"):
            with self.subTest(filename=filename), self.assertRaises(files.FileError):
                files.document("one", filename)

    def test_both_routes_require_admin(self):
        for method in ("GET", "POST"):
            route = routes.match(method, "/api/config/agent-instruction-file")
            self.assertTrue(route.admin_error)
            self.assertFalse(route.public)


class AgentPromptTest(unittest.TestCase):
    def test_guidance_tracks_repo_and_keeps_compaction_command(self):
        settings = {"agent": "claude", "agent_instructions": "Global {{OWNER}}", "owner_name": "Owner"}
        with TemporaryDirectory() as tmp, mock.patch.object(runner, "LOGS", Path(tmp)), \
                mock.patch.object(runner, "settings", return_value=settings), \
                mock.patch.object(runner, "repo_extra", side_effect=lambda repo: {"agent_instructions": f"Only {repo}"}), \
                mock.patch.object(runner, "asana_rules", return_value="Asana"), \
                mock.patch.object(runner, "gh_env", side_effect=lambda env, required: env), \
                mock.patch.object(accounts, "agent_env", return_value={}), \
                mock.patch.object(runner.subprocess, "Popen") as popen:
            def launch(prompt, **kwargs):
                runner.launch(tmp, prompt, "test", **kwargs)
                return Path(popen.call_args.kwargs["env"]["TP_PROMPT"]).read_text(encoding="utf-8")

            work = launch("Task for {{OWNER}}. {{ASANA}}", repo="one")
            self.assertIn("Global {{OWNER}}", work)
            self.assertIn("Only one", work)
            self.assertIn("Task for Owner. Asana", work)
            self.assertIn("Only two", launch("Chat", repo="two", resume="session"))
            automation = launch("Review queue", role="review")
            self.assertIn("Global {{OWNER}}", automation)
            self.assertNotIn("Only one", automation)
            self.assertEqual(launch("/compact", compact=True, resume="session"), "/compact")
            settings["agent_instructions"] = ""
            self.assertEqual(launch("Plain task"), "Plain task")
            self.assertIn("The current additional instructions are empty.",
                          launch("Next chat message", chat_turn=("chat", 2), resume="session"))
