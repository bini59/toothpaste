import json
import os
from pathlib import Path
import re
import subprocess
from subprocess import CompletedProcess, TimeoutExpired
import tempfile
import textwrap
import tomllib
import unittest
from unittest.mock import Mock, patch

from ticket_pilot import deploy, release
from ticket_pilot.release_checks import AwaitingTests, merge_deployment_pr, require_main_protection, verify

ROOT = Path(__file__).resolve().parent.parent


REPO = "bini59/toothpaste"
BASE, HEAD, TESTED, MERGED, TREE = (digit * 40 for digit in "abcde")
ADVANCED = "f" * 40
PR_URL = f"https://github.com/{REPO}/pull/54"
PASSED = {"status": "completed", "conclusion": "success"}
JOBS = ["oss-check", "unit (ubuntu-latest)", "unit (macos-latest)", "docker", "mode", "deployment-tests-passed"]
STRICT_PROTECTION = {
    "isAdminEnforced": True, "requiresApprovingReviews": True, "requiresStatusChecks": True,
    "requiresStrictStatusChecks": True, "bypassPullRequestAllowances": {"totalCount": 0},
    "requiredStatusChecks": [{"context": "deployment-tests-passed", "app": {"slug": "github-actions"}}],
}


def protection_result(rule):
    data = {"data": {"repository": {"ref": {"branchProtectionRule": rule}}}}
    return CompletedProcess([], 0, json.dumps(data), "")


class MainProtectionTest(unittest.TestCase):
    def test_requires_the_actions_check_without_bypass(self):
        rule = STRICT_PROTECTION
        for configured in (rule, None, dict(rule, isAdminEnforced=False), dict(rule, requiresApprovingReviews=False),
                           dict(rule, requiresStatusChecks=False), dict(rule, requiresStrictStatusChecks=False),
                           dict(rule, requiredStatusChecks=[]), dict(rule, bypassPullRequestAllowances={"totalCount": 1}),
                           dict(rule, requiredStatusChecks=[{"context": "deployment-tests-passed", "app": None}])):
            with self.subTest(rule=configured), patch("ticket_pilot.proc.run", return_value=protection_result(configured)) as run:
                if configured is rule:
                    require_main_protection()
                else:
                    with self.assertRaisesRegex(AwaitingTests, "main branch protection"):
                        require_main_protection()
                self.assertEqual(run.call_args.args[0][:3], ["gh", "api", "graphql"])
                self.assertIn('ref(qualifiedName: "refs/heads/main")', run.call_args.args[0][4])
                self.assertIn("requiresStrictStatusChecks", run.call_args.args[0][4])


class ReleaseFixture(unittest.TestCase):
    def setUp(self):
        self.pr = {
            "number": 54, "merged": True, "merged_at": "2024-09-01T12:00:00Z", "merge_commit_sha": MERGED,
            "head": {"ref": "staging", "sha": HEAD, "repo": {"full_name": REPO}},
            "base": {"ref": "main", "sha": BASE, "repo": {"full_name": REPO}},
        }
        self.event = {"action": "closed", "pull_request": self.pr}
        self.run = {
            **PASSED, "id": 701, "run_number": 42, "event": "pull_request", "head_branch": "staging",
            "head_sha": HEAD, "head_repository": {"full_name": REPO}, "pull_requests": [],
            "display_title": f"test PR #54 at {TESTED}", "updated_at": "2024-09-01T11:59:00Z",
        }
        self.runs = [self.run]
        self.jobs = [dict(PASSED, name=name, run_attempt=1) for name in JOBS]
        self.tested = {"parents": [{"sha": BASE}, {"sha": HEAD}], "tree": {"sha": TREE}}
        self.merged = {"tree": {"sha": TREE}}
        self.comparison = {"status": "ahead"}
        self.responses = {
            "pulls/54": dict(self.pr, state="open", merged=False, merge_commit_sha=TESTED, draft=False, mergeable=True),
            f"actions/workflows/test.yml/runs?event=pull_request&branch=staging&head_sha={HEAD}&per_page=100":
                [{"workflow_runs": self.runs}],
            "actions/runs/701/jobs?filter=all&per_page=100": [{"jobs": self.jobs}],
            f"git/commits/{HEAD}": {"tree": {"sha": TREE}},
            f"git/commits/{TESTED}": self.tested,
            f"git/commits/{MERGED}": self.merged,
            f"compare/{MERGED}...main?per_page=1": self.comparison,
        }
        api = patch("ticket_pilot.release_checks.gh_api", self.mock_api)
        api.start()
        self.addCleanup(api.stop)
        self.host_env = {"GH_TOKEN": "test-fixture"}
        auth = patch("ticket_pilot.integrations.github.gh_env", return_value=self.host_env)
        auth.start()
        self.addCleanup(auth.stop)
        run = patch("ticket_pilot.proc.run", side_effect=AssertionError("Unexpected GitHub mutation"))
        run.start()
        self.addCleanup(run.stop)

    def mock_api(self, endpoint, *, paginate=False, env=None):
        if env is not None or "/pulls/" in endpoint:
            self.assertIs(env, self.host_env)
        self.assertTrue(endpoint.startswith(f"repos/{REPO}/"))
        response = self.responses[endpoint.removeprefix(f"repos/{REPO}/")]
        self.assertEqual(paginate, isinstance(response, list))
        return response


