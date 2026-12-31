"""Attribute milestone rejections and rework costs to responsible child tickets or fix runs."""

from __future__ import annotations

import json
import os
import re
import sqlite3
import subprocess
from collections import defaultdict
from dataclasses import dataclass, field
from datetime import datetime, timezone
from typing import Any, cast

from .agents import timestamp
from .domain import is_milestone_gid, parse_milestone_gid
from .milestone_state import branch as milestone_branch
from .review_findings import has_findings_section_items, normalize_path

ALGO_VERSION = 2

ComboKey = tuple[str | None, str | None, str | None, bool | None]

_UTC = timezone.utc
_GIT_TIMEOUT_S = 15

# Match `path/to/file.ext:123`, `path/to/file.ext:123-145`, `file.py:42:10`, or `path/to/file.ext#L123`.
_FILE_LINE_RE = re.compile(
    r"(?<![A-Za-z0-9_./:-])(?:\./)?"
    r"([A-Za-z0-9_.-]+(?:/[A-Za-z0-9_.-]+)+|[A-Za-z0-9_.-]+\.[A-Za-z0-9]{1,8})"
    r"(?::|#L)(\d+)(?:(?:-|-L|#L)(\d+))?"
)
_BACKTICK_PATH_RE = re.compile(
    r"`(?:\./)?([A-Za-z0-9_.-]+(?:/[A-Za-z0-9_.-]+)+|[A-Za-z0-9_.-]+\.[A-Za-z0-9]{1,8})(?::\d+(?:-\d+)?)?`"
)
_HEADING_RE = re.compile(r"^[ \t]{0,3}(#{1,6})[ \t]+(.+?)[ \t]*#*[ \t]*$")
_FINDINGS_SECTION_RE = re.compile(r"^(?:findings|issues|blocking|지적|문제)\b", re.IGNORECASE)
_CODE_EXTS = frozenset({
    "py", "ts", "tsx", "js", "jsx", "mjs", "cjs", "rs", "go", "java", "kt", "swift",
    "rb", "php", "c", "cc", "cpp", "h", "hpp", "cs", "css", "scss", "html", "vue",
    "svelte", "sql", "sh", "bash", "zsh", "yml", "yaml", "json", "toml", "md", "dockerfile",
})
_CONFLICT_LOG_RE = re.compile(r"-conflict-\d{8}-\d{6}")
_UNBLOCK_LOG_RE = re.compile(r"-unblock-\d{8}-\d{6}")


@dataclass
class UnattributedBucket:
    count: int = 0
    new_tokens: float = 0.0
    duration_s: float = 0.0

    def to_dict(self) -> dict[str, Any]:
        return {
            "count": self.count,
            "new_tokens": round(self.new_tokens, 1),
            "duration_s": round(self.duration_s, 1),
        }


@dataclass
class MilestoneWorkAdjustment:
    failed_tickets: set[str] = field(default_factory=lambda: set[str]())
    extra_tokens_by_ticket: dict[str, float] = field(default_factory=lambda: defaultdict(float))
    extra_duration_by_ticket: dict[str, float] = field(default_factory=lambda: defaultdict(float))
    fix_run_failures_by_combo: dict[ComboKey, set[str]] = field(default_factory=lambda: defaultdict(set))
    extra_tokens_by_combo: dict[ComboKey, float] = field(default_factory=lambda: defaultdict(float))
    extra_duration_by_combo: dict[ComboKey, float] = field(default_factory=lambda: defaultdict(float))
    unattributed: dict[str, UnattributedBucket] = field(
        default_factory=lambda: {
            "shared": UnattributedBucket(),
            "integration": UnattributedBucket(),
            "unknown": UnattributedBucket(),
        }
    )


def _ts(value: object) -> float | None:
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        return float(value)
    if isinstance(value, str):
        return timestamp(value)
    return None


def _in_window(ts: float | None, start: float | None, end: float) -> bool:
    if ts is None:
        return False
    if start is not None and ts < start:
        return False
    return ts < end


def _combo_of(row: sqlite3.Row) -> ComboKey:
    tool_raw = row["tool"]
    model_raw = row["model"]
    effort_raw = row["effort"]
    ultra_raw = row["ultracode"]
    tool = str(tool_raw) if isinstance(tool_raw, str) and tool_raw else None
    model = str(model_raw) if isinstance(model_raw, str) and model_raw else None
    effort = str(effort_raw) if isinstance(effort_raw, str) and effort_raw else None
    ultracode: bool | None = None if ultra_raw is None else bool(ultra_raw)
    return (tool, model, effort, ultracode)


