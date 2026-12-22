"""Tests for the prompt regression evaluation suite (scripts/run_prompt_evals.py)."""
from __future__ import annotations

import contextlib
import importlib.util
import io
import json
import re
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
        self.assertGreaterEqual(report["total_cases"], 17)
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

    def test_chat_prompts_and_guide_define_valid_clarify_protocol(self):
        for rel in ("prompts/chat.md", "prompts/global_chat.md"):
            text = (runtime.ROOT / rel).read_text(encoding="utf-8")
            self.assertIn("global.agent_instructions", text, rel)
            self.assertIn("{{TP}} ticket create", text, rel)
            self.assertIn("{{TP}} milestone create", text, rel)
            self.assertIn("recommended", text, rel)
            matches = re.findall(r"```clarify\s*\n(.*?)\n```", text, flags=re.DOTALL)
            self.assertEqual(len(matches), 1, f"{rel} should contain exactly one ```clarify block")
            payload = json.loads(matches[0])
            self.assertIsInstance(payload.get("title"), str)
            questions = payload.get("questions")
            self.assertIsInstance(questions, list)
            self.assertGreaterEqual(len(questions), 1)
            q = questions[0]
            self.assertIsInstance(q.get("id"), str)
            self.assertIsInstance(q.get("question"), str)
            self.assertIsInstance(q.get("multi"), bool)
            self.assertIsInstance(q.get("allow_custom"), bool)
            options = q.get("options")
            self.assertIsInstance(options, list)
            self.assertGreaterEqual(len(options), 2)
            self.assertTrue(any(opt.get("recommended") is True for opt in options))
            for opt in options:
                self.assertIsInstance(opt.get("label"), str)

        guide_text = (runtime.ROOT / "docs" / "guide.md").read_text(encoding="utf-8")
        self.assertIn("clarify", guide_text)
        self.assertIn("global.agent_instructions", guide_text)


if __name__ == "__main__":
    unittest.main()
