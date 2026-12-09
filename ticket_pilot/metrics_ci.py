"""GitHub Actions run times for the metrics page (TOOTHPASTE-125).

`collect()` runs from `tp tick` and stores the finished runs of every registered repo with a GitHub slug in
metric_ci_runs, once per (run, attempt). `period()` turns them into two separate measures:

- CI, per ticket: every run (failed and re-run attempts included) of a ticket's PR (repo + PR number from `prs`) or,
  failing that, on the ticket's work branch, summed per ticket.
- CD, per release PR: runs of non-ticket PRs into the repo's staging/prod branches (staging -> main,
  milestone -> staging), including the workflows after the merge, summed per release PR. A run after a merge belongs
  to the PR whose merge commit it ran on and whose base is the run's branch; runs on those branches with no such
  release PR (direct pushes, manual runs, the workflows after a ticket PR merge) count as CD workflow runs only.

A run's execution time is run_started_at -> updated_at of that attempt; queue time is created_at -> run_started_at
on the first attempt (run_attempt == 1, since GitHub keeps attempt 1's created_at across later re-runs).
Skipped and cancelled runs are stored (so they are not fetched again) but never counted.
"""
from __future__ import annotations

import subprocess
import time
from collections import defaultdict
from statistics import mean
from urllib.parse import quote

from .integrations.github import GitHubNotConnected, gh_api
from .storage.records import meta_get, meta_set
from .metrics_usage import timestamp

STATUS = "metrics_ci_status"
STATE = "metrics_ci:"           # + repo name: the paging state of that repo
INTERVAL = 600                  # seconds between collection passes
HISTORY = 13 * 7 * 86400        # how far back the first pass reads (the report shows 12 weeks)
# GitHub allows re-running a run up to 30 days after it was created, and a re-run keeps the run's created_at: every
# pass re-reads that many days so a late attempt is still found (stored attempts are skipped, not fetched again).
RERUN_WINDOW = 30 * 86400
PER_PAGE = 100
CALLS = 15                      # GitHub API calls per tick; an unfinished pass continues on the next tick
TIME_LIMIT = 30                 # seconds one tick may spend on GitHub calls (all repos); the rest waits a tick
CALL_TIMEOUT = 20               # seconds per GitHub call
CLOSE_SLACK = 600               # a PR's runs created up to this long after it closed (release on `closed`) are its own
EXCLUDED = ("skipped", "cancelled")
TOOLS = ("codex", "claude", "agy")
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


def _slim_pr(pr):
    return {"number": pr.get("number"), "created_at": pr.get("created_at"), "closed_at": pr.get("closed_at"),
            "merge_commit_sha": pr.get("merge_commit_sha"), "head": {"sha": (pr.get("head") or {}).get("sha")},
            "base": {"ref": (pr.get("base") or {}).get("ref")}}


RUN_FIELDS = ("id", "run_attempt", "path", "name", "event", "status", "conclusion", "head_branch", "head_sha",
              "created_at", "run_started_at", "updated_at")


def _slim_run(run):
    return {**{k: run.get(k) for k in RUN_FIELDS},
            "pull_requests": [_slim_pr(pr) for pr in run.get("pull_requests") or [] if isinstance(pr, dict)]}


