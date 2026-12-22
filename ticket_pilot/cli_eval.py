"""CLI subcommand (`tp eval`) for golden-set multi-model benchmarks."""
from __future__ import annotations

import argparse
from collections.abc import Sequence
from contextlib import closing
import json
import sys
from typing import Any, cast

from . import model_eval as ME
from .cli_common import Subparsers
from .storage.db import db


def _parse_candidate_spec(raw: str) -> dict[str, Any]:
    text = raw.strip()
    if not text:
        raise ME.ModelEvalError("빈 candidate 지정이에요")
    parts = text.split(":")
    tool = parts[0].strip()
    model = parts[1].strip() if len(parts) >= 2 and parts[1].strip() not in ("", "default") else ""
    effort = parts[2].strip() if len(parts) >= 3 and parts[2].strip() not in ("", "default") else ""
    ultracode = False
    if len(parts) >= 4:
        flag = parts[3].strip().lower()
        if flag in ("ultracode", "ultra", "true", "1"):
            ultracode = True
        elif flag in ("", "false", "0"):
            ultracode = False
        else:
            raise ME.ModelEvalError(f"알 수 없는 candidate 플래그예요: {parts[3]!r}")
    if len(parts) > 4:
        raise ME.ModelEvalError(f"candidate 형식이 올바르지 않아요: {raw!r} (tool[:model[:effort[:ultracode]]])")
    return {"tool": tool, "model": model, "effort": effort, "ultracode": ultracode}


def _collect_candidates(a: argparse.Namespace) -> list[dict[str, Any]]:
    raw_items: list[Any] = []
    specs = cast(list[str] | None, a.candidate)
    if specs:
        for spec in specs:
            raw_items.append(_parse_candidate_spec(spec))
    raw_json = cast(str | None, a.candidates_json)
    if raw_json:
        try:
            parsed: object = json.loads(raw_json)
        except ValueError as exc:
            raise ME.ModelEvalError(f"--candidates-json 파싱 실패: {exc}") from None
        if not isinstance(parsed, list):
            raise ME.ModelEvalError("--candidates-json은 JSON 배열이어야 해요")
        raw_items.extend(cast(list[Any], parsed))
    return ME.normalize_candidates(raw_items)


def _collect_suites(a: argparse.Namespace) -> list[str]:
    raw = cast(list[str] | None, a.suites)
    if not raw:
        return [str(s["id"]) for s in ME.list_suites() if int(s["case_count"]) > 0]
    out: list[str] = []
    for item in raw:
        for part in item.split(","):
            if part.strip():
                out.append(part.strip())
    return ME.normalize_suites(out)


