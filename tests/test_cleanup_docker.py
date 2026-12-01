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
a = sys.argv[1:]
with open(os.path.join(d, "calls.jsonl"), "a") as f:
    f.write(json.dumps({"argv": a, "cwd": os.getcwd(), "compose_file": os.environ.get("COMPOSE_FILE")}) + "\n")
sf = os.path.join(d, "state.json")
st = json.load(open(sf))  # {"containers": [[id, name, project, working_dir]], "fail": [first argv words]}
if os.path.exists(os.path.join(d, "down")):
    sys.exit("Cannot connect to the Docker daemon")
if a[0] in st.get("fail", []):
    sys.exit("boom")
if a[0] == "info":
    print("27.0.0")
elif a[0] == "ps":
    for c in st["containers"]:
        print("\t".join(c))
elif a[0] == "compose":
    assert a[1] == "-p" and a[3:] == ["down", "--remove-orphans"], a
    st["containers"] = [c for c in st["containers"] if c[2] != a[2]]
elif a[0] == "rm":
    st["containers"] = [c for c in st["containers"] if c[0] not in a[2:]]
json.dump(st, open(sf, "w"))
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
        env = mock.patch.dict(os.environ, PATH=f"{bin_dir}{os.pathsep}{os.environ['PATH']}", FAKE_DOCKER_DIR=str(self.dir),
                              COMPOSE_FILE="/elsewhere/compose.yml")
        env.start()
        self.addCleanup(env.stop)
        self.wt = self.dir / "worktrees" / "site" / "t-1"
        self.wt.mkdir(parents=True)
        self.main = str(self.dir / "repos" / "site")
        self.con = sqlite3.connect(":memory:")
        self.events = []
        ev = mock.patch.object(cleanup, "event", side_effect=lambda con, kind, msg, *a: self.events.append((kind, msg)))
        ev.start()
        self.addCleanup(ev.stop)

    def ps(self, *rows, fail=()):
        (self.dir / "state.json").write_text(json.dumps({"containers": [list(r) for r in rows], "fail": list(fail)}))

    def left(self):
        return sorted(c[0] for c in json.loads((self.dir / "state.json").read_text())["containers"])

    def calls(self):
        f = self.dir / "calls.jsonl"
        return [json.loads(ln) for ln in f.read_text().splitlines()] if f.exists() else []

    def remove(self, side_effect=None):
        with mock.patch.object(cleanup.worktree_dev, "stop"), mock.patch.object(cleanup, "_legacy", return_value=False), \
                mock.patch.object(cleanup.R, "remove", side_effect=side_effect) as remove, \
                mock.patch.object(cleanup, "_drop_branch", return_value="로컬 브랜치 없음"):
            return cleanup.remove(self.con, str(self.wt), self.main, ""), remove

    def test_down_takes_the_worktree_projects_down(self):
        wt = str(self.wt)
        self.ps(("c1", "dash-t1", "t-1", wt), ("c2", "db-t1", "t-1", wt + "/docker"), ("c3", "dash", "site", self.main))
        note, remove = self.remove()
        remove.assert_called_once()
        self.assertEqual(note, "Docker 컨테이너 내림: dash-t1, db-t1, 워크트리 삭제, 로컬 브랜치 없음")
        self.assertEqual(self.left(), ["c3"])
        self.assertIn(["compose", "-p", "t-1", "down", "--remove-orphans"], [c["argv"] for c in self.calls()])  # no -v: volumes stay
        self.assertTrue(all(c["cwd"] == "/" and c["compose_file"] is None for c in self.calls()))
        self.assertEqual(self.events, [("cleanup", "t-1: Docker 컨테이너 내림: dash-t1, db-t1")])

    def test_main_checkout_containers_stay(self):
        wt = str(self.wt)
        self.ps(("c1", "mixed-wt", "site", wt), ("c2", "mixed-main", "site", self.main),
                ("c3", "sibling", "t-10", wt + "0"))  # worktree t-10 is not under t-1
        self.assertEqual(cleanup.compose_down(wt + "/"), ["mixed-wt"])
        self.assertEqual(self.left(), ["c2", "c3"])
        argv = [c["argv"] for c in self.calls()]
        self.assertIn(["rm", "-f", "c1"], argv)
        self.assertFalse(any(a[0] == "compose" for a in argv))  # `compose -p site down` would take the main checkout's

    def test_label_through_a_symlink_matches(self):
        link = self.dir / "link"
        link.symlink_to(self.wt)
        self.ps(("c1", "x", "t-1", str(link)))
        self.assertEqual(cleanup.compose_down(str(self.wt)), ["x"])

    def test_no_docker_or_daemon_down_is_skipped(self):
        self.ps(("c1", "x", "t-1", str(self.wt)))
        (self.dir / "down").touch()
        note, remove = self.remove()
        self.assertEqual(note, "워크트리 삭제, 로컬 브랜치 없음")
        remove.assert_called_once()
        self.assertEqual([c["argv"][0] for c in self.calls()], ["info"])
        with mock.patch.object(cleanup.shutil, "which", return_value=None):
            self.assertEqual(cleanup.compose_down(str(self.wt)), [])
        self.assertEqual(len(self.calls()), 1)
        self.assertEqual(self.events, [])

    def test_failed_listing_keeps_the_worktree(self):
        self.ps(("c1", "x", "t-1", str(self.wt)), fail=["ps"])
        with self.assertRaises(cleanup.DockerError) as ctx:
            self.remove()
        self.assertIn("boom", str(ctx.exception))
        self.assertEqual(self.events, [])

    def test_failed_down_keeps_the_worktree_and_records_what_went(self):
        wt = str(self.wt)
        self.ps(("c1", "a", "p1", wt), ("c2", "b", "p2", wt), ("c3", "c", "p2", self.main), fail=["compose"])
        with mock.patch.object(cleanup.worktree_dev, "stop"), mock.patch.object(cleanup.R, "remove") as remove:
            with self.assertRaises(cleanup.DockerError) as ctx:
                cleanup.remove(self.con, wt, self.main, "")
        remove.assert_not_called()
        self.assertEqual(ctx.exception.downed, [])  # p1 first (compose down failed), p2 not reached
        self.assertEqual(self.left(), ["c1", "c2", "c3"])
        self.ps(("c1", "a", "p1", wt), ("c2", "b", "p2", wt), ("c3", "c", "p2", self.main), fail=["rm"])
        with self.assertRaises(cleanup.DockerError) as ctx:
            self.remove()
        self.assertEqual(ctx.exception.downed, ["a"])
        self.assertEqual(self.events, [("cleanup", "t-1: Docker 컨테이너 내림: a")])  # p1 went before p2 failed

    def test_docker_cleanup_is_recorded_when_the_worktree_removal_fails(self):
        self.ps(("c1", "dash-t1", "t-1", str(self.wt)))
        with self.assertRaises(RuntimeError):
            self.remove(side_effect=RuntimeError("locked"))
        self.assertEqual(self.events, [("cleanup", "t-1: Docker 컨테이너 내림: dash-t1")])


if __name__ == "__main__":
    unittest.main()
