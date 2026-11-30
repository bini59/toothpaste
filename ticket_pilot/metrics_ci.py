"""GitHub Actions run times for the metrics page (TOOTHPASTE-125).

`collect()` runs from `tp tick` and stores the finished runs of every registered repo with a GitHub slug in
metric_ci_runs, once per (run, attempt). `period()` turns them into two separate measures:

- CI, per ticket: every run (failed and re-run attempts included) on a ticket's work branch, summed per ticket.
- CD, per release PR: runs of PRs into the repo's staging/prod branches from a non-ticket branch (staging -> main,
  milestone -> staging) and runs on those branches themselves (the workflows after a merge), summed per release PR.

A run's time is run_started_at -> updated_at of that attempt (queue time before the start is left out).
Skipped and cancelled runs are stored (so they are not fetched again) but never counted.
"""
from __future__ import annotations

import time
from collections import defaultdict
from statistics import mean
from urllib.parse import quote

from .core import GitHubNotConnected, gh_api, meta_get, meta_set
from .metrics_usage import timestamp

STATUS = "metrics_ci_status"
STATE = "metrics_ci:"           # + repo name: the paging state of that repo
INTERVAL = 600                  # seconds between collection passes
HISTORY = 13 * 7 * 86400        # how far back the first pass reads (the report shows 12 weeks)
RERUN_WINDOW = 3 * 86400        # every pass re-reads this many days for new attempts of finished runs
PER_PAGE = 100
CALLS = 15                      # GitHub API calls per tick; an unfinished pass continues on the next tick
EXCLUDED = ("skipped", "cancelled")
TOOLS = ("codex", "claude")
DEFAULT_CD_BRANCHES = ("staging", "main", "master")


# ---------------------------------------------------------------- collection

def _workflow(run):
    path = run.get("path") or ""
    name = path.split("@", 1)[0].rsplit("/", 1)[-1]
    for ext in (".yml", ".yaml"):
        name = name.removesuffix(ext)
    return name or run.get("name") or "?"


class _Budget(Exception):
    pass