class VerifyReleaseTest(ReleaseFixture):
    def test_publishes_actual_main_commit_after_success(self):
        self.assertEqual(verify(self.event, REPO), MERGED)

    def test_rejects_fork_named_staging(self):
        self.pr["head"]["repo"]["full_name"] = "fork/toothpaste"
        with self.assertRaisesRegex(ValueError, "same-repository"):
            verify(self.event, REPO)

    def test_rejects_unmerged_pr_and_direct_push(self):
        self.pr["merged"] = False
        for event in (self.event, {"ref": "refs/heads/main", "after": MERGED}):
            with self.subTest(event=event), self.assertRaisesRegex(ValueError, "merged pull request"):
                verify(event, REPO)

    def test_rejects_missing_or_unrelated_test_results(self):
        for runs in (
            [],
            [dict(self.run, head_sha=BASE)],
            [dict(self.run, head_repository={"full_name": "fork/toothpaste"})],
            [dict(self.run, event="push")],
            [dict(self.run, display_title=f"test PR #53 at {TESTED}")],
        ):
            self.runs[:] = runs
            with self.subTest(runs=runs), self.assertRaisesRegex(ValueError, "no test run"):
                verify(self.event, REPO)

    def test_does_not_fall_back_to_older_success(self):
        self.runs.append(dict(self.run, id=702, run_number=43, conclusion="failure"))
        with self.assertRaisesRegex(ValueError, "702 did not succeed"):
            verify(self.event, REPO)

    def test_ignores_skipped_metadata_edit_after_success(self):
        self.runs.append(dict(self.run, id=702, run_number=43, display_title="PR metadata edited"))
        self.assertEqual(verify(self.event, REPO), MERGED)

    def test_rejects_pending_or_late_test_results(self):
        for result, reason in (
            ({"status": "in_progress"}, "still pending"),
            ({"updated_at": "2024-09-01T12:00:01Z"}, "before the merge"),
        ):
            with self.subTest(result=result), self.assertRaisesRegex(ValueError, reason):
                self.runs[:] = [dict(self.run, **result)]
                verify(self.event, REPO)

    def test_rejects_missing_and_skipped_jobs(self):
        self.jobs.pop()
        with self.assertRaisesRegex(ValueError, "required job"):
            verify(self.event, REPO)
        self.jobs.append(dict(PASSED, conclusion="skipped", name="deployment-tests-passed", run_attempt=1))
        with self.assertRaisesRegex(ValueError, "required job"):
            verify(self.event, REPO)
        self.jobs[-1] = dict(self.jobs[-1], conclusion="success")
        self.jobs.remove(next(job for job in self.jobs if job["name"] == "unit (macos-latest)"))
        with self.assertRaisesRegex(ValueError, "required job"):
            verify(self.event, REPO)

    def test_uses_latest_attempt_of_each_job(self):
        previous = self.jobs.pop()
        self.jobs.extend([
            dict(previous, run_attempt=2, conclusion="success"),
            dict(previous, conclusion="failure"),
        ])
        self.assertEqual(verify(self.event, REPO), MERGED)

    def test_rejects_stale_tested_tree(self):
        self.merged["tree"]["sha"] = "f" * 40
        with self.assertRaisesRegex(ValueError, "merged contents"):
            verify(self.event, REPO)

    def test_rejects_commit_outside_main(self):
        self.comparison["status"] = "diverged"
        with self.assertRaisesRegex(ValueError, "not in main"):
            verify(self.event, REPO)