def _new_tokens(row: sqlite3.Row) -> int | None:
    inp = row["input_tokens"]
    cw = row["cache_write_tokens"]
    out = row["output_tokens"]
    if inp is None or cw is None or out is None:
        return None
    return int(inp) + int(cw) + int(out)


def _run_duration(row: sqlite3.Row) -> float | None:
    r_start = row["started_at"]
    r_end = row["finished_at"]
    if isinstance(r_start, (int, float)) and isinstance(r_end, (int, float)) and r_end > r_start:
        return float(r_end) - float(r_start)
    return None


def has_review_findings(
    review_id: int,
    body: object,
    findings_by_review: dict[int, int],
) -> bool:
    """Return True if a review has structured findings or substantive items under a Findings heading."""
    if findings_by_review.get(review_id, 0) > 0:
        return True
    if isinstance(body, str) and body and has_findings_section_items(body):
        return True
    return False


def is_unflagged_blocked_review(
    verdict: object,
    review_id: int,
    body: object,
    findings_by_review: dict[int, int],
) -> bool:
    """Return True for a `blocked` review that contains no code review findings (e.g. CI runner issues)."""
    return verdict == "blocked" and not has_review_findings(review_id, body, findings_by_review)


def _extract_findings_section(markdown: str) -> str:
    """Return only the markdown text under a Findings/Issues heading, or empty string if none exists."""
    section_level: int | None = None
    out: list[str] = []
    for line in (markdown or "").splitlines():
        m = _HEADING_RE.match(line)
        if m:
            level = len(m.group(1))
            title = m.group(2).strip()
            if section_level is None:
                if _FINDINGS_SECTION_RE.match(title):
                    section_level = level
            elif level <= section_level:
                section_level = level if _FINDINGS_SECTION_RE.match(title) else None
            continue
        if section_level is not None:
            out.append(line)
    return "\n".join(out)


def _is_plausible_path(path: str, known_files: set[str] | None = None) -> bool:
    if not path or path.startswith(("http://", "https://", "//")):
        return False
    if known_files and path in known_files:
        return True
    if "/" in path:
        return True
    if "." in path:
        ext = path.rsplit(".", 1)[-1].lower()
        return ext in _CODE_EXTS
    return False


def _extract_file_lines(text: str, known_files: set[str] | None = None) -> dict[str, list[int]]:
    """Extract normalized `path -> [line_numbers]` pairs from markdown/log text."""
    out: dict[str, list[int]] = defaultdict(list)
    if not text:
        return out
    for m in _FILE_LINE_RE.finditer(text):
        start = m.start()
        if start >= 3 and text[start - 3 : start] == "://":
            continue
        raw_path = m.group(1)
        path = normalize_path(raw_path)
        if not _is_plausible_path(path, known_files):
            continue
        line_no = int(m.group(2))
        if line_no > 0 and line_no not in out[path]:
            out[path].append(line_no)
    return out


def _extract_backtick_paths(text: str, known_files: set[str]) -> list[str]:
    """Extract backticked file paths that match known changed files."""
    if not text or not known_files:
        return []
    found: list[str] = []
    for m in _BACKTICK_PATH_RE.finditer(text):
        path = normalize_path(m.group(1))
        if path in known_files and path not in found:
            found.append(path)
    return found


