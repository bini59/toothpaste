"""Automated Backend<->Frontend & Desktop(tp-core) API contract tests (TOOTHPASTE-300, TOOTHPASTE-541)."""
from __future__ import annotations

import ast
import http.client
import inspect
import json
import os
import re
import tempfile
import textwrap
import threading
import unittest
from contextlib import closing
from dataclasses import dataclass
from enum import StrEnum
from http.server import ThreadingHTTPServer
from pathlib import Path
from unittest import mock

import _fast_db
from ticket_pilot import chat, config, deploy, domain, milestone, pipeline, review_findings, server
from ticket_pilot import runtime
from ticket_pilot.storage import config_io
from ticket_pilot.storage import db as storage_db
from ticket_pilot.gardener import common as gardener_common
from ticket_pilot.http_api import connections, operations, routes
from ticket_pilot.storage import connection

ROOT = Path(__file__).resolve().parent.parent
TYPES_TS = ROOT / "web" / "src" / "types.ts"
CHAT_TYPES_TS = ROOT / "web" / "src" / "views" / "chat" / "types.ts"
TIMELINE_TSX = ROOT / "web" / "src" / "views" / "blocked" / "Timeline.tsx"
LIB_TS = ROOT / "web" / "src" / "lib.ts"
STAGE_BADGE_TSX = ROOT / "web" / "src" / "components" / "StageBadge.tsx"

TP_CORE_SRC = ROOT / "desktop" / "crates" / "tp-core" / "src"
TP_DESKTOP_SRC = ROOT / "desktop" / "crates" / "tp-desktop" / "src"
TP_CORE_TYPES_RS = TP_CORE_SRC / "types.rs"
TP_CORE_BOARD_RS = TP_CORE_SRC / "board.rs"
TP_CORE_MONITORING_RS = TP_CORE_SRC / "monitoring.rs"
TP_CORE_RELEASE_RS = TP_CORE_SRC / "release.rs"
TP_CORE_AUTOMATIONS_RS = TP_CORE_SRC / "automations.rs"
TP_CORE_GARDENER_RS = TP_CORE_SRC / "gardener.rs"
TP_CORE_SETTINGS_RS = TP_CORE_SRC / "settings.rs"
TP_CORE_CLIENT_RS = TP_CORE_SRC / "client.rs"
TP_DESKTOP_START_VIEW_RS = TP_DESKTOP_SRC / "start_update_view.rs"


def _strip_ts_comments(source: str) -> str:
    """Remove // and /* ... */ comments while keeping string literals intact."""
    out: list[str] = []
    i = 0
    n = len(source)
    in_str: str | None = None
    while i < n:
        ch = source[i]
        if in_str is not None:
            out.append(ch)
            if ch == "\\" and i + 1 < n:
                out.append(source[i + 1])
                i += 2
                continue
            if ch == in_str:
                in_str = None
            i += 1
            continue
        if ch in ('"', "'", "`"):
            in_str = ch
            out.append(ch)
            i += 1
            continue
        if ch == "/" and i + 1 < n:
            nxt = source[i + 1]
            if nxt == "/":
                while i < n and source[i] != "\n":
                    i += 1
                continue
            if nxt == "*":
                end = source.find("*/", i + 2)
                if end == -1:
                    break
                i = end + 2
                continue
        out.append(ch)
        i += 1
    return "".join(out)


def _find_matching(text: str, start: int, open_ch: str, close_ch: str) -> int:
    depth = 0
    in_str: str | None = None
    i = start
    n = len(text)
    while i < n:
        ch = text[i]
        if in_str is not None:
            if ch == "\\" and i + 1 < n:
                i += 2
                continue
            if ch == in_str:
                in_str = None
            i += 1
            continue
        if ch in ('"', "'", "`"):
            in_str = ch
        elif ch == open_ch:
            depth += 1
        elif ch == close_ch:
            depth -= 1
            if depth == 0:
                return i
        i += 1
    raise ValueError(f"Unmatched {open_ch} at offset {start}")


def _split_top_level(expr: str, seps: tuple[str, ...]) -> list[str]:
    parts: list[str] = []
    buf: list[str] = []
    paren = brace = bracket = angle = 0
    in_str: str | None = None
    i = 0
    n = len(expr)
    while i < n:
        ch = expr[i]
        if in_str is not None:
            buf.append(ch)
            if ch == "\\" and i + 1 < n:
                buf.append(expr[i + 1])
                i += 2
                continue
            if ch == in_str:
                in_str = None
            i += 1
            continue
        if ch in ('"', "'", "`"):
            in_str = ch
            buf.append(ch)
            i += 1
            continue
        if ch == "(":
            paren += 1
        elif ch == ")":
            paren -= 1
        elif ch == "{":
            brace += 1
        elif ch == "}":
            brace -= 1
        elif ch == "[":
            bracket += 1
        elif ch == "]":
            bracket -= 1
        elif ch == "<":
            angle += 1
        elif ch == ">":
            if i > 0 and expr[i - 1] == "=":
                pass
            elif angle > 0:
                angle -= 1
        if paren == brace == bracket == angle == 0 and ch in seps:
            part = "".join(buf).strip()
            if part:
                parts.append(part)
            buf = []
            i += 1
            continue
        buf.append(ch)
        i += 1
    tail = "".join(buf).strip()
    if tail:
        parts.append(tail)
    return parts


@dataclass(frozen=True)
class TSField:
    type_expr: str
    optional: bool


class TSRegistry:
    def __init__(self) -> None:
        self.types: dict[str, str] = {}
        self.interfaces: dict[str, dict[str, TSField]] = {}

    @classmethod
    def from_files(cls, *paths: Path) -> TSRegistry:
        reg = cls()
        seen: set[Path] = set()
        reexport_re = re.compile(r'^\s*export\s+(?:type\s+)?(?:\*|\{[^}]*\})\s+from\s+[\'"](\.[^\'"]+)[\'"]', re.MULTILINE)

        def load(path: Path) -> None:
            resolved = path.resolve()
            if resolved in seen:
                return
            seen.add(resolved)
            text = path.read_text(encoding="utf-8")
            reg.parse(text)
            for rel in reexport_re.findall(text):
                target = path.parent / rel
                if not target.is_file():
                    for ext in (".ts", ".tsx"):
                        cand = path.parent / f"{rel}{ext}"
                        if cand.is_file():
                            target = cand
                            break
                if target.is_file():
                    load(target)

        for path in paths:
            load(path)
        return reg

    def parse(self, source: str) -> None:
        clean = _strip_ts_comments(source)
        idx = 0
        n = len(clean)
        decl_re = re.compile(r"(?:^|\n)\s*(?:export\s+)?(interface|type)\s+([A-Za-z_][A-Za-z0-9_]*)\b")
        while idx < n:
            m = decl_re.search(clean, idx)
            if not m:
                break
            kind, name = m.group(1), m.group(2)
            pos = m.end()
            while pos < n and clean[pos].isspace():
                pos += 1
            if kind == "interface":
                if pos < n and clean[pos] == "{":
                    end = _find_matching(clean, pos, "{", "}")
                    body = clean[pos + 1 : end]
                    self.interfaces[name] = self._parse_object_fields(body)
                    idx = end + 1
                    continue
            else:
                if pos < n and clean[pos] == "=":
                    eq_pos = pos + 1
                    end = self._find_statement_end(clean, eq_pos)
                    rhs = clean[eq_pos:end].strip()
                    self.types[name] = rhs
                    idx = end + 1
                    continue
            idx = pos + 1

    def _find_statement_end(self, text: str, start: int) -> int:
        paren = brace = bracket = angle = 0
        in_str: str | None = None
        i = start
        n = len(text)
        while i < n:
            ch = text[i]
            if in_str is not None:
                if ch == "\\" and i + 1 < n:
                    i += 2
                    continue
                if ch == in_str:
                    in_str = None
                i += 1
                continue
            if ch in ('"', "'", "`"):
                in_str = ch
            elif ch == "(":
                paren += 1
            elif ch == ")":
                paren -= 1
            elif ch == "{":
                brace += 1
            elif ch == "}":
                brace -= 1
            elif ch == "[":
                bracket += 1
            elif ch == "]":
                bracket -= 1
            elif ch == "<":
                angle += 1
            elif ch == ">":
                if i > 0 and text[i - 1] == "=":
                    pass
                elif angle > 0:
                    angle -= 1
            elif ch == ";" and paren == brace == bracket == angle == 0:
                return i
            i += 1
        return n

    def _parse_object_fields(self, body: str) -> dict[str, TSField]:
        fields: dict[str, TSField] = {}
        for item in _split_top_level(body, (";", ",")):
            if not item or item.startswith("["):
                continue
            colon = -1
            paren = brace = bracket = angle = 0
            in_str: str | None = None
            i = 0
            while i < len(item):
                ch = item[i]
                if in_str is not None:
                    if ch == "\\" and i + 1 < len(item):
                        i += 2
                        continue
                    if ch == in_str:
                        in_str = None
                    i += 1
                    continue
                if ch in ('"', "'", "`"):
                    in_str = ch
                elif ch == "(":
                    paren += 1
                elif ch == ")":
                    paren -= 1
                elif ch == "{":
                    brace += 1
                elif ch == "}":
                    brace -= 1
                elif ch == "[":
                    bracket += 1
                elif ch == "]":
                    bracket -= 1
                elif ch == "<":
                    angle += 1
                elif ch == ">":
                    if i > 0 and item[i - 1] == "=":
                        pass
                    elif angle > 0:
                        angle -= 1
                elif ch == ":" and paren == brace == bracket == angle == 0:
                    colon = i
                    break
                i += 1
            if colon == -1:
                continue
            raw_key = item[:colon].strip()
            optional = raw_key.endswith("?")
            key = raw_key[:-1].strip() if optional else raw_key
            if len(key) >= 2 and key[0] == key[-1] and key[0] in ('"', "'"):
                key = key[1:-1]
            type_expr = item[colon + 1 :].strip()
            fields[key] = TSField(type_expr=type_expr, optional=optional)
        return fields