class _Pass:
    """One repo's share of a tick. `state` is the repo's paging state in meta: the PR lookups of this pass (`pulls`,
    `merges`) and the current page's run list (`runs`) are kept there, so a pass cut short by the call budget or the
    time limit goes on next tick from the calls it already finished instead of repeating them."""

    def __init__(self, con, repo, github, calls, deadline, cd_branches, state):
        self.con, self.repo, self.github, self.calls, self.deadline = con, repo, github, calls, deadline
        self.cd_branches = cd_branches
        self.pulls, self.merges = state.setdefault("pulls", {}), state.setdefault("merges", {})
        self.answered = 0           # GitHub calls that returned in this tick

    def api(self, path, gone=None):
        """One GitHub call within the budget. With `gone` (HTTP statuses), a missing resource (a run deleted since
        the list was read, a commit no longer in the repo) returns None instead of raising, so one deleted run does
        not stop the repo's pass on every tick."""
        left = self.deadline - time.monotonic()
        if self.calls <= 0 or left < 1:
            raise _Budget()
        self.calls -= 1
        timeout = min(CALL_TIMEOUT, left)
        try:
            data = gh_api("GET", path, timeout=timeout)
        except subprocess.TimeoutExpired:
            if timeout < CALL_TIMEOUT:  # cut short by the tick's time limit: not a failure, go on next tick
                raise _Budget() from None
            raise
        except RuntimeError as e:
            if not gone or not any(f"(HTTP {code})" in str(e) for code in gone):
                raise
            data = None
        self.answered += 1
        return data

    def stored(self, run_id, attempt):
        return self.con.execute("SELECT 1 FROM metric_ci_runs WHERE repo=? AND run_id=? AND run_attempt=?",
                                (self.repo, run_id, attempt)).fetchone() is not None

    def pull(self, run, ticket_branches):
        """(number, base) of the run's PR.
        - pull_request runs: the PR the run list names (only open PRs are named). For a merged or closed PR, the PRs
          from the run's branch are listed once per branch and pass (not for ticket branches: CI goes by the branch
          there); of those open when the run was created (or closed just before: release runs on `closed`), one whose
          head or merge commit is the run's commit wins, then the one that closed first.
        - other runs on a CD branch (push, workflow_run, ...): the PR merged into that branch with the run's commit as
          its merge commit. A direct push or a manual run has none."""
        branch, sha, event = run.get("head_branch"), run.get("head_sha"), str(run.get("event") or "")
        if event.startswith("pull_request"):
            listed = [pr for pr in run.get("pull_requests") or []
                      if isinstance(pr, dict) and isinstance(pr.get("number"), int)]
            if listed:
                pr = next((pr for pr in listed if (pr.get("head") or {}).get("sha") == sha), listed[0])
                return pr["number"], (pr.get("base") or {}).get("ref")
        if not branch or not isinstance(sha, str):
            return None, None
        if not event.startswith("pull_request"):
            if branch not in self.cd_branches:
                return None, None
            if sha not in self.merges:
                found = self.api(f"repos/{self.github}/commits/{sha}/pulls?per_page=100", gone=(404, 410, 422))
                self.merges[sha] = [_slim_pr(pr) for pr in found if isinstance(pr, dict)] if isinstance(found, list) else []
            for pr in self.merges[sha]:
                if pr.get("merge_commit_sha") == sha and (pr.get("base") or {}).get("ref") == branch:
                    return pr.get("number"), branch
            return None, None
        created = timestamp(run.get("created_at"))
        if branch in ticket_branches or created is None:
            return None, None
        if branch not in self.pulls:
            owner = self.github.split("/", 1)[0]
            found = self.api(f"repos/{self.github}/pulls?state=all&per_page=100&head={quote(f'{owner}:{branch}')}")
            self.pulls[branch] = [_slim_pr(pr) for pr in found if isinstance(pr, dict)] if isinstance(found, list) else []
        closed = lambda pr: timestamp(pr.get("closed_at")) or float("inf")  # noqa: E731
        during = [pr for pr in self.pulls[branch]
                  if (timestamp(pr.get("created_at")) or 0) <= created <= closed(pr) + CLOSE_SLACK]
        exact = [pr for pr in during if sha in ((pr.get("head") or {}).get("sha"), pr.get("merge_commit_sha"))]
        for pr in sorted(exact or during, key=closed)[:1]:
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
        # Earlier attempts of a re-run are no longer in the list; fetch the ones not stored yet. An attempt GitHub no
        # longer has means the run was deleted after the list was read (attempts are only deleted with their run):
        # leave the whole run out and go on with the next one.
        for earlier in range(1, attempt):
            if not self.stored(run_id, earlier):
                old = self.api(f"repos/{self.github}/actions/runs/{run_id}/attempts/{earlier}", gone=(404, 410))
                if old is None:
                    return
                if isinstance(old, dict) and old.get("status") == "completed":
                    self._insert({**old, "id": run_id, "run_attempt": earlier}, number, base)
        self._insert(run, number, base)

    def _insert(self, run, number, base):
        with self.con:
            self.con.execute("""INSERT OR IGNORE INTO metric_ci_runs(repo,run_id,run_attempt,workflow,event,
                                  head_branch,head_sha,pr_number,pr_base,created_at,run_started_at,updated_at,conclusion)
                                VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)""",
                             (self.repo, run["id"], run["run_attempt"], _workflow(run), run.get("event"),
                              run.get("head_branch"), run.get("head_sha"), number, base,
                              timestamp(run.get("created_at")), timestamp(run.get("run_started_at")),
                              timestamp(run.get("updated_at")), run.get("conclusion")))


def _ticket_branches(con, repo):
    return {row[0] for row in con.execute("""SELECT DISTINCT branch FROM runs WHERE repo=? AND branch IS NOT NULL
                                             AND branch NOT LIKE 'milestone/%'""", (repo,))}