class _GitRepo:
    """Safe, cached git query helper for a single local repository."""

    def __init__(self, repo_path: str | None) -> None:
        self.repo_path = repo_path if repo_path and os.path.isdir(repo_path) else None
        self._parents_cache: dict[str, list[str] | None] = {}
        self._commit_files_cache: dict[str, set[str] | None] = {}
        self._rev_list_cache: dict[tuple[str, str, str, bool], set[str]] = {}
        self._blame_cache: dict[tuple[str, str, int], str | None] = {}

    @property
    def available(self) -> bool:
        return self.repo_path is not None

    def _run(self, *args: str) -> str | None:
        if self.repo_path is None:
            return None
        try:
            proc = subprocess.run(
                ["git", "-C", self.repo_path, *args],
                capture_output=True,
                text=True,
                timeout=_GIT_TIMEOUT_S,
                check=False,
            )
        except (OSError, subprocess.SubprocessError):
            return None
        if proc.returncode != 0:
            return None
        return proc.stdout

    def commit_parents(self, sha: str) -> list[str] | None:
        if not sha:
            return None
        if sha not in self._parents_cache:
            out = self._run("rev-list", "--parents", "-n", "1", sha)
            if out is None or not out.strip():
                self._parents_cache[sha] = None
            else:
                parts = out.strip().splitlines()[0].split()
                self._parents_cache[sha] = parts[1:] if parts else None
        return self._parents_cache[sha]

    def commit_exists(self, sha: str) -> bool:
        return self.commit_parents(sha) is not None

    def changed_files_of_commit(self, sha: str) -> set[str] | None:
        if not sha:
            return None
        if sha not in self._commit_files_cache:
            parents = self.commit_parents(sha)
            if parents is None:
                self._commit_files_cache[sha] = None
            elif parents:
                out = self._run("diff", "--name-only", parents[0], sha)
                self._commit_files_cache[sha] = (
                    {normalize_path(line) for line in out.splitlines() if line.strip()} if out is not None else None
                )
            else:
                out = self._run("diff-tree", "--no-commit-id", "--name-only", "-r", "--root", sha)
                self._commit_files_cache[sha] = (
                    {normalize_path(line) for line in out.splitlines() if line.strip()} if out is not None else None
                )
        return self._commit_files_cache[sha]

    def changed_files_for_pr(self, merge_sha: str, head_sha: str) -> set[str] | None:
        if merge_sha and self.commit_exists(merge_sha):
            return self.changed_files_of_commit(merge_sha)
        if head_sha and self.commit_exists(head_sha):
            return self.changed_files_of_commit(head_sha)
        return None

    def commits_for_pr(self, merge_sha: str, head_sha: str) -> set[str]:
        commits: set[str] = set()
        if merge_sha:
            parents = self.commit_parents(merge_sha)
            if parents is not None:
                if len(parents) >= 2:
                    commits |= self.rev_list(parents[0], merge_sha)
                else:
                    commits.add(merge_sha)
        if head_sha and self.commit_exists(head_sha):
            commits.add(head_sha)
        return commits

    def rev_list(
        self,
        base_sha: str,
        head_sha: str,
        mode: str = "all",
        *,
        first_parent: bool = False,
    ) -> set[str]:
        if not base_sha or not head_sha:
            return set()
        key = (base_sha, head_sha, mode, first_parent)
        if key not in self._rev_list_cache:
            args = ["rev-list"]
            if first_parent:
                args.append("--first-parent")
            if mode == "no-merges":
                args.append("--no-merges")
            elif mode == "merges":
                args.append("--merges")
            args.append(f"{base_sha}..{head_sha}")
            out = self._run(*args)
            self._rev_list_cache[key] = (
                {line.strip() for line in out.splitlines() if line.strip()} if out is not None else set()
            )
        return self._rev_list_cache[key]

    def blame_line(self, rev: str, path: str, line: int) -> str | None:
        if not rev or not path or line <= 0:
            return None
        key = (rev, path, line)
        if key not in self._blame_cache:
            out = self._run("blame", "--porcelain", "-L", f"{line},{line}", rev, "--", path)
            if out is None or not out.strip():
                self._blame_cache[key] = None
            else:
                first_tok = out.splitlines()[0].split()[0]
                self._blame_cache[key] = first_tok if re.fullmatch(r"[0-9a-f]{40}", first_tok) else None
        return self._blame_cache[key]


def _extract_review_targets(
    finding_rows: list[sqlite3.Row],
    body: str,
    summary: str,
    known_files: set[str],
) -> list[tuple[str, list[int]]]:
    """Return list of `(normalized_path, [line_numbers])` for a milestone rejection review."""
    findings_section = _extract_findings_section(body)
    section_lines = _extract_file_lines(findings_section, known_files) if findings_section else {}
    full_lines = _extract_file_lines(f"{body}\n{summary}", known_files)

    if finding_rows:
        out: list[tuple[str, list[int]]] = []
        for row in finding_rows:
            path = normalize_path(str(row["path"] or ""))
            lines = section_lines.get(path) or full_lines.get(path) or []
            out.append((path, list(lines)))
        return out

    # No structured review_findings rows (older reviews or source='check'): parse body/summary.
    preferred = section_lines or full_lines
    if preferred:
        return [(path, list(lines)) for path, lines in preferred.items()]

    # Fallback: backticked paths that match known changed files in this milestone.
    section_paths = _extract_backtick_paths(findings_section, known_files) if findings_section else []
    paths = section_paths or _extract_backtick_paths(f"{body}\n{summary}", known_files)
    if paths:
        return [(path, []) for path in paths]
    return [("", [])]