def extract_ts_string_union(type_expr: str) -> list[str]:
    parts = _split_top_level(type_expr.strip(), ("|",))
    vals: list[str] = []
    for p in parts:
        p = p.strip()
        if len(p) >= 2 and ((p[0] == '"' and p[-1] == '"') or (p[0] == "'" and p[-1] == "'")):
            vals.append(p[1:-1])
        else:
            raise ValueError(f"Non-literal member in string union: {p!r}")
    return vals


def extract_ts_string_array(source: str, const_name: str) -> list[str]:
    clean = _strip_ts_comments(source)
    m = re.search(rf"(?:export\s+)?const\s+{re.escape(const_name)}\b[^=]*=\s*\[(.*?)\];", clean, re.S)
    if not m:
        raise ValueError(f"Could not find array constant {const_name}")
    return re.findall(r'"([^"]+)"', m.group(1))


def extract_ts_col_stages(source: str, const_name: str, env_vars: dict[str, list[str]]) -> list[str]:
    clean = _strip_ts_comments(source)
    m = re.search(rf"export\s+const\s+{re.escape(const_name)}\b[^=]*=\s*\[(.*?)\];", clean, re.S)
    if not m:
        raise ValueError(f"Could not find column array {const_name}")
    body = m.group(1)
    stages: list[str] = []
    for block in re.finditer(r"\b([A-Z_]+)\b|stages\s*:\s*\[([^\]]*)\]", body, re.S):
        sym, arr = block.group(1), block.group(2)
        if sym and sym in env_vars:
            stages.extend(env_vars[sym])
        elif arr is not None:
            for token in _split_top_level(arr, (",",)):
                token = token.strip()
                if token.startswith("..."):
                    stages.extend(env_vars[token[3:].strip()])
                elif len(token) >= 2 and token[0] == '"' and token[-1] == '"':
                    stages.append(token[1:-1])
    return stages


def _unwrap_outer_parens(expr: str) -> str:
    expr = expr.strip()
    while expr.startswith("(") and expr.endswith(")"):
        if _find_matching(expr, 0, "(", ")") == len(expr) - 1:
            expr = expr[1:-1].strip()
        else:
            break
    return expr


def _resolve_fields(type_expr: str, reg: TSRegistry) -> dict[str, TSField] | None:
    expr = _unwrap_outer_parens(type_expr)
    if expr in reg.interfaces:
        return reg.interfaces[expr]
    if expr in reg.types:
        return _resolve_fields(reg.types[expr], reg)
    if expr.startswith("{") and expr.endswith("}"):
        return reg._parse_object_fields(expr[1:-1])
    if m := re.fullmatch(r"Pick<([A-Za-z_][A-Za-z0-9_]*)\s*,\s*(.+)>", expr, re.S):
        base = _resolve_fields(m.group(1), reg)
        if base is None:
            return None
        keys = set(extract_ts_string_union(m.group(2)))
        return {k: v for k, v in base.items() if k in keys}
    if m := re.fullmatch(r"Omit<([A-Za-z_][A-Za-z0-9_]*)\s*,\s*(.+)>", expr, re.S):
        base = _resolve_fields(m.group(1), reg)
        if base is None:
            return None
        keys = set(extract_ts_string_union(m.group(2)))
        return {k: v for k, v in base.items() if k not in keys}
    if m := re.fullmatch(r"Partial<(.+)>", expr, re.S):
        inner = m.group(1).strip()
        if not re.fullmatch(r"Record<.+>", inner, re.S):
            base = _resolve_fields(inner, reg)
            if base is not None:
                return {k: TSField(type_expr=v.type_expr, optional=True) for k, v in base.items()}
    return None


def validate_json_against_ts(value, type_expr: str, reg: TSRegistry, path: str = "$") -> list[str]:
    expr = _unwrap_outer_parens(type_expr)
    if expr.startswith("readonly "):
        expr = expr[len("readonly ") :].strip()

    union_parts = _split_top_level(expr, ("|",))
    if len(union_parts) > 1:
        branch_errors: list[list[str]] = []
        for part in union_parts:
            errs = validate_json_against_ts(value, part, reg, path)
            if not errs:
                return []
            branch_errors.append(errs)
        return [f"{path}: value {value!r} matched none of ({expr}): {branch_errors[0][0]}"]

    inter_parts = _split_top_level(expr, ("&",))
    if len(inter_parts) > 1:
        # Handle open string union marker `string & {}`
        if any(p.strip() == "{}" for p in inter_parts):
            non_empty = [p for p in inter_parts if p.strip() != "{}"]
            if len(non_empty) == 1:
                return validate_json_against_ts(value, non_empty[0], reg, path)
        errs: list[str] = []
        for part in inter_parts:
            errs.extend(validate_json_against_ts(value, part, reg, path))
        return errs

    if expr == "unknown" or expr == "any":
        return []
    if expr == "null":
        return [] if value is None else [f"{path}: expected null, got {type(value).__name__} ({value!r})"]
    if expr == "string":
        return [] if isinstance(value, str) else [f"{path}: expected string, got {type(value).__name__} ({value!r})"]
    if expr == "number":
        if isinstance(value, bool) or not isinstance(value, (int, float)):
            return [f"{path}: expected number, got {type(value).__name__} ({value!r})"]
        return []
    if expr == "boolean":
        return [] if isinstance(value, bool) else [f"{path}: expected boolean, got {type(value).__name__} ({value!r})"]
    if expr == "false":
        return [] if value is False else [f"{path}: expected false, got {value!r}"]
    if expr == "true":
        return [] if value is True else [f"{path}: expected true, got {value!r}"]
    if len(expr) >= 2 and ((expr[0] == '"' and expr[-1] == '"') or (expr[0] == "'" and expr[-1] == "'")):
        lit = expr[1:-1]
        return [] if value == lit else [f"{path}: expected literal {lit!r}, got {value!r}"]

    if expr.endswith("[]"):
        if not isinstance(value, list):
            return [f"{path}: expected array for {expr}, got {type(value).__name__}"]
        elem_expr = expr[:-2].strip()
        errs = []
        for idx, item in enumerate(value):
            errs.extend(validate_json_against_ts(item, elem_expr, reg, f"{path}[{idx}]"))
        return errs

    if m := re.fullmatch(r"Partial<\s*Record<(.+?)>\s*>", expr, re.S):
        kv = _split_top_level(m.group(1), (",",))
        if len(kv) == 2:
            if not isinstance(value, dict):
                return [f"{path}: expected object for {expr}, got {type(value).__name__}"]
            k_expr, v_expr = kv
            errs = []
            for k, v in value.items():
                errs.extend(validate_json_against_ts(k, k_expr, reg, f"{path}.<key {k}>"))
                errs.extend(validate_json_against_ts(v, v_expr, reg, f"{path}.{k}"))
            return errs

    if m := re.fullmatch(r"Record<(.+)>", expr, re.S):
        kv = _split_top_level(m.group(1), (",",))
        if len(kv) == 2:
            if not isinstance(value, dict):
                return [f"{path}: expected object for {expr}, got {type(value).__name__}"]
            k_expr, v_expr = kv
            errs = []
            for k, v in value.items():
                errs.extend(validate_json_against_ts(k, k_expr, reg, f"{path}.<key {k}>"))
                errs.extend(validate_json_against_ts(v, v_expr, reg, f"{path}.{k}"))
            return errs

    if m := re.fullmatch(r'([A-Za-z_][A-Za-z0-9_]*)\["([^"]+)"\]', expr):
        base_fields = _resolve_fields(m.group(1), reg)
        if base_fields is not None and m.group(2) in base_fields:
            return validate_json_against_ts(value, base_fields[m.group(2)].type_expr, reg, path)

    if expr in reg.types:
        return validate_json_against_ts(value, reg.types[expr], reg, path)

    fields = _resolve_fields(expr, reg)
    if fields is not None:
        if not isinstance(value, dict):
            return [f"{path}: expected object for {expr}, got {type(value).__name__} ({value!r})"]
        errs = []
        for fname, field in fields.items():
            if fname not in value:
                if not field.optional:
                    errs.append(f"{path}.{fname}: missing required field (type {field.type_expr})")
                continue
            errs.extend(validate_json_against_ts(value[fname], field.type_expr, reg, f"{path}.{fname}"))
        return errs

    return [f"{path}: unsupported TypeScript expression {expr!r}"]


