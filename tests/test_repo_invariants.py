"""Mechanical repository invariants enforced on every PR (TOOTHPASTE-238)."""
from __future__ import annotations

import ast
import re
import subprocess
import sys
import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TICKET_PILOT_DIR = ROOT / "ticket_pilot"
SCRIPTS_DIR = ROOT / "scripts"
TESTS_DIR = ROOT / "tests"
PROMPTS_DIR = ROOT / "prompts"

# Python 3.14 adds top-level `compression` package; keep allowed on older CI runners too.
STDLIB_NAMES = set(sys.stdlib_module_names) | {"compression"}

FORBIDDEN_TRACKED_PREFIXES = ("data/", "web/node_modules/", "web/dist/")
FORBIDDEN_TRACKED_FILES = {
    "config/settings.json",
    "config/project_map.json",
    "docker/.env",
    "docker/compose.override.yaml",
    "web/tsconfig.tsbuildinfo",
}

ASANA_WRITE_ALLOWLIST = {
    "ticket_pilot/asana_write.py",
    "ticket_pilot/release.py",
    "ticket_pilot/ticket_write.py",
    "ticket_pilot/integrations/asana.py",
}

WORKTREE_REMOVE_ALLOWLIST = {
    "ticket_pilot/runner.py",
    "ticket_pilot/cleanup.py",
}

LEGACY_ORCA_ALLOWLIST = frozenset({
    "ticket_pilot/storage/schema.py",
    "ticket_pilot/storage/migrations.py",
})

_LEGACY_ORCA_RE = re.compile(
    r"\b(?:orca_json|mirror_orca|ORCA_ROOT_PATH|ORCA_WORKTREE_PATH|orca_repo_id|orca)\b|~/orca/workspaces",
    re.IGNORECASE,
)

DEAD_SYMBOL_ALLOWLIST: frozenset[tuple[str, str]] = frozenset()

# `ticket_pilot.domain` holds zero-dependency enums, record types, and `sql_check_in`
# helpers shared by `storage/schema.py` and `storage/migrations.py`, so it lives in
# foundation while business/workflow modules belong to the `domain` layer.
ARCH_FOUNDATION_MODULES = frozenset({
    "ticket_pilot",
    "ticket_pilot.domain",
    "ticket_pilot.effects",
    "ticket_pilot.runtime",
    "ticket_pilot.secrets",
})
ARCH_CONFIG_RUNTIME_MODULES = frozenset({
    "ticket_pilot.config_runtime",
})
ARCH_INTEGRATION_EXTRA_MODULES = frozenset({
    "ticket_pilot.notion",
})
ARCH_AGENT_SUPPORT_MODULES = frozenset({
    "ticket_pilot.antigravity",
    "ticket_pilot.chat_usage",
})

ARCH_LAYER_ALLOWED_DEPS: dict[str, frozenset[str]] = {
    "foundation": frozenset({"foundation"}),
    "storage": frozenset({"foundation", "storage"}),
    "config_runtime": frozenset({"foundation", "storage", "config_runtime"}),
    "integrations": frozenset({"foundation", "config_runtime", "integrations"}),
    "agents": frozenset({"foundation", "agents"}),
    "domain": frozenset({"foundation", "storage", "config_runtime", "integrations", "agents", "domain"}),
    "http_api": frozenset({"foundation", "storage", "config_runtime", "integrations", "agents", "domain", "http_api"}),
    "server": frozenset({"foundation", "storage", "config_runtime", "integrations", "agents", "domain", "http_api", "server"}),
    "tick": frozenset({"foundation", "storage", "config_runtime", "integrations", "agents", "domain", "server", "tick"}),
    "cli": frozenset({"foundation", "storage", "config_runtime", "integrations", "agents", "domain", "server", "tick", "cli"}),
}

LAZY_IMPORT_ALLOWLIST: frozenset[tuple[str, str]] = frozenset()

FRAMEWORK_METHOD_NAMES = frozenset({
    "do_GET",
    "do_POST",
    "do_PUT",
    "do_DELETE",
    "do_HEAD",
    "do_OPTIONS",
    "do_PATCH",
    "log_message",
})

# Existing non-strict files under ticket_pilot/ and scripts/ (TOOTHPASTE-294).
# Any brand-new Python file in those directories must be added to [tool.pyright].strict instead.
PYRIGHT_LEGACY_NON_STRICT = frozenset({
    "ticket_pilot/accounts.py",
    "ticket_pilot/agent_instructions.py",
    "ticket_pilot/agents/__init__.py",
    "ticket_pilot/agents/agy.py",
    "ticket_pilot/agents/claude.py",
    "ticket_pilot/agents/codex.py",
    "ticket_pilot/agents/stream.py",
    "ticket_pilot/antigravity.py",
    "ticket_pilot/asana_write.py",
    "ticket_pilot/automation.py",
    "ticket_pilot/briefs.py",
    "ticket_pilot/chat.py",
    "ticket_pilot/chat_usage.py",
    "ticket_pilot/checks.py",
    "ticket_pilot/cleanup.py",
    "ticket_pilot/cli.py",
    "ticket_pilot/codex_usage.py",
    "ticket_pilot/config.py",
    "ticket_pilot/config_schema.py",
    "ticket_pilot/config_store.py",
    "ticket_pilot/config_trials.py",
    "ticket_pilot/config_validation.py",
    "ticket_pilot/deploy.py",
    "ticket_pilot/dev_package.py",
    "ticket_pilot/devserver.py",
    "ticket_pilot/diffs.py",
    "ticket_pilot/dispatch.py",
    "ticket_pilot/docker_update.py",
    "ticket_pilot/docker_update_manager.py",
    "ticket_pilot/gardener/__init__.py",
    "ticket_pilot/gardener/common.py",
    "ticket_pilot/gardener/proposals.py",
    "ticket_pilot/gardener/prose_audit.py",
    "ticket_pilot/gardener/recurrence.py",
    "ticket_pilot/gardener/runs.py",
    "ticket_pilot/gardener/signals.py",
    "ticket_pilot/gardener/state.py",
    "ticket_pilot/http_api/agent_mcp.py",
    "ticket_pilot/http_api/chat.py",
    "ticket_pilot/http_api/connections.py",
    "ticket_pilot/http_api/gardener.py",
    "ticket_pilot/http_api/operations.py",
    "ticket_pilot/http_api/routes.py",
    "ticket_pilot/http_api/routines.py",
    "ticket_pilot/http_api/settings.py",
    "ticket_pilot/http_api/skills.py",
    "ticket_pilot/http_api/stream.py",
    "ticket_pilot/http_api/tickets.py",
    "ticket_pilot/lan.py",
    "ticket_pilot/mcp_config.py",
    "ticket_pilot/metrics.py",
    "ticket_pilot/metrics_ci.py",
    "ticket_pilot/metrics_usage.py",
    "ticket_pilot/migrate.py",
    "ticket_pilot/milestone.py",
    "ticket_pilot/mode.py",
    "ticket_pilot/notifications.py",
    "ticket_pilot/notion.py",
    "ticket_pilot/notion_membership.py",
    "ticket_pilot/notion_stages.py",
    "ticket_pilot/notion_tickets.py",
    "ticket_pilot/notion_write.py",
    "ticket_pilot/onboard.py",
    "ticket_pilot/pipeline.py",
    "ticket_pilot/pr_tracking.py",
    "ticket_pilot/precheck.py",
    "ticket_pilot/release.py",
    "ticket_pilot/release_checks.py",
    "ticket_pilot/review.py",
    "ticket_pilot/review_findings.py",
    "ticket_pilot/routine_builder.py",
    "ticket_pilot/routine_lifecycle.py",
    "ticket_pilot/routine_schedule.py",
    "ticket_pilot/routine_store.py",
    "ticket_pilot/routines.py",
    "ticket_pilot/runner.py",
    "ticket_pilot/server.py",
    "ticket_pilot/setup.py",
    "ticket_pilot/skills.py",
    "ticket_pilot/storage/migrations.py",
    "ticket_pilot/storage/records.py",
    "ticket_pilot/sysjobs.py",
    "ticket_pilot/themes.py",
    "ticket_pilot/tick.py",
    "ticket_pilot/ticket_history.py",
    "ticket_pilot/ticket_sync.py",
    "ticket_pilot/ticket_write.py",
    "ticket_pilot/track.py",
    "ticket_pilot/update.py",
    "ticket_pilot/usage.py",
    "ticket_pilot/wake.py",
    "ticket_pilot/worktree_dev.py",
})

TOKEN_SINKS = {
    "print",
    "event",
    "log",
    "logging.debug",
    "logging.info",
    "logging.warning",
    "logging.warn",
    "logging.error",
    "logging.critical",
    "logging.exception",
    "logging.log",
    "logger.debug",
    "logger.info",
    "logger.warning",
    "logger.warn",
    "logger.error",
    "logger.critical",
    "logger.exception",
    "logger.log",
    "sys.stdout.write",
    "sys.stderr.write",
    "warnings.warn",
    "json.dumps",
}

PORT_BIND_CALLS = {
    "bind",
    "HTTPServer",
    "ThreadingHTTPServer",
    "TCPServer",
    "ThreadingTCPServer",
    "UDPServer",
    "ThreadingUDPServer",
    "create_server",
}

_WORKTREE_REMOVE_PROMPT_PATTERNS = (
    re.compile(r"\bgit\s+(?:-C\s+\S+\s+)*worktree\s+remove\b", re.IGNORECASE),
    re.compile(r"\brunner\.remove\b", re.IGNORECASE),
    re.compile(r"\borca\s+worktree\s+rm\b", re.IGNORECASE),
    re.compile(r"\bgh\s+pr\s+(?:merge|review|create|close)\b", re.IGNORECASE),
    re.compile(r"\bgit\s+(?:-C\s+\S+\s+)*(?:push|merge(?!-tree\b|-base\b)|rebase|cherry-pick|reset|commit|checkout|switch)\b", re.IGNORECASE),
    re.compile(r"\bgit\s+(?:-C\s+\S+\s+)*branch\s+-[dD]\b", re.IGNORECASE),
    re.compile(
        r"(?:\b(?:bin/)?tp|\{\{TP\}\})\s+"
        r"(?:deploy|deploy-cancel|deploys|approve|approvals|milestone-done|milestones|release-tick|release-tag|cleanup(?![-\w])|drop|update)\b",
        re.IGNORECASE,
    ),
)

CLI_GUIDE_INTERNAL_SUBCOMMANDS = frozenset({
    "adopt",
    "approvals",
    "attach",
    "cleanup",
    "cleanup-queue",
    "cleanup-verdict",
    "deploy-cancel",
    "deploys",
    "diff-note",
    "diff-queue",
    "diff-scan",
    "dispatch",
    "list",
    "map-load",
    "milestones",
    "precheck-cleanup",
    "precheck-diff",
    "precheck-dispatch",
    "precheck-review",
    "release-status",
    "release-tick",
    "review-queue",
    "review-start",
    "scan",
    "serve",
    "sync",
    "track",
    "triage-list",
})
_WORKTREE_REMOVE_STR_RE = re.compile(r"\bgit\b.*\bworktree\b.*\bremove\b", re.IGNORECASE)
_WITHOUT_ROWID_CREATE_RE = re.compile(
    r"CREATE\s+TABLE\s+(?:IF\s+NOT\s+EXISTS\s+)?(?:\"?([A-Za-z_][A-Za-z0-9_]*)\"?)\s*\([^;]*?\)\s*WITHOUT\s+ROWID\b",
    re.IGNORECASE | re.DOTALL,
)
_ROWID_REF_RE = re.compile(r"(?<!_)\b(?:rowid|_rowid_|oid)\b", re.IGNORECASE)
_WITHOUT_ROWID_CLAUSE_RE = re.compile(r"\bWITHOUT\s+ROWID\b", re.IGNORECASE)


def _iter_py_files(*dirs: Path) -> list[Path]:
    files: list[Path] = []
    for d in dirs:
        if d.exists():
            files.extend(sorted(d.rglob("*.py")))
    return files


def _rel(path: Path) -> str:
    return path.relative_to(ROOT).as_posix()


def _dotted_name(node: ast.AST) -> str:
    if isinstance(node, ast.Name):
        return node.id
    if isinstance(node, ast.Attribute):
        base = _dotted_name(node.value)
        return f"{base}.{node.attr}" if base else node.attr
    return ""


def _const_str(node: ast.AST) -> str | None:
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return node.value
    return None


def _const_num(node: ast.AST) -> float | None:
    if isinstance(node, ast.Constant) and isinstance(node.value, (int, float)) and not isinstance(node.value, bool):
        return float(node.value)
    return None


def _is_none_const(node: ast.AST) -> bool:
    return isinstance(node, ast.Constant) and node.value is None


def check_stdlib_imports(rel_path: str, source: str, local_modules: set[str]) -> list[str]:
    tree = ast.parse(source, rel_path)
    allowed = STDLIB_NAMES | local_modules
    errors: list[str] = []
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            for alias in node.names:
                top = alias.name.split(".")[0]
                if top not in allowed:
                    errors.append(f"{rel_path}:{node.lineno}: non-stdlib import '{alias.name}'")
        elif isinstance(node, ast.ImportFrom):
            if node.level == 0 and node.module:
                top = node.module.split(".")[0]
                if top not in allowed:
                    errors.append(f"{rel_path}:{node.lineno}: non-stdlib import 'from {node.module}'")
    return errors


def check_forbidden_tracked_paths(paths: list[str]) -> list[str]:
    errors: list[str] = []
    for p in paths:
        norm = p.replace("\\", "/")
        if norm in FORBIDDEN_TRACKED_FILES or any(norm.startswith(prefix) for prefix in FORBIDDEN_TRACKED_PREFIXES):
            errors.append(f"forbidden tracked path: {norm}")
    return errors


def _collect_asana_imports(tree: ast.AST) -> tuple[set[str], set[str], set[str]]:
    asana_mod_aliases: set[str] = set()
    asana_fn_aliases: set[str] = set()
    asana_tok_aliases: set[str] = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            for alias in node.names:
                if alias.name == "ticket_pilot.integrations.asana":
                    asana_mod_aliases.add(alias.asname or "ticket_pilot.integrations.asana")
        elif isinstance(node, ast.ImportFrom):
            mod = node.module or ""
            is_asana_mod = (mod == "ticket_pilot.integrations.asana") or (
                node.level >= 1 and mod in ("integrations.asana", "asana")
            )
            is_pkg = (mod == "ticket_pilot.integrations") or (node.level >= 1 and mod in ("", "integrations"))
            if is_asana_mod:
                for alias in node.names:
                    local = alias.asname or alias.name
                    if alias.name == "asana":
                        asana_fn_aliases.add(local)
                    elif alias.name == "asana_token":
                        asana_tok_aliases.add(local)
            elif is_pkg:
                for alias in node.names:
                    if alias.name == "asana":
                        asana_mod_aliases.add(alias.asname or "asana")
    return asana_mod_aliases, asana_fn_aliases, asana_tok_aliases


def check_asana_writes(rel_path: str, source: str) -> list[str]:
    if rel_path in ASANA_WRITE_ALLOWLIST:
        return []
    tree = ast.parse(source, rel_path)
    core_aliases, asana_fn_aliases, _ = _collect_asana_imports(tree)
    errors: list[str] = []

    for node in ast.walk(tree):
        if not isinstance(node, ast.Call):
            continue
        fn_name = _dotted_name(node.func)
        is_asana_call = fn_name in asana_fn_aliases or any(fn_name == f"{c}.asana" for c in core_aliases)
        if is_asana_call:
            method_node = node.args[0] if node.args else None
            body_node = node.args[3] if len(node.args) >= 4 else None
            for kw in node.keywords:
                if kw.arg == "method":
                    method_node = kw.value
                elif kw.arg in ("body", "data"):
                    body_node = kw.value
            method_val = _const_str(method_node) if method_node is not None else None
            if method_val is None or method_val.upper() != "GET":
                errors.append(f"{rel_path}:{node.lineno}: non-GET Asana call outside allowlist: {ast.unparse(node)}")
            elif body_node is not None and not _is_none_const(body_node):
                errors.append(f"{rel_path}:{node.lineno}: Asana call with body outside allowlist: {ast.unparse(node)}")
            continue

        if fn_name in ("urllib.request.Request", "Request"):
            url_node = node.args[0] if node.args else None
            method_node = None
            data_node = node.args[1] if len(node.args) >= 2 else None
            for kw in node.keywords:
                if kw.arg == "url":
                    url_node = kw.value
                elif kw.arg == "method":
                    method_node = kw.value
                elif kw.arg == "data":
                    data_node = kw.value
            url_has_asana = url_node is not None and any(
                isinstance(sub, ast.Constant) and isinstance(sub.value, str) and "app.asana.com" in sub.value
                for sub in ast.walk(url_node)
            )
            if url_has_asana:
                method_val = _const_str(method_node) if method_node is not None else "GET"
                has_data = data_node is not None and not _is_none_const(data_node)
                if method_val is None or method_val.upper() != "GET" or has_data:
                    errors.append(f"{rel_path}:{node.lineno}: non-GET Asana HTTP Request outside allowlist")
    return errors


def _expr_references_token(node: ast.AST, token_vars: set[str], core_aliases: set[str], tok_aliases: set[str]) -> bool:
    for sub in ast.walk(node):
        if isinstance(sub, ast.Call):
            fn = _dotted_name(sub.func)
            if fn in tok_aliases or fn == "asana_token" or any(fn == f"{c}.asana_token" for c in core_aliases):
                return True
        elif isinstance(sub, ast.Name) and sub.id in token_vars:
            return True
    return False


def _is_token_sink(fn_name: str) -> bool:
    if fn_name in TOKEN_SINKS:
        return True
    parts = fn_name.split(".")
    if len(parts) >= 2 and parts[-2] in ("logging", "logger", "log") and parts[-1] in (
        "debug", "info", "warning", "warn", "error", "critical", "exception", "log"
    ):
        return True
    return False


def _assign_target_names(target: ast.AST) -> list[str]:
    if isinstance(target, ast.Name):
        return [target.id]
    if isinstance(target, (ast.Tuple, ast.List)):
        out: list[str] = []
        for elt in target.elts:
            out.extend(_assign_target_names(elt))
        return out
    if isinstance(target, ast.Starred):
        return _assign_target_names(target.value)
    return []


def _walk_exprs_only(node: ast.AST):
    """Yield AST nodes within expressions without descending into child statement blocks."""
    yield node
    skip_blocks = isinstance(node, (ast.stmt, ast.excepthandler, ast.match_case))
    for field, value in ast.iter_fields(node):
        if skip_blocks and field in ("body", "orelse", "finalbody", "handlers"):
            continue
        if isinstance(value, ast.AST):
            yield from _walk_exprs_only(value)
        elif isinstance(value, list):
            for item in value:
                if isinstance(item, ast.AST):
                    yield from _walk_exprs_only(item)


def _scan_scope_for_token_leaks(
    rel_path: str,
    stmts: list[ast.stmt],
    core_aliases: set[str],
    tok_aliases: set[str],
    errors: list[str],
) -> None:
    token_vars: set[str] = set()

    def walk_stmt(stmt: ast.stmt) -> None:
        if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef)):
            _scan_scope_for_token_leaks(rel_path, stmt.body, core_aliases, tok_aliases, errors)
            return
        if isinstance(stmt, ast.ClassDef):
            for child in stmt.body:
                walk_stmt(child)
            return

        # Inspect only expressions belonging directly to this statement (never child blocks).
        for sub in _walk_exprs_only(stmt):
            if isinstance(sub, ast.NamedExpr) and _expr_references_token(sub.value, token_vars, core_aliases, tok_aliases):
                token_vars.add(sub.target.id)
            if isinstance(sub, ast.Call):
                fn = _dotted_name(sub.func)
                if _is_token_sink(fn):
                    for arg in sub.args:
                        if _expr_references_token(arg, token_vars, core_aliases, tok_aliases):
                            errors.append(f"{rel_path}:{sub.lineno}: asana_token() passed to output/log sink '{fn}'")
                    for kw in sub.keywords:
                        if _expr_references_token(kw.value, token_vars, core_aliases, tok_aliases):
                            errors.append(f"{rel_path}:{sub.lineno}: asana_token() passed to output/log sink '{fn}'")

        # Update token_vars on assignments / `with ... as tok:` in this scope.
        if isinstance(stmt, ast.Assign):
            if _expr_references_token(stmt.value, token_vars, core_aliases, tok_aliases):
                for target in stmt.targets:
                    token_vars.update(_assign_target_names(target))
        elif isinstance(stmt, ast.AnnAssign) and stmt.value is not None:
            if _expr_references_token(stmt.value, token_vars, core_aliases, tok_aliases):
                token_vars.update(_assign_target_names(stmt.target))
        elif isinstance(stmt, (ast.With, ast.AsyncWith)):
            for item in stmt.items:
                if item.optional_vars is not None and _expr_references_token(item.context_expr, token_vars, core_aliases, tok_aliases):
                    token_vars.update(_assign_target_names(item.optional_vars))

        # Recurse into compound statement blocks
        for field in ("body", "orelse", "finalbody"):
            children = getattr(stmt, field, None)
            if isinstance(children, list):
                for child in children:
                    if isinstance(child, ast.stmt):
                        walk_stmt(child)
        if isinstance(stmt, ast.Try):
            for h in stmt.handlers:
                for child in h.body:
                    walk_stmt(child)

    for s in stmts:
        walk_stmt(s)


def check_asana_token_leaks(rel_path: str, source: str) -> list[str]:
    tree = ast.parse(source, rel_path)
    core_aliases, _, tok_aliases = _collect_asana_imports(tree)
    errors: list[str] = []
    _scan_scope_for_token_leaks(rel_path, tree.body, core_aliases, tok_aliases, errors)
    return errors


def check_worktree_remove_py(rel_path: str, source: str) -> list[str]:
    if rel_path in WORKTREE_REMOVE_ALLOWLIST:
        return []
    tree = ast.parse(source, rel_path)
    runner_aliases: set[str] = set()
    remove_aliases: set[str] = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            for alias in node.names:
                if alias.name == "ticket_pilot.runner":
                    runner_aliases.add(alias.asname or "ticket_pilot.runner")
        elif isinstance(node, ast.ImportFrom):
            mod = node.module or ""
            is_runner = (mod == "ticket_pilot.runner") or (node.level >= 1 and mod == "runner")
            is_pkg = (mod == "ticket_pilot") or (node.level >= 1 and mod == "")
            if is_pkg:
                for alias in node.names:
                    if alias.name == "runner":
                        runner_aliases.add(alias.asname or "runner")
            elif is_runner:
                for alias in node.names:
                    if alias.name == "remove":
                        remove_aliases.add(alias.asname or "remove")

    errors: list[str] = []
    for node in ast.walk(tree):
        if isinstance(node, ast.Call):
            fn = _dotted_name(node.func)
            if fn in remove_aliases or any(fn == f"{r}.remove" for r in runner_aliases):
                errors.append(f"{rel_path}:{node.lineno}: runner.remove called outside allowlist: {ast.unparse(node)}")
            strs = [_const_str(a) for a in node.args]
            for a, b in zip(strs, strs[1:]):
                if a == "worktree" and b == "remove":
                    errors.append(f"{rel_path}:{node.lineno}: git worktree remove invocation outside allowlist")
        elif isinstance(node, (ast.List, ast.Tuple)):
            strs = [_const_str(e) for e in node.elts]
            for a, b in zip(strs, strs[1:]):
                if a == "worktree" and b == "remove":
                    errors.append(f"{rel_path}:{node.lineno}: git worktree remove command list outside allowlist")
        elif isinstance(node, ast.Constant) and isinstance(node.value, str):
            if _WORKTREE_REMOVE_STR_RE.search(node.value):
                errors.append(f"{rel_path}:{node.lineno}: git worktree remove string outside allowlist")
    return errors


def check_worktree_remove_prompt(rel_path: str, text: str) -> list[str]:
    errors: list[str] = []
    for idx, line in enumerate(text.splitlines(), 1):
        for pat in _WORKTREE_REMOVE_PROMPT_PATTERNS:
            if pat.search(line):
                errors.append(f"{rel_path}:{idx}: forbidden command in automation prompt: {line.strip()}")
                break
    return errors


def _strip_yaml_comment(line: str) -> str:
    in_single = False
    in_double = False
    for i, ch in enumerate(line):
        if ch == "'" and not in_double:
            in_single = not in_single
        elif ch == '"' and not in_single:
            in_double = not in_double
        elif ch == "#" and not in_single and not in_double and (i == 0 or line[i - 1].isspace()):
            return line[:i]
    return line


def _unquote_yaml(val: str) -> str:
    val = val.strip()
    if len(val) >= 2 and ((val[0] == val[-1] == '"') or (val[0] == val[-1] == "'")):
        return val[1:-1]
    return val


def check_compose_data_volume(compose_text: str) -> list[str]:
    """Ensure services.tp mounts /opt/tp/data from named volume `tp-data` (no host bind mount)."""
    lines = [_strip_yaml_comment(ln).rstrip() for ln in compose_text.splitlines()]
    lines = [ln for ln in lines if ln.strip()]

    # Locate top-level sections and services.tp.volumes + top-level volumes.
    tp_volumes: list[dict[str, str] | str] = []
    top_volumes: set[str] = set()

    section = None
    service = None
    svc_key = None
    tp_vol_indent: int | None = None
    cur_long_vol: dict[str, str] | None = None

    for raw in lines:
        indent = len(raw) - len(raw.lstrip(" "))
        stripped = raw.strip()
        if indent == 0 and stripped.endswith(":"):
            section = stripped[:-1].strip()
            service = None
            svc_key = None
            tp_vol_indent = None
            cur_long_vol = None
            continue

        if section == "volumes" and indent == 2 and ":" in stripped:
            vol_name = stripped.split(":", 1)[0].strip()
            top_volumes.add(vol_name)
            continue

        if section != "services":
            continue

        if indent == 2 and stripped.endswith(":"):
            service = stripped[:-1].strip()
            svc_key = None
            tp_vol_indent = None
            cur_long_vol = None
            continue

        if service != "tp":
            continue

        if indent == 4 and ":" in stripped:
            svc_key = stripped.split(":", 1)[0].strip()
            tp_vol_indent = None
            cur_long_vol = None
            continue

        if svc_key != "volumes":
            continue

        if stripped.startswith("- "):
            if tp_vol_indent is None:
                tp_vol_indent = indent
            item = stripped[2:].strip()
            if ":" in item and not any(item.startswith(k + ":") for k in ("type", "source", "target")):
                tp_volumes.append(_unquote_yaml(item))
                cur_long_vol = None
            else:
                cur_long_vol = {}
                tp_volumes.append(cur_long_vol)
                if ":" in item:
                    k, v = item.split(":", 1)
                    cur_long_vol[k.strip()] = _unquote_yaml(v)
        elif cur_long_vol is not None and tp_vol_indent is not None and indent > tp_vol_indent and ":" in stripped:
            k, v = stripped.split(":", 1)
            cur_long_vol[k.strip()] = _unquote_yaml(v)

    errors: list[str] = []
    found_named_data = False
    for entry in tp_volumes:
        if isinstance(entry, str):
            parts = entry.split(":")
            target = parts[1].rstrip("/") or "/" if len(parts) >= 2 else ""
            if target == "/opt/tp/data":
                src = parts[0]
                if src == "tp-data":
                    found_named_data = True
                else:
                    errors.append(f"docker/compose.yaml: /opt/tp/data must use named volume 'tp-data', got '{entry}'")
        elif isinstance(entry, dict) and (entry.get("target", "").rstrip("/") or "/") == "/opt/tp/data":
            if entry.get("type") == "volume" and entry.get("source") == "tp-data":
                found_named_data = True
            else:
                errors.append(f"docker/compose.yaml: /opt/tp/data must use volume 'tp-data', got {entry}")

    if not found_named_data:
        errors.append("docker/compose.yaml: services.tp.volumes must mount tp-data:/opt/tp/data")
    if "tp-data" not in top_volumes:
        errors.append("docker/compose.yaml: top-level volumes must declare 'tp-data'")
    return errors