class HostMergeTest(ReleaseFixture):
    def setUp(self):
        super().setUp()
        self.open_pr = self.responses["pulls/54"]
        protection = patch("ticket_pilot.release_checks.require_main_protection", autospec=True)
        self.require_protection = protection.start()
        self.addCleanup(protection.stop)

    def github_merge(self, command, *, timeout, check):
        self.assertEqual(command, ["gh", "api", "--method", "PUT", f"repos/{REPO}/pulls/54/merge",
                                   "-f", f"sha={HEAD}", "-f", "merge_method=merge"])
        self.assertFalse(check)
        self.responses["pulls/54"] = dict(self.pr, state="closed")
        return CompletedProcess(command, 0, json.dumps({"merged": True, "sha": MERGED}), "")

    def test_host_merges_the_tested_head_and_returns_the_actual_merge_sha(self):
        with patch("ticket_pilot.proc.run", side_effect=self.github_merge) as mutation:
            self.assertEqual(merge_deployment_pr(REPO, 54, base="main", method="merge"), MERGED)
        self.require_protection.assert_called_once()
        mutation.assert_called_once()
        self.assertEqual(verify(self.event, REPO), MERGED)

    def test_host_waits_for_protection_before_attempting_merge(self):
        self.require_protection.side_effect = AwaitingTests("Waiting for main branch protection")
        with patch("ticket_pilot.proc.run") as mutation, self.assertRaisesRegex(AwaitingTests, "main branch protection"):
            merge_deployment_pr(REPO, 54, base="main", method="merge")
        mutation.assert_not_called()

    def test_host_fails_closed_if_github_refuses_the_merge_with_both_tips_current(self):
        result = CompletedProcess([], 1, "", "gh: update rejected by repository rules")
        with patch("ticket_pilot.proc.run", return_value=result) as mutation:
            with self.assertRaisesRegex(RuntimeError, "update rejected by repository rules"):
                merge_deployment_pr(REPO, 54, base="main", method="merge")
        mutation.assert_called_once()
        self.assertIs(self.responses["pulls/54"], self.open_pr)

    def test_host_refuses_fork_release_pr_and_leaves_other_repositories_to_the_caller(self):
        self.responses["pulls/54"]["head"] = {"ref": "staging", "repo": {"full_name": "fork/toothpaste"}}
        with patch("ticket_pilot.proc.run") as mutation:
            with self.assertRaisesRegex(ValueError, "same-repository"):
                merge_deployment_pr(REPO, 54, base="main", method="merge")
            self.assertIsNone(merge_deployment_pr("other/repo", 54, base="main", method="merge"))
        mutation.assert_not_called()

    def test_host_waits_for_new_or_missing_test_run(self):
        self.runs.clear()
        with self.assertRaises(AwaitingTests):
            merge_deployment_pr(REPO, 54, base="main", method="merge")
        self.runs.append(dict(self.run, status="queued", conclusion=None))
        with self.assertRaises(AwaitingTests):
            merge_deployment_pr(REPO, 54, base="main", method="merge")

    def test_host_waits_when_main_changes_the_candidate(self):
        self.responses["pulls/54"]["merge_commit_sha"] = MERGED
        with self.assertRaisesRegex(AwaitingTests, "current merge commit"):
            merge_deployment_pr(REPO, 54, base="main", method="merge")

    def test_host_waits_if_pr_candidate_has_stale_parents(self):
        self.responses["pulls/54"]["base"] = dict(self.pr["base"], sha=ADVANCED)
        with self.assertRaisesRegex(AwaitingTests, "current base and head"):
            merge_deployment_pr(REPO, 54, base="main", method="merge")

    def test_host_waits_for_staging_to_include_main(self):
        self.open_pr["mergeable_state"] = "behind"
        self.runs.clear()
        with self.assertRaisesRegex(AwaitingTests, "staging needs to be updated"):
            merge_deployment_pr(REPO, 54, base="main", method="merge")
        self.require_protection.assert_not_called()

    def test_host_waits_if_the_tested_tree_differs_from_staging(self):
        self.responses[f"git/commits/{HEAD}"]["tree"]["sha"] = ADVANCED
        with self.assertRaisesRegex(AwaitingTests, "staging needs to be updated"):
            merge_deployment_pr(REPO, 54, base="main", method="merge")
        self.require_protection.assert_not_called()

    def dashboard_merge(self, **pr_fields):
        info = {"state": "OPEN", "baseRefName": "main", "number": 54, "mergeable": "MERGEABLE",
                "headRefName": "staging", "isCrossRepository": False, "isDraft": False,
                "statusCheckRollup": [], **pr_fields}
        rel = {"id": 1, "github": REPO, "repo": "toothpaste", "reason": None, "ticket_gid": None}
        state = {"pr": PR_URL, "into": "main", "method": "merge", "since": "2099-01-01T00:00:00+00:00"}
        save = Mock()
        with patch.multiple(
            deploy, gh_json=Mock(return_value=info), _ready_for_merge=Mock(), _save=save, POLL_S=-1,
            deploy_timeout_min=Mock(return_value=20), _gh=Mock(), event=Mock(), restage=Mock(), _row=Mock(),
            verify_deploy=Mock(return_value="deploying"),
        ):
            result = deploy._merge(None, rel, {"prod": {"branch": "main"}}, state, None)
            deploy._gh.assert_not_called()
        return result, save

    def train_merge(self):
        con = Mock()
        con.execute.return_value.fetchone.return_value = None
        ticket_url = f"https://github.com/{REPO}/pull/53"
        pr = {"number": 53, "key": "TP-1", "title": "Ticket", "url": ticket_url, "ticket_gid": None}
        rel = {"id": 1, "repo": "toothpaste", "github": REPO, "day": "2024-09-01", "mode": None,
               "prs_json": json.dumps([pr])}
        rules = {"staging": {"branch": "staging"}, "prod": {"branch": "main"}}
        github = Mock(side_effect=[
            {"sha": HEAD}, {"commits": [{"sha": HEAD}]}, {"commits": [{"oid": HEAD}]},
            [{"url": PR_URL}],
        ])
        finish = Mock()
        with patch.multiple(release, gh_json=github, repo_rules=Mock(return_value=rules), _gh=Mock(), event=Mock(),
                            _finish=finish):
            result = release._start(con, rel, Mock())
            github.assert_any_call(["api", f"repos/{REPO}/compare/main...{HEAD}"])
            release._gh.assert_not_called()
        return result, con, finish

    def test_deployment_pr_lookup_qualifies_staging_by_repository_owner(self):
        owner = REPO.split("/", 1)[0]
        with patch.object(release, "gh_json", return_value=[{"url": PR_URL}]) as github:
            self.assertEqual(deploy._open_pr(REPO, "main", "staging", "title", "body"), PR_URL)
            github.assert_called_once_with(["api", f"repos/{REPO}/pulls?state=open&base=main&head={owner}%3Astaging",
                                           "--jq", "map({url: .html_url})"])

    def test_dashboard_waits_if_github_has_not_listed_test_jobs(self):
        self.runs.clear()
        self.assertEqual(self.dashboard_merge()[0], "waiting for checks")

    def test_train_waits_if_checked_head_advanced_past_approved_head(self):
        self.responses["pulls/54"]["head"] = dict(self.pr["head"], sha=ADVANCED)
        with patch("ticket_pilot.proc.run") as mutation:
            self.assertEqual(self.train_merge()[0], "waiting for staging recheck")
        mutation.assert_not_called()

    def test_host_paths_stop_if_pr_closes_or_is_retargeted_after_tests(self):
        original_pr = self.responses["pulls/54"]
        for changes, message in (
            ({"state": "closed"}, "no longer open"),
            ({"base": dict(original_pr["base"], ref="other")}, "no longer the same-repository"),
        ):
            def change_pr_after_tests(endpoint, changes=changes, **kwargs):
                response = self.mock_api(endpoint, **kwargs)
                if endpoint.endswith(f"/git/commits/{TESTED}"):
                    self.responses["pulls/54"] = dict(original_pr, **changes)
                return response

            with self.subTest(changes=changes), patch("ticket_pilot.release_checks.gh_api", side_effect=change_pr_after_tests):
                self.responses["pulls/54"] = original_pr
                with self.assertRaisesRegex(ValueError, message):
                    self.dashboard_merge()
                self.responses["pulls/54"] = original_pr
                result, con, finish = self.train_merge()
                self.assertEqual(result, "failed")
                self.assertIn(message, finish.call_args.args[-1])
                self.assertFalse(any("status='deploying'" in call.args[0] for call in con.execute.call_args_list))

    def test_dashboard_rejects_pr_already_merged_into_another_branch(self):
        with self.assertRaisesRegex(RuntimeError, "base가 other"):
            self.dashboard_merge(state="MERGED", baseRefName="other", mergeCommit={"oid": MERGED})

    def test_dashboard_rejects_a_fork_even_if_already_merged(self):
        with self.assertRaisesRegex(ValueError, "same-repository"):
            self.dashboard_merge(state="MERGED", isCrossRepository=True, mergeCommit={"oid": MERGED})

    def test_host_only_recovers_a_timeout_for_a_confirmed_pr_merge(self):
        for confirmed in (False, True):
            def lose_response(command, confirmed=confirmed, **kwargs):
                self.responses["pulls/54"] = (dict(self.pr, state="closed") if confirmed
                                               else dict(self.open_pr, state="closed"))
                raise TimeoutExpired(command, kwargs["timeout"])

            with self.subTest(confirmed=confirmed), patch("ticket_pilot.proc.run", side_effect=lose_response):
                self.responses["pulls/54"] = self.open_pr
                if confirmed:
                    self.assertEqual(merge_deployment_pr(REPO, 54, base="main", method="merge"), MERGED)
                else:
                    with self.assertRaisesRegex(ValueError, "not confirmed merged"):
                        merge_deployment_pr(REPO, 54, base="main", method="merge")

    def test_host_rejects_api_success_for_pr_retargeted_after_validation(self):
        def retarget(*args, **kwargs):
            result = self.github_merge(*args, **kwargs)
            self.responses["pulls/54"]["base"] = dict(self.pr["base"], ref="other")
            return result

        with patch("ticket_pilot.proc.run", side_effect=retarget):
            with self.assertRaisesRegex(ValueError, "no longer the same-repository"):
                merge_deployment_pr(REPO, 54, base="main", method="merge")

    def test_host_rejects_api_success_when_main_advances_and_alters_the_merge_tree(self):
        def merge_after_main_advances(*args, **kwargs):
            result = self.github_merge(*args, **kwargs)
            self.responses["pulls/54"]["base"] = dict(self.pr["base"], sha=ADVANCED)
            return result

        self.merged["tree"]["sha"] = ADVANCED
        with patch("ticket_pilot.proc.run", side_effect=merge_after_main_advances):
            with self.assertRaisesRegex(ValueError, "did not test the merged contents"):
                self.dashboard_merge()
            self.responses["pulls/54"] = self.open_pr
            result, con, finish = self.train_merge()
        self.assertEqual(result, "failed")
        self.assertIn("did not test the merged contents", finish.call_args.args[-1])
        self.assertFalse(any("status='deploying'" in call.args[0] for call in con.execute.call_args_list))

    def test_host_paths_require_strict_protection_for_a_last_moment_main_advance(self):
        self.require_protection.side_effect = require_main_protection
        for merge, expected in ((self.dashboard_merge, "waiting for checks"),
                                (self.train_merge, "waiting for deployment PR tests")):
            for strict in (False, True):
                rule = dict(STRICT_PROTECTION, requiresStrictStatusChecks=strict)

                def github(command, rule=rule, strict=strict, **kwargs):
                    if command[:3] == ["gh", "api", "graphql"]:
                        return protection_result(rule)
                    self.assertTrue(strict, "loose protection would allow the untested merge")
                    self.assertIn(f"sha={HEAD}", command)
                    self.responses["pulls/54"] = dict(self.open_pr, base=dict(self.pr["base"], sha=ADVANCED),
                                                      merge_commit_sha=MERGED, mergeable_state="behind")
                    return CompletedProcess(command, 1, "", "gh: Base branch was modified (HTTP 405)")

                with self.subTest(merge=merge.__name__, strict=strict):
                    self.responses["pulls/54"] = self.open_pr
                    with patch("ticket_pilot.proc.run", side_effect=github) as api:
                        self.assertEqual(merge()[0], expected)
                    self.assertEqual(api.call_count, 2 if strict else 1)
                    self.assertEqual(self.responses["pulls/54"]["state"], "open")
                    self.assertFalse(self.responses["pulls/54"]["merged"])

    def test_train_waits_if_staging_advances_after_validation(self):
        def advance_staging(command, **kwargs):
            self.assertIn(f"sha={HEAD}", command)
            self.responses["pulls/54"] = dict(self.open_pr, head=dict(self.pr["head"], sha=ADVANCED))
            return CompletedProcess(command, 1, "", "gh: Head branch was modified (HTTP 409)")

        with patch("ticket_pilot.proc.run", side_effect=advance_staging) as mutation:
            self.assertEqual(self.train_merge()[0], "waiting for staging recheck")
        mutation.assert_called_once()

    def test_host_paths_record_the_exact_landed_commit(self):
        with patch("ticket_pilot.proc.run", side_effect=self.github_merge):
            result, save = self.dashboard_merge()
            self.assertEqual(result, "deploying")
            self.assertEqual(save.call_args.kwargs["merge_sha"], MERGED)
            self.responses["pulls/54"] = self.open_pr
            result, con, _ = self.train_merge()
            self.assertEqual(result, "deploying")
            self.assertEqual(con.execute.call_args.args[1][:2], (PR_URL, MERGED))


