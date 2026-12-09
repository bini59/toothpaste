#!/usr/bin/env python3
"""Isolated AST mutation testing runner for core ticket-pilot domain modules (TOOTHPASTE-307)."""
from __future__ import annotations

import argparse
import ast
import json
import os
import subprocess
import sys
import tempfile
import time
from collections.abc import Sequence
from concurrent.futures import ThreadPoolExecutor, as_completed
from dataclasses import asdict, dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

DEFAULT_TARGETS: dict[str, tuple[str, ...]] = {
    "ticket_pilot/state_machine.py": ("tests/test_state_machine_model_check.py",),
    "ticket_pilot/staging.py": (
        "tests/test_property_golden_stage.py",
        "tests/test_state_machine_model_check.py",
        "tests/test_tick.py",
    ),
    "ticket_pilot/milestone_state.py": (
        "tests/test_property_golden_stage.py",
        "tests/test_milestone.py",
        "tests/test_notion_milestone.py",
    ),
    "ticket_pilot/routine_schedule.py": (
        "tests/test_property_golden_config_schedule.py",
        "tests/test_routines.py",
    ),
    "ticket_pilot/config_validation.py": (
        "tests/test_property_golden_config_schedule.py",
        "tests/test_config.py",
    ),
    "ticket_pilot/domain.py": (
        "tests/test_domain.py",
        "tests/test_state_machine_model_check.py",
        "tests/test_property_golden_stage.py",
    ),
    "ticket_pilot/track.py": (
        "tests/test_track.py",
        "tests/test_state_machine_model_check.py",
    ),
}

_RUNNER_TEMPLATE = """import importlib.abc
import importlib.util
import os
import sys
import types
import unittest
from pathlib import Path

ROOT = Path(os.environ["TP_MUTANT_ROOT"]).resolve()
TESTS_DIR = ROOT / "tests"
TARGET_MOD = os.environ["TP_MUTANT_MODULE"]
ORIGIN_PATH = os.path.realpath(os.environ["TP_MUTANT_ORIGIN"])
MUTATED_PATH = Path(os.environ["TP_MUTANT_FILE"])
MUTATED_BYTES = MUTATED_PATH.read_bytes()


class _MutantLoader(importlib.abc.Loader):
    def __init__(self, path: str, source_bytes: bytes) -> None:
        self._path = path
        self._source_bytes = source_bytes

    def create_module(self, spec: importlib.machinery.ModuleSpec) -> types.ModuleType | None:
        return None

    def exec_module(self, module: types.ModuleType) -> None:
        code = compile(self._source_bytes, self._path, "exec", dont_inherit=True)
        exec(code, module.__dict__)


class _MutantFinder(importlib.abc.MetaPathFinder):
    def find_spec(self, fullname: str, path=None, target=None):
        if fullname == TARGET_MOD:
            return importlib.util.spec_from_file_location(
                fullname,
                ORIGIN_PATH,
                loader=_MutantLoader(ORIGIN_PATH, MUTATED_BYTES),
            )
        return None


sys.dont_write_bytecode = True
sys.path.insert(0, str(TESTS_DIR))
sys.path.insert(0, str(ROOT))
sys.meta_path.insert(0, _MutantFinder())

test_files = os.environ["TP_MUTANT_TESTS"].split(os.pathsep)
loader = unittest.TestLoader()
suite = unittest.TestSuite()
for tf in test_files:
    p = Path(tf)
    suite.addTests(loader.discover(str(p.parent), pattern=p.name, top_level_dir=str(p.parent)))

runner = unittest.TextTestRunner(verbosity=0, failfast=True, buffer=True)
result = runner.run(suite)
raise SystemExit(0 if result.wasSuccessful() else 1)
"""


@dataclass(frozen=True, slots=True)
class Mutant:
    index: int
    rel_path: str
    lineno: int
    col_offset: int
    op: str
    description: str


@dataclass(frozen=True, slots=True)
class MutantOutcome:
    mutant: Mutant
    status: str  # "killed" | "survived" | "timeout"
    duration_s: float


