"""Tests for patch/minor/major deploy bump selection, PR label sync, and npm version bumps."""
import json
import os
import sqlite3
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import _fast_db
from ticket_pilot import cli, config_runtime, deploy, server, update, wake
from ticket_pilot.http_api import tickets as http_tickets
from ticket_pilot.storage import config_io
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import records


class DeployBumpTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.db_path = self.root / "tp.db"
        _fast_db.seed_empty_db(self.db_path)
        self.con = sqlite3.connect(self.db_path)
        self.con.row_factory = sqlite3.Row
        storage_db._migrate(self.con)
        deploy.clear_repo_version_cache()
        update.clear_git_cache()
        self.addCleanup(deploy.clear_repo_version_cache)
        self.addCleanup(update.clear_git_cache)
        config_io.write_config(
            self.con,
            {
                "settings": {
                    "deploy": {
                        "repos": {
                            "tp": {
                                "modes": ["staging", "direct", "promote", "all"],
                                "staging": {"branch": "staging"},
                                "prod": {"branch": "main", "release": True},
                            },
                            "shop": {
                                "modes": ["direct", "promote", "all"],
                                "staging": {"branch": "staging"},
                                "prod": {"branch": "main", "workflow": "deploy.yml"},
                                "version": "npm-patch",
                            },
                            "via-app": {
                                "modes": ["all"],
                                "staging": {"branch": "staging"},
                                "via": "main",
                                "prod": {"branch": "production", "release": True},
                            },
                        }
                    }
                }
            },
        )
        self.con.execute(
            "INSERT INTO repos(name, path, github) VALUES (?,?,?)",
            ("tp", str(self.root / "tp"), "bini59/toothpaste"),
        )
        self.con.execute(
            "INSERT INTO repos(name, path, github) VALUES (?,?,?)",
            ("shop", str(self.root / "shop"), "example/shop"),
        )
        self.con.execute(
            "INSERT INTO repos(name, path, github) VALUES (?,?,?)",
            ("via-app", str(self.root / "via-app"), "example/via-app"),
        )
        self.con.commit()
        self.addCleanup(self.con.close)
        self.addCleanup(config_io.config_cache_clear)
        self.enterContext(mock.patch.object(config_runtime, "_config_con", return_value=self.con))
        self.enterContext(mock.patch.object(deploy, "db", return_value=self.con))
        self.enterContext(mock.patch.object(deploy, "_today", return_value="2026-12-15"))
        self.enterContext(mock.patch.object(deploy, "restage"))
        self.enterContext(mock.patch.object(wake, "notify"))

    def _seed_ticket_pr(self, *, gid="T-1", repo="tp", github="bini59/toothpaste", number=10, base="main", state="OPEN"):
        self.con.execute(
            "INSERT INTO tickets(gid,key,name,stage,assigned,completed) VALUES (?,?,?,?,1,0)",
            (gid, gid, "Test ticket", "reviewed"),
        )
        run_id = self.con.execute("INSERT INTO runs(ticket_gid,repo,state) VALUES (?,?,?)", (gid, repo, "finished")).lastrowid
        url = f"https://github.com/{github}/pull/{number}"
        self.con.execute(
            """INSERT INTO prs(url,run_id,ticket_gid,repo,github,number,title,state,base,head_sha,merge_sha)
               VALUES (?,?,?,?,?,?,?,?,?,?,?)""",
            (url, run_id, gid, repo, github, number, "Ticket title", state, base, f"head{number}", f"merge{number}"),
        )
        self.con.execute(
            "INSERT INTO reviews(pr_url,ticket_gid,head_sha,verdict) VALUES (?,?,?,?)",
            (url, gid, f"head{number}", "approve"),
        )
        self.con.commit()
        return url

    def test_request_deploy_validates_and_persists_bump(self):
        rel_default = deploy.request_deploy("all", repo="tp")
        rel_minor = deploy.request_deploy("all", repo="shop", bump="minor")
        self._seed_ticket_pr(gid="T-2", repo="tp", number=20, base="staging", state="MERGED")
        rel_major = deploy.request_deploy("promote", ticket="T-2", bump="major")

        rows = {r["id"]: r for r in self.con.execute("SELECT * FROM releases").fetchall()}
        self.assertEqual(json.loads(rows[rel_default]["state_json"]), {"bump": "patch"})
        self.assertEqual(json.loads(rows[rel_minor]["state_json"]), {"bump": "minor"})
        self.assertEqual(json.loads(rows[rel_major]["state_json"]), {"bump": "major"})

        state = server._state(self.con)
        by_id = {r["id"]: r for r in state["releases"]}
        self.assertEqual(by_id[rel_default]["bump"], "patch")
        self.assertEqual(by_id[rel_minor]["bump"], "minor")
        self.assertEqual(by_id[rel_major]["bump"], "major")

        for bad in ("", "invalid", 123, True):
            with self.subTest(bad=bad):
                with self.assertRaisesRegex(SystemExit, "patch, minor, major"):
                    deploy.request_deploy("all", repo="tp", bump=bad)  # type: ignore[arg-type]

        self._seed_ticket_pr(gid="T-3", repo="tp", number=30, base="staging", state="OPEN")
        with self.assertRaisesRegex(SystemExit, "프로덕션 배포에서만"):
            deploy.request_deploy("staging", ticket="T-3", bump="minor")

    def test_http_api_and_cli_accept_and_validate_bump(self):
        req = mock.Mock()
        req._send.side_effect = lambda code, body: (code, body)
        code, body = http_tickets.post_deploy(req, {"mode": "all", "repo": "tp", "bump": "major"})
        self.assertEqual((code, body), (200, {"ok": True}))
        row = self.con.execute("SELECT state_json FROM releases ORDER BY id DESC LIMIT 1").fetchone()
        self.assertEqual(json.loads(row["state_json"]), {"bump": "major"})

        with self.assertRaisesRegex(SystemExit, "patch, minor, major"):
            http_tickets.post_deploy(req, {"mode": "all", "repo": "tp", "bump": ""})

        cli.main(["deploy", "all", "--repo", "shop", "--bump", "minor"])
        row2 = self.con.execute("SELECT state_json FROM releases ORDER BY id DESC LIMIT 1").fetchone()
        self.assertEqual(json.loads(row2["state_json"]), {"bump": "minor"})

        with self.assertRaises(SystemExit):
            cli.main(["deploy", "all", "--repo", "shop", "--bump", "invalid"])

    def test_release_pr_creates_and_syncs_bump_labels(self):
        pr_url = "https://github.com/bini59/toothpaste/pull/500"

        # 1) minor requested on new/reused PR with no labels yet; repo lacks minor label -> creates and attaches minor.
        rid1 = deploy.request_deploy("all", repo="tp", bump="minor")
        rel1 = self.con.execute("SELECT * FROM releases WHERE id=?", (rid1,)).fetchone()
        rr = config_runtime.repo_rules("tp")
        gh_calls = []

        def fake_gh(args, cwd=None, timeout=180):
            gh_calls.append(list(args))
            return subprocess.CompletedProcess(args, 0, "", "")

        def fake_gh_json_1(args, cwd=None):
            if args == ["api", "repos/bini59/toothpaste/compare/main...staging", "--jq", "{ahead: .ahead_by}"]:
                return {"ahead": 2}
            if args == ["api", "repos/bini59/toothpaste/commits/staging", "--jq", "{sha: .sha}"]:
                return {"sha": "abc1234"}
            if args == ["api", "repos/bini59/toothpaste/issues/500/labels"]:
                return []
            if args == ["api", "repos/bini59/toothpaste/labels/minor"]:
                raise RuntimeError("gh api ... failed (1): HTTP 404: Not Found")
            raise AssertionError(f"unexpected gh_json: {args}")

        with mock.patch.object(deploy, "gh_json", side_effect=fake_gh_json_1), \
                mock.patch.object(deploy, "_gh", side_effect=fake_gh), \
                mock.patch.object(deploy, "_open_pr", return_value=pr_url), \
                mock.patch.object(deploy, "_merge", return_value="waiting for checks") as merge_mock:
            self.assertEqual(deploy._prepare(self.con, rel1, rr, lambda *_: None), "waiting for checks")

        self.assertEqual(
            gh_calls,
            [
                ["api", "-X", "POST", "repos/bini59/toothpaste/labels", "-f", "name=minor", "-f", "color=0e8a16", "-f", "description=SemVer minor version bump"],
                ["api", "-X", "POST", "repos/bini59/toothpaste/issues/500/labels", "-f", "labels[]=minor"],
            ],
        )
        # state_json keeps bump across _to_merge
        st1 = merge_mock.call_args.args[3]
        self.assertEqual(st1["bump"], "minor")
        saved1 = self.con.execute("SELECT state_json FROM releases WHERE id=?", (rid1,)).fetchone()
        self.assertEqual(json.loads(saved1["state_json"])["bump"], "minor")

        # 2) Existing PR currently has `minor`, now requested with `major` (label already exists in repo) -> removes `minor`, adds `major`.
        self.con.execute("UPDATE releases SET status='cancelled' WHERE id=?", (rid1,))
        self.con.commit()
        rid2 = deploy.request_deploy("all", repo="tp", bump="major")
        rel2 = self.con.execute("SELECT * FROM releases WHERE id=?", (rid2,)).fetchone()
        gh_calls.clear()

        def fake_gh_json_2(args, cwd=None):
            if args == ["api", "repos/bini59/toothpaste/compare/main...staging", "--jq", "{ahead: .ahead_by}"]:
                return {"ahead": 2}
            if args == ["api", "repos/bini59/toothpaste/commits/staging", "--jq", "{sha: .sha}"]:
                return {"sha": "abc1234"}
            if args == ["api", "repos/bini59/toothpaste/issues/500/labels"]:
                return [{"name": "minor"}, {"name": "unrelated"}]
            if args == ["api", "repos/bini59/toothpaste/labels/major"]:
                return {"name": "major"}
            raise AssertionError(f"unexpected gh_json: {args}")

        with mock.patch.object(deploy, "gh_json", side_effect=fake_gh_json_2), \
                mock.patch.object(deploy, "_gh", side_effect=fake_gh), \
                mock.patch.object(deploy, "_open_pr", return_value=pr_url), \
                mock.patch.object(deploy, "_merge", return_value="waiting for checks"):
            deploy._prepare(self.con, rel2, rr, lambda *_: None)

        self.assertEqual(
            gh_calls,
            [
                ["api", "-X", "DELETE", "repos/bini59/toothpaste/issues/500/labels/minor"],
                ["api", "-X", "POST", "repos/bini59/toothpaste/issues/500/labels", "-f", "labels[]=major"],
            ],
        )

        # 3) Existing PR has `minor` and `major`, now requested with `patch` -> removes both labels.
        self.con.execute("UPDATE releases SET status='cancelled' WHERE id=?", (rid2,))
        self.con.commit()
        rid3 = deploy.request_deploy("all", repo="tp", bump="patch")
        rel3 = self.con.execute("SELECT * FROM releases WHERE id=?", (rid3,)).fetchone()
        gh_calls.clear()

        def fake_gh_json_3(args, cwd=None):
            if args == ["api", "repos/bini59/toothpaste/compare/main...staging", "--jq", "{ahead: .ahead_by}"]:
                return {"ahead": 2}
            if args == ["api", "repos/bini59/toothpaste/commits/staging", "--jq", "{sha: .sha}"]:
                return {"sha": "abc1234"}
            if args == ["api", "repos/bini59/toothpaste/issues/500/labels"]:
                return [{"name": "minor"}, {"name": "major"}]
            raise AssertionError(f"unexpected gh_json: {args}")

        with mock.patch.object(deploy, "gh_json", side_effect=fake_gh_json_3), \
                mock.patch.object(deploy, "_gh", side_effect=fake_gh), \
                mock.patch.object(deploy, "_open_pr", return_value=pr_url), \
                mock.patch.object(deploy, "_merge", return_value="waiting for checks"):
            deploy._prepare(self.con, rel3, rr, lambda *_: None)

        self.assertEqual(
            gh_calls,
            [
                ["api", "-X", "DELETE", "repos/bini59/toothpaste/issues/500/labels/major"],
                ["api", "-X", "DELETE", "repos/bini59/toothpaste/issues/500/labels/minor"],
            ],
        )

    def test_promote_via_branch_applies_bump_label(self):
        rid = deploy.request_deploy("all", repo="via-app", bump="minor")
        rel = self.con.execute("SELECT * FROM releases WHERE id=?", (rid,)).fetchone()
        rr = config_runtime.repo_rules("via-app")
        st = {"bump": "minor", "via_pr": "https://github.com/example/via-app/pull/1", "via_sha": "sha1"}
        prod_pr = "https://github.com/example/via-app/pull/2"
        gh_calls = []

        def fake_run(cmd, cwd=None, timeout=300, check=True, env=None, input=None):
            if cmd[:3] == ["gh", "api", "repos/example/via-app/compare/production...main"]:
                return subprocess.CompletedProcess(cmd, 0, "sha1\n", "")
            if cmd[:3] == ["gh", "api", "repos/example/via-app/pulls/1/commits"]:
                return subprocess.CompletedProcess(cmd, 0, "sha1\n", "")
            raise AssertionError(f"unexpected run: {cmd}")

        def fake_gh_json(args, cwd=None):
            if args == ["api", "repos/example/via-app/issues/2/labels"]:
                return []
            if args == ["api", "repos/example/via-app/labels/minor"]:
                return {"name": "minor"}
            raise AssertionError(f"unexpected gh_json: {args}")

        with mock.patch.object(deploy, "run", side_effect=fake_run), \
                mock.patch.object(deploy, "gh_json", side_effect=fake_gh_json), \
                mock.patch.object(deploy, "_gh", side_effect=lambda args, **_: gh_calls.append(list(args)) or subprocess.CompletedProcess(args, 0, "", "")), \
                mock.patch.object(deploy, "_open_pr", return_value=prod_pr), \
                mock.patch.object(deploy, "_merge", return_value="waiting for checks"):
            self.assertEqual(deploy._promote(self.con, rel, rr, st, lambda *_: None), "waiting for checks")

        self.assertEqual(gh_calls, [["api", "-X", "POST", "repos/example/via-app/issues/2/labels", "-f", "labels[]=minor"]])

    def test_release_branch_bumps_package_json_patch_minor_major(self):
        bare = self.root / "remote.git"
        work = self.root / "work"
        subprocess.run(["git", "init", "--bare", str(bare)], check=True, capture_output=True)
        subprocess.run(["git", "clone", str(bare), str(work)], check=True, capture_output=True)
        subprocess.run(["git", "-C", str(work), "config", "user.name", "Test"], check=True)
        subprocess.run(["git", "-C", str(work), "config", "user.email", "test@example.com"], check=True)
        subprocess.run(["git", "-C", str(work), "checkout", "-b", "main"], check=True, capture_output=True)
        (work / "package.json").write_text('{\n  "name": "shop",\n  "version": "1.2.3"\n}\n')
        subprocess.run(["git", "-C", str(work), "add", "package.json"], check=True)
        subprocess.run(["git", "-C", str(work), "commit", "-m", "init"], check=True, capture_output=True)
        subprocess.run(["git", "-C", str(work), "push", "-u", "origin", "main"], check=True, capture_output=True)

        subprocess.run(["git", "-C", str(work), "checkout", "-b", "staging"], check=True, capture_output=True)
        (work / "README.md").write_text("feature\n")
        subprocess.run(["git", "-C", str(work), "add", "README.md"], check=True)
        subprocess.run(["git", "-C", str(work), "commit", "-m", "feat"], check=True, capture_output=True)
        subprocess.run(["git", "-C", str(work), "push", "-u", "origin", "staging"], check=True, capture_output=True)

        with mock.patch.dict(
            "os.environ",
            {
                "GIT_AUTHOR_NAME": "Test",
                "GIT_AUTHOR_EMAIL": "test@example.com",
                "GIT_COMMITTER_NAME": "Test",
                "GIT_COMMITTER_EMAIL": "test@example.com",
            },
        ):
            for bump, expected in (("patch", "1.2.4"), ("minor", "1.3.0"), ("major", "2.0.0")):
                with self.subTest(bump=bump):
                    br, new, old = deploy._release_branch(
                        str(work), "example/shop", "main", f"release/staging-{bump}", merge_ref="staging", bump=bump
                    )
                    self.assertEqual((br, new, old), (f"release/staging-{bump}", expected, "1.2.3"))
                    pkg_raw = subprocess.run(
                        ["git", "-C", str(bare), "show", f"refs/heads/{br}:package.json"],
                        check=True, capture_output=True, text=True,
                    ).stdout
                    self.assertEqual(json.loads(pkg_raw)["version"], expected)

    def test_current_repo_versions_reads_tags_and_package_json(self):
        tp_dir = self.root / "tp"
        tp_dir.mkdir()
        subprocess.run(["git", "init", str(tp_dir)], check=True, capture_output=True)
        subprocess.run(["git", "-C", str(tp_dir), "config", "user.name", "Test"], check=True)
        subprocess.run(["git", "-C", str(tp_dir), "config", "user.email", "test@example.com"], check=True)
        (tp_dir / "README.md").write_text("x\n")
        subprocess.run(["git", "-C", str(tp_dir), "add", "README.md"], check=True)
        subprocess.run(["git", "-C", str(tp_dir), "commit", "-m", "init"], check=True, capture_output=True)
        subprocess.run(["git", "-C", str(tp_dir), "tag", "v0.5.49"], check=True)

        via_dir = self.root / "via-app"
        via_dir.mkdir()
        subprocess.run(["git", "init", str(via_dir)], check=True, capture_output=True)
        subprocess.run(["git", "-C", str(via_dir), "config", "user.name", "Test"], check=True)
        subprocess.run(["git", "-C", str(via_dir), "config", "user.email", "test@example.com"], check=True)
        (via_dir / "README.md").write_text("y\n")
        subprocess.run(["git", "-C", str(via_dir), "add", "README.md"], check=True)
        subprocess.run(["git", "-C", str(via_dir), "commit", "-m", "init"], check=True, capture_output=True)
        subprocess.run(["git", "-C", str(via_dir), "tag", "v0.2.0"], check=True)

        shop_dir = self.root / "shop"
        shop_dir.mkdir()
        (shop_dir / "package.json").write_text('{"name":"shop","version":"1.2.3"}\n')

        records.meta_set(self.con, "update_check", {"latest": "v0.5.51", "at": "2026-12-15T00:00:00"})
        self.con.commit()

        state = server._state(self.con)
        self.assertEqual(state["meta"]["repo_versions"]["tp"], "v0.5.51")
        self.assertEqual(state["meta"]["repo_versions"]["via-app"], "v0.2.0")
        self.assertEqual(state["meta"]["repo_versions"]["shop"], "v1.2.3")

        # Newer completed release row overrides stale local package.json checkout.
        self.con.execute(
            "INSERT INTO releases(day,repo,status,mode,version) VALUES ('2026-12-15','shop','done','all','1.2.4')"
        )
        self.con.commit()
        state2 = server._state(self.con)
        self.assertEqual(state2["meta"]["repo_versions"]["shop"], "v1.2.4")

    def test_state_caches_git_tag_and_update_version_probes(self):
        tp_dir = self.root / "tp"
        tp_dir.mkdir()
        subprocess.run(["git", "init", str(tp_dir)], check=True, capture_output=True)
        subprocess.run(["git", "-C", str(tp_dir), "config", "user.name", "Test"], check=True)
        subprocess.run(["git", "-C", str(tp_dir), "config", "user.email", "test@example.com"], check=True)
        (tp_dir / "README.md").write_text("v1\n")
        subprocess.run(["git", "-C", str(tp_dir), "add", "README.md"], check=True)
        subprocess.run(["git", "-C", str(tp_dir), "commit", "-m", "init"], check=True, capture_output=True)
        subprocess.run(["git", "-C", str(tp_dir), "tag", "v0.5.49"], check=True)
        # Create a newer tag on a detached/other commit so merge-base --is-ancestor returns 1.
        subprocess.run(["git", "-C", str(tp_dir), "checkout", "-b", "future"], check=True, capture_output=True)
        (tp_dir / "README.md").write_text("v2\n")
        subprocess.run(["git", "-C", str(tp_dir), "commit", "-am", "next"], check=True, capture_output=True)
        subprocess.run(["git", "-C", str(tp_dir), "tag", "v0.5.50"], check=True)
        subprocess.run(["git", "-C", str(tp_dir), "checkout", "-"], check=True, capture_output=True)

        via_dir = self.root / "via-app"
        via_dir.mkdir()
        subprocess.run(["git", "init", str(via_dir)], check=True, capture_output=True)
        subprocess.run(["git", "-C", str(via_dir), "config", "user.name", "Test"], check=True)
        subprocess.run(["git", "-C", str(via_dir), "config", "user.email", "test@example.com"], check=True)
        (via_dir / "README.md").write_text("y\n")
        subprocess.run(["git", "-C", str(via_dir), "add", "README.md"], check=True)
        subprocess.run(["git", "-C", str(via_dir), "commit", "-m", "init"], check=True, capture_output=True)
        subprocess.run(["git", "-C", str(via_dir), "tag", "v0.2.0"], check=True)

        shop_dir = self.root / "shop"
        shop_dir.mkdir()
        subprocess.run(["git", "init", str(shop_dir)], check=True, capture_output=True)
        subprocess.run(["git", "-C", str(shop_dir), "config", "user.name", "Test"], check=True)
        subprocess.run(["git", "-C", str(shop_dir), "config", "user.email", "test@example.com"], check=True)
        (shop_dir / "package.json").write_text('{"name":"shop","version":"1.2.3"}\n')
        subprocess.run(["git", "-C", str(shop_dir), "add", "package.json"], check=True)
        subprocess.run(["git", "-C", str(shop_dir), "commit", "-m", "pkg"], check=True, capture_output=True)
        subprocess.run(["git", "-C", str(shop_dir), "branch", "-M", "main"], check=True, capture_output=True)

        records.meta_set(self.con, "update_check", {"latest": "v0.5.50", "at": "2026-12-15T00:00:00"})
        self.con.commit()

        git_calls: list[list[str]] = []
        real_run = subprocess.run

        def spy_run(cmd, *args, **kwargs):
            if cmd and cmd[0] == "git":
                git_calls.append(list(cmd))
            return real_run(cmd, *args, **kwargs)

        now_t = [5000.0]
        with mock.patch.dict(os.environ, {"TP_RELEASE_VERSION": ""}), \
                mock.patch.object(http_tickets, "ROOT", tp_dir), \
                mock.patch.object(deploy, "ROOT", tp_dir), \
                mock.patch.object(update, "ROOT", tp_dir), \
                mock.patch.object(deploy.subprocess, "run", side_effect=spy_run), \
                mock.patch.object(update.subprocess, "run", side_effect=spy_run), \
                mock.patch.object(deploy.time, "monotonic", side_effect=lambda: now_t[0]), \
                mock.patch.object(update.time, "monotonic", side_effect=lambda: now_t[0]):
            # First call warms caches.
            st1 = server._state(self.con)
            self.assertEqual(st1["meta"]["repo_versions"]["via-app"], "v0.2.0")
            self.assertEqual(st1["meta"]["repo_versions"]["shop"], "v1.2.3")
            self.assertEqual(st1["meta"]["version"], {"current": "v0.5.49", "update": "v0.5.50"})
            self.assertTrue(any("tag" in c for c in git_calls))
            self.assertTrue(any("merge-base" in c for c in git_calls))

            # Second call hits cache: zero git subprocesses executed.
            git_calls.clear()
            st2 = server._state(self.con)
            self.assertEqual(git_calls, [])
            self.assertEqual(st2["meta"]["repo_versions"], st1["meta"]["repo_versions"])
            self.assertEqual(st2["meta"]["version"], st1["meta"]["version"])

            # Creating a new tag invalidates the tag cache via refs/tags mtime.
            real_run(["git", "-C", str(via_dir), "tag", "v0.3.0"], check=True)
            st3 = server._state(self.con)
            self.assertEqual(st3["meta"]["repo_versions"]["via-app"], "v0.3.0")
            self.assertTrue(any("tag" in c and str(via_dir) in c for c in git_calls))

            # Moving HEAD in tp_dir invalidates update.current() and update.newer() immediately.
            git_calls.clear()
            real_run(["git", "-C", str(tp_dir), "merge", "--ff-only", "v0.5.50"], check=True, capture_output=True)
            st4 = server._state(self.con)
            self.assertEqual(st4["meta"]["version"], {"current": "v0.5.50", "update": None})
            self.assertTrue(any("merge-base" in c for c in git_calls))

            # Explicit invalidation forces re-probe even within TTL.
            git_calls.clear()
            deploy.clear_repo_version_cache()
            update.clear_git_cache()
            st5 = server._state(self.con)
            self.assertEqual(st5["meta"]["repo_versions"]["via-app"], "v0.3.0")
            self.assertTrue(any("tag" in c for c in git_calls))
            self.assertTrue(any("merge-base" in c for c in git_calls))

            # TTL expiry forces re-probe on the next call.
            git_calls.clear()
            now_t[0] += max(deploy.REPO_VERSION_CACHE_TTL_S, update.GIT_CACHE_TTL_S) + 1.0
            server._state(self.con)
            self.assertTrue(any("tag" in c for c in git_calls))
            self.assertTrue(any("merge-base" in c for c in git_calls))


if __name__ == "__main__":
    unittest.main()
