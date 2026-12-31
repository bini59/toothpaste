"""Local runner: ticket worktrees via `git worktree`, agents as detached headless processes.

An agent is `codex exec`, `claude -p`, or `agy` (settings.agent) started by a small /bin/sh wrapper in its own session, so it
outlives the tick that launched it. Its handle "<pid> <log path>" is stored in runs.terminal (and in meta.automations
for the automations' AI steps). The wrapper writes "<log>.exit" with the exit code, so a finished agent is visible even
after its process is gone; "<log>.json" keeps the agent name and session id for `tp attach` (resume by hand).

The agent signals completion itself with `tp ws-set` (pipeline.ws_set); an agent that exits without it is handled by
pr_tracking.agent_exits. A repo's settings `setup` script (install deps, copy .env) runs
first, in the same wrapper and log, with TP_ROOT_PATH (main checkout) and TP_WORKTREE_PATH set.
"""
from __future__ import annotations

import json
import os
import re
import shlex
import shutil
import signal
import subprocess
import sys
import threading
import uuid
from collections import OrderedDict
from datetime import datetime, timezone
from pathlib import Path
from subprocess import TimeoutExpired
from typing import Any

from . import accounts, agents, antigravity, chat_usage, wake
from . import runtime
from .agent_env import AUTOMATION_ROLES, agent_path, node_bin, resolve_with_sources  # noqa: F401
from .agents import claude as claude_agent
from .agents import stream as agent_stream
from .asana_write import rules as asana_rules
from .config_runtime import feature_base, project_map, settings
from .effects import active_clock, active_effects
from .integrations.github import gh_env, raw_gh_env
from .proc import _raw_run, run
from .runtime import DATA, ROOT

LOGS = DATA / "agents"
# Full access like the owner's interactive sessions: agents push branches, open PRs and call bin/tp (writes data/tp.db).
# Hook trust: headless codex runs have nobody to answer an interactive "Hooks need review" prompt.
CODEX = ["codex", "exec", "--dangerously-bypass-approvals-and-sandbox", "--dangerously-bypass-hook-trust"]
CLAUDE = ["claude", "-p", "--dangerously-skip-permissions"]
HANDLE = re.compile(r"^(\d+) (/.+\.log)$")
SESSION = re.compile(r"session id: ([0-9a-f-]{36})\s*", re.I)
CODEX_MODEL = re.compile(r"model:\s*(\S+)\s*", re.I)
CODEX_EFFORT = re.compile(r"reasoning effort:\s*(\S+)\s*", re.I)
CODEX_HEADER = re.compile(r"OpenAI Codex v\S+")
# folders never searched for .env files to copy into a new worktree
ENV_SKIP_DIRS = {"node_modules", ".git", "dist", "build", ".next", ".turbo", ".venv", "venv", "vendor", "coverage", ".cache"}
ENV_MAX_DEPTH = 3


def repo_extra(repo: str | None) -> dict:
    """A repo's settings entry (repo.<name>): setup, worktree_base, checks, ..."""
    return ((project_map().get("repos") or {}).get(repo or "") or {})


def worktree_base(repo: str) -> str | None:
    """Branch new ticket worktrees start from: the feature base (PRs target it), else the repo's worktree_base
    setting (e.g. staging or dev), else origin's default branch."""
    return feature_base(repo) or (repo_extra(repo).get("worktree_base") or "").removeprefix("origin/") or None


# role of each automation's AI step (automation.AUTOMATIONS ids) for the agents.<role> setting (TP-168)


def install_cmd(path: str) -> str | None:
    """Dependency install for a new worktree: by lockfile, pnpm before yarn before npm (2026-10-29); a bare
    package.json uses the first of those that is installed. None without a package.json."""
    p = Path(path)
    if not (p / "package.json").is_file():
        return None
    for lock, tool in (("pnpm-lock.yaml", "pnpm"), ("yarn.lock", "yarn"), ("package-lock.json", "npm")):
        if (p / lock).is_file():
            return f"{tool} install"
    for tool in ("pnpm", "yarn", "npm"):
        if shutil.which(tool, path=agent_path()):
            return f"{tool} install"
    return None


def copy_env(src: str, dst: str) -> list[str]:
    """Copy every .env / .env.* of the main checkout into the worktree at the same relative path (up to
    ENV_MAX_DEPTH folders deep, build/dependency folders skipped). Files the worktree already has stay."""
    copied = []
    src_p = Path(src)
    for root, dirs, files in os.walk(src):
        rel = Path(root).relative_to(src_p)
        dirs[:] = [d for d in dirs if d not in ENV_SKIP_DIRS and len(rel.parts) < ENV_MAX_DEPTH]
        for f in files:
            if f != ".env" and not f.startswith(".env."):
                continue
            target = Path(dst) / rel / f
            if target.exists():
                continue
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(Path(root) / f, target)
            copied.append(str(rel / f))
    return sorted(copied)


def root() -> Path:
    """Where new ticket worktrees go: <root>/<repo>/<ticket slug>. Not under a dot dir (dev servers that serve
    static files refuse paths with dot segments)."""
    return Path(os.path.realpath(os.path.expanduser(settings().get("worktree_root") or "~/tp-work/worktrees")))


def _git(cwd, *args, check=True, timeout=300):
    return run(["git", "-C", str(cwd), *args], check=check, timeout=timeout)


def _git_raw(cwd, *args, check=True, timeout=300):
    return _raw_run(["git", "-C", str(cwd), *args], check=check, timeout=timeout, use_raw_env=True)


