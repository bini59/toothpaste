"""Cached SQLite database byte snapshots for fast per-test seeding."""
import functools
import tempfile
from pathlib import Path
from unittest import mock

import os
from ticket_pilot import config
from ticket_pilot import runtime
from ticket_pilot.storage import config_io
from ticket_pilot.storage import db as storage_db
from ticket_pilot.storage import connection


@functools.lru_cache(maxsize=1)
def empty_db_bytes() -> bytes:
    """Create and schema-initialize a fresh empty tp.db once per process."""
    with tempfile.TemporaryDirectory() as tmpdir:
        tmp = Path(tmpdir)
        db_path = tmp / "tp.db"
        with mock.patch.object(runtime, "DB_PATH", db_path), \
                mock.patch.object(runtime, "CONFIG", tmp / "no-config"), \
                mock.patch.object(connection, "_main_connections", {}):
            config_io.config_cache_clear()
            try:
                con = storage_db.db()
                connection.close_db(con)
            finally:
                config_io.config_cache_clear()
        return db_path.read_bytes()


def seed_empty_db(path: Path) -> Path:
    """Write a pre-initialized empty tp.db snapshot to path."""
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(empty_db_bytes())
    return path


@functools.lru_cache(maxsize=1)
def lan_db_bytes() -> bytes:
    """Create a fresh tp.db pre-seeded with LanTest's global lan_share and owner_name settings."""
    with tempfile.TemporaryDirectory() as tmpdir:
        tmp = Path(tmpdir)
        db_path = seed_empty_db(tmp / "tp.db")
        with mock.patch.object(runtime, "DB_PATH", db_path), \
                mock.patch.object(connection, "_main_connections", {}), \
                mock.patch.object(config, "backup_dir", lambda: tmp / "backups"):
            config_io.config_cache_clear()
            try:
                config.update("global", {"lan_share": {"enabled": True, "org": "example-org"}, "owner_name": "Owner"},
                              actor="cli")
                con = connection._main_connections.get(os.getpid())
                if con is not None:
                    connection.close_db(con)
            finally:
                config_io.config_cache_clear()
        return db_path.read_bytes()


def seed_lan_db(path: Path) -> Path:
    """Write a pre-initialized tp.db snapshot with LanTest global config to path."""
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(lan_db_bytes())
    return path
