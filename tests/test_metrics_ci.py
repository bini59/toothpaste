import sqlite3
import subprocess
import unittest
from unittest.mock import patch

from ticket_pilot import metrics, metrics_ci
from ticket_pilot.integrations import github
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import records
from ticket_pilot.storage import schema
from ticket_pilot.metrics_usage import timestamp

NOW = timestamp("2026-11-20T00:00:00Z")
RULES = {"tp": {"staging": {"branch": "staging"}, "prod": {"branch": "main"}, "via": None, "target": "main"}}


def run(run_id, branch, start, minutes, *, workflow="test", attempt=1, conclusion="success", sha="s1", prs=(),
        status="completed", event="pull_request", created=None):
    begin = timestamp(start)
    iso = lambda at: metrics.iso(at).replace("+00:00", "Z")  # noqa: E731
    return {"id": run_id, "run_attempt": attempt, "path": f".github/workflows/{workflow}.yml", "name": "x",
            "event": event, "head_branch": branch, "head_sha": sha, "status": status, "conclusion": conclusion,
            "created_at": created or start, "run_started_at": iso(begin), "updated_at": iso(begin + minutes * 60),
            "pull_requests": [{"number": n, "base": {"ref": base}} for n, base in prs]}


class FakeGitHub:
    def __init__(self, runs, pulls=None, attempts=None, fail=None, merges=None):
        self.runs, self.pulls, self.attempts, self.fail = runs, pulls or {}, attempts or {}, fail
        self.merges = merges or {}
        self.calls, self.timeouts = [], []
        self.clock, self.delay = 0.0, 0.0
        self.strict = False         # a call slower than its timeout raises TimeoutExpired, as gh_api does

    def monotonic(self):
        return self.clock

    def __call__(self, method, path, timeout=120):
        self.calls.append(path)
        self.timeouts.append(timeout)
        if self.strict and self.delay > timeout:
            self.clock += timeout
            raise subprocess.TimeoutExpired("gh", timeout)
        self.clock += self.delay
        if self.fail and (not isinstance(self.fail, tuple) or self.fail[0] in path):
            raise self.fail[1] if isinstance(self.fail, tuple) else self.fail
        if "/actions/runs?" in path:
            page = int(path.rsplit("page=", 1)[1])
            size = metrics_ci.PER_PAGE
            return {"workflow_runs": self.runs[(page - 1) * size:page * size]}
        if "/commits/" in path:
            return self.merges.get(path.split("/commits/")[1].split("/")[0], [])
        if "/pulls?" in path:
            return self.pulls.get(path.rsplit("%3A", 1)[1], [])
        if "/attempts/" in path:
            run_id, n = path.split("/actions/runs/")[1].split("/attempts/")
            if (int(run_id), int(n)) not in self.attempts:
                raise RuntimeError("gh api -X GET... failed (1): gh: Not Found (HTTP 404)")
            return self.attempts[int(run_id), int(n)]
        raise AssertionError(path)


