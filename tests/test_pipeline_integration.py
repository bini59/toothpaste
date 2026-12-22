"""Real SQLite + local bare git repo pipeline integration tests.

Exercises dispatch -> pr_tracking -> review -> milestone -> release -> cleanup
with real git worktrees, branches, commits, merges, and SQLite state. Only
external CLI boundaries (gh, codex, docker) are replaced by temporary
executables on PATH.
"""
from __future__ import annotations

import json
import os
import subprocess
import tempfile
import textwrap
import time
import unittest
from pathlib import Path
from unittest import mock

import _fast_db
from ticket_pilot import (
    cleanup,
    config,
    dispatch,
    milestone,
    pipeline,
    release,
    review,
    runner,
    runtime,
    secrets,
    staging,
    wake,
)
from ticket_pilot.integrations import github
from ticket_pilot.storage import config_io, connection, db as storage_db

FAKE_GH_SCRIPT = textwrap.dedent(
    """\
    #!/usr/bin/env python3
    from __future__ import annotations

    import json
    import os
    import subprocess
    import sys
    import tempfile
    from datetime import datetime, timezone
    from pathlib import Path

    BARE = Path(os.environ["TP_FAKE_GH_BARE"])
    STATE_PATH = Path(os.environ["TP_FAKE_GH_STATE"])


    def now_iso() -> str:
        return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


    def git(cwd: Path, *args: str, check: bool = True) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            ["git", "-C", str(cwd), *args],
            capture_output=True,
            text=True,
            check=check,
        )


    def load_state() -> dict:
        if STATE_PATH.exists():
            return json.loads(STATE_PATH.read_text(encoding="utf-8"))
        return {"next_pr": 1, "prs": [], "comments": [], "workflow_runs": [], "closed_issues": []}


    def save_state(state: dict) -> None:
        STATE_PATH.write_text(json.dumps(state, indent=2), encoding="utf-8")


    def rev_parse(ref: str) -> str | None:
        for candidate in (ref, f"refs/heads/{ref}"):
            proc = git(BARE, "rev-parse", "--verify", "--quiet", candidate, check=False)
            if proc.returncode == 0 and proc.stdout.strip():
                return proc.stdout.strip()
        return None


    def is_ancestor(anc: str, desc: str) -> bool:
        return git(BARE, "merge-base", "--is-ancestor", anc, desc, check=False).returncode == 0


    def check_mergeable(base_ref: str, head_sha: str) -> str:
        base_sha = rev_parse(base_ref)
        if not base_sha or not head_sha:
            return "UNKNOWN"
        mt = git(BARE, "merge-tree", "--write-tree", base_sha, head_sha, check=False)
        if mt.returncode == 0:
            return "MERGEABLE"
        if "CONFLICT" in (mt.stdout + mt.stderr):
            return "CONFLICTING"
        # Fallback for older git without --write-tree.
        with tempfile.TemporaryDirectory() as tmpdir:
            clone = Path(tmpdir) / "merge-check"
            subprocess.run(["git", "clone", "-q", str(BARE), str(clone)], check=True)
            git(clone, "checkout", "-q", base_sha)
            res = git(clone, "merge", "--no-commit", "--no-ff", head_sha, check=False)
            return "MERGEABLE" if res.returncode == 0 else "CONFLICTING"


    def refresh_pr_record(pr: dict) -> None:
        if pr["state"] == "OPEN":
            sha = rev_parse(pr["headRefName"])
            if sha:
                pr["headRefOid"] = sha
                git(BARE, "update-ref", f"refs/pull/{pr['number']}/head", sha)
            pr["mergeable"] = check_mergeable(pr["baseRefName"], pr["headRefOid"])


    def find_pr(state: dict, ident: str) -> dict:
        key = ident.strip()
        for pr in state["prs"]:
            if pr["url"] == key or str(pr["number"]) == key:
                return pr
        raise SystemExit(f"fake gh: PR not found: {ident}")


    def merge_in_bare(base_branch: str, head_sha: str, message: str) -> tuple[bool, str]:
        with tempfile.TemporaryDirectory() as tmpdir:
            clone = Path(tmpdir) / "merge-work"
            subprocess.run(["git", "clone", "-q", "-b", base_branch, str(BARE), str(clone)], check=True)
            git(clone, "config", "user.name", "Fake GitHub")
            git(clone, "config", "user.email", "fake-gh@example.com")
            git(clone, "fetch", "-q", str(BARE), head_sha)
            res = git(clone, "merge", "--no-ff", "-m", message, head_sha, check=False)
            if res.returncode != 0:
                return False, (res.stderr + res.stdout).strip()
            merge_sha = git(clone, "rev-parse", "HEAD").stdout.strip()
            push = git(clone, "push", "-q", "origin", f"HEAD:refs/heads/{base_branch}", check=False)
            if push.returncode != 0:
                return False, (push.stderr + push.stdout).strip()
            return True, merge_sha


    def parse_opts(args: list[str], value_flags: set[str], multi_flags: set[str] | None = None):
        multi_flags = multi_flags or set()
        opts: dict = {}
        pos: list[str] = []
        i = 0
        while i < len(args):
            a = args[i]
            if a in value_flags or a in multi_flags:
                val = args[i + 1] if i + 1 < len(args) else ""
                if a in multi_flags:
                    opts.setdefault(a, []).append(val)
                else:
                    opts[a] = val
                i += 2
            elif a.startswith("--") and "=" in a:
                k, val = a.split("=", 1)
                if k in multi_flags:
                    opts.setdefault(k, []).append(val)
                else:
                    opts[k] = val
                i += 1
            elif a.startswith("-"):
                opts[a] = True
                i += 1
            else:
                pos.append(a)
                i += 1
        return pos, opts


    def pr_commits_list(pr: dict) -> list[str]:
        if pr.get("state") == "MERGED" and pr.get("mergeCommit"):
            msha = pr["mergeCommit"]["oid"]
            out = git(BARE, "rev-list", "--no-merges", f"{msha}^1..{msha}^2", check=False).stdout
            if out.strip():
                return [x.strip() for x in out.splitlines() if x.strip()]
        base_sha = rev_parse(pr["baseRefName"])
        head_sha = pr["headRefOid"]
        if not base_sha or not head_sha:
            return []
        out = git(BARE, "rev-list", "--no-merges", f"{base_sha}..{head_sha}", check=False).stdout
        return [x.strip() for x in out.splitlines() if x.strip()]


    def project_pr(pr: dict, fields: list[str]) -> dict:
        out: dict = {}
        for f in fields:
            if f == "commits":
                if pr.get("_commits") is not None and pr.get("state") == "MERGED":
                    out[f] = [{"oid": s} for s in pr["_commits"]]
                else:
                    out[f] = [{"oid": s} for s in pr_commits_list(pr)]
            else:
                out[f] = pr.get(f)
        return out


    def handle_api(args: list[str]) -> int:
        pos, opts = parse_opts(args, {"-X", "--method", "--jq", "--input"}, {"-f"})
        if not pos:
            return 1
        endpoint = pos[0].lstrip("/")
        method = str(opts.get("-X") or opts.get("--method") or "GET").upper()
        jq = opts.get("--jq")
        fields: dict[str, str] = {}
        for item in opts.get("-f", []):
            k, _, v = item.partition("=")
            fields[k] = v

        parts = endpoint.split("/")
        # repos/<owner>/<repo>/...
        if len(parts) < 4 or parts[0] != "repos":
            print("{}")
            return 0
        tail = parts[3:]

        if tail[:2] == ["git", "ref"] and tail[2] == "heads" and method == "GET":
            branch = "/".join(tail[3:])
            sha = rev_parse(branch)
            if not sha:
                sys.stderr.write("Not Found\\n")
                return 1
            print(json.dumps({"ref": f"refs/heads/{branch}", "object": {"sha": sha}}))
            return 0

        if tail[:2] == ["git", "refs"] and method == "POST":
            ref = fields["ref"]
            sha = fields["sha"]
            git(BARE, "update-ref", ref, sha)
            print(json.dumps({"ref": ref, "object": {"sha": sha}}))
            return 0

        if tail[0] == "commits" and len(tail) >= 2 and method == "GET":
            ref = "/".join(tail[1:])
            sha = rev_parse(ref)
            if not sha:
                sys.stderr.write(f"No commit found for {ref}\\n")
                return 1
            if jq == ".sha":
                print(sha)
            elif jq == "{sha: .sha}":
                print(json.dumps({"sha": sha}))
            else:
                print(json.dumps({"sha": sha}))
            return 0

        if tail[0] == "compare" and len(tail) >= 2 and method == "GET":
            spec = "/".join(tail[1:])
            base, _, head = spec.partition("...")
            base_sha = rev_parse(base)
            head_sha = rev_parse(head)
            if not base_sha or not head_sha:
                sys.stderr.write(f"Invalid compare {spec}\\n")
                return 1
            ahead_list = [
                s.strip()
                for s in git(BARE, "rev-list", "--reverse", f"{base_sha}..{head_sha}").stdout.splitlines()
                if s.strip()
            ]
            behind_cnt = int(git(BARE, "rev-list", "--count", f"{head_sha}..{base_sha}").stdout.strip() or 0)
            mb = git(BARE, "merge-base", base_sha, head_sha).stdout.strip()
            if base_sha == head_sha:
                status = "identical"
            elif ahead_list and behind_cnt == 0:
                status = "ahead"
            elif not ahead_list and behind_cnt > 0:
                status = "behind"
            else:
                status = "diverged"
            if jq == ".ahead_by":
                print(len(ahead_list))
            elif jq == ".merge_base_commit.sha":
                print(mb)
            elif jq == "{status: .status}":
                print(json.dumps({"status": status}))
            else:
                print(json.dumps({
                    "status": status,
                    "ahead_by": len(ahead_list),
                    "behind_by": behind_cnt,
                    "merge_base_commit": {"sha": mb},
                    "commits": [{"sha": s} for s in ahead_list],
                }))
            return 0

        if tail == ["merges"] and method == "POST":
            base_b = fields["base"]
            head_b = fields["head"]
            head_sha = rev_parse(head_b)
            if not head_sha:
                sys.stderr.write(f"Head not found: {head_b}\\n")
                return 1
            ok, res = merge_in_bare(base_b, head_sha, fields.get("commit_message", f"Merge {head_b}"))
            if not ok:
                sys.stderr.write(f"Merge conflict: {res}\\n")
                return 1
            print(json.dumps({"sha": res}))
            return 0

        if tail[0] == "pulls" and len(tail) == 2 and method == "PATCH":
            state = load_state()
            pr = find_pr(state, tail[1])
            if "base" in fields:
                pr["baseRefName"] = fields["base"]
            pr["updatedAt"] = now_iso()
            save_state(state)
            print(json.dumps({"number": pr["number"], "base": {"ref": pr["baseRefName"]}}))
            return 0

        if tail[0] == "pulls" and len(tail) == 3 and tail[2] == "commits":
            state = load_state()
            pr = find_pr(state, tail[1])
            for sha in pr_commits_list(pr):
                print(sha)
            return 0

        sys.stderr.write(f"fake gh: unsupported api call: {' '.join(args)}\\n")
        return 1


    def handle_pr(args: list[str]) -> int:
        if not args:
            return 1
        sub, rest = args[0], args[1:]
        state = load_state()

        if sub == "create":
            _, opts = parse_opts(rest, {"--repo", "--base", "--head", "--title", "--body", "--body-file"})
            repo = opts["--repo"]
            base = opts["--base"]
            head = opts["--head"]
            title = opts["--title"]
            head_sha = rev_parse(head)
            if not head_sha:
                sys.stderr.write(f"fake gh: head branch not pushed: {head}\\n")
                return 1
            num = state["next_pr"]
            state["next_pr"] += 1
            url = f"https://github.com/{repo}/pull/{num}"
            git(BARE, "update-ref", f"refs/pull/{num}/head", head_sha)
            ts = now_iso()
            pr = {
                "number": num,
                "url": url,
                "repo": repo,
                "state": "OPEN",
                "isDraft": bool(opts.get("--draft")),
                "headRefName": head,
                "headRefOid": head_sha,
                "baseRefName": base,
                "title": title,
                "createdAt": ts,
                "updatedAt": ts,
                "mergedAt": None,
                "mergeCommit": None,
                "mergeable": check_mergeable(base, head_sha),
            }
            state["prs"].append(pr)
            save_state(state)
            print(url)
            return 0

        if sub == "list":
            _, opts = parse_opts(rest, {"--repo", "--head", "--base", "--state", "--json"})
            repo = opts.get("--repo")
            head = opts.get("--head")
            base = opts.get("--base")
            want_state = str(opts.get("--state", "open")).upper()
            fields = [f.strip() for f in str(opts.get("--json", "number,url")).split(",") if f.strip()]
            matched = []
            for pr in state["prs"]:
                refresh_pr_record(pr)
                if repo and pr["repo"] != repo:
                    continue
                if head and pr["headRefName"] != head:
                    continue
                if base and pr["baseRefName"] != base:
                    continue
                if want_state != "ALL" and pr["state"] != want_state:
                    continue
                matched.append(project_pr(pr, fields))
            save_state(state)
            print(json.dumps(matched))
            return 0

        if sub == "view":
            pos, opts = parse_opts(rest, {"--repo", "--json"})
            pr = find_pr(state, pos[0])
            refresh_pr_record(pr)
            save_state(state)
            fields = [f.strip() for f in str(opts.get("--json", "number,url,state")).split(",") if f.strip()]
            print(json.dumps(project_pr(pr, fields)))
            return 0

        if sub == "ready":
            pos, _ = parse_opts(rest, {"--repo"})
            pr = find_pr(state, pos[0])
            pr["isDraft"] = False
            pr["updatedAt"] = now_iso()
            save_state(state)
            return 0

        if sub == "comment":
            pos, opts = parse_opts(rest, {"--repo", "--body", "--body-file"})
            pr = find_pr(state, pos[0])
            body = Path(opts["--body-file"]).read_text(encoding="utf-8") if "--body-file" in opts else opts.get("--body", "")
            cid = len(state["comments"]) + 1
            curl = f"{pr['url']}#issuecomment-{cid}"
            state["comments"].append({"pr_url": pr["url"], "body": body, "url": curl})
            save_state(state)
            print(curl)
            return 0

        if sub == "merge":
            pos, opts = parse_opts(rest, {"--repo"})
            pr = find_pr(state, pos[0])
            refresh_pr_record(pr)
            if pr["state"] != "OPEN":
                sys.stderr.write(f"PR #{pr['number']} is not open\\n")
                return 1
            # Snapshot commits before the merge advances base.
            commits = pr_commits_list(pr)
            ok, res = merge_in_bare(
                pr["baseRefName"],
                pr["headRefOid"],
                f"Merge pull request #{pr['number']} from {pr['headRefName']}",
            )
            if not ok:
                sys.stderr.write(f"not mergeable: {res}\\n")
                return 1
            ts = now_iso()
            pr["state"] = "MERGED"
            pr["isDraft"] = False
            pr["mergedAt"] = ts
            pr["updatedAt"] = ts
            pr["mergeCommit"] = {"oid": res}
            pr["mergeable"] = None
            pr["_commits"] = commits
            save_state(state)
            print(f"Merged {pr['url']} ({res[:7]})")
            return 0

        sys.stderr.write(f"fake gh: unsupported pr subcommand: {sub}\\n")
        return 1


    def handle_issue(args: list[str]) -> int:
        if not args:
            return 1
        sub, rest = args[0], args[1:]
        pos, opts = parse_opts(rest, {"--repo", "--json", "--comment"})
        if sub == "view":
            print(json.dumps({"comments": []}))
            return 0
        if sub == "close":
            state = load_state()
            state["closed_issues"].append({
                "repo": opts.get("--repo"),
                "number": pos[0] if pos else None,
                "comment": opts.get("--comment"),
            })
            save_state(state)
            return 0
        return 1


    def handle_repo(args: list[str]) -> int:
        if args and args[0] == "view":
            print(json.dumps({"defaultBranchRef": {"name": "main"}}))
            return 0
        return 1


    def handle_run(args: list[str]) -> int:
        if not args or args[0] != "list":
            return 1
        _, opts = parse_opts(rest := args[1:], {"--repo", "--workflow", "--branch", "--commit", "--status", "-L", "--json"})
        del rest
        state = load_state()
        runs = state.get("workflow_runs", [])
        wf = opts.get("--workflow")
        br = opts.get("--branch")
        cm = opts.get("--commit")
        st = opts.get("--status")
        limit = int(opts.get("-L") or 20)
        matched = []
        for r in reversed(runs):
            if wf and r.get("workflow") != wf:
                continue
            if br and r.get("branch") != br:
                continue
            if cm and r.get("headSha") != cm:
                continue
            if st and r.get("status") != st and r.get("conclusion") != st:
                continue
            matched.append(r)
        print(json.dumps(matched[:limit]))
        return 0


    def main() -> int:
        argv = sys.argv[1:]
        if not argv:
            return 1
        cmd, rest = argv[0], argv[1:]
        if cmd == "api":
            return handle_api(rest)
        if cmd == "pr":
            return handle_pr(rest)
        if cmd == "issue":
            return handle_issue(rest)
        if cmd == "repo":
            return handle_repo(rest)
        if cmd == "run":
            return handle_run(rest)
        sys.stderr.write(f"fake gh: unsupported command: {argv}\\n")
        return 1


    if __name__ == "__main__":
        raise SystemExit(main())
    """
)

