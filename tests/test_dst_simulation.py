"""Deterministic Simulation Testing (DST) & Record/Replay tests (TOOTHPASTE-308)."""
from __future__ import annotations

import os
import tempfile
import unittest
from dataclasses import replace
from pathlib import Path

import _dst
from ticket_pilot import staging
from ticket_pilot.effects import ReplayMismatchError


class DstDeterminismAndFaultsTest(unittest.TestCase):
    def test_same_seed_produces_100_percent_identical_results(self):
        faults = _dst.FaultProfile(
            network_fail_rate=0.10,
            partial_fail_rate=0.10,
            pr_conflict_rate=0.15,
            agent_crash_rate=0.15,
            agent_timeout_rate=0.05,
            rework_rate=0.15,
            deploy_fail_rate=0.15,
        )
        for seed in (101, 2026, 4242):
            with self.subTest(seed=seed):
                r1 = _dst.DstHarness.run(seed=seed, rounds=32, faults=faults)
                r2 = _dst.DstHarness.run(seed=seed, rounds=32, faults=faults)
                self.assertEqual(r1.failures, [])
                self.assertEqual(r2.failures, [])
                self.assertEqual(r1.final_state_digest, r2.final_state_digest)
                self.assertEqual(r1.round_digests, r2.round_digests)
                self.assertEqual(r1.metrics.to_dict(), r2.metrics.to_dict())
                self.assertEqual(
                    [e.to_dict() for e in r1.trace.recorded_effects],
                    [e.to_dict() for e in r2.trace.recorded_effects],
                )

        # Distinct seeds diverge deterministically
        ra = _dst.DstHarness.run(seed=101, rounds=32, faults=faults)
        rb = _dst.DstHarness.run(seed=2026, rounds=32, faults=faults)
        self.assertNotEqual(ra.final_state_digest, rb.final_state_digest)

    def test_clean_multi_source_lifecycle_end_to_end(self):
        rep = _dst.DstHarness.run(seed=7, rounds=35, faults=_dst.FaultProfile())
        self.assertEqual(rep.failures, [])
        self.assertGreater(rep.metrics.prs_opened, 0)
        self.assertGreater(rep.metrics.prs_merged, 0)
        self.assertGreater(rep.metrics.releases_done, 0)
        self.assertGreater(rep.metrics.worktrees_created, 0)
        self.assertGreater(rep.metrics.worktrees_removed, 0)

    def test_network_failure_injection_recovers_without_invariant_violations(self):
        faults = _dst.FaultProfile(network_fail_rate=0.22)
        rep = _dst.DstHarness.run(seed=308, rounds=35, faults=faults)
        self.assertEqual(rep.failures, [])
        self.assertGreater(rep.metrics.network_failures, 0)
        self.assertGreater(rep.metrics.prs_opened, 0)

    def test_partial_failure_injection_exercises_retries(self):
        faults = _dst.FaultProfile(partial_fail_rate=0.25)
        rep = _dst.DstHarness.run(seed=512, rounds=36, faults=faults)
        self.assertEqual(rep.failures, [])
        self.assertGreater(rep.metrics.partial_failures, 0)
        self.assertGreater(rep.metrics.prs_merged, 0)

    def test_pr_conflict_and_unknown_mergeable_recovery(self):
        faults = _dst.FaultProfile(pr_conflict_rate=0.30)
        rep = _dst.DstHarness.run(seed=777, rounds=36, faults=faults)
        self.assertEqual(rep.failures, [])
        self.assertGreater(rep.metrics.pr_conflicts, 0)
        self.assertGreater(rep.metrics.prs_merged, 0)

    def test_agent_crash_and_timeout_recovery(self):
        faults = _dst.FaultProfile(agent_crash_rate=0.25, agent_timeout_rate=0.15)
        rep = _dst.DstHarness.run(seed=909, rounds=36, faults=faults)
        self.assertEqual(rep.failures, [])
        self.assertGreater(rep.metrics.agent_crashes + rep.metrics.agent_timeouts, 0)
        self.assertGreater(rep.metrics.prs_opened, 0)

    def test_combined_chaos_sweep_across_multiple_seeds(self):
        faults = _dst.FaultProfile(
            network_fail_rate=0.12,
            partial_fail_rate=0.12,
            pr_conflict_rate=0.18,
            agent_crash_rate=0.15,
            agent_timeout_rate=0.08,
            rework_rate=0.20,
            deploy_fail_rate=0.20,
        )
        totals = {"net": 0, "partial": 0, "conflict": 0, "crash": 0, "rework": 0}
        for seed in (11, 22, 33, 44):
            rep = _dst.DstHarness.run(seed=seed, rounds=35, faults=faults)
            self.assertEqual(rep.failures, [], f"seed {seed} failed: {rep.failures}")
            totals["net"] += rep.metrics.network_failures
            totals["partial"] += rep.metrics.partial_failures
            totals["conflict"] += rep.metrics.pr_conflicts
            totals["crash"] += rep.metrics.agent_crashes + rep.metrics.agent_timeouts
            totals["rework"] += rep.metrics.reworks_triggered
        for k, v in totals.items():
            self.assertGreater(v, 0, f"expected fault class {k} to trigger in chaos sweep")