class MetricsCiTests(unittest.TestCase):
    def setUp(self):
        self.con = sqlite3.connect(":memory:")
        self.con.row_factory = sqlite3.Row
        self.con.executescript(schema.SCHEMA)
        storage_db._migrate(self.con)
        self.addCleanup(self.con.close)
        self.con.execute("INSERT INTO repos(name,github) VALUES('tp','o/tp')")
        for gid, branch in (("t1", "tp/a-1"), ("t2", "tp/a-2"), ("ms", "milestone/9")):
            self.con.execute("INSERT INTO runs(ticket_gid,repo,branch) VALUES(?,?,?)", (gid, "tp", branch))
        for gid, prod in (("t1", "2026-11-18T00:00:00Z"), ("t2", "2026-11-19T00:00:00Z")):
            self.con.execute("INSERT INTO prs(url,ticket_gid,repo,number,prod_at) VALUES(?,?,'tp',1,?)", (gid, gid, prod))
        self.con.execute("""INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at,tool)
                            VALUES('a','work','t1',1,'codex'),('b','work','t1',2,'claude'),('c','work','t2',1,'claude')""")
        self.con.commit()

    def collect(self, gh, now=NOW):
        with patch.object(metrics_ci, "gh_api", gh), patch.object(metrics_ci.time, "monotonic", gh.monotonic):
            metrics_ci.collect(self.con, now=now, rules=RULES)

    def stored(self):
        return [tuple(r) for r in self.con.execute(
            "SELECT run_id,run_attempt,workflow,pr_number,pr_base FROM metric_ci_runs ORDER BY run_id,run_attempt")]

    def test_collect_stores_finished_runs_once_with_attempts_and_merged_prs(self):
        runs = [
            run(1, "tp/a-1", "2026-11-17T00:00:00Z", 5),
            run(2, "tp/a-1", "2026-11-17T01:00:00Z", 3, attempt=2, conclusion="failure"),
            run(3, "staging", "2026-11-17T02:00:00Z", 4, workflow="release", sha="rel"),
            run(4, "tp/a-2", "2026-11-17T03:00:00Z", 1, status="in_progress", conclusion=None),
            run(5, "old", "2026-08-01T00:00:00Z", 1),
        ]
        attempt1 = run(2, "tp/a-1", "2026-11-17T00:30:00Z", 2, conclusion="failure")
        gh = FakeGitHub(runs, pulls={"staging": [{"number": 40, "head": {"ref": "staging", "sha": "rel"},
                                                  "base": {"ref": "main"}}]},
                        attempts={(2, 1): attempt1})
        self.collect(gh)
        self.assertEqual(self.stored(), [(1, 1, "test", None, None), (2, 1, "test", None, None),
                                         (2, 2, "test", None, None), (3, 1, "release", 40, "main")])
        self.assertEqual(sum("/pulls?" in c for c in gh.calls), 1)  # ticket-branch runs need no PR lookup
        # Within the interval nothing is fetched; afterwards the pass restarts from the oldest open run and
        # never stores a run twice.
        gh.calls.clear()
        self.collect(gh, NOW + 60)
        self.assertEqual(gh.calls, [])
        gh.runs[3] = run(4, "tp/a-2", "2026-11-17T03:00:00Z", 1)
        self.collect(gh, NOW + metrics_ci.INTERVAL + 1)
        self.assertEqual([c for c in gh.calls if "/actions/runs?" not in c], [])
        self.assertEqual(len(self.stored()), 5)
        self.assertEqual(records.meta_get(self.con, metrics_ci.STATUS)["ok"], True)

    def test_call_budget_resumes_on_next_tick(self):
        runs = [run(i, "tp/a-1", "2026-11-17T00:00:00Z", 1) for i in range(1, 251)]
        gh = FakeGitHub(runs)
        with patch.object(metrics_ci, "CALLS", 2):
            self.collect(gh)
            self.assertEqual(len(self.stored()), 200)
            self.collect(gh, NOW + 60)
        self.assertEqual(len(self.stored()), 250)
        self.assertNotIn("page", records.meta_get(self.con, metrics_ci.STATE + "tp"))

    def test_failure_or_no_github_blanks_only_ci_values(self):
        self.collect(FakeGitHub([], fail=github.GitHubNotConnected()))
        self.assertEqual(records.meta_get(self.con, metrics_ci.STATUS)["error"], "not_connected")
        data = metrics.report(self.con, at=NOW, rules=RULES)
        self.assertEqual(data["period"]["values"]["ci_per_ticket"], {"value": None, "n": 0})
        self.assertEqual(data["period"]["ci"]["status"], "not_connected")
        self.assertIn("intervention_free", data["period"]["values"])
        with self.assertRaises(RuntimeError):
            self.collect(FakeGitHub([], fail=RuntimeError("gh api failed")), NOW + metrics_ci.INTERVAL + 1)
        self.assertEqual(metrics.report(self.con, at=NOW, rules=RULES)["period"]["ci"]["status"], "api")

    def test_ci_per_ticket_cd_per_release_pr_and_workflows(self):
        runs = [
            run(1, "tp/a-1", "2026-11-17T00:00:00Z", 5),
            run(2, "tp/a-1", "2026-11-17T01:00:00Z", 3, workflow="staging-ci", conclusion="failure"),
            run(3, "tp/a-1", "2026-11-17T01:00:00Z", 9, conclusion="cancelled"),
            run(4, "tp/a-1", "2026-11-17T01:00:00Z", 9, conclusion="skipped"),
            run(5, "tp/a-2", "2026-11-17T02:00:00Z", 2),
            # release PR #40 (staging -> main): its test run while open, release after the merge
            run(6, "staging", "2026-11-17T03:00:00Z", 6, sha="rel", prs=[(40, "main")]),
            run(7, "staging", "2026-11-17T04:00:00Z", 5, workflow="release", sha="rel"),
            # milestone PR #41 into staging is a release PR too
            run(8, "milestone/9", "2026-11-17T05:00:00Z", 2, workflow="staging-ci", sha="ms", prs=[(41, "staging")]),
            # a PR into a milestone from a non-ticket branch is neither
            run(9, "other", "2026-11-17T06:00:00Z", 1, sha="o", prs=[(42, "milestone/9")]),
        ]
        self.collect(FakeGitHub(runs, pulls={"staging": [{"number": 40, "head": {"ref": "staging", "sha": "rel"},
                                                          "base": {"ref": "main"}}]}))
        values = metrics.report(self.con, at=NOW, rules=RULES)["period"]["values"]
        self.assertEqual(values["ci_per_ticket"], {"value": 5.0, "n": 2})       # (5 + 3) and 2 minutes
        self.assertEqual(values["ci_runs_per_ticket"], {"value": 1.5, "n": 2})
        self.assertEqual(values["ci_per_ticket_codex"], {"value": 8.0, "n": 1})  # t1's first work run was Codex
        self.assertEqual(values["ci_per_ticket_claude"], {"value": 2.0, "n": 1})
        self.assertEqual(values["cd_per_release"], {"value": 6.5, "n": 2})       # #40: 6 + 5, #41: 2
        ci = metrics.report(self.con, at=NOW, rules=RULES)["period"]["ci"]
        self.assertEqual(ci["measures"]["ci_per_ticket"], {"mean": 5.0, "p50": 5.0, "p75": 6.5, "p99": 7.94, "n": 2})
        workflows = {w["workflow"]: w for w in ci["workflows"]}
        self.assertEqual(workflows["test"]["n"], 4)
        self.assertEqual(workflows["test"]["kinds"], ["cd", "ci"])
        self.assertEqual(workflows["release"]["mean"], 5.0)
        # A ticket counts in the week it reached production.
        weeks = metrics.report(self.con, at=NOW, rules=RULES)["weeks"]
        self.assertEqual(weeks[-1]["values"]["ci_per_ticket"]["n"], 2)
        self.assertEqual(weeks[-2]["values"]["ci_per_ticket"]["n"], 0)

    def test_stored_runs_of_a_failed_repo_leave_every_measure(self):
        """The failed repo's earlier runs would mix stale values into the others' (weekly and comparison too)."""
        self.con.execute("INSERT INTO repos(name,github) VALUES('aaa','o/aaa')")
        self.con.execute("INSERT INTO runs(ticket_gid,repo,branch) VALUES('t2','aaa','tp/a-2')")
        self.con.execute("DELETE FROM runs WHERE ticket_gid='t2' AND repo='tp'")
        self.con.executemany("""INSERT INTO metric_ci_runs(repo,run_id,run_attempt,workflow,head_branch,pr_base,pr_number,
                                run_started_at,updated_at,conclusion) VALUES(?,?,1,?,?,?,?,?,?,'success')""", [
            ("tp", 1, "test", "tp/a-1", None, None, NOW - 3600, NOW - 3300),        # t1: 5 minutes
            ("aaa", 2, "test", "tp/a-2", None, None, NOW - 7200, NOW - 4500),       # t2: 45 minutes
            ("aaa", 3, "release", "staging", "main", 7, NOW - 7200, NOW - 6600),    # release PR #7 of aaa
        ])
        records.meta_set(self.con, metrics_ci.STATUS, {"at": NOW, "ok": True, "failed": {"aaa": "404"}})
        self.con.commit()
        data = metrics.report(self.con, at=NOW, rules=RULES)
        for period in (data["period"], data["weeks"][-1]):
            values = period["values"]
            self.assertEqual(values["ci_per_ticket"], {"value": 5.0, "n": 1})
            self.assertEqual(values["cd_per_release"], {"value": None, "n": 0})
            self.assertEqual([w["repo"] for w in period["ci"]["workflows"]], ["tp"])
        records.meta_set(self.con, metrics_ci.STATUS, {"at": NOW, "ok": True, "failed": {}})
        self.assertEqual(metrics.report(self.con, at=NOW, rules=RULES)["period"]["values"]["ci_per_ticket"],
                         {"value": 25.0, "n": 2})

    def test_one_failing_repo_does_not_hold_up_the_others(self):
        self.con.execute("INSERT INTO repos(name,github) VALUES('aaa','o/aaa')")
        self.con.commit()
        gh = FakeGitHub([run(1, "tp/a-1", "2026-11-17T00:00:00Z", 5)], fail=("o/aaa/", RuntimeError("404")))
        with self.assertRaises(RuntimeError):
            self.collect(gh)
        self.assertEqual(len(self.stored()), 1)
        status = records.meta_get(self.con, metrics_ci.STATUS)
        self.assertEqual((status["ok"], status["failed"]), (True, {"aaa": "404"}))
        period = metrics.report(self.con, at=NOW, rules=RULES)["period"]
        self.assertEqual((period["ci"]["status"], period["ci"]["failed"]), ("ok", ["aaa"]))
        # The failing repo waits INTERVAL before the next try.
        gh.calls.clear()
        self.collect(gh, NOW + 60)
        self.assertFalse([c for c in gh.calls if "o/aaa/" in c])

    def test_push_run_after_a_merge_joins_its_pr(self):
        runs = [run(1, "main", "2026-11-17T00:00:00Z", 4, workflow="deploy", sha="m1", event="push"),
                run(2, "staging", "2026-11-16T23:00:00Z", 2, sha="h1", prs=[(50, "main")])]
        self.collect(FakeGitHub(runs, merges={"m1": [{"number": 7, "merge_commit_sha": "x"},
                                                     {"number": 50, "merge_commit_sha": "m1", "base": {"ref": "main"}}]}))
        self.assertEqual(self.stored(), [(1, 1, "deploy", 50, "main"), (2, 1, "test", 50, "main")])
        values = metrics.report(self.con, at=NOW, rules=RULES)["period"]["values"]
        self.assertEqual(values["cd_per_release"], {"value": 6.0, "n": 1})

    def test_ticket_pr_number_wins_over_branch_name(self):
        # A run of ticket t1's PR #17 into staging from a branch the work record does not know is CI of t1, not CD.
        self.con.execute("INSERT INTO prs(url,ticket_gid,repo,number,base) VALUES('u17','t1','tp',17,'staging')")
        self.con.execute("INSERT INTO prs(url,ticket_gid,repo,number,base) VALUES('ums','ms:9','tp',41,'staging')")
        self.con.commit()
        runs = [run(1, "renamed", "2026-11-17T00:00:00Z", 6, prs=[(17, "staging")]),
                run(2, "milestone/9", "2026-11-17T01:00:00Z", 2, sha="ms", prs=[(41, "staging")])]
        self.collect(FakeGitHub(runs))
        values = metrics.report(self.con, at=NOW, rules=RULES)["period"]["values"]
        self.assertEqual(values["ci_per_ticket"], {"value": 6.0, "n": 1})
        self.assertEqual(values["cd_per_release"], {"value": 2.0, "n": 1})  # the milestone PR stays a release PR

    def test_release_run_after_merge_joins_the_merged_pr_not_a_later_one_with_that_head(self):
        # release.yml runs on `closed` with the merge commit, which is also the head of the next release PR #62.
        pulls = [{"number": 62, "head": {"sha": "a0f"}, "merge_commit_sha": None, "base": {"ref": "main"},
                  "created_at": "2026-11-17T02:00:00Z", "closed_at": None},
                 {"number": 54, "head": {"sha": "h54"}, "merge_commit_sha": "a0f", "base": {"ref": "main"},
                  "created_at": "2026-11-16T00:00:00Z", "closed_at": "2026-11-17T00:00:00Z"}]
        runs = [run(1, "staging", "2026-11-17T00:00:30Z", 4.3, workflow="release", sha="a0f",
                    created="2026-11-17T00:00:10Z"),
                run(2, "staging", "2026-11-17T02:01:00Z", 5, sha="a0f", prs=[(62, "main")]),
                # a direct push to main and a manual release have no release PR: CD runs, but no release
                run(3, "main", "2026-11-17T03:00:00Z", 2, workflow="deploy", sha="d1", event="push"),
                run(4, "main", "2026-11-17T04:00:00Z", 3, workflow="release", sha="d1", event="workflow_dispatch")]
        gh = FakeGitHub(runs, pulls={"staging": pulls},
                        merges={"d1": [{"number": 7, "merge_commit_sha": "d1", "base": {"ref": "staging"}}]})
        self.collect(gh)
        self.assertEqual([r[3] for r in self.stored()], [54, 62, None, None])
        data = metrics.report(self.con, at=NOW, rules=RULES)["period"]
        self.assertEqual(data["values"]["cd_per_release"], {"value": 4.65, "n": 2})
        workflows = {w["workflow"]: w for w in data["ci"]["workflows"]}
        self.assertEqual((workflows["deploy"]["n"], workflows["deploy"]["kinds"]), (1, ["cd"]))

    def test_late_rerun_of_an_old_run_is_collected(self):
        first = run(1, "tp/a-1", "2026-11-10T00:00:00Z", 5)
        gh = FakeGitHub([first])
        self.collect(gh, timestamp("2026-11-10T01:00:00Z"))
        # Re-run on 11-23 (13 days after the run was created): same created_at, attempt 2.
        gh.runs = [run(1, "tp/a-1", "2026-11-23T00:00:00Z", 7, attempt=2, created="2026-11-10T00:00:00Z")]
        self.collect(gh, timestamp("2026-11-23T01:00:00Z"))
        self.assertEqual([r[:2] for r in self.stored()], [(1, 1), (1, 2)])
        self.assertFalse([c for c in gh.calls if "/attempts/" in c])  # attempt 1 was stored already

    def test_time_limit_stops_the_pass_without_failing_and_resumes(self):
        runs = [run(i, "tp/a-1", "2026-11-17T00:00:00Z", 1) for i in range(1, 351)]
        gh = FakeGitHub(runs)
        gh.delay = 12
        self.collect(gh)
        self.assertEqual(len(gh.calls), 3)                      # 0 -> 12 -> 24 -> 36 s: no call after the limit
        self.assertEqual(gh.timeouts, [20, 18, 6])  # the last gets what is left
        self.assertEqual(records.meta_get(self.con, metrics_ci.STATUS)["failed"], {})
        self.assertEqual(len(self.stored()), 300)
        gh.clock = 1000                                         # next tick: a new time limit, the pass goes on
        self.collect(gh, NOW + 60)
        self.assertEqual(len(self.stored()), 350)

    def test_time_limit_cut_call_timeout_is_not_a_failure(self):
        gh = FakeGitHub([], fail=subprocess.TimeoutExpired("gh", 5))
        gh.clock = 0
        with patch.object(metrics_ci, "TIME_LIMIT", 5):
            self.collect(gh)
        self.assertEqual(records.meta_get(self.con, metrics_ci.STATUS)["failed"], {})
        self.assertIn("page", records.meta_get(self.con, metrics_ci.STATE + "tp"))
        with self.assertRaises(subprocess.TimeoutExpired):     # a full-length timeout is a failure
            self.collect(gh, NOW + metrics_ci.INTERVAL + 1)

    def test_time_limit_keeps_finished_lookups_for_the_next_tick(self):
        # A merged PR's run, re-run once: run list, PR lookup, earlier attempt, 12 s each. The third call only gets
        # 6 s; the next tick must not repeat the first two.
        rerun = run(1, "feature-x", "2026-11-17T01:00:00Z", 5, attempt=2, created="2026-11-17T00:00:00Z")
        pr = {"number": 7, "created_at": "2026-11-16T00:00:00Z", "closed_at": "2026-11-18T00:00:00Z",
              "head": {"sha": "s1"}, "base": {"ref": "staging"}, "merge_commit_sha": "m1"}
        gh = FakeGitHub([rerun], pulls={"feature-x": [pr]},
                        attempts={(1, 1): run(1, "feature-x", "2026-11-17T00:00:00Z", 3, created="2026-11-17T00:00:00Z")})
        gh.delay, gh.strict = 12, True
        self.collect(gh)
        self.assertEqual(self.stored(), [])
        self.assertEqual(records.meta_get(self.con, metrics_ci.STATUS)["failed"], {})
        gh.calls.clear()
        gh.clock = 1000
        self.collect(gh, NOW + 60)
        self.assertEqual(gh.calls, ["repos/o/tp/actions/runs/1/attempts/1"])
        self.assertEqual(self.stored(), [(1, 1, "test", 7, "staging"), (1, 2, "test", 7, "staging")])
        self.assertNotIn("page", records.meta_get(self.con, metrics_ci.STATE + "tp"))

    def test_deleted_run_is_skipped_and_the_pass_goes_on(self):
        # The run list was read while run 1 existed; run 1 is deleted before its earlier attempt is fetched.
        deleted = run(1, "tp/a-1", "2026-11-17T01:00:00Z", 5, attempt=2, created="2026-11-17T00:00:00Z")
        gh = FakeGitHub([deleted, run(2, "tp/a-2", "2026-11-17T00:00:00Z", 4)])
        self.collect(gh)
        self.assertEqual(self.stored(), [(2, 1, "test", None, None)])
        self.assertEqual(records.meta_get(self.con, metrics_ci.STATUS)["failed"], {})
        state = records.meta_get(self.con, metrics_ci.STATE + "tp")
        self.assertNotIn("page", state)
        self.assertNotIn("failed_at", state)
        # Next pass: the run list no longer has run 1, and nothing calls its attempts again.
        gh.runs = [run(2, "tp/a-2", "2026-11-17T00:00:00Z", 4), run(3, "tp/a-1", "2026-11-19T00:00:00Z", 6)]
        gh.calls.clear()
        self.collect(gh, NOW + metrics_ci.INTERVAL + 1)
        self.assertEqual([r[0] for r in self.stored()], [2, 3])
        self.assertFalse([c for c in gh.calls if "/attempts/" in c])

    def test_missing_merge_commit_is_a_run_without_release_pr(self):
        push = run(1, "main", "2026-11-17T00:00:00Z", 5, event="push", sha="gone")
        gh = FakeGitHub([push, run(2, "tp/a-1", "2026-11-17T00:00:00Z", 4)],
                        fail=("/commits/", RuntimeError("gh api -X GET... failed (1): gh: No commit found (HTTP 422)")))
        self.collect(gh)
        self.assertEqual(self.stored(), [(1, 1, "test", None, None), (2, 1, "test", None, None)])
        self.assertEqual(records.meta_get(self.con, metrics_ci.STATUS)["failed"], {})

    def test_other_api_errors_still_fail_the_repo(self):
        gh = FakeGitHub([run(1, "tp/a-1", "2026-11-17T01:00:00Z", 5, attempt=2, created="2026-11-17T00:00:00Z")],
                        fail=("/attempts/", RuntimeError("gh: Server Error (HTTP 502)")))
        with self.assertRaises(RuntimeError):
            self.collect(gh)
        self.assertIn("failed_at", records.meta_get(self.con, metrics_ci.STATE + "tp"))

    def test_failed_repo_stays_marked_until_github_answers(self):
        self.con.execute("INSERT INTO repos(name,github) VALUES('aaa','o/aaa')")
        self.con.commit()
        gh = FakeGitHub([run(1, "tp/a-1", "2026-11-17T00:00:00Z", 5)], fail=("o/aaa/", RuntimeError("404")))
        with self.assertRaises(RuntimeError):
            self.collect(gh)
        gh.fail, gh.delay, gh.strict = None, 12, True
        later = NOW + metrics_ci.INTERVAL + 1
        with patch.object(metrics_ci, "TIME_LIMIT", 11):        # the retry is cut before GitHub answers
            gh.clock = 1000
            self.collect(gh, later)
        self.assertEqual(records.meta_get(self.con, metrics_ci.STATUS)["failed"], {"aaa": "404"})
        gh.clock = 2000
        self.collect(gh, later + 60)
        self.assertEqual(records.meta_get(self.con, metrics_ci.STATUS)["failed"], {})

    def test_time_limit_takes_turns_between_repos(self):
        self.con.execute("INSERT INTO repos(name,github) VALUES('aaa','o/aaa')")
        self.con.commit()
        gh = FakeGitHub([run(i, "tp/a-1", "2026-11-17T00:00:00Z", 1) for i in range(1, 501)])
        gh.delay = 12
        self.collect(gh)                                        # aaa uses the whole limit
        self.assertFalse([c for c in gh.calls if "o/tp/" in c])
        gh.calls.clear()
        gh.clock = 1000
        self.collect(gh, NOW + 60)                              # tp goes first next tick
        self.assertTrue(gh.calls[0].startswith("repos/o/tp/"))

    def test_no_repos(self):
        self.con.execute("DELETE FROM repos")
        self.collect(FakeGitHub([]))
        self.assertEqual(metrics.report(self.con, at=NOW, rules=RULES)["period"]["ci"]["status"], "no_repos")

    def test_stats(self):
        self.assertEqual(metrics_ci.stats([]), {"mean": None, "p50": None, "p75": None, "p99": None, "n": 0})
        self.assertEqual(metrics_ci.stats([4, 1, 2, 3]), {"mean": 2.5, "p50": 2.5, "p75": 3.25, "p99": 3.97, "n": 4})

    def test_ci_per_ticket_for_agy(self):
        self.con.execute("INSERT INTO runs(ticket_gid,repo,branch) VALUES('t3','tp','tp/a-3')")
        self.con.execute("INSERT INTO prs(url,ticket_gid,repo,number,prod_at) VALUES('t3','t3','tp',3,'2026-11-19T00:00:00Z')")
        self.con.execute("INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at,tool) VALUES('d','work','t3',1,'agy')")
        self.con.commit()
        runs = [
            run(10, "tp/a-3", "2026-11-17T00:00:00Z", 4),
            run(11, "tp/a-3", "2026-11-17T01:00:00Z", 6, workflow="staging-ci"),
        ]
        self.collect(FakeGitHub(runs))
        period = metrics.report(self.con, at=NOW, rules=RULES)["period"]
        self.assertEqual(period["values"]["ci_per_ticket_agy"], {"value": 10.0, "n": 1})
        self.assertEqual(period["values"]["ci_runs_per_ticket_agy"], {"value": 2.0, "n": 1})
        self.assertEqual(period["ci"]["measures"]["ci_per_ticket_agy"],
                         {"mean": 10.0, "p50": 10.0, "p75": 10.0, "p99": 10.0, "n": 1})
        self.assertEqual(period["ci"]["measures"]["ci_runs_per_ticket_agy"],
                         {"mean": 2.0, "p50": 2.0, "p75": 2.0, "p99": 2.0, "n": 1})

    def test_ci_cd_queue_time_and_migration(self):
        # Simulate a pre-migration metric_ci_runs table without created_at, then migrate.
        legacy = sqlite3.connect(":memory:")
        legacy.row_factory = sqlite3.Row
        legacy.executescript(schema.SCHEMA)
        storage_db._migrate(legacy)
        legacy.execute("ALTER TABLE metric_ci_runs DROP COLUMN created_at")
        legacy.execute("INSERT INTO repos(name,github) VALUES('tp','o/tp')")
        legacy.execute("INSERT INTO runs(ticket_gid,repo,branch) VALUES('t1','tp','tp/a-1')")
        legacy.execute("INSERT INTO prs(url,ticket_gid,repo,number,prod_at) VALUES('t1','t1','tp',1,'2026-11-18T00:00:00Z')")
        legacy.execute("""INSERT INTO metric_ci_runs(repo,run_id,run_attempt,workflow,head_branch,run_started_at,updated_at,conclusion)
                          VALUES('tp',99,1,'test','tp/a-1',?,?,'success')""", (NOW - 3600, NOW - 3300))
        records.meta_set(legacy, metrics_ci.STATUS, {"at": NOW, "ok": True, "failed": {}})
        legacy.commit()
        storage_db._migrate(legacy)
        cols = {r[1] for r in legacy.execute("PRAGMA table_info(metric_ci_runs)")}
        self.assertIn("created_at", cols)
        rep = metrics.report(legacy, at=NOW, rules=RULES)["period"]
        # Legacy row retains execution time while missing created_at is omitted from queue time.
        self.assertEqual(rep["values"]["ci_per_ticket"], {"value": 5.0, "n": 1})
        self.assertEqual(rep["values"]["ci_queue_per_ticket"], {"value": None, "n": 0})
        # A ticket mixing a pre-migration attempt-1 run (created_at NULL) and a post-migration attempt-1 run
        # keeps ci_per_ticket but omits the partial queue sum.
        legacy.execute("""INSERT INTO metric_ci_runs(repo,run_id,run_attempt,workflow,head_branch,created_at,run_started_at,updated_at,conclusion)
                          VALUES('tp',100,1,'lint','tp/a-1',?,?,?,'success')""", (NOW - 3060, NOW - 3000, NOW - 2820))
        legacy.commit()
        rep_mixed = metrics.report(legacy, at=NOW, rules=RULES)["period"]
        self.assertEqual(rep_mixed["values"]["ci_per_ticket"], {"value": 8.0, "n": 1})
        self.assertEqual(rep_mixed["values"]["ci_queue_per_ticket"], {"value": None, "n": 0})
        legacy.close()

        # Marker comparison + attempt 1 queue time vs attempt 2 rerun exclusion
        mark = timestamp("2026-11-18T00:00:00Z")
        self.con.execute("INSERT INTO metric_markers(at,label,kind) VALUES(?,'ci-runner','manual')", (mark,))
        self.con.execute("INSERT INTO runs(ticket_gid,repo,branch) VALUES('t3','tp','tp/a-3')")
        self.con.execute("INSERT INTO prs(url,ticket_gid,repo,number,prod_at) VALUES('t3','t3','tp',3,'2026-11-19T12:00:00Z')")
        self.con.execute("INSERT INTO metric_agent_runs(log,kind,ticket_gid,started_at,tool) VALUES('d','work','t3',1,'agy')")
        runs = [
            # Before marker (t1 produced 2026-11-18T00:00:00Z -> strictly before mark): 90s queue + 5m exec
            run(1, "tp/a-1", "2026-11-17T00:01:30Z", 5, created="2026-11-17T00:00:00Z"),
            # Attempt 2 re-run created 13 days earlier: must NOT count its 13-day gap as queue time!
            run(1, "tp/a-1", "2026-11-17T01:00:00Z", 3, attempt=2, created="2026-11-04T00:00:00Z"),
            # Release PR #40 before marker: 60s queue + 4m exec
            run(2, "staging", "2026-11-17T02:01:00Z", 4, workflow="release", sha="rel1", prs=[(40, "main")],
                created="2026-11-17T02:00:00Z"),
            # After marker (t3 produced 2026-11-19T12:00:00Z): 6s queue (0.1m) + 2m exec
            run(3, "tp/a-3", "2026-11-19T00:00:06Z", 2, created="2026-11-19T00:00:00Z"),
            # Release PR #41 after marker: 12s queue (0.2m) + 3m exec
            run(4, "staging", "2026-11-19T01:00:12Z", 3, workflow="release", sha="rel2", prs=[(41, "main")],
                created="2026-11-19T01:00:00Z"),
        ]
        # Update t1 prod_at slightly before mark so it falls into "before" [mark-14d, mark)
        self.con.execute("UPDATE prs SET prod_at='2026-11-17T23:00:00Z' WHERE ticket_gid='t1'")
        self.con.commit()
        self.collect(FakeGitHub(runs, attempts={(1, 1): runs[0]}))
        report = metrics.report(self.con, mark_id=1, days=7, at=NOW, rules=RULES)
        period = report["period"]
        self.assertEqual(period["values"]["ci_queue_per_ticket"], {"value": 0.8, "n": 2})  # (1.5 + 0.1) / 2
        self.assertEqual(period["values"]["ci_queue_per_ticket_codex"], {"value": 1.5, "n": 1})
        self.assertEqual(period["values"]["ci_queue_per_ticket_agy"], {"value": 0.1, "n": 1})
        self.assertEqual(period["values"]["cd_queue_per_release"], {"value": 0.6, "n": 2})  # (1.0 + 0.2) / 2
        workflows = {w["workflow"]: w for w in period["ci"]["workflows"]}
        self.assertEqual(workflows["test"]["queue"], {"mean": 0.8, "p50": 0.8, "p75": 1.15, "p99": 1.486, "n": 2})
        self.assertEqual(workflows["release"]["queue"], {"mean": 0.6, "p50": 0.6, "p75": 0.8, "p99": 0.992, "n": 2})
        before_vals = report["comparison"]["before"]["values"]
        after_vals = report["comparison"]["after"]["values"]
        self.assertEqual(before_vals["ci_queue_per_ticket"], {"value": 1.5, "n": 1})
        self.assertEqual(before_vals["cd_queue_per_release"], {"value": 1.0, "n": 1})
        self.assertEqual(after_vals["ci_queue_per_ticket"], {"value": 0.1, "n": 1})
        self.assertEqual(after_vals["cd_queue_per_release"], {"value": 0.2, "n": 1})

        # Failed repo excludes its runs from queue metrics too
        records.meta_set(self.con, metrics_ci.STATUS, {"at": NOW, "ok": True, "failed": {"tp": "500"}})
        self.con.commit()
        failed_period = metrics.report(self.con, at=NOW, rules=RULES)["period"]
        self.assertEqual(failed_period["values"]["ci_queue_per_ticket"], {"value": None, "n": 0})
        self.assertEqual(failed_period["values"]["cd_queue_per_release"], {"value": None, "n": 0})


if __name__ == "__main__":
    unittest.main()