class _Pass:
    def __init__(self, con, repo, github, calls):
        self.con, self.repo, self.github, self.calls = con, repo, github, calls
        self.pulls = {}

    def api(self, path):
        if self.calls <= 0:
            raise _Budget()
        self.calls -= 1
        return gh_api("GET", path)

    def stored(self, run_id, attempt):
        return self.con.execute("SELECT 1 FROM metric_ci_runs WHERE repo=? AND run_id=? AND run_attempt=?",
                                (self.repo, run_id, attempt)).fetchone() is not None

    def pull(self, run, ticket_branches):
        """(number, base) of the run's PR. The run list only names open PRs, so for merged ones:
        - pull_request runs not on a ticket branch (CD needs the PR's base; CI goes by the branch): the PRs from the
          run's branch are listed once per branch and pass, the one whose head was the run's commit wins, else the one
          open when the run was created;
        - push runs on a CD branch: the PR whose merge commit the run is on."""
        for pr in run.get("pull_requests") or []:
            if isinstance(pr, dict) and isinstance(pr.get("number"), int):
                return pr["number"], (pr.get("base") or {}).get("ref")
        branch, sha, event = run.get("head_branch"), run.get("head_sha"), str(run.get("event") or "")
        if not branch or not isinstance(sha, str):
            return None, None
        if event == "push" and branch in self.cd_branches:
            if sha not in self.merges:
                found = self.api(f"repos/{self.github}/commits/{sha}/pulls?per_page=100")
                self.merges[sha] = [pr for pr in found if isinstance(pr, dict)] if isinstance(found, list) else []
            for pr in self.merges[sha]:
                if pr.get("merge_commit_sha") == sha:
                    return pr.get("number"), (pr.get("base") or {}).get("ref")
            return None, None
        if not event.startswith("pull_request") or branch in ticket_branches:
            return None, None
        if branch not in self.pulls:
            owner = self.github.split("/", 1)[0]
            found = self.api(f"repos/{self.github}/pulls?state=all&per_page=100&head={quote(f'{owner}:{branch}')}")
            self.pulls[branch] = [pr for pr in found if isinstance(pr, dict)] if isinstance(found, list) else []
        created = timestamp(run.get("created_at"))
        exact = [pr for pr in self.pulls[branch] if (pr.get("head") or {}).get("sha") == sha]
        during = [pr for pr in self.pulls[branch] if created is not None
                  and (timestamp(pr.get("created_at")) or float("inf")) <= created
                  <= (timestamp(pr.get("closed_at")) or float("inf"))]
        for pr in exact or during[:1]:
            return pr.get("number"), (pr.get("base") or {}).get("ref")
        return None, None

    def save(self, run, ticket_branches):
        """Store one finished run and the earlier attempts of a re-run. Every GitHub call happens outside a
        transaction, and each attempt is committed on its own (earlier ones first), so a call budget that runs out
        midway keeps what was stored and the next tick goes on from there."""
        run_id, attempt = run.get("id"), run.get("run_attempt") or 1
        if not isinstance(run_id, int) or not isinstance(attempt, int) or self.stored(run_id, attempt):
            return
        number, base = self.pull(run, ticket_branches)
        # Earlier attempts of a re-run are no longer in the list; fetch the ones not stored yet.
        for earlier in range(1, attempt):
            if not self.stored(run_id, earlier):
                old = self.api(f"repos/{self.github}/actions/runs/{run_id}/attempts/{earlier}")
                if isinstance(old, dict) and old.get("status") == "completed":
                    self._insert({**old, "id": run_id, "run_attempt": earlier}, number, base)
        self._insert(run, number, base)

    def _insert(self, run, number, base):
        with self.con:
            self.con.execute("""INSERT OR IGNORE INTO metric_ci_runs(repo,run_id,run_attempt,workflow,event,
                                  head_branch,head_sha,pr_number,pr_base,run_started_at,updated_at,conclusion)
                                VALUES(?,?,?,?,?,?,?,?,?,?,?,?)""",
                             (self.repo, run["id"], run["run_attempt"], _workflow(run), run.get("event"),
                              run.get("head_branch"), run.get("head_sha"), number, base,
                              timestamp(run.get("run_started_at")), timestamp(run.get("updated_at")),
                              run.get("conclusion")))


def _ticket_branches(con, repo):
    return {row[0] for row in con.execute("""SELECT DISTINCT branch FROM runs WHERE repo=? AND branch IS NOT NULL
                                             AND branch NOT LIKE 'milestone/%'""", (repo,))}


def _collect_repo(con, repo, github, now, cd_branches):
    """Go on with the paging pass of one repo for at most CALLS GitHub calls. Raises on API failures."""
    key = STATE + repo
    state = meta_get(con, key) or {}
    if "page" not in state:
        if now - state.get("passed_at", 0) < INTERVAL:
            return
        state = {"page": 1, "started": now, "since": max(now - HISTORY, state.get("next_since", 0)),
                 "open": None}
    p = _Pass(con, repo, github, CALLS)
    p.cd_branches, p.merges = cd_branches, {}
    branches = _ticket_branches(con, repo)
    try:
        while True:
            data = p.api(f"repos/{github}/actions/runs?per_page={PER_PAGE}&page={state['page']}")
            if not isinstance(data, dict) or not isinstance(data.get("workflow_runs", []), list):
                raise ValueError("GitHub Actions 실행 목록 형식이 아니에요")
            runs = [run for run in (data.get("workflow_runs") or []) if isinstance(run, dict)]
            oldest = None
            for run in runs:
                created = timestamp(run.get("created_at"))
                if created is None:
                    continue
                oldest = created if oldest is None else min(oldest, created)
                # A re-run keeps its created_at: re-runs of runs older than the window below are not seen.
                if created < state["since"]:
                    continue
                if run.get("status") != "completed":
                    state["open"] = created if state["open"] is None else min(state["open"], created)
                    continue
                p.save(run, branches)
            with con:
                if len(runs) < PER_PAGE or oldest is None or oldest < state["since"]:
                    # Next pass: from the oldest run still running, and at least the re-run window back.
                    since = min(state["started"] - RERUN_WINDOW, state["open"] or state["started"])
                    meta_set(con, key, {"passed_at": state["started"], "next_since": since})
                    return
                state["page"] += 1
                meta_set(con, key, state)
    except _Budget:
        with con:
            meta_set(con, key, state)
    except BaseException:
        # Keep the pass where it is; retry this repo after INTERVAL.
        with con:
            meta_set(con, key, {**state, "failed_at": now})
        raise