def _match_milestone_work_runs(
    ms_runs: list[sqlite3.Row],
    ms_reviews: list[sqlite3.Row],
    conflict_events: list[float],
    has_pr_conflict: bool,
    approve_review_ts: list[float] | None = None,
) -> tuple[dict[int, list[sqlite3.Row]], list[tuple[str, sqlite3.Row, bool]]]:
    """Match each milestone work run to either a rejection review id or an unreviewed cause.

    Returns:
      - `runs_by_review`: `review_id -> [work_run_rows]`
      - `other_runs`: list of `(bucket_kind, work_run_row, is_new_event)` where `bucket_kind` is
        `"integration"` or `"unknown"`, and `is_new_event` is False for `-unblock-` continuations.
    """
    runs_by_review: dict[int, list[sqlite3.Row]] = defaultdict(list)
    other_runs: list[tuple[str, sqlite3.Row, bool]] = []

    review_events: list[tuple[float, int]] = []
    for rev in ms_reviews:
        rev_ts = _ts(rev["rework_at"]) or _ts(rev["created_at"])
        if rev_ts is not None:
            review_events.append((rev_ts, int(rev["id"])))

    last_cause: tuple[str, int | None] | None = None  # ("review", rev_id) | ("integration", None) | ("unknown", None)

    for run in ms_runs:
        log_name = os.path.basename(str(run["log"] or ""))
        run_start = _ts(run["started_at"])

        if _CONFLICT_LOG_RE.search(log_name):
            other_runs.append(("integration", run, True))
            last_cause = ("integration", None)
            continue

        if _UNBLOCK_LOG_RE.search(log_name) and last_cause is not None:
            kind, rev_id = last_cause
            if kind == "review" and rev_id is not None:
                runs_by_review[rev_id].append(run)
            else:
                other_runs.append((kind, run, False))
            continue

        # Match the latest triggering event (conflict_rework, rejection review, or intervening approve)
        # at or before run_start.
        best_ts: float | None = None
        best_kind = "unknown"
        best_rev_id: int | None = None

        if run_start is not None:
            cutoff = run_start + 5.0
            for ev_ts in conflict_events:
                if ev_ts <= cutoff and (best_ts is None or ev_ts >= best_ts):
                    best_ts = ev_ts
                    best_kind = "integration"
                    best_rev_id = None
            for rev_ts, rev_id in review_events:
                if rev_ts <= cutoff and (best_ts is None or rev_ts >= best_ts):
                    best_ts = rev_ts
                    best_kind = "review"
                    best_rev_id = rev_id
            for app_ts in approve_review_ts or ():
                if app_ts <= cutoff and (best_ts is None or app_ts >= best_ts):
                    best_ts = app_ts
                    best_kind = "unknown"
                    best_rev_id = None

        if best_kind == "review" and best_rev_id is not None:
            runs_by_review[best_rev_id].append(run)
            last_cause = ("review", best_rev_id)
        elif best_kind == "integration":
            other_runs.append(("integration", run, True))
            last_cause = ("integration", None)
        elif has_pr_conflict and not ms_reviews:
            other_runs.append(("integration", run, True))
            last_cause = ("integration", None)
        else:
            other_runs.append(("unknown", run, True))
            last_cause = ("unknown", None)

    return runs_by_review, other_runs


def _fix_run_payload(run: sqlite3.Row, path: str) -> dict[str, Any]:
    tool, model, effort, ultracode = _combo_of(run)
    return {
        "kind": "fix_run",
        "fix_log": str(run["log"]),
        "tool": tool,
        "model": model,
        "effort": effort,
        "ultracode": ultracode,
        "path": path,
    }


def _match_prior_fix_run(
    path: str,
    blamed_commits: list[str],
    prior_fixes: list[tuple[sqlite3.Row, set[str], set[str], set[str]]],
) -> sqlite3.Row | None:
    """Match a review target to the responsible prior fix run.

    When `git blame` provides commit evidence (`blamed_commits`), only commit matches
    are accepted; path-based fallback (`fix_files`/`prev_paths`) is forbidden so lines
    introduced by base-branch merges or other child tickets are never misattributed.
    """
    if blamed_commits:
        for fix_run, _prev_paths, fix_commits, _fix_files in prior_fixes:
            if any(b in fix_commits for b in blamed_commits):
                return fix_run
        return None
    for fix_run, prev_paths, _fix_commits, fix_files in prior_fixes:
        if path in fix_files or path in prev_paths:
            return fix_run
    return None


