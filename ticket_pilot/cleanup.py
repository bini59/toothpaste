"""Remove ticket worktrees once their change is live in production (2026-10-19).

Scope: only worktrees ticket-pilot knows from its runs or failed-start reservations. Manually created worktrees
(Orca or git) are never touched unless adopted. A merge into staging/dev is not enough to count as live.

For every ticket worktree whose PRs are all merged (none open), each merged PR is checked against the sha production
runs now (`track.deployed_sha`: prod CodePipeline / deploy workflow, ECS rollout) in this order:
  merge   the PR's merge/squash commit is an ancestor of the deployed sha
  cherry  every non-merge commit of the PR has a patch-equivalent commit there (`git cherry`; cherry-pick releases)
  patch   the PR's whole diff (merge-base..head) reverse-applies cleanly onto the deployed tree
          (cherry-picks with conflict fixes, multi-commit squashes)
  agent   none of the above, but production shows signs of the PR (its number/key/commit shas in commit messages, or
          its files changed in production after the merge): the automation "ticket-pilot: worktree cleanup"
          compares the code and records live / not_live for that deployed sha (`tp cleanup-verdict`)
When every merged PR is live, the worktree is removed right away (`git worktree remove`; worktrees Orca made before the
local runner with `orca worktree rm`, verified with `git worktree list` + the path), then the local branch is deleted. The
remote branch and the PR stay. Before that, docker compose projects whose working_dir is the worktree (agent preview
containers, often `restart: unless-stopped`) are taken down; volumes stay (`compose_down`, TOOTHPASTE-135). They do
not keep the worktree: they would restart forever and block it. Containers listed but not removable (the daemon
went away midway) do: the removal stops with an error and the next scan retries.

Skipped tickets (건너뜀, e.g. dropped with 그만두기; 2026-10-23) need no production check: their worktree is
removed as soon as no agent or unmanaged dev server runs in it, uncommitted/unpushed work included. A server
started with tp dev is stopped on removal. This also covers worktrees reserved by dispatch after a failed start.
Remote branch and PR stay.

Kept (reason stored, checked again next tick) when: uncommitted changes, local commits that are in neither the PR heads
nor production, an open PR from the branch, a ticket agent still running (runner handle; Orca agent state for legacy
worktrees), or a process listening on a port with its cwd inside the worktree (dev server). Main worktrees and paths
outside runner.root() (and ~/orca/workspaces for legacy worktrees) are never removed.
"""
from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import tempfile
import time

from . import runner as R
from . import devserver, worktree_dev
from .core import db, dispatch_lock, event, gh_json, meta_get, meta_set, now, orca_json, project_map, run
from .track import deployed_sha, track_config

WORKSPACES = os.path.expanduser("~/orca/workspaces") + "/"  # legacy: worktrees Orca made before the local runner
SAFE_AGENT_STATES = {"done"}
# agent CLIs keep a localhost port open while idle; the runner handle / Orca's agent state decides whether they are busy
AGENT_PROCS = {"codex", "claude", "agy", "node_repl", "orca"}


def _git(repo: str, *args: str, check: bool = False, timeout: int = 120, **kw):
    return run(["git", "-C", repo, *args], check=check, timeout=timeout, **kw)


def _fetch(repo_path: str, refs: list[str]):
    """Objects only (FETCH_HEAD): no branch or working tree changes in the clone."""
    _git(repo_path, "fetch", "-q", "--no-tags", "origin", *refs, timeout=240)


def _own_commits(github: str, number: int) -> list[str]:
    return run(["gh", "api", f"repos/{github}/pulls/{number}/commits", "--paginate",
                "--jq", ".[] | select((.parents | length) == 1) | .sha"], timeout=120).stdout.split()


def _merge_base(repo_path: str, pr: dict, prod: str) -> str | None:
    """Where the PR's diff starts: merge-base of its head with the base branch at merge time (merge_sha^1)."""
    base = f"{pr['merge_sha']}^1" if pr.get("merge_sha") else prod
    p = _git(repo_path, "merge-base", base, pr["head_sha"])
    return p.stdout.strip() or None if p.returncode == 0 else None


def _patch_live(repo_path: str, pr: dict, prod: str) -> bool:
    mb = _merge_base(repo_path, pr, prod)
    if not mb:
        return False
    diff = _git(repo_path, "diff", "--binary", mb, pr["head_sha"], timeout=120).stdout
    if not diff.strip():
        return True
    fd, idx = tempfile.mkstemp(prefix="tp-cleanup-idx-")
    os.close(fd)
    os.remove(idx)
    env = dict(os.environ, GIT_INDEX_FILE=idx)
    try:
        _git(repo_path, "read-tree", prod, check=True, env=env)
        p = subprocess.run(["git", "-C", repo_path, "apply", "--cached", "--reverse", "--check", "-"], input=diff,
                           capture_output=True, text=True, env=env, timeout=120)
        return p.returncode == 0
    finally:
        if os.path.exists(idx):
            os.remove(idx)


