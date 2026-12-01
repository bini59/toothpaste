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
    f.write(json.dumps({"argv": a, "cwd": os.getcwd(), "compose_file": os.environ.get("COMPOSE_FILE"),
                        "context": os.environ.get("DOCKER_CONTEXT")}) + "\n")
sf = os.path.join(d, "state.json")
st = json.load(open(sf))  # {"containers": [[id, name, project, working_dir]], "networks": {id: [project, attached]}, "fail": [ids]}
if a[:2] == ["context", "show"]:
    print(st.get("context", "desktop-linux"))
    sys.exit()
if os.path.exists(os.path.join(d, "down")):
    sys.exit("Cannot connect to the Docker daemon")
# a container is attached to every network of its project, unless "remembers" lists the NetworkIDs it keeps
def label(flt):
    return flt.split("=", 2)[2] if flt.count("=") == 2 else None
if a[0] == "info":
    if st.get("infos"):  # answers of the next `docker info` calls (null: unreachable), e.g. a transient failure
        out = st["infos"].pop(0)
        json.dump(st, open(sf, "w"))
        if out is None:
            sys.exit("Cannot connect to the Docker daemon")
        print(out)
        sys.exit()
    if st.get("info_down"):
        sys.exit("Cannot connect to the Docker daemon")
    ctx = os.environ.get("DOCKER_CONTEXT") or st.get("context", "desktop-linux")
    print(st.get("daemons", {}).get(ctx) or st.get("daemon", "d1/host"))
elif a[0] == "ps" and a[a.index("--filter") + 1].startswith("id="):
    cid = a[a.index("--filter") + 1][3:]
    print("\n".join(c[0] for c in st["containers"] if c[0] == cid))
elif a[0] == "ps":
    proj = label(a[a.index("--filter") + 1])
    for c in st["containers"]:
        if proj is None:
            print("\t".join(c))
        elif c[2] == proj:
            print(c[0])
    if proj is None:  # right after the worktree listing, e.g. the context is switched or the daemon goes away
        st.update(st.pop("after_list", {}))
elif a[0] == "inspect":
    for cid in a[a.index("-f") + 2:]:
        proj = next(c[2] for c in st["containers"] if c[0] == cid)
        ids = st.get("remembers", {}).get(cid) or [n for n, (p, _) in st["networks"].items() if p == proj]
        print("".join(n + "\t" for n in ids))
elif a[0] == "stop":
    pass
elif a[0] == "rm":
    if a[2] in st.get("fail", []):
        sys.exit("boom")
    if a[2] in st.get("vanish", []):  # removed elsewhere meanwhile
        st["containers"] = [c for c in st["containers"] if c[0] != a[2]]
        json.dump(st, open(sf, "w"))
        sys.exit("No such container")
    st["containers"] = [c for c in st["containers"] if c[0] != a[2]]
    if a[2] in st.get("creates", {}):  # something else starts a container of the project meanwhile
        st["containers"].append(st["creates"].pop(a[2]))
    if a[2] in st.get("gone", {}):  # another checkout's container is being replaced meanwhile
        st["containers"] = [c for c in st["containers"] if c[0] != st["gone"].pop(a[2])]
    if a[2] in st.get("new_nets", {}):  # the main checkout's `compose up` creates a network meanwhile
        st["networks"].update(st["new_nets"].pop(a[2]))
elif a[:2] == ["network", "ls"]:
    proj = label(a[a.index("--filter") + 1])
    print("\n".join(n for n, (p, _) in st["networks"].items() if p == proj))
elif a[:2] == ["network", "inspect"]:
    print(st["networks"][a[-1]][1])
