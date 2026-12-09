"""Bundled pstack skills and `tp skills sync` tests (TOOTHPASTE-256)."""
from __future__ import annotations

import contextlib
import errno
import io
import json
import os
import shutil
import sqlite3
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from ticket_pilot import cli, skills, skills_sync
from ticket_pilot import config_runtime
from ticket_pilot import runtime
from ticket_pilot.storage import config_io
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import schema
from test_config import mem_db, use_db

ROOT = Path(__file__).resolve().parent.parent


class SkillsSyncTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)
        self.home = self.tmp / "home"
        self.home.mkdir()
        self.claude_dir = self.tmp / "claude-cfg"
        self.con = mem_db()
        self.patches = use_db(self.con)
        self.addCleanup(self._stop_patches)
        self.env_patch = mock.patch.dict(
            os.environ,
            {
                "HOME": str(self.home),
                "CLAUDE_CONFIG_DIR": str(self.claude_dir),
                "CODEX_HOME": str(self.home / ".codex"),
            },
        )
        self.env_patch.start()
        self.addCleanup(self.env_patch.stop)

    def _stop_patches(self):
        for p in self.patches:
            p.stop()
        config_io.config_cache_clear()
        self.con.close()

    def test_bundled_pstack_assets_and_metadata(self):
        pack_dir = ROOT / "skills_bundled" / "pstack"
        self.assertTrue((pack_dir / "LICENSE").is_file())
        self.assertIn("MIT License", (pack_dir / "LICENSE").read_text(encoding="utf-8"))
        upstream = json.loads((pack_dir / "UPSTREAM.json").read_text(encoding="utf-8"))
        self.assertEqual(upstream["name"], "pstack")
        self.assertEqual(upstream["short_commit"], "dc596cc")
        self.assertEqual(upstream["license"], "MIT")
        skill_names = upstream["skills"]
        for required in ("correct", "no-comments", "tdd", "blast-radius"):
            self.assertIn(required, skill_names)
        principles = [s for s in skill_names if s.startswith("principle-")]
        self.assertEqual(len(principles), 24)
        self.assertEqual(len(skill_names), 28)
        for excluded in ("poteto-mode", "arena", "swarm"):
            self.assertNotIn(excluded, skill_names)
            self.assertFalse((pack_dir / excluded).exists())
        for name in skill_names:
            md = pack_dir / name / "SKILL.md"
            self.assertTrue(md.is_file(), name)
            skills._content(md.read_text(encoding="utf-8"), "codex", shared=True)

    def test_fresh_install_all_global_targets_and_claude_config_dir(self):
        report = skills.sync_bundled()
        self.assertFalse(report["check"])
        self.assertFalse(report["has_errors"])
        self.assertFalse(report["has_readonly"])
        self.assertEqual(report["skill_count"], 28)
        target_paths = {t["agent"]: Path(t["path"]).resolve() for t in report["targets"]}
        self.assertEqual(
            target_paths,
            {
                "codex": (self.home / ".agents" / "skills").resolve(),
                "claude": (self.claude_dir / "skills").resolve(),
                "agy": (self.home / ".gemini" / "config" / "skills").resolve(),
            },
        )
        for t in report["targets"]:
            self.assertEqual(t["counts"]["installed"], 28)
            root = Path(t["path"])
            self.assertTrue((root / skills.SYNC_MANIFEST).is_file())
            self.assertTrue((root / "correct" / "SKILL.md").is_file())
        for agent in ("codex", "claude", "agy"):
            listed = [s["name"] for s in skills.list_skills(agent, None)["skills"]]
            self.assertEqual(len(listed), 28)
            self.assertNotIn(skills.SYNC_MANIFEST, listed)

    def test_rerun_is_idempotent(self):
        first = skills.sync_bundled()
        self.assertEqual(sum(t["counts"]["installed"] for t in first["targets"]), 28 * 3)
        sample = self.home / ".agents" / "skills" / "correct" / "SKILL.md"
        manifest = self.home / ".agents" / "skills" / skills.SYNC_MANIFEST
        sample_mtime = sample.stat().st_mtime_ns
        manifest_mtime = manifest.stat().st_mtime_ns

        second = skills.sync_bundled()
        self.assertFalse(second["has_changes"])
        for t in second["targets"]:
            self.assertEqual(t["counts"]["installed"], 0)
            self.assertEqual(t["counts"]["updated"], 0)
            self.assertEqual(t["counts"]["unchanged"], 28)
        self.assertEqual(sample.stat().st_mtime_ns, sample_mtime)
        self.assertEqual(manifest.stat().st_mtime_ns, manifest_mtime)

    def test_updates_unmodified_managed_skill(self):
        bundle = self.tmp / "bundle"
        demo = bundle / "pstack" / "demo-skill"
        demo.mkdir(parents=True)
        (demo / "SKILL.md").write_text("---\nname: demo-skill\ndescription: v1\n---\n# v1\n", encoding="utf-8")

        skills.sync_bundled(bundled_root=bundle)
        (demo / "SKILL.md").write_text("---\nname: demo-skill\ndescription: v2\n---\n# v2\n", encoding="utf-8")

        chk = skills.sync_bundled(check=True, bundled_root=bundle)
        self.assertTrue(chk["has_changes"])
        self.assertEqual(chk["targets"][0]["counts"]["would_update"], 1)
        self.assertIn("-# v1", chk["targets"][0]["skills"][0]["diff"])
        self.assertIn("+# v2", chk["targets"][0]["skills"][0]["diff"])
        self.assertIn("# v1", (self.home / ".agents" / "skills" / "demo-skill" / "SKILL.md").read_text(encoding="utf-8"))

        upd = skills.sync_bundled(bundled_root=bundle)
        self.assertEqual(upd["targets"][0]["counts"]["updated"], 1)
        self.assertIn("# v2", (self.home / ".agents" / "skills" / "demo-skill" / "SKILL.md").read_text(encoding="utf-8"))

    def test_protects_user_modified_preexisting_symlink_and_disabled_skills(self):
        bundle = self.tmp / "bundle"
        for name in ("edited", "extra-file", "preexisting", "linked", "disabled-skill", "in-codex-home"):
            d = bundle / "pstack" / name
            d.mkdir(parents=True)
            (d / "SKILL.md").write_text(f"---\nname: {name}\ndescription: upstream\n---\n# {name}\n", encoding="utf-8")

        codex_skills = self.home / ".agents" / "skills"
        codex_skills.mkdir(parents=True)
        (codex_skills / "preexisting").mkdir()
        (codex_skills / "preexisting" / "SKILL.md").write_text("user custom preexisting\n", encoding="utf-8")

        link_src = self.tmp / "external-skill"
        link_src.mkdir()
        (link_src / "SKILL.md").write_text("external linked\n", encoding="utf-8")
        (codex_skills / "linked").symlink_to(link_src)

        disabled_dir = codex_skills.with_name("skills.disabled") / "disabled-skill"
        disabled_dir.mkdir(parents=True)
        (disabled_dir / "SKILL.md").write_text("disabled\n", encoding="utf-8")

        sec_codex = self.home / ".codex" / "skills" / "in-codex-home"
        sec_codex.mkdir(parents=True)
        (sec_codex / "SKILL.md").write_text("secondary location\n", encoding="utf-8")

        skills.sync_bundled(bundled_root=bundle)
        # User edits two synced skills after initial install
        (codex_skills / "edited" / "SKILL.md").write_text("user edited content\n", encoding="utf-8")
        (codex_skills / "extra-file" / "notes.txt").write_text("user extra\n", encoding="utf-8")
        # Upstream updates every skill
        for name in ("edited", "extra-file", "preexisting", "linked", "disabled-skill", "in-codex-home"):
            (bundle / "pstack" / name / "SKILL.md").write_text(
                f"---\nname: {name}\ndescription: upstream v2\n---\n# {name} v2\n", encoding="utf-8"
            )

        res = skills.sync_bundled(bundled_root=bundle)
        codex_entry = next(t for t in res["targets"] if t["agent"] == "codex")
        by_name = {s["name"]: s["status"] for s in codex_entry["skills"]}
        self.assertEqual(by_name["edited"], "modified")
        self.assertEqual(by_name["extra-file"], "modified")
        self.assertEqual(by_name["preexisting"], "modified")
        self.assertEqual(by_name["linked"], "modified")
        self.assertEqual(by_name["disabled-skill"], "disabled")
        self.assertEqual(by_name["in-codex-home"], "modified")

        self.assertEqual((codex_skills / "edited" / "SKILL.md").read_text(encoding="utf-8"), "user edited content\n")
        self.assertEqual((codex_skills / "extra-file" / "notes.txt").read_text(encoding="utf-8"), "user extra\n")
        self.assertEqual((codex_skills / "preexisting" / "SKILL.md").read_text(encoding="utf-8"), "user custom preexisting\n")
        self.assertTrue((codex_skills / "linked").is_symlink())
        self.assertFalse((codex_skills / "disabled-skill").exists())
        self.assertFalse((codex_skills / "in-codex-home").exists())

    def test_check_mode_writes_nothing(self):
        report = skills.sync_bundled(check=True)
        self.assertTrue(report["check"])
        self.assertTrue(report["has_changes"])
        self.assertFalse(report["has_errors"])
        for t in report["targets"]:
            self.assertEqual(t["counts"]["would_install"], 28)
            self.assertFalse(Path(t["path"]).exists())

    def test_readonly_target_skips_without_error_and_prints_host_hint(self):
        ro_dir = self.claude_dir / "skills"
        ro_dir.mkdir(parents=True)
        ro_dir.chmod(0o555)
        self.addCleanup(lambda: ro_dir.exists() and ro_dir.chmod(0o755))

        report = skills.sync_bundled()
        self.assertFalse(report["has_errors"])
        self.assertTrue(report["has_readonly"])
        claude_t = next(t for t in report["targets"] if t["agent"] == "claude")
        self.assertTrue(claude_t["readonly"])
        self.assertIsNone(claude_t["error"])
        self.assertIn("tp skills sync", claude_t["hint"])
        self.assertEqual(claude_t["counts"]["would_install"], 28)
        self.assertFalse((ro_dir / "correct").exists())
        codex_t = next(t for t in report["targets"] if t["agent"] == "codex")
        self.assertFalse(codex_t["readonly"])
        self.assertEqual(codex_t["counts"]["installed"], 28)

        text = skills.format_sync_report(report)
        self.assertIn("tp skills sync", text)
        self.assertIn("건너뜀", text)

        # Also cover EROFS (e.g. Docker :ro bind mount when uid is root or statvfs reports ST_RDONLY)
        with mock.patch.object(skills_sync, "_is_readonly_path", side_effect=lambda p: p == ro_dir):
            chk = skills.sync_bundled(check=True)
        claude_chk = next(t for t in chk["targets"] if t["agent"] == "claude")
        self.assertTrue(claude_chk["readonly"])
        self.assertIn("tp skills sync", claude_chk["hint"])

        with mock.patch.object(skills_sync, "_install_bundled_skill", side_effect=OSError(errno.EROFS, "Read-only file system")):
            erofs_report = skills.sync_bundled()
        self.assertTrue(erofs_report["has_readonly"])
        self.assertFalse(erofs_report["has_errors"])

    def test_readonly_db_fallback_for_host_after_mode_docker(self):
        db_file = self.tmp / "readonly.db"
        con = sqlite3.connect(db_file)
        con.row_factory = sqlite3.Row
        con.executescript(schema.SCHEMA)
        storage_db._migrate(con)
        config_io.write_config(con, {"settings": {"skills": {"bundled": []}}, "project_map": {}})
        con.commit()
        con.close()
        db_file.chmod(0o444)
        self.addCleanup(lambda: db_file.exists() and db_file.chmod(0o644))

        for p in self.patches:
            p.stop()
        with mock.patch.object(runtime, "DB_PATH", db_file), \
                mock.patch.object(config_runtime, "_config_con", side_effect=sqlite3.OperationalError("readonly database")):
            config_io.config_cache_clear()
            report = skills.sync_bundled()
        self.assertEqual(report["packs"], [])
        self.assertEqual(report["skill_count"], 0)
        for p in self.patches:
            p.start()

    def test_empty_bundled_config_syncs_nothing(self):
        from ticket_pilot import config as G

        G.set_path("global.skills.bundled", [])
        report = skills.sync_bundled()
        self.assertEqual(report["packs"], [])
        self.assertEqual(report["skill_count"], 0)
        for t in report["targets"]:
            self.assertFalse(Path(t["path"]).exists())

    def test_cli_skills_sync_and_check_and_json(self):
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            cli.main(["skills", "sync", "--check", "--json"])
        chk = json.loads(buf.getvalue())
        self.assertTrue(chk["check"])
        self.assertTrue(chk["has_changes"])
        self.assertFalse((self.home / ".agents" / "skills").exists())

        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            cli.main(["skills", "sync"])
        out = buf.getvalue()
        self.assertIn("번들 스킬 동기화", out)
        self.assertIn("설치 28", out)
        self.assertTrue((self.home / ".agents" / "skills" / "tdd" / "SKILL.md").is_file())

    def test_unreadable_skill_and_mid_target_readonly_and_bad_pack_name(self):
        bundle = self.tmp / "bundle"
        for name in ("alpha", "beta", "gamma"):
            d = bundle / "pstack" / name
            d.mkdir(parents=True)
            (d / "SKILL.md").write_text(f"---\nname: {name}\ndescription: v1\n---\n# {name}\n", encoding="utf-8")

        codex_dir = self.home / ".agents" / "skills"
        (codex_dir / "beta").mkdir(parents=True)
        (codex_dir / "beta" / "SKILL.md").write_text("secret\n", encoding="utf-8")
        (codex_dir / "beta" / "SKILL.md").chmod(0o000)
        self.addCleanup(lambda: (codex_dir / "beta" / "SKILL.md").exists() and (codex_dir / "beta" / "SKILL.md").chmod(0o644))

        (codex_dir / "gamma" / "sub").mkdir(parents=True)
        (codex_dir / "gamma" / "SKILL.md").write_text("---\nname: gamma\ndescription: v1\n---\n# gamma\n", encoding="utf-8")
        (codex_dir / "gamma" / "sub").chmod(0o000)
        self.addCleanup(lambda: (codex_dir / "gamma" / "sub").exists() and (codex_dir / "gamma" / "sub").chmod(0o755))

        chk = skills.sync_bundled(check=True, bundled_root=bundle)
        codex_chk = next(t for t in chk["targets"] if t["agent"] == "codex")
        by_name = {s["name"]: s for s in codex_chk["skills"]}
        self.assertEqual(by_name["beta"]["status"], "modified")
        self.assertIn("읽을 수 없", by_name["beta"]["diff"])
        self.assertEqual(by_name["gamma"]["status"], "modified")

        # Mid-target readonly on delta does not discard alpha's manifest write
        (bundle / "pstack" / "delta").mkdir(parents=True)
        (bundle / "pstack" / "delta" / "SKILL.md").write_text("---\nname: delta\ndescription: v1\n---\n# delta\n", encoding="utf-8")
        with mock.patch.object(
            skills_sync,
            "_install_bundled_skill",
            side_effect=lambda src, dst: (
                (_ for _ in ()).throw(OSError(errno.EROFS, "ro"))
                if dst.name == "delta"
                else skills_sync._copy_skill_tree(src, dst.mkdir() or dst)
            ),
        ):
            res = skills.sync_bundled(bundled_root=bundle)
        codex_res = next(t for t in res["targets"] if t["agent"] == "codex")
        self.assertTrue(codex_res["readonly"])
        self.assertEqual(codex_res["counts"]["installed"], 1)  # alpha installed
        manifest = json.loads((codex_dir / skills.SYNC_MANIFEST).read_text(encoding="utf-8"))
        self.assertIn("alpha", manifest["skills"])
        text = skills.format_sync_report(res)
        self.assertIn("완료 1", text)

        with self.assertRaises(skills.SkillError):
            skills.sync_bundled(packs=[".."], bundled_root=bundle)


if __name__ == "__main__":
    unittest.main()