def _raw_worktrees(repos, *, raw_git=False) -> list[dict]:
    """Linked worktrees (main checkouts excluded) of the given repos [(name, path)]."""
    git_fn = _git_raw if raw_git else _git
    out = []
    for name, path in repos:
        if not path or not os.path.isdir(path):
            continue
        p = git_fn(path, "worktree", "list", "--porcelain", check=False)
        if p.returncode:
            continue
        for i, block in enumerate(p.stdout.strip().split("\n\n")):
            f = dict((ln.split(" ", 1) + [""])[:2] for ln in block.splitlines())
            if i and "worktree" in f:  # the first entry is the main checkout
                wt = os.path.realpath(f["worktree"])
                out.append({"id": wt, "path": wt, "repo": name, "displayName": Path(wt).name,
                            "branch": f.get("branch", "").replace("refs/heads/", "")})
    return out


def worktrees(repos) -> list[dict]:
    if (eff := active_effects()) is not None:
        return eff.agent.worktrees(list(repos))
    return _raw_worktrees(repos)


def _checkout_marker(path: str, *, raw_git: bool = False) -> Path:
    if not (Path(path) / ".git").is_file():
        raise OSError(f"Not a linked worktree: {path}")
    git_fn = _git_raw if raw_git else _git
    git_dir = git_fn(path, "rev-parse", "--absolute-git-dir", timeout=10).stdout.rstrip("\n")
    return Path(git_dir) / "ticket-pilot-checkout-id"


def _raw_mark_checkout(path: str, *, raw_git: bool = False) -> str:
    """Record a new checkout's identity in Git's per-worktree directory, which Git removes with the registration."""
    checkout_id = uuid.uuid4().hex
    with _checkout_marker(path, raw_git=raw_git).open("x", encoding="ascii") as f:
        f.write(checkout_id)
    return checkout_id


def mark_checkout(path: str) -> str:
    if (eff := active_effects()) is not None:
        return eff.agent.mark_checkout(path)
    return _raw_mark_checkout(path)


def _raw_owns_checkout(path: str, branch: str, checkout_id: str | None, *, raw_git: bool = False) -> bool:
    if not checkout_id:
        return False
    try:
        marker = _checkout_marker(path, raw_git=raw_git)
        head = marker.with_name("HEAD").read_bytes().rstrip(b"\n")
        return head == os.fsencode(f"ref: refs/heads/{branch}") and marker.read_text(encoding="ascii") == checkout_id
    except (OSError, RuntimeError, TimeoutExpired, UnicodeError):
        return False


def owns_checkout(path: str, branch: str, checkout_id: str | None) -> bool:
    if (eff := active_effects()) is not None:
        return eff.agent.owns_checkout(path, branch, checkout_id)
    return _raw_owns_checkout(path, branch, checkout_id)


def branch_prefix() -> str:
    return settings().get("branch_prefix", "tp/")


def _raw_local_branches(repo_path: str, *, raw_git: bool = False) -> list[str]:
    git_fn = _git_raw if raw_git else _git
    return git_fn(repo_path, "for-each-ref", "--format=%(refname:lstrip=2)", "refs/heads/").stdout.splitlines()


def local_branches(repo_path: str) -> list[str]:
    if (eff := active_effects()) is not None:
        return eff.agent.local_branches(repo_path)
    return _raw_local_branches(repo_path)


def _raw_create(repo: str, repo_path: str, name: str, base: str | None, *, before_add=None, raw_git: bool = False) -> dict:
    """New branch <branch_prefix><name> from origin/<base> (or origin's default branch) in <root>/<repo>/<name>."""
    git_fn = _git_raw if raw_git else _git
    path = root() / repo / name
    if path.exists():
        raise RuntimeError(f"{path} already exists")
    path.parent.mkdir(parents=True, exist_ok=True)
    git_fn(repo_path, "fetch", "-q", "origin")
    start = f"origin/{base}" if base else (
        git_fn(repo_path, "symbolic-ref", "-q", "--short", "refs/remotes/origin/HEAD", check=False).stdout.strip() or "HEAD")
    branch = f"{branch_prefix()}{name}"
    if before_add:
        before_add()
    # --no-track: the agent pushes its own upstream (`git push -u`); tracking origin/<base> would make a bare
    # `git push` target the base branch
    git_fn(repo_path, "worktree", "add", "-q", "--no-track", "-b", branch, str(path), start)
    return {"id": str(path), "path": str(path), "repo": repo, "displayName": name, "branch": branch}


def create(repo: str, repo_path: str, name: str, base: str | None, *, before_add=None) -> dict:
    if (eff := active_effects()) is not None:
        return eff.agent.create_worktree(repo, repo_path, name, base, before_add=before_add)
    return _raw_create(repo, repo_path, name, base, before_add=before_add)


def _raw_checkout(repo: str, repo_path: str, name: str, branch: str, *, raw_git: bool = False) -> dict:
    """Worktree <root>/<repo>/<name> on an existing remote branch (a milestone branch, milestone.py): local branch
    <branch> at origin/<branch>, tracking it, so the conflict / rework agent pushes the milestone PR's head."""
    git_fn = _git_raw if raw_git else _git
    path = root() / repo / name
    if path.exists():
        raise RuntimeError(f"{path} already exists")
    path.parent.mkdir(parents=True, exist_ok=True)
    git_fn(repo_path, "fetch", "-q", "origin", f"+refs/heads/{branch}:refs/remotes/origin/{branch}")
    git_fn(repo_path, "worktree", "add", "-q", "--track", "-B", branch, str(path), f"origin/{branch}")
    return {"id": str(path), "path": str(path), "repo": repo, "displayName": name, "branch": branch}


def checkout(repo: str, repo_path: str, name: str, branch: str) -> dict:
    if (eff := active_effects()) is not None:
        return eff.agent.checkout_worktree(repo, repo_path, name, branch)
    return _raw_checkout(repo, repo_path, name, branch)


def resolve(conf: dict[str, Any] | None, role: str = "work") -> dict[str, Any]:
    """Resolve agent settings for a repo/role using runner.settings so test patches on runner.settings apply."""
    return resolve_with_sources(conf, role, settings())[0]