def cmd_eval(a: argparse.Namespace) -> None:
    op = str(a.op)
    try:
        if op == "suites":
            data = ME.suites_and_catalog(refresh=bool(a.refresh))
            if a.json:
                print(json.dumps(data, ensure_ascii=False, indent=2))
                return
            for s in cast(list[dict[str, Any]], data["suites"]):
                vc = ", ".join(f"{k}={v}" for k, v in sorted(cast(dict[str, int], s["verdict_counts"]).items()))
                vc_note = f" ({vc})" if vc else ""
                print(f"{s['id']:<14} {s['case_count']:>2} cases{vc_note:<26} {s['label']} — {s['description']}")
            cands = cast(dict[str, Any], data["candidates"])
            avail = cast(dict[str, bool], cands["available"])
            models = cast(dict[str, list[dict[str, Any]]], cands["models"])
            print("candidates:")
            for tool in cast(list[str], cands["tools"]):
                mark = "ok" if avail.get(tool) else "missing"
                m_ids = ", ".join(str(m.get("id") or "") for m in models.get(tool, [])[:6])
                print(f"  {tool:<8} [{mark}] {m_ids or '(no catalog models)'}")
            return

        if op == "extract":
            with closing(db()) as con:
                drafts = ME.extract_review_cases_from_db(
                    con,
                    repo=cast(str | None, a.repo),
                    verdict=cast(str | None, a.verdict),
                    limit=int(a.limit),
                )
            if a.json:
                print(json.dumps({"cases": drafts}, ensure_ascii=False, indent=2))
            else:
                for d in drafts:
                    rubric = cast(dict[str, Any], d["rubric"])
                    print(f"{d['id']:<26} {rubric.get('verdict', '-'):<8} {d['description']}")
                print(f"({len(drafts)} draft cases)")
            return

        if op == "worker":
            with closing(db()) as con:
                ME.run_benchmark(
                    con,
                    int(a.run_id),
                    timeout_s=max(1, int(a.timeout)),
                    install_signal=True,
                )
            return

        with closing(db()) as con:
            if op == "run":
                timeout_s = int(a.timeout)
                if timeout_s < 1:
                    raise ME.ModelEvalError("--timeout은 1초 이상이어야 해요")
                suites = _collect_suites(a)
                candidates = _collect_candidates(a)
                if a.detach:
                    run = ME.start_run(
                        con,
                        suites=suites,
                        candidates=candidates,
                        created_by="cli",
                        timeout_s=timeout_s,
                        spawn=True,
                    )
                    if a.json:
                        print(json.dumps({"run": run}, ensure_ascii=False, indent=2))
                    else:
                        print(f"started model-eval #{run['id']} (pid={run['pid']}, tasks={run['total_tasks']})")
                    return
                run = ME.create_run(con, suites=suites, candidates=candidates, created_by="cli")
                detail = ME.run_benchmark(con, int(run["id"]), timeout_s=timeout_s)
                if a.json:
                    print(json.dumps(detail, ensure_ascii=False, indent=2))
                else:
                    print(ME.format_summary_table(detail))
            elif op == "runs":
                runs = ME.list_runs(con, limit=int(a.limit))
                if a.json:
                    print(json.dumps({"runs": runs}, ensure_ascii=False, indent=2))
                    return
                for r in runs:
                    best = f"{float(r['best_score']):.1f}" if isinstance(r.get("best_score"), (int, float)) else "-"
                    print(
                        f"#{r['id']:<4} {r['status']:<8} {r['completed_tasks']}/{r['total_tasks']:<6} "
                        f"best={best:<5} suites={','.join(cast(Sequence[str], r['suites']))} {r['started_at']}"
                    )
                print(f"({len(runs)})")
            elif op == "show":
                detail = ME.get_run_detail(con, int(a.id))
                if a.json:
                    print(json.dumps(detail, ensure_ascii=False, indent=2))
                else:
                    print(ME.format_summary_table(detail))
            elif op == "stop":
                run = ME.stop_run(con, int(a.id))
                if a.json:
                    print(json.dumps({"run": run}, ensure_ascii=False, indent=2))
                else:
                    print(f"model-eval #{run['id']}: {run['status']}")
    except ME.ModelEvalError as exc:
        print(str(exc), file=sys.stderr)
        sys.exit(1)


def register(sp: Subparsers) -> None:
    ev = sp.add_parser("eval", help="run golden-set multi-model benchmarks (suites, run, runs, show, stop, extract)")
    esp = ev.add_subparsers(dest="op", required=True)

    es = esp.add_parser("suites", help="list available golden-set suites and candidate model catalog")
    es.add_argument("--refresh", action="store_true", help="refresh model catalog cache")
    es.add_argument("--json", action="store_true")
    es.set_defaults(fn=cmd_eval)

    er = esp.add_parser("run", help="run a multi-model benchmark over selected suites")
    er.add_argument(
        "--candidate",
        "-c",
        action="append",
        help="candidate spec tool[:model[:effort[:ultracode]]] (repeatable)",
    )
    er.add_argument("--candidates-json", help="JSON array of {tool, model, effort, ultracode}")
    er.add_argument("--suites", nargs="+", help="suite IDs (review, work_brief, gardener); default: all")
    er.add_argument("--timeout", type=int, default=ME.DEFAULT_CASE_TIMEOUT_S, help="per-case timeout in seconds")
    er.add_argument("--async", dest="detach", action="store_true", help="run detached in background")
    er.add_argument("--json", action="store_true")
    er.set_defaults(fn=cmd_eval)

    el = esp.add_parser("runs", help="list recent benchmark runs")
    el.add_argument("--limit", type=int, default=20)
    el.add_argument("--json", action="store_true")
    el.set_defaults(fn=cmd_eval)

    esh = esp.add_parser("show", help="show benchmark summary and scores for a run")
    esh.add_argument("--id", type=int, required=True)
    esh.add_argument("--json", action="store_true")
    esh.set_defaults(fn=cmd_eval)

    est = esp.add_parser("stop", help="stop a running benchmark")
    est.add_argument("--id", type=int, required=True)
    est.add_argument("--json", action="store_true")
    est.set_defaults(fn=cmd_eval)

    ex = esp.add_parser("extract", help="extract draft golden review cases from DB reviews/review_findings")
    ex.add_argument("--repo")
    ex.add_argument("--verdict", choices=("approve", "changes"))
    ex.add_argument("--limit", type=int, default=20)
    ex.add_argument("--json", action="store_true")
    ex.set_defaults(fn=cmd_eval)

    ew = esp.add_parser("worker", help=argparse.SUPPRESS)
    ew.add_argument("--run-id", type=int, required=True)
    ew.add_argument("--timeout", type=int, default=ME.DEFAULT_CASE_TIMEOUT_S)
    ew.set_defaults(fn=cmd_eval)
