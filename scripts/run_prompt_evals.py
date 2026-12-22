#!/usr/bin/env python3
"""Prompt regression evaluation harness for core ticket-pilot prompts (TOOTHPASTE-309)."""
from __future__ import annotations

import argparse
from collections.abc import Sequence
from dataclasses import asdict
import json
from pathlib import Path
import subprocess
import sys
from typing import Any, cast

ROOT = Path(__file__).resolve().parent.parent
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

from ticket_pilot import model_eval  # noqa: E402

DEFAULT_CASES_PATH = model_eval.DEFAULT_CASES_PATH
load_cases = model_eval.load_cases
_render_template = model_eval.render_template
check_prompt_contract = model_eval.check_prompt_contract
grade_output = model_eval.grade_output


def _invoke_live_agent(agent_cmd: str, rendered_prompt: str, case: dict[str, Any]) -> str:
    payload = model_eval.build_case_prompt(rendered_prompt, case)
    proc = subprocess.run(
        agent_cmd,
        shell=True,
        input=payload,
        text=True,
        capture_output=True,
        timeout=120,
        cwd=ROOT,
    )
    if proc.returncode != 0:
        raise RuntimeError(f"live agent command failed (exit {proc.returncode}): {proc.stderr.strip()}")
    return proc.stdout


def run_evals(
    *,
    cases_path: Path = DEFAULT_CASES_PATH,
    prompt_filter: str | None = None,
    mode: str = "offline",
    agent_cmd: str | None = None,
    root: Path = ROOT,
) -> dict[str, Any]:
    """Run prompt contract + rubric regression evals and return a structured summary."""
    cases = load_cases(cases_path)
    if prompt_filter:
        cases = [c for c in cases if prompt_filter in str(c.get("prompt", "")) or prompt_filter in str(c.get("id", ""))]
    if not cases:
        raise ValueError("no matching eval cases found")

    results: list[dict[str, Any]] = []
    prompts_covered: set[str] = set()
    passed_count = 0

    for case in cases:
        case_id = str(case["id"])
        rel_prompt = str(case["prompt"])
        prompts_covered.add(rel_prompt)
        prompt_path = root / rel_prompt
        if not prompt_path.is_file():
            results.append({"id": case_id, "prompt": rel_prompt, "passed": False, "errors": [f"missing prompt file: {rel_prompt}"]})
            continue
        prompt_text = prompt_path.read_text(encoding="utf-8")
        contract_errors = check_prompt_contract(prompt_text, case)
        rendered_prompt, _ = _render_template(prompt_text, case)

        case_errors = list(contract_errors)
        if mode == "live":
            if not agent_cmd:
                raise ValueError("--agent-cmd is required in live mode")
            candidate_output = _invoke_live_agent(agent_cmd, rendered_prompt, case)
        else:
            candidate_output = str(case.get("reference_output") or "")

        grade = grade_output(case, candidate_output)
        if not grade.passed:
            case_errors.extend(f"candidate: {err}" for err in grade.failures)

        neg_outputs = cast(list[str], case.get("regression_failure_outputs") or [])
        neg_checked = 0
        for idx, bad_out in enumerate(neg_outputs):
            neg_checked += 1
            bad_grade = grade_output(case, bad_out)
            if bad_grade.passed:
                case_errors.append(f"regression_failure_outputs[{idx}] unexpectedly passed rubric")

        ok = len(case_errors) == 0
        if ok:
            passed_count += 1
        results.append({
            "id": case_id,
            "prompt": rel_prompt,
            "source_commit": case.get("source_commit"),
            "passed": ok,
            "contract_errors": contract_errors,
            "candidate_grade": asdict(grade),
            "negative_cases_caught": neg_checked,
            "errors": case_errors,
        })

    return {
        "ok": passed_count == len(results),
        "mode": mode,
        "total_cases": len(results),
        "passed": passed_count,
        "failed": len(results) - passed_count,
        "prompts_covered": sorted(prompts_covered),
        "results": results,
    }


def main(argv: Sequence[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description="Run ticket-pilot prompt regression eval suite")
    ap.add_argument("--cases", type=Path, default=DEFAULT_CASES_PATH, help="path to eval cases JSON")
    ap.add_argument("--prompt", help="filter cases by prompt path or case id substring")
    ap.add_argument("--mode", choices=("offline", "live"), default="offline", help="eval execution mode")
    ap.add_argument("--smoke", action="store_true", help="run offline smoke verification over reference & negative cases")
    ap.add_argument("--agent-cmd", help="shell command reading rendered prompt from stdin (for --mode live)")
    ap.add_argument("--json", action="store_true", help="print JSON output")
    args = ap.parse_args(argv)

    mode = "offline" if args.smoke else str(args.mode)
    report = run_evals(
        cases_path=args.cases,
        prompt_filter=args.prompt,
        mode=mode,
        agent_cmd=args.agent_cmd,
    )
    if args.json:
        print(json.dumps(report, ensure_ascii=False, indent=2))
    else:
        status = "PASS" if report["ok"] else "FAIL"
        print(
            f"prompt-evals [{report['mode']}]: {status} "
            f"({report['passed']}/{report['total_cases']} cases, prompts={len(report['prompts_covered'])})"
        )
        for item in cast(list[dict[str, Any]], report["results"]):
            mark = "OK" if item["passed"] else "FAIL"
            print(f"  [{mark}] {item['id']} ({item['prompt']})")
            for err in cast(list[str], item["errors"]):
                print(f"    - {err}")
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
