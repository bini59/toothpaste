"""Compatibility shim for pre-v0.5.42 host Docker update managers (TOOTHPASTE-331).

v0.5.41's host-side `docker_update_manager.py` runs `PREFLIGHT` and `PROBE`
inside the target container via `docker exec` and imports `DATA`, `DB_PATH`,
`db`, and `close_db` from `ticket_pilot.core`. Keep internal callers on
`ticket_pilot.runtime` and `ticket_pilot.storage.*`; do not add new internal
dependencies on this module.
"""
from __future__ import annotations

from .runtime import DATA, DB_PATH
from .storage.connection import close_db
from .storage.db import db

__all__ = ["DATA", "DB_PATH", "close_db", "db"]