def describe(conf: dict | None, role: str = "work") -> str:
    """e.g. "claude opus/high ultracode", "codex" (for events and logs)."""
    a = resolve(conf, role)
    extra = "/".join(x for x in (a["model"], a["effort"]) if x)
    return " ".join(x for x in (a["tool"], extra, "ultracode" if a["ultracode"] else "") if x)


def command(a: dict, log: Path) -> list[str]:
    """The agent command line for resolved settings a (resolve()). Claude's session id is a["session"];
    a["resume"] = a session to continue (chat.py) instead of a new one. a["add_dirs"] = more folders the agent
    works in (a project's other repos, chat.py): claude --add-dir; codex exec --add-dir, but `codex exec resume`
    has no such flag (0.166), so a resumed codex turn relies on the paths from the first prompt (its sandbox is off)."""
    dirs = a.get("add_dirs") or ()
    if a["tool"] == "agy":
        cmd = ["agy", "--input-format", "stream-json", "--output-format", "stream-json",
               "--dangerously-skip-permissions", "--disable-slash-commands"]
        if a.get("resume"):
            cmd += ["--conversation", a["resume"]]
        if a["model"]:
            cmd += ["--model", a["model"]]
        if a["effort"]:
            cmd += ["--effort", a["effort"]]
        for directory in dirs:
            cmd += ["--add-dir", directory]
        return cmd
    if a["tool"] == "claude":
        cmd = [*CLAUDE, "--resume" if a.get("resume") else "--session-id", a["session"]]
        if a.get("fork_session") and a.get("resume") and not a.get("compact"):
            cmd += ["--fork-session"]
        if a.get("compact"):
            # Claude's PostCompact hook supplies the actual summary. Stdout may contain status text.
            save = ("import json, pathlib, sys; "
                    "pathlib.Path(sys.argv[1]).write_text(json.load(sys.stdin)['compact_summary'], encoding='utf-8')")
            hook = {"type": "command", "command": shlex.join([sys.executable, "-c", save, f"{log}.summary"])}
            config = {"hooks": {"PostCompact": [{"matcher": "manual", "hooks": [hook]}]}}
            if a["ultracode"]:
                config["ultracode"] = True
            cmd = ["claude", "-p", "--resume", a["session"], "--no-session-persistence",
                   "--output-format", "json", "--setting-sources", "", "--strict-mcp-config", "--no-chrome",
                   "--settings", json.dumps(config)]
        cmd += [f"--add-dir={d}" for d in dirs]
        if a["model"]:
            cmd += ["--model", a["model"]]
        if a["effort"]:
            cmd += ["--effort", a["effort"]]
        if a["ultracode"] and not a.get("compact"):
            # the toggle, not --effort ultracode (that would pin the effort to xhigh)
            cmd += ["--settings", json.dumps({"ultracode": True})]
        if a.get("stream_events") and not a.get("compact"):
            cmd += ["--output-format", "stream-json", "--verbose", "--include-partial-messages"]
        return cmd
    cmd = [*CODEX[:2], "resume", *CODEX[2:]] if a.get("resume") else list(CODEX)
    if a.get("stream_events"):
        cmd += ["--json"]
    if a["model"]:
        cmd += ["-m", a["model"]]
    if a["effort"]:
        cmd += ["-c", f'model_reasoning_effort="{a["effort"]}"']
    # --image=<path> per file: the spaced form takes several values and would swallow the "-" prompt argument
    cmd += [f"--image={i}" for i in a.get("images") or ()]
    if not a.get("resume"):
        cmd += [f"--add-dir={d}" for d in dirs]
    return [*cmd, "-o", f"{log}.last", *([a["resume"]] if a.get("resume") else []), "-"]