def check_dockerfile_hardening(dockerfile_text: str) -> list[str]:
    """Ensure docker/Dockerfile keeps toolchains non-world-writable and pins/verifies supply-chain inputs."""
    errors: list[str] = []
    active_lines = [ln for ln in dockerfile_text.splitlines() if not ln.lstrip().startswith("#")]
    active = "\n".join(active_lines)

    if re.search(r"chmod\b[^\n]*(?:a\+r?wX?|[ao]\+w|777)[^\n]*/usr/local/(?:rustup|cargo)", active):
        errors.append("docker/Dockerfile: /usr/local/rustup and /usr/local/cargo must not be world-writable")
    if not re.search(r"chmod\s+-R\s+(?:go-w,a\+rX|a\+rX,go-w)\s+/usr/local/rustup\s+/usr/local/cargo", active):
        errors.append("docker/Dockerfile: must set read-only non-world-writable permissions on /usr/local/rustup and /usr/local/cargo")
    if "sh.rustup.rs" in active:
        errors.append("docker/Dockerfile: must not execute unverified sh.rustup.rs installer script")
    if "static.rust-lang.org/rustup/archive/" not in active or "sha256sum -c -" not in active:
        errors.append("docker/Dockerfile: must download rustup-init from official archive and verify SHA-256")

    for arg_name in (
        "RUSTUP_VERSION",
        "RUSTUP_INIT_SHA256_AMD64",
        "RUSTUP_INIT_SHA256_ARM64",
        "CLAUDE_CODE_VERSION",
        "CODEX_VERSION",
    ):
        if not re.search(rf"^ARG\s+{arg_name}=\S+", active, re.MULTILINE):
            errors.append(f"docker/Dockerfile: missing pinned default ARG {arg_name}=<value>")

    if '"@anthropic-ai/claude-code@${CLAUDE_CODE_VERSION}"' not in active:
        errors.append("docker/Dockerfile: @anthropic-ai/claude-code must be pinned with CLAUDE_CODE_VERSION ARG")
    if '"@openai/codex@${CODEX_VERSION}"' not in active:
        errors.append("docker/Dockerfile: @openai/codex must be pinned with CODEX_VERSION ARG")
    if not re.search(r"^USER\s+node\s*$", active, re.MULTILINE):
        errors.append("docker/Dockerfile: must run as non-root USER node")
    return errors


def check_fixed_port_bindings(rel_path: str, source: str) -> list[str]:
    tree = ast.parse(source, rel_path)
    errors: list[str] = []
    for node in ast.walk(tree):
        if not isinstance(node, ast.Call):
            continue
        fn = node.func
        name = fn.attr if isinstance(fn, ast.Attribute) else (fn.id if isinstance(fn, ast.Name) else "")
        if name not in PORT_BIND_CALLS or not node.args:
            continue
        addr = node.args[0]
        if isinstance(addr, (ast.Tuple, ast.List)) and len(addr.elts) == 2:
            port = addr.elts[1]
            if isinstance(port, ast.Constant) and isinstance(port.value, int) and not isinstance(port.value, bool) and port.value != 0:
                errors.append(f"{rel_path}:{node.lineno}: fixed port binding ({port.value}); use port 0")
    return errors


def discover_without_rowid_tables(root: Path = TICKET_PILOT_DIR) -> set[str]:
    tables: set[str] = set()
    for p in _iter_py_files(root):
        text = p.read_text(encoding="utf-8")
        for m in _WITHOUT_ROWID_CREATE_RE.finditer(text):
            tables.add(m.group(1))
    return tables


def check_without_rowid_queries(rel_path: str, source: str, tables: set[str]) -> list[str]:
    if not tables:
        return []
    table_re = re.compile(r"\b(?:" + "|".join(re.escape(t) for t in sorted(tables)) + r")\b", re.IGNORECASE)
    tree = ast.parse(source, rel_path)
    errors: list[str] = []
    for node in ast.walk(tree):
        if not isinstance(node, ast.Call):
            continue
        if not (isinstance(node.func, ast.Attribute) and node.func.attr in ("execute", "executemany", "executescript")):
            continue
        if not node.args:
            continue
        sql = _const_str(node.args[0])
        if not sql:
            continue
        if _WITHOUT_ROWID_CLAUSE_RE.search(sql):
            continue
        if table_re.search(sql) and _ROWID_REF_RE.search(sql):
            errors.append(f"{rel_path}:{node.lineno}: rowid referenced on WITHOUT ROWID table: {sql.strip()[:80]}")
    return errors


def _is_tempfile_call(node: ast.AST) -> bool:
    if not isinstance(node, ast.Call):
        return False
    fn = _dotted_name(node.func)
    return fn in (
        "tempfile.TemporaryDirectory",
        "tempfile.mkdtemp",
        "tempfile.NamedTemporaryFile",
        "TemporaryDirectory",
        "mkdtemp",
        "NamedTemporaryFile",
    )


def _has_resolve_call(node: ast.AST) -> bool:
    for sub in ast.walk(node):
        if isinstance(sub, ast.Call):
            if isinstance(sub.func, ast.Attribute) and sub.func.attr in ("resolve", "realpath"):
                return True
            if isinstance(sub.func, ast.Name) and sub.func.id == "realpath":
                return True
    return False


def _is_path_derivation(val: ast.AST, locals_set: set[str], attrs_set: set[str]) -> bool:
    for sub in ast.walk(val):
        if _is_tempfile_call(sub):
            return True
    uses_tmp = False
    for sub in ast.walk(val):
        if isinstance(sub, ast.Name) and sub.id in locals_set:
            uses_tmp = True
            break
        if isinstance(sub, ast.Attribute) and isinstance(sub.value, ast.Name) and sub.value.id == "self" and sub.attr in attrs_set:
            uses_tmp = True
            break
    if not uses_tmp:
        return False
    if isinstance(val, ast.Name) and val.id in locals_set:
        return True
    if isinstance(val, ast.BinOp) and isinstance(val.op, ast.Div):
        return True
    if isinstance(val, ast.Attribute) and val.attr == "name":
        return True
    if isinstance(val, ast.Call):
        fn = _dotted_name(val.func)
        if fn in ("Path", "str", "os.path.join"):
            return True
    return False


def check_unresolved_tempfile_assertions(rel_path: str, source: str) -> list[str]:
    tree = ast.parse(source, rel_path)
    errors: list[str] = []

    def check_method(fn: ast.FunctionDef, class_attrs: set[str]) -> None:
        local_tmp: set[str] = set()

        def is_unresolved_expr(expr: ast.AST) -> bool:
            if _has_resolve_call(expr):
                return False
            if isinstance(expr, ast.Name) and expr.id in local_tmp:
                return True
            if isinstance(expr, ast.Attribute) and isinstance(expr.value, ast.Name) and expr.value.id == "self" and expr.attr in class_attrs:
                return True
            if isinstance(expr, ast.Attribute) and expr.attr == "name":
                return is_unresolved_expr(expr.value)
            if isinstance(expr, ast.Call) and isinstance(expr.func, ast.Name) and expr.func.id in ("str", "Path") and expr.args:
                return is_unresolved_expr(expr.args[0])
            if isinstance(expr, ast.BinOp) and isinstance(expr.op, ast.Div):
                return is_unresolved_expr(expr.left)
            if isinstance(expr, ast.JoinedStr):
                return any(isinstance(v, ast.FormattedValue) and is_unresolved_expr(v.value) for v in expr.values)
            return False

        def walk_stmt(stmt: ast.stmt) -> None:
            if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                return
            if isinstance(stmt, (ast.With, ast.AsyncWith)):
                for item in stmt.items:
                    if _is_tempfile_call(item.context_expr) and isinstance(item.optional_vars, ast.Name):
                        local_tmp.add(item.optional_vars.id)
            elif isinstance(stmt, ast.Assign):
                resolved = _has_resolve_call(stmt.value)
                derived = _is_path_derivation(stmt.value, local_tmp, class_attrs)
                for target in stmt.targets:
                    if isinstance(target, ast.Name):
                        if resolved:
                            local_tmp.discard(target.id)
                        elif derived:
                            local_tmp.add(target.id)
            for sub in _walk_exprs_only(stmt):
                if isinstance(sub, ast.Call) and isinstance(sub.func, ast.Attribute) and sub.func.attr == "assertEqual":
                    for arg in sub.args[:2]:
                        if is_unresolved_expr(arg):
                            errors.append(
                                f"{rel_path}:{sub.lineno}: assertEqual uses unresolved tempfile path without .resolve()/realpath(): {ast.unparse(sub)}"
                            )
                            break
            for field in ("body", "orelse", "finalbody"):
                children = getattr(stmt, field, None)
                if isinstance(children, list):
                    for child in children:
                        if isinstance(child, ast.stmt):
                            walk_stmt(child)
            if isinstance(stmt, ast.Try):
                for h in stmt.handlers:
                    for child in h.body:
                        walk_stmt(child)

        for s in fn.body:
            walk_stmt(s)

    for node in tree.body:
        if isinstance(node, ast.ClassDef):
            unresolved_attrs: set[str] = set()
            for fn in node.body:
                if isinstance(fn, ast.FunctionDef) and fn.name in ("setUp", "setUpClass"):
                    local_tmp: set[str] = set()
                    for sub in ast.walk(fn):
                        if isinstance(sub, ast.Assign):
                            resolved = _has_resolve_call(sub.value)
                            derived = _is_path_derivation(sub.value, local_tmp, unresolved_attrs)
                            for target in sub.targets:
                                if isinstance(target, ast.Name):
                                    if resolved:
                                        local_tmp.discard(target.id)
                                    elif derived:
                                        local_tmp.add(target.id)
                                elif isinstance(target, ast.Attribute) and isinstance(target.value, ast.Name) and target.value.id == "self":
                                    if resolved:
                                        unresolved_attrs.discard(target.attr)
                                    elif derived:
                                        unresolved_attrs.add(target.attr)
            for fn in node.body:
                if isinstance(fn, ast.FunctionDef):
                    check_method(fn, unresolved_attrs)
        elif isinstance(node, ast.FunctionDef):
            check_method(node, set())
    return errors


def check_long_sleeps(rel_path: str, source: str, threshold: float = 0.5) -> list[str]:
    tree = ast.parse(source, rel_path)
    sleep_names: set[str] = set()
    time_aliases: set[str] = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            for alias in node.names:
                if alias.name == "time":
                    time_aliases.add(alias.asname or "time")
        elif isinstance(node, ast.ImportFrom) and node.module == "time":
            for alias in node.names:
                if alias.name == "sleep":
                    sleep_names.add(alias.asname or "sleep")

    errors: list[str] = []
    for node in ast.walk(tree):
        if not isinstance(node, ast.Call):
            continue
        fn = _dotted_name(node.func)
        if fn in sleep_names or any(fn == f"{t}.sleep" for t in time_aliases):
            dur = _const_num(node.args[0]) if node.args else None
            if dur is not None and dur >= threshold:
                errors.append(f"{rel_path}:{node.lineno}: fixed sleep >= {threshold}s ({dur}s); poll until deadline instead")
    return errors


def _parse_workflow_jobs(yml_text: str) -> dict[str, dict[str, object]]:
    """Extract job IDs, `needs`, and `strategy.matrix.os` from a GitHub Actions workflow."""
    jobs: dict[str, dict[str, object]] = {}
    in_jobs = False
    cur_job: str | None = None
    in_needs_block = False

    for raw in yml_text.splitlines():
        if not raw.strip() or raw.lstrip().startswith("#"):
            continue
        indent = len(raw) - len(raw.lstrip(" "))
        stripped = raw.strip()
        if indent == 0:
            in_jobs = stripped == "jobs:"
            cur_job = None
            in_needs_block = False
            continue
        if not in_jobs:
            continue
        if indent == 2 and stripped.endswith(":"):
            cur_job = stripped[:-1].strip()
            jobs[cur_job] = {"needs": [], "os_matrix": [], "body": []}
            in_needs_block = False
            continue
        if cur_job is None:
            continue
        jobs[cur_job]["body"].append(raw)  # type: ignore[union-attr]
        if indent == 4:
            in_needs_block = False
            if stripped.startswith("needs:"):
                rest = stripped.split(":", 1)[1].strip()
                if rest.startswith("[") and rest.endswith("]"):
                    items = [x.strip() for x in rest[1:-1].split(",") if x.strip()]
                    jobs[cur_job]["needs"] = items
                elif rest:
                    jobs[cur_job]["needs"] = [rest]
                else:
                    in_needs_block = True
        elif in_needs_block and indent == 6 and stripped.startswith("- "):
            jobs[cur_job]["needs"].append(stripped[2:].strip())
        elif indent >= 6 and stripped.startswith("os:") and "[" in stripped and "]" in stripped:
            inner = stripped[stripped.index("[") + 1 : stripped.rindex("]")]
            jobs[cur_job]["os_matrix"] = [x.strip().strip("'\"") for x in inner.split(",") if x.strip()]
    return jobs


def check_ci_workflows(test_yml: str, staging_yml: str) -> list[str]:
    errors: list[str] = []
    meta_conc = "github.event.action == 'edited' && !github.event.changes.base.ref.from && github.run_id || github.ref"

    # 1. run-name shapes
    if "format('test PR #{0} at {1}', github.event.pull_request.number, github.sha)" not in test_yml or "'PR metadata edited'" not in test_yml:
        errors.append("test.yml: run-name must match 'test PR #{0} at {1}' / 'PR metadata edited'")
    if "format('staging-ci PR #{0}', github.event.pull_request.number)" not in staging_yml or "'PR metadata edited'" not in staging_yml:
        errors.append("staging-ci.yml: run-name must match 'staging-ci PR #{0}' / 'PR metadata edited'")

    # 2. metadata-edit concurrency isolation & required check rename
    if meta_conc not in test_yml:
        errors.append("test.yml: concurrency.group must isolate metadata-only edits with github.run_id")
    if meta_conc not in staging_yml:
        errors.append("staging-ci.yml: concurrency.group must isolate metadata-only edits with github.run_id")
    if "'deployment-tests-passed'" not in test_yml or "'deployment-tests-metadata-edit'" not in test_yml:
        errors.append("test.yml: deployment-tests-passed must rename to deployment-tests-metadata-edit on metadata edits")
    if "'staging-ci-passed'" not in staging_yml or "'staging-ci-metadata-edit'" not in staging_yml:
        errors.append("staging-ci.yml: staging-ci-passed must rename to staging-ci-metadata-edit on metadata edits")

    # 3. test.yml: gate needs & jq list stay in sync with all workflow jobs
    test_jobs = _parse_workflow_jobs(test_yml)
    gate = test_jobs.get("deployment-tests-passed")
    if not gate:
        errors.append("test.yml: missing deployment-tests-passed gate job")
    else:
        gate_needs = set(gate["needs"])  # type: ignore[arg-type]
        expected_needs = set(test_jobs) - {"deployment-tests-passed"}
        if gate_needs != expected_needs:
            errors.append(f"test.yml: deployment-tests-passed needs {sorted(gate_needs)} != workflow jobs {sorted(expected_needs)}")

        # Expand needs (excluding eligibility pre-check `deployment-pr`) to job display names
        expanded_required: list[str] = []
        for jname in gate["needs"]:  # type: ignore[attr-defined]
            if jname == "deployment-pr":
                continue
            os_list = test_jobs.get(jname, {}).get("os_matrix") or []
            if os_list:
                for os_val in os_list:  # type: ignore[attr-defined]
                    expanded_required.append(f"{jname} ({os_val})")
            else:
                expanded_required.append(jname)

        jq_m = re.search(r"\[([^\]]+)\]\s*-\s*\$passed", test_yml)
        if not jq_m:
            errors.append("test.yml: missing jq required-jobs array '[...] - $passed' in deployment-tests-passed")
        else:
            jq_jobs = [x.strip().strip("'\"") for x in jq_m.group(1).split(",") if x.strip()]
            if sorted(jq_jobs) != sorted(expanded_required):
                errors.append(f"test.yml: jq required jobs {jq_jobs} out of sync with needs {expanded_required}")

    # 4. staging-ci.yml: gate needs all jobs, checks every one, runs oss-check and path-filtered docker/mode
    staging_jobs = _parse_workflow_jobs(staging_yml)
    sgate = staging_jobs.get("staging-ci-passed")
    if not sgate:
        errors.append("staging-ci.yml: missing staging-ci-passed gate job")
    else:
        sgate_needs = set(sgate["needs"])  # type: ignore[arg-type]
        expected_sneeds = set(staging_jobs) - {"staging-ci-passed"}
        if sgate_needs != expected_sneeds:
            errors.append(f"staging-ci.yml: staging-ci-passed needs {sorted(sgate_needs)} != workflow jobs {sorted(expected_sneeds)}")
        for jname in sorted(expected_sneeds):
            if f"needs.{jname}.result" not in staging_yml:
                errors.append(f"staging-ci.yml: staging-ci-passed does not check needs.{jname}.result")

    for req_job in (
        "changes",
        "oss-check",
        "staging-ubuntu",
        "staging-macos",
        "staging-docker",
        "staging-mode",
        "staging-desktop-ubuntu",
        "staging-desktop-macos",
        "staging-desktop-windows",
    ):
        if req_job not in staging_jobs:
            errors.append(f"staging-ci.yml: missing required job '{req_job}'")
    if "scripts/oss-check.sh" not in staging_yml:
        errors.append("staging-ci.yml: oss-check job must run scripts/oss-check.sh")
    if "ticket_pilot/mode\\.py" not in staging_yml or "docker/" not in staging_yml or "^desktop/" not in staging_yml:
        errors.append("staging-ci.yml: changes job must path-filter docker/, ticket_pilot/mode.py, and ^desktop/")

    for desktop_job in ("staging-desktop-ubuntu", "staging-desktop-windows"):
        job_info = staging_jobs.get(desktop_job)
        if not job_info:
            continue
        job_body = "\n".join(job_info.get("body", []))  # type: ignore[arg-type]
        runs_workspace = bool(re.search(r"\bcargo\s+test\b[^\n]*--workspace\b", job_body))
        runs_tp_desktop = bool(re.search(r"\bcargo\s+test\b[^\n]*(?:-p|--package)\s+tp-desktop\b", job_body))
        if not (runs_workspace or runs_tp_desktop):
            errors.append(
                f"staging-ci.yml: {desktop_job} must run tp-desktop tests (cargo test --workspace or cargo test -p tp-desktop)"
            )

    return errors


def _extract_rust_braced_body(source: str, start_idx: int) -> str | None:
    """Extract the brace-balanced body `{ ... }` starting at or after `start_idx`."""
    brace_start = source.find("{", start_idx)
    if brace_start == -1:
        return None
    depth = 0
    i = brace_start
    n = len(source)
    while i < n:
        ch = source[i]
        if ch == "/" and i + 1 < n and source[i + 1] == "/":
            nl = source.find("\n", i + 2)
            i = n if nl == -1 else nl + 1
            continue
        if ch == '"':
            i += 1
            while i < n:
                if source[i] == "\\":
                    i += 2
                    continue
                if source[i] == '"':
                    i += 1
                    break
                i += 1
            continue
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return source[brace_start + 1 : i]
        i += 1
    return None


def _extract_rust_fn_body(source: str, fn_name: str) -> str | None:
    """Extract the brace-balanced body of `fn <fn_name>(...) { ... }` from Rust source."""
    m = re.search(rf"\bfn\s+{re.escape(fn_name)}\s*\(", source)
    if not m:
        return None
    return _extract_rust_braced_body(source, m.end())


def _extract_rust_enum_body(source: str, enum_name: str) -> str | None:
    """Extract the brace-balanced body of `enum <enum_name> { ... }` from Rust source."""
    m = re.search(rf"\benum\s+{re.escape(enum_name)}\b", source)
    if not m:
        return None
    return _extract_rust_braced_body(source, m.end())


def _strip_rust_line_comments(text: str) -> str:
    return "\n".join(re.sub(r"//.*$", "", line) for line in text.splitlines())


_LOADER_NAV_ROUTE_VARIANTS = (
    "Office",
    "Settings",
    "Monitoring",
    "Help",
    "Start",
    "Update",
    "Automations",
    "Gardener",
)

_FORBIDDEN_DIRECT_NAV_ROUTE_VARIANTS = _LOADER_NAV_ROUTE_VARIANTS + (
    "Blocked",
    "Project",
)

_APPLY_ROUTE_CALLER_ALLOWLIST = frozenset({
    "set_route",
    "navigate_back",
    "navigate_forward",
    "navigate_back_from_milestone_detail",
    "apply_inbox_navigation",
    "navigate_to_ticket_card_view",
    "open_project",
    "open_blocked_ticket",
    "open_automations_list",
    "open_automations_runs",
    "open_routine_detail",
    "open_routine_run_detail",
    "open_routine_builder_with_pane",
    "open_gardener",
    "open_monitoring",
    "open_office",
    "open_help",
    "open_global_settings_section",
    "open_start",
    "open_server_update",
})

_REQUIRED_PLAN_ROUTE_ENTRY_PATTERNS = (
    "NavRoute::GlobalChat",
    "ProjectTab::Chat",
    "ProjectTab::Settings",
    "NavRoute::Blocked",
    "NavRoute::Automations",
    "NavRoute::Gardener",
    "NavRoute::Monitoring",
    "NavRoute::Office",
    "NavRoute::Help",
    "NavRoute::Settings",
    "NavRoute::Start",
    "NavRoute::Update",
)

_REQUIRED_RUN_ROUTE_ENTRY_LOAD_CALLS = (
    "ensure_global_chat_loaded(",
    "ensure_chat_loaded(",
    "prepare_project_settings(",
    "select_blocked_ticket(",
    "load_automations_entry_data(",
    "refresh_gardener_all(",
    "load_monitoring_section(",
    "fetch_office_automations(",
    "fetch_help_guide_data(",
    "select_global_settings_section(",
    "load_start_data(",
    "load_server_update(",
)


def _strip_rust_test_modules(source: str) -> str:
    """Remove `#[cfg(test)] mod ... { ... }` blocks from Rust source."""
    out: list[str] = []
    pos = 0
    for m in re.finditer(
        r"#\[cfg\(test\)\]\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+[a-zA-Z0-9_]+\s*\{",
        source,
    ):
        if m.start() < pos:
            continue
        brace_idx = source.find("{", m.start())
        body = _extract_rust_braced_body(source, brace_idx)
        if body is None:
            continue
        out.append(source[pos : m.start()])
        pos = brace_idx + 1 + len(body) + 1
    out.append(source[pos:])
    return "".join(out)