@dataclass(frozen=True, slots=True)
class MutationReport:
    target: str
    tests: tuple[str, ...]
    total_discovered: int
    total_run: int
    killed: int
    survived: int
    timeout: int
    score_pct: float
    duration_s: float
    outcomes: tuple[MutantOutcome, ...]


def _is_docstring_expr(stmt: ast.stmt) -> bool:
    return (
        isinstance(stmt, ast.Expr)
        and isinstance(stmt.value, ast.Constant)
        and isinstance(stmt.value.value, str)
    )


def _is_type_checking_guard(node: ast.If) -> bool:
    test = node.test
    if isinstance(test, ast.Name) and test.id == "TYPE_CHECKING":
        return True
    if isinstance(test, ast.Attribute) and test.attr == "TYPE_CHECKING":
        return True
    return False


def _is_all_assign(node: ast.Assign) -> bool:
    return any(isinstance(t, ast.Name) and t.id == "__all__" for t in node.targets)


def _is_str_like(node: ast.AST) -> bool:
    if isinstance(node, ast.JoinedStr):
        return True
    return isinstance(node, ast.Constant) and isinstance(node.value, str)


def _no_mutate_lines(source: str) -> set[int]:
    out: set[int] = set()
    for idx, line in enumerate(source.splitlines(), start=1):
        lower = line.lower()
        if "pragma: no mutate" in lower or "no-mutate" in lower:
            out.add(idx)
    return out


_CMP_MUTATIONS: dict[type[ast.cmpop], tuple[tuple[type[ast.cmpop], str], ...]] = {
    ast.Eq: ((ast.NotEq, "== -> !="),),
    ast.NotEq: ((ast.Eq, "!= -> =="),),
    ast.Lt: ((ast.LtE, "< -> <="), (ast.GtE, "< -> >=")),
    ast.LtE: ((ast.Lt, "<= -> <"), (ast.Gt, "<= -> >")),
    ast.Gt: ((ast.GtE, "> -> >="), (ast.LtE, "> -> <=")),
    ast.GtE: ((ast.Gt, ">= -> >"), (ast.Lt, ">= -> <")),
    ast.In: ((ast.NotIn, "in -> not in"),),
    ast.NotIn: ((ast.In, "not in -> in"),),
    ast.Is: ((ast.IsNot, "is -> is not"),),
    ast.IsNot: ((ast.Is, "is not -> is"),),
}


