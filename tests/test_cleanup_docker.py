"""cleanup.compose_down: compose containers started from a removed worktree go with it (TOOTHPASTE-135)."""
import json
import os
import sqlite3
import stat
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from ticket_pilot import cleanup

FAKE_DOCKER = r'''#!/usr/bin/env python3
import json, os, sys
d = os.environ["FAKE_DOCKER_DIR"]
with open(os.path.join(d, "calls.jsonl"), "a") as f:
    f.write(json.dumps({"argv": sys.argv[1:], "cwd": os.getcwd(), "compose_file": os.environ.get("COMPOSE_FILE")}) + "\n")
if sys.argv[1] == "ps":
    if os.path.exists(os.path.join(d, "down")):
        sys.exit("Cannot connect to the Docker daemon")
    sys.stdout.write(open(os.path.join(d, "ps.txt")).read())
elif os.path.exists(os.path.join(d, "fail")):
    sys.exit("boom")
'''


class ComposeDownTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)
        bin_dir = self.dir / "bin"
        bin_dir.mkdir()
        docker = bin_dir / "docker"
        docker.write_text(FAKE_DOCKER)
        docker.chmod(docker.stat().st_mode | stat.S_IXUSR)
        env = mock.patch.dict(os.environ, PATH=f"{bin_dir}{os.pathsep}{os.environ['PATH']}", FAKE_DOCKER_DIR=str(self.dir), COMPOSE_FILE="/elsewhere/compose.yml")
        env.start()
        self.addCleanup(env.stop)
        self.wt = self.dir / "worktrees" / "site" / "t-1"
        self.wt.mkdir(parents=True)
        self.con = sqlite3.connect(":memory:")
        self.events = []
        ev = mock.patch.object(cleanup, "event", side_effect=lambda con, kind, msg, *a: self.events.append((kind, msg)))
        ev.start()
        self.addCleanup(ev.stop)

    def ps(self, *rows):
        (self.dir / "ps.txt").write_text("".join("\t".join(r) + "\n" for r in rows))

    def calls(self):
        f = self.dir / "calls.jsonl"
        return [json.loads(ln) for ln in f.read_text().splitlines()] if f.exists() else []

    def test_downs_projects_from_the_worktree_and_leaves_the_main_checkout(self):
        wt = str(self.wt)
        self.ps(("c1", "cpr-dashboard-pti141", "pti-141", wt),
                ("c2", "cpr-db-pti141", "pti-141", wt + "/docker"),
                ("c3", "cpr-dashboard", "pti-133", str(self.dir / "repos" / "site")),
                ("c4", "sibling", "t-10", wt + "0"),  # worktree t-10 is not under t-1
                ("c5", "mixed-wt", "shared", wt),
                ("c6", "mixed-main", "shared", str(self.dir / "repos" / "site")))
        downed = cleanup.compose_down(self.con, wt + "/")
        self.assertEqual(sorted(downed), ["cpr-dashboard-pti141", "cpr-db-pti141", "mixed-wt"])
        actions = [c for c in self.calls() if c["argv"][0] != "ps"]
        self.assertEqual(sorted(c["argv"] for c in actions),
                         [["compose", "-p", "pti-141", "down"], ["rm", "-f", "c5"]])
        self.assertTrue(all(c["cwd"] == "/" and c["compose_file"] is None for c in actions))
        self.assertEqual(self.events, [])

    def test_label_through_a_symlink_matches(self):
        link = self.dir / "link"
        link.symlink_to(self.wt.parent)
        self.ps(("c1", "x", "p", str(link / "t-1")))
        self.assertEqual(cleanup.compose_down(self.con, str(self.wt)), ["x"])

    def test_no_docker_or_daemon_down_is_silent(self):
        self.ps(("c1", "x", "p", str(self.wt)))
        (self.dir / "down").touch()
        self.assertEqual(cleanup.compose_down(self.con, str(self.wt)), [])
        self.assertEqual([c["argv"][0] for c in self.calls()], ["ps"])
        with mock.patch.object(cleanup.shutil, "which", return_value=None):
            self.assertEqual(cleanup.compose_down(self.con, str(self.wt)), [])
        self.assertEqual(len(self.calls()), 1)
        self.assertEqual(self.events, [])

    def test_failed_down_is_an_error_event_and_removal_goes_on(self):
        self.ps(("c1", "x", "p", str(self.wt)))
        (self.dir / "fail").touch()
        self.assertEqual(cleanup.compose_down(self.con, str(self.wt)), [])
        self.assertEqual(self.events[0][0], "error")
        self.assertIn("boom", self.events[0][1])

    def test_remove_reports_the_containers_in_its_note(self):
        self.ps(("c1", "cpr-dashboard-pti141", "pti-141", str(self.wt)))
        with mock.patch.object(cleanup.worktree_dev, "stop"), mock.patch.object(cleanup, "_legacy", return_value=False), \
                mock.patch.object(cleanup.R, "remove") as remove, \
                mock.patch.object(cleanup, "_drop_branch", return_value="로컬 브랜치 없음"):
            note = cleanup.remove(self.con, str(self.wt), str(self.dir / "repos" / "site"), "")
        remove.assert_called_once()
        self.assertEqual(note, "Docker 컨테이너 내림: cpr-dashboard-pti141, 워크트리 삭제, 로컬 브랜치 없음")


if __name__ == "__main__":
    unittest.main()
