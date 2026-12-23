#!/usr/bin/env python3
"""Run Python unittest files in parallel using Longest Processing Time first (LPT) scheduling."""
from __future__ import annotations

import argparse
import ast
import os
import re
import subprocess
import sys
import time
from collections.abc import Sequence
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TESTS_DIR = ROOT / "tests"

# Ordered slowest-first from measured durations so tail files start immediately.
SLOW_FIRST = (
    "test_notion_milestone.py",
    "test_worktree_dev.py",
    "test_update.py",
    "test_http_api.py",
    "test_notion_write.py",
    "test_notion.py",
    "test_notion_membership.py",
    "test_install.py",
    "test_cleanup_docker.py",
    "test_ticket_write.py",
    "test_checks.py",
    "test_antigravity.py",
    "test_mode.py",
    "test_milestone.py",
    "test_dispatch.py",
    "test_agents.py",
    "test_storage.py",
    "test_lan.py",
    "test_codex_usage.py",
    "test_guide.py",
    "test_agent_login.py",
    "test_tick.py",
    "test_metrics_ci.py",
    "test_metrics.py",
    "test_docker.py",
    "test_config.py",
    "test_secrets.py",
    "test_asana_connect.py",
    "test_chat_attach.py",
    "test_devserver.py",
)
_RANK = {name: i for i, name in enumerate(SLOW_FIRST)}
_RAN_RE = re.compile(r"^Ran (\d+) tests? in ", re.MULTILINE)

_STATIC_FILE_TESTS: dict[str, tuple[str, ...]] = {
    "tests/docker_update_integration.py": ("test_verify_release.py", "test_docker_update_manager.py"),
    "docs/guide.md": ("test_guide.py",),
    "prompts/automation_gardener.md": ("test_gardener.py",),
    "prompts/automation_review.md": ("test_review_findings.py", "test_tick.py"),
    "prompts/work_brief.md": ("test_guide.py", "test_ticket_write.py", "test_dispatch.py", "test_owner_name.py"),
    "prompts/chat.md": ("test_guide.py", "test_ticket_write.py", "test_dispatch.py", "test_owner_name.py"),
    "prompts/rework_brief.md": ("test_guide.py", "test_ticket_write.py", "test_dispatch.py", "test_owner_name.py"),
    "prompts/conflict_brief.md": ("test_guide.py", "test_ticket_write.py", "test_dispatch.py", "test_owner_name.py"),
    "prompts/unblock_brief.md": ("test_guide.py", "test_ticket_write.py", "test_dispatch.py", "test_owner_name.py"),
    "prompts/routine_builder.md": ("test_routine_builder.py", "test_routines.py"),
    "prompts/routine_run.md": ("test_routine_builder.py", "test_routines.py"),
    ".github/workflows/test.yml": ("test_verify_release.py",),
    ".github/workflows/release.yml": ("test_verify_release.py",),
    "scripts/oss-check.sh": ("test_oss_check.py",),
    "scripts/export-public.sh": ("test_oss_check.py",),
    "tests/golden/compute_stage.json": ("test_property_golden_stage.py",),
    "tests/golden/milestone_stage.json": ("test_property_golden_stage.py",),
    "tests/golden/config_validation.json": ("test_property_golden_config_schedule.py",),
    "tests/golden/routine_schedule.json": ("test_property_golden_config_schedule.py",),
}


def discover_test_files(tests_dir: Path = TESTS_DIR) -> list[Path]:
    return sorted(tests_dir.glob("test_*.py"), key=lambda p: p.name)


def order_files(paths: list[Path]) -> list[Path]:
    """Schedule known slow files first (LPT), then remaining files largest-first."""
    return sorted(
        paths,
        key=lambda p: (
            0 if p.name in _RANK else 1,
            _RANK.get(p.name, 0),
            -p.stat().st_size,
            p.name,
        ),
    )


def worker_count() -> int:
    raw = os.environ.get("TP_TEST_WORKERS")
    if raw:
        return max(1, int(raw))
    return max(2, os.cpu_count() or 4)


def _run_git(root: Path, args: Sequence[str]) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["git", *args],
        cwd=root,
        capture_output=True,
        text=True,
    )