def check_desktop_shell_navigation_invariants(desktop_src_files: dict[str, str]) -> list[str]:
    """Enforce unified route/profile transition paths and loader entrypoints across tp-desktop."""
    errors: list[str] = []

    raw_set_route_re = re.compile(r"\.\s*set_route\s*\(\s*NavRoute::([A-Za-z0-9_]+)")
    raw_apply_route_re = re.compile(r"\.\s*apply_route\s*\(")
    loader_nav_re = re.compile(
        r"\bNavRoute::(?:" + "|".join(_LOADER_NAV_ROUTE_VARIANTS) + r")\b"
    )
    direct_loader_route_assign_re = re.compile(
        r"\.\s*route\s*=\s*NavRoute::(" + "|".join(_LOADER_NAV_ROUTE_VARIANTS) + r")\b"
    )

    for rel_path, content in sorted(desktop_src_files.items()):
        prod_code = _strip_rust_test_modules(_strip_rust_comments_keep_strings(content))
        for m in raw_set_route_re.finditer(prod_code):
            line_no = prod_code.count("\n", 0, m.start()) + 1
            errors.append(
                f"{rel_path}:{line_no}: raw `set_route(NavRoute::{m.group(1)}...)` bypasses DirectNavRoute/open_* boundary"
            )
        for m in direct_loader_route_assign_re.finditer(prod_code):
            line_no = prod_code.count("\n", 0, m.start()) + 1
            errors.append(
                f"{rel_path}:{line_no}: direct `.route = NavRoute::{m.group(1)}` bypasses apply_route/open_* loaders"
            )
        if rel_path != "desktop/crates/tp-desktop/src/shell.rs":
            for m in raw_apply_route_re.finditer(prod_code):
                line_no = prod_code.count("\n", 0, m.start()) + 1
                errors.append(
                    f"{rel_path}:{line_no}: direct `.apply_route(...)` outside shell.rs is forbidden"
                )

    shell_rs = desktop_src_files.get("desktop/crates/tp-desktop/src/shell.rs")
    if shell_rs is None:
        errors.append("missing desktop/crates/tp-desktop/src/shell.rs")
        return errors

    shell_prod = _strip_rust_test_modules(_strip_rust_comments_keep_strings(shell_rs))

    # 1. `set_route` must accept `DirectNavRoute` (not raw `NavRoute`), `DirectNavRoute` must exclude
    #    loader-backed routes, and `apply_route` must stay private to shell.rs with allowlisted callers.
    set_route_sig = re.search(r"\bfn\s+set_route\s*\(([^)]*)\)", shell_prod)
    if set_route_sig is None:
        errors.append("desktop/crates/tp-desktop/src/shell.rs: missing fn set_route")
    elif "DirectNavRoute" not in set_route_sig.group(1) or re.search(r":\s*NavRoute\b", set_route_sig.group(1)):
        errors.append(
            "shell.rs set_route: must accept `DirectNavRoute` instead of raw `NavRoute` so loader-backed routes require open_*"
        )

    direct_enum_body = _extract_rust_enum_body(shell_prod, "DirectNavRoute")
    if direct_enum_body is None:
        errors.append("desktop/crates/tp-desktop/src/shell.rs: missing enum DirectNavRoute")
    else:
        for forbidden_variant in _FORBIDDEN_DIRECT_NAV_ROUTE_VARIANTS:
            if re.search(rf"(?:^|[,{{\n])\s*{re.escape(forbidden_variant)}\b", direct_enum_body):
                errors.append(
                    f"shell.rs DirectNavRoute: loader/sub-view route `{forbidden_variant}` must not be exposed via DirectNavRoute"
                )

    if re.search(r"\bpub(?:\([^)]*\))?\s+fn\s+apply_route\s*\(", shell_prod):
        errors.append("shell.rs apply_route: must remain private (no pub/pub(crate) visibility)")

    impl_fn_positions = [
        (m.start(), m.group(1))
        for m in re.finditer(
            r"(?m)^[ \t]*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+([a-zA-Z0-9_]+)\s*(?:<[^>]*>)?\s*\(",
            shell_prod,
        )
    ]
    for m in raw_apply_route_re.finditer(shell_prod):
        enclosing_fn = None
        for pos, name in impl_fn_positions:
            if pos < m.start():
                enclosing_fn = name
            else:
                break
        if enclosing_fn not in _APPLY_ROUTE_CALLER_ALLOWLIST:
            line_no = shell_prod.count("\n", 0, m.start()) + 1
            errors.append(
                f"shell.rs:{line_no}: `.apply_route(...)` called from `{enclosing_fn}` outside canonical open_*/history allowlist"
            )

    # Catch indirect `let route = match target { ... NavRoute::Office/Settings ... }; self.set_route(route, cx);`
    tray_nav_arm = _extract_rust_match_arm_body(shell_prod, r"TrayAction::Navigate\s*\([^)]*\)")
    if tray_nav_arm is not None and loader_nav_re.search(tray_nav_arm) and "set_route(" in tray_nav_arm:
        errors.append(
            "shell.rs TrayAction::Navigate: must route loader-backed NavRoute variants through open_* instead of set_route"
        )

    # 2. `apply_route` must run the unified exhaustive entry loader (`plan_route_entry` + `run_route_entry_load`)
    #    and align `active_route_reload_plan` with `plan_route_entry`.
    apply_route_body = _extract_rust_fn_body(shell_prod, "apply_route")
    if apply_route_body is None:
        errors.append("desktop/crates/tp-desktop/src/shell.rs: missing fn apply_route")
    else:
        if "plan_route_entry(" not in apply_route_body:
            errors.append(
                "shell.rs apply_route: must compute entry plan via plan_route_entry(&route) so navigate_back/forward cannot skip loaders"
            )
        if "run_route_entry_load(" not in apply_route_body:
            errors.append(
                "shell.rs apply_route: must invoke run_route_entry_load(...) on every route transition"
            )

    plan_entry_body = _extract_rust_fn_body(shell_prod, "plan_route_entry")
    if plan_entry_body is None:
        errors.append("desktop/crates/tp-desktop/src/shell.rs: missing fn plan_route_entry")
    else:
        if re.search(r"(?m)(?:^|\|)\s*_\s*=>", plan_entry_body):
            errors.append(
                "shell.rs plan_route_entry: wildcard `_ =>` arm forbidden; match every NavRoute variant exhaustively"
            )
        for pattern in _REQUIRED_PLAN_ROUTE_ENTRY_PATTERNS:
            if pattern not in plan_entry_body:
                errors.append(
                    f"shell.rs plan_route_entry: missing route entry mapping for `{pattern}`"
                )

    run_entry_body = _extract_rust_fn_body(shell_prod, "run_route_entry_load")
    if run_entry_body is None:
        errors.append("desktop/crates/tp-desktop/src/shell.rs: missing fn run_route_entry_load")
    else:
        for required_call in _REQUIRED_RUN_ROUTE_ENTRY_LOAD_CALLS:
            if required_call not in run_entry_body:
                errors.append(
                    f"shell.rs run_route_entry_load: missing loader invocation `{required_call}`"
                )

    reload_plan_body = _extract_rust_fn_body(shell_prod, "active_route_reload_plan")
    if reload_plan_body is None:
        errors.append("desktop/crates/tp-desktop/src/shell.rs: missing fn active_route_reload_plan")
    elif "plan_route_entry(" not in reload_plan_body:
        errors.append(
            "shell.rs active_route_reload_plan: must derive from plan_route_entry(route) to stay aligned with apply_route"
        )

    load_mon_body = _extract_rust_fn_body(shell_prod, "load_monitoring_section")
    if load_mon_body is None:
        errors.append("desktop/crates/tp-desktop/src/shell.rs: missing fn load_monitoring_section")
    else:
        eval_arm = _extract_rust_match_arm_body(load_mon_body, r"MonitoringSection::ModelEval\b")
        if eval_arm is None or "sync_model_eval_poll(" not in eval_arm:
            errors.append(
                "shell.rs load_monitoring_section: MonitoringSection::ModelEval arm must call sync_model_eval_poll() to resume polling after leave_view"
            )

    # 3. `ModelEvalRunsLoaded` must refresh `active_run_detail` when run status/progress changes, not only on id mismatch.
    runs_loaded_arm = _extract_rust_match_arm_body(
        shell_prod, r"ShellAsyncEvent::ModelEvalRunsLoaded\s*\{[^}]*\}"
    )
    if runs_loaded_arm is None:
        errors.append(
            "desktop/crates/tp-desktop/src/shell.rs: missing ShellAsyncEvent::ModelEvalRunsLoaded match arm"
        )
    else:
        if "needs_active_run_detail_refresh(" not in runs_loaded_arm and "model_eval_run_detail_needs_refresh(" not in runs_loaded_arm:
            errors.append(
                "shell.rs ModelEvalRunsLoaded: must use needs_active_run_detail_refresh() instead of id-only check so status/progress changes refresh active_run_detail"
            )
        if re.search(r"is_none_or\s*\(\s*\|\s*\w+\s*\|\s*\w+\.run\.id\s*!=\s*\w+\s*\)", runs_loaded_arm):
            errors.append(
                "shell.rs ModelEvalRunsLoaded: id-only `.is_none_or(|d| d.run.id != id)` skips detail refresh when status or completed_tasks changed while away"
            )

    # 4. Existing inbox navigation and profile switch invariants.
    open_inbox = _extract_rust_fn_body(shell_prod, "open_inbox_item")
    if open_inbox is None:
        errors.append("desktop/crates/tp-desktop/src/shell.rs: missing fn open_inbox_item")
    else:
        if re.search(r"\bself\.route\s*=", open_inbox):
            errors.append(
                "shell.rs open_inbox_item: direct `self.route =` assignment bypasses set_route/sync_dev_server_poll"
            )
        if re.search(r"\bself\.gardener_state\.selected_repo\s*=", open_inbox):
            errors.append(
                "shell.rs open_inbox_item: direct `self.gardener_state.selected_repo =` bypasses apply_gardener_repo_selection"
            )
        read_idx = open_inbox.find("mark_inbox_target_read")
        if read_idx == -1:
            errors.append("shell.rs open_inbox_item: missing mark_inbox_target_read call")
        elif re.search(r"\breturn\b", open_inbox[:read_idx]):
            errors.append(
                "shell.rs open_inbox_item: early `return` before mark_inbox_target_read skips read-marking and cx.notify()"
            )

    apply_inbox = _extract_rust_fn_body(shell_prod, "apply_inbox_navigation")
    if apply_inbox is not None:
        if re.search(r"\bself\.route\s*=", apply_inbox):
            errors.append(
                "shell.rs apply_inbox_navigation: direct `self.route =` assignment bypasses set_route/sync_dev_server_poll"
            )
        if re.search(r"\bself\.gardener_state\.selected_repo\s*=", apply_inbox):
            errors.append(
                "shell.rs apply_inbox_navigation: direct `self.gardener_state.selected_repo =` bypasses apply_gardener_repo_selection"
            )

    for fn_name in ("select_profile", "finish_save_modal_profile", "delete_modal_profile"):
        body = _extract_rust_fn_body(shell_prod, fn_name)
        if body is None:
            errors.append(f"desktop/crates/tp-desktop/src/shell.rs: missing fn {fn_name}")
            continue
        if re.search(r"\bself\.switch_active_session_to\s*\(", body):
            errors.append(
                f"shell.rs {fn_name}: must call shared activate_profile_session() instead of switch_active_session_to() directly"
            )
        if fn_name in ("finish_save_modal_profile", "delete_modal_profile") and "activate_profile_session(" not in body:
            errors.append(
                f"shell.rs {fn_name}: must delegate profile activation and active-route reload to activate_profile_session()"
            )
        if fn_name == "delete_modal_profile":
            remove_idx = body.find("remove_profile(")
            activate_idx = body.find("activate_profile_session(")
            switch_idx = body.find("switch_active_session_to(")
            session_idx = activate_idx if activate_idx != -1 else switch_idx
            if remove_idx != -1 and session_idx != -1 and remove_idx < session_idx:
                errors.append(
                    "shell.rs delete_modal_profile: remove_profile() called before session switch can re-save deleted profile drafts"
                )

    select_with_reload = _extract_rust_fn_body(shell_prod, "select_profile_with_reload")
    if select_with_reload is not None:
        if re.search(r"\bself\.switch_active_session_to\s*\(", select_with_reload):
            errors.append(
                "shell.rs select_profile_with_reload: must call shared activate_profile_session() instead of switch_active_session_to() directly"
            )
        if "activate_profile_session(" not in select_with_reload:
            errors.append(
                "shell.rs select_profile_with_reload: must delegate profile activation and active-route reload to activate_profile_session()"
            )

    return errors


_RAW_DESKTOP_SEQ_FIELD_RE = re.compile(
    r"\b([a-zA-Z0-9_]*_seq|seq)\s*:\s*(?:Option<\s*u64\s*>|HashMap<[^>,]+,\s*u64\s*>|u64\b)"
)
_MANUAL_DESKTOP_SEQ_BUMP_RE = re.compile(
    r"\b([a-zA-Z0-9_]*_seq|seq)\s*=\s*[^;]*?\.wrapping_add\s*\("
)
_RAW_PENDING_INPUT_SYNC_FIELD_RE = re.compile(
    r"\b(?:pending_[a-zA-Z0-9_]*sync|pending_clear_[a-zA-Z0-9_]*input|pending_[a-zA-Z0-9_]*input_sync|syncing_[a-zA-Z0-9_]*input[a-zA-Z0-9_]*|syncing_composer[a-zA-Z0-9_]*)\s*:\s*bool\b"
)
_DESKTOP_SHELL_INPUT_FIELD_RE = re.compile(
    r"(?m)^\s*(?:pub(?:\([^)]*\))?\s+)?([a-zA-Z0-9_]+)\s*:\s*(Entity<(?:InputState|TextareaState)>|RoutineInputs)\s*,"
)
# Profile modal inputs belong to `modal: Option<ProfileModalState>`, not the active server session.
_PROFILE_MODAL_ONLY_INPUTS = frozenset({"url_input", "name_input"})


def _extract_rust_struct_body(source: str, struct_name: str) -> str | None:
    m = re.search(rf"\bstruct\s+{re.escape(struct_name)}\b[^{{]*\{{", source)
    if not m:
        return None
    return _extract_rust_braced_body(source, m.end() - 1)


def _extract_rust_match_arm_body(source: str, pattern: str) -> str | None:
    m = re.search(pattern, source)
    if not m:
        return None
    arrow_idx = source.find("=>", m.end() - 1)
    if arrow_idx == -1:
        return None
    idx = arrow_idx + 2
    while idx < len(source) and source[idx].isspace():
        idx += 1
    if idx >= len(source):
        return None
    if source[idx] == "{":
        return _extract_rust_braced_body(source, idx)
    # Non-braced single-expression arm: capture up to the next top-level `,` or `}`.
    depth = 0
    start = idx
    while idx < len(source):
        ch = source[idx]
        if ch in "([{":
            depth += 1
        elif ch in ")]}":
            if depth == 0 and ch == "}":
                return source[start:idx]
            depth = max(0, depth - 1)
        elif ch == "," and depth == 0:
            return source[start:idx]
        idx += 1
    return source[start:]


def _check_branch_clears_after_complete_send(branch_code: str) -> bool:
    """Return True if any `self|shell.chat_composer_input.update(` occurs before `complete_send(`."""
    complete_idx = branch_code.find("complete_send(")
    for clear_match in re.finditer(
        r"\b(?:self|shell)\s*\.\s*chat_composer_input\s*\.update\s*\(",
        branch_code,
    ):
        if complete_idx == -1 or clear_match.start() < complete_idx:
            return True
    return False


def check_desktop_input_sync_invariants(desktop_src_files: dict[str, str]) -> list[str]:
    """Enforce GPUI InputState/TextareaState sync and input-preservation invariants in tp-desktop."""
    errors: list[str] = []

    for rel_path, content in sorted(desktop_src_files.items()):
        code = _strip_rust_comments_keep_strings(content)
        for m in _RAW_PENDING_INPUT_SYNC_FIELD_RE.finditer(code):
            line_no = code.count("\n", 0, m.start()) + 1
            errors.append(
                f"{rel_path}:{line_no}: raw input-sync flag `{m.group(0)}` must use crate::ui::PendingInputSync"
            )

    shell_rs = desktop_src_files.get("desktop/crates/tp-desktop/src/shell.rs")
    if shell_rs is not None:
        shell_code = _strip_rust_comments_keep_strings(shell_rs)

        # 1. Every session-scoped DesktopShell InputState/TextareaState/RoutineInputs field
        # must be cleared or synced inside switch_active_session_to (#71).
        shell_struct = _extract_rust_struct_body(shell_code, "DesktopShell")
        switch_body = _extract_rust_fn_body(shell_code, "switch_active_session_to")
        if shell_struct is None:
            errors.append("desktop/crates/tp-desktop/src/shell.rs: missing struct DesktopShell")
        elif switch_body is None:
            errors.append("desktop/crates/tp-desktop/src/shell.rs: missing fn switch_active_session_to")
        else:
            for m in _DESKTOP_SHELL_INPUT_FIELD_RE.finditer(shell_struct):
                field_name, field_type = m.group(1), m.group(2)
                if field_name in _PROFILE_MODAL_ONLY_INPUTS:
                    continue
                if field_name == "chat_composer_input":
                    if "finalize_chat_drafts_for_session_switch(" not in switch_body:
                        errors.append(
                            "shell.rs switch_active_session_to: missing finalize_chat_drafts_for_session_switch() for chat_composer_input"
                        )
                    if "sync_pending_chat_composer(" not in switch_body:
                        errors.append(
                            "shell.rs switch_active_session_to: missing sync_pending_chat_composer() for chat_composer_input"
                        )
                elif field_type == "RoutineInputs":
                    if not re.search(rf"\bself\.{re.escape(field_name)}\s*\.reset_empty\s*\(", switch_body):
                        errors.append(
                            f"shell.rs switch_active_session_to: `{field_name}` ({field_type}) is not reset via reset_empty()"
                        )
                elif not re.search(rf"\bself\.{re.escape(field_name)}\s*\.update\s*\(", switch_body):
                    errors.append(
                        f"shell.rs switch_active_session_to: `{field_name}` ({field_type}) is not cleared/synced on profile switch"
                    )

        # 2. Render sync entrypoint must flush all pending async input updates.
        sync_fn_body = _extract_rust_fn_body(shell_code, "sync_pending_inputs")
        render_body = _extract_rust_fn_body(shell_code, "render")
        if sync_fn_body is not None:
            if render_body is not None and "self.sync_pending_inputs(" not in render_body:
                errors.append("shell.rs render: must call self.sync_pending_inputs()")
            target_sync_body = sync_fn_body
            required_calls = (
                "pending_hydrate_draft.take()",
                "mark_input_sync.take_pending()",
                "search_input_sync.take_pending()",
                "sync_pending_settings_inputs(",
                "sync_pending_onboard_repo_inputs(",
                "sync_pending_chat_composer(",
                "sync_pending_chat_memory_input(",
            )
        else:
            target_sync_body = render_body
            required_calls = (
                "pending_hydrate_draft.take()",
                "sync_pending_settings_inputs(",
                "sync_pending_onboard_repo_inputs(",
                "sync_pending_chat_composer(",
                "sync_pending_chat_memory_input(",
            )
        if target_sync_body is not None:
            for required_call in required_calls:
                if required_call not in target_sync_body:
                    errors.append(
                        f"shell.rs sync_pending_inputs/render: missing `{required_call}` flush"
                    )

        # 3. RoutineBuilderCreateDone must record baseline draft without hydrating over edits (#73).
        create_arm = _extract_rust_match_arm_body(
            shell_code,
            r"ShellAsyncEvent::RoutineBuilderCreateDone\s*\{",
        )
        if create_arm is not None:
            if "pending_hydrate_draft" in create_arm:
                errors.append(
                    "shell.rs RoutineBuilderCreateDone: must not set pending_hydrate_draft (overwrites unsaved edits in Edit mode)"
                )
            if "last_applied_draft" not in create_arm:
                errors.append(
                    "shell.rs RoutineBuilderCreateDone: must record baseline in last_applied_draft"
                )

        # 4. submit_chat_composer must guard /btw busy and await send success before clearing (#62, #96).
        submit_body = _extract_rust_fn_body(shell_code, "submit_chat_composer")
        if submit_body is not None:
            btw_idx = submit_body.find("plan_main_composer_btw(")
            if btw_idx == -1:
                errors.append(
                    "shell.rs submit_chat_composer: must guard /btw commands with plan_main_composer_btw()"
                )
            elif re.search(r"\bchat_composer_input\s*\.update\s*\(", submit_body[:btw_idx]):
                errors.append(
                    "shell.rs submit_chat_composer: clears chat_composer_input before checking /btw preconditions"
                )
            reject_arm = _extract_rust_match_arm_body(
                submit_body,
                r"MainComposerBtwAction::RejectBusy\b",
            )
            if reject_arm is not None and (
                "chat_composer_input" in reject_arm or ".drafts.clear(" in reject_arm
            ):
                errors.append(
                    "shell.rs submit_chat_composer: RejectBusy arm must preserve composer text and draft"
                )
            send_split = submit_body.find("let send_key =")
            if send_split == -1:
                send_split = submit_body.find("if let Some(cid)")
            if send_split == -1:
                send_split = submit_body.find("create_conversation")
            if send_split != -1:
                send_tail = submit_body[send_split:]
                if_cid_pos = send_tail.find("if let Some(cid)")
                if if_cid_pos != -1:
                    if_brace = send_tail.find("{", if_cid_pos)
                    existing_branch = (
                        _extract_rust_braced_body(send_tail, if_brace)
                        if if_brace != -1
                        else None
                    )
                    if existing_branch is not None:
                        after_existing = send_tail[if_brace + len(existing_branch) + 2 :]
                        else_match = re.match(r"\s*else\s*\{", after_existing)
                        new_draft_branch = (
                            _extract_rust_braced_body(after_existing, else_match.end() - 1)
                            if else_match
                            else None
                        )
                        if _check_branch_clears_after_complete_send(existing_branch) or (
                            new_draft_branch is not None
                            and _check_branch_clears_after_complete_send(new_draft_branch)
                        ):
                            errors.append(
                                "shell.rs submit_chat_composer: clears chat_composer_input before send completes (loses draft on failure)"
                            )
                    elif _check_branch_clears_after_complete_send(send_tail):
                        errors.append(
                            "shell.rs submit_chat_composer: clears chat_composer_input before send completes (loses draft on failure)"
                        )
                elif _check_branch_clears_after_complete_send(send_tail):
                    errors.append(
                        "shell.rs submit_chat_composer: clears chat_composer_input before send completes (loses draft on failure)"
                    )

        # 5. save_chat_memory must verify memory_modal.can_save() before saving (#95).
        save_mem_body = _extract_rust_fn_body(shell_code, "save_chat_memory")
        if save_mem_body is not None:
            can_save_idx = save_mem_body.find("memory_modal.can_save()")
            api_call_idx = save_mem_body.find("save_project_memory(")
            if can_save_idx == -1 or (api_call_idx != -1 and can_save_idx > api_call_idx):
                errors.append(
                    "shell.rs save_chat_memory: must check memory_modal.can_save() before save_project_memory()"
                )

    onboard_rs = desktop_src_files.get("desktop/crates/tp-desktop/src/onboard_modal.rs")
    if onboard_rs is not None:
        onboard_code = _strip_rust_comments_keep_strings(onboard_rs)
        create_repo_body = _extract_rust_fn_body(onboard_code, "onboard_create_repo")
        apply_created_body = _extract_rust_fn_body(onboard_code, "apply_created_repo_to_modal")
        if create_repo_body is not None:
            if "apply_created_repo_to_modal(" in create_repo_body:
                if apply_created_body is None or "repo_inputs_sync.mark_pending()" not in apply_created_body:
                    errors.append(
                        "onboard_modal.rs apply_created_repo_to_modal: must call repo_inputs_sync.mark_pending() after transitioning to Existing mode"
                    )
            elif "RepoPickerMode::Existing" in create_repo_body and "repo_inputs_sync.mark_pending()" not in create_repo_body:
                errors.append(
                    "onboard_modal.rs onboard_create_repo: must delegate to apply_created_repo_to_modal() or call repo_inputs_sync.mark_pending() when switching to Existing mode"
                )

    ps_rs = desktop_src_files.get("desktop/crates/tp-desktop/src/project_settings_view.rs")
    if ps_rs is not None:
        ps_code = _strip_rust_comments_keep_strings(ps_rs)
        sync_repo_body = _extract_rust_fn_body(ps_code, "sync_from_repo")
        if sync_repo_body is not None:
            if "RepoGardenConf::default()" in sync_repo_body or "garden_input_values(" not in sync_repo_body:
                errors.append(
                    "project_settings_view.rs sync_from_repo: must use garden_input_values() instead of RepoGardenConf::default()"
                )
        agent_sec_body = _extract_rust_fn_body(ps_code, "render_repo_agent_section")
        if agent_sec_body is not None:
            if "apply_repo_agent_tool_change(" not in agent_sec_body:
                if re.search(r"\bentry\.tool\s*=", agent_sec_body) and not re.search(
                    r"\bentry\.effort\s*=\s*None\b", agent_sec_body
                ):
                    errors.append(
                        "project_settings_view.rs render_repo_agent_section: changing agent tool must clear both model and effort (via apply_repo_agent_tool_change)"
                    )
                else:
                    errors.append(
                        "project_settings_view.rs render_repo_agent_section: must delegate agent tool changes to apply_repo_agent_tool_change()"
                    )
            else:
                helper_body = _extract_rust_fn_body(ps_code, "apply_repo_agent_tool_change")
                if (
                    helper_body is None
                    or not re.search(r"\bmodel\s*=\s*None\b", helper_body)
                    or not re.search(r"\beffort\s*=\s*None\b", helper_body)
                ):
                    errors.append(
                        "project_settings_view.rs apply_repo_agent_tool_change: must clear both model = None and effort = None"
                    )

    for rel_path, content in sorted(desktop_src_files.items()):
        code = _strip_rust_comments_keep_strings(content)
        for m in re.finditer(r"\bproject_draft\.notion\s*=", code):
            line_no = code.count("\n", 0, m.start()) + 1
            errors.append(
                f"{rel_path}:{line_no}: direct `project_draft.notion =` bypasses set_notion_draft() (leaves notion_contains_text stale)"
            )

    return errors


def check_desktop_request_seq_invariants(src_files: dict[str, str]) -> list[str]:
    """Forbid raw `*_seq: u64` fields and manual `.wrapping_add(...)` seq bumps in tp-desktop."""
    errors: list[str] = []
    for rel_path, content in sorted(src_files.items()):
        code = _strip_rust_line_comments(content)
        for m in _RAW_DESKTOP_SEQ_FIELD_RE.finditer(code):
            line_no = code.count("\n", 0, m.start()) + 1
            errors.append(
                f"{rel_path}:{line_no}: raw request sequence `{m.group(0)}` must use tp_core::RequestSeq/RequestSlot/RequestToken"
            )
        for m in _MANUAL_DESKTOP_SEQ_BUMP_RE.finditer(code):
            line_no = code.count("\n", 0, m.start()) + 1
            errors.append(
                f"{rel_path}:{line_no}: manual sequence increment `{m.group(1)} = ...wrapping_add(...)` must use RequestSeq/RequestSlot"
            )
    return errors


def _strip_ts_comments_keep_strings(text: str) -> str:
    """Strip TypeScript // and /* ... */ comments while keeping string/template literals intact."""
    out: list[str] = []
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        if ch in ('"', "'", "`"):
            quote = ch
            out.append(ch)
            i += 1
            while i < n:
                c = text[i]
                out.append(c)
                if c == "\\" and i + 1 < n:
                    out.append(text[i + 1])
                    i += 2
                    continue
                i += 1
                if c == quote:
                    break
            continue
        if ch == "/" and i + 1 < n:
            if text[i + 1] == "/":
                while i < n and text[i] != "\n":
                    i += 1
                continue
            if text[i + 1] == "*":
                i += 2
                while i + 1 < n and not (text[i] == "*" and text[i + 1] == "/"):
                    if text[i] == "\n":
                        out.append("\n")
                    i += 1
                i = min(n, i + 2)
                continue
        out.append(ch)
        i += 1
    return "".join(out)


def _extract_ts_brace_block(code: str, open_idx: int) -> str | None:
    if open_idx < 0 or open_idx >= len(code) or code[open_idx] != "{":
        return None
    depth = 0
    i = open_idx
    n = len(code)
    while i < n:
        ch = code[i]
        if ch in ('"', "'", "`"):
            quote = ch
            i += 1
            while i < n:
                c = code[i]
                if c == "\\" and i + 1 < n:
                    i += 2
                    continue
                i += 1
                if c == quote:
                    break
            continue
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return code[open_idx + 1 : i]
        i += 1
    return None


def _iter_jsx_opening_tags(code: str, tag_name: str) -> list[tuple[int, str]]:
    """Return (line_no, top_level_attrs_text) for every JSX opening tag `<tag_name ...>`."""
    results: list[tuple[int, str]] = []
    pattern = re.compile(rf"(?<![A-Za-z0-9_$.])<{re.escape(tag_name)}(?![A-Za-z0-9_])")
    n = len(code)
    for m in pattern.finditer(code):
        line_no = code.count("\n", 0, m.start()) + 1
        i = m.end()
        brace_depth = 0
        top_chars: list[str] = []
        while i < n:
            ch = code[i]
            if ch in ('"', "'", "`"):
                quote = ch
                if brace_depth == 0:
                    top_chars.append(ch)
                i += 1
                while i < n:
                    c = code[i]
                    if brace_depth == 0:
                        top_chars.append(c)
                    if c == "\\" and i + 1 < n:
                        if brace_depth == 0:
                            top_chars.append(code[i + 1])
                        i += 2
                        continue
                    i += 1
                    if c == quote:
                        break
                continue
            if ch == "{":
                brace_depth += 1
                if brace_depth == 1:
                    top_chars.append("{")
                i += 1
                continue
            if ch == "}":
                brace_depth = max(0, brace_depth - 1)
                if brace_depth == 0:
                    top_chars.append("}")
                i += 1
                continue
            if brace_depth == 0 and ch == ">":
                break
            if brace_depth == 0:
                top_chars.append(ch)
            i += 1
        results.append((line_no, "".join(top_chars)))
    return results


_BOARD_ACTIONS_DECL_RE = re.compile(
    r"\b(?:export\s+)?(?:interface\s+BoardActions\b[^{=]*\{|type\s+BoardActions\s*=[^{;]*\{)"
)
_TS_TYPE_BLOCK_RE = re.compile(
    r"\b(?:interface\s+[A-Za-z_][A-Za-z0-9_]*[^{=]*\{|type\s+[A-Za-z_][A-Za-z0-9_]*\s*=[^{;]*\{)"
)
_TS_MEMBER_HEAD_RE = re.compile(r"^\s*(?:readonly\s+)?([A-Za-z_][A-Za-z0-9_]*)(\?)?\s*:")