def _signals(repo_path: str, pr: dict, key: str, own: list[str], prod: str) -> list[str]:
    """Hints that production may hold the PR although the mechanical checks failed (worth an agent comparison)."""
    mb = _merge_base(repo_path, pr, prod)
    if not mb:
        return []
    out = []
    log = _git(repo_path, "log", "--format=%H%x1f%B%x1e", f"{mb}..{prod}", timeout=120).stdout
    pats = [re.compile(rf"#{pr['number']}\b"), re.compile(re.escape(key), re.I)] + [re.compile(s[:12]) for s in own]
    for entry in log.split("\x1e"):
        if "\x1f" not in entry:
            continue
        sha, body = entry.strip().split("\x1f", 1)
        if any(p.search(body) for p in pats):
            out.append(f"prod commit {sha[:7]} mentions PR #{pr['number']}/{key}")
            break
    files = _git(repo_path, "diff", "--name-only", mb, pr["head_sha"]).stdout.split()
    if files and pr.get("merged_at"):
        touched = _git(repo_path, "log", "--format=%h", f"--since={pr['merged_at']}", f"{mb}..{prod}", "--", *files[:200]).stdout.split()
        if touched:
            out.append(f"{len(touched)} prod commit(s) since the merge touch the PR's files ({', '.join(touched[:3])})")
    return out


def _pr_info(con, p) -> dict:
    """prs row -> dict with merge_sha/base/merged_at (backfilled from GitHub for PRs scanned before those columns)."""
    d = dict(p)
    if not d.get("merge_sha") or not d.get("merged_at"):
        info = gh_json(["pr", "view", d["url"], "--json", "baseRefName,mergedAt,mergeCommit,headRefOid"])
        d.update(base=info["baseRefName"], merged_at=info["mergedAt"],
                 merge_sha=(info.get("mergeCommit") or {}).get("oid"), head_sha=info.get("headRefOid") or d["head_sha"])
        con.execute("UPDATE prs SET base=?, merged_at=?, merge_sha=?, head_sha=? WHERE url=?",
                    (d["base"], d["merged_at"], d["merge_sha"], d["head_sha"], d["url"]))
    return d


def check_pr(con, repo_path: str, github: str, p, key: str, prod: str, fetched: set) -> dict:
    pr = _pr_info(con, p)
    refs = [f"refs/pull/{pr['number']}/head"] + ([pr["merge_sha"]] if pr.get("merge_sha") else [])
    if prod not in fetched:
        refs.append(prod)
        fetched.add(prod)
    _fetch(repo_path, refs)
    res = {"number": pr["number"], "url": pr["url"], "merge_sha": pr.get("merge_sha"), "head_sha": pr["head_sha"],
           "merged_at": pr.get("merged_at"), "base": pr.get("base"), "live": None, "signals": []}
    if pr.get("merge_sha") and _git(repo_path, "merge-base", "--is-ancestor", pr["merge_sha"], prod).returncode == 0:
        res["live"] = "merge"
        return res
    own = _own_commits(github, pr["number"])
    if own:
        out = _git(repo_path, "cherry", prod, pr["head_sha"], timeout=120).stdout
        missing = {ln[2:].strip() for ln in out.splitlines() if ln.startswith("+ ")}
        if not any(c in missing for c in own):
            res["live"] = "cherry"
            return res
    if _patch_live(repo_path, pr, prod):
        res["live"] = "patch"
        return res
    res["signals"] = _signals(repo_path, pr, key, own, prod)
    res["own_commits"] = own
    return res


# ---------------------------------------------------------------- safety

def _managed(path: str) -> bool:
    real = os.path.realpath(path)
    return real.startswith(str(R.root()) + "/") or real.startswith(os.path.realpath(WORKSPACES) + "/")


def _legacy(path: str) -> bool:
    return os.path.realpath(path).startswith(os.path.realpath(WORKSPACES) + "/") and shutil.which("orca") is not None


def _ps_entries() -> dict[str, dict]:
    if not shutil.which("orca"):
        return {}
    try:
        r = orca_json(["worktree", "ps", "--limit", "1000"], timeout=60)
        return {w["path"]: w for w in r.get("worktrees", [])}
    except Exception:  # noqa: BLE001
        return {}


def _listening_in(path: str, managed: int | None = None) -> list[str]:
    """Listeners that need the worktree kept. Cleanup can terminate its registered tp dev session."""
    if not shutil.which("lsof") and os.path.exists("/proc/net/tcp"):
        return [f"{p['name']}({p['pid']}) :{p['port']}" for p in devserver.proc_listeners(directory=path)
                if p["name"] not in AGENT_PROCS and not worktree_dev.in_session(p["pid"], managed)]
    p = run(["lsof", "-nP", "-d", "cwd", "-Fpcn"], check=False, timeout=60)
    pids, cur, name = {}, None, ""
    for ln in p.stdout.splitlines():
        if ln.startswith("p"):
            cur = ln[1:]
        elif ln.startswith("c"):
            name = ln[1:]
        elif ln.startswith("n") and cur and (ln[1:] == path or ln[1:].startswith(path + "/")):
            pids[cur] = name
    out = []
    for pid, name in pids.items():
        if name in AGENT_PROCS or worktree_dev.in_session(int(pid), managed):
            continue
        q = run(["lsof", "-nP", "-a", "-p", pid, "-iTCP", "-sTCP:LISTEN", "-Fn"], check=False, timeout=30)
        ports = [ln[1:] for ln in q.stdout.splitlines() if ln.startswith("n")]
        if ports:
            out.append(f"{name}({pid}) {ports[0]}")
    return out