def detect_base_ref(root: Path = ROOT) -> str | None:
    """Return the closest merge-base with HEAD across milestone/staging/main refs."""
    if _run_git(root, ["rev-parse", "--verify", "HEAD"]).returncode != 0:
        return None

    candidates: list[tuple[int, str]] = []
    ms_proc = _run_git(root, ["for-each-ref", "--format=%(refname:short)", "refs/remotes/origin/milestone"])
    if ms_proc.returncode == 0:
        for ref in ms_proc.stdout.splitlines():
            ref = ref.strip()
            if ref:
                candidates.append((0, ref))
    candidates.extend([
        (1, "origin/staging"),
        (2, "staging"),
        (3, "origin/main"),
        (4, "main"),
    ])

    best: tuple[int, int, str] | None = None
    for prio, ref in candidates:
        if _run_git(root, ["rev-parse", "--verify", "--quiet", ref]).returncode != 0:
            continue
        mb_proc = _run_git(root, ["merge-base", ref, "HEAD"])
        if mb_proc.returncode != 0:
            continue
        mb = mb_proc.stdout.strip()
        if not mb:
            continue
        cnt_proc = _run_git(root, ["rev-list", "--count", f"{mb}..HEAD"])
        if cnt_proc.returncode != 0:
            continue
        try:
            dist = int(cnt_proc.stdout.strip())
        except ValueError:
            continue
        key = (dist, prio, mb)
        if best is None or key < best:
            best = key

    if best is not None:
        return best[2]
    return "HEAD"


def changed_files(root: Path = ROOT, base: str | None = None) -> list[str]:
    """Return sorted repo-relative paths changed since base (plus untracked non-ignored files)."""
    ref: str | None
    if base is not None:
        if _run_git(root, ["rev-parse", "--verify", "--quiet", base]).returncode != 0:
            raise ValueError(f"Invalid base ref: {base}")
        mb_proc = _run_git(root, ["merge-base", base, "HEAD"])
        ref = mb_proc.stdout.strip() if mb_proc.returncode == 0 and mb_proc.stdout.strip() else base
    else:
        ref = detect_base_ref(root)
        if ref is None:
            raise RuntimeError("Could not determine git base ref (not a git repo or no HEAD commit)")

    diff_proc = _run_git(root, ["diff", "--name-only", ref])
    if diff_proc.returncode != 0:
        raise RuntimeError(diff_proc.stderr.strip() or f"git diff failed for {ref}")
    untracked_proc = _run_git(root, ["ls-files", "--others", "--exclude-standard"])
    if untracked_proc.returncode != 0:
        raise RuntimeError(untracked_proc.stderr.strip() or "git ls-files failed")

    paths: set[str] = set()
    for line in diff_proc.stdout.splitlines() + untracked_proc.stdout.splitlines():
        norm = line.strip().replace("\\", "/")
        if norm:
            paths.add(norm)
    return sorted(paths)


def extract_imported_modules(py_file: Path) -> set[str]:
    """Extract imported `ticket_pilot.*` module names (and `_fast_db`, `_prop`) from a test file."""
    source = py_file.read_text(encoding="utf-8")
    tree = ast.parse(source, str(py_file))
    mods: set[str] = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            for alias in node.names:
                name = alias.name
                if name in ("_fast_db", "_prop") or name == "ticket_pilot" or name.startswith("ticket_pilot."):
                    mods.add(name)
        elif isinstance(node, ast.ImportFrom) and node.module:
            mod = node.module
            if mod in ("_fast_db", "_prop"):
                mods.add(mod)
            elif mod == "ticket_pilot":
                for alias in node.names:
                    mods.add(f"ticket_pilot.{alias.name}")
            elif mod.startswith("ticket_pilot."):
                mods.add(mod)
                for alias in node.names:
                    mods.add(f"{mod}.{alias.name}")
    return mods


def _matches_stem(test_name: str, stem: str) -> bool:
    return test_name == f"test_{stem}.py" or test_name.startswith(f"test_{stem}_")