class StaticDomainContractTest(unittest.TestCase):
    def setUp(self):
        self.reg = TSRegistry.from_files(TYPES_TS, CHAT_TYPES_TS, TIMELINE_TSX)

    def test_python_enums_match_typescript_unions(self):
        # Exact order parity for Stage / STAGE_ORDER
        ts_stages = extract_ts_string_union(self.reg.types["Stage"])
        self.assertEqual(ts_stages, [s.value for s in domain.Stage])
        self.assertEqual(ts_stages, [s.value for s in pipeline.STAGE_ORDER])

        enum_pairs = [
            ("RunState", domain.RunState),
            ("RunOrigin", domain.RunOrigin),
            ("WorkspaceStatus", domain.WorkspaceStatus),
            ("BlockReason", domain.BlockReason),
            ("PRState", domain.PRState),
            ("PRMergeable", domain.PRMergeable),
            ("CheckStatus", domain.CheckStatus),
            ("ReviewVerdict", domain.ReviewVerdict),
            ("StagingDiffVerdict", domain.StagingDiffVerdict),
            ("ReleaseStatus", domain.ReleaseStatus),
            ("ProjectSource", domain.TicketSource),
            ("NotificationPriority", domain.NotificationPriority),
            ("ConfigCheckStatus", domain.ConfigCheckStatus),
            ("RoutineScheduleKind", domain.RoutineScheduleKind),
            ("RoutineNotifyMode", domain.RoutineNotifyMode),
            ("RoutineRunStatus", domain.RoutineRunStatus),
            ("RoutineRunTrigger", domain.TriggerSource),
            ("GardenerRunTrigger", domain.TriggerSource),
            ("ReviewFindingStatus", domain.ReviewFindingStatus),
            ("GardenerRunStatus", domain.GardenerRunStatus),
            ("GardenerProposalStatus", domain.GardenerProposalStatus),
        ]
        for ts_name, py_enum in enum_pairs:
            with self.subTest(ts_name=ts_name):
                ts_vals = extract_ts_string_union(self.reg.types[ts_name])
                self.assertEqual(set(ts_vals), {e.value for e in py_enum})
                self.assertEqual(len(ts_vals), len(set(ts_vals)))

        chat_role_ts = extract_ts_string_union(self.reg.interfaces["ChatMessage"]["role"].type_expr)
        self.assertEqual(set(chat_role_ts), {e.value for e in domain.ChatRole})

        self.assertEqual(set(extract_ts_string_union(self.reg.types["Mode"])), set(deploy.MODES))
        self.assertEqual(
            set(extract_ts_string_union(self.reg.types["GardenInterval"])),
            set(gardener_common.GARDEN_INTERVALS),
        )
        self.assertEqual(
            set(extract_ts_string_union(self.reg.types["GardenScope"])),
            set(gardener_common.GARDEN_SCOPES),
        )
        self.assertEqual(
            set(extract_ts_string_union(self.reg.types["GardenMode"])),
            set(gardener_common.GARDEN_MODES),
        )
        self.assertEqual(
            set(extract_ts_string_union(self.reg.types["ReviewFindingCategory"])),
            set(review_findings.FINDING_CATEGORIES),
        )

    def test_interface_fields_use_strict_union_types(self):
        expected = [
            ("Ticket", "stage", "Stage"),
            ("Run", "state", "RunState | null"),
            ("Run", "origin", "RunOrigin | null"),
            ("Run", "ws_status", "WorkspaceStatus | null"),
            ("Run", "block_reason", "BlockReason | null"),
            ("PR", "state", "PRState"),
            ("PR", "mergeable", "PRMergeable | null"),
            ("PR", "head_verdict", "ReviewVerdict | null"),
            ("PR", "head_ai_verdict", "ReviewVerdict | null"),
            ("CheckRow", "status", "CheckStatus"),
            ("Review", "verdict", "ReviewVerdict"),
            ("DiffItem", "stage", "Stage"),
            ("StagingDiff", "verdict", "StagingDiffVerdict"),
            ("Release", "status", "ReleaseStatus"),
            ("TrialResult", "status", "CheckStatus"),
            ("TrialRun", "status", "ConfigCheckStatus"),
            ("GardenerOpenTicket", "stage", "Stage"),
            ("ReviewFinding", "category", "ReviewFindingCategory"),
        ]
        for iface, field, expected_type in expected:
            with self.subTest(iface=iface, field=field):
                self.assertEqual(self.reg.interfaces[iface][field].type_expr, expected_type)

    def test_lib_ts_and_stage_badge_exhaustive_mappings(self):
        lib_src = LIB_TS.read_text(encoding="utf-8")
        badge_src = STAGE_BADGE_TSX.read_text(encoding="utf-8")

        self.assertRegex(lib_src, r"export\s+const\s+STAGES\s*:\s*Record<Stage,")
        self.assertRegex(lib_src, r"export\s+const\s+VERDICT\s*:\s*Record<ReviewVerdict,")
        self.assertIn("stage: Stage", badge_src)
        self.assertNotIn("??", badge_src)

        pending = extract_ts_string_array(lib_src, "PENDING")
        droppable = extract_ts_string_array(lib_src, "DROPPABLE")
        live_release = extract_ts_string_array(lib_src, "LIVE_RELEASE")
        ms_finished = extract_ts_string_array(lib_src, "MS_FINISHED")

        blocked_m = re.search(r"export\s+const\s+BLOCKED_COLUMN\b[^=]*=\s*\{(.*?)\};", _strip_ts_comments(lib_src), re.S)
        self.assertIsNotNone(blocked_m)
        blocked_stages = re.findall(r'"([^"]+)"', blocked_m.group(1).split("stages:", 1)[1])

        env_vars = {"PENDING": pending, "BLOCKED_COLUMN": blocked_stages}
        board_stages = extract_ts_col_stages(lib_src, "BOARD", env_vars)
        milestone_stages = extract_ts_col_stages(lib_src, "MILESTONE_COLS", env_vars)

        all_stages = {s.value for s in domain.Stage}
        self.assertEqual(set(droppable), {s.value for s in domain.DROPPABLE_STAGES})
        self.assertEqual(set(blocked_stages), {s.value for s in domain.BLOCKED_STAGES})
        self.assertEqual(set(live_release), {s.value for s in domain.ACTIVE_RELEASE_STATUSES})
        self.assertEqual(set(ms_finished), milestone.FINISHED)
        self.assertEqual(set(board_stages) | {"open", "skipped"}, all_stages)
        self.assertEqual(set(milestone_stages) | {"ms_hold"}, all_stages)