def collect(con, *, now=None, rules=None):
    """Called from tp tick, one repo after another, each with its own call budget. A failing repo is retried after
    INTERVAL and does not hold up the others. The status in meta says which repos failed; the report leaves the
    CI / CD values empty only when GitHub is not connected or every repo failed."""
    now = time.time() if now is None else now
    if rules is None:
        from .core import repo_rules
        rules = repo_rules()
    repos = con.execute("SELECT name,github FROM repos WHERE github IS NOT NULL AND github!='' ORDER BY name").fetchall()
    if not repos:
        with con:
            meta_set(con, STATUS, {"at": now, "error": "no_repos"})
        return
    failed = dict((meta_get(con, STATUS) or {}).get("failed") or {})
    failed = {name: message for name, message in failed.items() if any(row["name"] == name for row in repos)}
    problem = None
    for row in repos:
        name = row["name"]
        if now - (meta_get(con, STATE + name) or {}).get("failed_at", 0) < INTERVAL:
            continue
        try:
            _collect_repo(con, name, row["github"], now, _cd_branches(name, rules))
            failed.pop(name, None)
        except GitHubNotConnected:
            with con:
                meta_set(con, STATUS, {"at": now, "error": "not_connected"})
            return
        except Exception as e:  # noqa: BLE001 (gh timeouts, unexpected payloads): record, go on, re-raise at the end
            failed[name] = str(e)[:300] or type(e).__name__
            problem = problem or e
    status = {"at": now, "ok": True, "failed": failed}
    if len(failed) == len(repos):
        status = {"at": now, "error": "api", "message": "; ".join(f"{k}: {v}" for k, v in failed.items())[:300],
                  "failed": failed}
    with con:
        meta_set(con, STATUS, status)
    if problem is not None:
        raise problem


# ---------------------------------------------------------------- report

def _quantile(values, q):
    ordered = sorted(values)
    pos = (len(ordered) - 1) * q
    lo = int(pos)
    hi = min(lo + 1, len(ordered) - 1)
    return ordered[lo] + (ordered[hi] - ordered[lo]) * (pos - lo)


def stats(values):
    """Mean and percentiles (linear between ranks) of a sample, rounded; None values when empty."""
    if not values:
        return {"mean": None, "p50": None, "p75": None, "p99": None, "n": 0}
    return {"mean": round(mean(values), 3), **{f"p{q}": round(_quantile(values, q / 100), 3) for q in (50, 75, 99)},
            "n": len(values)}


def _cd_branches(repo, rules):
    rule = rules.get(repo)
    if not rule:
        return set(DEFAULT_CD_BRANCHES)
    branches = {(rule.get("staging") or {}).get("branch"), (rule.get("prod") or {}).get("branch"),
                rule.get("via"), rule.get("target")}
    return {b for b in branches if b}