def select_changed_tests(
    changed: Sequence[str],
    all_tests: Sequence[Path],
    root: Path = ROOT,
) -> list[Path]:
    """Select test files impacted by `changed` paths, always including test_repo_invariants.py."""
    del root  # kept in signature for caller symmetry/future config hooks
    by_name: dict[str, Path] = {p.name: p for p in all_tests}
    selected: set[Path] = set()
    if "test_repo_invariants.py" in by_name:
        selected.add(by_name["test_repo_invariants.py"])

    imports_cache: dict[str, set[str]] = {}

    def imports_of(path: Path) -> set[str]:
        cached = imports_cache.get(path.name)
        if cached is None:
            cached = extract_imported_modules(path)
            imports_cache[path.name] = cached
        return cached

    def add_names(names: Sequence[str]) -> None:
        for name in names:
            if name in by_name:
                selected.add(by_name[name])

    for raw in changed:
        norm = raw.replace("\\", "/")
        if norm in _STATIC_FILE_TESTS:
            add_names(_STATIC_FILE_TESTS[norm])
            continue

        if norm == "tests/_fast_db.py":
            for tp in all_tests:
                if "_fast_db" in imports_of(tp):
                    selected.add(tp)
            continue

        if norm == "tests/_prop.py":
            for tp in all_tests:
                if "_prop" in imports_of(tp):
                    selected.add(tp)
            continue

        if norm.startswith("tests/") and norm.endswith(".py"):
            name = Path(norm).name
            if name.startswith("test_") and name in by_name:
                selected.add(by_name[name])
            continue

        if norm.startswith("ticket_pilot/") and norm.endswith(".py"):
            rel_no_ext = norm[len("ticket_pilot/") : -3]
            parts = rel_no_ext.split("/")
            mod_name = "ticket_pilot." + ".".join(parts)
            candidate_mods: set[str] = {mod_name}
            if len(parts) > 1:
                candidate_mods.add("ticket_pilot." + ".".join(parts[:-1]))
            if parts[0] == "http_api":
                candidate_mods.update({"ticket_pilot.server", "ticket_pilot.http_api"})
            stem = parts[-1]
            for tp in all_tests:
                if (imports_of(tp) & candidate_mods) or (stem != "__init__" and _matches_stem(tp.name, stem)):
                    selected.add(tp)
            continue

        if norm.startswith("scripts/") and norm.endswith(".py"):
            stem = Path(norm).stem
            for tp in all_tests:
                if _matches_stem(tp.name, stem):
                    selected.add(tp)
            continue

        if norm.startswith("docker/"):
            add_names(("test_docker.py", "test_mode.py", "test_cleanup_docker.py"))

    return order_files(list(selected))


def run_one(filename: str) -> tuple[str, int, float, str, int]:
    t0 = time.monotonic()
    proc = subprocess.run(
        [sys.executable, "-m", "unittest", "discover", "tests", "-p", filename],
        cwd=ROOT,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    dt = time.monotonic() - t0
    matches = _RAN_RE.findall(proc.stdout)
    count = sum(int(m) for m in matches)
    return filename, proc.returncode, dt, proc.stdout, count


def parse_args(argv: Sequence[str] | None = None) -> argparse.Namespace:
    ap = argparse.ArgumentParser(description="Run Python unittest files in parallel.")
    ap.add_argument(
        "--changed",
        action="store_true",
        help="Run only tests affected by git diff since base (plus test_repo_invariants.py).",
    )
    ap.add_argument(
        "--base",
        help="Base git ref for --changed (default: auto-detect closest merge-base).",
    )
    return ap.parse_args(list(argv) if argv is not None else None)


def main(argv: Sequence[str] | None = None) -> int:
    args = parse_args(argv)
    all_files = discover_test_files()
    if args.changed:
        try:
            changed = changed_files(ROOT, base=args.base)
        except ValueError as exc:
            print(f"Error: {exc}", file=sys.stderr)
            return 2
        except RuntimeError as exc:
            print(f"Warning: {exc}; falling back to all tests", file=sys.stderr)
            files = order_files(all_files)
        else:
            files = select_changed_tests(changed, all_files, ROOT)
            print(
                f"Changed mode: selected {len(files)} of {len(all_files)} test files "
                f"({len(changed)} changed paths)",
                flush=True,
            )
    else:
        files = order_files(all_files)

    workers = min(worker_count(), len(files)) if files else 1
    t_all = time.monotonic()
    failures: list[tuple[str, int, str]] = []
    total_tests = 0

    with ThreadPoolExecutor(max_workers=workers) as pool:
        futures = [pool.submit(run_one, path.name) for path in files]
        for fut in as_completed(futures):
            name, rc, dt, out, count = fut.result()
            total_tests += count
            if rc == 0:
                print(f"{name}: {dt:.2f}s ({count} tests)", flush=True)
            else:
                print(f"FAIL {name}: {dt:.2f}s (exit {rc})", flush=True)
                failures.append((name, rc, out))

    wall = time.monotonic() - t_all
    print(f"Ran {total_tests} tests across {len(files)} files in {wall:.2f}s ({workers} workers)", flush=True)
    for name, rc, out in sorted(failures):
        print(f"\n=== {name} (exit {rc}) ===", flush=True)
        print(out, end="" if out.endswith("\n") else "\n", flush=True)
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