FAKE_CODEX_SCRIPT = textwrap.dedent(
    """\
    #!/usr/bin/env python3
    from __future__ import annotations

    import json
    import os
    import re
    import subprocess
    import sys
    from pathlib import Path


    def run(cmd: list[str], cwd: Path | None = None, check: bool = True) -> subprocess.CompletedProcess[str]:
        return subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, check=check)


    def main() -> int:
        args = sys.argv[1:]
        last_file: str | None = None
        i = 0
        while i < len(args):
            if args[i] == "-o" and i + 1 < len(args):
                last_file = args[i + 1]
                i += 2
            else:
                i += 1
        prompt = sys.stdin.read()
        cwd = Path.cwd()
        branch = run(["git", "rev-parse", "--abbrev-ref", "HEAD"], cwd=cwd).stdout.strip()
        key_match = re.search(r"#\\s*(?:Rework\\s+)?([A-Za-z0-9_.-]+):", prompt)
        key = key_match.group(1) if key_match else branch.rsplit("/", 1)[-1]
        base_match = re.search(r"gh pr create\\b[^\\n`]*--base\\s+([^\\s`]+)", prompt)
        base_branch = base_match.group(1) if base_match else "staging"

        work_file = cwd / "work.txt"
        existing = work_file.read_text(encoding="utf-8") if work_file.exists() else ""
        round_no = len(existing.splitlines()) + 1
        work_file.write_text(existing + f"{key} round {round_no} on {branch}\\n", encoding="utf-8")

        run(["git", "add", "work.txt"], cwd=cwd)
        run(["git", "commit", "-m", f"[{key}] work round {round_no}"], cwd=cwd)
        run(["git", "push", "-u", "origin", branch], cwd=cwd)

        repo = os.environ.get("TP_FAKE_REPO_SLUG", "example/demo")
        open_prs = json.loads(
            run(["gh", "pr", "list", "--repo", repo, "--head", branch, "--state", "open", "--json", "number"], cwd=cwd).stdout
            or "[]"
        )
        if not open_prs:
            run(
                [
                    "gh", "pr", "create", "--draft",
                    "--repo", repo,
                    "--base", base_branch,
                    "--head", branch,
                    "--title", f"[{key}] Automated work",
                    "--body", f"Implemented {key}",
                ],
                cwd=cwd,
            )
        summary = f"Completed round {round_no} on {branch}"
        if last_file:
            Path(last_file).write_text(summary + "\\n", encoding="utf-8")
        print(summary)
        return 0


    if __name__ == "__main__":
        raise SystemExit(main())
    """
)


