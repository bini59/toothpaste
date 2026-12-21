"""TP-87: 프로젝트 추가 wizard backend (onboard.py): origin check, clone target inside clone_root, cached picker lists.
Run: python3 -m unittest discover tests"""
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from ticket_pilot import onboard as OB
from ticket_pilot import config_runtime
from ticket_pilot.integrations import asana
from ticket_pilot.integrations import github


def git(*a, cwd):
    subprocess.run(["git", *a], cwd=cwd, check=True, capture_output=True)


class PathTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def test_norm_github_ignores_spelling(self):
        for u in ("https://github.com/Alice/Repo.git", "https://github.com/alice/repo", "git@github.com:alice/repo.git",
                  "ssh://git@github.com/alice/repo.git", "alice/repo"):
            self.assertEqual(OB.norm_github(u), "alice/repo", u)

    def test_check_path(self):
        self.assertEqual(OB.check_path(str(self.tmp / "nope"), "o/r"),
                         {"exists": False, "is_git": False, "origin": None, "matches": False})
        self.assertEqual(OB.check_path(str(self.tmp), "o/r")["is_git"], False)
        git("init", "-q", cwd=self.tmp)
        r = OB.check_path(str(self.tmp), "o/r")
        self.assertEqual((r["is_git"], r["origin"], r["matches"]), (True, None, False))
        git("remote", "add", "origin", "git@github.com:O/r.git", cwd=self.tmp)
        self.assertTrue(OB.check_path(str(self.tmp), "o/r")["matches"])
        r = OB.check_path(str(self.tmp), "o/other")
        self.assertEqual((r["origin"], r["matches"]), ("git@github.com:O/r.git", False))

    def test_subfolder_and_relative_path_refused(self):
        git("init", "-q", cwd=self.tmp)
        git("remote", "add", "origin", "https://github.com/o/r", cwd=self.tmp)
        (self.tmp / "web").mkdir()
        self.assertTrue(OB.check_path(str(self.tmp) + "/", "o/r")["matches"])
        self.assertEqual(OB.check_path(str(self.tmp / "web"), "o/r")["matches"], False)
        with self.assertRaises(SystemExit):
            OB.check_path("relative/dir", "o/r")

    def test_bad_github_refused(self):
        for g in ("o", "o/r/x", "o/r; rm -rf /", "", None):
            with self.assertRaises(SystemExit):
                OB.check_path(str(self.tmp), g)


class CloneTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.root = self.tmp / "projects"
        self.root.mkdir()
        self.p = mock.patch.object(OB, "clone_root", lambda: Path(os.path.realpath(self.root)))
        self.p.start()
        self.addCleanup(mock.patch.stopall)
        mock.patch.object(github, "gh_env", return_value={}).start()

    def tearDown(self):
        self.p.stop()
        shutil.rmtree(self.tmp, ignore_errors=True)

    def test_target_outside_clone_root_refused(self):
        self.assertEqual(OB.clone_target("my-repo"), Path(os.path.realpath(self.root)) / "my-repo")
        for n in ("..", ".", "../x", "a/b", "/etc", "", None):
            with self.assertRaises(SystemExit, msg=n):
                OB.clone_target(n)
        (self.root / "link").symlink_to(self.tmp)  # a name that resolves outside
        with self.assertRaises(SystemExit):
            OB.clone_target("link")

    def test_existing_target_not_cloned(self):
        (self.root / "r").mkdir()
        (self.root / "r" / "keep.txt").write_text("x")
        with mock.patch.object(OB.threading, "Thread") as th:
            job = OB.start_clone("o/r", "r")
        th.assert_not_called()
        self.assertEqual(job["status"], "exists")
        self.assertEqual((self.root / "r" / "keep.txt").read_text(), "x")

    def test_clone_runs_gh_with_args_and_reports_stderr(self):
        done = mock.Mock(returncode=1, stderr="repository not found", stdout="")
        with mock.patch.object(OB.subprocess, "run", return_value=done) as run, \
             mock.patch.object(OB.threading, "Thread", lambda target, args, daemon: mock.Mock(start=lambda: target(*args))):
            job = OB.start_clone("o/r", "r")
        self.assertEqual(run.call_args[0][0], ["gh", "repo", "clone", "o/r", str(Path(os.path.realpath(self.root)) / "r")])
        st = OB.clone_status(job["id"])
        self.assertEqual((st["status"], st["error"]), ("error", "repository not found"))
        self.assertIsNone(OB.clone_status(99999))