def _raw_launch(cwd: str, prompt: str, tag: str, setup: str | None = None, repo_path: str | None = None,
                agent: dict | None = None, resume: str | None = None, split_stderr: bool = False,
                images: list[str] | None = None, add_dirs: list[str] | None = None, role: str = "work",
                compact: bool = False, chat_turn: tuple[str, int] | None = None, capture_final: bool = False,
                repo: str | None = None, wake_targets: tuple[str, ...] | list[str] = (),
                stream_events: bool = False, fork_session: bool = False,
                gardener_run_id: int | None = None, gardener_force: bool = False,
                *, use_raw_env: bool = False) -> str:
    """Start the agent (agent = a repo's agent settings, see resolve()) in cwd with the prompt on stdin, detached;
    returns the handle "<pid> <log>". setup (a repo's worktree setup script) runs first in the same wrapper; its
    failure is logged, the agent still runs. resume = a session id of the same tool to continue. split_stderr
    writes stderr (codex progress, CLI warnings) to <log>.err so the log holds only the answer (chat.py).
    images = image files codex gets with --image (claude reads them itself from the paths in the prompt).
    role = whose agent card applies when the repo sets none (resolve()). compact = Claude /compact of the
    resumed history, with a PostCompact hook and session persistence disabled. capture_final keeps a ticket's Claude
    stdout separately from setup output and stderr, matching the final-answer files of Codex and Antigravity.
    repo selects the additional prompt guidance for a ticket or a chat's current checkout."""
    a = resolve(agent, role)
    a["resume"] = resume
    a["images"] = images
    a["add_dirs"] = add_dirs
    a["compact"] = compact
    a["stream_events"] = bool(stream_events) and not compact
    a["fork_session"] = bool(fork_session) and bool(resume) and a["tool"] == "claude" and not compact
    LOGS.mkdir(parents=True, exist_ok=True)
    clk = active_clock()
    log = LOGS / f"{re.sub(r'[^A-Za-z0-9._-]+', '-', tag)}-{clk.now():%Y%m%d-%H%M%S-%f}.log"
    prompt_file = log.with_suffix(".prompt.md")
    # briefs call ticket-pilot's CLI from inside the target repo's worktree; {{ASANA}} = the agent's Asana rules
    st = settings()
    prompt = (prompt.replace("{{ASANA}}", asana_rules()).replace("{{TP}}", str(ROOT / "bin" / "tp"))
              .replace("{{OWNER}}", st.get("owner_name", "the user")))
    if not compact and not prompt.startswith("# Additional ticket-pilot instructions\n"):  # Claude needs the /compact command at the start of stdin.
        scopes = {"Global": st.get("agent_instructions")}
        if repo:
            scopes["Repository"] = repo_extra(repo).get("agent_instructions")
        extras = [f"## {label}\n{body}" for label, body in scopes.items() if isinstance(body, str) and body.strip()]
        if extras or (chat_turn and resume):
            current = "\n\n".join(extras) or "The current additional instructions are empty."
            prompt = ("# Additional ticket-pilot instructions\n"
                      "Use this message's additional instructions for the current task within its operating rules.\n\n"
                      f"{current}\n\n# Current task\n{prompt}")
    prompt_file.write_text(prompt, encoding="utf-8")
    if a["tool"] == "claude":
        a["session"] = resume or str(uuid.uuid4())
    cmd = command(a, log)
    transcript_home = os.environ.get({"claude": "CLAUDE_CONFIG_DIR", "codex": "CODEX_HOME"}.get(a["tool"], ""))
    started_ts = clk.time()
    meta_session = None if a["fork_session"] else (a.get("session") or resume)
    meta = {"agent": a["tool"], "model": a["model"], "effort": a["effort"], "ultracode": a["ultracode"],
            "session": meta_session, "cmd": cmd, "cwd": cwd, "started": started_ts,
            "transcript_home": transcript_home, "stream_events": a["stream_events"]}
    if a["fork_session"]:
        meta["fork_session"] = True
        meta["parent_session"] = resume
    Path(f"{log}.json").write_text(json.dumps(meta))
    if compact:
        cmd = [sys.executable, chat_usage.__file__, str(log), *cmd]
    elif a["tool"] == "agy":
        cmd = [sys.executable, "-I", antigravity.__file__, str(log), *cmd]
    write_exit = 'printf "%s\\n" "$code" > "$TP_EXIT.tmp" && mv -f "$TP_EXIT.tmp" "$TP_EXIT"'
    invoke = f'"$@" < "$TP_PROMPT"; code=$?; {write_exit}'
    final_env = {}
    if capture_final and a["tool"] == "claude" and not compact and not a["stream_events"]:
        invoke = f'"$@" < "$TP_PROMPT" > "$TP_FINAL_ANSWER"; code=$?; cat "$TP_FINAL_ANSWER"; {write_exit}'
        final_env["TP_FINAL_ANSWER"] = f"{log}.last"
    gardener_preamble = 'export TP_GARDENER_HANDLE="$$ $TP_GARDENER_LOG"; ' if tag == "auto-gardener" else ""
    script = WAKE_PREAMBLE + gardener_preamble + SETUP_WRAPPER + invoke + WAKE_POST
    # TP_AGENT marks the agent's processes for `tp asana` (asana_write.py); the PAT stays with tp (keychain).
    # gh_env: gh and https git push use tp's GitHub token (TP-112); without one they fail instead of using the owner's login
    parent_env = {k: v for k, v in os.environ.items()
                  if k not in ("ASANA_PAT", "TP_CHAT_ID", "TP_CHAT_TURN_ID", "TP_REVIEW_LOG",
                               "TP_GARDENER_LOG", "TP_GARDENER_HANDLE", "TP_GARDENER_STARTED_AT",
                               "TP_GARDENER_RUN_ID", "TP_GARDENER_FORCE", "TP_STREAM_EVENTS",
                               "TP_WAKE_TARGETS", "TP_WAKE_DB", "TP_WAKE_PYTHON", "TP_WAKE_ROOT")}
    wake_env = {}
    if wake_targets:
        wake_env = {
            "TP_WAKE_TARGETS": " ".join(wake.normalize_targets(wake_targets)),
            "TP_WAKE_DB": str(Path(parent_env.get("TP_DB") or runtime.DB_PATH).resolve()),
            "TP_WAKE_PYTHON": sys.executable,
            "TP_WAKE_ROOT": str(ROOT),
        }
    env_fn = raw_gh_env if use_raw_env else gh_env
    env = env_fn({**parent_env, **final_env, **wake_env, "TP_PROMPT": str(prompt_file),
                  "TP_EXIT": f"{log}.exit", "TP_SETUP": setup or "", "TP_MARK": uuid.uuid4().hex,
                  "TP_BIN": str(ROOT / "bin" / "tp"),
                  "PATH": agent_path(), "TP_AGENT": tag}, required=False)
    env.update(accounts.agent_env(a["tool"]))  # tp's Claude token / API key, only without the CLI's own login (TP-179)
    if chat_turn:
        ident, turn = chat_turn
        env.update(TP_CHAT_ID=ident, TP_CHAT_TURN_ID=str(turn))
        if env.get("TP_DB"):  # the agent invokes tp from the project's checkout
            env["TP_DB"] = str(Path(env["TP_DB"]).resolve())
    if tag == "auto-review":
        env["TP_REVIEW_LOG"] = str(log)
    if tag == "auto-gardener":
        env["TP_GARDENER_LOG"] = str(log)
        env["TP_GARDENER_STARTED_AT"] = datetime.fromtimestamp(started_ts, timezone.utc).isoformat(timespec="seconds")
        if gardener_run_id is not None and not isinstance(gardener_run_id, bool) and gardener_run_id > 0:
            env["TP_GARDENER_RUN_ID"] = str(gardener_run_id)
        if gardener_force:
            env["TP_GARDENER_FORCE"] = "1"
    if a["stream_events"]:
        env["TP_STREAM_EVENTS"] = "1"
    if repo_path:
        env["TP_ROOT_PATH"] = repo_path
        env["TP_WORKTREE_PATH"] = cwd
    with open(log, "w") as out, open(f"{log}.err" if split_stderr else os.devnull, "w") as err:
        p = subprocess.Popen(["/bin/sh", "-c", script, "sh", *cmd], cwd=cwd, stdout=out,
                             stderr=err if split_stderr else subprocess.STDOUT,
                             stdin=subprocess.DEVNULL, start_new_session=True, env=env)
    return f"{p.pid} {log}"