class DstRecordReplayTest(unittest.TestCase):
    def test_save_load_and_replay_chaos_trace(self):
        faults = _dst.FaultProfile(
            network_fail_rate=0.12,
            partial_fail_rate=0.12,
            pr_conflict_rate=0.15,
            agent_crash_rate=0.15,
            agent_timeout_rate=0.08,
            rework_rate=0.15,
            deploy_fail_rate=0.15,
        )
        rep = _dst.DstHarness.run(seed=3080, rounds=30, faults=faults)
        self.assertEqual(rep.failures, [])
        self.assertGreater(len(rep.trace.recorded_effects), 0)

        tmp_dir = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        trace_file = tmp_dir / "chaos_3080.trace.json"
        _dst.save_trace(rep.trace, trace_file)
        loaded = _dst.load_trace(trace_file)

        replayed = _dst.replay_trace(loaded)
        self.assertEqual(replayed.failures, [])
        self.assertEqual(replayed.remaining_effects, 0)
        self.assertEqual(replayed.consumed_effects, len(loaded.recorded_effects))
        self.assertEqual(replayed.rounds_run, rep.rounds_run)
        self.assertEqual(replayed.round_digests, rep.round_digests)
        self.assertEqual(replayed.final_state_digest, rep.final_state_digest)

    def test_failure_seed_record_and_replay_reproduces_exact_failure(self):
        # Inject an invariant assertion that trips mid-simulation so we verify failure-seed recording & replay.
        def fail_once_pr_merges(con, round_idx: int) -> str | None:
            merged = con.execute("SELECT COUNT(*) FROM prs WHERE state='MERGED'").fetchone()[0]
            if merged >= 1:
                return f"synthetic failure triggered at round {round_idx} (merged={merged})"
            return None

        faults = _dst.FaultProfile(network_fail_rate=0.08, pr_conflict_rate=0.10, agent_crash_rate=0.10)
        rep = _dst.DstHarness.run(
            seed=9999,
            rounds=30,
            faults=faults,
            extra_invariants=(fail_once_pr_merges,),
            stop_on_failure=True,
        )
        self.assertEqual(len(rep.failures), 1)
        self.assertIn("synthetic failure triggered at round", rep.failures[0])
        self.assertLess(rep.rounds_run, 30)

        tmp_dir = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        fail_file = tmp_dir / "failure_9999.trace.json"
        _dst.save_trace(rep.trace, fail_file)
        loaded_fail = _dst.load_trace(fail_file)

        replayed = _dst.replay_trace(loaded_fail, extra_invariants=(fail_once_pr_merges,))
        self.assertEqual(replayed.failures, rep.failures)
        self.assertEqual(replayed.rounds_run, rep.rounds_run)
        self.assertEqual(replayed.round_digests, rep.round_digests)
        self.assertEqual(replayed.final_state_digest, rep.final_state_digest)
        self.assertEqual(replayed.remaining_effects, 0)

        # Mutating a recorded effect causes ReplayMismatchError
        bad_effects = list(loaded_fail.recorded_effects)
        bad_effects[0] = replace(bad_effects[0], op="mutated_op")
        bad_trace = replace(loaded_fail, recorded_effects=bad_effects)
        with self.assertRaises(ReplayMismatchError):
            _dst.replay_trace(bad_trace)


# Keep staging/os imports used cleanly
_ = (os.sep, staging.compute_stage)