def _iter_ts_block_members(block: str) -> list[tuple[int, str, bool]]:
    """Return (offset, member_name, is_optional) for top-level members of a TS interface/object type block."""
    members: list[tuple[int, str, bool]] = []
    depth = 0
    stmt_start = 0
    i = 0
    n = len(block)
    while i <= n:
        if i == n or (depth == 0 and block[i] in (";", ",", "\n")):
            chunk = block[stmt_start:i]
            m = _TS_MEMBER_HEAD_RE.match(chunk)
            if m:
                members.append((stmt_start + m.start(1), m.group(1), m.group(2) == "?"))
            stmt_start = i + 1
            i += 1
            continue
        ch = block[i]
        if ch in ('"', "'", "`"):
            quote = ch
            i += 1
            while i < n:
                c = block[i]
                if c == "\\" and i + 1 < n:
                    i += 2
                    continue
                i += 1
                if c == quote:
                    break
            continue
        if ch == "=" and i + 1 < n and block[i + 1] == ">":
            i += 2
            continue
        if ch in ("(", "{", "[", "<"):
            depth += 1
        elif ch in (")", "}", "]", ">"):
            depth = max(0, depth - 1)
        i += 1
    return members


def check_web_board_actions_invariant(web_src_files: dict[str, str]) -> list[str]:
    """Ensure BoardActions is defined once with required callbacks and passed as `actions: BoardActions` to TicketCard."""
    errors: list[str] = []
    canonical_path = "web/src/components/TicketCard.tsx"
    stripped: dict[str, str] = {
        path: _strip_ts_comments_keep_strings(src)
        for path, src in sorted(web_src_files.items())
    }

    decl_paths: list[str] = []
    for path, code in stripped.items():
        if _BOARD_ACTIONS_DECL_RE.search(code):
            decl_paths.append(path)

    if decl_paths != [canonical_path]:
        errors.append(
            f"BoardActions must be declared exclusively in {canonical_path}; found in {decl_paths}"
        )

    tc_code = stripped.get(canonical_path)
    if tc_code is None:
        return errors or [f"{canonical_path}: missing from web_src_files"]

    ba_match = _BOARD_ACTIONS_DECL_RE.search(tc_code)
    if not ba_match:
        return errors
    ba_body = _extract_ts_brace_block(tc_code, ba_match.end() - 1)
    if ba_body is None:
        errors.append(f"{canonical_path}: failed to parse BoardActions block")
        return errors

    action_names: set[str] = set()
    for _, name, is_opt in _iter_ts_block_members(ba_body):
        action_names.add(name)
        if is_opt:
            errors.append(
                f"{canonical_path}: BoardActions.{name} must be required (no '?') so callers cannot omit it"
            )

    for required_cb in ("onAssign", "onSkip", "onApprove", "onOverride", "onReply", "onDrop", "onPause", "onResume"):
        if required_cb not in action_names:
            errors.append(f"{canonical_path}: BoardActions is missing required callback `{required_cb}`")

    props_match = re.search(r"\binterface\s+Props\s*\{|\btype\s+Props\s*=\s*\{", tc_code)
    if not props_match:
        errors.append(f"{canonical_path}: missing TicketCard Props definition")
    else:
        props_body = _extract_ts_brace_block(tc_code, props_match.end() - 1) or ""
        if not re.search(r"\bactions\s*:\s*BoardActions\b", props_body):
            errors.append(f"{canonical_path}: TicketCard Props must declare `actions: BoardActions`")
        for _, member_name, _ in _iter_ts_block_members(props_body):
            if member_name in action_names:
                errors.append(
                    f"{canonical_path}: TicketCard Props must not duplicate BoardActions callback `{member_name}`; use `actions: BoardActions`"
                )

    for path, code in stripped.items():
        if path == canonical_path:
            continue
        references_tc_or_actions = bool(re.search(r"\b(?:TicketCard|BoardActions)\b", code))
        if references_tc_or_actions:
            for tm in _TS_TYPE_BLOCK_RE.finditer(code):
                block = _extract_ts_brace_block(code, tm.end() - 1) or ""
                for offset, member_name, _ in _iter_ts_block_members(block):
                    if member_name in action_names:
                        line_no = code.count("\n", 0, tm.end() + offset) + 1
                        errors.append(
                            f"{path}:{line_no}: duplicate BoardActions callback prop `{member_name}` in type/interface; reuse `actions: BoardActions`"
                        )

        for line_no, attrs in _iter_jsx_opening_tags(code, "TicketCard"):
            if not re.search(r"\bactions\s*=\s*\{", attrs):
                errors.append(
                    f"{path}:{line_no}: <TicketCard> must pass `actions={{...}}` (BoardActions object)"
                )
            for cb in sorted(action_names):
                if re.search(rf"\b{re.escape(cb)}\s*=", attrs):
                    errors.append(
                        f"{path}:{line_no}: <TicketCard> must not pass individual callback prop `{cb}=...`; pass `actions={{...}}`"
                    )

    app_code = stripped.get("web/src/App.tsx")
    if app_code is not None:
        if not re.search(r"\bconst\s+actions\s*:\s*BoardActions\s*=", app_code):
            errors.append("web/src/App.tsx: `actions` must be explicitly typed as `BoardActions`")
        for tag in ("Board", "Milestones", "Projects"):
            for line_no, attrs in _iter_jsx_opening_tags(app_code, tag):
                if not re.search(r"\bactions\s*=\s*\{", attrs):
                    errors.append(
                        f"web/src/App.tsx:{line_no}: <{tag}> must receive `actions={{actions}}` instead of spreading callbacks"
                    )

    return errors


def check_web_multi_inbox_fetch_slot_invariant(multi_inbox_ts: str) -> list[str]:
    """Ensure web/src/app/multiInbox.ts encapsulates fetch sequencing inside InFlightFetchSlot."""
    errors: list[str] = []
    if "createInFlightFetchSlot" not in multi_inbox_ts:
        errors.append("web/src/app/multiInbox.ts: must encapsulate fetch sequencing with createInFlightFetchSlot()")
    if re.search(r"\bfetchSeq\b", multi_inbox_ts):
        errors.append(
            "web/src/app/multiInbox.ts: raw `fetchSeq` field/mutation is forbidden; use InFlightFetchSlot (invalidateInFlight/beginFetch)"
        )
    if re.search(r"\bworker\.inFlight\b", multi_inbox_ts):
        errors.append(
            "web/src/app/multiInbox.ts: direct `worker.inFlight` access is forbidden; manage AbortController inside InFlightFetchSlot"
        )
    return errors


def _strip_rust_comments_keep_strings(text: str) -> str:
    """Strip Rust // and /* ... */ comments while keeping string/raw-string/char literals intact."""
    out: list[str] = []
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        # Raw string literal: r"...", r#"..."#, br"...", br#"..."#, cr"...", cr#"..."#
        is_raw_prefix = ch == "r" and (
            i == 0
            or not (text[i - 1].isalnum() or text[i - 1] == "_")
            or (text[i - 1] in ("b", "c") and (i == 1 or not (text[i - 2].isalnum() or text[i - 2] == "_")))
        )
        if is_raw_prefix:
            j = i + 1
            while j < n and text[j] == "#":
                j += 1
            if j < n and text[j] == '"':
                hashes = j - (i + 1)
                end_delim = '"' + ("#" * hashes)
                end = text.find(end_delim, j + 1)
                stop = n if end == -1 else end + len(end_delim)
                out.append(text[i:stop])
                i = stop
                continue
        if ch == '"':
            out.append(ch)
            i += 1
            while i < n:
                c = text[i]
                out.append(c)
                if c == "\\" and i + 1 < n:
                    out.append(text[i + 1])
                    i += 2
                    continue
                i += 1
                if c == '"':
                    break
            continue
        if ch == "'":
            # Char / byte-char literal ('a', '"', b'"', '\n', '\u{10FFFF}') vs lifetime ('a)
            if i + 2 < n and text[i + 1] == "\\":
                end = text.find("'", i + 3)
                if end != -1 and end - i <= 11 and "\n" not in text[i : end + 1]:
                    out.append(text[i : end + 1])
                    i = end + 1
                    continue
            if i + 2 < n and text[i + 2] == "'" and text[i + 1] != "\n":
                out.append(text[i : i + 3])
                i += 3
                continue
        if ch == "/" and i + 1 < n:
            if text[i + 1] == "/":
                while i < n and text[i] != "\n":
                    i += 1
                continue
            if text[i + 1] == "*":
                depth = 1
                i += 2
                while i < n and depth > 0:
                    if text[i] == "/" and i + 1 < n and text[i + 1] == "*":
                        depth += 1
                        i += 2
                    elif text[i] == "*" and i + 1 < n and text[i + 1] == "/":
                        depth -= 1
                        i += 2
                    else:
                        i += 1
                continue
        out.append(ch)
        i += 1
    return "".join(out)


def check_desktop_horizontal_scroll_and_layout_invariants(
    desktop_src_files: dict[str, str],
) -> list[str]:
    """Enforce shared HorizontalScrollRow and computed min_w layout helpers in tp-desktop.

    `gpui-component`'s `.overflow_x_scrollbar()` installs `ScrollableMask::vertical_wheel`
    in the capture phase, hijacking vertical wheel events inside ancestor
    `.overflow_y_scrollbar()` containers. All horizontal scrollers in `tp-desktop` must go
    through `crate::ui::HorizontalScrollRow`, and fixed-canvas cards / multi-column tables
    must compute `min_w` from content + padding/border/column sums.
    """
    errors: list[str] = []
    overflow_x_scrollbar_re = re.compile(r"\.overflow_x_scrollbar\s*\(")
    overflow_x_scroll_re = re.compile(r"\.overflow_x_scroll\s*\(")

    for rel_path, source in sorted(desktop_src_files.items()):
        code = _strip_rust_comments_keep_strings(source)
        basename = Path(rel_path).name

        for m in overflow_x_scrollbar_re.finditer(code):
            line_no = code.count("\n", 0, m.start()) + 1
            errors.append(
                f"{rel_path}:{line_no}: direct `.overflow_x_scrollbar()` intercepts vertical wheel events; "
                "use `crate::ui::HorizontalScrollRow`"
            )

        if basename != "ui.rs":
            for m in overflow_x_scroll_re.finditer(code):
                line_no = code.count("\n", 0, m.start()) + 1
                errors.append(
                    f"{rel_path}:{line_no}: raw `.overflow_x_scroll()` bypasses `HorizontalScrollRow` "
                    "axis restriction & scrollbar binding; use `crate::ui::HorizontalScrollRow`"
                )

    ui_rs = desktop_src_files.get("desktop/crates/tp-desktop/src/ui.rs")
    if ui_rs is not None:
        ui_code = _strip_rust_comments_keep_strings(ui_rs)
        if "pub struct HorizontalScrollRow" not in ui_code:
            errors.append("desktop/crates/tp-desktop/src/ui.rs: missing `pub struct HorizontalScrollRow`")
        else:
            for required in (
                ".overflow_x_scroll()",
                ".restrict_scroll_to_axis()",
                "Scrollbar::bind_scroll_parent(",
            ):
                if required not in ui_code:
                    errors.append(
                        f"desktop/crates/tp-desktop/src/ui.rs: HorizontalScrollRow missing `{required}`"
                    )
        if "pub fn table_min_width(" not in ui_code:
            errors.append("desktop/crates/tp-desktop/src/ui.rs: missing `pub fn table_min_width(` helper")
        if "pub const fn card_min_width_px(" not in ui_code:
            errors.append(
                "desktop/crates/tp-desktop/src/ui.rs: missing `pub const fn card_min_width_px(` helper"
            )

    model_eval_rs = desktop_src_files.get("desktop/crates/tp-desktop/src/model_eval_view.rs")
    if model_eval_rs is not None:
        me_code = _strip_rust_comments_keep_strings(model_eval_rs)
        if "card_min_width_px(" not in me_code:
            errors.append(
                "desktop/crates/tp-desktop/src/model_eval_view.rs: chart cards must compute min_w via `card_min_width_px(...)`"
            )
        if "table_min_width(" not in me_code:
            errors.append(
                "desktop/crates/tp-desktop/src/model_eval_view.rs: tables must compute min_w via `table_min_width(...)`"
            )

    return errors


def _extract_rust_struct_bodies(code: str) -> list[tuple[str, int, str]]:
    """Extract `(struct_name, line_no, body_text)` for brace-delimited Rust structs."""
    results: list[tuple[str, int, str]] = []
    struct_re = re.compile(r"\bstruct\s+([A-Za-z_][A-Za-z0-9_]*)\b[^{;]*\{")
    for m in struct_re.finditer(code):
        name = m.group(1)
        line_no = code.count("\n", 0, m.start()) + 1
        brace_open = m.end() - 1
        depth = 0
        i = brace_open
        n = len(code)
        while i < n:
            ch = code[i]
            if ch == "{":
                depth += 1
            elif ch == "}":
                depth -= 1
                if depth == 0:
                    results.append((name, line_no, code[brace_open + 1 : i]))
                    break
            i += 1
    return results


def check_desktop_render_cache_key_invariants(desktop_src_files: dict[str, str]) -> list[str]:
    """Enforce full `TpPaletteFingerprint` in tp-desktop `*CacheKey` / `RenderImage` caches.

    Using only `is_dark: bool` (or `is_light` / `dark_mode`) breaks cache invalidation when
    switching between custom themes that share the same light/dark polarity.
    """
    errors: list[str] = []
    polarity_bool_field_re = re.compile(
        r"\b(?:pub(?:\([^)]*\))?\s+)?(?:is_dark|is_light|dark_mode)\s*:\s*bool\b"
    )
    fingerprint_field_re = re.compile(
        r"\b(?:pub(?:\([^)]*\))?\s+)?[A-Za-z_][A-Za-z0-9_]*\s*:\s*(?:crate::theme::)?TpPaletteFingerprint\b"
    )
    polarity_literal_assign_re = re.compile(r"\b(?:is_dark|is_light|dark_mode)\s*:")

    theme_rs = desktop_src_files.get("desktop/crates/tp-desktop/src/theme.rs")
    if theme_rs is not None:
        theme_code = _strip_rust_comments_keep_strings(theme_rs)
        fp_decl = re.search(
            r"(#\[derive\([^)]*\)\]\s*)+pub\s+struct\s+TpPaletteFingerprint\b",
            theme_code,
        )
        if fp_decl is None:
            errors.append(
                "desktop/crates/tp-desktop/src/theme.rs: missing `pub struct TpPaletteFingerprint` with derives"
            )
        else:
            derives = fp_decl.group(0)
            for req_derive in ("Eq", "Hash"):
                if not re.search(rf"\b{req_derive}\b", derives):
                    errors.append(
                        f"desktop/crates/tp-desktop/src/theme.rs: `TpPaletteFingerprint` must derive `{req_derive}`"
                    )
        if "pub fn fingerprint(&self) -> TpPaletteFingerprint" not in theme_code:
            errors.append(
                "desktop/crates/tp-desktop/src/theme.rs: missing `pub fn fingerprint(&self) -> TpPaletteFingerprint` on `TpPalette`"
            )

    for rel_path, source in sorted(desktop_src_files.items()):
        code = _strip_rust_comments_keep_strings(source)
        uses_render_image = bool(re.search(r"\bRenderImage\b", code))
        structs = _extract_rust_struct_bodies(code)
        cache_key_names: list[str] = []

        for struct_name, line_no, body in structs:
            if struct_name.endswith("CacheKey"):
                cache_key_names.append(struct_name)
                if polarity_bool_field_re.search(body):
                    errors.append(
                        f"{rel_path}:{line_no}: `{struct_name}` uses polarity-only bool field; "
                        "use `TpPaletteFingerprint` (`palette.fingerprint()`) instead"
                    )
                if uses_render_image and not fingerprint_field_re.search(body):
                    errors.append(
                        f"{rel_path}:{line_no}: `RenderImage` cache key `{struct_name}` must include a "
                        "`TpPaletteFingerprint` field"
                    )
            elif "RenderImage" in body and polarity_bool_field_re.search(body):
                errors.append(
                    f"{rel_path}:{line_no}: `{struct_name}` caches `RenderImage` with polarity-only bool field; "
                    "key it by `TpPaletteFingerprint` (`palette.fingerprint()`)"
                )

        if uses_render_image and not cache_key_names:
            # Skip files that only re-export/mention RenderImage without constructing one.
            if re.search(r"\bRenderImage::new\s*\(", code):
                errors.append(
                    f"{rel_path}: constructs `RenderImage::new(...)` without a `*CacheKey` struct containing `TpPaletteFingerprint`"
                )

        for key_name in cache_key_names:
            lit_re = re.compile(rf"\b{re.escape(key_name)}\s*\{{")
            for m in lit_re.finditer(code):
                prefix = code[: m.start()].rstrip()
                if re.search(r"\b(?:struct|enum|union|impl|trait|for)$", prefix):
                    continue
                brace_open = m.end() - 1
                depth = 0
                i = brace_open
                n = len(code)
                lit_body = ""
                while i < n:
                    ch = code[i]
                    if ch == "{":
                        depth += 1
                    elif ch == "}":
                        depth -= 1
                        if depth == 0:
                            lit_body = code[brace_open + 1 : i]
                            break
                    i += 1
                if polarity_literal_assign_re.search(lit_body):
                    line_no = code.count("\n", 0, m.start()) + 1
                    errors.append(
                        f"{rel_path}:{line_no}: `{key_name}` literal assigns polarity bool field; "
                        "use `palette.fingerprint()`"
                    )

    return errors


def check_desktop_api_and_enum_invariants(desktop_src_files: dict[str, str]) -> list[str]:
    """Enforce shared tp-core domain enums and non-empty Option<String> checks in tp-desktop."""
    errors: list[str] = []
    for rel_path, source in sorted(desktop_src_files.items()):
        code = _strip_rust_comments_keep_strings(source)
        basename = Path(rel_path).name
        if '"request_changes"' in code:
            errors.append(
                f'{rel_path}: forbidden raw verdict literal "request_changes"; use tp_core::ReviewVerdict'
            )
        if basename == "monitoring_view.rs":
            if '"block"' in code:
                errors.append(
                    f'{rel_path}: forbidden raw verdict literal "block"; use tp_core::ReviewVerdict'
                )
            if "review_verdict_filter: Option<ReviewVerdict>" not in code:
                errors.append(
                    f"{rel_path}: review_verdict_filter must use Option<ReviewVerdict> instead of raw String"
                )
        if basename == "start_update_view.rs":
            if re.search(
                r"\bworkspace(?:\.as_deref\(\))?\.is_some\(\)|\bSome\([^)]*\)\s*=\s*&?[A-Za-z0-9_.]*\.workspace\b",
                code,
            ):
                errors.append(
                    f"{rel_path}: direct workspace.is_some() treats empty string Some(\"\") as selected; use AsanaStatus::is_ready()"
                )
    return errors


def _extract_strenum_values(domain_src: str, enum_name: str) -> list[str]:
    tree = ast.parse(domain_src, "ticket_pilot/domain.py")
    for node in tree.body:
        if isinstance(node, ast.ClassDef) and node.name == enum_name:
            values: list[str] = []
            for stmt in node.body:
                if isinstance(stmt, ast.Assign) and (val := _const_str(stmt.value)) is not None:
                    values.append(val)
            return values
    return []


def extract_stage_order(pipeline_src: str, domain_src: str | None = None) -> list[str]:
    tree = ast.parse(pipeline_src, "ticket_pilot/pipeline.py")
    for node in tree.body:
        val_node: ast.AST | None = None
        if isinstance(node, ast.Assign) and any(isinstance(t, ast.Name) and t.id == "STAGE_ORDER" for t in node.targets):
            val_node = node.value
        elif isinstance(node, ast.AnnAssign) and isinstance(node.target, ast.Name) and node.target.id == "STAGE_ORDER":
            val_node = node.value
        if val_node is not None:
            if isinstance(val_node, (ast.List, ast.Tuple)):
                return [s for elt in val_node.elts if (s := _const_str(elt)) is not None]
            if (
                isinstance(val_node, ast.Call)
                and len(val_node.args) == 1
                and isinstance(val_node.args[0], ast.Name)
                and val_node.args[0].id == "Stage"
            ):
                src = domain_src if domain_src is not None else (TICKET_PILOT_DIR / "domain.py").read_text(encoding="utf-8")
                return _extract_strenum_values(src, "Stage")
    return []


def extract_web_stages(lib_ts: str) -> dict[str, str]:
    m = re.search(r"export\s+const\s+STAGES\b[^=]*=\s*\{(.*?)\n\};", lib_ts, re.S)
    if not m:
        return {}
    return dict(re.findall(r'^\s*([A-Za-z_][A-Za-z0-9_]*)\s*:\s*\[\s*"([^"]+)"', m.group(1), re.M))


def check_stage_guide_sync(
    stage_order: list[str],
    web_stages: dict[str, str],
    guide_text: str,
) -> list[str]:
    errors: list[str] = []
    if not stage_order:
        return ["ticket_pilot/pipeline.py: STAGE_ORDER is empty or missing"]
    if len(stage_order) != len(set(stage_order)):
        errors.append("ticket_pilot/pipeline.py: duplicate entries in STAGE_ORDER")
    order_set = set(stage_order)
    web_set = set(web_stages)
    if missing_web := sorted(order_set - web_set):
        errors.append(f"web/src/lib.ts: STAGES missing pipeline stages {missing_web}")
    if extra_web := sorted(web_set - order_set):
        errors.append(f"web/src/lib.ts: STAGES has stages not in STAGE_ORDER {extra_web}")
    for stage in stage_order:
        label = web_stages.get(stage)
        if label and label not in guide_text:
            errors.append(f"docs/guide.md: missing label {label!r} for stage '{stage}'")
    return errors


def _iter_literal_loop_items(iter_node: ast.AST, n_targets: int) -> list[str]:
    out: list[str] = []
    if not isinstance(iter_node, (ast.Tuple, ast.List)):
        return out
    for elt in iter_node.elts:
        if n_targets == 1:
            if (s := _const_str(elt)) is not None:
                out.append(s)
        elif isinstance(elt, (ast.Tuple, ast.List)) and elt.elts:
            if (s := _const_str(elt.elts[0])) is not None:
                out.append(s)
    return out


def _collect_subparsers_from_stmts(
    stmts: list[ast.stmt],
    sp_name: str,
    extra_sources: dict[str, str] | None = None,
) -> set[str]:
    cmds: set[str] = set()
    for stmt in stmts:
        if isinstance(stmt, ast.For) and isinstance(stmt.target, (ast.Name, ast.Tuple, ast.List)):
            n_targets = 1 if isinstance(stmt.target, ast.Name) else len(stmt.target.elts)
            first_var = stmt.target.id if isinstance(stmt.target, ast.Name) else (
                stmt.target.elts[0].id if stmt.target.elts and isinstance(stmt.target.elts[0], ast.Name) else ""
            )
            loop_names = _iter_literal_loop_items(stmt.iter, n_targets)
            if first_var and loop_names:
                for sub in stmt.body:
                    for node in ast.walk(sub):
                        if isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute) and node.func.attr == "add_parser":
                            if isinstance(node.func.value, ast.Name) and node.func.value.id == sp_name and node.args:
                                if isinstance(node.args[0], ast.Name) and node.args[0].id == first_var:
                                    cmds.update(loop_names)
            continue

        for node in ast.walk(stmt):
            if not isinstance(node, ast.Call):
                continue
            if isinstance(node.func, ast.Attribute) and node.func.attr == "add_parser":
                if isinstance(node.func.value, ast.Name) and node.func.value.id == sp_name and node.args:
                    suppressed = any(kw.arg == "help" and "SUPPRESS" in ast.unparse(kw.value) for kw in node.keywords)
                    if not suppressed and (cmd := _const_str(node.args[0])) is not None:
                        cmds.add(cmd)
            elif (
                extra_sources
                and isinstance(node.func, ast.Attribute)
                and node.func.attr == "register"
                and isinstance(node.func.value, ast.Name)
                and node.args
                and isinstance(node.args[0], ast.Name)
                and node.args[0].id == sp_name
            ):
                mod_src = extra_sources.get(node.func.value.id)
                if mod_src:
                    mod_tree = ast.parse(mod_src)
                    for fn in mod_tree.body:
                        if isinstance(fn, ast.FunctionDef) and fn.name == "register" and fn.args.args:
                            cmds.update(_collect_subparsers_from_stmts(fn.body, fn.args.args[0].arg, None))
    return cmds


def extract_cli_subcommands(cli_src: str, extra_sources: dict[str, str] | None = None) -> set[str]:
    tree = ast.parse(cli_src, "ticket_pilot/cli.py")
    for fn in tree.body:
        if isinstance(fn, ast.FunctionDef) and fn.name == "main":
            sp_name = ""
            for node in ast.walk(fn):
                if (
                    isinstance(node, ast.Assign)
                    and len(node.targets) == 1
                    and isinstance(node.targets[0], ast.Name)
                    and isinstance(node.value, ast.Call)
                    and isinstance(node.value.func, ast.Attribute)
                    and node.value.func.attr == "add_subparsers"
                ):
                    sp_name = node.targets[0].id
                    break
            if sp_name:
                return _collect_subparsers_from_stmts(fn.body, sp_name, extra_sources)
    return set()


def check_cli_guide_sync(
    cli_commands: set[str],
    guide_text: str,
    internal_allowlist: frozenset[str] = CLI_GUIDE_INTERNAL_SUBCOMMANDS,
) -> list[str]:
    errors: list[str] = []
    if not cli_commands:
        return ["ticket_pilot/cli.py: no CLI subcommands extracted"]
    if stale := sorted(internal_allowlist - cli_commands):
        errors.append(f"tests/test_repo_invariants.py: stale CLI_GUIDE_INTERNAL_SUBCOMMANDS entries {stale}")
    for cmd in sorted(cli_commands - internal_allowlist):
        if not re.search(rf"\btp\s+{re.escape(cmd)}\b", guide_text):
            errors.append(f"docs/guide.md: missing documentation for CLI subcommand 'tp {cmd}'")
    return errors


def extract_nav_routes(nav_ts: str, lib_ts: str) -> list[tuple[str, str]]:
    consts = dict(re.findall(r'(?:export\s+)?const\s+([A-Z0-9_]+)\s*=\s*"([^"]+)"', nav_ts))
    roles_m = re.search(r"export\s+const\s+ROLES\s*=\s*\{(.*?)\n\}\s*as\s+const;", lib_ts, re.S)
    roles: dict[str, str] = {}
    if roles_m:
        roles = dict(re.findall(r'(\w+)\s*:\s*\{\s*label\s*:\s*"([^"]+)"', roles_m.group(1), re.S))

    def resolve_expr(expr: str) -> str:
        expr = expr.strip()
        if expr.startswith('"') and expr.endswith('"'):
            return expr[1:-1]
        if expr in consts:
            return consts[expr]
        if expr.startswith("ROLES.") and expr.endswith(".label"):
            return roles.get(expr.split(".")[1], expr)
        return expr

    routes: list[tuple[str, str]] = []
    tabs_m = re.search(r"export\s+const\s+TABS\s*=\s*\{(.*?)\n\}\s*as\s+const;", nav_ts, re.S)
    if tabs_m:
        for line in tabs_m.group(1).splitlines():
            km = re.match(r"\s*([A-Za-z_][A-Za-z0-9_]*)\s*:\s*\{\s*label\s*:\s*([^,]+),", line)
            if km:
                routes.append((km.group(1), resolve_expr(km.group(2))))

    pal_m = re.search(r"export\s+const\s+PALETTE_TABS\s*=\s*\[(.*?)\n\];", nav_ts, re.S)
    if pal_m:
        for km in re.finditer(r'\{\s*key\s*:\s*([^,]+?)\s*,\s*label\s*:\s*([^,]+?)\s*,', pal_m.group(1)):
            routes.append((resolve_expr(km.group(1)), resolve_expr(km.group(2))))

    return routes