def launch(cwd: str, prompt: str, tag: str, setup: str | None = None, repo_path: str | None = None,
           agent: dict[str, Any] | None = None, resume: str | None = None, split_stderr: bool = False,
           images: list[str] | None = None, add_dirs: list[str] | None = None, role: str = "work",
           compact: bool = False, chat_turn: tuple[str, int] | None = None, capture_final: bool = False,
           repo: str | None = None, wake_targets: tuple[str, ...] | list[str] = (),
           stream_events: bool = False, fork_session: bool = False,
           gardener_run_id: int | None = None, gardener_force: bool = False) -> str:
    if (eff := active_effects()) is not None:
        return eff.agent.launch(
            cwd, prompt, tag, setup=setup, repo_path=repo_path, agent=agent, resume=resume,
            split_stderr=split_stderr, images=images, add_dirs=add_dirs, role=role, compact=compact,
            chat_turn=chat_turn, capture_final=capture_final, repo=repo, wake_targets=wake_targets,
            stream_events=stream_events, fork_session=fork_session,
            gardener_run_id=gardener_run_id, gardener_force=gardener_force,
        )
    return _raw_launch(
        cwd, prompt, tag, setup=setup, repo_path=repo_path, agent=agent, resume=resume,
        split_stderr=split_stderr, images=images, add_dirs=add_dirs, role=role, compact=compact,
        chat_turn=chat_turn, capture_final=capture_final, repo=repo, wake_targets=wake_targets,
        stream_events=stream_events, fork_session=fork_session,
        gardener_run_id=gardener_run_id, gardener_force=gardener_force,
    )


def is_handle(handle: str | None) -> bool:
    """A handle from launch()."""
    return bool(HANDLE.match(handle or ""))


def _parts(handle):
    m = HANDLE.match(handle or "")
    return (int(m.group(1)), Path(m.group(2))) if m else (None, None)


def log_path(handle: str | None) -> Path | None:
    return _parts(handle)[1]


def _alive(pid: int) -> bool:
    """True while the process exists. Reaps it first when it is our own finished child (a zombie still answers
    kill 0): the process that launched an agent may check it again (relaunch, stop)."""
    try:
        if os.waitpid(pid, os.WNOHANG)[0] == pid:
            return False
    except ChildProcessError:
        pass
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def _read_exit_code(ex: Path) -> int | None:
    try:
        raw = ex.read_text().strip()
    except FileNotFoundError:
        return None
    if not raw:
        return -1
    try:
        return int(raw)
    except ValueError:
        return -1


def _raw_agent_state(handle: str | None) -> tuple[bool, int | None]:
    """(running, exit code). Exit code None = killed before the wrapper could record it, or not a runner handle."""
    pid, log = _parts(handle)
    if not pid:
        return False, None
    ex = Path(f"{log}.exit")
    if (code := _read_exit_code(ex)) is not None:
        return False, code
    if _alive(pid):
        return True, None
    return False, _read_exit_code(ex)


def agent_state(handle: str | None) -> tuple[bool, int | None]:
    if (eff := active_effects()) is not None:
        return eff.agent.agent_state(handle)
    return _raw_agent_state(handle)


def running(handle: str | None) -> bool:
    return agent_state(handle)[0]


def _raw_started_at(handle: str | None) -> float | None:
    _, log = _parts(handle)
    try:
        return json.loads(Path(f"{log}.json").read_text()).get("started")
    except (OSError, ValueError, TypeError):
        return None


def started_at(handle: str | None) -> float | None:
    if (eff := active_effects()) is not None:
        return eff.agent.started_at(handle)
    return _raw_started_at(handle)


def _exit_time(log: Path) -> float | None:
    try:
        return Path(f"{log}.exit").stat().st_mtime
    except OSError:
        return None


def _raw_window(handle: str | None) -> tuple[float | None, float | None]:
    """(start, end) of an agent as unix times; end None while it runs (the exit file's mtime once it ended)."""
    _, log = _parts(handle)
    return (_raw_started_at(handle), _exit_time(log)) if log else (None, None)


def window(handle: str | None) -> tuple[float | None, float | None]:
    if (eff := active_effects()) is not None:
        return eff.agent.window(handle)
    return _raw_window(handle)


def _raw_stop(handle: str | None, wait_s: float = 5) -> bool:
    """SIGTERM the agent's whole process group (wrapper, agent, its children), SIGKILL after wait_s."""
    pid, _ = _parts(handle)
    if not pid or not _raw_agent_state(handle)[0]:
        return False
    for sig in (signal.SIGTERM, signal.SIGKILL):
        try:
            os.killpg(pid, sig)
        except (ProcessLookupError, PermissionError):
            return True
        for _ in range(int(wait_s * 10)):
            if not _alive(pid):
                return True
            active_clock().sleep(0.1)
    return True


def stop(handle: str | None, wait_s: float = 5) -> bool:
    if (eff := active_effects()) is not None:
        return eff.agent.stop(handle, wait_s=wait_s)
    return _raw_stop(handle, wait_s=wait_s)


def session(handle: str | None) -> tuple[str | None, str | None]:
    """(agent, session id) of a launched agent, for resuming it by hand."""
    _, log = _parts(handle)
    try:
        meta = json.loads(Path(f"{log}.json").read_text())
    except (OSError, ValueError, TypeError):
        return None, None
    return log_session(log, meta)