class HttpApiContractTest(unittest.TestCase):
    def setUp(self):
        self.reg = TSRegistry.from_files(TYPES_TS, CHAT_TYPES_TS, TIMELINE_TSX)
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        _fast_db.seed_empty_db(self.root / "tp.db")
        self.enterContext(mock.patch.dict(os.environ, TP_MODE="host"))
        self.enterContext(mock.patch.object(runtime, "DB_PATH", self.root / "tp.db"))
        self.enterContext(mock.patch.object(connection, "_main_connections", {}))
        self.enterContext(mock.patch.object(server, "ROOT", self.root))
        self.enterContext(mock.patch.object(operations, "ROOT", self.root))
        self.enterContext(mock.patch.object(chat, "DATA", self.root))
        self.enterContext(mock.patch.object(config, "backup_dir", return_value=self.root / "backups"))
        config_io.config_cache_clear()
        self.addCleanup(config_io.config_cache_clear)

        config.update_many(
            [
                {"scope": "global", "value": {"owner_name": "Owner", "asana_enabled": False}},
                {
                    "scope": "repo.demo-app",
                    "value": {
                        "path": str(self.root),
                        "github": "example/demo-app",
                        "checks": [{"name": "lint", "cmd": "true"}],
                        "garden": {"enabled": True, "mode": "propose", "interval": "weekly"},
                        "deploy": {
                            "modes": ["staging", "direct", "promote", "all"],
                            "merge": "squash",
                            "train": True,
                            "staging": {"branch": "staging"},
                            "prod": {"branch": "main"},
                        },
                    },
                },
                {
                    "scope": "project.demo",
                    "value": {
                        "name": "Demo",
                        "source": "github",
                        "repos": [{"repo": "demo-app", "role": "app", "default": True}],
                    },
                },
            ],
            actor="cli",
        )
        self.con = storage_db.db()
        self.addCleanup(connection.close_db, self.con)
        self._seed_entities()

        self.srv = self.enterContext(ThreadingHTTPServer(("127.0.0.1", 0), server.H))
        threading.Thread(target=self.srv.serve_forever, args=(0.005,), daemon=True).start()
        self.addCleanup(self.srv.shutdown)

    def _seed_entities(self):
        c = self.con
        storage_db.load_map(c)
        head_a = "a" * 40
        head_b = "b" * 40
        head_c = "c" * 40
        c.execute(
            "INSERT INTO tickets(gid, key, name, url, project_gid, project_name, has_tag, assigned, stage, repo_override) "
            "VALUES('gh:example/demo-app#1', 'DEMO-1', 'Blocked ticket', 'https://github.com/example/demo-app/issues/1', "
            "'gh:demo', 'Demo', 1, 1, 'blocked', 'demo-app')"
        )
        c.execute(
            "INSERT INTO tickets(gid, key, name, url, project_gid, project_name, has_tag, assigned, stage, repo_override) "
            "VALUES('gh:example/demo-app#2', 'DEMO-2', 'Reviewed ticket', 'https://github.com/example/demo-app/issues/2', "
            "'gh:demo', 'Demo', 1, 1, 'reviewed', 'demo-app')"
        )
        c.execute(
            "INSERT INTO tickets(gid, key, name, url, project_gid, project_name, has_tag, assigned, stage, repo_override) "
            "VALUES('gh:example/demo-app#3', 'DEMO-3', '[gardener] Enforce strict TS', "
            "'https://github.com/example/demo-app/issues/3', 'gh:demo', 'Demo', 1, 1, NULL, 'demo-app')"
        )
        run1 = c.execute(
            "INSERT INTO runs(ticket_gid, repo, worktree_name, worktree_path, branch, terminal, ws_status, ws_comment, "
            "block_reason, state, origin, created_at, updated_at) "
            "VALUES('gh:example/demo-app#1', 'demo-app', 'wt-1', ?, 'tp/demo-1', '1 /tmp/r1.log', 'todo', "
            "'BLOCKED: need input', 'blocked', 'active', 'dispatch', '2026-12-09T01:00:00Z', '2026-12-09T01:05:00Z')",
            (str(self.root),),
        ).lastrowid
        run2 = c.execute(
            "INSERT INTO runs(ticket_gid, repo, worktree_name, worktree_path, branch, terminal, ws_status, ws_comment, "
            "state, origin, created_at, updated_at) "
            "VALUES('gh:example/demo-app#2', 'demo-app', 'wt-2', ?, 'tp/demo-2', '2 /tmp/r2.log', 'in-review', "
            "'PR #2 ready', 'finished', 'adopt', '2026-12-09T02:00:00Z', '2026-12-09T02:10:00Z')",
            (str(self.root),),
        ).lastrowid

        pr1 = "https://github.com/example/demo-app/pull/1"
        pr2 = "https://github.com/example/demo-app/pull/2"
        c.execute(
            "INSERT INTO prs(url, run_id, ticket_gid, repo, github, number, title, state, is_draft, head_sha, "
            "created_at, updated_at, base, mergeable) "
            "VALUES(?, ?, 'gh:example/demo-app#1', 'demo-app', 'example/demo-app', 1, 'PR 1', 'OPEN', 0, ?, "
            "'2026-12-09T01:02:00Z', '2026-12-09T01:04:00Z', 'staging', 'MERGEABLE')",
            (pr1, run1, head_a),
        )
        c.execute(
            "INSERT INTO prs(url, run_id, ticket_gid, repo, github, number, title, state, is_draft, head_sha, "
            "created_at, updated_at, base, merged_at, mergeable) "
            "VALUES(?, ?, 'gh:example/demo-app#2', 'demo-app', 'example/demo-app', 2, 'PR 2', 'MERGED', 0, ?, "
            "'2026-12-09T02:02:00Z', '2026-12-09T02:08:00Z', 'staging', '2026-12-09T02:09:00Z', 'MERGEABLE')",
            (pr2, run2, head_b),
        )
        c.execute(
            "INSERT INTO prs(url, run_id, ticket_gid, repo, github, number, title, state, is_draft, head_sha, "
            "created_at, updated_at, base, mergeable) "
            "VALUES('https://github.com/example/demo-app/pull/3', NULL, 'gh:example/demo-app#3', 'demo-app', "
            "'example/demo-app', 3, '[gardener] Enforce strict TS', 'OPEN', 0, ?, "
            "'2026-12-09T03:02:00Z', '2026-12-09T03:02:00Z', 'staging', 'MERGEABLE')",
            (head_c,),
        )
        c.execute(
            "INSERT INTO checks(pr_url, ticket_gid, head_sha, name, cmd, status, exit_code, duration_s, log_path, created_at, finished_at) "
            "VALUES(?, 'gh:example/demo-app#1', ?, 'lint', 'npm run lint', 'pass', 0, 1.5, '/tmp/check.log', "
            "'2026-12-09T01:03:00Z', '2026-12-09T01:03:02Z')",
            (pr1, head_a),
        )
        rev1 = c.execute(
            "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, summary, body, comment_url, created_at) "
            "VALUES(?, 'gh:example/demo-app#2', ?, 'approve', 'Looks good', 'Detailed body', "
            "'https://github.com/example/demo-app/pull/2#issuecomment-1', '2026-12-09T02:06:00Z')",
            (pr2, head_b),
        ).lastrowid
        c.execute(
            "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, summary, body, source, created_at) "
            "VALUES(?, 'gh:example/demo-app#1', ?, 'changes', 'Lint failed', 'Details', 'check', '2026-12-09T01:04:00Z')",
            (pr1, head_a),
        )
        c.execute(
            "INSERT INTO releases(day, repo, github, status, mode, ticket_gid, step, version, requested_at, started_at) "
            "VALUES('2026-12-09', 'demo-app', 'example/demo-app', 'deploying', 'staging', 'gh:example/demo-app#2', "
            "'wait', '0.1.0', '2026-12-09T02:10:00Z', '2026-12-09T02:10:05Z')"
        )
        diff_items = json.dumps([
            {
                "kind": "ticket",
                "sha": head_b,
                "date": "2026-12-09T02:09:00Z",
                "author": "alice",
                "number": 2,
                "key": "DEMO-2",
                "title": "Reviewed ticket",
                "url": "https://github.com/example/demo-app/issues/2",
                "stage": "reviewed",
            }
        ])
        c.execute(
            "INSERT INTO staging_diffs(repo, github, prod_branch, staging_branch, staging_head, ahead, hotfixes, "
            "verdict, items_json, checked_at, note_md, note_level, note_head, note_at) "
            "VALUES('demo-app', 'example/demo-app', 'main', 'staging', ?, 1, 0, 'ready', ?, '2026-12-09T02:15:00Z', "
            "'All good', 'ok', ?, '2026-12-09T02:16:00Z')",
            (head_b, diff_items, head_b),
        )
        c.execute(
            "INSERT INTO events(ts, kind, ticket_gid, message) "
            "VALUES('2026-12-09T01:05:00Z', 'ws_set_blocked', 'gh:example/demo-app#1', 'todo: BLOCKED: need input')"
        )
        c.execute(
            "INSERT INTO notifications(ts, kind, priority, ticket_gid, title, body, href) "
            "VALUES('2026-12-09T01:05:00Z', 'blocked', 'urgent', 'gh:example/demo-app#1', 'Blocked', 'Need input', '#projects/demo/blocked')"
        )
        c.execute(
            "INSERT INTO chat_conversations(id, repo, project_id, title, tool, created_at, updated_at) "
            "VALUES('c0123456789abcdef', 'demo-app', 'demo', 'Test chat', 'claude', '2026-12-09T01:00:00Z', '2026-12-09T01:05:00Z')"
        )
        c.execute(
            "INSERT INTO chat_messages(conversation_id, role, text, ts, failed, finished_at) "
            "VALUES('c0123456789abcdef', 'user', 'Hello', '2026-12-09T01:00:00Z', 0, '2026-12-09T01:00:00Z')"
        )
        c.execute(
            "INSERT INTO chat_messages(conversation_id, role, text, ts, failed, finished_at) "
            "VALUES('c0123456789abcdef', 'assistant', 'Hi there', '2026-12-09T01:01:00Z', 0, '2026-12-09T01:01:05Z')"
        )
        c.execute(
            "INSERT INTO routines(id, name, description, enabled, schedule_kind, schedule_spec, timezone, prompt, "
            "project_id, repo, timeout_min, notify_mode, last_status, created_at, updated_at) "
            "VALUES('r1', 'Daily check', 'desc', 1, 'interval', '{\"every_min\": 60}', 'Asia/Seoul', 'check', "
            "'demo', 'demo-app', 15, 'always', 'completed', '2026-12-09T00:00:00Z', '2026-12-09T00:00:00Z')"
        )
        self.rrun_id = c.execute(
            "INSERT INTO routine_runs(routine_id, trigger, status, started_at, finished_at, duration_s, exit_code, summary) "
            "VALUES('r1', 'manual', 'completed', '2026-12-09T01:00:00Z', '2026-12-09T01:00:10Z', 10.0, 0, 'ok')"
        ).lastrowid
        c.execute(
            "INSERT INTO review_findings(review_id, repo, pr_url, head_sha, category, path, symbol, summary, rule_candidate, status, created_at) "
            "VALUES(?, 'demo-app', ?, ?, 'type-safety', 'web/src/types.ts', 'Ticket', 'tighten stage', 'strict unions', 'open', '2026-12-09T02:06:00Z')",
            (rev1, pr2, head_b),
        )
        self.grun_id = c.execute(
            "INSERT INTO gardener_runs(repo, trigger, status, summary, note, tickets_json, proposal_ids_json, started_at, finished_at, duration_s, created_at) "
            "VALUES('demo-app', 'manual', 'proposed', 'found 1', 'note', '[]', '[1]', '2026-12-09T03:00:00Z', '2026-12-09T03:01:00Z', 60.0, '2026-12-09T03:00:00Z')"
        ).lastrowid
        c.execute(
            "INSERT INTO gardener_proposals(run_id, repo, title, body, category, path, symbol, pr_count, finding_ids_json, evidence_json, status, created_at) "
            "VALUES(?, 'demo-app', 'Enforce strict TS', 'details', 'type-safety', 'web/src/types.ts', 'Ticket', 1, '[1]', '{}', 'pending', '2026-12-09T03:01:00Z')",
            (self.grun_id,),
        )
        c.execute(
            "INSERT INTO config_check_runs(repo, ref, sha, status, results, started_at, finished_at) "
            "VALUES('demo-app', 'origin/main', ?, 'pass', ?, '2026-12-09T00:30:00Z', '2026-12-09T00:30:05Z')",
            (head_a, json.dumps([{"name": "lint", "cmd": "true", "status": "pass", "exit_code": 0, "duration_s": 1.0, "log": ""}])),
        )
        c.commit()

    def _get_json(self, path: str):
        with closing(http.client.HTTPConnection("127.0.0.1", self.srv.server_port, timeout=5)) as conn:
            conn.request("GET", path)
            resp = conn.getresponse()
            raw = resp.read()
            self.assertEqual(resp.status, 200, f"GET {path} failed ({resp.status}): {raw!r}")
            return json.loads(raw)

    def test_http_endpoints_match_typescript_contracts(self):
        cases = [
            ("/api/state", "State"),
            ("/api/reviews", "{ reviews: Review[] }"),
            ("/api/tickets/history?project=demo&ticket=gh:example/demo-app%231", "TicketHistory"),
            ("/api/tickets/history?project=demo&ticket=gh:example/demo-app%233", "TicketHistory"),
            ("/api/events", "{ events: EventRow[] }"),
            ("/api/config", "ConfigState"),
            ("/api/config/history", "{ rows: HistoryRow[] }"),
            ("/api/config/repo-info?repo=demo-app", "RepoInfo"),
            (
                "/api/projects",
                "{ projects: Project[]; notifications_unread: number; notifications_summary: NotificationSummary; "
                "notifications_push_min_priority: NotificationPriority }",
            ),
            ("/api/chat/inbox", "InboxResponse"),
            ("/api/chat/conversations?project=demo", "{ conversations: ChatConversation[] }"),
            ("/api/chat/messages?id=c0123456789abcdef", "ChatThread"),
            ("/api/routines", "RoutinesResponse"),
            ("/api/routines/detail?id=r1", "RoutineDetailResponse"),
            ("/api/routines/runs", "RoutineRunsResponse"),
            (f"/api/routines/run-detail?id={self.rrun_id}", "RoutineRunDetailResponse"),
            ("/api/gardener", "GardenerOverviewResponse"),
            ("/api/gardener/runs", "GardenerRunsResponse"),
            (f"/api/gardener/run-log?id={self.grun_id}", "GardenerRunLogResponse"),
            ("/api/gardener/findings", "GardenerFindingsResponse"),
            ("/api/gardener/recurrence", "GardenerRecurrenceMetrics"),
            ("/api/lan/me", "LanMe"),
            ("/api/lan/status", "LanStatus"),
            ("/api/lan/tunnel", "TunnelStatus"),
        ]
        for path, ts_type in cases:
            with self.subTest(path=path, ts_type=ts_type):
                payload = self._get_json(path)
                errs = validate_json_against_ts(payload, ts_type, self.reg, path="$")
                self.assertEqual(errs, [], f"{path} contract errors:\n" + "\n".join(errs))

        state_payload = self._get_json("/api/state")
        self.assertGreaterEqual(len(state_payload["tickets"]), 3)
        self.assertGreaterEqual(len(state_payload["runs"]), 2)
        self.assertGreaterEqual(len(state_payload["prs"]), 3)
        self.assertGreaterEqual(len(state_payload["repos"]), 1)
        self.assertGreaterEqual(len(state_payload["project_map"]), 1)
        t3 = next(t for t in state_payload["tickets"] if t["gid"] == "gh:example/demo-app#3")
        self.assertEqual(t3["stage"], "open")

        history_null = self._get_json("/api/tickets/history?project=demo&ticket=gh:example/demo-app%233")
        self.assertEqual(history_null["ticket"]["stage"], "open")

        gardener_payload = self._get_json("/api/gardener")
        self.assertGreaterEqual(len(gardener_payload["repos"][0]["open_gardener_tickets"]), 1)
        self.assertGreaterEqual(len(gardener_payload["repos"][0]["open_gardener_prs"]), 1)
        self.assertEqual(gardener_payload["repos"][0]["open_gardener_tickets"][0]["stage"], "open")
        for diff in state_payload["staging_diffs"]:
            if diff["items_json"]:
                items = json.loads(diff["items_json"])
                errs = validate_json_against_ts(items, "DiffItem[]", self.reg, path="$.staging_diffs.items")
                self.assertEqual(errs, [], "\n".join(errs))