def _compute_milestone_review_attributions(
    ms_gid: str,
    ms_reviews: list[sqlite3.Row],
    runs_by_review: dict[int, list[sqlite3.Row]],
    findings_by_review_rows: dict[int, list[sqlite3.Row]],
    child_prs: list[sqlite3.Row],
    git: _GitRepo,
    cached: dict[int, list[dict[str, Any]]],
) -> tuple[dict[int, list[dict[str, Any]]], dict[int, tuple[str, str, list[dict[str, Any]]]]]:
    """Compute attribution items for each rejection review of a milestone, using cache when present.

    Returns:
      - `all_attrs`: `review_id -> list[attribution_dict]`
      - `newly_computed`: `review_id -> (ms_gid, head_sha, list[attribution_dict])` to persist
    """
    all_attrs: dict[int, list[dict[str, Any]]] = {}
    newly_computed: dict[int, tuple[str, str, list[dict[str, Any]]]] = {}

    if all(int(rev["id"]) in cached for rev in ms_reviews):
        for rev in ms_reviews:
            rid = int(rev["id"])
            all_attrs[rid] = cached[rid]
        return all_attrs, newly_computed

    # Lazily resolve child PR changed files & commit sets from git.
    child_order: list[str] = []
    child_files: dict[str, set[str]] = defaultdict(set)
    child_commits: dict[str, set[str]] = defaultdict(set)
    child_merge_shas: set[str] = set()
    oldest_base_sha: str | None = None
    any_child_resolved = False

    if git.available:
        for pr in child_prs:
            cgid = str(pr["ticket_gid"])
            msha = str(pr["merge_sha"] or "")
            hsha = str(pr["head_sha"] or "")
            if msha:
                child_merge_shas.add(msha)
                if oldest_base_sha is None:
                    parents = git.commit_parents(msha)
                    if parents:
                        oldest_base_sha = parents[0]
            files = git.changed_files_for_pr(msha, hsha)
            if files is not None:
                any_child_resolved = True
                if cgid not in child_order:
                    child_order.append(cgid)
                child_files[cgid] |= files
                child_commits[cgid] |= git.commits_for_pr(msha, hsha)

    known_files: set[str] = set()
    for fset in child_files.values():
        known_files |= fset

    all_child_commits: set[str] = set()
    for cset in child_commits.values():
        all_child_commits |= cset

    # Track previous rejection reviews (and their fix runs) in chronological order.
    prev_reviews_info: list[tuple[str, set[str], list[sqlite3.Row]]] = []  # (head_sha, flagged_paths, fix_runs)

    for rev in ms_reviews:
        rid = int(rev["id"])
        head_sha = str(rev["head_sha"] or "")
        body = str(rev["body"] or "")
        summary = str(rev["summary"] or "")
        frows = findings_by_review_rows.get(rid, [])

        if rid in cached:
            attrs = cached[rid]
            all_attrs[rid] = attrs
            flagged_paths = {str(a.get("path") or "") for a in attrs if a.get("path")}
            prev_reviews_info.append((head_sha, flagged_paths, runs_by_review.get(rid, [])))
            continue

        # Identify base-branch merge commits (and all commits brought in by them) up to this review's head_sha.
        base_merge_commits: set[str] = set()
        base_merge_files: set[str] = set()
        if git.available and head_sha and oldest_base_sha and git.commit_exists(head_sha):
            for mc in git.rev_list(oldest_base_sha, head_sha, mode="merges", first_parent=True):
                if mc in child_merge_shas or mc in all_child_commits:
                    continue
                base_merge_commits.add(mc)
                mc_parents = git.commit_parents(mc)
                if mc_parents:
                    base_merge_commits |= git.rev_list(mc_parents[0], mc) - all_child_commits
                mc_files = git.changed_files_of_commit(mc)
                if mc_files:
                    base_merge_files |= mc_files

        review_known_files = known_files | base_merge_files
        targets = _extract_review_targets(frows, body, summary, review_known_files)

        # Precompute fix-run commits & touched files for prior rework rounds (first-parent only,
        # excluding child PR commits and base-branch merge commits).
        prior_fixes: list[tuple[sqlite3.Row, set[str], set[str], set[str]]] = []
        excluded_from_fix = all_child_commits | base_merge_commits
        for prev_head, prev_paths, fix_runs in reversed(prev_reviews_info):
            if not fix_runs:
                continue
            fix_run = fix_runs[-1]
            fix_commits: set[str] = set()
            fix_files: set[str] = set()
            if git.available and prev_head and head_sha and prev_head != head_sha:
                if git.commit_exists(prev_head) and git.commit_exists(head_sha):
                    for c in git.rev_list(prev_head, head_sha, mode="no-merges", first_parent=True):
                        if c not in excluded_from_fix:
                            fix_commits.add(c)
                            cfiles = git.changed_files_of_commit(c)
                            if cfiles:
                                fix_files |= cfiles
            prior_fixes.append((fix_run, prev_paths, fix_commits, fix_files))

        attrs: list[dict[str, Any]] = []
        flagged_paths: set[str] = set()

        for path, lines in targets:
            if path:
                flagged_paths.add(path)
            if not path:
                attrs.append({"kind": "unknown", "path": ""})
                continue

            # 1) Check if a prior milestone rework fix run created a new problem or under-fixed this path.
            blamed_commits: list[str] = []
            if git.available and head_sha and lines and git.commit_exists(head_sha):
                for ln in lines:
                    b = git.blame_line(head_sha, path, ln)
                    if b is not None and b not in blamed_commits:
                        blamed_commits.append(b)

            matched_fix = _match_prior_fix_run(path, blamed_commits, prior_fixes)
            if matched_fix is not None:
                attrs.append(_fix_run_payload(matched_fix, path))
                continue

            if not git.available or not any_child_resolved:
                attrs.append({"kind": "unknown", "path": path})
                continue

            # 2) Match against child PR changed files.
            matching_children = [cgid for cgid in child_order if path in child_files[cgid]]

            if len(matching_children) == 1:
                cgid = matching_children[0]
                if (
                    blamed_commits
                    and all(b in base_merge_commits and b not in child_commits[cgid] for b in blamed_commits)
                ):
                    attrs.append({"kind": "integration", "path": path})
                else:
                    attrs.append({"kind": "ticket", "ticket_gid": cgid, "path": path})
            elif len(matching_children) > 1:
                blamed_children: list[str] = []
                blamed_integration = False
                for b in blamed_commits:
                    hit_child = False
                    for cgid in matching_children:
                        if b in child_commits[cgid]:
                            if cgid not in blamed_children:
                                blamed_children.append(cgid)
                            hit_child = True
                    if not hit_child and b in base_merge_commits:
                        blamed_integration = True
                if blamed_children or blamed_integration:
                    for cgid in blamed_children:
                        attrs.append({"kind": "ticket", "ticket_gid": cgid, "path": path})
                    if blamed_integration:
                        attrs.append({"kind": "integration", "path": path})
                else:
                    attrs.append({"kind": "shared", "path": path})
            else:
                if path in base_merge_files or any(b in base_merge_commits for b in blamed_commits):
                    attrs.append({"kind": "integration", "path": path})
                else:
                    attrs.append({"kind": "unknown", "path": path})

        all_attrs[rid] = attrs
        newly_computed[rid] = (ms_gid, head_sha, attrs)
        prev_reviews_info.append((head_sha, flagged_paths, runs_by_review.get(rid, [])))

    return all_attrs, newly_computed