class ListTest(unittest.TestCase):
    def setUp(self):
        OB._cache.clear()
        pm = {"repos": {"shop": {"github": "https://github.com/O/Shop.git"}}, "projects": [], "hidden_projects": {"2": "Old"}}
        self.p = [mock.patch.object(config_runtime, "project_map", lambda: pm), mock.patch.object(github, "gh_env", return_value={}),
                  mock.patch.object(config_runtime, "settings", lambda: {"asana_workspace_gid": "1"}),
                  mock.patch.dict(os.environ, {"TP_ASANA_FIXTURE": "unused"}),
                  mock.patch.object(asana, "_FIXTURE", {"/projects": {"data": [{"gid": "3", "name": "b"}, {"gid": "2", "name": "old"},
                                                                              {"gid": "1", "name": "A"}]}})]
        for p in self.p:
            p.start()

    def tearDown(self):
        for p in self.p:
            p.stop()
        OB._cache.clear()

    def test_github_cached_and_registered_filtered(self):
        out = mock.Mock(returncode=0, stdout='{"full_name":"o/shop","description":"z","default_branch":"main"}\n'
                                             '{"full_name":"o/new","description":null,"default_branch":"dev"}\n')
        with mock.patch.object(OB.subprocess, "run", return_value=out) as run:
            r1, r2 = OB.github_repos(), OB.github_repos()
            self.assertEqual(run.call_count, 1)
            self.assertEqual(r1, r2)
            self.assertEqual([r["full_name"] for r in r1["repos"]], ["o/new"])
            OB.github_repos(refresh=True)
            self.assertEqual(run.call_count, 2)
            with mock.patch.object(OB, "CACHE_S", 0):
                OB.github_repos()
            self.assertEqual(run.call_count, 3)
        self.assertIn("--paginate", run.call_args[0][0])

    def test_github_error_is_a_message(self):
        with mock.patch.object(OB.subprocess, "run", return_value=mock.Mock(returncode=1, stderr="not logged in", stdout="")):
            r = OB.github_repos()
        self.assertEqual(r["repos"], [])
        self.assertIn("not logged in", r["error"])

    def test_asana_cached_and_hidden_filtered(self):
        with mock.patch.object(asana, "asana_all", wraps=asana.asana_all) as aa:
            r = OB.asana_projects()
            OB.asana_projects()
            self.assertEqual(aa.call_count, 1)
        self.assertEqual(r, {"projects": [{"gid": "1", "name": "A"}, {"gid": "3", "name": "b"}]})

    def test_asana_error_is_a_message(self):
        with mock.patch.object(asana, "asana_all", side_effect=asana.AsanaError("Asana PAT not found")):
            r = OB.asana_projects()
        self.assertEqual((r["projects"], r["error"]), ([], "Asana PAT not found"))


class CreateRepoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.root = self.tmp / "projects"
        self.root.mkdir()
        OB._cache.clear()
        OB._cache_gen.clear()
        self._orig_jobs = dict(OB._jobs)
        mock.patch.object(OB, "clone_root", lambda: Path(os.path.realpath(self.root))).start()
        mock.patch.object(github, "gh_env", return_value={"GH_TOKEN": "tok"}).start()
        self.addCleanup(mock.patch.stopall)
        self.addCleanup(OB._cache.clear)
        self.addCleanup(OB._cache_gen.clear)
        self.addCleanup(lambda: (OB._jobs.clear(), OB._jobs.update(self._orig_jobs)))
        self.addCleanup(shutil.rmtree, self.tmp, True)

    def test_create_repo_defaults_parses_url_invalidates_cache_and_starts_clone(self):
        OB._cache["github"] = (9e12, [{"full_name": "example/old", "description": None, "default_branch": "main"}])
        created = mock.Mock(returncode=0, stdout="https://github.com/example/new-app\n", stderr="")
        fake_job = {"id": 77, "github": "example/new-app", "path": str(Path(os.path.realpath(self.root)) / "new-app"),
                    "status": "running", "error": None}
        with mock.patch.object(OB.subprocess, "run", return_value=created) as run, \
             mock.patch.object(OB, "start_clone", return_value=fake_job) as sc:
            res = OB.create_repo("new-app", owner="   ", description="   ")
        self.assertEqual(run.call_args[0][0], ["gh", "repo", "create", "new-app", "--private"])
        self.assertEqual(run.call_args.kwargs["env"], {"GH_TOKEN": "tok"})
        self.assertNotIn("github", OB._cache)
        sc.assert_called_once_with("example/new-app", "new-app")
        self.assertEqual(res, {"github": "example/new-app", "path": fake_job["path"], "clone": fake_job})

    def test_create_repo_with_owner_description_public_and_readme(self):
        created = mock.Mock(returncode=0, stdout="", stderr="")
        fake_job = {"id": 78, "github": "My-Org/demo.app", "path": str(Path(os.path.realpath(self.root)) / "demo.app"),
                    "status": "running", "error": None}
        with mock.patch.object(OB.subprocess, "run", return_value=created) as run, \
             mock.patch.object(OB, "start_clone", return_value=fake_job):
            res = OB.create_repo("demo.app", owner=" My-Org ", description=" - dash desc ", private=False, init_readme=True)
        self.assertEqual(run.call_count, 1)  # owner provided: no fallback gh api user call
        self.assertEqual(
            run.call_args[0][0],
            ["gh", "repo", "create", "My-Org/demo.app", "--public", "--description=- dash desc", "--add-readme"],
        )
        self.assertEqual(res["github"], "My-Org/demo.app")

    def test_create_repo_fallbacks_to_gh_api_user_when_stdout_has_no_url(self):
        create_res = mock.Mock(returncode=0, stdout="", stderr="")
        user_res = mock.Mock(returncode=0, stdout="alice\n", stderr="")
        fake_job = {"id": 79, "github": "alice/my-repo", "path": str(Path(os.path.realpath(self.root)) / "my-repo"),
                    "status": "running", "error": None}
        with mock.patch.object(OB.subprocess, "run", side_effect=[create_res, user_res]) as run, \
             mock.patch.object(OB, "start_clone", return_value=fake_job) as sc:
            res = OB.create_repo("my-repo")
        self.assertEqual(run.call_args_list[1][0][0], ["gh", "api", "user", "--jq", ".login"])
        self.assertEqual(run.call_args_list[1].kwargs["env"], {"GH_TOKEN": "tok"})
        sc.assert_called_once_with("alice/my-repo", "my-repo")
        self.assertEqual(res["github"], "alice/my-repo")

        OB._cache["github"] = (9e12, [])
        with mock.patch.object(OB.subprocess, "run", side_effect=[create_res, mock.Mock(returncode=1, stdout="")]):
            with self.assertRaises(OB.OnboardError) as ctx:
                OB.create_repo("my-repo-2")
        self.assertEqual(ctx.exception.status, 502)
        self.assertNotIn("github", OB._cache)

    def test_create_repo_validates_inputs(self):
        with mock.patch.object(OB.subprocess, "run") as run:
            for bad_name in ("", None, ".", "..", "../x", "a/b", "-flag", "--public", "bad name", "a;rm",
                             "foo.git", "FOO.GIT", "a" * 101):
                with self.subTest(name=bad_name), self.assertRaises(SystemExit):
                    OB.create_repo(bad_name)
            for bad_owner in (123, "o/r", "-bad", "bad-", "a" * 40, "bad owner", "o;ls"):
                with self.subTest(owner=bad_owner), self.assertRaises(SystemExit):
                    OB.create_repo("ok", owner=bad_owner)
            for bad_desc in (123, "line1\nline2", "tab\there", "x" * 351):
                with self.subTest(desc=bad_desc), self.assertRaises(SystemExit):
                    OB.create_repo("ok", description=bad_desc)
            for bad_flag in (None, 1, 0, "true", "false"):
                with self.subTest(private=bad_flag), self.assertRaises(SystemExit):
                    OB.create_repo("ok", private=bad_flag)
                with self.subTest(init_readme=bad_flag), self.assertRaises(SystemExit):
                    OB.create_repo("ok", init_readme=bad_flag)
            (self.root / "link").symlink_to(self.tmp)
            with self.assertRaises(SystemExit):
                OB.create_repo("link")
        run.assert_not_called()

        # Boundary lengths are accepted.
        created = mock.Mock(returncode=0, stdout="https://github.com/" + "a" * 39 + "/r\n", stderr="")
        fake_job = {"id": 80, "github": "a" * 39 + "/r", "path": str(Path(os.path.realpath(self.root)) / "r"),
                    "status": "running", "error": None}
        with mock.patch.object(OB.subprocess, "run", return_value=created), \
             mock.patch.object(OB, "start_clone", return_value=fake_job):
            OB.create_repo("r", owner="a" * 39, description="d" * 350)

    def test_create_repo_refuses_existing_local_path_without_calling_gh(self):
        (self.root / "taken").mkdir()
        (self.root / "taken" / "keep.txt").write_text("safe")
        with mock.patch.object(OB.subprocess, "run") as run:
            with self.assertRaises(OB.OnboardError) as ctx:
                OB.create_repo("taken", owner="example")
        self.assertEqual(ctx.exception.status, 409)
        self.assertIn("덮어쓰지 않았어요", str(ctx.exception))
        run.assert_not_called()
        self.assertEqual((self.root / "taken" / "keep.txt").read_text(), "safe")

    def test_create_repo_refuses_dangling_symlink_and_running_clone(self):
        dangling = self.root / "dangling"
        dangling.symlink_to(self.root / "missing-target")
        with mock.patch.object(OB.subprocess, "run") as run:
            with self.assertRaises(OB.OnboardError) as ctx:
                OB.create_repo("dangling")
        self.assertEqual(ctx.exception.status, 409)
        self.assertIn("dangling", str(ctx.exception))
        run.assert_not_called()

        target = str(Path(os.path.realpath(self.root)) / "busy")
        with mock.patch.dict(OB._jobs, {999: {"id": 999, "github": "o/busy", "path": target, "status": "running", "error": None}}), \
             mock.patch.object(OB.subprocess, "run") as run:
            with self.assertRaises(OB.OnboardError) as ctx:
                OB.create_repo("busy")
        self.assertEqual(ctx.exception.status, 409)
        self.assertIn("이미 클론하는 중", str(ctx.exception))
        run.assert_not_called()

    def test_create_repo_race_existing_target_on_clone_does_not_overwrite(self):
        OB._cache["github"] = (9e12, [])

        def create_and_race(*args, **kwargs):
            (self.root / "raced").mkdir()
            (self.root / "raced" / "keep.txt").write_text("race")
            return mock.Mock(returncode=0, stdout="https://github.com/example/raced\n", stderr="")

        with mock.patch.object(OB.subprocess, "run", side_effect=create_and_race), \
             mock.patch.object(OB.threading, "Thread") as th:
            res = OB.create_repo("raced")
        th.assert_not_called()
        self.assertNotIn("github", OB._cache)
        self.assertEqual(res["clone"]["status"], "exists")
        self.assertEqual((self.root / "raced" / "keep.txt").read_text(), "race")

        with mock.patch.object(OB.subprocess, "run", return_value=mock.Mock(returncode=0, stdout="https://github.com/example/busy2\n", stderr="")), \
             mock.patch.object(OB, "start_clone", side_effect=SystemExit("already cloning")):
            with self.assertRaises(OB.OnboardError) as ctx:
                OB.create_repo("busy2")
        self.assertEqual(ctx.exception.status, 409)
        self.assertIn("생성됐지만", str(ctx.exception))

    def test_create_repo_classifies_errors_and_keeps_cache(self):
        OB._cache["github"] = (9e12, [{"full_name": "example/existing"}])
        cases = (
            ("GraphQL: Name already exists on this account", "", 409, "이미 있어요"),
            ("HTTP 401: Bad credentials", "", 401, "인증에 실패"),
            ("API rate limit exceeded for user", "", 429, "요청 한도"),
            ("GraphQL: Resource not accessible by integration (403)", "", 403, "권한이 부족"),
            ("Could not resolve to an Organization with the login of 'ghost'.", "", 404, "owner를 찾지 못했어요"),
            ("unexpected error for example/app-404", "", 502, "app-404"),
            ("unexpected error for example/err-403", "", 502, "err-403"),
            ("unexpected error for example/lab-401", "", 502, "lab-401"),
            ("", "stdout only boom", 502, "stdout only boom"),
            ("", "", 502, "exit 1"),
        )
        for stderr, stdout, status, needle in cases:
            with self.subTest(status=status, needle=needle):
                failed = mock.Mock(returncode=1, stderr=stderr, stdout=stdout)
                with mock.patch.object(OB.subprocess, "run", return_value=failed):
                    with self.assertRaises(OB.OnboardError) as ctx:
                        OB.create_repo("dup", owner="example")
                self.assertEqual(ctx.exception.status, status)
                self.assertIn(needle, str(ctx.exception))
        self.assertIn("github", OB._cache)

    def test_create_repo_handles_timeout_missing_gh_oserror_and_env_errors(self):
        OB._cache["github"] = (9e12, [])
        with mock.patch.object(OB.subprocess, "run", side_effect=subprocess.TimeoutExpired(["gh"], 120)):
            with self.assertRaises(OB.OnboardError) as ctx:
                OB.create_repo("slow")
        self.assertEqual(ctx.exception.status, 504)
        self.assertNotIn("github", OB._cache)
        with mock.patch.object(OB.subprocess, "run", side_effect=FileNotFoundError("gh")):
            with self.assertRaises(OB.OnboardError) as ctx:
                OB.create_repo("nogh")
        self.assertEqual(ctx.exception.status, 500)
        with mock.patch.object(OB.subprocess, "run", side_effect=OSError("boom")):
            with self.assertRaises(OB.OnboardError) as ctx:
                OB.create_repo("oserr")
        self.assertEqual(ctx.exception.status, 500)
        with mock.patch.object(github, "gh_env", side_effect=github.GitHubNotConnected()):
            with self.assertRaises(OB.OnboardError) as ctx:
                OB.create_repo("noconn")
        self.assertEqual(ctx.exception.status, 400)
        with mock.patch.object(github, "gh_env", side_effect=RuntimeError("unreadable")):
            with self.assertRaises(OB.OnboardError) as ctx:
                OB.create_repo("badenv")
        self.assertEqual(ctx.exception.status, 500)

    def test_invalidate_github_cache_prevents_inflight_stale_write(self):
        def slow_fetch():
            OB.invalidate_github_cache()
            return [{"full_name": "example/stale"}]

        res = OB._cached("github", slow_fetch, refresh=True)
        self.assertEqual(res, [{"full_name": "example/stale"}])
        self.assertNotIn("github", OB._cache)


if __name__ == "__main__":
    unittest.main()
