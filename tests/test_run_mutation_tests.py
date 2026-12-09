"""Tests for the isolated AST mutation testing runner (scripts/run_mutation_tests.py)."""
from __future__ import annotations

import contextlib
import importlib.util
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path

from ticket_pilot import runtime

SPEC = importlib.util.spec_from_file_location("run_mutation_tests", runtime.ROOT / "scripts" / "run_mutation_tests.py")
assert SPEC is not None and SPEC.loader is not None
MUT = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = MUT
SPEC.loader.exec_module(MUT)


class MutationRunnerUnitTest(unittest.TestCase):
    def test_default_targets_and_tests_exist(self) -> None:
        self.assertIn("ticket_pilot/staging.py", MUT.DEFAULT_TARGETS)
        self.assertIn("ticket_pilot/state_machine.py", MUT.DEFAULT_TARGETS)
        for target_rel, test_rels in MUT.DEFAULT_TARGETS.items():
            self.assertTrue((runtime.ROOT / target_rel).is_file(), target_rel)
            self.assertTrue(test_rels)
            for test_rel in test_rels:
                self.assertTrue((runtime.ROOT / test_rel).is_file(), test_rel)

    def test_discover_and_apply_mutants_respect_exclusions(self) -> None:
        source = '''"""Module docstring should not be mutated: 1 + 2."""
from __future__ import annotations
from typing import TYPE_CHECKING

__all__ = ["classify"]

if TYPE_CHECKING:
    X = 1 + 2

def classify(n: int, flag: bool) -> str:
    """Function docstring 1 == 2."""
    ignored = 99  # pragma: no mutate
    if flag and n >= 10:
        return "big"
    if not flag:
        return "off"
    return "small" if (n + 1) != 0 else "zero"
'''
        mutants = MUT.discover_mutants(source, "sample_pkg/mod.py")
        self.assertGreaterEqual(len(mutants), 8)
        # Ensure docstrings, TYPE_CHECKING, __all__, and pragma: no mutate lines are skipped.
        linenos = {m.lineno for m in mutants}
        self.assertNotIn(1, linenos)
        self.assertNotIn(5, linenos)
        self.assertNotIn(8, linenos)
        self.assertNotIn(11, linenos)
        self.assertNotIn(12, linenos)

        ops = {m.op for m in mutants}
        self.assertTrue({"cmp", "bool_op", "unary_not", "bin_op", "int_const"} <= ops)

        for m in mutants:
            mutated = MUT.apply_mutant(source, m)
            self.assertNotEqual(mutated, source)
            compile(mutated, m.rel_path, "exec")

    def test_sample_mutants_is_deterministic_and_bounded(self) -> None:
        mutants = [MUT.Mutant(i, "x.py", i + 1, 0, "cmp", "d") for i in range(50)]
        s1 = MUT.sample_mutants(mutants, 10)
        s2 = MUT.sample_mutants(mutants, 10)
        self.assertEqual(s1, s2)
        self.assertEqual(len(s1), 10)
        self.assertEqual(len(MUT.sample_mutants(mutants, None)), 50)
        self.assertEqual(MUT._path_to_module("./ticket_pilot/state_machine.py"), "ticket_pilot.state_machine")
        self.assertEqual(MUT._path_to_module("ticket_pilot/__init__.py"), "ticket_pilot")

    def test_isolated_execution_kills_covered_survives_uncovered_and_never_touches_disk(self) -> None:
        with tempfile.TemporaryDirectory() as tmpdir:
            root = Path(tmpdir).resolve()
            pkg = root / "sample_pkg"
            tests = root / "tests"
            pkg.mkdir()
            tests.mkdir()
            (pkg / "__init__.py").write_text("", encoding="utf-8")

            mod_src = (
                "def is_positive(x: int) -> bool:\n"
                "    return x > 0\n\n"
                "def untested_branch(flag: bool) -> int:\n"
                "    if flag:\n"
                "        return 10\n"
                "    return 20\n"
            )
            mod_path = pkg / "calc.py"
            mod_path.write_text(mod_src, encoding="utf-8")

            test_src = (
                "import unittest\n"
                "from sample_pkg import calc\n\n"
                "class CalcTest(unittest.TestCase):\n"
                "    def test_is_positive(self) -> None:\n"
                "        self.assertTrue(calc.is_positive(1))\n"
                "        self.assertFalse(calc.is_positive(0))\n"
                "        self.assertFalse(calc.is_positive(-1))\n"
            )
            (tests / "test_calc.py").write_text(test_src, encoding="utf-8")

            report = MUT.run_mutation_suite(
                "sample_pkg/calc.py",
                ("tests/test_calc.py",),
                root=root,
                workers=2,
                timeout_s=15.0,
            )
            self.assertEqual(mod_path.read_text(encoding="utf-8"), mod_src)
            self.assertEqual(report.total_run, report.total_discovered)
            self.assertGreater(report.killed, 0)
            self.assertGreater(report.survived, 0)
            self.assertEqual(report.timeout, 0)

            line2_outcomes = [o for o in report.outcomes if o.mutant.lineno == 2]
            self.assertTrue(all(o.status == "killed" for o in line2_outcomes), line2_outcomes)

    def test_cli_list_json_out_and_min_score_gate(self) -> None:
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = MUT.main(["--target", "ticket_pilot/state_machine.py", "--list"])
        self.assertEqual(rc, 0)
        self.assertIn("ticket_pilot/state_machine.py:", buf.getvalue())

        with tempfile.TemporaryDirectory() as tmpdir:
            root = Path(tmpdir).resolve()
            (root / "m.py").write_text("def f(x: int) -> bool:\n    return x == 1\n", encoding="utf-8")
            (root / "test_m.py").write_text(
                "import unittest\nimport m\nclass T(unittest.TestCase):\n    def test_x(self):\n        self.assertTrue(m.f(1))\n",
                encoding="utf-8",
            )
            json_path = root / "report.json"
            old_root = MUT.ROOT
            MUT.ROOT = root
            try:
                out = io.StringIO()
                with contextlib.redirect_stdout(out):
                    rc_ok = MUT.main([
                        "--target", "m.py",
                        "--tests", "test_m.py",
                        "--min-score", "50",
                        "--json-out", str(json_path),
                    ])
                self.assertEqual(rc_ok, 0)
                data = json.loads(json_path.read_text(encoding="utf-8"))
                self.assertEqual(len(data), 1)
                self.assertGreaterEqual(data[0]["score_pct"], 50.0)

                err = io.StringIO()
                with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(err):
                    rc_fail = MUT.main([
                        "--target", "m.py",
                        "--tests", "test_m.py",
                        "--min-score", "101",
                    ])
                self.assertEqual(rc_fail, 1)
            finally:
                MUT.ROOT = old_root


if __name__ == "__main__":
    unittest.main()