def _load_cached_attributions(con: sqlite3.Connection) -> dict[int, tuple[str, list[dict[str, Any]]]]:
    """Load persisted milestone review attributions matching ALGO_VERSION."""
    try:
        rows = con.execute(
            """SELECT review_id, head_sha, attributions_json
               FROM milestone_review_attributions
               WHERE algo_version = ?""",
            (ALGO_VERSION,),
        ).fetchall()
    except sqlite3.OperationalError:
        return {}
    out: dict[int, tuple[str, list[dict[str, Any]]]] = {}
    for row in rows:
        try:
            parsed = json.loads(str(row["attributions_json"] or "[]"))
        except json.JSONDecodeError:
            continue
        if isinstance(parsed, list):
            items: list[dict[str, Any]] = [
                cast(dict[str, Any], item) for item in cast(list[object], parsed) if isinstance(item, dict)
            ]
            out[int(row["review_id"])] = (
                str(row["head_sha"] or ""),
                items,
            )
    return out


def _persist_attributions(
    con: sqlite3.Connection,
    newly_computed: dict[int, tuple[str, str, list[dict[str, Any]]]],
) -> None:
    if not newly_computed:
        return
    computed_at = datetime.now(_UTC).isoformat()
    payload = [
        (rid, ms_gid, head_sha, json.dumps(attrs, ensure_ascii=False), ALGO_VERSION, computed_at)
        for rid, (ms_gid, head_sha, attrs) in newly_computed.items()
    ]
    try:
        con.executemany(
            """INSERT OR REPLACE INTO milestone_review_attributions(
                   review_id, ms_ticket_gid, head_sha, attributions_json, algo_version, computed_at
               ) VALUES(?, ?, ?, ?, ?, ?)""",
            payload,
        )
    except sqlite3.OperationalError:
        # Read-only DB or missing table: gracefully return computed results without failing.
        pass