def records(con, rules):
    """Everything period() needs, read once per report."""
    status = meta_get(con, STATUS) or {}
    if not status.get("ok"):
        return {"status": status.get("error") or "pending", "message": status.get("message")}
    failed = sorted(status.get("failed") or {})
    branch_ticket = {}
    for row in con.execute("""SELECT repo,branch,ticket_gid FROM runs WHERE branch IS NOT NULL AND ticket_gid IS NOT NULL
                              AND branch NOT LIKE 'milestone/%' ORDER BY id"""):
        branch_ticket[row["repo"], row["branch"]] = row["ticket_gid"]
    production = {}
    for row in con.execute("SELECT ticket_gid,prod_at FROM prs WHERE ticket_gid IS NOT NULL AND prod_at IS NOT NULL"):
        at = timestamp(row["prod_at"])
        if at is not None and (row["ticket_gid"] not in production or at < production[row["ticket_gid"]]):
            production[row["ticket_gid"]] = at
    first_tool = {}
    for row in con.execute("""SELECT ticket_gid,tool FROM metric_agent_runs WHERE kind='work' AND ticket_gid IS NOT NULL
                              AND started_at IS NOT NULL ORDER BY started_at DESC"""):
        first_tool[row["ticket_gid"]] = row["tool"]

    runs, tickets, releases = [], defaultdict(list), defaultdict(list)
    placeholders = ",".join("?" for _ in EXCLUDED)
    for row in con.execute(f"""SELECT * FROM metric_ci_runs WHERE conclusion IS NOT NULL
                               AND conclusion NOT IN ({placeholders})""", EXCLUDED):
        start, end = row["run_started_at"], row["updated_at"]
        if start is None or end is None or end < start:
            continue
        minutes = (end - start) / 60
        repo, branch = row["repo"], row["head_branch"]
        cd = _cd_branches(repo, rules)
        gid = branch_ticket.get((repo, branch))
        if branch in cd or (gid is None and row["pr_base"] in cd):
            kind = "cd"
            unit = (repo, "pr", row["pr_number"]) if row["pr_number"] else (repo, "commit", branch, row["head_sha"])
            releases[unit].append((end, minutes))
        elif gid is not None:
            kind = "ci"
            tickets[gid].append((end, minutes))
        else:
            kind = None
        runs.append((end, minutes, repo, row["workflow"], kind))
    # A release.yml run after the merge has no PR in the list: join it to the PR that ran on the same commit.
    by_commit = {}
    for row in con.execute("SELECT DISTINCT repo,head_sha,pr_number FROM metric_ci_runs WHERE pr_number IS NOT NULL"):
        by_commit.setdefault((row["repo"], row["head_sha"]), row["pr_number"])
    merged = defaultdict(list)
    for unit, items in releases.items():
        if unit[1] == "commit" and (number := by_commit.get((unit[0], unit[3]))) is not None:
            unit = (unit[0], "pr", number)
        merged[unit] += items
    return {"status": "ok", "failed": failed, "runs": runs, "tickets": dict(tickets), "releases": dict(merged),
            "production": production, "first_tool": first_tool}


def period(data, start, end):
    """(values, ci) for one period: values in the report's {value, n} shape (minutes / run counts), ci with the
    mean and percentiles of every measure and of every workflow."""
    keys = ["ci_per_ticket", "ci_runs_per_ticket", "cd_per_release"]
    keys += [f"{key}_{tool}" for key in keys[:2] for tool in TOOLS]
    if data["status"] != "ok":
        values = {key: {"value": None, "n": 0} for key in keys}
        return values, {"status": data["status"], "message": data.get("message"), "failed": [], "measures": {},
                        "workflows": []}
    samples = {key: [] for key in keys}
    for gid, items in data["tickets"].items():
        at = data["production"].get(gid)
        if at is None or not start <= at < end:
            continue
        tool = data["first_tool"].get(gid)
        for suffix in ("", *([f"_{tool}"] if tool in TOOLS else [])):
            samples["ci_per_ticket" + suffix].append(sum(minutes for _, minutes in items))
            samples["ci_runs_per_ticket" + suffix].append(len(items))
    for items in data["releases"].values():
        if start <= max(at for at, _ in items) < end:
            samples["cd_per_release"].append(sum(minutes for _, minutes in items))
    workflows = defaultdict(list)
    kinds = defaultdict(set)
    for at, minutes, repo, workflow, kind in data["runs"]:
        if start <= at < end:
            workflows[repo, workflow].append(minutes)
            if kind:
                kinds[repo, workflow].add(kind)
    measures = {key: stats(values) for key, values in samples.items()}
    values = {key: {"value": measure["mean"], "n": measure["n"]} for key, measure in measures.items()}
    return values, {"status": "ok", "message": None, "failed": data.get("failed", []), "measures": measures,
                    "workflows": [{"repo": repo, "workflow": workflow, "kinds": sorted(kinds[repo, workflow]),
                                   **stats(items)} for (repo, workflow), items in sorted(workflows.items())]}