class ReleaseWorkflowTest(unittest.TestCase):
    def setUp(self):
        self.workflow = (ROOT / ".github" / "workflows" / "release.yml").read_text(encoding="utf-8")

    def test_preserves_verify_security_gate_and_release_concurrency(self):
        self.assertIn("python3 -m ticket_pilot.release_checks", self.workflow)
        for required in (
            "github.repository == 'bini59/toothpaste'",
            "github.event.pull_request.merged == true",
            "github.event.pull_request.head.ref == 'staging'",
            "github.event.pull_request.head.repo.full_name == github.repository",
            "actions: read",
            "contents: read",
            "cancel-in-progress: false",
            "release-noop-",
        ):
            self.assertIn(required, self.workflow)

    def test_uses_native_multiarch_runners_registry_cache_and_single_web_build(self):
        self.assertNotIn("setup-qemu-action", self.workflow)
        self.assertNotIn("linux/amd64,linux/arm64", self.workflow)
        self.assertNotIn("type=gha", self.workflow)
        self.assertEqual(len(re.findall(r"\bnpm run build\b", self.workflow)), 1)
        for required in (
            "packages: write",
            "arch: amd64",
            "platform: linux/amd64",
            "runner: ubuntu-latest",
            "arch: arm64",
            "platform: linux/arm64",
            "runner: ubuntu-24.04-arm",
            "cache-from: type=registry,ref=ghcr.io/bini59/toothpaste:buildcache-${{ matrix.arch }}",
            "cache-to: type=registry,ref=ghcr.io/bini59/toothpaste:buildcache-${{ matrix.arch }},mode=max,image-manifest=true,oci-mediatypes=true,ignore-error=true",
            "build-contexts: web-dist=./web/dist",
            "outputs: type=image,name=ghcr.io/bini59/toothpaste,push-by-digest=true,name-canonical=true,push=true",
            "docker buildx imagetools create",
            'ghcr.io/bini59/toothpaste:${VERSION}',
            'bin/tp release-tag --sha "$SHA" --repo "$GITHUB_REPOSITORY" --version "$VERSION"',
            "pull-requests: read",
        ):
            self.assertIn(required, self.workflow)

    def test_builds_and_attaches_macos_arm64_desktop_dmg(self):
        self.assertNotIn("librsvg", self.workflow)
        self.assertNotIn("rsvg-convert", self.workflow)
        for required in (
            "build-desktop-macos:",
            "runs-on: macos-latest",
            "targets: aarch64-apple-darwin",
            "TP_RELEASE_VERSION: ${{ needs.prepare.outputs.tag }}",
            "desktop/macos/package-macos.sh",
            "desktop/macos/verify-bundle.sh",
            "name: desktop-macos-arm64-dmg",
            "toothpaste-${{ env.VERSION }}-macos-arm64.app.tar.gz",
            "needs: [verify, prepare, build-image, build-desktop-macos, build-desktop-windows]",
            'gh release upload "$VERSION" "$dmg" --repo "$GITHUB_REPOSITORY" --clobber',
            'gh release upload "$VERSION" "$tarball" --repo "$GITHUB_REPOSITORY" --clobber',
            "desktop-SHA256SUMS.txt",
        ):
            self.assertIn(required, self.workflow)

    def test_builds_and_attaches_windows_x64_desktop_packages(self):
        for required in (
            "build-desktop-windows:",
            "runs-on: windows-latest",
            "targets: x86_64-pc-windows-msvc",
            "desktop/windows/package-windows.ps1",
            "desktop/windows/verify-package.ps1",
            "name: desktop-windows-x64-packages",
            'gh release upload "$VERSION" "$msi" "$zip" --repo "$GITHUB_REPOSITORY" --clobber',
        ):
            self.assertIn(required, self.workflow)

    def test_skips_desktop_builds_when_unchanged_and_allows_release_with_skipped_desktop(self):
        for required in (
            "build_desktop:",
            "type: boolean",
            "build_desktop: ${{ steps.desktop_changes.outputs.build_desktop }}",
            "fetch-depth: 0",
            "FORCE_BUILD_DESKTOP: ${{ inputs.build_desktop }}",
            "needs.verify.outputs.sha != '' && needs.prepare.outputs.tag != '' && needs.prepare.outputs.build_desktop == 'true'",
            "!cancelled() &&",
            "needs.verify.result == 'success' &&",
            "needs.prepare.result == 'success' &&",
            "needs.build-image.result == 'success' &&",
            "(needs.build-desktop-macos.result == 'success' || needs.build-desktop-macos.result == 'skipped') &&",
            "(needs.build-desktop-windows.result == 'success' || needs.build-desktop-windows.result == 'skipped') &&",
            "if: needs.build-desktop-macos.result == 'success'",
            "if: needs.build-desktop-windows.result == 'success'",
        ):
            self.assertIn(required, self.workflow)
        self.assertEqual(
            self.workflow.count("needs.prepare.outputs.build_desktop == 'true'"),
            2,
        )
        self.assertEqual(
            self.workflow.count("if: needs.build-desktop-macos.result == 'success'"),
            2,
        )
        self.assertEqual(
            self.workflow.count("if: needs.build-desktop-windows.result == 'success'"),
            2,
        )

    def test_desktop_change_detection_script_behavior(self):
        m = re.search(
            r"- name: detect desktop changes since previous release tag\n"
            r"        id: desktop_changes\n"
            r"        env:\n"
            r"          FORCE_BUILD_DESKTOP: \$\{\{ inputs\.build_desktop \}\}\n"
            r"        run: \|\n((?:          .*\n)+)",
            self.workflow,
        )
        self.assertIsNotNone(m, "detect desktop changes step not found in release.yml")
        assert m is not None
        script = "\n".join(line[10:] for line in m.group(1).splitlines()) + "\n"

        def run_step(repo: Path, sha: str, force: str = "") -> str:
            out_file = repo / ".github_output"
            out_file.write_text("", encoding="utf-8")
            env = {
                **os.environ,
                "SHA": sha,
                "FORCE_BUILD_DESKTOP": force,
                "GITHUB_OUTPUT": str(out_file),
            }
            res = subprocess.run(
                ["bash", "-euo", "pipefail", "-c", script],
                cwd=repo,
                env=env,
                capture_output=True,
                text=True,
                timeout=15,
            )
            self.assertEqual(res.returncode, 0, f"script failed: {res.stdout}\n{res.stderr}")
            return out_file.read_text(encoding="utf-8").strip()

        def git(repo: Path, *args: str) -> str:
            res = subprocess.run(
                ["git", *args],
                cwd=repo,
                capture_output=True,
                text=True,
                check=True,
                timeout=15,
            )
            return res.stdout.strip()

        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp).resolve()
            git(repo, "init", "-b", "main")
            git(repo, "config", "user.email", "ci@example.com")
            git(repo, "config", "user.name", "CI")

            # 1. No previous v* tag -> build_desktop=true
            (repo / "README.md").write_text("init\n", encoding="utf-8")
            git(repo, "add", "README.md")
            git(repo, "commit", "-m", "init")
            sha1 = git(repo, "rev-parse", "HEAD")
            self.assertEqual(run_step(repo, sha1), "build_desktop=true")

            git(repo, "tag", "v0.1.0", sha1)

            # 2. Non-desktop change since v0.1.0 -> build_desktop=false
            (repo / "README.md").write_text("v2\n", encoding="utf-8")
            git(repo, "add", "README.md")
            git(repo, "commit", "-m", "docs change")
            sha2 = git(repo, "rev-parse", "HEAD")
            self.assertEqual(run_step(repo, sha2), "build_desktop=false")

            # 3. Forced via workflow_dispatch build_desktop=true -> build_desktop=true
            self.assertEqual(run_step(repo, sha2, force="true"), "build_desktop=true")

            # 4. web/public/icon-512.png change -> build_desktop=true
            (repo / "web" / "public").mkdir(parents=True)
            (repo / "web" / "public" / "icon-512.png").write_bytes(b"png")
            git(repo, "add", "web/public/icon-512.png")
            git(repo, "commit", "-m", "update png icon")
            sha3 = git(repo, "rev-parse", "HEAD")
            self.assertEqual(run_step(repo, sha3), "build_desktop=true")

            git(repo, "tag", "v0.2.0", sha3)

            # 5. desktop/ change since v0.2.0 -> build_desktop=true
            (repo / "desktop").mkdir()
            (repo / "desktop" / "Cargo.toml").write_text("[workspace]\n", encoding="utf-8")
            git(repo, "add", "desktop/Cargo.toml")
            git(repo, "commit", "-m", "update desktop")
            sha4 = git(repo, "rev-parse", "HEAD")
            self.assertEqual(run_step(repo, sha4), "build_desktop=true")

    def test_desktop_jobs_use_sccache_r2_with_gha_fallback_and_windows_defender_exclusion(self):
        self.assertEqual(self.workflow.count("uses: mozilla-actions/sccache-action@v0.0.11"), 2)
        self.assertEqual(self.workflow.count("RUSTC_WRAPPER: sccache"), 2)
        self.assertEqual(self.workflow.count('CARGO_INCREMENTAL: "0"'), 2)
        self.assertEqual(self.workflow.count("cache-on-failure: true"), 2)
        self.assertEqual(self.workflow.count("run: sccache --show-stats"), 2)
        self.assertEqual(self.workflow.count("id: sccache-config"), 2)
        self.assertEqual(self.workflow.count("SCCACHE_S3_KEY_PREFIX=toothpaste-desktop/"), 2)
        self.assertEqual(self.workflow.count("SCCACHE_REGION=auto"), 2)
        self.assertEqual(self.workflow.count("SCCACHE_GHA_ENABLED=false"), 2)
        self.assertEqual(self.workflow.count('echo "SCCACHE_GHA_ENABLED=true" >> "$GITHUB_ENV"'), 2)
        self.assertEqual(
            self.workflow.count("cache-targets: ${{ steps.sccache-config.outputs.r2_enabled != 'true' }}"),
            2,
        )
        self.assertNotIn('SCCACHE_GHA_ENABLED: "true"', self.workflow)
        for required in (
            "SCCACHE_R2_ENDPOINT",
            "SCCACHE_R2_BUCKET",
            "SCCACHE_R2_ACCESS_KEY_ID",
            "SCCACHE_R2_SECRET_ACCESS_KEY",
            'shared-key: "desktop-macos-${{ steps.sccache-config.outputs.r2_enabled == \'true\' && \'r2\' || \'gha\' }}"',
            'shared-key: "desktop-windows-${{ steps.sccache-config.outputs.r2_enabled == \'true\' && \'r2\' || \'gha\' }}"',
            "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER=lld-link",
            "14 days",
            "Add-MpPreference -ExclusionPath",
            "$env:CARGO_HOME",
            "$env:GITHUB_WORKSPACE",
            "$env:RUNNER_TEMP",
            "try {",
            "} catch {",
        ):
            self.assertIn(required, self.workflow)