def attribute_milestone_work(
    con: sqlite3.Connection,
    *,
    start: float | None,
    end: float,
    ms_work_runs: dict[str, list[sqlite3.Row]],
    findings_by_review: dict[int, int],
) -> MilestoneWorkAdjustment:
    """Attribute all milestone rejections and milestone work runs within the time window.

    Uses and populates `milestone_review_attributions` so git is only invoked once per review.
    """
    adj = MilestoneWorkAdjustment()

    # Collect all milestone tickets that have either a work run or a rejection review.
    ms_reviews_by_gid: dict[str, list[sqlite3.Row]] = defaultdict(list)
    ms_approves_by_gid: dict[str, list[float]] = defaultdict(list)
    for row in con.execute(
        """SELECT id, pr_url, ticket_gid, head_sha, verdict, summary, body, source, manual, created_at, rework_at
           FROM reviews
           WHERE ticket_gid LIKE 'ms:%'
           ORDER BY id"""
    ):
        gid = str(row["ticket_gid"])
        if not is_milestone_gid(gid):
            continue
        verdict = str(row["verdict"] or "")
        rid = int(row["id"])
        if verdict == "approve":
            app_ts = _ts(row["created_at"])
            if app_ts is not None:
                ms_approves_by_gid[gid].append(app_ts)
        elif verdict == "changes" or (
            verdict == "blocked" and not is_unflagged_blocked_review(verdict, rid, row["body"], findings_by_review)
        ):
            ms_reviews_by_gid[gid].append(row)

    ms_gids = sorted(set(ms_work_runs.keys()) | set(ms_reviews_by_gid.keys()))
    if not ms_gids:
        return adj

    ms_with_active_runs: set[str] = {
        str(r["ticket_gid"])
        for r in con.execute(
            """SELECT DISTINCT ticket_gid FROM metric_agent_runs
               WHERE kind = 'work' AND ticket_gid LIKE 'ms:%'
                 AND (finished_at IS NULL OR finished_at <= 0)"""
        )
    }

    # Load repo paths, findings rows for milestone reviews, conflict events, and milestone PR conflict flags.
    repo_paths: dict[str, str] = {
        str(r["name"]): str(r["path"])
        for r in con.execute("SELECT name, path FROM repos WHERE path IS NOT NULL")
    }
    findings_by_review_rows: dict[int, list[sqlite3.Row]] = defaultdict(list)
    for row in con.execute(
        """SELECT f.review_id, f.path, f.symbol, f.summary
           FROM review_findings f
           JOIN reviews r ON r.id = f.review_id
           WHERE r.ticket_gid LIKE 'ms:%'
           ORDER BY f.id"""
    ):
        findings_by_review_rows[int(row["review_id"])].append(row)

    conflict_events_by_ms: dict[str, list[float]] = defaultdict(list)
    for row in con.execute(
        "SELECT ticket_gid, ts FROM events WHERE kind = 'conflict_rework' AND ticket_gid LIKE 'ms:%' ORDER BY id"
    ):
        ev_ts = _ts(row["ts"])
        if ev_ts is not None:
            conflict_events_by_ms[str(row["ticket_gid"])].append(ev_ts)

    ms_has_conflict: set[str] = {
        str(r["ticket_gid"])
        for r in con.execute(
            "SELECT DISTINCT ticket_gid FROM prs WHERE ticket_gid LIKE 'ms:%' AND conflict_sha IS NOT NULL"
        )
    }

    cached_raw = _load_cached_attributions(con)
    git_repos: dict[str, _GitRepo] = {}
    all_newly_computed: dict[int, tuple[str, str, list[dict[str, Any]]]] = {}

    for ms_gid in ms_gids:
        ms_reviews = ms_reviews_by_gid.get(ms_gid, [])
        ms_runs = ms_work_runs.get(ms_gid, [])
        runs_by_review, other_runs = _match_milestone_work_runs(
            ms_runs,
            ms_reviews,
            conflict_events_by_ms.get(ms_gid, []),
            ms_gid in ms_has_conflict,
            ms_approves_by_gid.get(ms_gid, []),
        )

        # Unreviewed milestone runs (conflict / unknown)
        for bucket_kind, run, is_new_event in other_runs:
            run_fin = _ts(run["finished_at"])
            if not _in_window(run_fin, start, end):
                continue
            bucket = adj.unattributed[bucket_kind]
            if is_new_event:
                bucket.count += 1
            tok = _new_tokens(run)
            if tok is not None:
                bucket.new_tokens += float(tok)
            dur = _run_duration(run)
            if dur is not None:
                bucket.duration_s += dur

        if not ms_reviews:
            continue

        # Build per-milestone cache view (valid only when head_sha matches).
        ms_cached: dict[int, list[dict[str, Any]]] = {}
        for rev in ms_reviews:
            rid = int(rev["id"])
            entry = cached_raw.get(rid)
            if entry is not None and entry[0] == str(rev["head_sha"] or ""):
                ms_cached[rid] = entry[1]

        parent_gid, repo = parse_milestone_gid(ms_gid)
        ms_branch = milestone_branch(parent_gid)

        # Only fetch child PRs and git repo if at least one review is uncached.
        child_prs: list[sqlite3.Row] = []
        if len(ms_cached) < len(ms_reviews):
            child_prs = con.execute(
                """SELECT url, ticket_gid, number, head_sha, merge_sha, merged_at
                   FROM prs
                   WHERE repo = ?
                     AND state = 'MERGED'
                     AND ticket_gid IS NOT NULL
                     AND ticket_gid NOT LIKE 'ms:%'
                     AND (base = ? OR (base IS NULL AND ticket_gid IN (SELECT gid FROM tickets WHERE parent_gid = ?)))
                   ORDER BY merged_at IS NULL, merged_at, number""",
                (repo, ms_branch, parent_gid),
            ).fetchall()

        if repo not in git_repos:
            git_repos[repo] = _GitRepo(repo_paths.get(repo))

        attrs_by_rev, newly = _compute_milestone_review_attributions(
            ms_gid,
            ms_reviews,
            runs_by_review,
            findings_by_review_rows,
            child_prs,
            git_repos[repo],
            ms_cached,
        )
        if ms_gid not in ms_with_active_runs:
            all_newly_computed.update(newly)

        # Apply failures and split rework costs for each milestone rejection review.
        for rev in ms_reviews:
            rid = int(rev["id"])
            rev_ts = _ts(rev["created_at"]) or _ts(rev["rework_at"])
            attrs = attrs_by_rev.get(rid) or [{"kind": "unknown", "path": ""}]

            ticket_targets: list[str] = []
            fix_targets: list[tuple[str, ComboKey]] = []
            unattr_targets: list[str] = []

            for a in attrs:
                kind = str(a.get("kind") or "unknown")
                if kind == "ticket":
                    tgid = str(a.get("ticket_gid") or "")
                    if tgid and tgid not in ticket_targets:
                        ticket_targets.append(tgid)
                elif kind == "fix_run":
                    fix_log = str(a.get("fix_log") or "")
                    combo: ComboKey = (
                        str(a["tool"]) if isinstance(a.get("tool"), str) and a.get("tool") else None,
                        str(a["model"]) if isinstance(a.get("model"), str) and a.get("model") else None,
                        str(a["effort"]) if isinstance(a.get("effort"), str) and a.get("effort") else None,
                        None if a.get("ultracode") is None else bool(a.get("ultracode")),
                    )
                    item = (fix_log, combo)
                    if fix_log and item not in fix_targets:
                        fix_targets.append(item)
                elif kind in ("shared", "integration", "unknown"):
                    if kind not in unattr_targets:
                        unattr_targets.append(kind)
                else:
                    if "unknown" not in unattr_targets:
                        unattr_targets.append("unknown")

            if not ticket_targets and not fix_targets and not unattr_targets:
                unattr_targets.append("unknown")

            # Record failures.
            if rev_ts is None or rev_ts < end:
                for tgid in ticket_targets:
                    adj.failed_tickets.add(tgid)
            if _in_window(rev_ts, start, end):
                for fix_log, combo in fix_targets:
                    adj.fix_run_failures_by_combo[combo].add(fix_log)
                for uk in unattr_targets:
                    adj.unattributed[uk].count += 1

            # Split rework run cost equally across all distinct targets of this review.
            total_targets = len(ticket_targets) + len(fix_targets) + len(unattr_targets)
            for run in runs_by_review.get(rid, ()):
                run_fin = _ts(run["finished_at"])
                tok = _new_tokens(run)
                dur = _run_duration(run)
                tok_share = (float(tok) / total_targets) if tok is not None else None
                dur_share = (dur / total_targets) if dur is not None else None

                if run_fin is None or run_fin < end:
                    for tgid in ticket_targets:
                        if tok_share is not None:
                            adj.extra_tokens_by_ticket[tgid] += tok_share
                        if dur_share is not None:
                            adj.extra_duration_by_ticket[tgid] += dur_share

                if _in_window(run_fin, start, end):
                    for _fix_log, combo in fix_targets:
                        if tok_share is not None:
                            adj.extra_tokens_by_combo[combo] += tok_share
                        if dur_share is not None:
                            adj.extra_duration_by_combo[combo] += dur_share
                    for uk in unattr_targets:
                        if tok_share is not None:
                            adj.unattributed[uk].new_tokens += tok_share
                        if dur_share is not None:
                            adj.unattributed[uk].duration_s += dur_share

    _persist_attributions(con, all_newly_computed)
    return adj
