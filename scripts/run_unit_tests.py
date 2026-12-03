#!/usr/bin/env python3
"""Run Python unittest files in parallel using Longest Processing Time first (LPT) scheduling."""
from __future__ import annotations

import os
import re
import subprocess
import sys
import time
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
    "test_architecture_map.py",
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


def main() -> int:
    files = order_files(discover_test_files())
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