class DesktopBuildConfigTest(unittest.TestCase):
    def test_staging_desktop_jobs_use_sccache_r2_linker_opts_and_no_dup_builds(self):
        staging = (ROOT / ".github" / "workflows" / "staging-ci.yml").read_text(encoding="utf-8")
        self.assertEqual(staging.count("uses: mozilla-actions/sccache-action@v0.0.11"), 3)
        self.assertEqual(staging.count("RUSTC_WRAPPER: sccache"), 3)
        self.assertEqual(staging.count('CARGO_INCREMENTAL: "0"'), 3)
        self.assertEqual(staging.count("cache-on-failure: true"), 3)
        self.assertEqual(staging.count("run: sccache --show-stats"), 3)
        self.assertEqual(staging.count("id: sccache-config"), 3)
        self.assertEqual(staging.count("SCCACHE_S3_KEY_PREFIX=toothpaste-desktop/"), 3)
        self.assertEqual(staging.count("SCCACHE_REGION=auto"), 3)
        self.assertEqual(staging.count("SCCACHE_GHA_ENABLED=false"), 3)
        self.assertEqual(staging.count('echo "SCCACHE_GHA_ENABLED=true" >> "$GITHUB_ENV"'), 3)
        self.assertEqual(
            staging.count("cache-targets: ${{ steps.sccache-config.outputs.r2_enabled != 'true' }}"),
            3,
        )
        self.assertNotIn('SCCACHE_GHA_ENABLED: "true"', staging)
        self.assertNotIn("cargo check --workspace --target aarch64-apple-darwin", staging)
        self.assertNotIn("cargo check --workspace --target x86_64-pc-windows-msvc", staging)
        for required in (
            "SCCACHE_R2_ENDPOINT",
            "SCCACHE_R2_BUCKET",
            "SCCACHE_R2_ACCESS_KEY_ID",
            "SCCACHE_R2_SECRET_ACCESS_KEY",
            'shared-key: "desktop-ubuntu-${{ steps.sccache-config.outputs.r2_enabled == \'true\' && \'r2\' || \'gha\' }}"',
            'shared-key: "desktop-macos-${{ steps.sccache-config.outputs.r2_enabled == \'true\' && \'r2\' || \'gha\' }}"',
            'shared-key: "desktop-windows-${{ steps.sccache-config.outputs.r2_enabled == \'true\' && \'r2\' || \'gha\' }}"',
            "lld pkg-config libssl-dev",
            'RUSTFLAGS: "-C link-arg=-fuse-ld=lld"',
            "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER=lld-link",
            "cargo test --workspace --target x86_64-pc-windows-msvc",
            "14 days",
            "Add-MpPreference -ExclusionPath",
            "$env:CARGO_HOME",
            "$env:GITHUB_WORKSPACE",
            "$env:RUNNER_TEMP",
            "try {",
            "} catch {",
        ):
            self.assertIn(required, staging)

    def test_configure_sccache_backend_script_r2_and_fallback(self):
        expected_counts = {"staging-ci.yml": 3, "release.yml": 2}
        for wf_name, expected in expected_counts.items():
            text = (ROOT / ".github" / "workflows" / wf_name).read_text(encoding="utf-8")
            matches = re.findall(
                r"      - name: Configure sccache backend\n"
                r"(?:        [^\n]*\n|          [^\n]*\n)*?"
                r"        run: \|\n"
                r"((?:          [^\n]*\n)+)",
                text,
            )
            self.assertEqual(len(matches), expected, f"unexpected Configure sccache backend count in {wf_name}")
            for body in matches:
                script = textwrap.dedent(body)
                with tempfile.TemporaryDirectory() as tmp:
                    gh_env = Path(tmp) / "github_env"
                    gh_out = Path(tmp) / "github_out"
                    gh_env.write_text("", encoding="utf-8")
                    gh_out.write_text("", encoding="utf-8")
                    base_env = {"PATH": os.environ.get("PATH", ""), "GITHUB_ENV": str(gh_env), "GITHUB_OUTPUT": str(gh_out)}

                    # All 4 R2 secrets set -> R2 backend enabled, GHA disabled
                    res_r2 = subprocess.run(
                        ["bash", "-euo", "pipefail", "-c", script],
                        env={
                            **base_env,
                            "R2_ENDPOINT": "https://example.r2.cloudflarestorage.com",
                            "R2_BUCKET": "my-cache",
                            "R2_ACCESS_KEY_ID": "ak-test",
                            "R2_SECRET_ACCESS_KEY": "sk-test",
                        },
                        capture_output=True,
                        text=True,
                        check=True,
                    )
                    self.assertIn("Cloudflare R2", res_r2.stdout)
                    self.assertNotIn("sk-test", res_r2.stdout)
                    env_lines = gh_env.read_text(encoding="utf-8").splitlines()
                    self.assertIn("SCCACHE_BUCKET=my-cache", env_lines)
                    self.assertIn("SCCACHE_ENDPOINT=https://example.r2.cloudflarestorage.com", env_lines)
                    self.assertIn("SCCACHE_REGION=auto", env_lines)
                    self.assertIn("SCCACHE_S3_KEY_PREFIX=toothpaste-desktop/", env_lines)
                    self.assertIn("AWS_ACCESS_KEY_ID=ak-test", env_lines)
                    self.assertIn("AWS_SECRET_ACCESS_KEY=sk-test", env_lines)
                    self.assertIn("SCCACHE_GHA_ENABLED=false", env_lines)
                    self.assertEqual(gh_out.read_text(encoding="utf-8").strip(), "r2_enabled=true")

                    # Partial secrets -> safe GHA fallback
                    gh_env.write_text("", encoding="utf-8")
                    gh_out.write_text("", encoding="utf-8")
                    res_fb = subprocess.run(
                        ["bash", "-euo", "pipefail", "-c", script],
                        env={
                            **base_env,
                            "R2_ENDPOINT": "https://example.r2.cloudflarestorage.com",
                            "R2_BUCKET": "my-cache",
                            "R2_ACCESS_KEY_ID": "",
                            "R2_SECRET_ACCESS_KEY": "",
                        },
                        capture_output=True,
                        text=True,
                        check=True,
                    )
                    self.assertIn("fallback", res_fb.stdout)
                    self.assertEqual(gh_env.read_text(encoding="utf-8").strip(), "SCCACHE_GHA_ENABLED=true")
                    self.assertEqual(gh_out.read_text(encoding="utf-8").strip(), "r2_enabled=false")

    def test_desktop_cargo_release_profile_has_thin_lto_and_strip(self):
        cargo_toml = tomllib.loads((ROOT / "desktop" / "Cargo.toml").read_text(encoding="utf-8"))
        release_profile = cargo_toml.get("profile", {}).get("release", {})
        self.assertEqual(release_profile.get("lto"), "thin")
        self.assertIs(release_profile.get("strip"), True)