def safety(con, path: str, repo_path: str, github: str, branch: str, keep_shas: list[str] | None, wt: dict, ps: dict) -> str | None:
    """None when the worktree can go, else the reason to keep it. keep_shas=None (skipped ticket): the owner threw the
    work away, so local changes and open PRs do not keep it."""
    if wt.get("isMainWorktree") or not _managed(path) or os.path.realpath(path) == os.path.realpath(repo_path):
        return "메인 워크트리/관리 경로 밖"
    if keep_shas is None:
        return _busy(con, path, ps, wt)
    st = _git(path, "status", "--porcelain")
    if st.returncode != 0:
        return f"git status 실패: {st.stderr.strip()[:120]}"
    if st.stdout.strip():
        return f"커밋 안 된 변경 {len(st.stdout.strip().splitlines())}개"
    extra = _git(path, "rev-list", "--count", "HEAD", "--not", *keep_shas)
    if extra.returncode != 0 or extra.stdout.strip() != "0":
        return f"PR/프로덕션에 없는 로컬 커밋 {extra.stdout.strip() or '?'}개"
    if branch:
        open_prs = gh_json(["pr", "list", "--repo", github, "--head", branch, "--state", "open", "--json", "number"]) or []
        if open_prs:
            return f"열린 PR #{open_prs[0]['number']}"
    return _busy(con, path, ps, wt)


def _busy(con, path: str, ps: dict, wt: dict) -> str | None:
    if any(R.running(h) for h in wt.get("handles") or []):
        return "티켓 에이전트 실행 중"
    busy = [a.get("state") for a in (ps.get(path) or {}).get("agents", []) if a.get("state") not in SAFE_AGENT_STATES]
    if busy:
        return f"Orca 에이전트 실행 중 ({busy[0]})"
    srv = _listening_in(os.path.realpath(path), worktree_dev.managed_pid(worktree_dev.record(con, path)))
    if srv:
        return f"워크트리에서 서버 실행 중: {srv[0]}"
    return None


# ---------------------------------------------------------------- removal

def _worktree_paths(repo_path: str) -> set[str]:
    out = _git(repo_path, "worktree", "list", "--porcelain").stdout
    return {os.path.realpath(ln[9:]) for ln in out.splitlines() if ln.startswith("worktree ")}


def _gone(path: str, repo_path: str) -> bool:
    return not os.path.exists(path) and os.path.realpath(path) not in _worktree_paths(repo_path)


def _drop_branch(repo_path: str, branch: str) -> str:
    if not branch or _git(repo_path, "show-ref", "--verify", "--quiet", f"refs/heads/{branch}").returncode != 0:
        return "로컬 브랜치 없음"
    used = _git(repo_path, "worktree", "list", "--porcelain").stdout + "\n"
    if f"branch refs/heads/{branch}\n" in used:
        return f"로컬 브랜치 {branch} 유지 (다른 워크트리가 사용 중)"
    _git(repo_path, "branch", "-D", branch, check=True)
    return f"로컬 브랜치 {branch} 삭제"