def check_nav_guide_sync(nav_routes: list[tuple[str, str]], guide_text: str) -> list[str]:
    if not nav_routes:
        return ["web/src/app/navigation.ts: no routes extracted"]
    errors: list[str] = []
    for key, label in nav_routes:
        if label not in guide_text and f"#{key}" not in guide_text:
            errors.append(f"docs/guide.md: missing navigation route '#{key}' ({label})")
    return errors


def _extract_rust_enum_variants(enum_body: str) -> list[str]:
    """Return top-level variant identifiers from a Rust enum body."""
    cleaned = _strip_rust_line_comments(enum_body)
    variants: list[str] = []
    brace_depth = 0
    paren_depth = 0
    bracket_depth = 0
    token_buf: list[str] = []
    at_variant_start = True

    for ch in cleaned:
        if brace_depth == 0 and paren_depth == 0 and bracket_depth == 0:
            if ch == "{":
                brace_depth += 1
                at_variant_start = False
                continue
            if ch == "(":
                paren_depth += 1
                at_variant_start = False
                continue
            if ch == "[":
                bracket_depth += 1
                continue
            if ch == ",":
                if token_buf:
                    ident = "".join(token_buf).strip()
                    if ident and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", ident):
                        variants.append(ident)
                    token_buf.clear()
                at_variant_start = True
                continue
            if at_variant_start:
                if ch.isspace():
                    if token_buf:
                        ident = "".join(token_buf).strip()
                        if ident and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", ident):
                            variants.append(ident)
                        token_buf.clear()
                        at_variant_start = False
                elif ch.isalnum() or ch == "_":
                    token_buf.append(ch)
                elif ch == "#":
                    # Leading attribute `#[...]`: bracket_depth handles skipping its body.
                    continue
                else:
                    if token_buf:
                        ident = "".join(token_buf).strip()
                        if ident and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", ident):
                            variants.append(ident)
                        token_buf.clear()
                    at_variant_start = False
        else:
            if ch == "{":
                brace_depth += 1
            elif ch == "}":
                brace_depth = max(0, brace_depth - 1)
            elif ch == "(":
                paren_depth += 1
            elif ch == ")":
                paren_depth = max(0, paren_depth - 1)
            elif ch == "[":
                bracket_depth += 1
            elif ch == "]":
                bracket_depth = max(0, bracket_depth - 1)

    if token_buf:
        ident = "".join(token_buf).strip()
        if ident and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", ident):
            variants.append(ident)
    return variants


def _extract_variant_match_fallback(fn_body: str, pattern: str) -> dict[str, str]:
    """Extract `_ => "<value>"` from `Self::<Variant> ... => match ... { ... }` without cross-arm bleed."""
    out: dict[str, str] = {}
    for m in re.finditer(r"Self::([A-Za-z_][A-Za-z0-9_]*)(?:\s*(?:\{[^}]*\}|\([^)]*\)))?\s*=>\s*match\b", fn_body):
        match_body = _extract_rust_braced_body(fn_body, m.end())
        if match_body is None:
            continue
        fallback = re.search(rf"_\s*=>\s*\"({pattern})\"", match_body)
        if fallback:
            out.setdefault(m.group(1), fallback.group(1))
    return out


def extract_desktop_nav_routes(shell_rs: str) -> list[tuple[str, str, str | None]]:
    """Extract native desktop NavRoute variants with Korean labels and #hashes from shell.rs."""
    nav_body = _extract_rust_enum_body(shell_rs, "NavRoute")
    if nav_body is None:
        return []
    nav_variants = [v for v in _extract_rust_enum_variants(nav_body) if v != "WebRoute"]
    if not nav_variants:
        return []

    mon_body = _extract_rust_enum_body(shell_rs, "MonitoringSection")
    mon_variants = _extract_rust_enum_variants(mon_body) if mon_body else []

    titlebar_body = _strip_rust_line_comments(_extract_rust_fn_body(shell_rs, "titlebar_label") or "")
    hash_body = _strip_rust_line_comments(_extract_rust_fn_body(shell_rs, "hash") or "")

    direct_labels: dict[str, str] = {}
    for m in re.finditer(
        r'Self::([A-Za-z_][A-Za-z0-9_]*)(?:\s*(?:\{[^}]*\}|\([^)]*\)))?\s*=>\s*"([^"]+)"',
        titlebar_body,
    ):
        direct_labels.setdefault(m.group(1), m.group(2))
    for variant, label in _extract_variant_match_fallback(titlebar_body, r'[^"]+').items():
        direct_labels.setdefault(variant, label)

    mon_labels: dict[str, str] = {}
    for m in re.finditer(r'MonitoringSection::([A-Za-z_][A-Za-z0-9_]*)\s*=>\s*"([^"]+)"', titlebar_body):
        raw_label = m.group(2)
        mon_labels[m.group(1)] = raw_label.split("·")[-1].strip() if "·" in raw_label else raw_label

    direct_hashes: dict[str, str] = {}
    for m in re.finditer(
        r'Self::([A-Za-z_][A-Za-z0-9_]*)(?:\s*(?:\{[^}]*\}|\([^)]*\)))?\s*=>\s*"(#[a-z0-9_-]+)"',
        hash_body,
    ):
        direct_hashes.setdefault(m.group(1), m.group(2))
    for variant, route_hash in _extract_variant_match_fallback(hash_body, r"#[a-z0-9_-]+").items():
        direct_hashes.setdefault(variant, route_hash)

    mon_hashes: dict[str, str] = {}
    for m in re.finditer(r'MonitoringSection::([A-Za-z_][A-Za-z0-9_]*)\s*=>\s*"(#[a-z0-9_-]+)"', hash_body):
        mon_hashes[m.group(1)] = m.group(2)

    routes: list[tuple[str, str, str | None]] = []
    for variant in nav_variants:
        if variant == "Monitoring":
            if mon_variants:
                for sec in mon_variants:
                    routes.append((f"Monitoring::{sec}", mon_labels.get(sec, ""), mon_hashes.get(sec)))
            else:
                routes.append(("Monitoring", direct_labels.get("Monitoring", "모니터링"), direct_hashes.get("Monitoring")))
        elif variant == "Project":
            routes.append(("Project", "프로젝트 채팅", None))
        else:
            routes.append((variant, direct_labels.get(variant, ""), direct_hashes.get(variant)))
    return routes


def _extract_desktop_guide_blocks(guide_text: str) -> tuple[str | None, str | None, str | None]:
    """Return (desktop_section, supported_block, web_only_body) from docs/guide.md."""
    sec_m = re.search(r"^## desktop\b.*?(?=^## |\Z)", guide_text, re.M | re.S)
    if not sec_m:
        return None, None, None
    desktop_sec = sec_m.group(0)
    bullet_starts = list(re.finditer(r"^- \*\*([^*\n]+)\*\*:", desktop_sec, re.M))
    supported_block: str | None = None
    web_only_body: str | None = None
    for idx, bm in enumerate(bullet_starts):
        end = bullet_starts[idx + 1].start() if idx + 1 < len(bullet_starts) else len(desktop_sec)
        heading = bm.group(1)
        block = desktop_sec[bm.start() : end]
        body = desktop_sec[bm.end() : end]
        if "웹 대시보드 대비" in heading and "지원" in heading:
            supported_block = block
        elif "웹 대시보드 전용" in heading or ("웹 대시보드 대비" in heading and "제한" in heading):
            web_only_body = body
    return desktop_sec, supported_block, web_only_body


def check_desktop_nav_guide_sync(
    desktop_routes: list[tuple[str, str, str | None]],
    guide_text: str,
) -> list[str]:
    """Verify native desktop NavRoute variants are documented as supported and not listed as web-only."""
    if not desktop_routes:
        return ["desktop/crates/tp-desktop/src/shell.rs: no native NavRoute variants extracted"]
    desktop_sec, supported_block, web_only_body = _extract_desktop_guide_blocks(guide_text)
    if desktop_sec is None:
        return ["docs/guide.md: missing '## desktop' section"]
    errors: list[str] = []
    if supported_block is None:
        errors.append("docs/guide.md: missing desktop supported features bullet under '## desktop'")
    if web_only_body is None:
        errors.append("docs/guide.md: missing desktop web-only / limitations bullet under '## desktop'")
    if supported_block is None or web_only_body is None:
        return errors

    for variant, label, route_hash in desktop_routes:
        if not label:
            errors.append(f"desktop/crates/tp-desktop/src/shell.rs: missing titlebar_label for native NavRoute '{variant}'")
            continue
        if label not in supported_block:
            errors.append(f"docs/guide.md: desktop supported section missing native NavRoute '{variant}' ({label!r})")
        if re.search(rf"(?<![가-힣A-Za-z0-9_]){re.escape(label)}", web_only_body):
            errors.append(
                f"docs/guide.md: desktop web-only section still lists native NavRoute '{variant}' ({label!r})"
            )
        if route_hash and re.search(rf"{re.escape(route_hash)}(?![A-Za-z0-9_/-])", web_only_body):
            errors.append(
                f"docs/guide.md: desktop web-only section still references native NavRoute '{variant}' ({route_hash})"
            )
    return errors


def _const_int(node: ast.AST) -> int | None:
    if isinstance(node, ast.Constant) and isinstance(node.value, int) and not isinstance(node.value, bool):
        return node.value
    return None


def extract_chat_compact_defaults(chat_src: str, config_io_src: str) -> tuple[dict[str, int], dict[str, int]]:
    """Extract COMPACT_* constants from ticket_pilot/chat.py and DEFAULT_SETTINGS['chat'] from config_io.py."""
    chat_tree = ast.parse(chat_src, "ticket_pilot/chat.py")
    const_map = {
        "COMPACT_MIN_TOKENS": "compact_min_tokens",
        "COMPACT_IDLE_MIN": "compact_idle_min",
    }
    chat_consts: dict[str, int] = {}
    for node in chat_tree.body:
        val_node: ast.AST | None = None
        target_name: str | None = None
        if isinstance(node, ast.Assign) and len(node.targets) == 1 and isinstance(node.targets[0], ast.Name):
            target_name = node.targets[0].id
            val_node = node.value
        elif isinstance(node, ast.AnnAssign) and isinstance(node.target, ast.Name):
            target_name = node.target.id
            val_node = node.value
        if target_name in const_map and val_node is not None:
            iv = _const_int(val_node)
            if iv is not None:
                chat_consts[const_map[target_name]] = iv

    cfg_tree = ast.parse(config_io_src, "ticket_pilot/storage/config_io.py")
    config_chat_defaults: dict[str, int] = {}
    for node in cfg_tree.body:
        val_node = None
        if isinstance(node, ast.Assign) and any(
            isinstance(t, ast.Name) and t.id == "DEFAULT_SETTINGS" for t in node.targets
        ):
            val_node = node.value
        elif isinstance(node, ast.AnnAssign) and isinstance(node.target, ast.Name) and node.target.id == "DEFAULT_SETTINGS":
            val_node = node.value
        if isinstance(val_node, ast.Dict):
            for k_node, v_node in zip(val_node.keys, val_node.values, strict=True):
                if k_node is not None and _const_str(k_node) == "chat" and isinstance(v_node, ast.Dict):
                    for ck, cv in zip(v_node.keys, v_node.values, strict=True):
                        if ck is not None and (key := _const_str(ck)) is not None and (iv := _const_int(cv)) is not None:
                            config_chat_defaults[key] = iv
                    break
            break

    return chat_consts, config_chat_defaults


def _parse_korean_int(raw: str) -> int | None:
    text = raw.strip()
    m_man = re.match(r"(\d+(?:,\d{3})*|\d+)\s*만(?!\s*[\d.,천백십])", text)
    if m_man:
        return int(m_man.group(1).replace(",", "")) * 10_000
    m_num = re.match(r"(\d+(?:,\d{3})*|\d+)(?!\s*[\d.,만천백십])", text)
    if m_num:
        return int(m_num.group(1).replace(",", ""))
    return None


def check_chat_defaults_guide_sync(
    chat_consts: dict[str, int],
    config_chat_defaults: dict[str, int],
    guide_text: str,
) -> list[str]:
    """Verify chat compaction/idle default constants and DEFAULT_SETTINGS['chat'] stay synced with docs/guide.md."""
    errors: list[str] = []
    required_keys = ("compact_min_tokens", "compact_idle_min")
    for key in required_keys:
        if key not in chat_consts:
            errors.append(f"ticket_pilot/chat.py: missing integer constant for '{key}'")
        if key not in config_chat_defaults:
            errors.append(f"ticket_pilot/storage/config_io.py: DEFAULT_SETTINGS['chat'] missing '{key}'")
    if errors:
        return errors

    for key in required_keys:
        if chat_consts[key] != config_chat_defaults[key]:
            errors.append(
                f"chat default mismatch for '{key}': chat.py={chat_consts[key]} vs "
                f"config_io.py={config_chat_defaults[key]}"
            )

    for key, expected_val in sorted(config_chat_defaults.items()):
        key_re = re.compile(rf"`?(?:global\.)?chat\.{re.escape(key)}`?")
        if not key_re.search(guide_text):
            errors.append(f"docs/guide.md: missing documentation for default setting 'chat.{key}' (default {expected_val})")
            continue
        default_re = re.compile(rf"`?(?:global\.)?chat\.{re.escape(key)}`?\s*\(\s*기본\s*([^)]+)\)")
        matches = list(default_re.finditer(guide_text))
        if not matches:
            errors.append(
                f"docs/guide.md: missing default value annotation '(기본 ...)' for 'chat.{key}' (expected {expected_val})"
            )
            continue
        for m in matches:
            parsed = _parse_korean_int(m.group(1))
            if parsed != expected_val:
                errors.append(
                    f"docs/guide.md: default value for 'chat.{key}' is {m.group(1).strip()!r} "
                    f"(parsed={parsed}), expected {expected_val}"
                )
    return errors


def check_pyright_config(
    pyproject: dict,
    py_files: list[str],
    legacy_non_strict: set[str] | frozenset[str],
) -> list[str]:
    """Ensure stdlib-only runtime, exact dev tool pins, and strict pyright coverage for new Python files."""
    errors: list[str] = []
    deps = pyproject.get("project", {}).get("dependencies")
    if deps != []:
        errors.append(f"pyproject.toml: [project].dependencies must be empty (stdlib-only runtime), got {deps!r}")

    dev_deps = pyproject.get("dependency-groups", {}).get("dev")
    if not isinstance(dev_deps, list):
        errors.append("pyproject.toml: [dependency-groups].dev must be a list")
    else:
        for tool in ("ruff", "pyright"):
            if not any(isinstance(item, str) and re.fullmatch(rf"{tool}==[0-9][0-9A-Za-z._-]*", item) for item in dev_deps):
                errors.append(f"pyproject.toml: [dependency-groups].dev must pin {tool}==<version>")

    pyright_cfg = pyproject.get("tool", {}).get("pyright", {})
    strict_list = pyright_cfg.get("strict", [])
    ignore_list = pyright_cfg.get("ignore", [])
    if not isinstance(strict_list, list) or not isinstance(ignore_list, list):
        errors.append("pyproject.toml: [tool.pyright].strict and ignore must be lists")
        return errors

    py_file_set = set(py_files)
    strict_set = set(strict_list)
    ignore_set = set(ignore_list)

    if len(strict_list) != len(strict_set):
        errors.append("pyproject.toml: duplicate entries in [tool.pyright].strict")
    if len(ignore_list) != len(ignore_set):
        errors.append("pyproject.toml: duplicate entries in [tool.pyright].ignore")

    missing_strict = sorted(strict_set - py_file_set)
    if missing_strict:
        errors.append(f"pyproject.toml: nonexistent paths in [tool.pyright].strict: {missing_strict}")
    missing_ignore = sorted(ignore_set - py_file_set)
    if missing_ignore:
        errors.append(f"pyproject.toml: nonexistent paths in [tool.pyright].ignore: {missing_ignore}")

    overlap = sorted(strict_set & ignore_set)
    if overlap:
        errors.append(f"pyproject.toml: paths appear in both strict and ignore: {overlap}")

    untracked_new = sorted(py_file_set - strict_set - set(legacy_non_strict))
    if untracked_new:
        errors.append(f"pyproject.toml: new Python files must be added to [tool.pyright].strict: {untracked_new}")

    ignored_new = sorted(ignore_set - set(legacy_non_strict))
    if ignored_new:
        errors.append(f"pyproject.toml: new/strict files must not be added to [tool.pyright].ignore: {ignored_new}")

    return errors


def _rel_to_mod(rel: str) -> str:
    parts = rel[:-3].split("/")
    if parts[-1] == "__init__":
        parts.pop()
    return ".".join(parts)


def _resolve_relative_mod(cur_mod: str, is_pkg: bool, level: int, module: str | None) -> str:
    parts = cur_mod.split(".")
    if not is_pkg:
        parts = parts[:-1]
    if level > 1:
        parts = parts[: -(level - 1)]
    if module:
        parts.extend(module.split("."))
    return ".".join(parts)


def _is_loaded_outside(tree: ast.AST, exclude: ast.AST, name: str) -> bool:
    def walk(node: ast.AST) -> bool:
        if node is exclude:
            return False
        if isinstance(node, ast.Name) and isinstance(node.ctx, ast.Load) and node.id == name:
            return True
        return any(walk(ch) for ch in ast.iter_child_nodes(node))

    return walk(tree)


def _dotted_parts(node: ast.AST) -> list[str] | None:
    parts: list[str] = []
    cur = node
    while isinstance(cur, ast.Attribute):
        parts.append(cur.attr)
        cur = cur.value
    if isinstance(cur, ast.Name):
        parts.append(cur.id)
        parts.reverse()
        return parts
    return None


def check_dead_python_symbols(
    target_sources: dict[str, str],
    reference_sources: dict[str, str],
    *,
    extra_text: str = "",
    allowlist: frozenset[tuple[str, str]] = DEAD_SYMBOL_ALLOWLIST,
) -> list[str]:
    """Detect unused top-level functions/classes, module variables, and class methods across the repo."""
    target_trees = {rel: ast.parse(src, rel) for rel, src in target_sources.items()}
    ref_trees = {
        rel: (target_trees[rel] if rel in target_trees else ast.parse(src, rel))
        for rel, src in reference_sources.items()
    }
    mod_to_rel = {_rel_to_mod(rel): rel for rel in target_sources}

    reexport_mods: dict[tuple[str, str], str] = {}
    reexport_syms: dict[tuple[str, str], tuple[str, str]] = {}
    for rel, tree in target_trees.items():
        cur_mod = _rel_to_mod(rel)
        is_pkg = rel.endswith("/__init__.py")
        for node in tree.body:
            if isinstance(node, ast.Import):
                for a in node.names:
                    local = a.asname or a.name.split(".")[0]
                    mod = a.name if a.asname else a.name.split(".")[0]
                    if mod in mod_to_rel:
                        reexport_mods[(rel, local)] = mod
            elif isinstance(node, ast.ImportFrom):
                base = (
                    _resolve_relative_mod(cur_mod, is_pkg, node.level, node.module)
                    if node.level > 0
                    else (node.module or "")
                )
                for a in node.names:
                    if a.name == "*":
                        continue
                    local = a.asname or a.name
                    submod = f"{base}.{a.name}" if base else a.name
                    if submod in mod_to_rel:
                        reexport_mods[(rel, local)] = submod
                    elif base in mod_to_rel:
                        reexport_syms[(rel, local)] = (mod_to_rel[base], a.name)

    referenced: set[tuple[str, str]] = set()
    dynamic_attrs: set[str] = set()

    for rel, tree in ref_trees.items():
        cur_mod = _rel_to_mod(rel)
        is_pkg = rel.endswith("/__init__.py")
        mod_aliases: dict[str, str] = {}
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for a in node.names:
                    local = a.asname or a.name.split(".")[0]
                    mod = a.name if a.asname else a.name.split(".")[0]
                    mod_aliases[local] = mod
                    if a.asname is None and "." in a.name:
                        mod_aliases[a.name] = a.name
            elif isinstance(node, ast.ImportFrom):
                base = (
                    _resolve_relative_mod(cur_mod, is_pkg, node.level, node.module)
                    if node.level > 0
                    else (node.module or "")
                )
                for a in node.names:
                    if a.name == "*":
                        if base in mod_to_rel:
                            t_rel = mod_to_rel[base]
                            for n in target_trees[t_rel].body:
                                if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                                    referenced.add((t_rel, n.name))
                                elif isinstance(n, ast.Assign):
                                    for t in n.targets:
                                        if isinstance(t, ast.Name):
                                            referenced.add((t_rel, t.id))
                                elif isinstance(n, ast.AnnAssign) and isinstance(n.target, ast.Name):
                                    referenced.add((t_rel, n.target.id))
                        continue
                    submod = f"{base}.{a.name}" if base else a.name
                    local = a.asname or a.name
                    if submod in mod_to_rel:
                        mod_aliases[local] = submod
                    elif base in mod_to_rel:
                        t_rel = mod_to_rel[base]
                        referenced.add((t_rel, a.name))
                        if (t_rel, a.name) in reexport_mods:
                            mod_aliases[local] = reexport_mods[(t_rel, a.name)]
                        elif (t_rel, a.name) in reexport_syms:
                            referenced.add(reexport_syms[(t_rel, a.name)])

        def resolve_mod_target(expr: ast.AST, aliases: dict[str, str] = mod_aliases) -> str | None:
            parts = _dotted_parts(expr)
            if not parts or parts[0] not in aliases:
                return None
            head_mod = aliases[parts[0]]
            if len(parts) == 1:
                return mod_to_rel.get(head_mod)
            full_mod = f"{head_mod}.{'.'.join(parts[1:])}"
            if full_mod in mod_to_rel:
                return mod_to_rel[full_mod]
            if len(parts) == 2 and head_mod in mod_to_rel:
                re_mod = reexport_mods.get((mod_to_rel[head_mod], parts[1]))
                if re_mod:
                    return mod_to_rel.get(re_mod)
            return None

        for node in ast.walk(tree):
            if isinstance(node, ast.Attribute):
                t_rel = resolve_mod_target(node.value)
                if t_rel is not None:
                    referenced.add((t_rel, node.attr))
                    if (t_rel, node.attr) in reexport_syms:
                        referenced.add(reexport_syms[(t_rel, node.attr)])
                else:
                    dynamic_attrs.add(node.attr)
            elif isinstance(node, ast.Call):
                fn_parts = _dotted_parts(node.func)
                fn_name = fn_parts[-1] if fn_parts else ""
                if fn_name in ("getattr", "hasattr", "setattr") and len(node.args) >= 2:
                    attr_name = _const_str(node.args[1])
                    if attr_name is not None:
                        t_rel = resolve_mod_target(node.args[0])
                        if t_rel is not None:
                            referenced.add((t_rel, attr_name))
                        else:
                            dynamic_attrs.add(attr_name)
                elif fn_parts and fn_parts[-2:] == ["patch", "object"]:
                    target_expr = node.args[0] if node.args else next((kw.value for kw in node.keywords if kw.arg == "target"), None)
                    attr_expr = node.args[1] if len(node.args) >= 2 else next((kw.value for kw in node.keywords if kw.arg == "attribute"), None)
                    attr_name = _const_str(attr_expr) if attr_expr is not None else None
                    if target_expr is not None and attr_name is not None:
                        t_rel = resolve_mod_target(target_expr)
                        if t_rel is not None:
                            referenced.add((t_rel, attr_name))
                        else:
                            dynamic_attrs.add(attr_name)
                elif fn_name == "patch":
                    target_expr = node.args[0] if node.args else next((kw.value for kw in node.keywords if kw.arg == "target"), None)
                    target_str = _const_str(target_expr) if target_expr is not None else None
                    if target_str and "." in target_str:
                        mod_p, sym_p = target_str.rsplit(".", 1)
                        if mod_p in mod_to_rel:
                            referenced.add((mod_to_rel[mod_p], sym_p))
                        elif "." in mod_p:
                            parent_mod, cls_name = mod_p.rsplit(".", 1)
                            if parent_mod in mod_to_rel:
                                referenced.add((mod_to_rel[parent_mod], cls_name))
                                dynamic_attrs.add(sym_p)

    errors: list[str] = []
    used_allowlist: set[tuple[str, str]] = set()
    for rel, tree in sorted(target_trees.items()):
        exported_all: set[str] = set()
        for node in tree.body:
            if isinstance(node, ast.Assign) and any(isinstance(t, ast.Name) and t.id == "__all__" for t in node.targets):
                if isinstance(node.value, (ast.List, ast.Tuple)):
                    for elt in node.value.elts:
                        if (s := _const_str(elt)) is not None:
                            exported_all.add(s)

        for node in tree.body:
            if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                name = node.name
                if name.startswith("__") and name.endswith("__"):
                    continue
                is_ref = (
                    (rel, name) in referenced
                    or name in exported_all
                    or _is_loaded_outside(tree, node, name)
                    or (extra_text and re.search(rf"\b{re.escape(name)}\b", extra_text) is not None)
                )
                if (rel, name) in allowlist:
                    if is_ref:
                        errors.append(f"stale DEAD_SYMBOL_ALLOWLIST entry: {(rel, name)}")
                    used_allowlist.add((rel, name))
                elif not is_ref:
                    errors.append(f"{rel}:{node.lineno}: unused top-level symbol '{name}'")
                if isinstance(node, ast.ClassDef):
                    is_http_handler = any(
                        (_dotted_parts(b) or [""])[-1].endswith("HTTPRequestHandler")
                        for b in node.bases
                    )
                    for item in node.body:
                        if isinstance(item, (ast.FunctionDef, ast.AsyncFunctionDef)):
                            mname = item.name
                            if mname.startswith("__") and mname.endswith("__"):
                                continue
                            if is_http_handler and mname in FRAMEWORK_METHOD_NAMES:
                                continue
                            m_ref = (
                                mname in dynamic_attrs
                                or (rel, mname) in referenced
                            )
                            key = (rel, f"{name}.{mname}")
                            if key in allowlist:
                                if m_ref:
                                    errors.append(f"stale DEAD_SYMBOL_ALLOWLIST entry: {key}")
                                used_allowlist.add(key)
                            elif not m_ref:
                                errors.append(f"{rel}:{item.lineno}: unused method '{name}.{mname}'")
            else:
                targets: list[str] = []
                if isinstance(node, ast.Assign):
                    for t in node.targets:
                        if isinstance(t, ast.Name):
                            targets.append(t.id)
                elif isinstance(node, ast.AnnAssign) and isinstance(node.target, ast.Name):
                    targets.append(node.target.id)
                for name in targets:
                    if name == "_" or (name.startswith("__") and name.endswith("__")):
                        continue
                    is_ref = (
                        (rel, name) in referenced
                        or name in exported_all
                        or _is_loaded_outside(tree, node, name)
                        or (extra_text and re.search(rf"\b{re.escape(name)}\b", extra_text) is not None)
                    )
                    if (rel, name) in allowlist:
                        if is_ref:
                            errors.append(f"stale DEAD_SYMBOL_ALLOWLIST entry: {(rel, name)}")
                        used_allowlist.add((rel, name))
                    elif not is_ref:
                        errors.append(f"{rel}:{node.lineno}: unused module variable '{name}'")

    for entry in sorted(allowlist - used_allowlist):
        errors.append(f"stale DEAD_SYMBOL_ALLOWLIST entry (not found): {entry}")
    return errors