def log_session(log: Path, meta: dict) -> tuple[str | None, str | None]:
    sid = meta.get("session")
    if meta.get("agent") == "agy":
        try:
            sid = Path(f"{log}.conversation").read_text().strip()
        except OSError:
            pass
        return "agy", sid if isinstance(sid, str) and antigravity.CONVERSATION.fullmatch(sid) else None
    if not sid and log and meta.get("agent") == "claude" and meta.get("fork_session"):
        sid = claude_agent.stream_session_id(log, exclude=meta.get("parent_session"))
    if not sid and log and meta.get("agent") == "codex":
        sid = codex_header_session(log)
        if not sid and meta.get("stream_events"):
            sid = codex_json_session(log)
    return meta.get("agent"), sid


# Runs a repo's worktree setup before the agent in the same log. Both markers carry TP_MARK, a random token per
# launch that setup never sees (unset before it runs), so setup output cannot end setup early by printing a line
# like "--- agent". The agent marker starts with a newline because setup output need not end with one.
WAKE_PREAMBLE = ('tp_wake=$TP_WAKE_TARGETS; tp_wake_db=$TP_WAKE_DB; tp_wake_py=$TP_WAKE_PYTHON; '
                 'tp_wake_root=$TP_WAKE_ROOT; '
                 'unset TP_WAKE_TARGETS TP_WAKE_DB TP_WAKE_PYTHON TP_WAKE_ROOT; ')
WAKE_POST = ('; if [ -n "$tp_wake" ]; then '
             'PYTHONPATH="$tp_wake_root" TP_DB="$tp_wake_db" "$tp_wake_py" -m ticket_pilot.cli wake '
             '--reason "agent-exit:$TP_AGENT" $tp_wake >/dev/null 2>&1 || true; fi')
SETUP_WRAPPER = ('tp_mark=$TP_MARK; unset TP_MARK; if [ -n "$TP_SETUP" ]; then '
                 'echo "--- worktree setup ($tp_mark)"; sh -c "$TP_SETUP" < /dev/null '
                 '|| printf \'\\n--- worktree setup failed (%s), starting the agent anyway\\n\' "$?"; '
                 'printf \'\\n--- agent (%s)\\n\' "$tp_mark"; fi; ')
SETUP_START = re.compile(r"--- worktree setup(?: \(([0-9a-f]{16,})\))?")


def agent_output(text: str) -> str:
    """The part of a ticket log after the worktree setup output (all of it when setup did not run)."""
    first, _, _ = text.partition("\n")
    if (m := SETUP_START.fullmatch(first)) and m.group(1):  # the marker with this launch's token, not a look-alike
        _, found, after = text.partition(f"\n--- agent ({m.group(1)})\n")
        return after if found else text
    return text.rpartition("--- agent\n")[2]


def codex_json_session(log: Path) -> str | None:
    """Fallback session id from `codex exec --json` thread.started event when the stderr header is absent."""
    try:
        with open(log, encoding="utf-8", errors="replace") as fh:
            for _ in range(50):
                line = fh.readline()
                if not line:
                    break
                try:
                    ev = json.loads(line)
                except ValueError:
                    continue
                if isinstance(ev, dict) and ev.get("type") == "thread.started":
                    tid = ev.get("thread_id")
                    if isinstance(tid, str) and re.fullmatch(r"[0-9a-f-]{36}", tid, re.I):
                        return tid
    except OSError:
        pass
    return None


def codex_header_fields(log: Path) -> dict[str, str]:
    """Parse session/model/effort from the first `codex exec` stderr header block.

    Reads <log>.err when stderr was split (the log is then the answer, never searched), else <log> after the
    tokenized worktree setup output. Only the first header block counts ("OpenAI Codex v..." then "--------",
    "key: value" lines, "--------"), so values quoted in setup output, the prompt, or the answer are ignored.
    A log whose setup marker has no launch token gives {} (setup end is ambiguous).
    """
    err = Path(f"{log}.err")
    try:
        with open(err if err.exists() else log, errors="replace") as fh:
            first = fh.readline()
            if not (m := SETUP_START.fullmatch(first.rstrip("\n"))):
                return _codex_header_fields_from(fh, first)
            if not m.group(1):  # logs from before the token: setup end is ambiguous, so no recovery
                return {}
            end = f"--- agent ({m.group(1)})"  # the setup ends only at the marker carrying this launch's token
            while line := fh.readline():
                if line.rstrip("\n") == end:
                    return _codex_header_fields_from(fh, fh.readline())
    except OSError:
        pass
    return {}


def _codex_header_fields_from(fh, first: str) -> dict[str, str]:
    """Parse session/model/effort from the Codex header block starting at `first` and continuing in `fh`."""
    for _ in range(200):
        if not first or CODEX_HEADER.match(first):
            break
        first = fh.readline()
    if not first or not CODEX_HEADER.match(first) or fh.readline().rstrip("\n") != "--------":
        return {}
    fields: dict[str, str] = {}
    for _ in range(50):
        line = fh.readline().rstrip("\n")
        if not line or line == "--------":
            break
        if m := SESSION.fullmatch(line):
            fields.setdefault("session", m.group(1))
        elif m := CODEX_MODEL.fullmatch(line):
            fields.setdefault("model", m.group(1))
        elif m := CODEX_EFFORT.fullmatch(line):
            fields.setdefault("effort", m.group(1))
    return fields


def codex_header_session(log: Path) -> str | None:
    """The session id in the header `codex exec` prints on stderr."""
    return codex_header_fields(log).get("session")


def resume_cmd(handle: str | None) -> str | None:
    agent, sid = session(handle)
    if not sid:
        return None
    if agent == "agy":
        return f"agy --conversation {sid}"
    return f"claude --resume {sid}" if agent == "claude" else f"codex resume {sid}"


def settings_of(handle: str | None) -> dict[str, Any]:
    """tool/model/effort/ultracode a launched agent ran with (from <log>.json)."""
    _, log = _parts(handle)
    try:
        meta = json.loads(Path(f"{log}.json").read_text())
    except (OSError, ValueError, TypeError):
        return {}
    return {k: meta.get(k) for k in ("agent", "model", "effort", "ultracode")}