class ContractValidatorNegativeSelfTest(unittest.TestCase):
    def setUp(self):
        self.reg = TSRegistry.from_files(TYPES_TS, CHAT_TYPES_TS, TIMELINE_TSX)

    def test_rejects_enum_drift_missing_fields_and_wrong_primitives(self):
        bad_ticket = {
            "gid": "1",
            "key": "T-1",
            "name": "Demo",
            "url": "https://example.com/1",
            "project_gid": None,
            "project_name": None,
            "section": None,
            "parent_gid": None,
            "parent_name": None,
            "parent_url": None,
            "milestone_error": None,
            "due_on": None,
            "tags": None,
            "has_tag": True,  # bool must be rejected for TS number
            "deps_json": None,
            "open_deps": 0,
            "completed": 0,
            "assigned": 1,
            "stage": "phantom_stage",
            "repo_override": None,
            "skip": 0,
            "approve_requested_at": None,
            "approve_error": None,
            "reply": None,
            "check_override": None,
            "check_override_sha": None,
            "review_override": None,
            "review_override_sha": None,
            "in_milestone": None,
            "ms_done_at": None,
            "done_at": None,
            "asana_modified_at": None,
        }
        errs = validate_json_against_ts(bad_ticket, "Ticket", self.reg)
        self.assertTrue(any("has_tag" in e for e in errs), errs)
        self.assertTrue(any("stage" in e and "phantom_stage" in e for e in errs), errs)

        bad_run = {
            "id": 1,
            "ticket_gid": "1",
            "repo": "app",
            "worktree_name": "wt",
            "worktree_path": None,
            "branch": None,
            "terminal": None,
            "ws_status": "unknown_ws",
            "ws_comment": None,
            "block_reason": None,
            "state": "weird_state",
            "origin": "weird_origin",
            "created_at": "2026-12-09T00:00:00Z",
            # missing updated_at
        }
        run_errs = validate_json_against_ts(bad_run, "Run", self.reg)
        self.assertTrue(any("ws_status" in e for e in run_errs), run_errs)
        self.assertTrue(any("state" in e for e in run_errs), run_errs)
        self.assertTrue(any("origin" in e for e in run_errs), run_errs)
        self.assertTrue(any("updated_at" in e for e in run_errs), run_errs)

        bad_pr = {
            "ticket_gid": "1",
            "repo": "app",
            "url": "https://github.com/o/r/pull/1",
            "number": "1",
            "title": None,
            "state": "OPENED",
            "is_draft": 0,
            "head_sha": None,
            "head_verdict": "ok",
            "head_ai_verdict": None,
            "latest_review_summary": None,
            "rework_count": 0,
            "base": None,
            "updated_at": None,
            "merged_at": None,
            "release_id": None,
            "prod_at": None,
            "prod_note": None,
            "mergeable": None,
        }
        pr_errs = validate_json_against_ts(bad_pr, "PR", self.reg)
        self.assertTrue(any("number" in e for e in pr_errs), pr_errs)
        self.assertTrue(any("state" in e for e in pr_errs), pr_errs)
        self.assertTrue(any("head_verdict" in e for e in pr_errs), pr_errs)

        ts_stages = set(extract_ts_string_union(self.reg.types["Stage"]))
        self.assertNotEqual(ts_stages - {"open"}, {s.value for s in domain.Stage})

    def test_rejects_desktop_enum_drift_and_client_param_mistakes(self):
        # 1. Enum drift in define_domain_enum!
        orig_types_rs = TP_CORE_TYPES_RS.read_text(encoding="utf-8")
        bad_types_rs = orig_types_rs.replace(
            'Changes => "changes"',
            'RequestChanges => "request_changes"',
        )
        self.assertNotEqual(bad_types_rs, orig_types_rs)
        verdicts = extract_rust_macro_domain_enum(bad_types_rs, "ReviewVerdict")
        self.assertNotEqual(set(verdicts), {e.value for e in domain.ReviewVerdict})

        # 2. PR #429 finding 79: fetch_repo_check_log sending run_id/idx instead of run/name
        orig_client_rs = TP_CORE_CLIENT_RS.read_text(encoding="utf-8")
        bad_client_rs = orig_client_rs.replace(
            'let mut params = vec![("run", run_str.as_str())];\n        if let Some(check_name) = name.filter(|s| !s.is_empty()) {\n            params.push(("name", check_name));\n        }',
            'let params = vec![("run_id", run_str.as_str()), ("idx", "0")];',
        )
        self.assertNotEqual(bad_client_rs, orig_client_rs)
        errs = validate_tp_client_routes_and_params(bad_client_rs)
        self.assertTrue(
            any("fetch_repo_check_log" in e and "run_id" in e and "idx" in e for e in errs),
            errs,
        )

        # 3. PR #429 finding 79: fetch_agent_instruction_file / save_agent_instruction_file missing `file`
        bad_inst_client = orig_client_rs.replace(
            'params.push(("file", file));',
            "",
        ).replace(
            '"file": file,',
            "",
        )
        self.assertNotEqual(bad_inst_client, orig_client_rs)
        inst_errs = validate_tp_client_parameter_contracts(bad_inst_client)
        self.assertTrue(any("fetch_agent_instruction_file" in e and "file" in e for e in inst_errs), inst_errs)
        self.assertTrue(any("save_agent_instruction_file" in e and "file" in e for e in inst_errs), inst_errs)

        # 4. PR #429 finding 80: start_update_view checking workspace.is_some() instead of is_ready()
        orig_start_rs = TP_DESKTOP_START_VIEW_RS.read_text(encoding="utf-8")
        bad_start_rs = orig_start_rs.replace(
            "a.is_ready()",
            "a.workspace.is_some()",
        )
        self.assertNotEqual(bad_start_rs, orig_start_rs)
        self.assertTrue(
            any("is_ready" in e for e in validate_desktop_empty_string_guards(
                TP_CORE_SETTINGS_RS.read_text(encoding="utf-8"),
                bad_start_rs,
            ))
        )