elif a[:2] == ["network", "rm"]:
    del st["networks"][a[2]]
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
        env = mock.patch.dict(os.environ, PATH=f"{bin_dir}{os.pathsep}{os.environ['PATH']}", FAKE_DOCKER_DIR=str(self.dir), COMPOSE_FILE="/elsewhere/compose.yml")
        env.start()
        self.addCleanup(env.stop)
        self.wt = self.dir / "worktrees" / "site" / "t-1"
        self.wt.mkdir(parents=True)
        self.con = sqlite3.connect(":memory:")
        self.con.row_factory = sqlite3.Row
        self.con.execute("CREATE TABLE meta (k TEXT PRIMARY KEY, v TEXT)")
        self.events = []
        ev = mock.patch.object(cleanup, "event", side_effect=lambda con, kind, msg, *a: self.events.append((kind, msg)))
        ev.start()
        self.addCleanup(ev.stop)

    def ps(self, *rows, networks=None, fail=(), creates=None, new_nets=None, gone=None, remembers=None, vanish=()):
        self.state = {"containers": [list(r) for r in rows], "networks": networks or {}, "fail": list(fail),
                      "vanish": list(vanish),
                      "creates": creates or {}, "new_nets": new_nets or {}, "gone": gone or {},
                      "remembers": remembers or {}}
        self.save()

    def save(self):
        (self.dir / "state.json").write_text(json.dumps(self.state))

    def load(self):
        return json.loads((self.dir / "state.json").read_text())

    def calls(self):
        f = self.dir / "calls.jsonl"
        return [json.loads(ln) for ln in f.read_text().splitlines()] if f.exists() else []

    def test_removes_only_the_worktree_containers_by_id(self):
        wt, main = str(self.wt), str(self.dir / "repos" / "site")
        self.ps(("c1", "cpr-dashboard-pti141", "pti-141", wt),
                ("c2", "cpr-db-pti141", "pti-141", wt + "/docker"),
                ("c7", "pti-141-run-1a2b", "pti-141", wt),  # one-off `compose run` container
                ("c3", "cpr-dashboard", "pti-133", main),
                ("c4", "sibling", "t-10", wt + "0"),  # worktree t-10 is not under t-1
                ("c5", "mixed-wt", "shared", wt),
                ("c6", "mixed-main", "shared", main),
                networks={"n1": ["pti-141", 0], "n2": ["shared", 1], "n3": ["pti-133", 1]})
        downed = cleanup.compose_down(self.con, wt + "/")
        self.assertEqual(sorted(downed), ["cpr-dashboard-pti141", "cpr-db-pti141", "mixed-wt", "pti-141-run-1a2b"])
        st = self.load()
        self.assertEqual(sorted(c[0] for c in st["containers"]), ["c3", "c4", "c6"])
        self.assertEqual(sorted(st["networks"]), ["n2", "n3"])  # n1: project empty and nothing attached
        calls = self.calls()
        self.assertFalse(any(c["argv"][0] == "compose" for c in calls))
        self.assertTrue(all(c["cwd"] == "/" and c["compose_file"] is None for c in calls[1:]))
        self.assertEqual(self.events, [])

    def test_a_container_created_meanwhile_stays_with_its_network(self):
        main = str(self.dir / "repos" / "site")
        self.ps(("c1", "x", "p", str(self.wt)), networks={"n1": ["p", 0]}, creates={"c1": ["c9", "main-x", "p", main]})
        self.assertEqual(cleanup.compose_down(self.con, str(self.wt)), ["x"])
        st = self.load()
        self.assertEqual([c[0] for c in st["containers"]], ["c9"])
        self.assertEqual(list(st["networks"]), ["n1"])

    def test_shared_project_keeps_its_networks_even_if_emptied_meanwhile(self):
        main = str(self.dir / "repos" / "site")
        # the main checkout's container is being replaced: gone by the time the worktree's is removed
        self.ps(("c1", "x", "p", str(self.wt)), ("c2", "main-x", "p", main), networks={"n1": ["p", 0]},
                gone={"c1": "c2"})
        self.assertEqual(cleanup.compose_down(self.con, str(self.wt)), ["x"])
        self.assertEqual(self.load()["containers"], [])
        self.assertEqual(list(self.load()["networks"]), ["n1"])
        self.assertFalse(any(c["argv"][0] in ("network", "inspect") for c in self.calls()))

    def test_network_created_meanwhile_under_the_same_project_stays(self):
        self.ps(("c1", "x", "p", str(self.wt)), networks={"n1": ["p", 0]}, new_nets={"c1": {"n9": ["p", 0]}})
        self.assertEqual(cleanup.compose_down(self.con, str(self.wt)), ["x"])
        self.assertEqual(list(self.load()["networks"]), ["n9"])  # n1 was the worktree's; n9 is not touched
        self.assertNotIn(["network", "inspect", "-f", "{{len .Containers}}", "n9"], [c["argv"] for c in self.calls()])

    def test_network_recreated_under_the_same_name_stays(self):
        # the stopped worktree container still holds the ID of a removed network; the main checkout has since
        # created a network with the same name (new ID n9) and not yet attached a container to it
        self.ps(("c1", "x", "p", str(self.wt)), networks={"n9": ["p", 0]}, remembers={"c1": ["old1"]})
        self.assertEqual(cleanup.compose_down(self.con, str(self.wt)), ["x"])
        self.assertEqual(list(self.load()["networks"]), ["n9"])
        self.assertFalse(any(c["argv"][:2] == ["network", "rm"] for c in self.calls()))

    def test_only_the_networks_the_worktree_containers_used_go(self):
        # "back" lost its last container before the cleanup: no container ties it to this worktree, so it stays
        self.ps(("c1", "front", "p", str(self.wt)), networks={"n1": ["p", 0], "n2": ["p", 0]}, remembers={"c1": ["n1"]})
        self.assertEqual(cleanup.compose_down(self.con, str(self.wt)), ["front"])
        self.assertEqual(list(self.load()["networks"]), ["n2"])

    def test_attached_network_stays(self):
        self.ps(("c1", "x", "p", str(self.wt)), networks={"n1": ["p", 1]})
        cleanup.compose_down(self.con, str(self.wt))
        self.assertEqual(list(self.load()["networks"]), ["n1"])

    def test_label_through_a_symlink_matches(self):
        link = self.dir / "link"
        link.symlink_to(self.wt.parent)
        self.ps(("c1", "x", "p", str(link / "t-1")))
        self.assertEqual(cleanup.compose_down(self.con, str(self.wt)), ["x"])

    def test_no_docker_or_daemon_down_is_silent(self):
        self.ps(("c1", "x", "p", str(self.wt)))
        (self.dir / "down").touch()
        self.assertEqual(cleanup.compose_down(self.con, str(self.wt)), [])
        self.assertEqual([c["argv"][0] for c in self.calls()], ["context", "info", "ps"])
        with mock.patch.object(cleanup.shutil, "which", return_value=None):
            self.assertEqual(cleanup.compose_down(self.con, str(self.wt)), [])
        self.assertEqual(len(self.calls()), 3)
        self.assertEqual(self.events, [])

    def test_failed_removal_is_an_error_event_and_raises(self):
        self.ps(("c1", "x", "p", str(self.wt)), ("c2", "y", "p", str(self.wt)), networks={"n1": ["p", 0]}, fail=["c1"])
        with self.assertRaises(cleanup.DockerLeft) as ctx:
            cleanup.compose_down(self.con, str(self.wt))
        self.assertEqual((ctx.exception.left, ctx.exception.downed), (["x"], ["y"]))
        self.assertEqual([k for k, _ in self.events], ["error"])
        self.assertIn("boom", self.events[0][1])
        self.assertEqual(list(self.load()["networks"]), ["n1"])  # c1 still in the project

    def test_container_removed_elsewhere_meanwhile_is_not_a_failure(self):
        self.ps(("c1", "x", "p", str(self.wt)), ("c2", "y", "p", str(self.wt)), vanish=["c1"])
        self.assertEqual(cleanup.compose_down(self.con, str(self.wt)), ["y"])

    def _remove(self, **kw):
        with mock.patch.object(cleanup.worktree_dev, "stop"), mock.patch.object(cleanup, "_legacy", return_value=False), \
                mock.patch.object(cleanup.R, "remove", **kw) as remove, \
                mock.patch.object(cleanup, "_drop_branch", return_value="로컬 브랜치 없음"):
            try:
                return cleanup.remove(self.con, str(self.wt), str(self.dir / "repos" / "site"), ""), remove
            except Exception as e:  # noqa: BLE001
                return e, remove

    def test_daemon_lost_after_listing_keeps_the_worktree_for_a_retry(self):
        self.ps(("c1", "x", "p", str(self.wt)), ("c2", "y", "p", str(self.wt)), fail=["c1"])
        res, remove = self._remove()
        self.assertIsInstance(res, cleanup.DockerLeft)
        remove.assert_not_called()
        self.assertIn(("cleanup", "t-1: Docker 컨테이너 내림: y"), self.events)
        # the daemon is back: the next cleanup takes the container that was left, then the worktree
        self.state = self.load() | {"fail": []}
        self.save()
        self.events.clear()
        res, remove = self._remove()
        self.assertEqual(res, "Docker 컨테이너 내림: x, 워크트리 삭제, 로컬 브랜치 없음")
        remove.assert_called_once()
        self.assertEqual(self.load()["containers"], [])

    def test_daemon_still_down_at_the_next_cleanup_keeps_the_worktree(self):
        self.ps(("c1", "x", "p", str(self.wt)), ("c2", "y", "p", str(self.wt)), fail=["c1"])
        res, remove = self._remove()
        self.assertIsInstance(res, cleanup.DockerLeft)
        self.con.rollback()  # cleanup_scan rolls back on the error; the record of what is left must survive it
        # the daemon is still unreachable when the next cleanup starts: no listing, but c1 is not confirmed gone
        (self.dir / "down").touch()
        for _ in range(2):
            res, remove = self._remove()
            self.assertIsInstance(res, cleanup.DockerLeft)
            self.assertEqual((res.left, res.downed), (["x"], []))
            remove.assert_not_called()
            self.con.rollback()
        with mock.patch.object(cleanup.shutil, "which", return_value=None):
            res, remove = self._remove()
        self.assertIsInstance(res, cleanup.DockerLeft)
        remove.assert_not_called()
        # Docker is back: c1 goes, then the worktree, and the record is dropped
        (self.dir / "down").unlink()
        self.state = self.load() | {"fail": []}
        self.save()
        res, remove = self._remove()
        self.assertEqual(res, "Docker 컨테이너 내림: x, 워크트리 삭제, 로컬 브랜치 없음")
        remove.assert_called_once()
        self.assertEqual(self.con.execute("SELECT count(*) FROM meta").fetchone()[0], 0)

    def test_record_is_dropped_when_the_left_container_is_gone_by_the_next_listing(self):
        self.ps(("c1", "x", "p", str(self.wt)), fail=["c1"])
        res, _ = self._remove()
        self.assertIsInstance(res, cleanup.DockerLeft)
        self.state = self.load() | {"containers": []}  # removed by hand meanwhile
        self.save()
        res, remove = self._remove()
        self.assertEqual(res, "워크트리 삭제, 로컬 브랜치 없음")
        self.assertEqual(self.con.execute("SELECT count(*) FROM meta").fetchone()[0], 0)

    def test_another_daemon_does_not_clear_what_was_left_on_the_first(self):
        # Docker Desktop on Linux: c1 is left there, then Desktop stops and the CLI falls back to a separate Engine
        self.ps(("c1", "x", "p", str(self.wt)), fail=["c1"])
        res, _ = self._remove()
        self.assertIsInstance(res, cleanup.DockerLeft)
        self.con.rollback()
        desktop = self.load() | {"fail": []}
        self.state = {**desktop, "containers": [["e1", "z", "q", str(self.wt)]], "daemon": "e2/engine"}
        self.save()
        for _ in range(2):
            res, remove = self._remove()
            self.assertIsInstance(res, cleanup.DockerLeft)
            self.assertEqual(res.left, ["x"])
            remove.assert_not_called()
            self.con.rollback()
        self.assertEqual(self.load()["containers"], [])  # the Engine's own worktree container still went
        self.assertIn(("cleanup", "t-1: Docker 컨테이너 내림: z"), self.events)
        # Desktop is back: c1 goes, then the worktree, and the record is dropped
        self.state = desktop
        self.save()
        res, remove = self._remove()
        self.assertEqual(res, "Docker 컨테이너 내림: x, 워크트리 삭제, 로컬 브랜치 없음")
        remove.assert_called_once()
        self.assertEqual(self.con.execute("SELECT count(*) FROM meta").fetchone()[0], 0)

    def test_context_switched_during_a_cleanup_does_not_clear_another_daemons_record(self):
        # c1 is left on Desktop; the CLI is on the Engine (`default`) when the next cleanup starts, and Desktop
        # starts right after the listing and takes over the current context
        self.ps(("c1", "x", "p", str(self.wt)), fail=["c1"])
        res, _ = self._remove()
        self.assertIsInstance(res, cleanup.DockerLeft)
        self.con.rollback()
        desktop = self.load() | {"fail": []}
        self.state = {**desktop, "containers": [], "context": "default", "daemons": {"default": "e2/engine"},
                      "after_list": {"context": "desktop-linux"}}
        self.save()
        start = len(self.calls())
        res, remove = self._remove()
        self.assertIsInstance(res, cleanup.DockerLeft)
        self.assertEqual(res.left, ["x"])
        remove.assert_not_called()
        self.assertEqual({c["context"] for c in self.calls()[start + 1:]}, {"default"})  # all on the pinned context
        self.con.rollback()
        self.state = desktop  # now on Desktop (the fake keeps one container list): c1 goes, then the worktree
        self.save()
        res, remove = self._remove()
        self.assertEqual(res, "Docker 컨테이너 내림: x, 워크트리 삭제, 로컬 브랜치 없음")
        self.assertEqual(self.con.execute("SELECT count(*) FROM meta").fetchone()[0], 0)

    def test_daemon_changed_after_the_listing_keeps_the_listed_containers_and_the_worktree(self):
        for after in ({"daemon": "e9/other"}, {"info_down": True}):
            with self.subTest(after=after):
                self.con.execute("DELETE FROM meta")
                self.ps(("c1", "x", "p", str(self.wt)), ("c2", "y", "p", str(self.wt)))
                self.state["after_list"] = after
                self.save()
                res, remove = self._remove()
                self.assertIsInstance(res, cleanup.DockerLeft)
                self.assertEqual((res.left, res.downed), (["x", "y"], []))
                remove.assert_not_called()
                self.con.rollback()
                self.assertEqual(self.load()["containers"], [["c1", "x", "p", str(self.wt)], ["c2", "y", "p", str(self.wt)]])
                # the listing is not confirmed: recorded once, with every daemon that may have answered it
                on = ["d1/host", "e9/other"] if "daemon" in after else ["d1/host"]
                self.assertEqual(cleanup.meta_get(self.con, cleanup.DOCKER_LEFT + os.path.realpath(self.wt)),
                                 {"?": {"c1": {"name": "x", "on": on}, "c2": {"name": "y", "on": on}}})
                # back on d1 only (e9 never answers again): d1 has the containers, so they were d1's; they go, the
                # record with them, then the worktree
                self.state = self.load() | {"daemon": "d1/host", "info_down": False}
                self.save()
                res, remove = self._remove()
                self.assertEqual(res, "Docker 컨테이너 내림: x, y, 워크트리 삭제, 로컬 브랜치 없음")
                self.assertEqual(self.con.execute("SELECT count(*) FROM meta").fetchone()[0], 0)

    def test_daemon_changed_after_the_removals_keeps_the_record_on_the_listed_daemon(self):
        self.ps(("c1", "x", "p", str(self.wt)))
        self.state["infos"] = ["d1/host", "d1/host", "e9/other"]  # before and after the listing, after the last command
        self.save()
        res, remove = self._remove()
        self.assertIsInstance(res, cleanup.DockerLeft)
        remove.assert_not_called()
        self.con.rollback()
        self.assertEqual(cleanup.meta_get(self.con, cleanup.DOCKER_LEFT + os.path.realpath(self.wt)),
                         {"d1/host": {"c1": "x"}})
        res, remove = self._remove()  # d1 confirms c1 gone
        self.assertEqual(res, "워크트리 삭제, 로컬 브랜치 없음")

    def test_first_identification_failing_once_does_not_skip_the_containers(self):
        self.ps(("c1", "x", "p", str(self.wt)))
        self.state["infos"] = [None]  # only the first `docker info` fails; the daemon answers right after
        self.save()
        res, remove = self._remove()
        self.assertIsInstance(res, cleanup.DockerLeft)
        self.assertEqual(res.left, ["x"])
        remove.assert_not_called()
        self.con.rollback()
        self.assertEqual(self.load()["containers"], [["c1", "x", "p", str(self.wt)]])  # nothing removed unconfirmed
        self.assertEqual(cleanup.meta_get(self.con, cleanup.DOCKER_LEFT + os.path.realpath(self.wt)),
                         {"?": {"c1": {"name": "x", "on": ["d1/host"]}}})
        res, remove = self._remove()
        self.assertEqual(res, "Docker 컨테이너 내림: x, 워크트리 삭제, 로컬 브랜치 없음")
        remove.assert_called_once()
        self.assertEqual(self.con.execute("SELECT count(*) FROM meta").fetchone()[0], 0)

    def test_endpoint_changed_before_the_listing_records_on_both_daemons(self):
        # same context name, its endpoint moved from A to B (`docker context update`) between the first ID and the
        # listing: c1 is B's; A's empty listing next time must not clear it
        self.ps(("c1", "x", "p", str(self.wt)), fail=["c1"])
        self.state |= {"infos": ["a/A"], "daemon": "b/B"}
        self.save()
        res, remove = self._remove()
        self.assertIsInstance(res, cleanup.DockerLeft)
        remove.assert_not_called()
        self.con.rollback()
        self.assertEqual(cleanup.meta_get(self.con, cleanup.DOCKER_LEFT + os.path.realpath(self.wt)),
                         {"?": {"c1": {"name": "x", "on": ["a/A", "b/B"]}}})
        on_b = self.load() | {"fail": []}
        self.state = on_b | {"containers": [], "daemon": "a/A"}  # back on A, which has none of the worktree's
        self.save()
        res, remove = self._remove()
        self.assertIsInstance(res, cleanup.DockerLeft)
        self.assertEqual(res.left, ["x"])
        remove.assert_not_called()
        self.con.rollback()
        self.assertEqual(cleanup.meta_get(self.con, cleanup.DOCKER_LEFT + os.path.realpath(self.wt)),
                         {"?": {"c1": {"name": "x", "on": ["b/B"]}}})
        self.state = on_b  # B again: c1 goes, then the worktree
        self.save()
        res, remove = self._remove()
        self.assertEqual(res, "Docker 컨테이너 내림: x, 워크트리 삭제, 로컬 브랜치 없음")
        self.assertEqual(self.con.execute("SELECT count(*) FROM meta").fetchone()[0], 0)

    def test_unconfirmed_listing_settled_by_the_candidate_that_has_the_container(self):
        # A answers the listing, then the context's endpoint briefly moves to B; afterwards only A answers (B is gone).
        # A has c1, so removing it there settles the guess made about B too
        self.ps(("c1", "x", "p", str(self.wt)))
        self.state |= {"daemon": "a/A", "after_list": {"daemon": "b/B"}}
        self.save()
        res, remove = self._remove()
        self.assertIsInstance(res, cleanup.DockerLeft)
        remove.assert_not_called()
        self.con.rollback()
        self.state = self.load() | {"daemon": "a/A"}
        self.save()
        res, remove = self._remove()
        self.assertEqual(res, "Docker 컨테이너 내림: x, 워크트리 삭제, 로컬 브랜치 없음")
        self.assertEqual(self.con.execute("SELECT count(*) FROM meta").fetchone()[0], 0)
        # the other way round: B answered the listing (c1 is B's), afterwards only B answers
        self.ps(("c1", "x", "p", str(self.wt)))
        self.state |= {"infos": ["a/A"], "daemon": "b/B"}
        self.save()
        res, _ = self._remove()
        self.assertIsInstance(res, cleanup.DockerLeft)
        self.con.rollback()
        res, remove = self._remove()
        self.assertEqual(res, "Docker 컨테이너 내림: x, 워크트리 삭제, 로컬 브랜치 없음")
        self.assertEqual(self.con.execute("SELECT count(*) FROM meta").fetchone()[0], 0)

    def test_unconfirmed_record_does_not_settle_a_confirmed_one(self):
        # c1 is left on d1 (confirmed); an unconfirmed listing later must not move it into the guess
        self.ps(("c1", "x", "p", str(self.wt)), fail=["c1"])
        res, _ = self._remove()
        self.assertIsInstance(res, cleanup.DockerLeft)
        self.con.rollback()
        self.state = self.load() | {"infos": [None]}
        self.save()
        res, _ = self._remove()
        self.assertIsInstance(res, cleanup.DockerLeft)
        self.con.rollback()
        self.assertEqual(cleanup.meta_get(self.con, cleanup.DOCKER_LEFT + os.path.realpath(self.wt)),
                         {"d1/host": {"c1": "x"}})
        # another daemon without c1 does not clear d1's record
        self.state = self.load() | {"containers": [], "daemon": "e2/engine"}
        self.save()
        res, remove = self._remove()
        self.assertIsInstance(res, cleanup.DockerLeft)
        self.assertEqual(res.left, ["x"])
        remove.assert_not_called()

    def test_empty_listing_on_a_changing_daemon_keeps_the_worktree_once(self):
        self.ps()
        self.state["after_list"] = {"daemon": "e9/other"}
        self.save()
        res, remove = self._remove()
        self.assertIsInstance(res, cleanup.DockerLeft)
        self.assertEqual(res.left, [])
        remove.assert_not_called()
        res, remove = self._remove()
        self.assertEqual(res, "워크트리 삭제, 로컬 브랜치 없음")

    def test_daemon_down_for_the_whole_removal_still_removes_the_worktree(self):
        self.ps(("c1", "x", "p", str(self.wt)))
        (self.dir / "down").touch()
        res, remove = self._remove()
        self.assertEqual(res, "워크트리 삭제, 로컬 브랜치 없음")
        remove.assert_called_once()

    def test_remove_reports_the_containers_in_its_note(self):
        self.ps(("c1", "cpr-dashboard-pti141", "pti-141", str(self.wt)))
        with mock.patch.object(cleanup.worktree_dev, "stop"), mock.patch.object(cleanup, "_legacy", return_value=False), \
                mock.patch.object(cleanup.R, "remove") as remove, \
                mock.patch.object(cleanup, "_drop_branch", return_value="로컬 브랜치 없음"):
            note = cleanup.remove(self.con, str(self.wt), str(self.dir / "repos" / "site"), "")
        remove.assert_called_once()
        self.assertEqual(note, "Docker 컨테이너 내림: cpr-dashboard-pti141, 워크트리 삭제, 로컬 브랜치 없음")
        self.assertEqual(self.events, [("cleanup", "t-1: Docker 컨테이너 내림: cpr-dashboard-pti141")])

    def test_docker_cleanup_is_recorded_when_the_worktree_removal_fails(self):
        self.ps(("c1", "cpr-dashboard-pti141", "pti-141", str(self.wt)))
        with mock.patch.object(cleanup.worktree_dev, "stop"), mock.patch.object(cleanup, "_legacy", return_value=False), \
                mock.patch.object(cleanup.R, "remove", side_effect=RuntimeError("locked")):
            with self.assertRaises(RuntimeError):
                cleanup.remove(self.con, str(self.wt), str(self.dir / "repos" / "site"), "")
        self.assertEqual(self.events, [("cleanup", "t-1: Docker 컨테이너 내림: cpr-dashboard-pti141")])


if __name__ == "__main__":
    unittest.main()
