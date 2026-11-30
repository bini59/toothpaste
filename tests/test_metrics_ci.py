import sqlite3
import unittest
from unittest.mock import patch

from ticket_pilot import core, metrics, metrics_ci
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
        self.calls = []

    def __call__(self, method, path):
        self.calls.append(path)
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
            return self.attempts[int(run_id), int(n)]
        raise AssertionError(path)


class MetricsCiTests(unittest.TestCase):
    def setUp(self):
        self.con = sqlite3.connect(":memory:")
        self.con.row_factory = sqlite3.Row
        self.con.executescript(core.SCHEMA)
        core._migrate(self.con)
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
        with patch.object(metrics_ci, "gh_api", gh):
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
        self.assertEqual(core.meta_get(self.con, metrics_ci.STATUS)["ok"], True)

    def test_call_budget_resumes_on_next_tick(self):
        runs = [run(i, "tp/a-1", "2026-11-17T00:00:00Z", 1) for i in range(1, 251)]
        gh = FakeGitHub(runs)
        with patch.object(metrics_ci, "CALLS", 2):
            self.collect(gh)
            self.assertEqual(len(self.stored()), 200)
            self.collect(gh, NOW + 60)
        self.assertEqual(len(self.stored()), 250)
        self.assertNotIn("page", core.meta_get(self.con, metrics_ci.STATE + "tp"))

    def test_failure_or_no_github_blanks_only_ci_values(self):
        self.collect(FakeGitHub([], fail=core.GitHubNotConnected()))
        self.assertEqual(core.meta_get(self.con, metrics_ci.STATUS)["error"], "not_connected")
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

    def test_one_failing_repo_does_not_hold_up_the_others(self):
        self.con.execute("INSERT INTO repos(name,github) VALUES('aaa','o/aaa')")
        self.con.commit()
        gh = FakeGitHub([run(1, "tp/a-1", "2026-11-17T00:00:00Z", 5)], fail=("o/aaa/", RuntimeError("404")))
        with self.assertRaises(RuntimeError):
            self.collect(gh)
        self.assertEqual(len(self.stored()), 1)
        status = core.meta_get(self.con, metrics_ci.STATUS)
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

    def test_no_repos(self):
        self.con.execute("DELETE FROM repos")
        self.collect(FakeGitHub([]))
        self.assertEqual(metrics.report(self.con, at=NOW, rules=RULES)["period"]["ci"]["status"], "no_repos")

    def test_stats(self):
        self.assertEqual(metrics_ci.stats([]), {"mean": None, "p50": None, "p75": None, "p99": None, "n": 0})
        self.assertEqual(metrics_ci.stats([4, 1, 2, 3]), {"mean": 2.5, "p50": 2.5, "p75": 3.25, "p99": 3.97, "n": 4})


if __name__ == "__main__":
    unittest.main()