def _strip_rust_comments(source: str) -> str:
    """Remove // and /* ... */ comments while keeping string/raw-string/char literals intact."""
    out: list[str] = []
    i = 0
    n = len(source)
    while i < n:
        ch = source[i]
        # Raw string literal: r"...", r#"..."#, br"...", br#"..."#, cr"...", cr#"..."#
        is_raw_prefix = ch == "r" and (
            i == 0
            or not (source[i - 1].isalnum() or source[i - 1] == "_")
            or (source[i - 1] in ("b", "c") and (i == 1 or not (source[i - 2].isalnum() or source[i - 2] == "_")))
        )
        if is_raw_prefix:
            j = i + 1
            while j < n and source[j] == "#":
                j += 1
            if j < n and source[j] == '"':
                hashes = j - (i + 1)
                end_delim = '"' + ("#" * hashes)
                end = source.find(end_delim, j + 1)
                stop = n if end == -1 else end + len(end_delim)
                out.append(source[i:stop])
                i = stop
                continue
        if ch == '"':
            out.append(ch)
            i += 1
            while i < n:
                c = source[i]
                out.append(c)
                if c == "\\" and i + 1 < n:
                    out.append(source[i + 1])
                    i += 2
                    continue
                i += 1
                if c == '"':
                    break
            continue
        if ch == "'":
            # Char / byte-char literal ('a', '"', b'"', '\n', '\u{10FFFF}') vs lifetime ('a)
            if i + 2 < n and source[i + 1] == "\\":
                end = source.find("'", i + 3)
                if end != -1 and end - i <= 11 and "\n" not in source[i : end + 1]:
                    out.append(source[i : end + 1])
                    i = end + 1
                    continue
            if i + 2 < n and source[i + 2] == "'" and source[i + 1] != "\n":
                out.append(source[i : i + 3])
                i += 3
                continue
        if ch == "/" and i + 1 < n:
            nxt = source[i + 1]
            if nxt == "/":
                while i < n and source[i] != "\n":
                    i += 1
                continue
            if nxt == "*":
                depth = 1
                i += 2
                while i < n and depth > 0:
                    if source[i] == "/" and i + 1 < n and source[i + 1] == "*":
                        depth += 1
                        i += 2
                    elif source[i] == "*" and i + 1 < n and source[i + 1] == "/":
                        depth -= 1
                        i += 2
                    else:
                        i += 1
                continue
        out.append(ch)
        i += 1
    return "".join(out)


def _find_rust_braced_block(clean: str, start: int) -> tuple[int, int]:
    open_idx = clean.index("{", start)
    depth = 0
    i = open_idx
    n = len(clean)
    while i < n:
        ch = clean[i]
        is_raw_prefix = ch == "r" and (
            i == 0
            or not (clean[i - 1].isalnum() or clean[i - 1] == "_")
            or (clean[i - 1] in ("b", "c") and (i == 1 or not (clean[i - 2].isalnum() or clean[i - 2] == "_")))
        )
        if is_raw_prefix:
            j = i + 1
            while j < n and clean[j] == "#":
                j += 1
            if j < n and clean[j] == '"':
                hashes = j - (i + 1)
                end_delim = '"' + ("#" * hashes)
                end = clean.find(end_delim, j + 1)
                i = n if end == -1 else end + len(end_delim)
                continue
        if ch == '"':
            i += 1
            while i < n:
                if clean[i] == "\\" and i + 1 < n:
                    i += 2
                    continue
                if clean[i] == '"':
                    i += 1
                    break
                i += 1
            continue
        if ch == "'":
            if i + 2 < n and clean[i + 1] == "\\":
                end = clean.find("'", i + 3)
                if end != -1 and end - i <= 11 and "\n" not in clean[i : end + 1]:
                    i = end + 1
                    continue
            if i + 2 < n and clean[i + 2] == "'" and clean[i + 1] != "\n":
                i += 3
                continue
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return open_idx, i
        i += 1
    raise ValueError(f"Unmatched '{{' at offset {start}")


def extract_rust_macro_domain_enum(source: str, enum_name: str) -> list[str]:
    clean = _strip_rust_comments(source)
    m = re.search(rf"\bpub\s+enum\s+{re.escape(enum_name)}\s*\{{", clean)
    if not m:
        raise ValueError(f"Could not find macro domain enum {enum_name}")
    open_idx, close_idx = _find_rust_braced_block(clean, m.start())
    body = clean[open_idx + 1 : close_idx]
    return re.findall(r'\b[A-Za-z_][A-Za-z0-9_]*\s*=>\s*"([^"]+)"', body)


def extract_rust_serde_enum(source: str, enum_name: str) -> list[str]:
    clean = _strip_rust_comments(source)
    m = re.search(rf"(?:#\[[^\]]*\]\s*)*pub\s+enum\s+{re.escape(enum_name)}\s*\{{", clean)
    if not m:
        raise ValueError(f"Could not find serde enum {enum_name}")
    attrs = m.group(0)
    rename_m = re.search(r'rename_all\s*=\s*"([^"]+)"', attrs)
    rename_all = rename_m.group(1) if rename_m else None
    open_idx, close_idx = _find_rust_braced_block(clean, m.end() - 1)
    body = clean[open_idx + 1 : close_idx]
    values: list[str] = []
    for line in body.split(","):
        item = line.strip()
        if not item:
            continue
        explicit = re.search(r'#\[serde\([^)]*rename\s*=\s*"([^"]+)"', item)
        ident_part = re.sub(r"#\[[^\]]*\]", "", item).strip()
        if not ident_part:
            continue
        if explicit:
            values.append(explicit.group(1))
            continue
        variant = re.match(r"([A-Za-z_][A-Za-z0-9_]*)", ident_part)
        if not variant:
            continue
        name = variant.group(1)
        if rename_all == "snake_case":
            values.append(re.sub(r"(?<!^)(?=[A-Z])", "_", name).lower())
        elif rename_all == "lowercase":
            values.append(name.lower())
        elif rename_all == "kebab-case":
            values.append(re.sub(r"(?<!^)(?=[A-Z])", "-", name).lower())
        elif rename_all == "SCREAMING_SNAKE_CASE":
            values.append(re.sub(r"(?<!^)(?=[A-Z])", "_", name).upper())
        else:
            values.append(name)
    return values


def extract_rust_str_array_const(source: str, const_name: str) -> list[str]:
    clean = _strip_rust_comments(source)
    m = re.search(rf"pub\s+const\s+{re.escape(const_name)}\b[^=]*=\s*&\[(.*?)\];", clean, re.S)
    if not m:
        raise ValueError(f"Could not find const array {const_name}")
    return re.findall(r'"([^"]+)"', m.group(1))


def extract_rust_tuple_keys_const(source: str, const_name: str) -> list[str]:
    clean = _strip_rust_comments(source)
    m = re.search(rf"pub\s+const\s+{re.escape(const_name)}\b[^=]*=\s*&\[(.*?)\];", clean, re.S)
    if not m:
        raise ValueError(f"Could not find const tuple array {const_name}")
    return re.findall(r'\(\s*"([^"]+)"\s*,', m.group(1))