def compacted_summary(handle: str | None, limit: int) -> str:
    _, log = _parts(handle)
    if not log:
        return ""
    try:
        with Path(f"{log}.summary").open(encoding="utf-8", errors="replace") as f:
            return f.read(limit).strip()
    except OSError:
        return ""


def compacted_usage(handle: str | None) -> tuple:
    _, log = _parts(handle)
    return chat_usage.compaction(log) if log else (None,) * 5


def turn_usage(handle: str | None, end: float | None) -> tuple:
    """Tokens of a launched execution's own window in its tool's session (agents.reader); all None without one."""
    _, log = _parts(handle)
    if log:
        try:
            meta = json.loads(Path(f"{log}.json").read_text())
            tool, sid = log_session(log, meta)
            if ((adapter := agents.reader(tool)) and sid and type(meta.get("started")) in (int, float)
                    and (path := adapter.locate(meta, sid))):
                return adapter.read(path, meta["started"], end) or (None,) * 5
        except (OSError, ValueError, TypeError, KeyError, AttributeError, OverflowError):
            pass
    return (None,) * 5


def transcript_answer(metadata: str, *, end: float, log: str | Path | None = None) -> str:
    """Recover the latest assistant text in the execution's saved session (Claude, Codex; agents.reader).
    log lets a Codex execution find its session id in its output when the metadata has none."""
    answer, newest = "", 0

    def on_text(at, text):
        nonlocal answer, newest
        if at >= newest:
            answer, newest = text, at

    try:
        meta = json.loads(metadata)
        tool, sid = log_session(Path(log), meta) if log else (meta.get("agent"), meta.get("session"))
        if ((adapter := agents.reader(tool)) and sid
                and type(meta.get("started")) in (int, float) and 0 < meta["started"]
                and (path := adapter.locate(meta, sid))):
            adapter.read(path, meta["started"], end, on_text=on_text)
    except (OSError, TypeError, ValueError, KeyError, AttributeError, RuntimeError, OverflowError):
        pass
    return answer.strip()


def _read_meta(log: Path) -> dict:
    try:
        data = json.loads(Path(f"{log}.json").read_text())
        return data if isinstance(data, dict) else {}
    except (OSError, ValueError, TypeError):
        return {}


ACTIVITY_CACHE_MAX = 32
_activity_lock = threading.Lock()
_FileSig = tuple[int, int, int]
_ActivityEntry = tuple[tuple[str, _FileSig, _FileSig, str], agent_stream.TurnStreamReader, threading.Lock]
_activity_cache: OrderedDict[str, _ActivityEntry] = OrderedDict()


def _file_sig(path: Path) -> _FileSig:
    try:
        st = path.stat()
        return (st.st_ino, st.st_size, st.st_mtime_ns)
    except OSError:
        return (-1, -1, -1)


def _can_reuse_file(prev: _FileSig, cur: _FileSig) -> bool:
    if prev == cur:
        return True
    if prev[0] == -1:
        # File did not exist previously; safe to tail incrementally from offset 0.
        return True
    # File existed before: require same inode and non-shrinking size.
    return cur[0] == prev[0] and cur[1] >= prev[1]


def _empty_activity(running_state: bool = False, meta: dict | None = None) -> dict[str, Any]:
    m = meta or {}
    return {
        "running": running_state,
        "agent": m.get("agent") or "",
        "model": m.get("model"),
        "started_at": m.get("started"),
        "last_event_at": None,
        "tool_count": 0,
        "current_tool": None,
        "recent_tools": [],
    }


def open_stream(handle: str | None, *, include_timestamps: bool = False) -> agent_stream.TurnStreamReader | None:
    """Create an incremental stream parser for a launched turn handle."""
    _, log = _parts(handle)
    if not log:
        return None
    meta = _read_meta(log)
    return agent_stream.TurnStreamReader(log, meta.get("agent"), include_timestamps=include_timestamps)


def stream_snapshot(handle: str | None) -> dict[str, Any]:
    """Return the current streamed text, tools, and stderr log snapshot for a turn handle."""
    reader = open_stream(handle)
    if reader is None:
        return {"text": "", "tools": [], "log": ""}
    reader.poll(eof=False)
    return reader.snapshot()


def _poll_activity_reader(handle: str | None) -> tuple[dict, list[dict[str, Any]], int, float | None] | None:
    _, log = _parts(handle)
    if not log:
        return None
    meta = _read_meta(log)
    agent = str(meta.get("agent") or "")
    stream_path = Path(f"{log}.stream.jsonl") if agent == "agy" else log
    err_path = Path(f"{log}.err")
    s_sig = _file_sig(stream_path)
    e_sig = _file_sig(err_path)
    sig = (str(stream_path), s_sig, e_sig, agent)
    cache_key = str(log)
    with _activity_lock:
        cached = _activity_cache.get(cache_key)
        if cached is not None and cached[0] == sig:
            _activity_cache.move_to_end(cache_key)
            _, reader, entry_lock = cached
            needs_poll = False
        else:
            if (
                cached is not None
                and cached[0][0] == sig[0]
                and cached[0][3] == agent
                and _can_reuse_file(cached[0][1], s_sig)
                and _can_reuse_file(cached[0][2], e_sig)
            ):
                reader = cached[1]
                entry_lock = cached[2]
            else:
                reader = agent_stream.TurnStreamReader(log, agent, include_timestamps=True, use_mtime=True)
                entry_lock = threading.Lock()
            _activity_cache[cache_key] = (sig, reader, entry_lock)
            _activity_cache.move_to_end(cache_key)
            while len(_activity_cache) > ACTIVITY_CACHE_MAX:
                _activity_cache.popitem(last=False)
            needs_poll = True
    # Perform disk I/O outside the global cache lock, serialized only per-reader.
    with entry_lock:
        if needs_poll:
            reader.poll(eof=False)
        tools = [dict(t) for t in reader.tools]
        tool_count = reader.total_tool_calls
        last_event_at = reader.last_event_at
    return meta, tools, tool_count, last_event_at


