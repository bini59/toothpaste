"""Shared CLI helpers: error logging, Docker guard, and milestone/config formatting utilities."""
from __future__ import annotations

import argparse
import functools
import json
import sqlite3
import sys
import traceback
from collections.abc import Callable, Iterable, Mapping
from typing import Any, Protocol

from . import mode
from .domain import parse_notion_milestone_key, parse_notion_page_id
from .runtime import DOCKER_OFF, docker
from .storage.db import db
from .storage.records import event  # pyright: ignore[reportUnknownVariableType]


class Subparsers(Protocol):
    def add_parser(self, name: str, **kwargs: Any) -> argparse.ArgumentParser: ...


def action(fn: Callable[[argparse.Namespace], Any]) -> Callable[[argparse.Namespace], Any]:
    return fn


def log_errors(fn: Callable[[argparse.Namespace], Any]) -> Callable[[argparse.Namespace], Any]:
    @functools.wraps(fn)
    def wrap(*a: Any, **k: Any) -> Any:
        try:
            return fn(*a, **k)
        except SystemExit:
            raise
        except Exception as e:  # noqa: BLE001
            traceback.print_exc()
            try:
                con = db()
                con.rollback()
                event(con, "error", f"{getattr(fn, '__name__', 'cmd')}: {e}")
                con.commit()
            except Exception:  # noqa: BLE001
                pass
            sys.exit(2)

    return wrap


def not_docker(fn: Callable[[argparse.Namespace], Any]) -> Callable[[argparse.Namespace], Any]:
    """tp setup / migrate / update install on the host (launchd, systemd, the checkout): off in Docker mode."""

    def wrap(a: argparse.Namespace) -> Any:
        if docker():
            sys.exit(f"{DOCKER_OFF}. 업데이트는 호스트에서: git pull && (cd docker && docker compose up -d --build)")
        if mode.current() == "docker":  # pyright: ignore[reportUnknownMemberType]  # switched with tp mode docker: launchd would start a second tick on the 444 DB
            sys.exit("Docker로 전환돼 있어요 (tp mode docker). 업데이트: git pull && (cd docker && docker compose up -d --build); "
                     "호스트로 되돌리기: bin/tp mode host --apply")
        return fn(a)

    return wrap


def milestone_parent_gid(con: sqlite3.Connection, ref: str) -> str | None:
    if page_id := parse_notion_page_id(ref):
        return f"notion:{page_id}"
    text = (ref or "").strip()
    if not text:
        return None
    if ms := parse_notion_milestone_key(text):
        return f"notion:{ms[0]}"
    mapped = con.execute("SELECT gid FROM notion_ticket_keys WHERE lower(key)=lower(?)", (text,)).fetchone()
    if mapped:
        return str(mapped["gid"])
    if text[:3].upper() == "AS-" and text[3:].isdigit():
        return text[3:]
    if text.isdigit():
        return text
    if text.lower().startswith("gh:"):
        row = con.execute(
            "SELECT parent_gid FROM tickets WHERE lower(parent_gid)=lower(?) AND (gid LIKE 'ms:%' OR in_milestone=1) LIMIT 1",
            (text,),
        ).fetchone()
        return str(row["parent_gid"]) if row else text
    return None


def print_changes(ch: Iterable[Mapping[str, Any]]) -> None:
    changes = list(ch)
    for c in changes:
        old_j = json.dumps(c["old"], ensure_ascii=False)
        new_j = json.dumps(c["new"], ensure_ascii=False)
        print(f"{c['scope']}  {c['key']}: {old_j} -> {new_j}")
    print(f"({len(changes)}개 바뀜)" if changes else "바뀐 것 없음")