def extract_rust_review_verdict_filters(source: str) -> list[str]:
    clean = _strip_rust_comments(source)
    m = re.search(r"pub\s+const\s+REVIEW_VERDICT_FILTERS\b[^=]*=\s*&\[(.*?)\];", clean, re.S)
    if not m:
        raise ValueError("Could not find REVIEW_VERDICT_FILTERS")
    return re.findall(r"Some\(\s*ReviewVerdict::([A-Za-z_][A-Za-z0-9_]*)\s*\)", m.group(1))


def _extract_python_handler_query_keys(handler) -> set[str]:
    src = textwrap.dedent(inspect.getsource(handler))
    tree = ast.parse(src)
    query_vars: set[str] = {"q", "qs", "query", "params"}
    for node in ast.walk(tree):
        if isinstance(node, ast.Assign) and isinstance(node.value, ast.Call):
            if isinstance(node.value.func, ast.Attribute) and node.value.func.attr == "query":
                for target in node.targets:
                    if isinstance(target, ast.Name):
                        query_vars.add(target.id)

    def _is_query_expr(expr: ast.AST) -> bool:
        if isinstance(expr, ast.Name) and expr.id in query_vars:
            return True
        return (
            isinstance(expr, ast.Call)
            and isinstance(expr.func, ast.Attribute)
            and expr.func.attr == "query"
        )

    keys: set[str] = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.Call):
            fn = node.func
            if isinstance(fn, ast.Name) and fn.id.startswith("_query_") and len(node.args) >= 2:
                if isinstance(node.args[1], ast.Constant) and isinstance(node.args[1].value, str):
                    keys.add(node.args[1].value)
            if isinstance(fn, ast.Attribute) and fn.attr == "get" and node.args:
                if isinstance(node.args[0], ast.Constant) and isinstance(node.args[0].value, str):
                    if _is_query_expr(fn.value):
                        keys.add(node.args[0].value)
        elif isinstance(node, ast.Subscript) and _is_query_expr(node.value):
            slc = node.slice
            if isinstance(slc, ast.Constant) and isinstance(slc.value, str):
                keys.add(slc.value)
        elif isinstance(node, ast.Compare) and len(node.ops) == 1 and isinstance(node.ops[0], ast.In):
            if _is_query_expr(node.comparators[0]):
                if isinstance(node.left, ast.Constant) and isinstance(node.left.value, str):
                    keys.add(node.left.value)
    return keys


def extract_tp_client_methods(client_rs: str) -> dict[str, str]:
    clean = _strip_rust_comments(client_rs)
    fn_re = re.compile(r"\bpub\s+async\s+fn\s+(\w+)\s*\(")
    methods: dict[str, str] = {}
    for impl_m in re.finditer(r"\bimpl\s+TpClient\s*\{", clean):
        open_idx, close_idx = _find_rust_braced_block(clean, impl_m.start())
        body = clean[open_idx + 1 : close_idx]
        for m in fn_re.finditer(body):
            name = m.group(1)
            fn_open, fn_close = _find_rust_braced_block(body, m.end())
            methods[name] = body[fn_open + 1 : fn_close]
    return methods


def validate_tp_client_routes_and_params(client_rs: str) -> list[str]:
    methods = extract_tp_client_methods(client_rs)
    verb_map = {
        "get_json": "GET",
        "open_sse": "GET",
        "delete_json": "DELETE",
        "post_json": "POST",
        "post_json_with_origin": "POST",
        "post_config_json": "POST",
        "put_json": "PUT",
    }
    errors: list[str] = []
    for name, chunk in methods.items():
        qkeys_in_fn: set[str] = set()
        for qm in re.finditer(r"format_query_path\([^,]+,\s*&\[([^\]]*)\]", chunk, re.S):
            qkeys_in_fn.update(re.findall(r'\(\s*"([a-zA-Z0-9_]+)"', qm.group(1)))
        for vm in re.finditer(r"params\s*=\s*vec!\[([^\]]*)\]", chunk, re.S):
            qkeys_in_fn.update(re.findall(r'\(\s*"([a-zA-Z0-9_]+)"', vm.group(1)))
        for pm in re.finditer(r'params\.push\(\(\s*"([a-zA-Z0-9_]+)"', chunk):
            qkeys_in_fn.add(pm.group(1))
        has_dynamic_query = "format_query_path" in chunk

        calls: list[tuple[str, str, bool, set[str]]] = []
        for cm in re.finditer(
            r"self\s*\.\s*(get_json|open_sse|delete_json|post_json|post_json_with_origin|post_config_json|put_json)"
            r"(?:::<[^>]+>)?\s*\(([^;]+)",
            chunk,
        ):
            verb = verb_map[cm.group(1)]
            args = cm.group(2)
            direct = re.search(r'"(/api/[^"]+)"', args)
            if direct:
                raw_p = direct.group(1)
                base, sep, qs = raw_p.partition("?")
                keys = {kv.split("=", 1)[0] for kv in qs.split("&") if kv} if sep else set()
                calls.append((verb, base, bool(sep), keys))
            elif re.search(r"\bpath\b", args):
                for raw_p in re.findall(r'"(/api/[^"]+)"', chunk):
                    base, sep, qs = raw_p.partition("?")
                    keys = set(qkeys_in_fn)
                    if sep:
                        keys.update(kv.split("=", 1)[0] for kv in qs.split("&") if kv)
                    calls.append((verb, base, bool(sep) or has_dynamic_query, keys))
        for bm in re.finditer(
            r"self\s*\.\s*build_request\(\s*Method::(GET|POST|PUT|DELETE)\s*,\s*([^,)]+)",
            chunk,
        ):
            verb, path_arg = bm.group(1), bm.group(2).strip()
            lit_m = re.fullmatch(r'"(/api/[^"]+)"', path_arg)
            if lit_m:
                raw_p = lit_m.group(1)
                base, sep, qs = raw_p.partition("?")
                keys = {kv.split("=", 1)[0] for kv in qs.split("&") if kv} if sep else set()
                calls.append((verb, base, bool(sep), keys))
            elif path_arg == "path":
                for raw_p in re.findall(r'"(/api/[^"]+)"', chunk):
                    base, sep, qs = raw_p.partition("?")
                    keys = set(qkeys_in_fn)
                    if sep:
                        keys.update(kv.split("=", 1)[0] for kv in qs.split("&") if kv)
                    calls.append((verb, base, bool(sep) or has_dynamic_query, keys))

        for verb, base, has_q, keys in calls:
            if "{tool}" in base:
                tools = ("codex",) if verb == "GET" else ("claude", "codex", "agy")
                targets = [base.replace("{tool}", t) for t in tools]
            else:
                targets = [base]
            for path in targets:
                route = routes.ROUTES.get(verb, {}).get(path)
                if route is None:
                    errors.append(f"TpClient::{name}: unknown route {verb} {path}")
                    continue
                if route.query is routes.Query.EXACT and has_q:
                    errors.append(
                        f"TpClient::{name}: {verb} {path} is Query.EXACT but sends query {sorted(keys)}"
                    )
                if route.query is routes.Query.REQUIRED and not has_q:
                    errors.append(
                        f"TpClient::{name}: {verb} {path} is Query.REQUIRED but sends no query"
                    )
                if keys and verb in ("GET", "DELETE"):
                    accepted = _extract_python_handler_query_keys(route.handler)
                    unknown = keys - accepted
                    if unknown:
                        errors.append(
                            f"TpClient::{name}: {verb} {path} sends unknown query param(s) "
                            f"{sorted(unknown)} (handler accepts {sorted(accepted)})"
                        )
    return errors


def validate_tp_client_parameter_contracts(client_rs: str) -> list[str]:
    """Verify exact query/body parameter contracts for endpoints with prior mismatches."""
    methods = extract_tp_client_methods(client_rs)
    errors: list[str] = []

    check_log = methods.get("fetch_repo_check_log", "")
    if '"run"' not in check_log or '"name"' not in check_log:
        errors.append('TpClient::fetch_repo_check_log must send query params "run" and "name"')
    if '"run_id"' in check_log or '"idx"' in check_log:
        errors.append('TpClient::fetch_repo_check_log must not send legacy "run_id" or "idx" params')

    get_inst = methods.get("fetch_agent_instruction_file", "")
    if '"file"' not in get_inst:
        errors.append('TpClient::fetch_agent_instruction_file must send query param "file"')

    save_inst = methods.get("save_agent_instruction_file", "")
    for key in ("file", "content", "revision"):
        if f'"{key}"' not in save_inst:
            errors.append(f'TpClient::save_agent_instruction_file must send body field "{key}"')

    lan_me = methods.get("lan_me", "")
    if "me.local" not in lan_me or "me.login" not in lan_me or "is_empty()" not in lan_me:
        errors.append(
            "TpClient::lan_me must handle HTTP 200 responses by checking me.local or non-empty me.login"
        )
    return errors