class PipelineIntegrationTest(unittest.TestCase):
    def setUp(self) -> None:
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.bare_repo = self.root / "origin.git"
        self.local_repo = self.root / "repo"
        self.worktrees = self.root / "worktrees"
        self.bin_dir = self.root / "bin"
        self.logs_dir = self.root / "logs"
        self.gh_dir = self.root / "gh"
        self.backups_dir = self.root / "backups"
        self.secrets_file = self.root / "secrets" / "secrets.json"
        self.gh_state_path = self.root / "gh_state.json"
        db_path = self.root / "tp.db"

        self.bin_dir.mkdir(parents=True, exist_ok=True)
        (self.root / "prompts").symlink_to(runtime.ROOT / "prompts")

        self.secrets_file.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
        self.secrets_file.parent.chmod(0o700)
        self.secrets_file.write_text(
            json.dumps({"ticket-pilot-github": {"github": "local-integration-token"}}),
            encoding="utf-8",
        )
        self.secrets_file.chmod(0o600)

        self._write_executable(self.bin_dir / "docker", "#!/bin/sh\nexit 1\n")
        self._write_executable(self.bin_dir / "gh", FAKE_GH_SCRIPT)
        self._write_executable(self.bin_dir / "codex", FAKE_CODEX_SCRIPT)

        env_patch = {
            "PATH": f"{self.bin_dir}{os.pathsep}{os.environ.get('PATH', '')}",
            "NVM_DIR": str(self.root / "no-nvm"),
            "TP_DB": str(db_path),
            "TP_FAKE_GH_BARE": str(self.bare_repo),
            "TP_FAKE_GH_STATE": str(self.gh_state_path),
            "TP_FAKE_REPO_SLUG": "example/demo",
            "GIT_AUTHOR_NAME": "Integration User",
            "GIT_AUTHOR_EMAIL": "integration@example.com",
            "GIT_COMMITTER_NAME": "Integration User",
            "GIT_COMMITTER_EMAIL": "integration@example.com",
        }
        self.enterContext(mock.patch.dict(os.environ, env_patch))

        self._init_git_repos()
        _fast_db.seed_empty_db(db_path)
        watcher_lock = self.enterContext(wake.hold_watcher_lock(base=db_path))
        self.assertIsNotNone(watcher_lock)

        self.enterContext(mock.patch.object(runtime, "DB_PATH", db_path))
        self.enterContext(mock.patch.object(runtime, "DATA", self.root / "data"))
        self.enterContext(mock.patch.object(runner, "LOGS", self.logs_dir))
        self.enterContext(mock.patch.object(github, "GH_CONFIG_DIR", self.gh_dir))
        self.enterContext(mock.patch.object(secrets, "KEYCHAIN", False))
        self.enterContext(mock.patch.object(secrets, "SECRETS_FILE", self.secrets_file))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        self.enterContext(mock.patch.object(config, "backup_dir", lambda: self.backups_dir))
        self.enterContext(mock.patch.object(dispatch, "ROOT", self.root))
        self.enterContext(mock.patch.object(review, "ROOT", self.root))
        self.enterContext(mock.patch.object(milestone, "ROOT", self.root))
        self.addCleanup(config_io.config_cache_clear)
        config_io.config_cache_clear()

        self._seed_config()
        self.con = storage_db.db()
        self.addCleanup(connection.close_db, self.con)
        self.addCleanup(self._cleanup_agents)

    def _write_executable(self, path: Path, content: str) -> None:
        path.write_text(content, encoding="utf-8")
        path.chmod(0o755)

    def _git(self, cwd: Path, *args: str) -> str:
        proc = subprocess.run(
            ["git", "-C", str(cwd), *args],
            capture_output=True,
            text=True,
            check=True,
        )
        return proc.stdout.strip()

    def _init_git_repos(self) -> None:
        subprocess.run(["git", "init", "--bare", "-b", "main", str(self.bare_repo)], check=True, capture_output=True)
        subprocess.run(["git", "clone", "-q", str(self.bare_repo), str(self.local_repo)], check=True)
        self._git(self.local_repo, "config", "user.name", "Integration User")
        self._git(self.local_repo, "config", "user.email", "integration@example.com")
        (self.local_repo / "README.md").write_text("# Demo\n", encoding="utf-8")
        self._git(self.local_repo, "add", "README.md")
        self._git(self.local_repo, "commit", "-m", "Initial commit")
        self._git(self.local_repo, "push", "-q", "-u", "origin", "main")
        self._git(self.local_repo, "checkout", "-q", "-b", "staging")
        self._git(self.local_repo, "push", "-q", "-u", "origin", "staging")
        self._git(self.local_repo, "checkout", "-q", "main")

    def _seed_config(self) -> None:
        config.update(
            "global",
            {
                "agent": "codex",
                "owner_name": "Integration Owner",
                "max_active_runs": 4,
                "worktree_root": str(self.worktrees),
                "clone_root": str(self.root / "clones"),
            },
            actor="cli",
        )

        config.update(
            "repo.demo",
            {
                "path": str(self.local_repo),
                "github": "example/demo",
                "description": "Integration test repo",
                "auto_setup": False,
                "deploy": {
                    "train": True,
                    "modes": ["staging", "direct", "promote", "all"],
                    "staging": {"branch": "staging"},
                    "prod": {"branch": "main", "workflow": "deploy.yml"},
                },
            },
            actor="cli",
            create=True,
        )
        config.update(
            "project.demo",
            {
                "name": "Demo",
                "source": "github",
                "repos": [{"repo": "demo", "role": "app", "default": True}],
            },
            actor="cli",
            create=True,
        )

    def _insert_ticket(
        self,
        gid: str,
        key: str,
        name: str,
        *,
        parent_gid: str | None = None,
        parent_name: str | None = None,
        in_milestone: int = 0,
        tags: list[str] | None = None,
        has_tag: int = 1,
        assigned: int = 1,
    ) -> None:
        num = gid.rsplit("#", 1)[-1]
        url = f"https://github.com/example/demo/issues/{num}"
        ts = "2026-12-01T00:00:00Z"
        self.con.execute(
            """INSERT INTO tickets(
                   gid, key, name, url, project_gid, project_name, parent_gid, parent_name,
                   notes, tags, has_tag, deps_json, open_deps, completed, assigned,
                   first_seen, last_seen, repo_override, in_milestone, skip
               ) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,0,0,1,?,?,?,?,0)""",
            (
                gid,
                key,
                name,
                url,
                None,
                "Demo",
                parent_gid,
                parent_name,
                f"Implement {name}",
                json.dumps(tags or ["tp"]),
                has_tag,
                "[]",
                ts,
                ts,
                "demo" if assigned else None,
                in_milestone,
            ),
        )
        staging.restage(self.con)
        self.con.commit()

    def _cleanup_agents(self) -> None:
        rows = self.con.execute("SELECT terminal FROM runs WHERE terminal IS NOT NULL").fetchall()
        for row in rows:
            handle = row["terminal"]
            if not runner.is_handle(handle):
                continue
            runner.stop(handle, wait_s=2)
            pid, _ = runner._parts(handle)
            if pid:
                deadline = time.monotonic() + 2.0
                while runner._alive(pid) and time.monotonic() < deadline:
                    time.sleep(0.05)

    def _wait_for_agent(self, gid: str) -> None:
        row = self.con.execute(
            "SELECT terminal FROM runs WHERE ticket_gid=? AND state='active' ORDER BY id DESC LIMIT 1",
            (gid,),
        ).fetchone()
        self.assertIsNotNone(row)
        handle = row["terminal"]
        pid, _ = runner._parts(handle)
        deadline = time.monotonic() + 15.0
        while time.monotonic() < deadline:
            alive, code = runner.agent_state(handle)
            if not alive and (not pid or not runner._alive(pid)):
                self.assertEqual(code, 0, f"agent exited with {code}: {runner.log_path(handle)}")
                return
            time.sleep(0.05)
        self.fail(f"agent timed out: {handle}")

    def _gh_state(self) -> dict:
        if not self.gh_state_path.exists():
            return {}
        return json.loads(self.gh_state_path.read_text(encoding="utf-8"))

    def _record_deploy_workflow(self, branch: str, sha: str) -> None:
        state = self._gh_state()
        runs = state.setdefault("workflow_runs", [])
        runs.append({
            "workflow": "deploy.yml",
            "branch": branch,
            "headSha": sha,
            "status": "completed",
            "conclusion": "success",
            "databaseId": len(runs) + 1,
        })
        self.gh_state_path.write_text(json.dumps(state, indent=2), encoding="utf-8")

    def _write_review(self, name: str, verdict_text: str) -> Path:
        f = self.root / f"{name}.md"
        f.write_text(f"{verdict_text}\n\n```findings\n[]\n```\n", encoding="utf-8")
        return f

    def test_full_milestone_pipeline_dispatch_to_cleanup(self) -> None:
        parent_gid = "gh:example/demo#100"
        child_gid = "gh:example/demo#101"
        self._insert_ticket(parent_gid, "DEMO-100", "Milestone Parent", tags=["tp-milestone"], has_tag=0)
        self._insert_ticket(
            child_gid,
            "DEMO-101",
            "Add milestone feature",
            parent_gid=parent_gid,
            parent_name="Milestone Parent",
            in_milestone=1,
        )

        # 1. Dispatch creates milestone branch, worktree, and launches fake codex.
        self.assertEqual(pipeline.dispatch(log=lambda *_: None), ["DEMO-101"])
        self._wait_for_agent(child_gid)

        ms_gid = milestone.ms_gid(parent_gid, "demo")
        ms_branch = milestone.branch(parent_gid)
        child_wt = (self.worktrees / "demo" / "demo-101").resolve()
        self.assertTrue(child_wt.is_dir())
        self.assertTrue(bool(self._git(self.bare_repo, "show-ref", "--verify", f"refs/heads/{ms_branch}")))

        # 2. PR tracking discovers draft PR #1 and records agent exit -> pr_open (ws_status=in-review).
        scan_res = pipeline.scan(log=lambda *_: None)
        self.assertEqual(scan_res["prs"], 1)
        child_row = self.con.execute("SELECT * FROM tickets WHERE gid=?", (child_gid,)).fetchone()
        self.assertEqual(child_row["stage"], "pr_open")
        run_row = self.con.execute("SELECT ws_status FROM runs WHERE ticket_gid=? ORDER BY id DESC LIMIT 1", (child_gid,)).fetchone()
        self.assertEqual(run_row["ws_status"], "in-review")
        pr1 = self.con.execute("SELECT * FROM prs WHERE ticket_gid=?", (child_gid,)).fetchone()
        self.assertEqual(pr1["base"], ms_branch)

        # 3. Review requests changes -> dispatch reworks -> PR tracking picks up commit #2 -> review approves.
        q1 = review.review_queue(self.con)
        self.assertEqual(len(q1), 1)
        self.assertEqual(q1[0]["pr_url"], pr1["url"])
        self.assertEqual(q1[0]["round"], 1)
        rev1_file = self._write_review("rev1", "Please add a second round commit.")
        pipeline.review_save(pr1["url"], q1[0]["head_sha"], "changes", str(rev1_file), "Needs round 2")
        self.assertEqual(self.con.execute("SELECT stage FROM tickets WHERE gid=?", (child_gid,)).fetchone()["stage"], "rework")

        self.assertEqual(pipeline.dispatch(log=lambda *_: None), ["DEMO-101"])
        self._wait_for_agent(child_gid)
        pipeline.scan(log=lambda *_: None)
        self.assertEqual(self.con.execute("SELECT stage FROM tickets WHERE gid=?", (child_gid,)).fetchone()["stage"], "pr_open")

        q2 = review.review_queue(self.con)
        self.assertEqual(len(q2), 1)
        self.assertEqual(q2[0]["round"], 2)
        self.assertNotEqual(q2[0]["head_sha"], q1[0]["head_sha"])
        rev2_file = self._write_review("rev2", "Looks clean on round 2.")
        pipeline.review_save(pr1["url"], q2[0]["head_sha"], "approve", str(rev2_file), "Approved")
        self.assertEqual(self.con.execute("SELECT stage FROM tickets WHERE gid=?", (child_gid,)).fetchone()["stage"], "reviewed")

        # 4. Milestone auto-merges subtask PR into milestone branch, then opens milestone PR -> staging.
        ms_tick1 = milestone.tick(log=lambda *_: None)
        self.assertEqual(ms_tick1["auto_merge"], 1)
        approval_logs: list[str] = []
        self.assertEqual(release.process_approvals(log=approval_logs.append), 1, approval_logs)
        self.assertEqual(self.con.execute("SELECT stage FROM tickets WHERE gid=?", (child_gid,)).fetchone()["stage"], "milestone")

        ms_tick2 = milestone.tick(log=lambda *_: None)
        self.assertEqual(ms_tick2["notified"], 1)
        self.assertEqual(self.con.execute("SELECT stage FROM tickets WHERE gid=?", (ms_gid,)).fetchone()["stage"], "ms_hold")

        milestone.mark_done(parent_gid)
        ms_tick3 = milestone.tick(log=lambda *_: None)
        self.assertEqual(ms_tick3["opened"], 1)
        ms_wt = (self.worktrees / "demo" / milestone.slug(self.con.execute("SELECT key FROM tickets WHERE gid=?", (ms_gid,)).fetchone()["key"])).resolve()
        self.assertTrue(ms_wt.is_dir())
        pr2 = self.con.execute("SELECT * FROM prs WHERE ticket_gid=?", (ms_gid,)).fetchone()
        self.assertIsNotNone(pr2)
        self.assertEqual(pr2["base"], "staging")

        # 5. Review approves milestone PR, owner approves staging merge, release ships staging -> main.
        q_ms = review.review_queue(self.con)
        self.assertEqual([item["pr_url"] for item in q_ms], [pr2["url"]])
        rev_ms = self._write_review("rev_ms", "Milestone integration looks good.")
        pipeline.review_save(pr2["url"], q_ms[0]["head_sha"], "approve", str(rev_ms), "Milestone approved")

        release.request_approval(ms_gid)
        ms_approval_logs: list[str] = []
        self.assertEqual(release.process_approvals(log=ms_approval_logs.append), 1, ms_approval_logs)
        self.assertEqual(self.con.execute("SELECT stage FROM tickets WHERE gid=?", (ms_gid,)).fetchone()["stage"], "staged")
        staging_work_txt = self._git(self.bare_repo, "show", "staging:work.txt")
        self.assertIn("DEMO-101 round 2", staging_work_txt)

        self.assertEqual(release.release_tick(log=lambda *_: None, force=True), "deploying")
        rel_row = self.con.execute("SELECT * FROM releases ORDER BY id DESC LIMIT 1").fetchone()
        self.assertEqual(rel_row["status"], "deploying")
        main_sha = self._git(self.bare_repo, "rev-parse", "main")
        self.assertEqual(rel_row["merge_sha"], main_sha)

        # 6. Prod workflow succeeds -> release finalizes, issues closed, tickets completed.
        self._record_deploy_workflow("main", main_sha)
        self.assertEqual(release.release_tick(log=lambda *_: None, force=True), "done")
        self.assertEqual(self.con.execute("SELECT completed FROM tickets WHERE gid=?", (child_gid,)).fetchone()["completed"], 1)
        self.assertEqual(self.con.execute("SELECT completed FROM tickets WHERE gid=?", (ms_gid,)).fetchone()["completed"], 1)
        self.assertEqual(self.con.execute("SELECT completed FROM tickets WHERE gid=?", (parent_gid,)).fetchone()["completed"], 1)
        main_work_txt = self._git(self.bare_repo, "show", "main:work.txt")
        self.assertIn("DEMO-101 round 2", main_work_txt)
        closed_nums = {c["number"] for c in self._gh_state()["closed_issues"]}
        self.assertEqual(closed_nums, {"101", "100"})

        # 7. Cleanup verifies deployed commits against bare repo and removes worktrees & local branches.
        stats = cleanup.cleanup_scan(log=lambda *_: None)
        self.assertEqual(stats["removed"], 2)
        self.assertFalse(child_wt.exists())
        self.assertFalse(ms_wt.exists())
        local_branches = set(runner.local_branches(str(self.local_repo)))
        self.assertNotIn("tp/demo-101", local_branches)
        self.assertNotIn(ms_branch, local_branches)
        removed_rows = self.con.execute("SELECT status FROM cleanups").fetchall()
        self.assertEqual([r["status"] for r in removed_rows], ["removed", "removed"])
        active_left = self.con.execute("SELECT count(*) FROM runs WHERE removed_at IS NULL").fetchone()[0]
        self.assertEqual(active_left, 0)
        self.assertFalse((self.root / "tp.wake-trigger.lock").exists())
        self.assertFalse((self.root / "tp.wake.log").exists())

    def test_direct_ticket_release_safety_keep_and_dropped_ticket_cleanup(self) -> None:
        gid_a = "gh:example/demo#201"
        gid_b = "gh:example/demo#202"
        self._insert_ticket(gid_a, "DEMO-201", "Direct ticket")

        # Full direct ticket pipeline: dispatch -> pr_tracking -> review -> approve -> release.
        self.assertEqual(pipeline.dispatch(log=lambda *_: None), ["DEMO-201"])
        self._wait_for_agent(gid_a)
        wt_a = (self.worktrees / "demo" / "demo-201").resolve()
        self.assertTrue(wt_a.is_dir())

        pipeline.scan(log=lambda *_: None)
        q = review.review_queue(self.con)
        self.assertEqual(len(q), 1)
        rev_file = self._write_review("rev_a", "Ship it.")
        pipeline.review_save(q[0]["pr_url"], q[0]["head_sha"], "approve", str(rev_file), "LGTM")

        release.request_approval(gid_a)
        direct_approval_logs: list[str] = []
        self.assertEqual(release.process_approvals(log=direct_approval_logs.append), 1, direct_approval_logs)
        self.assertEqual(release.release_tick(log=lambda *_: None, force=True), "deploying")
        main_sha = self._git(self.bare_repo, "rev-parse", "main")
        self._record_deploy_workflow("main", main_sha)
        self.assertEqual(release.release_tick(log=lambda *_: None, force=True), "done")

        # Safety check keeps worktree when uncommitted changes exist, then removes once clean.
        dirty = wt_a / "uncommitted.tmp"
        dirty.write_text("keep me\n", encoding="utf-8")
        kept_stats = cleanup.cleanup_scan(log=lambda *_: None)
        self.assertEqual(kept_stats["kept"], 1)
        self.assertTrue(wt_a.exists())
        self.assertEqual(
            self.con.execute("SELECT status FROM cleanups WHERE key='DEMO-201'").fetchone()["status"],
            "kept",
        )

        dirty.unlink()
        removed_stats = cleanup.cleanup_scan(log=lambda *_: None)
        self.assertEqual(removed_stats["removed"], 1)
        self.assertFalse(wt_a.exists())

        # Dropped ticket worktree is force-removed even with uncommitted changes.
        self._insert_ticket(gid_b, "DEMO-202", "Dropped ticket")
        self.assertEqual(pipeline.dispatch(log=lambda *_: None), ["DEMO-202"])
        self._wait_for_agent(gid_b)
        wt_b = (self.worktrees / "demo" / "demo-202").resolve()
        (wt_b / "discard.tmp").write_text("discard\n", encoding="utf-8")
        pipeline.scan(log=lambda *_: None)
        pipeline.drop(gid_b)
        self.assertEqual(self.con.execute("SELECT stage FROM tickets WHERE gid=?", (gid_b,)).fetchone()["stage"], "skipped")

        drop_stats = cleanup.cleanup_scan(log=lambda *_: None)
        self.assertEqual(drop_stats["removed"], 1)
        self.assertFalse(wt_b.exists())
        self.assertNotIn("tp/demo-202", runner.local_branches(str(self.local_repo)))
        self.assertFalse((self.root / "tp.wake-trigger.lock").exists())
        self.assertFalse((self.root / "tp.wake.log").exists())


if __name__ == "__main__":
    unittest.main()
