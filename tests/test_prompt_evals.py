"""Tests for the prompt regression evaluation suite (scripts/run_prompt_evals.py)."""
from __future__ import annotations

import contextlib
import importlib.util
import io
import json
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

from ticket_pilot import runtime

_SPEC = importlib.util.spec_from_file_location("run_prompt_evals", runtime.ROOT / "scripts" / "run_prompt_evals.py")
assert _SPEC is not None and _SPEC.loader is not None
run_prompt_evals = importlib.util.module_from_spec(_SPEC)
sys.modules[_SPEC.name] = run_prompt_evals
_SPEC.loader.exec_module(run_prompt_evals)


class PromptEvalsTest(unittest.TestCase):
    def test_smoke_evals_pass_and_cover_core_prompts(self):
        report = run_prompt_evals.run_evals()
        self.assertTrue(report["ok"], report)
        self.assertGreaterEqual(report["total_cases"], 13)
        self.assertEqual(report["failed"], 0)
        self.assertEqual(
            set(report["prompts_covered"]),
            {
                "prompts/automation_gardener.md",
                "prompts/automation_review.md",
                "prompts/work_brief.md",
            },
        )
        for item in report["results"]:
            self.assertGreaterEqual(item["negative_cases_caught"], 1, item["id"])

    def test_cli_smoke_json_exits_zero(self):
        with contextlib.redirect_stdout(io.StringIO()) as out:
            rc = run_prompt_evals.main(["--smoke", "--json"])
        self.assertEqual(rc, 0)
        payload = json.loads(out.getvalue())
        self.assertTrue(payload["ok"])
        self.assertEqual(payload["total_cases"], payload["passed"])

    def test_detects_prompt_guardrail_regression_and_bad_candidate_output(self):
        with tempfile.TemporaryDirectory() as tmpdir:
            root = Path(tmpdir).resolve()
            (root / "prompts").mkdir()
            for rel in ("prompts/automation_review.md", "prompts/automation_gardener.md", "prompts/work_brief.md"):
                shutil.copy2(run_prompt_evals.ROOT / rel, root / rel)

            # Mutate automation_review.md by removing the ```findings requirement
            rev_path = root / "prompts" / "automation_review.md"
            rev_path.write_text(
                rev_path.read_text(encoding="utf-8").replace("```findings", "```text"),
                encoding="utf-8",
            )
            report = run_prompt_evals.run_evals(prompt_filter="automation_review.md", root=root)
            self.assertFalse(report["ok"])
            self.assertGreater(report["failed"], 0)

        # Negative rubric check: a known-bad candidate output must fail grading
        cases = run_prompt_evals.load_cases()
        first = cases[0]
        bad_grade = run_prompt_evals.grade_output(first, first["regression_failure_outputs"][0])
        self.assertFalse(bad_grade.passed)
        self.assertTrue(bad_grade.failures)


if __name__ == "__main__":
    unittest.main()