def validate_desktop_empty_string_guards(settings_rs: str, start_update_rs: str) -> list[str]:
    """Verify finding 80: Asana workspace empty string serialization is never treated as selected."""
    errors: list[str] = []
    if "pub fn active_workspace" not in settings_rs or "trim()" not in settings_rs or "is_empty()" not in settings_rs:
        errors.append("AsanaStatus::active_workspace must trim and reject empty workspace strings")
    if "pub fn is_ready" not in settings_rs or "active_workspace().is_some()" not in settings_rs:
        errors.append("AsanaStatus::is_ready must gate readiness on active_workspace().is_some()")
    if "workspace.is_some()" in _strip_rust_comments(start_update_rs):
        errors.append("start_update_view.rs must not check workspace.is_some() directly; use is_ready()")
    if "is_ready()" not in _strip_rust_comments(start_update_rs):
        errors.append("start_update_view.rs must call AsanaStatus::is_ready()")
    return errors


class DesktopDomainAndRouteContractTest(unittest.TestCase):
    def test_python_enums_match_tp_core_enums(self):
        types_rs = TP_CORE_TYPES_RS.read_text(encoding="utf-8")
        board_rs = TP_CORE_BOARD_RS.read_text(encoding="utf-8")
        monitoring_rs = TP_CORE_MONITORING_RS.read_text(encoding="utf-8")
        release_rs = TP_CORE_RELEASE_RS.read_text(encoding="utf-8")
        automations_rs = TP_CORE_AUTOMATIONS_RS.read_text(encoding="utf-8")
        gardener_rs = TP_CORE_GARDENER_RS.read_text(encoding="utf-8")

        # Exact order parity for Stage / STAGE_ORDER
        rs_stages = extract_rust_macro_domain_enum(types_rs, "Stage")
        self.assertEqual(rs_stages, [s.value for s in domain.Stage])
        self.assertEqual(rs_stages, [s.value for s in pipeline.STAGE_ORDER])

        macro_pairs = [
            ("RunState", domain.RunState),
            ("RunOrigin", domain.RunOrigin),
            ("WorkspaceStatus", domain.WorkspaceStatus),
            ("BlockReason", domain.BlockReason),
            ("PrState", domain.PRState),
            ("PrMergeable", domain.PRMergeable),
            ("CheckStatus", domain.CheckStatus),
            ("ReviewVerdict", domain.ReviewVerdict),
            ("StagingDiffVerdict", domain.StagingDiffVerdict),
            ("ReleaseStatus", domain.ReleaseStatus),
        ]
        for rs_name, py_enum in macro_pairs:
            with self.subTest(rs_name=rs_name):
                rs_vals = extract_rust_macro_domain_enum(types_rs, rs_name)
                self.assertEqual(set(rs_vals), {e.value for e in py_enum})
                self.assertEqual(len(rs_vals), len(set(rs_vals)))

        serde_pairs = [
            (types_rs, "NotificationPriority", domain.NotificationPriority),
            (automations_rs, "RoutineScheduleKind", domain.RoutineScheduleKind),
            (automations_rs, "RoutineNotifyMode", domain.RoutineNotifyMode),
            (automations_rs, "RoutineRunStatus", domain.RoutineRunStatus),
            (automations_rs, "RoutineRunTrigger", domain.TriggerSource),
            (gardener_rs, "GardenerRunTrigger", domain.TriggerSource),
            (gardener_rs, "GardenerRunStatus", domain.GardenerRunStatus),
            (gardener_rs, "GardenerProposalStatus", domain.GardenerProposalStatus),
            (gardener_rs, "ReviewFindingStatus", domain.ReviewFindingStatus),
            (gardener_rs, "GardenMode", gardener_common.GARDEN_MODES),
            (gardener_rs, "GardenInterval", gardener_common.GARDEN_INTERVALS),
        ]
        for src, rs_name, expected in serde_pairs:
            with self.subTest(rs_name=rs_name):
                rs_vals = extract_rust_serde_enum(src, rs_name)
                expected_vals = (
                    {e.value for e in expected}
                    if isinstance(expected, type) and issubclass(expected, StrEnum)
                    else set(expected)
                )
                self.assertEqual(set(rs_vals), expected_vals)
                self.assertEqual(len(rs_vals), len(set(rs_vals)))

        # Constant sets in board.rs / release.rs / gardener.rs / monitoring.rs
        self.assertEqual(set(extract_rust_str_array_const(board_rs, "BLOCKED_STAGES")), {s.value for s in domain.BLOCKED_STAGES})
        self.assertEqual(set(extract_rust_str_array_const(board_rs, "DROPPABLE_STAGES")), {s.value for s in domain.DROPPABLE_STAGES})
        self.assertEqual(set(extract_rust_str_array_const(release_rs, "LIVE_RELEASE_STATUSES")), {s.value for s in domain.ACTIVE_RELEASE_STATUSES})
        self.assertEqual(set(extract_rust_tuple_keys_const(gardener_rs, "FINDING_CATEGORIES")), set(review_findings.FINDING_CATEGORIES))

        filter_variants = extract_rust_review_verdict_filters(monitoring_rs)
        expected_variants = [
            "".join(part.capitalize() for part in v.name.split("_"))
            for v in domain.ReviewVerdict
        ]
        self.assertEqual(filter_variants, expected_variants)

    def test_tp_client_routes_methods_and_query_params_match_backend(self):
        client_rs = TP_CORE_CLIENT_RS.read_text(encoding="utf-8")
        self.assertEqual(validate_tp_client_routes_and_params(client_rs), [])
        self.assertEqual(validate_tp_client_parameter_contracts(client_rs), [])
        self.assertEqual(
            validate_desktop_empty_string_guards(
                TP_CORE_SETTINGS_RS.read_text(encoding="utf-8"),
                TP_DESKTOP_START_VIEW_RS.read_text(encoding="utf-8"),
            ),
            [],
        )

    def test_http_empty_string_and_required_param_contracts(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            _fast_db.seed_empty_db(root / "tp.db")
            with (
                mock.patch.dict(os.environ, TP_MODE="host", ASANA_PAT="fake-token"),
                mock.patch.object(runtime, "DB_PATH", root / "tp.db"),
                mock.patch.object(connection, "_main_connections", {}),
                mock.patch.object(server, "ROOT", root),
                mock.patch.object(operations, "ROOT", root),
                mock.patch.object(config, "backup_dir", return_value=root / "backups"),
                mock.patch.object(connections, "_asana_me", return_value={"connected": True, "name": "Test", "workspaces": []}),
            ):
                config_io.config_cache_clear()
                self.addCleanup(config_io.config_cache_clear)
                self.addCleanup(
                    lambda: [connection.close_db(c) for c in list(connection._main_connections.values())]
                )
                config.update_many(
                    [{"scope": "global", "value": {"asana_enabled": True, "asana_workspace_gid": ""}}],
                    actor="cli",
                )
                with ThreadingHTTPServer(("127.0.0.1", 0), server.H) as srv:
                    t = threading.Thread(target=srv.serve_forever, args=(0.005,), daemon=True)
                    t.start()
                    try:
                        # /api/asana/status serializes empty string when workspace is unset (finding 80)
                        with closing(http.client.HTTPConnection("127.0.0.1", srv.server_port, timeout=5)) as conn:
                            conn.request("GET", "/api/asana/status")
                            resp = conn.getresponse()
                            body = json.loads(resp.read())
                        self.assertEqual(resp.status, 200)
                        self.assertEqual(body["workspace"], "")

                        # /api/config/check-log expects `run`/`name`, not `run_id`/`idx` (finding 79)
                        with closing(http.client.HTTPConnection("127.0.0.1", srv.server_port, timeout=5)) as conn:
                            conn.request("GET", "/api/config/check-log?run_id=1&idx=0")
                            resp = conn.getresponse()
                            resp.read()
                        self.assertEqual(resp.status, 404)

                        # /api/config/agent-instruction-file POST requires `file`, `content`, `revision`
                        with closing(http.client.HTTPConnection("127.0.0.1", srv.server_port, timeout=5)) as conn:
                            payload = json.dumps({"content": "hi", "revision": "r1"}).encode()
                            conn.request("POST", "/api/config/agent-instruction-file", body=payload, headers={"Content-Type": "application/json"})
                            resp = conn.getresponse()
                            resp.read()
                        self.assertEqual(resp.status, 400)
                    finally:
                        srv.shutdown()
                        t.join(timeout=2)

            # /api/lan/me returns 200 {login: None} when unauthenticated in Docker mode (PR #370)
            with (
                mock.patch.dict(os.environ, TP_MODE="docker", TP_ADMINS="admin"),
                mock.patch.object(runtime, "DB_PATH", root / "tp.db"),
                mock.patch.object(connection, "_main_connections", {}),
                mock.patch.object(server, "ROOT", root),
            ):
                with ThreadingHTTPServer(("127.0.0.1", 0), server.H) as srv:
                    t = threading.Thread(target=srv.serve_forever, args=(0.005,), daemon=True)
                    t.start()
                    try:
                        with closing(http.client.HTTPConnection("127.0.0.1", srv.server_port, timeout=5)) as conn:
                            conn.request("GET", "/api/lan/me")
                            resp = conn.getresponse()
                            body = json.loads(resp.read())
                        self.assertEqual(resp.status, 200)
                        self.assertFalse(body["local"])
                        self.assertIsNone(body["login"])
                    finally:
                        srv.shutdown()
                        t.join(timeout=2)


if __name__ == "__main__":
    unittest.main()
