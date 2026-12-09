"""Property-based and golden tests for config_validation and routine_schedule (TOOTHPASTE-307)."""
from __future__ import annotations

import copy
import json
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path
from unittest import mock
from zoneinfo import ZoneInfo

from _prop import assume, assert_golden_json, booleans, forall, integers, lists, sampled_from
from ticket_pilot import config_schema, config_validation, routine_schedule
from ticket_pilot.storage import config_io

GOLDEN_DIR = Path(__file__).resolve().parent / "golden"

_FAKE_MODELS = {
    "codex": [{"id": "gpt-5", "name": "GPT-5", "efforts": ["low", "medium", "high"], "default_effort": "medium"}],
    "claude": [{"id": "opus", "name": "Opus", "efforts": ["low", "medium", "high", "xhigh", "max"], "default_effort": None}],
    "agy": [],
}


def _baseline_doc(repo_path: str = "/tmp/repo-a") -> dict[str, object]:
    st = copy.deepcopy(config_io.DEFAULT_SETTINGS)
    st["skills"] = {"bundled": ["pstack"]}
    st["deploy"] = {
        "deploy_timeout_min": 45,
        "repos": {
            "app": {
                "modes": ["staging", "direct"],
                "merge": "merge",
                "train": True,
                "staging": {"branch": "staging"},
                "prod": {"branch": "main", "workflow": "deploy.yml"},
            }
        },
    }
    pm = {
        "repos": {
            "app": {
                "path": repo_path,
                "github": "owner/app",
                "checks": [{"name": "unit", "cmd": "python3 -m unittest"}],
                "ci": False,
            }
        },
        "projects": [
            {
                "id": "proj-a",
                "name": "Project A",
                "source": "asana",
                "asana_gid": "123456",
                "repos": [{"repo": "app", "role": "app", "default": True}],
            }
        ],
        "hidden_projects": {},
    }
    return {"settings": st, "project_map": pm}


def _validate(doc: dict[str, object], old: dict[str, object] | None = None) -> list[str]:
    if old is None:
        old = {
            "settings": {},
            "project_map": {
                "repos": {
                    k: {"path": v.get("path")}
                    for k, v in doc["project_map"]["repos"].items()  # type: ignore[index]
                    if isinstance(v, dict)
                },
                "projects": [],
            },
        }
    with mock.patch.object(config_validation.skills, "available_bundled_packs", return_value=["pstack"]):
        return config_validation.validate(
            doc,
            old=old,
            con=None,
            models_loader=lambda: _FAKE_MODELS,
        )