def _iter_mutation_sites(
    tree: ast.AST,
    no_mutate: set[int],
    *,
    mutate_index: int | None = None,
) -> list[tuple[int, int, str, str]]:
    """Collect (or apply when mutate_index is given) AST mutation sites deterministically."""
    sites: list[tuple[int, int, str, str]] = []
    counter = 0

    def record(lineno: int, col: int, op: str, desc: str) -> bool:
        nonlocal counter
        idx = counter
        counter += 1
        sites.append((lineno, col, op, desc))
        return mutate_index is not None and idx == mutate_index

    def visit_body(stmts: Sequence[ast.stmt], *, skip_first_docstring: bool) -> None:
        for i, stmt in enumerate(stmts):
            if skip_first_docstring and i == 0 and _is_docstring_expr(stmt):
                continue
            visit_stmt(stmt)

    def visit_stmt(node: ast.stmt) -> None:
        lineno = node.lineno
        if lineno in no_mutate:
            return
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            for dec in node.decorator_list:
                visit_expr(dec)
            for d in node.args.defaults:
                visit_expr(d)
            for d in node.args.kw_defaults:
                if d is not None:
                    visit_expr(d)
            visit_body(node.body, skip_first_docstring=True)
        elif isinstance(node, ast.ClassDef):
            for dec in node.decorator_list:
                visit_expr(dec)
            for base in node.bases:
                visit_expr(base)
            visit_body(node.body, skip_first_docstring=True)
        elif isinstance(node, ast.If):
            if _is_type_checking_guard(node):
                return
            visit_expr(node.test)
            visit_body(node.body, skip_first_docstring=False)
            visit_body(node.orelse, skip_first_docstring=False)
        elif isinstance(node, ast.Assign):
            if _is_all_assign(node):
                return
            visit_expr(node.value)
        elif isinstance(node, ast.AnnAssign):
            if node.value is not None:
                visit_expr(node.value)
        elif isinstance(node, ast.AugAssign):
            visit_expr(node.value)
        elif isinstance(node, ast.Return):
            if node.value is not None:
                visit_expr(node.value)
        elif isinstance(node, ast.Expr):
            visit_expr(node.value)
        elif isinstance(node, (ast.For, ast.AsyncFor)):
            visit_expr(node.iter)
            visit_body(node.body, skip_first_docstring=False)
            visit_body(node.orelse, skip_first_docstring=False)
        elif isinstance(node, ast.While):
            visit_expr(node.test)
            visit_body(node.body, skip_first_docstring=False)
            visit_body(node.orelse, skip_first_docstring=False)
        elif isinstance(node, (ast.With, ast.AsyncWith)):
            for item in node.items:
                visit_expr(item.context_expr)
            visit_body(node.body, skip_first_docstring=False)
        elif isinstance(node, ast.Try):
            visit_body(node.body, skip_first_docstring=False)
            for handler in node.handlers:
                visit_body(handler.body, skip_first_docstring=False)
            visit_body(node.orelse, skip_first_docstring=False)
            visit_body(node.finalbody, skip_first_docstring=False)
        elif isinstance(node, ast.Raise):
            if node.exc is not None:
                visit_expr(node.exc)
            if node.cause is not None:
                visit_expr(node.cause)
        elif isinstance(node, ast.Assert):
            visit_expr(node.test)
            if node.msg is not None:
                visit_expr(node.msg)
        elif isinstance(node, ast.Match):
            visit_expr(node.subject)
            for case in node.cases:
                if case.guard is not None:
                    visit_expr(case.guard)
                visit_body(case.body, skip_first_docstring=False)

    def visit_expr(node: ast.expr) -> ast.expr:
        lineno = node.lineno
        col = node.col_offset
        if lineno in no_mutate:
            return node

        if isinstance(node, ast.Compare):
            node.left = visit_expr(node.left)
            node.comparators = [visit_expr(c) for c in node.comparators]
            for i, op in enumerate(node.ops):
                repls = _CMP_MUTATIONS.get(type(op), ())
                for repl_cls, desc in repls:
                    if record(lineno, col, "cmp", desc):
                        node.ops[i] = repl_cls()
            return node

        if isinstance(node, ast.BoolOp):
            node.values = [visit_expr(v) for v in node.values]
            if isinstance(node.op, ast.And):
                if record(lineno, col, "bool_op", "and -> or"):
                    node.op = ast.Or()
            elif isinstance(node.op, ast.Or):
                if record(lineno, col, "bool_op", "or -> and"):
                    node.op = ast.And()
            return node

        if isinstance(node, ast.UnaryOp):
            node.operand = visit_expr(node.operand)
            if isinstance(node.op, ast.Not):
                if record(lineno, col, "unary_not", "remove not"):
                    return node.operand
            return node

        if isinstance(node, ast.BinOp):
            left_str = _is_str_like(node.left)
            right_str = _is_str_like(node.right)
            node.left = visit_expr(node.left)
            node.right = visit_expr(node.right)
            if isinstance(node.op, ast.Add) and not (left_str or right_str):
                if record(lineno, col, "bin_op", "+ -> -"):
                    node.op = ast.Sub()
            elif isinstance(node.op, ast.Sub):
                if record(lineno, col, "bin_op", "- -> +"):
                    node.op = ast.Add()
            elif isinstance(node.op, ast.Mult) and not (left_str or right_str):
                if record(lineno, col, "bin_op", "* -> //"):
                    node.op = ast.FloorDiv()
            elif isinstance(node.op, ast.Mod) and not (left_str or right_str):
                if record(lineno, col, "bin_op", "% -> //"):
                    node.op = ast.FloorDiv()
            return node

        if isinstance(node, ast.Constant):
            if isinstance(node.value, bool):
                if record(lineno, col, "bool_const", f"{node.value} -> {not node.value}"):
                    node.value = not node.value
            elif isinstance(node.value, int):
                val = node.value
                if record(lineno, col, "int_const", f"{val} -> {val + 1}"):
                    node.value = val + 1
                elif val > 0 and record(lineno, col, "int_const", f"{val} -> {val - 1}"):
                    node.value = val - 1
            return node

        if isinstance(node, ast.IfExp):
            node.test = visit_expr(node.test)
            node.body = visit_expr(node.body)
            node.orelse = visit_expr(node.orelse)
        elif isinstance(node, ast.Call):
            node.func = visit_expr(node.func)
            node.args = [visit_expr(a) for a in node.args]
            for kw in node.keywords:
                kw.value = visit_expr(kw.value)
        elif isinstance(node, ast.Attribute):
            node.value = visit_expr(node.value)
        elif isinstance(node, ast.Subscript):
            node.value = visit_expr(node.value)
            node.slice = visit_expr(node.slice)
        elif isinstance(node, ast.Slice):
            if node.lower is not None:
                node.lower = visit_expr(node.lower)
            if node.upper is not None:
                node.upper = visit_expr(node.upper)
            if node.step is not None:
                node.step = visit_expr(node.step)
        elif isinstance(node, (ast.List, ast.Tuple, ast.Set)):
            node.elts = [visit_expr(e) for e in node.elts]
        elif isinstance(node, ast.Dict):
            node.keys = [visit_expr(k) if k is not None else None for k in node.keys]
            node.values = [visit_expr(v) for v in node.values]
        elif isinstance(node, (ast.ListComp, ast.SetComp, ast.GeneratorExp)):
            node.elt = visit_expr(node.elt)
            for gen in node.generators:
                gen.iter = visit_expr(gen.iter)
                gen.ifs = [visit_expr(cond) for cond in gen.ifs]
        elif isinstance(node, ast.DictComp):
            node.key = visit_expr(node.key)
            node.value = visit_expr(node.value)
            for gen in node.generators:
                gen.iter = visit_expr(gen.iter)
                gen.ifs = [visit_expr(cond) for cond in gen.ifs]
        elif isinstance(node, ast.Lambda):
            node.body = visit_expr(node.body)
        elif isinstance(node, ast.NamedExpr):
            node.value = visit_expr(node.value)
        elif isinstance(node, ast.JoinedStr):
            for part in node.values:
                if isinstance(part, ast.FormattedValue):
                    part.value = visit_expr(part.value)
        return node

    if isinstance(tree, ast.Module):
        visit_body(tree.body, skip_first_docstring=True)
    return sites