def _collect_repo(con, repo, github, now, cd_branches, deadline):
    """Go on with the paging pass of one repo for at most CALLS GitHub calls and until `deadline` (monotonic).
    Returns how many GitHub calls returned (None when the repo was not due). Raises on API failures."""
    key = STATE + repo
    state = meta_get(con, key) or {}
    if "page" not in state:
        if now - state.get("passed_at", 0) < INTERVAL:
            return None
        state = {"page": 1, "started": now, "since": max(now - HISTORY, state.get("next_since", 0)),
                 "open": None}
    p = _Pass(con, repo, github, CALLS, deadline, cd_branches, state)
    branches = _ticket_branches(con, repo)
    try:
        while True:
            if "runs" not in state:
                data = p.api(f"repos/{github}/actions/runs?per_page={PER_PAGE}&page={state['page']}")
                if not isinstance(data, dict) or not isinstance(data.get("workflow_runs", []), list):
                    raise ValueError("GitHub Actions 실행 목록 형식이 아니에요")
                state["runs"] = [_slim_run(run) for run in (data.get("workflow_runs") or []) if isinstance(run, dict)]
            runs = state["runs"]
            oldest = None
            for run in runs:
                created = timestamp(run.get("created_at"))
                if created is None:
                    continue
                oldest = created if oldest is None else min(oldest, created)
                # A re-run keeps its created_at; RERUN_WINDOW covers every run GitHub still lets you re-run.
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
                    return p.answered
                state["page"] += 1
                del state["runs"]
                meta_set(con, key, state)
    except _Budget:
        with con:
            meta_set(con, key, state)
        return p.answered
    except BaseException:
        # Keep the pass where it is; retry this repo after INTERVAL.
        with con:
            meta_set(con, key, {**state, "failed_at": now})
        raise


def collect(con, *, now=None, rules=None):
    """Called from tp tick (with the tick lock held), one repo after another, each with its own call budget and all
    together within TIME_LIMIT seconds, so a slow GitHub does not hold up the regular tick. A failing repo is retried
    after INTERVAL and does not hold up the others. The status in meta says which repos failed; the report leaves the
    CI / CD values empty only when GitHub is not connected or every repo failed."""
    now = time.time() if now is None else now
    if rules is None:
        from .config_runtime import repo_rules
        rules = repo_rules()
    repos = con.execute("SELECT name,github FROM repos WHERE github IS NOT NULL AND github!='' ORDER BY name").fetchall()
    if not repos:
        with con:
            meta_set(con, STATUS, {"at": now, "error": "no_repos"})
        return
    failed = dict((meta_get(con, STATUS) or {}).get("failed") or {})
    failed = {name: message for name, message in failed.items() if any(row["name"] == name for row in repos)}
    problem = None
    deadline = time.monotonic() + TIME_LIMIT
    # Start after the repo the time limit stopped last, so one slow repo does not starve the ones after it.
    names = [row["name"] for row in repos]
    resume = (meta_get(con, STATUS) or {}).get("resume")
    first = (names.index(resume) + 1) % len(names) if resume in names else 0
    resume = None
    for row in repos[first:] + repos[:first]:
        name = row["name"]
        if now - (meta_get(con, STATE + name) or {}).get("failed_at", 0) < INTERVAL:
            continue
        try:
            answered = _collect_repo(con, name, row["github"], now, _cd_branches(name, rules), deadline)
            # A failed repo stays marked until GitHub answers it again (a retry cut short by the limit proves nothing).
            if answered:
                failed.pop(name, None)
            if time.monotonic() >= deadline - 1 and resume is None:
                resume = name
        except GitHubNotConnected:
            with con:
                meta_set(con, STATUS, {"at": now, "error": "not_connected"})
            return
        except Exception as e:  # noqa: BLE001 (gh timeouts, unexpected payloads): record, go on, re-raise at the end
            failed[name] = str(e)[:300] or type(e).__name__
            problem = problem or e
    status = {"at": now, "ok": True, "failed": failed, "resume": resume}
    if len(failed) == len(repos):
        status = {"at": now, "error": "api", "message": "; ".join(f"{k}: {v}" for k, v in failed.items())[:300],
                  "failed": failed, "resume": resume}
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
    pr_ticket = {(row["repo"], row["number"]): row["ticket_gid"] for row in con.execute(
        """SELECT repo,number,ticket_gid FROM prs WHERE ticket_gid IS NOT NULL AND ticket_gid NOT LIKE 'ms:%'
           AND number IS NOT NULL""")}
    production = {}
    for row in con.execute("SELECT ticket_gid,prod_at FROM prs WHERE ticket_gid IS NOT NULL AND prod_at IS NOT NULL"):
        at = timestamp(row["prod_at"])
        if at is not None and (row["ticket_gid"] not in production or at < production[row["ticket_gid"]]):
            production[row["ticket_gid"]] = at
    first_tool = {}
    for row in con.execute("""SELECT ticket_gid,tool FROM metric_agent_runs WHERE kind='work' AND ticket_gid IS NOT NULL
                              AND started_at IS NOT NULL ORDER BY started_at,rowid"""):
        first_tool.setdefault(row["ticket_gid"], row["tool"])

    runs, tickets, releases = [], defaultdict(list), defaultdict(list)
    # A repo whose last collection failed only has the runs received before it: its stored runs leave every measure
    # (ticket CI, release CD, workflows), and so does a ticket with a run in it, so the values are the other repos'.
    partial = set()
    placeholders = ",".join("?" for _ in EXCLUDED)
    for row in con.execute(f"""SELECT * FROM metric_ci_runs WHERE conclusion IS NOT NULL
                               AND conclusion NOT IN ({placeholders})""", EXCLUDED):
        created, start, end = row["created_at"], row["run_started_at"], row["updated_at"]
        if start is None or end is None or end < start:
            continue
        minutes = (end - start) / 60
        # GitHub keeps attempt 1's created_at on re-runs, so queue time only applies to run_attempt == 1.
        queue = (start - created) / 60 if row["run_attempt"] == 1 and created is not None and start >= created else None
        repo, branch, number, base = row["repo"], row["head_branch"], row["pr_number"], row["pr_base"]
        cd = _cd_branches(repo, rules)
        # The ticket's PR first (by repo and number), then the work branch.
        gid = pr_ticket.get((repo, number)) or branch_ticket.get((repo, branch))
        if repo in failed:
            if gid is not None:
                partial.add(gid)
            continue
        if gid is not None and branch not in cd:
            kind = "ci"
            tickets[gid].append((end, minutes, queue, row["run_attempt"]))
        elif branch in cd or base in cd:
            kind = "cd"
            if number and base in cd and (repo, number) not in pr_ticket:
                releases[repo, number].append((end, minutes, queue, row["run_attempt"]))
        else:
            kind = None
        runs.append((end, minutes, queue, repo, row["workflow"], kind))
    tickets = {gid: items for gid, items in tickets.items() if gid not in partial}
    return {"status": "ok", "failed": failed, "runs": runs, "tickets": tickets, "releases": dict(releases),
            "production": production, "first_tool": first_tool}