class ConfigValidationPropertyAndGoldenTest(unittest.TestCase):
    def test_baseline_doc_is_valid_and_validate_is_pure(self) -> None:
        doc = _baseline_doc()
        snap = copy.deepcopy(doc)
        self.assertEqual(_validate(doc), [])
        self.assertEqual(doc, snap)

    @forall(
        integers(-5, 30),
        integers(1020, 65540),
        integers(-2, 1450),
        integers(-1, 25),
        integers(0, 12),
        integers(5, 1450),
        integers(5, 10090),
        integers(0, 250),
        examples=120,
    )
    def test_integer_bounds_exactness(
        self,
        max_runs: int,
        port: int,
        agent_min: int,
        rework_rounds: int,
        max_parallel: int,
        window_min: int,
        check_min: int,
        deploy_tmo: int,
    ) -> None:
        doc = _baseline_doc()
        st = doc["settings"]  # type: ignore[assignment]
        st["max_active_runs"] = max_runs
        st["dashboard_port"] = port
        st["agent_max_min"] = agent_min
        st["review"]["max_rework_rounds"] = rework_rounds
        st["check"]["max_parallel"] = max_parallel
        st["release"]["window_min"] = window_min
        st["update"]["check_min"] = check_min
        st["deploy"]["deploy_timeout_min"] = deploy_tmo

        errs = _validate(doc)
        all_ok = (
            1 <= max_runs <= 10
            and 1024 <= port <= 65535
            and 0 <= agent_min <= 1440
            and 0 <= rework_rounds <= 20
            and 1 <= max_parallel <= 8
            and 10 <= window_min <= 1440
            and 10 <= check_min <= 10080
            and 5 <= deploy_tmo <= 240
        )
        if all_ok:
            self.assertEqual(errs, [])
        else:
            self.assertTrue(len(errs) >= 1)

    @forall(
        sampled_from(("max_active_runs", "dashboard_port", "agent_max_min")),
        booleans(),
        examples=40,
    )
    def test_booleans_rejected_for_integer_settings(self, key: str, flag: bool) -> None:
        doc = _baseline_doc()
        doc["settings"][key] = flag  # type: ignore[index]
        errs = _validate(doc)
        self.assertTrue(any(f"global.{key}" in e for e in errs), errs)

    @forall(
        sampled_from(("codex", "claude", "agy")),
        sampled_from((None, "codex", "claude", "agy")),
        booleans(),
        sampled_from((None, "low", "medium", "high", "xhigh", "max", "ultra")),
        examples=100,
    )
    def test_agent_ultracode_and_effort_invariants(
        self,
        global_tool: str,
        role_tool: str | None,
        ultracode: bool,
        effort: str | None,
    ) -> None:
        doc = _baseline_doc()
        st = doc["settings"]  # type: ignore[assignment]
        st["agent"] = global_tool
        st["agents"] = {"work": {"tool": role_tool, "ultracode": ultracode, "effort": effort}}
        eff_tool = role_tool or global_tool
        errs = _validate(doc)
        expected_ok = (
            (not ultracode or eff_tool == "claude")
            and (effort is None or effort in config_schema.AGENT_EFFORTS[eff_tool])
        )
        if expected_ok:
            self.assertEqual(errs, [], errs)
        else:
            self.assertTrue(errs)

    @forall(
        lists(sampled_from(("staging", "direct", "promote", "all")), min_size=1, max_size=4, unique=True),
        booleans(),
        booleans(),
        booleans(),
        examples=80,
    )
    def test_deploy_staging_requirement_invariant(
        self,
        modes: list[str],
        has_staging: bool,
        train: bool,
        pr_into_staging: bool,
    ) -> None:
        doc = _baseline_doc()
        dep = doc["settings"]["deploy"]["repos"]["app"]  # type: ignore[index]
        dep["modes"] = modes
        dep["train"] = train
        dep["pr_into_staging"] = pr_into_staging
        if has_staging:
            dep["staging"] = {"branch": "staging"}
        else:
            dep.pop("staging", None)
        errs = _validate(doc)
        needs_staging = train or pr_into_staging or bool(set(modes) & {"staging", "promote", "all"})
        if needs_staging and not has_staging:
            self.assertTrue(any("repo.app.deploy.staging" in e for e in errs), errs)
        else:
            self.assertEqual(errs, [], errs)

    @forall(booleans(), booleans(), examples=40)
    def test_ci_vs_local_checks_mutual_exclusion(self, ci: bool, check_off: bool) -> None:
        doc = _baseline_doc()
        repo = doc["project_map"]["repos"]["app"]  # type: ignore[index]
        repo["ci"] = ci
        repo["checks"] = [{"name": "unit", "cmd": "python3 -m unittest", "off": check_off}]
        errs = _validate(doc)
        if ci and not check_off:
            self.assertTrue(any("repo.app.ci" in e for e in errs), errs)
        else:
            self.assertEqual(errs, [], errs)

    def test_config_validation_golden(self) -> None:
        scenarios: list[tuple[str, dict[str, object]]] = []

        valid_doc = _baseline_doc()
        scenarios.append(("valid_baseline", valid_doc))

        bad_port = _baseline_doc()
        bad_port["settings"]["dashboard_port"] = 80  # type: ignore[index]
        scenarios.append(("invalid_port_below_1024", bad_port))

        bad_bool_int = _baseline_doc()
        bad_bool_int["settings"]["max_active_runs"] = True  # type: ignore[index]
        scenarios.append(("invalid_bool_as_int", bad_bool_int))

        bad_ultracode = _baseline_doc()
        bad_ultracode["settings"]["agent"] = "codex"  # type: ignore[index]
        bad_ultracode["settings"]["agents"] = {"work": {"ultracode": True}}  # type: ignore[index]
        scenarios.append(("invalid_ultracode_on_codex", bad_ultracode))

        bad_ci_checks = _baseline_doc()
        bad_ci_checks["project_map"]["repos"]["app"]["ci"] = True  # type: ignore[index]
        scenarios.append(("invalid_ci_and_active_checks", bad_ci_checks))

        bad_deploy_staging = _baseline_doc()
        dep = bad_deploy_staging["settings"]["deploy"]["repos"]["app"]  # type: ignore[index]
        dep.pop("staging", None)
        dep["modes"] = ["promote"]
        dep["train"] = False
        scenarios.append(("invalid_promote_without_staging", bad_deploy_staging))

        bad_dup_proj = _baseline_doc()
        bad_dup_proj["project_map"]["projects"].append(  # type: ignore[index]
            {
                "id": "proj-a",
                "name": "Dup",
                "source": "asana",
                "asana_gid": "123456",
                "repos": [{"repo": "app", "role": "app", "default": True}],
            }
        )
        scenarios.append(("invalid_duplicate_project_and_asana_gid", bad_dup_proj))

        bad_unsorted_id = _baseline_doc()
        bad_unsorted_id["project_map"]["projects"][0]["id"] = "unsorted"  # type: ignore[index]
        scenarios.append(("invalid_reserved_unsorted_project_id", bad_unsorted_id))

        actual = {name: _validate(doc) for name, doc in scenarios}
        assert_golden_json(self, GOLDEN_DIR / "config_validation.json", actual)