def run_activity_snapshot(handle: str | None) -> dict[str, Any]:
    """Return full cached tool list and timing metadata for stall evaluation."""
    polled = _poll_activity_reader(handle)
    if polled is None:
        return {"started_at": None, "last_event_at": None, "total_tool_calls": 0, "tools": []}
    meta, tools, tool_count, last_event_at = polled
    return {
        "agent": str(meta.get("agent") or ""),
        "model": meta.get("model"),
        "started_at": meta.get("started"),
        "last_event_at": last_event_at,
        "total_tool_calls": tool_count,
        "tools": tools,
    }


def run_activity_summary(handle: str | None) -> dict[str, Any]:
    """Incrementally parse a run's stream/stderr log via a bounded LRU cache keyed by file stat."""
    polled = _poll_activity_reader(handle)
    if polled is None:
        return _empty_activity()
    meta, tools, tool_count, last_event_at = polled
    agent = str(meta.get("agent") or "")
    current_tool = next((t for t in reversed(tools) if t["status"] == "running"), None)
    recent_tools = [t for t in tools if t["status"] in ("completed", "failed")][-2:]
    return {
        "running": running(handle),
        "agent": agent,
        "model": meta.get("model"),
        "started_at": meta.get("started"),
        "last_event_at": last_event_at,
        "tool_count": tool_count,
        "current_tool": current_tool,
        "recent_tools": recent_tools,
    }


def _raw_last_message(handle: str | None, limit: int = 4000, *, final_only: bool = False, end: float | None = None) -> str:
    """Read the agent's final message, keeping the end where the question usually is.

    With final_only, prefer the dedicated output file (.last), then stream-json output when enabled,
    then the session transcript within the execution window.
    """
    _, log = _parts(handle)
    if not log:
        return ""
    meta = _read_meta(log)
    final = Path(f"{log}.last")
    for f in (final,) if final_only else (final, log):
        if f == log and meta.get("stream_events") and meta.get("agent") in ("claude", "codex", "agy"):
            text = agent_stream.extract_final_text(log, meta.get("agent"))
        else:
            try:
                text = f.read_text(errors="replace").strip()
            except OSError:
                continue
            if f == log:
                text = agent_output(text).strip()
        if text:
            return text if len(text) <= limit else "…" + text[-limit:]
    if final_only and meta.get("stream_events") and meta.get("agent") in ("claude", "codex", "agy"):
        text = agent_stream.extract_final_text(log, meta.get("agent"), plain_fallback=False)
        if text:
            return text if len(text) <= limit else "…" + text[-limit:]
    if final_only:
        if (exit_at := _exit_time(log)) is not None:
            end = exit_at if end is None else min(end, exit_at)
        if end is None:
            return ""
        try:
            text = transcript_answer(Path(f"{log}.json").read_text(), end=end, log=log)
        except (OSError, UnicodeError):
            return ""
        if text:
            return text if len(text) <= limit else "…" + text[-limit:]
    return ""


def last_message(handle: str | None, limit: int = 4000, *, final_only: bool = False, end: float | None = None) -> str:
    if (eff := active_effects()) is not None:
        return eff.agent.last_message(handle, limit=limit, final_only=final_only, end=end)
    return _raw_last_message(handle, limit=limit, final_only=final_only, end=end)


def _raw_remove(repo_path: str, path: str, force: bool = False, *, raw_git: bool = False) -> None:
    """git worktree remove (refuses dirty worktrees unless force); cleanup.safety() decided that already."""
    git_fn = _git_raw if raw_git else _git
    git_fn(repo_path, "worktree", "remove", *(["--force"] if force else []), path)


def remove(repo_path: str, path: str, force: bool = False) -> None:
    if (eff := active_effects()) is not None:
        eff.agent.remove_worktree(repo_path, path, force=force)
        return
    _raw_remove(repo_path, path, force=force)


class DefaultAgentProcessManager:
    """Default AgentProcessManager backed by runner.py worktree and subprocess helpers."""

    def launch(self, cwd: str, prompt: str, tag: str, **kwargs) -> str:
        return _raw_launch(cwd, prompt, tag, **kwargs, use_raw_env=True)

    def agent_state(self, handle: str | None) -> tuple[bool, int | None]:
        return _raw_agent_state(handle)

    def started_at(self, handle: str | None) -> float | None:
        return _raw_started_at(handle)

    def window(self, handle: str | None) -> tuple[float | None, float | None]:
        return _raw_window(handle)

    def stop(self, handle: str | None, wait_s: float = 5) -> bool:
        return _raw_stop(handle, wait_s=wait_s)

    def last_message(self, handle: str | None, limit: int = 4000, *, final_only: bool = False, end: float | None = None) -> str:
        return _raw_last_message(handle, limit=limit, final_only=final_only, end=end)

    def worktrees(self, repos) -> list[dict]:
        return _raw_worktrees(repos, raw_git=True)

    def local_branches(self, repo_path: str) -> list[str]:
        return _raw_local_branches(repo_path, raw_git=True)

    def create_worktree(self, repo: str, repo_path: str, name: str, base: str | None, *, before_add=None) -> dict:
        return _raw_create(repo, repo_path, name, base, before_add=before_add, raw_git=True)

    def checkout_worktree(self, repo: str, repo_path: str, name: str, branch: str) -> dict:
        return _raw_checkout(repo, repo_path, name, branch, raw_git=True)

    def mark_checkout(self, path: str) -> str:
        return _raw_mark_checkout(path, raw_git=True)

    def owns_checkout(self, path: str, branch: str, checkout_id: str | None) -> bool:
        return _raw_owns_checkout(path, branch, checkout_id, raw_git=True)

    def remove_worktree(self, repo_path: str, path: str, force: bool = False) -> None:
        _raw_remove(repo_path, path, force=force, raw_git=True)