def period(data, start, end):
    """(values, ci) for one period: values in the report's {value, n} shape (minutes / run counts), ci with the
    mean and percentiles of every measure and of every workflow (including queue times)."""
    keys = ["ci_per_ticket", "ci_queue_per_ticket", "ci_runs_per_ticket", "cd_per_release", "cd_queue_per_release"]
    keys += [f"{key}_{tool}" for key in ("ci_per_ticket", "ci_queue_per_ticket", "ci_runs_per_ticket") for tool in TOOLS]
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
        attempt1 = [item for item in items if item[3] == 1]
        queued = [q for _, _, q, a in items if a == 1 and q is not None]
        # Skip partial queue sums when a ticket mixes pre- and post-migration attempt-1 runs.
        full_queue = bool(queued) and len(queued) == len(attempt1)
        for suffix in ("", *([f"_{tool}"] if tool in TOOLS else [])):
            samples["ci_per_ticket" + suffix].append(sum(minutes for _, minutes, _, _ in items))
            samples["ci_runs_per_ticket" + suffix].append(len(items))
            if full_queue:
                samples["ci_queue_per_ticket" + suffix].append(sum(queued))
    for items in data["releases"].values():
        if start <= max(at for at, _, _, _ in items) < end:
            samples["cd_per_release"].append(sum(minutes for _, minutes, _, _ in items))
            attempt1 = [item for item in items if item[3] == 1]
            queued = [q for _, _, q, a in items if a == 1 and q is not None]
            if queued and len(queued) == len(attempt1):
                samples["cd_queue_per_release"].append(sum(queued))
    workflows = defaultdict(list)
    workflow_queues = defaultdict(list)
    kinds = defaultdict(set)
    for at, minutes, queue, repo, workflow, kind in data["runs"]:
        if start <= at < end:
            workflows[repo, workflow].append(minutes)
            if queue is not None:
                workflow_queues[repo, workflow].append(queue)
            if kind:
                kinds[repo, workflow].add(kind)
    measures = {key: stats(values) for key, values in samples.items()}
    values = {key: {"value": measure["mean"], "n": measure["n"]} for key, measure in measures.items()}
    return values, {"status": "ok", "message": None, "failed": data.get("failed", []), "measures": measures,
                    "workflows": [{"repo": repo, "workflow": workflow, "kinds": sorted(kinds[repo, workflow]),
                                   **stats(items), "queue": stats(workflow_queues[repo, workflow])}
                                  for (repo, workflow), items in sorted(workflows.items())]}