class RoutineSchedulePropertyAndGoldenTest(unittest.TestCase):
    @forall(
        integers(1, routine_schedule.MAX_INTERVAL_MIN),
        integers(0, 86_400),
        sampled_from(("UTC", "Asia/Seoul", "America/New_York", "America/Los_Angeles")),
        examples=100,
    )
    def test_interval_exact_monotonicity(self, every_min: int, offset_s: int, tz_name: str) -> None:
        after = datetime(2026, 3, 7, 0, 0, 0, tzinfo=timezone.utc) + timedelta(seconds=offset_s)
        nxt_iso = routine_schedule.compute_next_run("interval", {"every_min": every_min}, tz_name=tz_name, after=after)
        nxt_dt = datetime.fromisoformat(nxt_iso)
        self.assertEqual(nxt_dt.tzinfo, timezone.utc)
        self.assertGreater(nxt_dt, after)
        self.assertEqual(nxt_dt - after, timedelta(minutes=every_min))

        # JSON string spec produces the exact same canonical result and validate_schedule is idempotent.
        kind, clean = routine_schedule.validate_schedule("interval", json.dumps({"every_min": every_min}))
        self.assertEqual((kind, clean), ("interval", {"every_min": every_min}))
        self.assertEqual(routine_schedule.validate_schedule(kind, clean), (kind, clean))

    @forall(
        integers(0, 23),
        integers(0, 59),
        integers(0, 48 * 3600),
        sampled_from(("UTC", "Asia/Seoul", "America/New_York", "America/Los_Angeles")),
        examples=120,
    )
    def test_daily_wall_clock_and_strict_monotonicity_across_dst(
        self,
        hour: int,
        minute: int,
        offset_s: int,
        tz_name: str,
    ) -> None:
        # Anchor right around US/EU spring-forward DST window in March 2026.
        after = datetime(2026, 3, 8, 5, 0, 0, tzinfo=timezone.utc) + timedelta(seconds=offset_s)
        nxt_iso = routine_schedule.compute_next_run(
            "daily",
            {"hour": hour, "minute": minute},
            tz_name=tz_name,
            after=after,
        )
        nxt_dt = datetime.fromisoformat(nxt_iso)
        self.assertGreater(nxt_dt, after)
        self.assertLessEqual(nxt_dt - after, timedelta(hours=49))
        local_nxt = nxt_dt.astimezone(ZoneInfo(tz_name))
        self.assertEqual((local_nxt.hour, local_nxt.minute), (hour, minute))

    @forall(
        lists(integers(0, 6), min_size=1, max_size=4, unique=False),
        integers(0, 23),
        integers(0, 59),
        integers(0, 7 * 86_400),
        sampled_from(("UTC", "Asia/Seoul", "America/New_York")),
        examples=100,
    )
    def test_weekly_days_dedup_normalization_and_match(
        self,
        days: list[int],
        hour: int,
        minute: int,
        offset_s: int,
        tz_name: str,
    ) -> None:
        kind, clean = routine_schedule.validate_schedule("weekly", {"days": days, "hour": hour, "minute": minute})
        self.assertEqual(kind, "weekly")
        self.assertEqual(clean["days"], sorted(set(days)))

        after = datetime(2026, 10, 30, 0, 0, 0, tzinfo=timezone.utc) + timedelta(seconds=offset_s)
        nxt_dt = datetime.fromisoformat(
            routine_schedule.compute_next_run("weekly", clean, tz_name=tz_name, after=after)
        )
        self.assertGreater(nxt_dt, after)
        self.assertLessEqual(nxt_dt - after, timedelta(days=8))
        local_nxt = nxt_dt.astimezone(ZoneInfo(tz_name))
        sunday_dow = (local_nxt.weekday() + 1) % 7
        self.assertIn(sunday_dow, clean["days"])
        self.assertEqual((local_nxt.hour, local_nxt.minute), (hour, minute))

    @forall(
        integers(0, 59),
        integers(0, 23),
        sampled_from((0, 7)),
        integers(0, 14 * 86_400),
        examples=90,
    )
    def test_cron_sunday_0_and_7_equivalence_and_chaining(
        self,
        minute: int,
        hour: int,
        sunday_num: int,
        offset_s: int,
    ) -> None:
        after = datetime(2026, 12, 1, 0, 0, 0, tzinfo=timezone.utc) + timedelta(seconds=offset_s)
        expr_0 = f"{minute} {hour} * * 0"
        expr_var = f"{minute} {hour} * * {sunday_num}"
        nxt_0 = routine_schedule.compute_next_run("cron", {"expr": expr_0}, tz_name="Asia/Seoul", after=after)
        nxt_var = routine_schedule.compute_next_run("cron", {"expr": expr_var}, tz_name="Asia/Seoul", after=after)
        self.assertEqual(nxt_0, nxt_var)

        # Sequential chaining produces strictly increasing timestamps on Sundays at (hour, minute).
        nxt2 = routine_schedule.compute_next_run("cron", {"expr": expr_var}, tz_name="Asia/Seoul", after=nxt_var)
        dt1 = datetime.fromisoformat(nxt_var)
        dt2 = datetime.fromisoformat(nxt2)
        self.assertGreater(dt1, after)
        self.assertGreater(dt2, dt1)
        self.assertEqual(dt2 - dt1, timedelta(days=7))

    @forall(
        sampled_from(("0 0 30 2 *", "0 0 31 4 *", "0 0 31 6 *", "0 0 31 9 *", "0 0 31 11 *")),
        examples=20,
    )
    def test_cron_impossible_month_day_rejected(self, expr: str) -> None:
        assume(bool(expr))
        with self.assertRaises(routine_schedule.RoutineError):
            routine_schedule.validate_schedule("cron", {"expr": expr})

    def test_routine_schedule_golden(self) -> None:
        cases = [
            ("interval_60m", "interval", {"every_min": 60}, "Asia/Seoul", "2026-12-09T00:00:00+00:00"),
            ("daily_before_wall_time", "daily", {"hour": 9, "minute": 30}, "Asia/Seoul", "2026-12-09T00:00:00+00:00"),
            ("daily_after_wall_time", "daily", {"hour": 8, "minute": 0}, "Asia/Seoul", "2026-12-09T00:00:00+00:00"),
            ("daily_dst_spring_skip_gap", "daily", {"hour": 2, "minute": 30}, "America/New_York", "2026-03-08T06:00:00+00:00"),
            ("daily_dst_fall_back_fold", "daily", {"hour": 1, "minute": 30}, "America/New_York", "2026-11-01T05:15:00+00:00"),
            ("weekly_multi_day", "weekly", {"days": [5, 1, 1], "hour": 10, "minute": 0}, "Asia/Seoul", "2026-12-09T00:00:00+00:00"),
            ("cron_sunday_7_alias", "cron", {"expr": "15 14 * * 7"}, "Asia/Seoul", "2026-12-09T00:00:00+00:00"),
            ("cron_dom_or_dow_semantics", "cron", {"expr": "0 12 15 * 1"}, "UTC", "2026-12-09T00:00:00+00:00"),
            ("cron_leap_day_feb_29", "cron", {"expr": "0 0 29 2 *"}, "UTC", "2026-03-01T00:00:00+00:00"),
            ("cron_year_rollover", "cron", {"expr": "0 0 1 1 *"}, "Asia/Seoul", "2026-12-31T14:59:00+00:00"),
        ]
        results: dict[str, object] = {}
        for name, kind, spec, tz_name, after in cases:
            norm_kind, norm_spec = routine_schedule.validate_schedule(kind, spec)
            nxt = routine_schedule.compute_next_run(norm_kind, norm_spec, tz_name=tz_name, after=after)
            results[name] = {"kind": norm_kind, "spec": norm_spec, "next_run": nxt}

        error_cases = [
            ("err_bad_kind", "hourly", {"every_min": 5}, "Asia/Seoul"),
            ("err_interval_zero", "interval", {"every_min": 0}, "Asia/Seoul"),
            ("err_daily_hour_24", "daily", {"hour": 24, "minute": 0}, "Asia/Seoul"),
            ("err_weekly_empty_days", "weekly", {"days": [], "hour": 9, "minute": 0}, "Asia/Seoul"),
            ("err_cron_feb_30", "cron", {"expr": "0 0 30 2 *"}, "UTC"),
            ("err_bad_timezone", "daily", {"hour": 9, "minute": 0}, "Mars/Olympus"),
        ]
        for name, kind, spec, tz_name in error_cases:
            try:
                routine_schedule.compute_next_run(kind, spec, tz_name=tz_name, after="2026-12-09T00:00:00+00:00")
            except routine_schedule.RoutineError as exc:
                results[name] = {"error_status": exc.status, "error": str(exc)}
            else:
                self.fail(f"Expected RoutineError for {name}")

        assert_golden_json(self, GOLDEN_DIR / "routine_schedule.json", results)


if __name__ == "__main__":
    unittest.main()
