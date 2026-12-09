"""Cross-process background maintenance lock and polling helpers."""
from __future__ import annotations

import fcntl
import time
from collections.abc import Generator
from contextlib import contextmanager
from typing import IO

from . import runtime

MAINTENANCE_WAIT_S = 15.0
MAINTENANCE_POLL_S = 0.2


@contextmanager
def _maintenance_lock(mode: str = "a") -> Generator[IO[str] | None, None, None]:
    runtime.DATA.mkdir(parents=True, exist_ok=True)
    with (runtime.DATA / "maintenance.lock").open(mode) as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            yield None
        else:
            yield lock


def maintenance_running() -> bool:
    try:
        with _maintenance_lock("r") as lock:
            return lock is None
    except FileNotFoundError:
        return False


def wait_maintenance(timeout: float = MAINTENANCE_WAIT_S, poll: float = MAINTENANCE_POLL_S) -> bool:
    """Wait up to `timeout` seconds for detached background maintenance (`DATA/maintenance.lock`) to finish.
    Returns True when maintenance is not running, False if it is still running after `timeout`."""
    if not maintenance_running():
        return True
    deadline = time.monotonic() + max(0.0, timeout)
    while True:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            return not maintenance_running()
        time.sleep(min(poll, remaining))
        if not maintenance_running():
            return True