class TestWorkflowTest(unittest.TestCase):
    def setUp(self):
        self.workflow = (ROOT / ".github" / "workflows" / "test.yml").read_text(encoding="utf-8")
        self.integration = (ROOT / "tests" / "docker_update_integration.py").read_text(encoding="utf-8")

    def test_preserves_release_checks_and_branch_protection_contract(self):
        for required in (
            "\nname: test\n",
            "format('test PR #{0} at {1}', github.event.pull_request.number, github.sha)",
            "github.head_ref == 'staging' && github.event.pull_request.head.repo.full_name == github.repository",
            'if [ "$GITHUB_HEAD_REF" = staging ] && [ "$GITHUB_BASE_REF" = main ]; then',
            "'deployment-tests-passed'",
            "actions: read",
            '["oss-check", "unit (ubuntu-latest)", "unit (macos-latest)", "docker", "mode"] - $passed',
        ):
            self.assertIn(required, self.workflow)

    def test_uses_buildx_gha_cache_image_reuse_and_short_polling(self):
        self.assertNotIn("release-amd64", self.workflow)
        self.assertEqual(self.workflow.count("type=registry,ref=ghcr.io/bini59/toothpaste:buildcache-amd64"), 2)
        for required in (
            "docker/setup-buildx-action@v3",
            "docker/build-push-action@v6",
            "type=gha,scope=ci-docker",
            "type=registry,ref=ghcr.io/bini59/toothpaste:buildcache-amd64",
            "cache-to: type=gha,mode=max,scope=ci-docker",
            "type=gha,scope=ci-docker-mode",
            "cache-to: type=gha,mode=max,scope=ci-docker-mode",
            "BUILDX_BUILDER: default",
            'DOCKER_BUILDKIT: "1"',
            'COMPOSE_BAKE: "true"',
            "COMPOSE_FILE: compose.yaml:compose.override.yaml:${{ runner.temp }}/compose.ci.yaml",
            "sleep 0.2",
        ):
            self.assertIn(required, self.workflow)
        self.assertNotIn("sleep 1", self.workflow)
        self.assertIn("FROM {base}", self.integration)
        self.assertIn('BASE_IMAGE = "ticket-pilot:ci"', self.integration)
        self.assertNotIn("time.sleep(2)", self.integration)