def _classify_architecture_layer(mod: str) -> str:
    if mod in ARCH_FOUNDATION_MODULES:
        return "foundation"
    if mod == "ticket_pilot.storage" or mod.startswith("ticket_pilot.storage."):
        return "storage"
    if mod in ARCH_CONFIG_RUNTIME_MODULES:
        return "config_runtime"
    if mod == "ticket_pilot.integrations" or mod.startswith("ticket_pilot.integrations.") or mod in ARCH_INTEGRATION_EXTRA_MODULES:
        return "integrations"
    if mod == "ticket_pilot.agents" or mod.startswith("ticket_pilot.agents.") or mod in ARCH_AGENT_SUPPORT_MODULES:
        return "agents"
    if mod == "ticket_pilot.http_api" or mod.startswith("ticket_pilot.http_api."):
        return "http_api"
    if mod == "ticket_pilot.server":
        return "server"
    if mod == "ticket_pilot.tick":
        return "tick"
    if mod == "ticket_pilot.cli" or mod.startswith(("ticket_pilot.cli_", "ticket_pilot.cli.")):
        return "cli"
    return "domain"


def _scan_module_import_edges(
    rel: str,
    src: str,
    mod_to_rel: dict[str, str],
) -> tuple[str, set[str], list[tuple[int, str]], list[tuple[int, str, str]]]:
    cur_mod = _rel_to_mod(rel)
    is_pkg = rel.endswith("/__init__.py")
    tree = ast.parse(src, rel)
    runtime_deps: set[str] = set()
    all_edges: list[tuple[int, str]] = []
    seen_edges: set[tuple[int, str]] = set()
    lazy_imports: list[tuple[int, str, str]] = []

    importlib_aliases: set[str] = set()
    import_module_aliases: set[str] = set()
    builtins_aliases: set[str] = set()
    dunder_import_aliases: set[str] = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            for alias in node.names:
                if alias.name == "importlib":
                    importlib_aliases.add(alias.asname or "importlib")
                elif alias.asname is None and alias.name.startswith("importlib."):
                    importlib_aliases.add("importlib")
                elif alias.name == "builtins":
                    builtins_aliases.add(alias.asname or "builtins")
                elif alias.asname is None and alias.name.startswith("builtins."):
                    builtins_aliases.add("builtins")
        elif isinstance(node, ast.ImportFrom) and node.level == 0:
            if node.module == "importlib":
                for alias in node.names:
                    if alias.name == "import_module":
                        import_module_aliases.add(alias.asname or "import_module")
            elif node.module == "builtins":
                for alias in node.names:
                    if alias.name == "__import__":
                        dunder_import_aliases.add(alias.asname or "__import__")

    def is_type_checking_if(node: ast.If) -> bool:
        t = node.test
        return (isinstance(t, ast.Name) and t.id == "TYPE_CHECKING") or (
            isinstance(t, ast.Attribute) and t.attr == "TYPE_CHECKING"
        )

    def add_edge(tgt: str, lineno: int, *, in_tc: bool) -> None:
        if tgt in mod_to_rel and tgt != cur_mod:
            edge = (lineno, tgt)
            if edge not in seen_edges:
                seen_edges.add(edge)
                all_edges.append(edge)
            if not in_tc:
                runtime_deps.add(tgt)

    def record_import(tgt: str, lineno: int, *, in_fn: bool, in_tc: bool) -> None:
        if tgt in mod_to_rel and tgt != cur_mod:
            add_edge(tgt, lineno, in_tc=in_tc)
            if in_fn and not in_tc:
                lazy_imports.append((lineno, tgt, f"{rel}:{lineno}: lazy internal import '{tgt}'"))

    def scan_dynamic_imports(stmt: ast.stmt, *, in_tc: bool) -> None:
        for sub in _walk_exprs_only(stmt):
            if not isinstance(sub, ast.Call):
                continue
            fn_name = _dotted_name(sub.func)
            is_import_module = fn_name in import_module_aliases or any(
                fn_name == f"{il}.import_module" for il in importlib_aliases
            )
            is_dunder_import = (
                fn_name == "__import__"
                or fn_name in dunder_import_aliases
                or any(fn_name == f"{b}.__import__" for b in builtins_aliases)
            )
            if not (is_import_module or is_dunder_import):
                continue

            name_node = sub.args[0] if sub.args else next((kw.value for kw in sub.keywords if kw.arg == "name"), None)
            raw_mod = _const_str(name_node) if name_node is not None else None
            resolved: str | None = None
            if raw_mod is not None:
                if is_import_module and raw_mod.startswith("."):
                    level = len(raw_mod) - len(raw_mod.lstrip("."))
                    remainder = raw_mod[level:] or None
                    pkg_node = sub.args[1] if len(sub.args) >= 2 else next(
                        (kw.value for kw in sub.keywords if kw.arg == "package"),
                        None,
                    )
                    if pkg_node is not None:
                        pkg_str = _const_str(pkg_node)
                        if pkg_str is not None:
                            resolved = _resolve_relative_mod(pkg_str, True, level, remainder)
                        elif isinstance(pkg_node, ast.Name) and pkg_node.id == "__package__":
                            resolved = _resolve_relative_mod(cur_mod, is_pkg, level, remainder)
                else:
                    resolved = raw_mod

            matched_targets: list[str] = []
            if resolved is not None and resolved in mod_to_rel:
                matched_targets.append(resolved)
                if is_dunder_import:
                    fromlist_node = sub.args[3] if len(sub.args) >= 4 else next(
                        (kw.value for kw in sub.keywords if kw.arg == "fromlist"),
                        None,
                    )
                    if isinstance(fromlist_node, (ast.Tuple, ast.List)):
                        for elt in fromlist_node.elts:
                            if (item := _const_str(elt)) is not None:
                                sub_tgt = f"{resolved}.{item}"
                                if sub_tgt in mod_to_rel and sub_tgt not in matched_targets:
                                    matched_targets.append(sub_tgt)

            if matched_targets:
                for tgt in matched_targets:
                    add_edge(tgt, sub.lineno, in_tc=in_tc)
                    if not in_tc:
                        lazy_imports.append((
                            sub.lineno,
                            tgt,
                            f"{rel}:{sub.lineno}: dynamic internal import '{tgt}' via {fn_name}()",
                        ))
            elif not in_tc and not (resolved is not None and resolved.split(".")[0] in STDLIB_NAMES):
                lazy_imports.append((
                    sub.lineno,
                    "<dynamic>",
                    f"{rel}:{sub.lineno}: disallowed dynamic import via {fn_name}()",
                ))

    def walk(stmts: list[ast.stmt], *, in_fn: bool = False, in_tc: bool = False) -> None:
        for stmt in stmts:
            if isinstance(stmt, ast.If) and is_type_checking_if(stmt):
                walk(stmt.body, in_fn=in_fn, in_tc=True)
                walk(stmt.orelse, in_fn=in_fn, in_tc=in_tc)
                continue
            if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef)):
                scan_dynamic_imports(stmt, in_tc=in_tc)
                walk(stmt.body, in_fn=True, in_tc=in_tc)
                continue

            scan_dynamic_imports(stmt, in_tc=in_tc)
            if isinstance(stmt, ast.Import):
                for alias in stmt.names:
                    record_import(alias.name, stmt.lineno, in_fn=in_fn, in_tc=in_tc)
            elif isinstance(stmt, ast.ImportFrom):
                base = (
                    _resolve_relative_mod(cur_mod, is_pkg, stmt.level, stmt.module)
                    if stmt.level > 0
                    else (stmt.module or "")
                )
                sub_targets = [f"{base}.{alias.name}" if base else alias.name for alias in stmt.names]
                only_submodules = bool(stmt.names) and all(
                    alias.name != "*" and sub in mod_to_rel for alias, sub in zip(stmt.names, sub_targets)
                )
                is_ancestor_pkg = bool(base) and (cur_mod == base or cur_mod.startswith(f"{base}."))
                if base in mod_to_rel and not (is_ancestor_pkg and only_submodules):
                    record_import(base, stmt.lineno, in_fn=in_fn, in_tc=in_tc)
                for sub in sub_targets:
                    if sub in mod_to_rel:
                        record_import(sub, stmt.lineno, in_fn=in_fn, in_tc=in_tc)

            for attr in ("body", "orelse", "finalbody"):
                sub = getattr(stmt, attr, None)
                if isinstance(sub, list):
                    walk(sub, in_fn=in_fn, in_tc=in_tc)
            for handler in getattr(stmt, "handlers", ()) or ():
                walk(handler.body, in_fn=in_fn, in_tc=in_tc)
            for case in getattr(stmt, "cases", ()) or ():
                walk(case.body, in_fn=in_fn, in_tc=in_tc)

    walk(tree.body)
    return cur_mod, runtime_deps, all_edges, lazy_imports


def check_import_graph_acyclic_and_no_lazy_imports(
    sources: dict[str, str],
    *,
    lazy_allowlist: frozenset[tuple[str, str]] = LAZY_IMPORT_ALLOWLIST,
) -> list[str]:
    """Check that internal imports form a DAG (0 SCCs of size > 1) with no function-body or dynamic imports."""
    mod_to_rel = {_rel_to_mod(rel): rel for rel in sources}
    edges: dict[str, set[str]] = {mod: set() for mod in mod_to_rel}
    lazy_errors: list[str] = []
    used_allowlist: set[tuple[str, str]] = set()

    for rel, src in sorted(sources.items()):
        cur_mod, deps, _, lazy = _scan_module_import_edges(rel, src, mod_to_rel)
        edges[cur_mod] = deps
        for _, tgt, msg in lazy:
            key = (rel, tgt)
            if key in lazy_allowlist:
                used_allowlist.add(key)
            else:
                lazy_errors.append(msg)

    idx_counter = [0]
    stack: list[str] = []
    on_stack: set[str] = set()
    indices: dict[str, int] = {}
    low: dict[str, int] = {}
    sccs: list[list[str]] = []

    def strongconnect(v: str) -> None:
        indices[v] = low[v] = idx_counter[0]
        idx_counter[0] += 1
        stack.append(v)
        on_stack.add(v)
        for w in sorted(edges[v]):
            if w not in indices:
                strongconnect(w)
                low[v] = min(low[v], low[w])
            elif w in on_stack:
                low[v] = min(low[v], indices[w])
        if low[v] == indices[v]:
            comp: list[str] = []
            while True:
                w = stack.pop()
                on_stack.remove(w)
                comp.append(w)
                if w == v:
                    break
            if len(comp) > 1:
                sccs.append(sorted(comp))

    for mod in sorted(mod_to_rel):
        if mod not in indices:
            strongconnect(mod)

    errors = [f"import cycle SCC ({len(comp)} modules): {comp}" for comp in sccs]
    errors.extend(sorted(lazy_errors))
    for entry in sorted(lazy_allowlist - used_allowlist):
        errors.append(f"stale LAZY_IMPORT_ALLOWLIST entry: {entry}")
    return errors


def check_architecture_layer_boundaries(
    sources: dict[str, str],
    *,
    allowed_deps: dict[str, frozenset[str]] = ARCH_LAYER_ALLOWED_DEPS,
    verify_configured_modules: bool = False,
) -> list[str]:
    """Enforce unidirectional architecture layer boundaries across internal imports."""
    errors: list[str] = []

    # Verify the layer policy graph itself is acyclic (excluding self-edges).
    policy_idx = [0]
    policy_stack: list[str] = []
    policy_on_stack: set[str] = set()
    policy_indices: dict[str, int] = {}
    policy_low: dict[str, int] = {}

    def policy_scc(layer: str) -> None:
        policy_indices[layer] = policy_low[layer] = policy_idx[0]
        policy_idx[0] += 1
        policy_stack.append(layer)
        policy_on_stack.add(layer)
        for nxt in sorted(allowed_deps.get(layer, frozenset()) - {layer}):
            if nxt not in allowed_deps:
                errors.append(f"architecture layer policy references unknown layer '{nxt}' from '{layer}'")
                continue
            if nxt not in policy_indices:
                policy_scc(nxt)
                policy_low[layer] = min(policy_low[layer], policy_low[nxt])
            elif nxt in policy_on_stack:
                policy_low[layer] = min(policy_low[layer], policy_indices[nxt])
        if policy_low[layer] == policy_indices[layer]:
            comp: list[str] = []
            while True:
                w = policy_stack.pop()
                policy_on_stack.remove(w)
                comp.append(w)
                if w == layer:
                    break
            if len(comp) > 1:
                errors.append(f"architecture layer policy cycle: {sorted(comp)}")

    for layer in sorted(allowed_deps):
        if layer not in policy_indices:
            policy_scc(layer)

    mod_to_rel = {_rel_to_mod(rel): rel for rel in sources}
    if verify_configured_modules:
        configured = (
            ARCH_FOUNDATION_MODULES
            | ARCH_CONFIG_RUNTIME_MODULES
            | ARCH_INTEGRATION_EXTRA_MODULES
            | ARCH_AGENT_SUPPORT_MODULES
        )
        for mod in sorted(configured):
            if mod not in mod_to_rel:
                errors.append(f"stale architecture layer module entry: '{mod}'")

    for rel, src in sorted(sources.items()):
        cur_mod, _, all_edges, _ = _scan_module_import_edges(rel, src, mod_to_rel)
        src_layer = _classify_architecture_layer(cur_mod)
        allowed_targets = allowed_deps.get(src_layer, frozenset())
        for lineno, tgt_mod in all_edges:
            tgt_layer = _classify_architecture_layer(tgt_mod)
            if tgt_layer not in allowed_targets:
                errors.append(
                    f"{rel}:{lineno}: forbidden layer import {src_layer} -> {tgt_layer} ('{cur_mod}' -> '{tgt_mod}')"
                )
    return errors


def check_milestone_attribution_blame_guard(source: str) -> list[str]:
    """Ensure prior_fixes path fallback cannot bypass non-empty blamed_commits evidence."""
    violations: list[str] = []
    tree = ast.parse(source, filename="ticket_pilot/milestone_attribution.py")
    funcs = {
        node.name: node
        for node in ast.walk(tree)
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef))
    }

    compute_fn = funcs.get("_compute_milestone_review_attributions")
    if compute_fn is None:
        return ["missing _compute_milestone_review_attributions"]

    # 1) _compute_milestone_review_attributions must not reference fix_files/prev_paths directly
    #    in comparisons/membership checks; it must delegate to _match_prior_fix_run.
    for node in ast.walk(compute_fn):
        if isinstance(node, ast.Compare):
            for sub in ast.walk(node):
                if isinstance(sub, ast.Name) and sub.id in ("fix_files", "prev_paths"):
                    violations.append(
                        f"_compute_milestone_review_attributions:{sub.lineno}: inline path fallback using "
                        f"'{sub.id}' bypasses _match_prior_fix_run blame guard"
                    )

    # 2) _match_prior_fix_run must exist and guard any fix_files/prev_paths fallback behind empty blamed_commits.
    helper_fn = funcs.get("_match_prior_fix_run")
    if helper_fn is None:
        violations.append("missing _match_prior_fix_run helper")
        return violations

    def _is_blamed_commits_truthy(test: ast.expr) -> bool:
        return isinstance(test, ast.Name) and test.id == "blamed_commits"

    def _is_blamed_commits_falsy(test: ast.expr) -> bool:
        return (
            isinstance(test, ast.UnaryOp)
            and isinstance(test.op, ast.Not)
            and _is_blamed_commits_truthy(test.operand)
        )

    def _always_returns(stmts: list[ast.stmt]) -> bool:
        return any(isinstance(s, ast.Return) for s in stmts)

    def _scan_stmts(stmts: list[ast.stmt], *, blame_known_empty: bool) -> None:
        empty_here = blame_known_empty
        for stmt in stmts:
            if isinstance(stmt, ast.If):
                if _is_blamed_commits_truthy(stmt.test):
                    _scan_stmts(stmt.body, blame_known_empty=False)
                    _scan_stmts(stmt.orelse, blame_known_empty=True)
                    if _always_returns(stmt.body):
                        empty_here = True
                    continue
                if _is_blamed_commits_falsy(stmt.test):
                    _scan_stmts(stmt.body, blame_known_empty=True)
                    _scan_stmts(stmt.orelse, blame_known_empty=False)
                    continue
            if not empty_here:
                for sub in ast.walk(stmt):
                    if isinstance(sub, ast.Name) and isinstance(sub.ctx, ast.Load) and sub.id in (
                        "fix_files",
                        "prev_paths",
                    ):
                        violations.append(
                            f"_match_prior_fix_run:{sub.lineno}: '{sub.id}' path fallback is not guarded "
                            "by empty blamed_commits"
                        )
            else:
                for child in ast.iter_child_nodes(stmt):
                    if isinstance(child, ast.stmt):
                        _scan_stmts([child], blame_known_empty=True)

    _scan_stmts(helper_fn.body, blame_known_empty=False)
    return violations


def check_no_legacy_orca(rel_path: str, source: str) -> list[str]:
    if rel_path in LEGACY_ORCA_ALLOWLIST:
        return []
    errors: list[str] = []
    for idx, line in enumerate(source.splitlines(), 1):
        if m := _LEGACY_ORCA_RE.search(line):
            errors.append(f"{rel_path}:{idx}: legacy Orca reference '{m.group(0)}' outside allowlist")
    return errors