def remove(con, path: str, repo_path: str, branch: str, wait_s: int = 120, force: bool = False, *,
           checkout_id: str | None = None) -> str | None:
    """git worktree remove (force: a skipped ticket's local changes go too), then delete the local branch.
    Legacy Orca worktrees: orca worktree rm, then wait for it (Orca answers before the checkout is gone).
    Returns a note, or None while an Orca removal is still in progress (finished on a later tick)."""
    # Both scan paths commit "removing" before this call, so new tp dev starts stay out during removal.
    worktree_dev.stop(con, path)
    if checkout_id and not R.owns_checkout(path, branch, checkout_id):
        raise RuntimeError("삭제를 준비하는 동안 워크트리가 바뀌었어요")
    left = None
    try:
        downed = compose_down(con, path)
    except DockerLeft as e:
        downed, left = e.downed, e
    if downed:
        docker_note = "Docker 컨테이너 내림: " + ", ".join(downed) + ", "
        # recorded now: the containers are gone even if the worktree removal below fails (or Orca is still at it)
        event(con, "cleanup", f"{os.path.basename(path)}: {docker_note.rstrip(', ')}")
        con.commit()
    else:
        docker_note = ""
    if left is not None:
        # keep the worktree (and the run unremoved): the next scan finds it again and retries the containers
        raise left
    if checkout_id or not _legacy(path):
        R.remove(repo_path, path, force=force)
        return docker_note + "워크트리 삭제, " + _drop_branch(repo_path, branch)
    orca_json(["worktree", "rm", "--worktree", f"path:{path}", *(["--force"] if force else [])], timeout=300)
    for _ in range(wait_s // 3):
        if _gone(path, repo_path):
            return docker_note + "워크트리 삭제, " + _drop_branch(repo_path, branch)
        time.sleep(3)
    return None


class DockerLeft(RuntimeError):
    """Containers of the worktree were listed but could not all be removed; `downed` were."""

    def __init__(self, left: list[str], downed: list[str], changed: bool = False):
        why = "Docker 대상이 정리 도중 바뀌거나 응답하지 않아" if changed else "Docker 컨테이너를 내리지 못해"
        super().__init__(f"{why} 워크트리 유지 (다음 정리에서 재시도)" + (": " + ", ".join(left) if left else ""))
        self.left, self.downed = left, downed


COMPOSE_PROJECT = "com.docker.compose.project"
COMPOSE_DIR = "com.docker.compose.project.working_dir"


def _inside(d: str, paths: set[str]) -> bool:
    return any(d == p or d.startswith(p + "/") for p in paths)


def _docker_env(pin: dict | None = None) -> dict:
    return {k: v for k, v in os.environ.items() if not k.startswith("COMPOSE_")} | (pin or {})


def _pin() -> dict:
    """DOCKER_CONTEXT of the context the CLI uses now, so every docker command of one cleanup goes to the same
    target even if the current context is switched meanwhile (e.g. Docker Desktop on Linux starting and taking it
    over). DOCKER_HOST, when set, still wins over it, as it did for `context show`. Empty when the CLI has no
    contexts (the ID check around the cleanup still applies)."""
    try:
        q = run(["docker", "context", "show"], cwd="/", env=_docker_env(), check=False, timeout=30)
    except (OSError, subprocess.TimeoutExpired):
        return {}
    name = q.stdout.strip() if q.returncode == 0 else ""
    return {"DOCKER_CONTEXT": name} if name else {}


def _docker(con, path: str, args: list[str], timeout: int = 60, *, pin: dict) -> subprocess.CompletedProcess | None:
    """Run docker on the pinned context without tp's own COMPOSE_* environment, from "/" (no compose file is ever
    loaded). A failure is an error event (committed right away: the caller committed "removing" already) and None."""
    try:
        q = run(["docker", *args], cwd="/", env=_docker_env(pin), check=False, timeout=timeout)
        err = q.returncode and ((q.stderr or q.stdout).strip()[-300:] or f"exit {q.returncode}")
    except (OSError, subprocess.TimeoutExpired) as e:
        q, err = None, str(e)[-300:]
    if err:
        event(con, "error", f"cleanup {os.path.basename(path)}: docker {' '.join(args[:2])}: {err}")
        con.commit()
        return None
    return q


def compose_down(con, path: str) -> list[str]:
    """Take down the docker compose containers started from this worktree (TOOTHPASTE-135): agents run
    `docker compose up` there for previews, and `restart: unless-stopped` brings them back after the worktree is gone.
    Only the containers found with a compose working_dir label that is the worktree or below it, by ID, one-off
    `compose run` containers included; never `compose down -p`, which would take whatever has the project name by
    then (e.g. the main checkout's containers). Networks: only of projects whose every container was this worktree's
    at the first listing, only the network IDs those containers were attached to then and that still exist with the
    project label (a network the main checkout creates under the same name, before or during this, has another ID),
    and only once the project has no container left and nothing is attached; volumes stay. A network whose
    containers were all removed before this cleanup stays: nothing ties it to this worktree any more.
    Returns the names of the containers actually removed; no Docker or a stopped daemon is skipped silently. Once
    containers were listed, one that is still there after `rm -f` raises DockerLeft (after the network step), so the
    caller keeps the worktree and the next cleanup retries (e.g. the daemon went away in between). Those containers
    are kept in `meta` (`docker_left:<path>`, committed before raising) under the ID of the daemon they were listed on
    (`docker info`): while they are recorded, a later cleanup that cannot list containers (Docker still down or gone)
    or talks to another daemon (Docker context changed) raises DockerLeft again instead of skipping, and a daemon's
    record is dropped only once a listing of that daemon succeeds and nothing of the worktree is left there.
    Within one cleanup every docker command goes to the context current at its start (`_pin`). The daemon ID is
    taken right before and right after the listing: unless both are read and equal, the listing's source is not
    confirmed, so nothing is removed or dropped, the listed containers are recorded once as unconfirmed (`?`) with
    the daemons that were read as candidates (either may have answered), and DockerLeft keeps the worktree. An
    unconfirmed container is settled by the first confirmed listing of a candidate that has it (container IDs are
    unique, so it was that daemon's: removed there, or recorded as left on it), or once every candidate's confirmed
    listing lacks it (no candidate: the first confirmed listing settles it). The ID is checked once more after the last
    command: when it differs or cannot be read, the listed containers are recorded as left on the confirmed daemon,
    no record is dropped, and DockerLeft keeps the worktree."""
    key = DOCKER_LEFT + os.path.realpath(path)
    # {daemon: {container id: name}} not confirmed gone by an earlier cleanup, per Docker daemon they were listed on
    pending = {d: c for d, c in (meta_get(con, key) or {}).items() if isinstance(c, dict) and c}
    p = daemon = None
    pin: dict = {}
    if shutil.which("docker"):  # no Docker here (e.g. inside tp's own container, TP-164)
        pin = _pin()
        daemon = _daemon_id(pin)  # identified right before and right after the listing, and once everything is done
        fmt = "{{.ID}}\t{{.Names}}\t{{.Label \"%s\"}}\t{{.Label \"%s\"}}" % (COMPOSE_PROJECT, COMPOSE_DIR)
        try:  # listed even when the first ID was unreadable: whether Docker answers decides between skip and wait
            p = run(["docker", "ps", "-a", "--filter", f"label={COMPOSE_DIR}", "--format", fmt], cwd="/",
                    env=_docker_env(pin), check=False, timeout=30)
        except (OSError, subprocess.TimeoutExpired):
            p = None
    if p is None or p.returncode != 0:  # Docker Desktop not running
        if pending:
            raise DockerLeft(_names(pending), [])
        return []
    listed_on = _daemon_id(pin)
    paths = {path.rstrip("/"), os.path.realpath(path)}
    mine: list[tuple[str, str, str]] = []
    shared: set[str] = set()  # projects that also have containers of another checkout
    for ln in p.stdout.splitlines():
        parts = ln.split("\t")
        if len(parts) != 4 or not parts[3]:
            continue
        cid, name, project, wd = parts
        if _inside(wd.rstrip("/"), paths) or _inside(os.path.realpath(wd), paths):
            mine.append((cid, name, project))
        else:
            shared.add(project)
    if daemon is None or listed_on != daemon:
        # which daemon answered the listing is not confirmed (the first ID was unreadable, or the target changed or
        # stopped answering around it): nothing is removed or dropped, the listed containers are recorded once as
        # unconfirmed, with every daemon that may have answered as a candidate (settled by confirmed listings, see
        # below), and the worktree waits for a cleanup whose listing is confirmed
        keep = {d: dict(c) for d, c in pending.items()}
        on = sorted({daemon, listed_on} - {None})  # empty: no ID was readable, any daemon may have answered
        unsure = keep.get(UNSURE, {})
        known = {cid for d, c in pending.items() if d != UNSURE for cid in c}  # already confirmed on a daemon
        for cid, name, _ in mine:
            if cid not in known:
                prev = unsure[cid]["on"] if cid in unsure else on
                unsure[cid] = {"name": name, "on": sorted(set(prev) | set(on)) if prev and on else []}
        if unsure:
            keep[UNSURE] = unsure
        _keep_left(con, key, pending, keep, changed=True)
    downed: list[str] = []
    left: list[tuple[str, str]] = []
    if mine:
        own = {c[2] for c in mine if c[2] and c[2] not in shared}
        nets = {project: _project_networks(con, path, project, [c[0] for c in mine if c[2] == project], pin=pin)
                for project in sorted(own)}  # taken before anything is stopped
        _docker(con, path, ["stop", *(c[0] for c in mine)], timeout=180, pin=pin)  # graceful first; rm -f makes sure
        for cid, name, _ in mine:
            if _docker(con, path, ["rm", "-f", cid], pin=pin):
                downed.append(name)
            elif _exists(con, path, cid, pin=pin):
                left.append((cid, name))
        for project, ids in nets.items():
            _drop_networks(con, path, project, ids, pin=pin)
    if _daemon_id(pin) != daemon:
        # the target changed or stopped answering after the confirmed listing: the removals may have gone to another
        # daemon, so the listed containers stay recorded on the daemon they were listed on, nothing recorded is
        # dropped, and the worktree waits for the next cleanup
        keep = dict(pending)
        if mine:
            keep[daemon] = {**pending.get(daemon, {}), **{cid: name for cid, name, _ in mine}}
        _keep_left(con, key, pending, keep, changed=True)
    # records of other daemons stay (e.g. Desktop stopped, the CLI fell back to Engine); this daemon's is replaced
    others = {d: c for d, c in pending.items() if d not in (daemon, UNSURE)}
    listed = {c[0] for c in mine}
    unsure = {}
    for cid, v in pending.get(UNSURE, {}).items():
        if cid in listed:
            continue  # it was this daemon's: removed now, or recorded as left on it below
        on = [d for d in v.get("on") or [] if d != daemon]
        if on:  # another candidate may still have it; no candidate, or none left: this listing settles it
            unsure[cid] = {**v, "on": on}
    if unsure:
        others[UNSURE] = unsure
    if left:
        others[daemon] = dict(left)
    _keep_left(con, key, pending, others, downed)
    return downed


DOCKER_LEFT = "docker_left:"
UNSURE = "?"  # {container id: {"name", "on": candidate daemons}} listed where the answering daemon was not confirmed


def _names(records: dict) -> list[str]:
    names = {cid: v["name"] if d == UNSURE else v for d, c in records.items() for cid, v in c.items()}
    return sorted(names.values())  # one per container


def _daemon_id(pin: dict) -> str | None:
    """Which Docker daemon the CLI talks to now (its engine ID and name): the context may change between cleanups,
    e.g. Docker Desktop on Linux stopped and the CLI back on the `default` context of a separate Docker Engine."""
    try:
        q = run(["docker", "info", "--format", "{{.ID}}/{{.Name}}"], cwd="/", env=_docker_env(pin), check=False,
                timeout=30)
    except (OSError, subprocess.TimeoutExpired):
        return None
    out = q.stdout.strip() if q.returncode == 0 else ""
    return out if out.strip("/") else None


def _keep_left(con, key: str, pending: dict, left: dict, downed: list[str] | None = None, changed: bool = False) -> None:
    """Store what is still left (per daemon) and raise DockerLeft while anything is (or always when the target
    `changed` during the cleanup): a container listed on another daemon is only confirmed gone by a listing of that
    daemon."""
    if left != pending:
        if left:
            meta_set(con, key, left)
        else:
            con.execute("DELETE FROM meta WHERE k=?", (key,))
        con.commit()  # the caller rolls back on the exception
    if left or changed:
        raise DockerLeft(_names(left), [] if changed else downed or [], changed)


def _exists(con, path: str, cid: str, *, pin: dict) -> bool:
    """False only when Docker answers that the container is gone (removed meanwhile); an unreachable daemon counts
    as still there."""
    q = _docker(con, path, ["ps", "-aq", "--no-trunc", "--filter", f"id={cid}"], pin=pin)
    return q is None or bool(q.stdout.strip())


def _project_networks(con, path: str, project: str, cids: list[str], *, pin: dict) -> list[str]:
    """IDs of the project's networks that these containers are attached to, matched by ID, never by name: a stopped
    container keeps the NetworkID of a network removed since, and the main checkout may have created a new network
    with the same name (another ID) that none of its containers joined yet."""
    if not cids:
        return []
    q = _docker(con, path, ["inspect", "--type", "container", "-f",
                            "{{range $k, $v := .NetworkSettings.Networks}}{{$v.NetworkID}}\t{{end}}", *cids], pin=pin)
    used = {n for n in (q.stdout.replace("\n", "\t").split("\t") if q else []) if n.strip()}
    ls = _docker(con, path, ["network", "ls", "--no-trunc", "--filter", f"label={COMPOSE_PROJECT}={project}",
                             "--format", "{{.ID}}"], pin=pin)
    return [nid for nid in (ls.stdout.split() if ls else []) if nid in used]


def _drop_networks(con, path: str, project: str, ids: list[str], *, pin: dict) -> None:
    """Remove these networks of the project once the project has no container left and no endpoint is attached."""
    if not ids:
        return
    left = _docker(con, path, ["ps", "-aq", "--filter", f"label={COMPOSE_PROJECT}={project}"], pin=pin)
    if left is None or left.stdout.strip():
        return  # a container of the project came up meanwhile and may use its networks
    for nid in ids:
        attached = _docker(con, path, ["network", "inspect", "-f", "{{len .Containers}}", nid], pin=pin)
        if attached and attached.stdout.strip() == "0":
            _docker(con, path, ["network", "rm", nid], pin=pin)


def _finish(con, path: str, runs: list, base: dict, note: str, label: str, methods: str, how: str, key: str, gid: str,
            skipped: bool = False):
    ids = [r["id"] for r in runs]
    if ids:
        con.execute(f"UPDATE runs SET removed_at=?, state=CASE WHEN state='active' THEN 'finished' ELSE state END, "
                    f"updated_at=? WHERE id IN ({','.join('?' * len(ids))})", (now(), now(), *ids))
    else:
        con.execute("DELETE FROM meta WHERE k=?", (f"dispatch_pending:{path}",))
    _upsert(con, path, status="removed", reason=note, removed_at=now(), **base)
    why = "건너뜀 티켓" if skipped else f"프로덕션 반영 확인 ({methods}; {how})"
    event(con, "cleanup", f"{key}: {why} → {label} {note}", gid)
    con.commit()


# ---------------------------------------------------------------- scan

def _upsert(con, path: str, **kw):
    cols = ["path", *kw]
    con.execute(f"INSERT INTO cleanups({','.join(cols)}) VALUES({','.join('?' * len(cols))}) "
                f"ON CONFLICT(path) DO UPDATE SET {','.join(f'{k}=excluded.{k}' for k in kw)}", (path, *kw.values()))


def _candidates(con):
    """Ticket worktrees (one entry per path) of not yet removed runs."""
    rows = con.execute("""SELECT r.*, t.key, t.stage, rp.path repo_path, rp.github FROM runs r
                          JOIN tickets t ON t.gid=r.ticket_gid LEFT JOIN repos rp ON rp.name=r.repo
                          WHERE r.removed_at IS NULL AND r.worktree_path IS NOT NULL ORDER BY r.id""").fetchall()
    by_path: dict[str, list] = {}
    for r in rows:
        by_path.setdefault(r["worktree_path"], []).append(r)
    return by_path


def _clean_skipped(con, path: str, runs: list, wt: dict, ps: dict, dry_run: bool, stats: dict, log, *, reservation=None) -> None:
    """Remove the worktree of a skipped ticket (no production check, see module doc)."""
    last = reservation if reservation is not None else runs[-1]
    branch = (wt.get("branch") or "").replace("refs/heads/", "") or last["branch"] or ""
    base = dict(ticket_gid=last["ticket_gid"], key=last["key"], repo=last["repo"], branch=branch, checked_at=now())
    stats["checked"] += 1
    prev = con.execute("SELECT status, reason FROM cleanups WHERE path=?", (path,)).fetchone()
    why = safety(con, path, last["repo_path"], last["github"], branch, None, wt, ps)
    if why:
        if not dry_run:
            _upsert(con, path, status="kept", reason=why, **base)
            if not prev or prev["status"] != "kept" or prev["reason"] != why:
                event(con, "cleanup", f"{last['key']}: 건너뜀 티켓, 워크트리 유지: {why}", last["ticket_gid"])
            con.commit()
        stats["kept"] += 1
        log(f"cleanup {last['key']}: skipped, kept ({why})")
        return
    if dry_run:
        log(f"cleanup {last['key']}: would remove {path} (skipped ticket)")
        stats["removed"] += 1
        return
    _upsert(con, path, status="removing", reason="worktree 삭제 중", **base)
    con.commit()
    ownership = {"checkout_id": reservation["checkout_id"]} if reservation is not None else {}
    note = remove(con, path, last["repo_path"], branch, force=True, **ownership)
    if note is None:
        log(f"cleanup {last['key']}: orca worktree rm still running, finishing next tick")
        return
    _finish(con, path, runs, base, note, wt.get("displayName") or os.path.basename(path), "", "", last["key"],
            last["ticket_gid"], skipped=True)
    stats["removed"] += 1
    log(f"cleanup {last['key']}: removed {path} (skipped ticket); {note}")


def _clean_pending_skipped(con, wts, repos, ps, dry_run, stats, log):
    """Failed starts have a dispatch reservation in place of a run."""
    reservations = con.execute("SELECT k,v FROM meta WHERE k GLOB 'dispatch_pending:*'").fetchall()
    for row in reservations:
        path = row["k"].removeprefix("dispatch_pending:")
        pending = json.loads(row["v"])
        wt = wts.get(path)
        if not dry_run:
            con.execute("BEGIN IMMEDIATE")
        try:
            gid = pending["ticket_gid"]
            t = con.execute("SELECT key FROM tickets WHERE gid=? AND skip=1", (gid,)).fetchone()
            if not t or con.execute("SELECT 1 FROM runs WHERE worktree_path=? AND removed_at IS NULL", (path,)).fetchone():
                continue
            checkout_id = pending.get("checkout_id")
            branch = pending["branch"]
            if (wt and wt["repo"] == pending.get("repo") and wt["branch"] == branch
                    and (repo_path := repos.get(wt["repo"])) and R.owns_checkout(path, branch, checkout_id)):
                last = dict(ticket_gid=gid, key=t["key"], repo=wt["repo"], repo_path=repo_path, github=None,
                            branch=branch, checkout_id=checkout_id)
                _clean_skipped(con, path, [], wt, ps, dry_run, stats, log, reservation=last)
            elif not wt and not dry_run and not os.path.lexists(path):
                # Once the checkout is gone, the reservation cannot establish ownership of a remaining branch.
                con.execute("DELETE FROM meta WHERE k=?", (row["k"],))
                con.commit()
        except Exception as e:  # noqa: BLE001
            if dry_run:
                raise
            con.rollback()
            _upsert(con, path, status="error", reason=str(e)[:300], checked_at=now())
            event(con, "error", f"cleanup {path}: {str(e)[:300]}", pending["ticket_gid"])
            con.commit()
        finally:
            if not dry_run and con.in_transaction:
                con.rollback()


def cleanup_scan(dry_run: bool = False, log=print) -> dict:
    con = db()
    cfg = track_config()
    ps = _ps_entries()
    deployed: dict[str, tuple[str | None, str]] = {}
    stats = {"checked": 0, "removed": 0, "kept": 0, "waiting": 0, "ambiguous": 0}
    with dispatch_lock(con):
        repos = dict(con.execute("SELECT name, path FROM repos"))
        wts = {w["path"]: w for w in R.worktrees(repos.items())}
        _clean_pending_skipped(con, wts, repos, ps, dry_run, stats, log)
    for path, runs in _candidates(con).items():
        last = runs[-1]
        wt = wts.get(os.path.realpath(path))
        if wt:
            wt = wt | {"handles": [r["terminal"] for r in runs if R.is_handle(r["terminal"])]}
        if not wt:
            prev = con.execute("SELECT * FROM cleanups WHERE path=?", (path,)).fetchone()
            if prev and prev["status"] == "removing" and last["repo_path"] and _gone(path, last["repo_path"]):
                note = "워크트리 삭제, " + _drop_branch(last["repo_path"], prev["branch"] or "")
                res = json.loads(prev["prs_json"] or "[]")
                _finish(con, path, runs, {k: prev[k] for k in ("ticket_gid", "key", "repo", "branch", "prs_json", "heads", "prod_sha", "prod_note", "checked_at")},
                        note, os.path.basename(path), ", ".join(f"#{r['number']} {r['live']}" for r in res), prev["prod_note"], last["key"], last["ticket_gid"],
                        skipped=last["stage"] == "skipped")
                stats["removed"] += 1
                log(f"cleanup {last['key']}: removal finished ({note})")
            continue  # gone (scan() handles active runs whose worktree vanished)
        if last["stage"] == "skipped" and last["repo_path"]:
            try:
                _clean_skipped(con, path, runs, wt, ps, dry_run, stats, log)
            except Exception as e:  # noqa: BLE001
                con.rollback()
                _upsert(con, path, status="error", reason=str(e)[:300], key=last["key"], repo=last["repo"], checked_at=now())
                event(con, "error", f"cleanup {last['key']}: {str(e)[:300]}", last["ticket_gid"])
                con.commit()
            continue
        if last["repo"] not in cfg or not last["repo_path"] or not last["github"]:
            continue
        ids = [r["id"] for r in runs]
        prs = con.execute(f"SELECT * FROM prs WHERE run_id IN ({','.join('?' * len(ids))})", ids).fetchall()
        if not prs or any(p["state"] == "OPEN" for p in prs):
            continue
        merged = [p for p in prs if p["state"] == "MERGED"]
        if not merged:
            continue  # closed without merge: nothing reaches production, keep it for the owner
        stats["checked"] += 1
        branch = (wt.get("branch") or "").replace("refs/heads/", "") or last["branch"] or ""
        try:
            if last["repo"] not in deployed:
                deployed[last["repo"]] = deployed_sha(last["github"], cfg[last["repo"]])
            prod, how = deployed[last["repo"]]
            if not prod:
                continue
            prev = con.execute("SELECT * FROM cleanups WHERE path=?", (path,)).fetchone()
            heads = sorted(p["head_sha"] or "" for p in merged)
            if prev and prev["prod_sha"] == prod and prev["status"] in ("waiting", "ambiguous") and prev["heads"] == ",".join(heads) \
                    and not (prev["agent_sha"] == prod and prev["agent_verdict"] == "live"):
                stats[prev["status"]] += 1
                continue  # same production and same PRs as last time: nothing new to compare
            if prev and prev["status"] == "kept" and prev["prod_sha"] == prod and prev["heads"] == ",".join(heads):
                results = json.loads(prev["prs_json"])  # already found live; only the safety checks can change
            else:
                fetched: set = set()
                results = [check_pr(con, last["repo_path"], last["github"], p, last["key"], prod, fetched) for p in merged]
            agent_ok = prev and prev["agent_sha"] == prod and prev["agent_verdict"] == "live" and prev["heads"] == ",".join(heads)
            if agent_ok:
                for r in results:
                    r["live"] = r["live"] or "agent"
            pending = [r for r in results if not r["live"]]
            base = dict(ticket_gid=last["ticket_gid"], key=last["key"], repo=last["repo"], branch=branch,
                        prs_json=json.dumps(results, ensure_ascii=False), heads=",".join(heads), prod_sha=prod,
                        prod_note=how, checked_at=now())
            if pending:
                status = "ambiguous" if any(r["signals"] for r in pending) and not (prev and prev["agent_sha"] == prod) else "waiting"
                _upsert(con, path, status=status, reason=", ".join(f"PR #{r['number']} 프로덕션 미반영" for r in pending), **base)
                stats[status] += 1
                con.commit()
                continue
            keep = [r["head_sha"] for r in results] + [prod]
            why = safety(con, path, last["repo_path"], last["github"], branch, keep, wt, ps)
            methods = ", ".join(f"#{r['number']} {r['live']}" for r in results)
            if why:
                _upsert(con, path, status="kept", reason=why, **base)
                if not prev or prev["status"] != "kept" or prev["reason"] != why:
                    event(con, "cleanup", f"{last['key']}: 프로덕션 반영 확인 ({methods}; {how}), 워크트리 유지: {why}", last["ticket_gid"])
                stats["kept"] += 1
                con.commit()
                log(f"cleanup {last['key']}: live, kept ({why})")
                continue
            if dry_run:
                log(f"cleanup {last['key']}: would remove {path} ({methods}; {how})")
                stats["removed"] += 1
                continue
            _upsert(con, path, status="removing", reason="worktree 삭제 중", **base)
            con.commit()
            note = remove(con, path, last["repo_path"], branch)
            if note is None:
                log(f"cleanup {last['key']}: orca worktree rm still running, finishing next tick")
                continue
            _finish(con, path, runs, base, note, wt.get("displayName") or os.path.basename(path), methods, how, last["key"], last["ticket_gid"])
            stats["removed"] += 1
            log(f"cleanup {last['key']}: removed {path} ({methods}; {how}); {note}")
        except Exception as e:  # noqa: BLE001
            con.rollback()
            _upsert(con, path, status="error", reason=str(e)[:300], key=last["key"], repo=last["repo"], checked_at=now())
            event(con, "error", f"cleanup {last['key']}: {str(e)[:300]}", last["ticket_gid"])
            con.commit()
    log("cleanup: " + ", ".join(f"{k} {v}" for k, v in stats.items()))
    if not dry_run:
        docker_prune(con, log)
    return stats


DOCKER_PRUNE = [  # 2026-10-22: agent test builds filled the disk (~20G build cache/day)
    ["builder", "prune", "-a", "-f", "--filter", "until=24h"],
    ["image", "prune", "-a", "-f", "--filter", "until=24h"],  # only images no container (running or stopped) uses
]


def docker_prune(con, log=print):
    """Drop Docker build cache and unused images older than a day. Containers and volumes are never touched."""
    if not shutil.which("docker"):  # no Docker here (e.g. inside tp's own container, TP-164)
        return
    if run(["docker", "info", "--format", "{{.ServerVersion}}"], check=False, timeout=30).returncode != 0:
        return  # Docker Desktop not running
    freed = []
    for args in DOCKER_PRUNE:
        p = run(["docker", *args], check=False, timeout=600)
        m = re.search(r"Total(?: reclaimed space)?:\s*(\S+)", p.stdout)
        if p.returncode != 0:
            event(con, "error", f"docker {args[0]} prune: {(p.stderr or p.stdout).strip()[-300:]}")
        elif m and m.group(1) not in ("0B", "0"):
            freed.append(f"{args[0]} {m.group(1)}")
    if freed:
        event(con, "cleanup", "Docker 정리: " + ", ".join(freed))
        log("cleanup docker: " + ", ".join(freed))
    con.commit()


def cleanup_queue() -> list[dict]:
    """Worktrees the agent should judge: PRs not mechanically found in production, but with signs that they may be."""
    con = db()
    repos = project_map()["repos"]
    out = []
    for c in con.execute("""SELECT c.*, rp.path repo_path, rp.github FROM cleanups c LEFT JOIN repos rp ON rp.name=c.repo
                            WHERE c.status='ambiguous' AND (c.agent_sha IS NULL OR c.agent_sha != c.prod_sha)"""):
        cfg = track_config().get(c["repo"], {})
        out.append({"path": c["path"], "key": c["key"], "repo": c["repo"], "github": c["github"], "repo_path": c["repo_path"],
                    "repo_instructions": (repos.get(c["repo"]) or {}).get("agent_instructions"),
                    "branch": c["branch"], "prod_branch": cfg.get("prod_branch"), "prod_sha": c["prod_sha"],
                    "prod_note": c["prod_note"], "prs": [p for p in json.loads(c["prs_json"] or "[]") if not p.get("live")]})
    return out


def save_verdict(path: str, prod_sha: str, verdict: str, note: str):
    con = db()
    c = con.execute("SELECT * FROM cleanups WHERE path=?", (path,)).fetchone()
    if not c:
        raise SystemExit(f"no cleanup row for {path}")
    if c["prod_sha"] != prod_sha:
        raise SystemExit(f"production moved on ({c['prod_sha'][:7]} != {prod_sha[:7]}); run the queue again")
    con.execute("UPDATE cleanups SET agent_verdict=?, agent_note=?, agent_sha=?, status=? WHERE path=?",
                (verdict, note, prod_sha, "ambiguous" if verdict == "live" else "waiting", path))
    event(con, "cleanup", f"{c['key']}: 에이전트 코드 비교 → {'프로덕션 반영' if verdict == 'live' else '미반영'} ({note})", c["ticket_gid"])
    con.commit()
    print(f"{c['key']}: {verdict}")
    if verdict == "live":
        cleanup_scan()  # removes it now if the safety checks pass