def discover_mutants(source: str, rel_path: str) -> list[Mutant]:
    """Enumerate all AST mutants in `source` deterministically."""
    tree = ast.parse(source, rel_path)
    no_mutate = _no_mutate_lines(source)
    sites = _iter_mutation_sites(tree, no_mutate)
    return [
        Mutant(index=i, rel_path=rel_path, lineno=lineno, col_offset=col, op=op, description=desc)
        for i, (lineno, col, op, desc) in enumerate(sites)
    ]


def apply_mutant(source: str, mutant: Mutant) -> str:
    """Return syntactically valid Python source with `mutant` applied."""
    tree = ast.parse(source, mutant.rel_path)
    no_mutate = _no_mutate_lines(source)
    _iter_mutation_sites(tree, no_mutate, mutate_index=mutant.index)
    ast.fix_missing_locations(tree)
    mutated = ast.unparse(tree) + "\n"
    compile(mutated, mutant.rel_path, "exec")
    return mutated


def sample_mutants(mutants: Sequence[Mutant], max_mutants: int | None) -> list[Mutant]:
    """Select an evenly spaced deterministic sample of up to `max_mutants` mutants."""
    items = list(mutants)
    if max_mutants is None or max_mutants <= 0 or len(items) <= max_mutants:
        return items
    step = len(items) / max_mutants
    return [items[int(i * step)] for i in range(max_mutants)]