class RepoInvariantsTest(unittest.TestCase):
    def test_python_stdlib_only(self):
        script_locals = {"ticket_pilot"} | {p.stem for p in SCRIPTS_DIR.glob("*.py")}
        errors: list[str] = []
        for p in _iter_py_files(TICKET_PILOT_DIR):
            errors.extend(check_stdlib_imports(_rel(p), p.read_text(encoding="utf-8"), {"ticket_pilot"}))
        for p in _iter_py_files(SCRIPTS_DIR):
            errors.extend(check_stdlib_imports(_rel(p), p.read_text(encoding="utf-8"), script_locals))
        self.assertEqual(errors, [])

    def test_stdlib_negative_self_test(self):
        bad = "import requests\nfrom yaml import safe_load\n"
        errs = check_stdlib_imports("ticket_pilot/example.py", bad, {"ticket_pilot"})
        self.assertEqual(len(errs), 2)
        good = "import compression.zstd\nfrom . import runtime\nfrom ticket_pilot import cli\n"
        self.assertEqual(check_stdlib_imports("ticket_pilot/example.py", good, {"ticket_pilot"}), [])

    def test_no_forbidden_tracked_paths(self):
        proc = subprocess.run(
            ["git", "ls-files", "-z"],
            cwd=ROOT,
            capture_output=True,
            check=True,
        )
        tracked = [p for p in proc.stdout.decode("utf-8", errors="replace").split("\0") if p]
        self.assertEqual(check_forbidden_tracked_paths(tracked), [])

    def test_forbidden_tracked_paths_negative_self_test(self):
        bad = [
            "data/tp.db",
            "web/node_modules/react/index.js",
            "web/dist/index.html",
            "config/settings.json",
            "config/project_map.json",
            "docker/.env",
            "docker/compose.override.yaml",
            "web/tsconfig.tsbuildinfo",
        ]
        self.assertEqual(len(check_forbidden_tracked_paths(bad)), len(bad))
        good = [
            "config/settings.example.json",
            "config/project_map.example.json",
            "docker/.env.example",
            "docker/compose.yaml",
        ]
        self.assertEqual(check_forbidden_tracked_paths(good), [])

    def test_asana_write_boundary_and_token_leaks(self):
        errors: list[str] = []
        for p in _iter_py_files(TICKET_PILOT_DIR, SCRIPTS_DIR):
            rel = _rel(p)
            src = p.read_text(encoding="utf-8")
            errors.extend(check_asana_writes(rel, src))
            errors.extend(check_asana_token_leaks(rel, src))
        self.assertEqual(errors, [])

    def test_asana_negative_self_test(self):
        bad_write = "from ticket_pilot.integrations import asana\nasana.asana('POST', '/tasks/1/stories', body={'text': 'hi'})\n"
        self.assertEqual(len(check_asana_writes("ticket_pilot/other.py", bad_write)), 1)
        bad_write_2 = "from .integrations.asana import asana\nasana('PUT', '/tasks/1')\n"
        self.assertEqual(len(check_asana_writes("ticket_pilot/other.py", bad_write_2)), 1)
        bad_write_3 = "import urllib.request\nurllib.request.Request(f'https://app.asana.com/api/1.0/tasks/{gid}', method='POST')\n"
        self.assertEqual(len(check_asana_writes("ticket_pilot/other.py", bad_write_3)), 1)
        good_read = "from .integrations.asana import asana\nasana('GET', '/users/me')\n"
        self.assertEqual(check_asana_writes("ticket_pilot/other.py", good_read), [])

        bad_leak = (
            "import logging\n"
            "from .integrations.asana import asana_token\n"
            "def f(cond):\n"
            "    print(asana_token())\n"
            "    tok = asana_token()\n"
            "    if cond:\n"
            "        logging.info(f'pat={tok}')\n"
        )
        self.assertEqual(len(check_asana_token_leaks("ticket_pilot/other.py", bad_leak)), 2)

    def test_worktree_removal_boundary(self):
        errors: list[str] = []
        for p in _iter_py_files(TICKET_PILOT_DIR, SCRIPTS_DIR):
            errors.extend(check_worktree_remove_py(_rel(p), p.read_text(encoding="utf-8")))
        for p in sorted(PROMPTS_DIR.glob("automation_*.md")):
            errors.extend(check_worktree_remove_prompt(_rel(p), p.read_text(encoding="utf-8")))
        self.assertEqual(errors, [])

    def test_worktree_removal_negative_self_test(self):
        bad_py = (
            "import subprocess\n"
            "from . import runner as R\n"
            "def f(rp, wt):\n"
            "    R.remove(rp, wt)\n"
            "    subprocess.run(['git', 'worktree', 'remove', wt])\n"
        )
        self.assertEqual(len(check_worktree_remove_py("ticket_pilot/other.py", bad_py)), 2)
        self.assertEqual(check_worktree_remove_py("ticket_pilot/cleanup.py", bad_py), [])
        bad_prompt = "\n".join([
            "Run `git worktree remove /tmp/wt` or runner.remove().",
            "Merge it with `gh pr merge 42`.",
            "Push directly via `git push origin main`.",
            "Merge staging with `git -C /repo merge origin/staging`.",
            "Ship it with `tp deploy all`.",
            "Approve with `{{TP}} approve TP-1`.",
            "Clean up via `bin/tp cleanup`.",
        ])
        self.assertEqual(len(check_worktree_remove_prompt("prompts/automation_cleanup.md", bad_prompt)), 7)

        allowed_readonly_prompt = "\n".join([
            "Check conflicts via `git -C <repo> merge-tree --write-tree a b` and `git -C <repo> merge-base a b`.",
            "Read queue with `bin/tp cleanup-queue --json` and save `bin/tp cleanup-verdict`.",
            "Inspect diff with `gh pr diff 42`.",
        ])
        self.assertEqual(check_worktree_remove_prompt("prompts/automation_diff.md", allowed_readonly_prompt), [])

    def test_docker_compose_named_data_volume(self):
        compose = (ROOT / "docker" / "compose.yaml").read_text(encoding="utf-8")
        self.assertEqual(check_compose_data_volume(compose), [])

    def test_docker_compose_negative_self_test(self):
        bind_compose = (
            "services:\n"
            "  tp:\n"
            "    volumes:\n"
            "      - ../data:/opt/tp/data\n"
            "volumes:\n"
            "  tp-data:\n"
        )
        self.assertTrue(check_compose_data_volume(bind_compose))
        missing_top = (
            "services:\n"
            "  tp:\n"
            "    volumes:\n"
            "      - tp-data:/opt/tp/data\n"
            "volumes:\n"
            "  tp-home:\n"
        )
        self.assertTrue(check_compose_data_volume(missing_top))

    def test_dockerfile_hardening_and_negative_self_test(self):
        dockerfile = (ROOT / "docker" / "Dockerfile").read_text(encoding="utf-8")
        self.assertEqual(check_dockerfile_hardening(dockerfile), [])
        self.assertTrue(check_dockerfile_hardening(dockerfile.replace("chmod -R go-w,a+rX /usr/local/rustup /usr/local/cargo", "chmod -R a+rwX /usr/local/rustup")))
        self.assertTrue(check_dockerfile_hardening(dockerfile.replace("static.rust-lang.org/rustup/archive/", "sh.rustup.rs/")))
        self.assertTrue(check_dockerfile_hardening(dockerfile.replace("sha256sum -c -", "true")))
        self.assertTrue(check_dockerfile_hardening(dockerfile.replace('"@anthropic-ai/claude-code@${CLAUDE_CODE_VERSION}"', "@anthropic-ai/claude-code")))
        self.assertTrue(check_dockerfile_hardening(dockerfile.replace('"@openai/codex@${CODEX_VERSION}"', "@openai/codex")))

    def test_test_hygiene_invariants(self):
        without_rowid_tables = discover_without_rowid_tables(TICKET_PILOT_DIR)
        self.assertIn("ticket_history_event_details", without_rowid_tables)

        errors: list[str] = []
        for p in _iter_py_files(TICKET_PILOT_DIR):
            errors.extend(check_without_rowid_queries(_rel(p), p.read_text(encoding="utf-8"), without_rowid_tables))
        for p in sorted(TESTS_DIR.glob("test_*.py")):
            rel = _rel(p)
            src = p.read_text(encoding="utf-8")
            errors.extend(check_fixed_port_bindings(rel, src))
            errors.extend(check_without_rowid_queries(rel, src, without_rowid_tables))
            errors.extend(check_unresolved_tempfile_assertions(rel, src))
            errors.extend(check_long_sleeps(rel, src))
        self.assertEqual(errors, [])

    def test_hygiene_negative_self_tests(self):
        bad_port = "from http.server import ThreadingHTTPServer\ns = ThreadingHTTPServer(('127.0.0.1', 3032), H)\n"
        self.assertEqual(len(check_fixed_port_bindings("tests/test_ex.py", bad_port)), 1)

        bad_rowid = "con.execute('SELECT rowid FROM ticket_history_event_details WHERE event_id=1')\n"
        self.assertEqual(len(check_without_rowid_queries("tests/test_ex.py", bad_rowid, {"ticket_history_event_details"})), 1)

        bad_tmp = (
            "import tempfile, unittest\nfrom pathlib import Path\n"
            "class T(unittest.TestCase):\n"
            "    def test_x(self):\n"
            "        with tempfile.TemporaryDirectory() as d:\n"
            "            p = Path(d) / 'a'\n"
            "            self.assertEqual(got, str(p))\n"
            "            p = p.resolve()\n"
        )
        self.assertEqual(len(check_unresolved_tempfile_assertions("tests/test_ex.py", bad_tmp)), 1)

        bad_sleep = "import time\ndef test_wait():\n    time.sleep(0.5)\n"
        self.assertEqual(len(check_long_sleeps("tests/test_ex.py", bad_sleep)), 1)

    def test_ci_workflow_contracts(self):
        test_yml = (ROOT / ".github" / "workflows" / "test.yml").read_text(encoding="utf-8")
        staging_yml = (ROOT / ".github" / "workflows" / "staging-ci.yml").read_text(encoding="utf-8")
        self.assertEqual(check_ci_workflows(test_yml, staging_yml), [])

    def test_ci_workflow_negative_self_tests(self):
        test_yml = (ROOT / ".github" / "workflows" / "test.yml").read_text(encoding="utf-8")
        staging_yml = (ROOT / ".github" / "workflows" / "staging-ci.yml").read_text(encoding="utf-8")

        self.assertTrue(check_ci_workflows(test_yml.replace("test PR #{0} at {1}", "other #{0}"), staging_yml))
        self.assertTrue(check_ci_workflows(test_yml.replace("github.run_id", "github.ref"), staging_yml))
        self.assertTrue(check_ci_workflows(test_yml.replace('"mode"', '"extra"'), staging_yml))
        self.assertTrue(check_ci_workflows(test_yml, staging_yml.replace(
            "needs: [changes, oss-check, staging-ubuntu, staging-macos, staging-docker, staging-mode, staging-desktop-ubuntu, staging-desktop-macos, staging-desktop-windows]",
            "needs: [changes, oss-check, staging-ubuntu, staging-macos]",
        )))
        self.assertTrue(check_ci_workflows(test_yml, staging_yml.replace("scripts/oss-check.sh", "true")))
        self.assertTrue(check_ci_workflows(test_yml, staging_yml.replace("ticket_pilot/mode\\.py", "ticket_pilot/other\\.py")))
        self.assertTrue(check_ci_workflows(test_yml, staging_yml.replace("^desktop/", "^other/")))
        self.assertTrue(check_ci_workflows(test_yml, staging_yml.replace("cargo test --workspace", "cargo test -p tp-core", 1)))
        self.assertTrue(check_ci_workflows(test_yml, staging_yml.replace("cargo test --workspace", "cargo test -p tp-core")))

    def test_desktop_shell_navigation_invariants(self):
        tp_desktop_src = ROOT / "desktop" / "crates" / "tp-desktop" / "src"
        src_files = {
            f"desktop/crates/tp-desktop/src/{p.name}": p.read_text(encoding="utf-8")
            for p in sorted(tp_desktop_src.glob("*.rs"))
        }
        self.assertEqual(check_desktop_shell_navigation_invariants(src_files), [])

        valid_shell_prefix = """
        pub enum DirectNavRoute { Inbox, GlobalChat, Board, Tickets, Milestones, Release }
        impl DesktopShell {
            pub(crate) fn set_route(&mut self, route: DirectNavRoute, cx: &mut Context<Self>) {
                self.apply_route(route.into(), true, cx);
            }
            fn apply_route(&mut self, route: NavRoute, record_history: bool, cx: &mut Context<Self>) {
                let entry_load = plan_route_entry(&route);
                self.run_route_entry_load(entry_load, cx);
            }
            fn run_route_entry_load(&mut self, entry_load: RouteEntryLoad, cx: &mut Context<Self>) {
                self.ensure_global_chat_loaded();
                self.ensure_chat_loaded();
                self.prepare_project_settings();
                self.select_blocked_ticket();
                self.load_automations_entry_data();
                self.refresh_gardener_all();
                self.load_monitoring_section();
                self.fetch_office_automations();
                self.fetch_help_guide_data();
                self.select_global_settings_section();
                self.load_start_data();
                self.load_server_update();
            }
            fn load_monitoring_section(&mut self, sec: MonitoringSection) {
                match sec {
                    MonitoringSection::ModelEval => { self.sync_model_eval_poll(); }
                }
            }
            fn handle_async_event(&mut self) {
                match ev {
                    ShellAsyncEvent::ModelEvalRunsLoaded { .. } => {
                        let _ = self.model_eval_state.needs_active_run_detail_refresh(id);
                    }
                }
            }
        }
        fn plan_route_entry(route: &NavRoute) -> RouteEntryLoad {
            match route {
                NavRoute::GlobalChat { .. } => RouteEntryLoad::GlobalChat,
                NavRoute::Project { tab: ProjectTab::Chat, .. } => RouteEntryLoad::ProjectChat,
                NavRoute::Project { tab: ProjectTab::Settings, .. } => RouteEntryLoad::ProjectSettings,
                NavRoute::Blocked { .. } => RouteEntryLoad::BlockedTicket,
                NavRoute::Automations => RouteEntryLoad::Automations,
                NavRoute::Gardener => RouteEntryLoad::Gardener,
                NavRoute::Monitoring(sec) => RouteEntryLoad::Monitoring(*sec),
                NavRoute::Office => RouteEntryLoad::Office,
                NavRoute::Help => RouteEntryLoad::Help,
                NavRoute::Settings => RouteEntryLoad::Settings,
                NavRoute::Start => RouteEntryLoad::Start,
                NavRoute::Update => RouteEntryLoad::Update,
            }
        }
        fn active_route_reload_plan(route: &NavRoute) -> ActiveRouteReload {
            match plan_route_entry(route) { _ => ActiveRouteReload::None }
        }
        """

        bad_direct_route = {
            "desktop/crates/tp-desktop/src/shell.rs": valid_shell_prefix
            + """
            impl DesktopShell {
                fn open_inbox_item(&mut self) {
                    self.route = NavRoute::Milestones { milestone_gid: None };
                    mark_inbox_target_read();
                }
                fn select_profile(&mut self) { self.activate_profile_session(); }
                fn finish_save_modal_profile(&mut self) { self.activate_profile_session(); }
                fn delete_modal_profile(&mut self) { self.activate_profile_session(); }
            }
            """
        }
        self.assertTrue(
            any("self.route =" in e for e in check_desktop_shell_navigation_invariants(bad_direct_route))
        )

        bad_early_return = {
            "desktop/crates/tp-desktop/src/shell.rs": valid_shell_prefix
            + """
            impl DesktopShell {
                fn open_inbox_item(&mut self) {
                    if is_settings { self.open_settings(cx); return; }
                    mark_inbox_target_read();
                }
                fn select_profile(&mut self) { self.activate_profile_session(); }
                fn finish_save_modal_profile(&mut self) { self.activate_profile_session(); }
                fn delete_modal_profile(&mut self) { self.activate_profile_session(); }
            }
            """
        }
        self.assertTrue(
            any("early `return`" in e for e in check_desktop_shell_navigation_invariants(bad_early_return))
        )

        bad_profile_switch = {
            "desktop/crates/tp-desktop/src/shell.rs": valid_shell_prefix
            + """
            impl DesktopShell {
                fn open_inbox_item(&mut self) { mark_inbox_target_read(); }
                fn select_profile(&mut self) { self.activate_profile_session(); }
                fn finish_save_modal_profile(&mut self) { self.switch_active_session_to(); }
                fn delete_modal_profile(&mut self) {
                    self.chat_state.drafts.remove_profile(&id);
                    self.activate_profile_session();
                }
            }
            """
        }
        errs = check_desktop_shell_navigation_invariants(bad_profile_switch)
        self.assertTrue(any("finish_save_modal_profile" in e for e in errs))
        self.assertTrue(any("remove_profile()" in e for e in errs))

        bad_loader_bypass = {
            "desktop/crates/tp-desktop/src/app_menu.rs": (
                "fn wire(this: &mut DesktopShell, cx: &mut Context<DesktopShell>) {\n"
                "    this.set_route(NavRoute::Office, cx);\n"
                "    this.apply_route(NavRoute::Settings, true, cx);\n"
                "    this.route = NavRoute::Office;\n"
                "}\n"
            ),
            "desktop/crates/tp-desktop/src/shell.rs": """
            pub enum DirectNavRoute { Inbox, Office }
            impl DesktopShell {
                pub(crate) fn set_route(&mut self, route: NavRoute, cx: &mut Context<Self>) {
                    self.apply_route(route, true, cx);
                }
                pub(crate) fn apply_route(&mut self, route: NavRoute, record_history: bool, cx: &mut Context<Self>) {
                    self.route = route;
                }
                fn open_office(&mut self, cx: &mut Context<Self>) {
                    self.apply_route(NavRoute::Office, true, cx);
                }
                fn sneaky_generic_caller<T>(&mut self, cx: &mut Context<Self>) {
                    self.apply_route(NavRoute::Settings, true, cx);
                }
                fn handle_async_event(&mut self) {
                    match ev {
                        TrayAction::Navigate(target) => {
                            let route = match target {
                                TrayRouteTarget::Office => NavRoute::Office,
                                TrayRouteTarget::Settings => NavRoute::Settings,
                            };
                            self.set_route(route, cx);
                        }
                        ShellAsyncEvent::ModelEvalRunsLoaded { .. } => {
                            let need_detail = self.model_eval_state.active_run_detail.as_ref().is_none_or(|d| d.run.id != id);
                        }
                    }
                }
                fn open_inbox_item(&mut self) { mark_inbox_target_read(); }
                fn select_profile(&mut self) { self.activate_profile_session(); }
                fn finish_save_modal_profile(&mut self) { self.activate_profile_session(); }
                fn delete_modal_profile(&mut self) { self.activate_profile_session(); }
            }
            """,
        }
        bypass_errs = check_desktop_shell_navigation_invariants(bad_loader_bypass)
        self.assertTrue(any("set_route(NavRoute::Office" in e for e in bypass_errs))
        self.assertTrue(any("direct `.apply_route(...)` outside shell.rs" in e for e in bypass_errs))
        self.assertTrue(any("direct `.route = NavRoute::Office`" in e for e in bypass_errs))
        self.assertTrue(any("called from `sneaky_generic_caller` outside canonical" in e for e in bypass_errs))
        self.assertTrue(any("DirectNavRoute` instead of raw `NavRoute`" in e for e in bypass_errs))
        self.assertTrue(any("DirectNavRoute: loader/sub-view route `Office`" in e for e in bypass_errs))
        self.assertTrue(any("apply_route: must remain private" in e for e in bypass_errs))
        self.assertTrue(any("TrayAction::Navigate" in e for e in bypass_errs))
        self.assertTrue(any("plan_route_entry" in e for e in bypass_errs))
        self.assertTrue(any("ModelEvalRunsLoaded" in e for e in bypass_errs))

    def test_desktop_request_seq_and_web_fetch_slot_invariants(self):
        tp_desktop_src = ROOT / "desktop" / "crates" / "tp-desktop" / "src"
        src_files = {
            f"desktop/crates/tp-desktop/src/{p.name}": p.read_text(encoding="utf-8")
            for p in sorted(tp_desktop_src.glob("*.rs"))
        }
        self.assertEqual(check_desktop_request_seq_invariants(src_files), [])

        bad_desktop = {
            "desktop/crates/tp-desktop/src/example.rs": (
                "pub struct BadState { pub probe_seq: u64, pub poll_seq: Option<u64>, in_flight_seq: HashMap<String, u64> }\n"
                "impl BadState { fn bump(&mut self) { self.probe_seq = self.probe_seq.wrapping_add(1); } }\n"
            ),
            "desktop/crates/tp-desktop/src/slot.rs": "pub struct BadSlot { pub seq: u64 }\n",
        }
        desktop_errs = check_desktop_request_seq_invariants(bad_desktop)
        self.assertTrue(any("probe_seq: u64" in e for e in desktop_errs))
        self.assertTrue(any("poll_seq: Option<u64>" in e for e in desktop_errs))
        self.assertTrue(any("in_flight_seq: HashMap<String, u64>" in e for e in desktop_errs))
        self.assertTrue(any("wrapping_add" in e for e in desktop_errs))
        self.assertTrue(any("seq: u64" in e for e in desktop_errs))

        multi_inbox_ts = (ROOT / "web" / "src" / "app" / "multiInbox.ts").read_text(encoding="utf-8")
        self.assertEqual(check_web_multi_inbox_fetch_slot_invariant(multi_inbox_ts), [])

        bad_multi_inbox = "interface ProfileWorker { inFlight: AbortController | null; fetchSeq: number; }\nconst x = worker.inFlight;\n"
        web_errs = check_web_multi_inbox_fetch_slot_invariant(bad_multi_inbox)
        self.assertTrue(any("createInFlightFetchSlot" in e for e in web_errs))
        self.assertTrue(any("fetchSeq" in e for e in web_errs))
        self.assertTrue(any("worker.inFlight" in e for e in web_errs))

    def test_web_board_actions_invariant(self):
        web_src_dir = ROOT / "web" / "src"
        web_src_files = {
            _rel(p): p.read_text(encoding="utf-8")
            for p in sorted(web_src_dir.rglob("*"))
            if p.is_file() and p.suffix in (".ts", ".tsx")
        }
        self.assertEqual(check_web_board_actions_invariant(web_src_files), [])

        # Negative self-tests: optional callback in BoardActions, duplicate declaration, manual TicketCard props (PR #687/#688 pattern).
        bad_optional = dict(web_src_files)
        bad_optional["web/src/components/TicketCard.tsx"] = bad_optional["web/src/components/TicketCard.tsx"].replace(
            "onPause: (gid: string) => void;",
            "onPause?: (gid: string) => void;",
        )
        opt_errs = check_web_board_actions_invariant(bad_optional)
        self.assertTrue(any("BoardActions.onPause must be required" in e for e in opt_errs), opt_errs)

        bad_milestones = dict(web_src_files)
        bad_milestones["web/src/views/Milestones.tsx"] = (
            'import { TicketCard } from "../components/TicketCard";\n'
            "interface Props {\n"
            "  onAssign: (gid: string, repo: string) => void;\n"
            "  onSkip: (gid: string, skip: boolean) => void;\n"
            "}\n"
            "function Detail(p: Props) {\n"
            "  return <TicketCard t={t} s={s} I={I} projects={null} onAssign={p.onAssign} onSkip={p.onSkip} />;\n"
            "}\n"
        )
        ms_errs = check_web_board_actions_invariant(bad_milestones)
        self.assertTrue(any("duplicate BoardActions callback prop `onAssign`" in e for e in ms_errs), ms_errs)
        self.assertTrue(any("<TicketCard> must pass `actions={...}`" in e for e in ms_errs), ms_errs)
        self.assertTrue(any("<TicketCard> must not pass individual callback prop `onAssign=...`" in e for e in ms_errs), ms_errs)

        bad_dup_decl = dict(web_src_files)
        bad_dup_decl["web/src/views/Board.tsx"] += "\nexport interface BoardActions { onPause: (gid: string) => void; }\n"
        dup_errs = check_web_board_actions_invariant(bad_dup_decl)
        self.assertTrue(any("declared exclusively in web/src/components/TicketCard.tsx" in e for e in dup_errs), dup_errs)

        bad_inline_props = dict(web_src_files)
        bad_inline_props["web/src/views/Projects.tsx"] = (
            'import type { BoardActions } from "./Board";\n'
            "type Props = { s: State; onPause?: (gid: string) => void; actions: BoardActions };\n"
        )
        inline_errs = check_web_board_actions_invariant(bad_inline_props)
        self.assertTrue(any("web/src/views/Projects.tsx:2: duplicate BoardActions callback prop `onPause`" in e for e in inline_errs), inline_errs)

    def test_desktop_input_sync_invariants(self):
        tp_desktop_src = ROOT / "desktop" / "crates" / "tp-desktop" / "src"
        src_files = {
            f"desktop/crates/tp-desktop/src/{p.name}": p.read_text(encoding="utf-8")
            for p in sorted(tp_desktop_src.glob("*.rs"))
        }
        self.assertEqual(check_desktop_input_sync_invariants(src_files), [])

        bad_files = {
            "desktop/crates/tp-desktop/src/chat_view.rs": (
                "pub struct MemoryModalState { pub pending_input_sync: bool, pub syncing_input: bool }\n"
                "pub struct ChatViewState { pub pending_clear_search_input: bool }\n"
            ),
            "desktop/crates/tp-desktop/src/shell.rs": """
                struct DesktopShell {
                    url_input: Entity<InputState>,
                    name_input: Entity<InputState>,
                    tickets_search_input: Entity<InputState>,
                    dev_port_input: Entity<InputState>,
                    chat_composer_input: Entity<TextareaState>,
                    routine_inputs: RoutineInputs,
                }
                impl DesktopShell {
                    fn switch_active_session_to(&mut self) {
                        self.tickets_search_input.update(cx, |i, cx| i.set_value("", window, cx));
                    }
                    fn sync_pending_inputs(&mut self) {
                        self.sync_pending_chat_composer(window, cx);
                    }
                    fn handle_async_event(&mut self, ev: ShellAsyncEvent) {
                        match ev {
                            ShellAsyncEvent::RoutineBuilderCreateDone { result } => {
                                self.automations_state.pending_hydrate_draft = Some(draft);
                            }
                        }
                    }
                    fn submit_chat_composer(&mut self) {
                        self.chat_composer_input.update(cx, |i, cx| i.set_value("", window, cx));
                        let send_key = 1;
                        let _ = send_key;
                        self.chat_composer_input.update(cx, |i, cx| i.set_value("", window, cx));
                    }
                    fn save_chat_memory(&mut self) {
                        client.save_project_memory(&pid, &content);
                    }
                }
            """,
            "desktop/crates/tp-desktop/src/onboard_modal.rs": """
                impl DesktopShell {
                    fn onboard_create_repo(&mut self) {
                        m.repo_picker_mode = RepoPickerMode::Existing;
                    }
                }
            """,
            "desktop/crates/tp-desktop/src/project_settings_view.rs": """
                impl ProjectSettingsInputs {
                    pub fn sync_from_repo(&self, r: &RepoConf) {
                        let g = r.garden.clone().unwrap_or_else(RepoGardenConf::default);
                        let _ = g;
                    }
                }
                fn render_repo_agent_section() {
                    entry.tool = Some(tool_val.clone());
                    entry.model = None;
                }
                fn reset_src() {
                    this.project_settings_state.project_draft.notion = None;
                }
            """,
        }
        errs = check_desktop_input_sync_invariants(bad_files)
        self.assertTrue(any("pending_input_sync: bool" in e for e in errs), errs)
        self.assertTrue(any("syncing_input: bool" in e for e in errs), errs)
        self.assertTrue(any("pending_clear_search_input: bool" in e for e in errs), errs)
        self.assertTrue(any("dev_port_input" in e for e in errs), errs)
        self.assertTrue(any("chat_composer_input" in e for e in errs), errs)
        self.assertTrue(any("routine_inputs" in e for e in errs), errs)
        self.assertTrue(any("sync_pending_onboard_repo_inputs(" in e for e in errs), errs)
        self.assertTrue(any("RoutineBuilderCreateDone" in e and "pending_hydrate_draft" in e for e in errs), errs)
        self.assertTrue(any("plan_main_composer_btw()" in e for e in errs), errs)
        self.assertTrue(any("before send completes" in e for e in errs), errs)
        self.assertTrue(any("memory_modal.can_save()" in e for e in errs), errs)
        self.assertTrue(any("onboard_create_repo" in e for e in errs), errs)
        self.assertTrue(any("garden_input_values()" in e for e in errs), errs)
        self.assertTrue(any("apply_repo_agent_tool_change" in e for e in errs), errs)
        self.assertTrue(any("project_draft.notion =" in e for e in errs), errs)

        # Ensure non-braced RejectBusy arm does not swallow the next arm, and premature clear
        # in the new-draft `else` branch is still caught even when the `if` branch uses complete_send.
        edge_files = {
            "desktop/crates/tp-desktop/src/shell.rs": """
                struct DesktopShell {
                    chat_composer_input: Entity<TextareaState>,
                }
                impl DesktopShell {
                    fn switch_active_session_to(&mut self) {
                        finalize_chat_drafts_for_session_switch();
                        self.sync_pending_chat_composer(window, cx);
                    }
                    fn render(&mut self) {
                        self.sync_pending_inputs(window, cx);
                    }
                    fn sync_pending_inputs(&mut self) {
                        self.automations_state.pending_hydrate_draft.take();
                        self.monitoring_state.mark_input_sync.take_pending();
                        self.chat_state.search_input_sync.take_pending();
                        self.sync_pending_settings_inputs(window, cx);
                        self.sync_pending_onboard_repo_inputs(window, cx);
                        self.sync_pending_chat_composer(window, cx);
                        self.sync_pending_chat_memory_input(window, cx);
                    }
                    fn submit_chat_composer(&mut self) {
                        let _ = self.chat_composer_input.read(cx);
                        other.update(cx, |s, cx| s.set_value("", window, cx));
                        match self.chat_state.plan_main_composer_btw(&q) {
                            MainComposerBtwAction::RejectBusy => cx.notify(),
                            MainComposerBtwAction::OpenOnly => {
                                self.chat_composer_input.update(cx, |i, cx| i.set_value("", window, cx));
                            }
                        }
                        if let Some(cid) = target_cid {
                            let ok = shell.chat_state.drafts.complete_send(&k, None, true);
                            if ok {
                                shell.chat_composer_input.update(cx, |i, cx| i.set_value("", window, cx));
                            }
                        } else {
                            self.chat_composer_input.update(cx, |i, cx| i.set_value("", window, cx));
                        }
                    }
                }
            """,
            "desktop/crates/tp-desktop/src/settings_actions.rs": (
                "fn bad() { this.project_settings_state.project_draft.notion = None; }\n"
            ),
        }
        edge_errs = check_desktop_input_sync_invariants(edge_files)
        self.assertFalse(any("RejectBusy" in e for e in edge_errs), edge_errs)
        self.assertFalse(any("before checking /btw" in e for e in edge_errs), edge_errs)
        self.assertTrue(any("before send completes" in e for e in edge_errs), edge_errs)
        self.assertTrue(any("settings_actions.rs" in e and "project_draft.notion =" in e for e in edge_errs), edge_errs)

    def test_desktop_horizontal_scroll_and_layout_invariants(self):
        tp_desktop_src = ROOT / "desktop" / "crates" / "tp-desktop" / "src"
        desktop_files = {
            f"desktop/crates/tp-desktop/src/{p.name}": p.read_text(encoding="utf-8")
            for p in sorted(tp_desktop_src.glob("*.rs"))
        }
        self.assertEqual(check_desktop_horizontal_scroll_and_layout_invariants(desktop_files), [])

        bad_files = {
            "desktop/crates/tp-desktop/src/release_view.rs": (
                "fn render() { div().overflow_x_scrollbar().child(table_inner); }\n"
            ),
            "desktop/crates/tp-desktop/src/milestones_view.rs": (
                "fn render() { h_flex().overflow_x_scroll().child(col); }\n"
            ),
            "desktop/crates/tp-desktop/src/ui.rs": (
                "pub struct HorizontalScrollRow {}\n"
                "// missing restrict_scroll_to_axis and helpers\n"
            ),
            "desktop/crates/tp-desktop/src/model_eval_view.rs": (
                "fn render_scatter_card() { v_flex().min_w(px(360.0)); }\n"
            ),
        }
        errs = check_desktop_horizontal_scroll_and_layout_invariants(bad_files)
        self.assertTrue(any("release_view.rs" in e and ".overflow_x_scrollbar()" in e for e in errs), errs)
        self.assertTrue(any("milestones_view.rs" in e and ".overflow_x_scroll()" in e for e in errs), errs)
        self.assertTrue(any("ui.rs" in e and "restrict_scroll_to_axis" in e for e in errs), errs)
        self.assertTrue(any("ui.rs" in e and "table_min_width" in e for e in errs), errs)
        self.assertTrue(any("model_eval_view.rs" in e and "card_min_width_px" in e for e in errs), errs)
        self.assertTrue(any("model_eval_view.rs" in e and "table_min_width" in e for e in errs), errs)

        # Comments mentioning .overflow_x_scrollbar() must not trigger false positives.
        comment_only = {
            "desktop/crates/tp-desktop/src/release_view.rs": (
                "// Do not use .overflow_x_scrollbar() here.\n"
                "/* Also avoid .overflow_x_scroll() directly. */\n"
                "fn render() { HorizontalScrollRow::new(\"ok\"); }\n"
            ),
        }
        self.assertEqual(check_desktop_horizontal_scroll_and_layout_invariants(comment_only), [])

    def test_desktop_render_cache_key_invariants(self):
        tp_desktop_src = ROOT / "desktop" / "crates" / "tp-desktop" / "src"
        desktop_files = {
            f"desktop/crates/tp-desktop/src/{p.name}": p.read_text(encoding="utf-8")
            for p in sorted(tp_desktop_src.glob("*.rs"))
        }
        self.assertEqual(check_desktop_render_cache_key_invariants(desktop_files), [])

        bad_files = {
            "desktop/crates/tp-desktop/src/theme.rs": (
                "#[derive(Debug, Clone, Copy, PartialEq)]\n"
                "pub struct TpPaletteFingerprint { is_dark: bool }\n"
            ),
            "desktop/crates/tp-desktop/src/office_view.rs": (
                "struct OfficeCanvasCacheKey {\n"
                "    is_dark: bool,\n"
                "    repo_filter: String,\n"
                "}\n"
                "struct OfficeCanvasCache { image: Arc<RenderImage> }\n"
                "fn f() { let _k = OfficeCanvasCacheKey { is_dark: palette.is_dark, repo_filter: String::new() }; }\n"
            ),
            "desktop/crates/tp-desktop/src/custom_canvas.rs": (
                "struct SpriteCache { is_dark: bool, image: Arc<RenderImage> }\n"
                "struct PlainCacheKey { dark_mode: bool }\n"
            ),
        }
        errs = check_desktop_render_cache_key_invariants(bad_files)
        self.assertTrue(any("derive `Eq`" in e for e in errs), errs)
        self.assertTrue(any("derive `Hash`" in e for e in errs), errs)
        self.assertTrue(any("pub fn fingerprint" in e for e in errs), errs)
        self.assertTrue(any("OfficeCanvasCacheKey" in e and "polarity-only bool" in e for e in errs), errs)
        self.assertTrue(any("OfficeCanvasCacheKey" in e and "must include a `TpPaletteFingerprint` field" in e for e in errs), errs)
        literal_errs = [e for e in errs if "literal assigns polarity bool field" in e]
        self.assertEqual(len(literal_errs), 1, literal_errs)
        self.assertIn("office_view.rs:6:", literal_errs[0])
        self.assertTrue(any("SpriteCache" in e and "RenderImage" in e for e in errs), errs)
        self.assertTrue(any("PlainCacheKey" in e and "polarity-only bool" in e for e in errs), errs)

        comment_only = {
            "desktop/crates/tp-desktop/src/office_view.rs": (
                "// Previously used is_dark: bool inside OfficeCanvasCacheKey.\n"
                "struct OfficeCanvasCacheKey {\n"
                "    palette: TpPaletteFingerprint,\n"
                "}\n"
                "struct OfficeCanvasCache { key: OfficeCanvasCacheKey, image: Arc<RenderImage> }\n"
                "impl OfficeCanvasCacheKey {\n"
                "    fn from_parts(is_dark: bool, p: &TpPalette) -> Self {\n"
                "        let _ = is_dark;\n"
                "        Self { palette: p.fingerprint() }\n"
                "    }\n"
                "}\n"
                "fn f(p: &TpPalette) { let _k = OfficeCanvasCacheKey { palette: p.fingerprint() }; }\n"
            ),
        }
        self.assertEqual(check_desktop_render_cache_key_invariants(comment_only), [])

    def test_desktop_api_and_enum_invariants(self):
        tp_desktop_src = ROOT / "desktop" / "crates" / "tp-desktop" / "src"
        desktop_files = {
            f"desktop/crates/tp-desktop/src/{p.name}": p.read_text(encoding="utf-8")
            for p in sorted(tp_desktop_src.glob("*.rs"))
        }
        self.assertEqual(check_desktop_api_and_enum_invariants(desktop_files), [])

        bad_files = {
            "desktop/crates/tp-desktop/src/monitoring_view.rs": (
                "pub struct MonitoringViewState { pub review_verdict_filter: String }\n"
                'let filter_chips = [("request_changes", "수정 필요"), ("block", "막힘")];\n'
            ),
            "desktop/crates/tp-desktop/src/start_update_view.rs": (
                "let asana_ok = st.asana.as_ref().map(|a| a.workspace.is_some());\n"
            ),
        }
        errs = check_desktop_api_and_enum_invariants(bad_files)
        self.assertTrue(any('"request_changes"' in e for e in errs), errs)
        self.assertTrue(any('"block"' in e for e in errs), errs)
        self.assertTrue(any("Option<ReviewVerdict>" in e for e in errs), errs)
        self.assertTrue(any("workspace.is_some()" in e for e in errs), errs)

        # Ensure char/byte-char/raw-string literals do not desync comment stripping
        char_and_raw_files = {
            "desktop/crates/tp-desktop/src/monitoring_view.rs": (
                "let q1 = '\"';\n"
                "// \"request_changes\" in comment after char literal must stay stripped\n"
                "let q2 = b'\"';\n"
                'let raw = r#"not a comment // still raw"#;\n'
                'let raw_bytes = br#"// also raw"#;\n'
                "/* outer /* inner */ \"request_changes\" still commented */\n"
                "pub struct MonitoringViewState { pub review_verdict_filter: Option<ReviewVerdict> }\n"
                "let _ = (q1, q2, raw, raw_bytes);\n"
            ),
            "desktop/crates/tp-desktop/src/start_update_view.rs": (
                "let q = '\"';\n"
                "// a.workspace.is_some() in comment must stay stripped\n"
                "let _ = q;\n"
            ),
        }
        self.assertEqual(check_desktop_api_and_enum_invariants(char_and_raw_files), [])

    def test_guide_sync_with_stages_cli_and_navigation(self):
        guide_text = (ROOT / "docs" / "guide.md").read_text(encoding="utf-8")
        pipeline_src = (TICKET_PILOT_DIR / "pipeline.py").read_text(encoding="utf-8")
        lib_ts = (ROOT / "web" / "src" / "lib.ts").read_text(encoding="utf-8")
        cli_src = (TICKET_PILOT_DIR / "cli.py").read_text(encoding="utf-8")
        nav_ts = (ROOT / "web" / "src" / "app" / "navigation.ts").read_text(encoding="utf-8")
        extra_cli = {
            "cli_config": (TICKET_PILOT_DIR / "cli_config.py").read_text(encoding="utf-8"),
            "cli_eval": (TICKET_PILOT_DIR / "cli_eval.py").read_text(encoding="utf-8"),
            "cli_gardener": (TICKET_PILOT_DIR / "cli_gardener.py").read_text(encoding="utf-8"),
            "cli_jobs": (TICKET_PILOT_DIR / "cli_jobs.py").read_text(encoding="utf-8"),
            "cli_ops": (TICKET_PILOT_DIR / "cli_ops.py").read_text(encoding="utf-8"),
            "cli_pipeline": (TICKET_PILOT_DIR / "cli_pipeline.py").read_text(encoding="utf-8"),
            "notion_write": (TICKET_PILOT_DIR / "notion_write.py").read_text(encoding="utf-8"),
            "ticket_write": (TICKET_PILOT_DIR / "ticket_write.py").read_text(encoding="utf-8"),
        }

        stage_order = extract_stage_order(pipeline_src)
        web_stages = extract_web_stages(lib_ts)
        self.assertEqual(check_stage_guide_sync(stage_order, web_stages, guide_text), [])

        cli_commands = extract_cli_subcommands(cli_src, extra_cli)
        self.assertEqual(check_cli_guide_sync(cli_commands, guide_text), [])

        nav_routes = extract_nav_routes(nav_ts, lib_ts)
        self.assertEqual(check_nav_guide_sync(nav_routes, guide_text), [])

        shell_rs = (ROOT / "desktop" / "crates" / "tp-desktop" / "src" / "shell.rs").read_text(encoding="utf-8")
        desktop_routes = extract_desktop_nav_routes(shell_rs)
        self.assertEqual(check_desktop_nav_guide_sync(desktop_routes, guide_text), [])

        chat_src = (TICKET_PILOT_DIR / "chat.py").read_text(encoding="utf-8")
        config_io_src = (TICKET_PILOT_DIR / "storage" / "config_io.py").read_text(encoding="utf-8")
        chat_consts, config_chat_defaults = extract_chat_compact_defaults(chat_src, config_io_src)
        self.assertEqual(check_chat_defaults_guide_sync(chat_consts, config_chat_defaults, guide_text), [])

    def test_guide_sync_negative_self_tests(self):
        guide_text = (ROOT / "docs" / "guide.md").read_text(encoding="utf-8")
        pipeline_src = (TICKET_PILOT_DIR / "pipeline.py").read_text(encoding="utf-8")
        lib_ts = (ROOT / "web" / "src" / "lib.ts").read_text(encoding="utf-8")
        cli_src = (TICKET_PILOT_DIR / "cli.py").read_text(encoding="utf-8")
        nav_ts = (ROOT / "web" / "src" / "app" / "navigation.ts").read_text(encoding="utf-8")
        shell_rs = (ROOT / "desktop" / "crates" / "tp-desktop" / "src" / "shell.rs").read_text(encoding="utf-8")
        chat_src = (TICKET_PILOT_DIR / "chat.py").read_text(encoding="utf-8")
        config_io_src = (TICKET_PILOT_DIR / "storage" / "config_io.py").read_text(encoding="utf-8")
        extra_cli = {
            "cli_config": (TICKET_PILOT_DIR / "cli_config.py").read_text(encoding="utf-8"),
            "cli_eval": (TICKET_PILOT_DIR / "cli_eval.py").read_text(encoding="utf-8"),
            "cli_gardener": (TICKET_PILOT_DIR / "cli_gardener.py").read_text(encoding="utf-8"),
            "cli_jobs": (TICKET_PILOT_DIR / "cli_jobs.py").read_text(encoding="utf-8"),
            "cli_ops": (TICKET_PILOT_DIR / "cli_ops.py").read_text(encoding="utf-8"),
            "cli_pipeline": (TICKET_PILOT_DIR / "cli_pipeline.py").read_text(encoding="utf-8"),
            "notion_write": (TICKET_PILOT_DIR / "notion_write.py").read_text(encoding="utf-8"),
            "ticket_write": (TICKET_PILOT_DIR / "ticket_write.py").read_text(encoding="utf-8"),
        }

        stage_order = extract_stage_order(pipeline_src) + ["phantom_stage"]
        web_stages = extract_web_stages(lib_ts)
        self.assertTrue(check_stage_guide_sync(stage_order, web_stages, guide_text))
        self.assertTrue(check_stage_guide_sync(stage_order, {**web_stages, "phantom_stage": "존재하지않는단계라벨"}, guide_text))

        cli_commands = extract_cli_subcommands(cli_src, extra_cli) | {"undocumented-cmd"}
        self.assertTrue(check_cli_guide_sync(cli_commands, guide_text))
        self.assertTrue(check_cli_guide_sync(extract_cli_subcommands(cli_src, extra_cli), guide_text, CLI_GUIDE_INTERNAL_SUBCOMMANDS | {"stale-cmd"}))

        nav_routes = extract_nav_routes(nav_ts, lib_ts)
        self.assertTrue(check_nav_guide_sync([*nav_routes, ("secret_tab", "미문서화화면")], guide_text))
        bad_palette = nav_ts.replace("metrics/chat-compactions", "metrics/undocumented-view").replace("채팅 압축", "미문서화팔레트")
        self.assertTrue(check_nav_guide_sync(extract_nav_routes(bad_palette, lib_ts), guide_text))

        desktop_routes = extract_desktop_nav_routes(shell_rs)
        self.assertTrue(
            check_desktop_nav_guide_sync([*desktop_routes, ("FutureView", "미문서화네이티브화면", "#future")], guide_text)
        )
        stale_web_only_guide = guide_text.replace(
            "- **웹 대시보드 전용 기능**:",
            "- **웹 대시보드 전용 기능**:\n  - **보조 화면**: 작업실, 모니터링/지표, 도움말은 웹에서 열려요.",
            1,
        )
        stale_desktop_errs = check_desktop_nav_guide_sync(desktop_routes, stale_web_only_guide)
        self.assertTrue(any("Office" in e for e in stale_desktop_errs))
        self.assertTrue(any("Monitoring::Hub" in e for e in stale_desktop_errs))
        self.assertTrue(any("Help" in e for e in stale_desktop_errs))

        chat_consts, config_chat_defaults = extract_chat_compact_defaults(chat_src, config_io_src)
        self.assertTrue(
            check_chat_defaults_guide_sync(
                {**chat_consts, "compact_min_tokens": 100_000},
                config_chat_defaults,
                guide_text,
            )
        )
        self.assertTrue(
            check_chat_defaults_guide_sync(
                {**chat_consts, "compact_min_tokens": 100_000},
                {**config_chat_defaults, "compact_min_tokens": 100_000},
                guide_text,
            )
        )
        stale_chat_guide = guide_text.replace("60,000토큰", "10만 토큰", 1)
        self.assertTrue(check_chat_defaults_guide_sync(chat_consts, config_chat_defaults, stale_chat_guide))
        missing_key_guide = guide_text.replace("chat.compact_idle_min", "chat.removed_key")
        self.assertTrue(check_chat_defaults_guide_sync(chat_consts, config_chat_defaults, missing_key_guide))

    def test_pyright_config_and_new_file_strictness(self):
        pyproject = tomllib.loads((ROOT / "pyproject.toml").read_text(encoding="utf-8"))
        py_files = [_rel(p) for p in _iter_py_files(TICKET_PILOT_DIR, SCRIPTS_DIR)]
        self.assertEqual(check_pyright_config(pyproject, py_files, PYRIGHT_LEGACY_NON_STRICT), [])

    def test_pyright_config_negative_self_tests(self):
        pyproject = tomllib.loads((ROOT / "pyproject.toml").read_text(encoding="utf-8"))
        py_files = [_rel(p) for p in _iter_py_files(TICKET_PILOT_DIR, SCRIPTS_DIR)]

        bad_deps = {**pyproject, "project": {**pyproject["project"], "dependencies": ["requests"]}}
        self.assertTrue(check_pyright_config(bad_deps, py_files, PYRIGHT_LEGACY_NON_STRICT))

        bad_pin = {**pyproject, "dependency-groups": {"dev": ["ruff>=0.17.0", "pyright==1.1.414"]}}
        self.assertTrue(check_pyright_config(bad_pin, py_files, PYRIGHT_LEGACY_NON_STRICT))

        new_file = [*py_files, "ticket_pilot/new_module.py"]
        self.assertTrue(check_pyright_config(pyproject, new_file, PYRIGHT_LEGACY_NON_STRICT))

        bad_ignore = {
            **pyproject,
            "tool": {
                **pyproject["tool"],
                "pyright": {
                    **pyproject["tool"]["pyright"],
                    "ignore": [*pyproject["tool"]["pyright"]["ignore"], "ticket_pilot/new_module.py"],
                },
            },
        }
        self.assertTrue(check_pyright_config(bad_ignore, new_file, PYRIGHT_LEGACY_NON_STRICT))

        overlap = {
            **pyproject,
            "tool": {
                **pyproject["tool"],
                "pyright": {
                    **pyproject["tool"]["pyright"],
                    "ignore": [*pyproject["tool"]["pyright"]["ignore"], pyproject["tool"]["pyright"]["strict"][0]],
                },
            },
        }
        self.assertTrue(check_pyright_config(overlap, py_files, PYRIGHT_LEGACY_NON_STRICT))

    def test_no_dead_python_symbols(self):
        targets = {_rel(p): p.read_text(encoding="utf-8") for p in _iter_py_files(TICKET_PILOT_DIR, SCRIPTS_DIR)}
        refs = {**targets, **{_rel(p): p.read_text(encoding="utf-8") for p in _iter_py_files(TESTS_DIR)}}
        extra = (ROOT / "bin" / "tp").read_text(encoding="utf-8")
        self.assertEqual(check_dead_python_symbols(targets, refs, extra_text=extra), [])

    def test_dead_python_symbols_negative_self_tests(self):
        bad_targets = {
            "pkg/a.py": (
                "from http.server import BaseHTTPRequestHandler\n"
                "DEAD_CONST = 1\n"
                "USED_CONST = 2\n"
                "ALL_EXPORTED = 3\n"
                "__all__ = ['ALL_EXPORTED']\n"
                "def dead_fn():\n"
                "    return 1\n"
                "def dead_recursive(n):\n"
                "    return dead_recursive(n - 1) if n > 0 else 0\n"
                "class DeadClass:\n"
                "    pass\n"
                "class LiveClass:\n"
                "    def live_method(self):\n"
                "        return USED_CONST\n"
                "    def dead_method(self):\n"
                "        return 0\n"
                "class Handler(BaseHTTPRequestHandler):\n"
                "    def do_GET(self):\n"
                "        return LiveClass().live_method()\n"
                "def exported_fn():\n"
                "    return 42\n"
                "def patched_fn():\n"
                "    return 99\n"
            ),
            "pkg/b.py": (
                "from . import a\n"
                "from .a import exported_fn\n"
                "def run():\n"
                "    return (a.Handler, exported_fn())\n"
            ),
        }
        refs = {
            **bad_targets,
            "tests/test_pkg.py": (
                "from unittest import mock\n"
                "from pkg import a, b\n"
                "def test_it():\n"
                "    with mock.patch.object(a, 'patched_fn'):\n"
                "        return b.run()\n"
            ),
        }
        errs = check_dead_python_symbols(bad_targets, refs, allowlist=frozenset())
        joined = "\n".join(errs)
        self.assertEqual(len(errs), 5, joined)
        self.assertIn("DEAD_CONST", joined)
        self.assertIn("dead_fn", joined)
        self.assertIn("dead_recursive", joined)
        self.assertIn("DeadClass", joined)
        self.assertIn("LiveClass.dead_method", joined)

        stale_errs = check_dead_python_symbols(
            bad_targets,
            refs,
            allowlist=frozenset({("pkg/a.py", "exported_fn"), ("pkg/missing.py", "ghost")}),
        )
        self.assertTrue(any("stale DEAD_SYMBOL_ALLOWLIST" in e and "exported_fn" in e for e in stale_errs))
        self.assertTrue(any("stale DEAD_SYMBOL_ALLOWLIST" in e and "ghost" in e for e in stale_errs))

    def test_no_legacy_orca_in_runtime(self):
        errors: list[str] = []
        for p in _iter_py_files(TICKET_PILOT_DIR):
            errors.extend(check_no_legacy_orca(_rel(p), p.read_text(encoding="utf-8")))
        self.assertEqual(errors, [])

    def test_no_legacy_orca_negative_self_tests(self):
        bad = "\n".join([
            "from .core import orca_json",
            "mirror_orca(r, 'todo', 'x')",
            "env['ORCA_ROOT_PATH'] = p",
            "env['ORCA_WORKTREE_PATH'] = w",
            "id = r['orca_repo_id']",
            "ws = '~/orca/workspaces'",
            "run(['orca', 'worktree', 'list'])",
        ])
        self.assertEqual(len(check_no_legacy_orca("ticket_pilot/other.py", bad)), 7)
        self.assertEqual(check_no_legacy_orca("ticket_pilot/storage/schema.py", bad), [])
        self.assertEqual(check_no_legacy_orca("ticket_pilot/storage/migrations.py", bad), [])

    def test_import_graph_is_dag_and_no_lazy_imports(self):
        sources = {_rel(p): p.read_text(encoding="utf-8") for p in _iter_py_files(TICKET_PILOT_DIR)}
        self.assertEqual(check_import_graph_acyclic_and_no_lazy_imports(sources), [])

    def test_import_graph_negative_self_tests(self):
        cyclic = {
            "pkg/__init__.py": "",
            "pkg/a.py": "from . import b\n",
            "pkg/b.py": "def fn():\n    from . import a\n    return a\n",
        }
        errs = check_import_graph_acyclic_and_no_lazy_imports(cyclic)
        self.assertTrue(any("import cycle SCC (2 modules): ['pkg.a', 'pkg.b']" in e for e in errs), errs)
        self.assertTrue(any("pkg/b.py:2: lazy internal import 'pkg.a'" in e for e in errs), errs)

        three_cycle = {
            "pkg/__init__.py": "",
            "pkg/a.py": "from . import b\n",
            "pkg/b.py": "from . import c\n",
            "pkg/c.py": "from . import a\n",
        }
        three_errs = check_import_graph_acyclic_and_no_lazy_imports(three_cycle)
        self.assertEqual(
            three_errs,
            ["import cycle SCC (3 modules): ['pkg.a', 'pkg.b', 'pkg.c']"],
        )

        lazy_variants = {
            "pkg/__init__.py": "",
            "pkg/leaf.py": "VALUE = 1\n",
            "pkg/a.py": (
                "async def af():\n"
                "    from .leaf import VALUE\n"
                "    return VALUE\n"
            ),
            "pkg/b.py": (
                "class C:\n"
                "    def m(self, x):\n"
                "        match x:\n"
                "            case 1:\n"
                "                import pkg.leaf\n"
                "                return pkg.leaf.VALUE\n"
            ),
        }
        lazy_errs = check_import_graph_acyclic_and_no_lazy_imports(lazy_variants)
        self.assertEqual(len(lazy_errs), 2, lazy_errs)
        self.assertTrue(any("pkg/a.py:2: lazy internal import 'pkg.leaf'" in e for e in lazy_errs), lazy_errs)
        self.assertTrue(any("pkg/b.py:5: lazy internal import 'pkg.leaf'" in e for e in lazy_errs), lazy_errs)

        dynamic_variants = {
            "pkg/__init__.py": "",
            "pkg/leaf.py": "VALUE = 1\n",
            "pkg/a.py": (
                "import importlib.util\n"
                "from importlib import import_module as im\n"
                "import json\n"
                "m1 = importlib.import_module('pkg.leaf')\n"
                "m2 = im('.leaf', 'pkg')\n"
                "m3 = __import__('pkg.leaf')\n"
                "m4 = (lambda: importlib.import_module('pkg.leaf'))()\n"
                "m5 = importlib.import_module('pkg.leaf') if True else None\n"
                "def dyn(name):\n"
                "    return importlib.import_module(name)\n"
                "ok_std = importlib.import_module('json')\n"
            ),
        }
        dyn_errs = check_import_graph_acyclic_and_no_lazy_imports(dynamic_variants)
        self.assertEqual(len(dyn_errs), 6, dyn_errs)
        self.assertTrue(any("pkg/a.py:4: dynamic internal import 'pkg.leaf' via importlib.import_module()" in e for e in dyn_errs), dyn_errs)
        self.assertTrue(any("pkg/a.py:5: dynamic internal import 'pkg.leaf' via im()" in e for e in dyn_errs), dyn_errs)
        self.assertTrue(any("pkg/a.py:6: dynamic internal import 'pkg.leaf' via __import__()" in e for e in dyn_errs), dyn_errs)
        self.assertTrue(any("pkg/a.py:7: dynamic internal import 'pkg.leaf' via importlib.import_module()" in e for e in dyn_errs), dyn_errs)
        self.assertTrue(any("pkg/a.py:8: dynamic internal import 'pkg.leaf' via importlib.import_module()" in e for e in dyn_errs), dyn_errs)
        self.assertTrue(any("pkg/a.py:10: disallowed dynamic import via importlib.import_module()" in e for e in dyn_errs), dyn_errs)

        # Allowlist permits an explicit lazy/dynamic edge and rejects stale entries.
        allowlisted = check_import_graph_acyclic_and_no_lazy_imports(
            {
                "pkg/__init__.py": "from . import a\n",
                "pkg/leaf.py": "VALUE = 1\n",
                "pkg/a.py": "def fn():\n    from . import leaf\n    return leaf.VALUE\n",
            },
            lazy_allowlist=frozenset({("pkg/a.py", "pkg.leaf")}),
        )
        self.assertEqual(allowlisted, [])

        stale_allow = check_import_graph_acyclic_and_no_lazy_imports(
            {"pkg/__init__.py": "", "pkg/leaf.py": "VALUE = 1\n"},
            lazy_allowlist=frozenset({("pkg/missing.py", "pkg.leaf")}),
        )
        self.assertTrue(any("stale LAZY_IMPORT_ALLOWLIST entry" in e for e in stale_allow), stale_allow)

        ok_type_checking = {
            "pkg/__init__.py": "",
            "pkg/a.py": "from typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    from . import b\n",
            "pkg/b.py": "from . import a\n",
        }
        self.assertEqual(check_import_graph_acyclic_and_no_lazy_imports(ok_type_checking), [])

    def test_architecture_layer_boundaries(self):
        sources = {_rel(p): p.read_text(encoding="utf-8") for p in _iter_py_files(TICKET_PILOT_DIR)}
        self.assertEqual(check_architecture_layer_boundaries(sources, verify_configured_modules=True), [])

    def test_architecture_layer_boundaries_negative_self_tests(self):
        base_sources = {
            "ticket_pilot/__init__.py": "",
            "ticket_pilot/domain.py": "",
            "ticket_pilot/effects.py": "",
            "ticket_pilot/runtime.py": "",
            "ticket_pilot/secrets.py": "",
            "ticket_pilot/storage/__init__.py": "",
            "ticket_pilot/storage/db.py": "from .. import domain, runtime\n",
            "ticket_pilot/config_runtime.py": "from . import runtime\nfrom .storage import db\n",
            "ticket_pilot/integrations/__init__.py": "",
            "ticket_pilot/integrations/github.py": "from .. import runtime, secrets\n",
            "ticket_pilot/notion.py": "from . import runtime, secrets\n",
            "ticket_pilot/agents/__init__.py": "",
            "ticket_pilot/agents/base.py": "from .. import domain\n",
            "ticket_pilot/antigravity.py": "from . import secrets\n",
            "ticket_pilot/chat_usage.py": "",
            "ticket_pilot/pipeline.py": "from . import domain\nfrom .storage import db\nfrom .integrations import github\nfrom .agents import base\n",
            "ticket_pilot/http_api/__init__.py": "",
            "ticket_pilot/http_api/tickets.py": "from .. import pipeline\nfrom ..storage import db\n",
            "ticket_pilot/server.py": "from .http_api import tickets\nfrom . import pipeline\n",
            "ticket_pilot/tick.py": "from . import pipeline, server\n",
            "ticket_pilot/cli.py": "from . import pipeline, server, tick\n",
        }
        self.assertEqual(check_architecture_layer_boundaries(base_sources, verify_configured_modules=True), [])

        forbidden_cases = [
            ("ticket_pilot/domain.py", "from .storage import db\n", "foundation -> storage"),
            ("ticket_pilot/storage/db.py", "from .. import pipeline\n", "storage -> domain"),
            ("ticket_pilot/storage/db.py", "from ..integrations import github\n", "storage -> integrations"),
            ("ticket_pilot/storage/db.py", "from ..http_api import tickets\n", "storage -> http_api"),
            (
                "ticket_pilot/storage/db.py",
                "from typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    from .. import cli\n",
                "storage -> cli",
            ),
            ("ticket_pilot/storage/db.py", "import importlib\nm = importlib.import_module('ticket_pilot.pipeline')\n", "storage -> domain"),
            ("ticket_pilot/storage/db.py", "m = __import__('ticket_pilot', fromlist=['cli'])\n", "storage -> cli"),
            ("ticket_pilot/storage/db.py", "f = lambda: __import__('ticket_pilot.pipeline')\n", "storage -> domain"),
            ("ticket_pilot/integrations/github.py", "from .. import pipeline\n", "integrations -> domain"),
            ("ticket_pilot/integrations/github.py", "from ..http_api import tickets\n", "integrations -> http_api"),
            ("ticket_pilot/integrations/github.py", "from .. import cli\n", "integrations -> cli"),
            ("ticket_pilot/notion.py", "from . import cli\n", "integrations -> cli"),
            ("ticket_pilot/agents/base.py", "from ..storage import db\n", "agents -> storage"),
            ("ticket_pilot/pipeline.py", "from .http_api import tickets\n", "domain -> http_api"),
            ("ticket_pilot/pipeline.py", "from . import server\n", "domain -> server"),
            ("ticket_pilot/pipeline.py", "from . import cli\n", "domain -> cli"),
            ("ticket_pilot/http_api/tickets.py", "from .. import server\n", "http_api -> server"),
            ("ticket_pilot/http_api/tickets.py", "from .. import cli\n", "http_api -> cli"),
            ("ticket_pilot/server.py", "from . import cli\n", "server -> cli"),
            ("ticket_pilot/tick.py", "from .http_api import tickets\n", "tick -> http_api"),
            ("ticket_pilot/tick.py", "from . import cli\n", "tick -> cli"),
            ("ticket_pilot/cli.py", "from .http_api import tickets\n", "cli -> http_api"),
        ]
        for rel, bad_src, expected in forbidden_cases:
            mutated = {**base_sources, rel: bad_src}
            errs = check_architecture_layer_boundaries(mutated)
            self.assertTrue(
                any(expected in e for e in errs),
                f"expected {expected!r} violation for {rel}, got {errs}",
            )

        cyclic_policy = {
            **ARCH_LAYER_ALLOWED_DEPS,
            "storage": frozenset({"foundation", "storage", "domain"}),
        }
        policy_errs = check_architecture_layer_boundaries(base_sources, allowed_deps=cyclic_policy)
        self.assertTrue(any("architecture layer policy cycle" in e for e in policy_errs), policy_errs)

        missing_configured = {k: v for k, v in base_sources.items() if k != "ticket_pilot/chat_usage.py"}
        stale_errs = check_architecture_layer_boundaries(missing_configured, verify_configured_modules=True)
        self.assertTrue(any("stale architecture layer module entry: 'ticket_pilot.chat_usage'" in e for e in stale_errs), stale_errs)

    def test_milestone_attribution_blame_guard(self):
        src = (ROOT / "ticket_pilot" / "milestone_attribution.py").read_text(encoding="utf-8")
        self.assertEqual(check_milestone_attribution_blame_guard(src), [])

    def test_milestone_attribution_blame_guard_negative_self_tests(self):
        inline_fallback = """
def _compute_milestone_review_attributions():
    for fix_run, prev_paths, fix_commits, fix_files in prior_fixes:
        if blamed_commits and any(b in fix_commits for b in blamed_commits):
            break
        if path in fix_files or path in prev_paths:
            break
"""
        inline_errs = check_milestone_attribution_blame_guard(inline_fallback)
        self.assertTrue(any("inline path fallback" in e for e in inline_errs), inline_errs)
        self.assertTrue(any("missing _match_prior_fix_run" in e for e in inline_errs), inline_errs)

        unguarded_helper = """
def _match_prior_fix_run(path, blamed_commits, prior_fixes):
    for fix_run, prev_paths, fix_commits, fix_files in prior_fixes:
        if blamed_commits and any(b in fix_commits for b in blamed_commits):
            return fix_run
        if path in fix_files or path in prev_paths:
            return fix_run
    return None

def _compute_milestone_review_attributions():
    return _match_prior_fix_run(path, blamed_commits, prior_fixes)
"""
        helper_errs = check_milestone_attribution_blame_guard(unguarded_helper)
        self.assertTrue(any("not guarded by empty blamed_commits" in e for e in helper_errs), helper_errs)


if __name__ == "__main__":
    unittest.main()