def _path_to_module(rel_path: str) -> str:
    parts = [p for p in Path(rel_path.replace("\\", "/")).parts if p not in ("", ".")]
    if not parts:
        raise ValueError(f"Invalid target module path: {rel_path!r}")
    if parts[-1] == "__init__.py":
        parts = parts[:-1]
    elif parts[-1].endswith(".py"):
        parts[-1] = parts[-1][:-3]
    if not parts:
        raise ValueError(f"Invalid target module path: {rel_path!r}")
    return ".".join(parts)


def _run_test_suite(
    runner_path: Path,
    mutant_file: Path,
    origin_file: Path,
    target_module: str,
    test_files: Sequence[Path],
    root: Path,
    timeout_s: float,
) -> tuple[str, float]:
    env = {
        **os.environ,
        "TP_MUTANT_ROOT": str(root),
        "TP_MUTANT_MODULE": target_module,
        "TP_MUTANT_ORIGIN": str(origin_file.resolve()),
        "TP_MUTANT_FILE": str(mutant_file.resolve()),
        "TP_MUTANT_TESTS": os.pathsep.join(str(p.resolve()) for p in test_files),
    }
    t0 = time.monotonic()
    try:
        proc = subprocess.run(
            [sys.executable, str(runner_path)],
            cwd=root,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            timeout=timeout_s,
        )
    except subprocess.TimeoutExpired:
        return "timeout", time.monotonic() - t0
    dt = time.monotonic() - t0
    return ("survived" if proc.returncode == 0 else "killed"), dt


def run_mutation_suite(
    target_rel: str,
    test_rels: Sequence[str],
    *,
    root: Path = ROOT,
    max_mutants: int | None = None,
    workers: int | None = None,
    timeout_s: float = 30.0,
) -> MutationReport:
    """Run baseline + isolated mutation tests for `target_rel` against `test_rels`."""
    t_start = time.monotonic()
    target_path = (root / target_rel).resolve()
    if not target_path.is_file():
        raise FileNotFoundError(f"Target module not found: {target_path}")
    test_paths = [(root / rel).resolve() for rel in test_rels]
    for tp in test_paths:
        if not tp.is_file():
            raise FileNotFoundError(f"Test file not found: {tp}")

    source = target_path.read_text(encoding="utf-8")
    target_module = _path_to_module(target_rel)
    discovered = discover_mutants(source, target_rel)
    selected = sample_mutants(discovered, max_mutants)
    max_workers = max(1, workers if workers is not None else min(4, os.cpu_count() or 2))

    with tempfile.TemporaryDirectory(prefix="tp-mut-") as tmpdir:
        tmp = Path(tmpdir)
        runner_path = tmp / "_mutant_runner.py"
        runner_path.write_text(_RUNNER_TEMPLATE, encoding="utf-8")

        baseline_file = tmp / "baseline.py"
        baseline_file.write_text(source, encoding="utf-8")
        base_status, _ = _run_test_suite(
            runner_path,
            baseline_file,
            target_path,
            target_module,
            test_paths,
            root,
            timeout_s,
        )
        if base_status != "survived":
            raise RuntimeError(f"Baseline test suite failed for {target_rel} (status={base_status})")

        def eval_one(m: Mutant) -> MutantOutcome:
            mfile = tmp / f"mutant_{m.index}.py"
            mfile.write_text(apply_mutant(source, m), encoding="utf-8")
            status, dt = _run_test_suite(
                runner_path,
                mfile,
                target_path,
                target_module,
                test_paths,
                root,
                timeout_s,
            )
            return MutantOutcome(mutant=m, status=status, duration_s=dt)

        outcomes: list[MutantOutcome] = []
        with ThreadPoolExecutor(max_workers=min(max_workers, len(selected) or 1)) as pool:
            futs = [pool.submit(eval_one, m) for m in selected]
            for fut in as_completed(futs):
                outcomes.append(fut.result())

    outcomes.sort(key=lambda o: o.mutant.index)
    killed = sum(1 for o in outcomes if o.status == "killed")
    survived = sum(1 for o in outcomes if o.status == "survived")
    timeout = sum(1 for o in outcomes if o.status == "timeout")
    denom = killed + survived
    if not outcomes:
        score_pct = 100.0
    elif denom == 0:
        score_pct = 0.0
    else:
        score_pct = 100.0 * killed / denom
    return MutationReport(
        target=target_rel,
        tests=tuple(test_rels),
        total_discovered=len(discovered),
        total_run=len(outcomes),
        killed=killed,
        survived=survived,
        timeout=timeout,
        score_pct=round(score_pct, 2),
        duration_s=round(time.monotonic() - t_start, 2),
        outcomes=tuple(outcomes),
    )


def parse_args(argv: Sequence[str] | None = None) -> argparse.Namespace:
    ap = argparse.ArgumentParser(description="Run isolated AST mutation tests for core ticket-pilot modules.")
    ap.add_argument("--target", action="append", dest="targets", help="Target module path relative to repo root.")
    ap.add_argument("--tests", nargs="+", help="Override test files (only when one --target is specified).")
    ap.add_argument("--max-mutants", type=int, default=None, help="Maximum mutants per target (evenly sampled).")
    ap.add_argument("--workers", type=int, default=None, help="Worker thread count.")
    ap.add_argument("--timeout", type=float, default=30.0, help="Per-mutant timeout in seconds.")
    ap.add_argument("--min-score", type=float, default=0.0, help="Minimum required mutation score percent.")
    ap.add_argument("--json-out", help="Write structured JSON report to this path.")
    ap.add_argument("--list", action="store_true", help="List discovered mutants without running tests.")
    return ap.parse_args(list(argv) if argv is not None else None)


def main(argv: Sequence[str] | None = None) -> int:
    args = parse_args(argv)
    targets: list[str] = list(args.targets) if args.targets else list(DEFAULT_TARGETS)
    tests_override: tuple[str, ...] | None = tuple(args.tests) if args.tests else None
    max_mutants: int | None = args.max_mutants
    workers: int | None = args.workers
    timeout_s: float = float(args.timeout)
    min_score: float = float(args.min_score)
    json_out: str | None = args.json_out
    list_only: bool = bool(args.list)

    if tests_override and len(targets) != 1:
        print("Error: --tests requires exactly one --target", file=sys.stderr)
        return 2

    if list_only:
        for t in targets:
            path = (ROOT / t).resolve()
            mutants = discover_mutants(path.read_text(encoding="utf-8"), t)
            print(f"{t}: {len(mutants)} mutants")
            for m in mutants[:20]:
                print(f"  [{m.index}] L{m.lineno}:{m.col_offset} {m.op} ({m.description})")
        return 0

    reports: list[MutationReport] = []
    for t in targets:
        test_rels = tests_override if tests_override else DEFAULT_TARGETS.get(t, ())
        if not test_rels:
            print(f"Error: no default tests configured for {t}; pass --tests", file=sys.stderr)
            return 2
        rep = run_mutation_suite(
            t,
            test_rels,
            root=ROOT,
            max_mutants=max_mutants,
            workers=workers,
            timeout_s=timeout_s,
        )
        reports.append(rep)
        print(
            f"{rep.target}: score={rep.score_pct:.1f}% "
            f"(killed={rep.killed}, survived={rep.survived}, timeout={rep.timeout}, "
            f"run={rep.total_run}/{rep.total_discovered}) in {rep.duration_s:.2f}s",
            flush=True,
        )
        for o in rep.outcomes:
            if o.status == "survived":
                print(
                    f"  SURVIVED [{o.mutant.index}] {rep.target}:{o.mutant.lineno} "
                    f"({o.mutant.description})",
                    flush=True,
                )

    if json_out:
        Path(json_out).write_text(
            json.dumps([asdict(r) for r in reports], indent=2, ensure_ascii=False) + "\n",
            encoding="utf-8",
        )

    if any(r.score_pct < min_score for r in reports):
        print(f"Mutation score below threshold {min_score:.1f}%", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
