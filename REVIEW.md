# REVIEW.md — toothpaste (ticket-pilot)

Checks for the AI reviewer. They come from failures that CI caught after the review approved the PR
(2026-11 metric_ci_runs: 10 of the 16 test/staging-ci failures were macOS-only). Report a finding only when the PR
touches the area named.

## 1. Tests must pass on macOS as well as Linux

CI runs `.github/actions/unit-and-web` on ubuntu and macos: `staging-ubuntu` / `staging-macos` in `staging-ci.yml`
(PRs into `staging`) and the `unit` matrix in `test.yml` (the `staging` -> `main` PR). Agents usually run tests on one
of them only.

- **Temp paths**: on macOS, `tempfile` paths begin with `/var/...` and `realpath` turns them into `/private/var/...`.
  A test that compares a path must call `Path.resolve()` (or `os.path.realpath`) on both sides.
  (Failed: `test_http_api ... test_mcp_crud_uses_native_files_and_hides_values`)
- **SQLite version**: the SQLite built into macOS Python can differ from Linux. Any new SQL syntax (`rowid` on views or
  `WITHOUT ROWID` tables, `RETURNING`, `UPSERT`, JSON functions, ...) must work on both.
  (Failed: `test_migrate` `no such column: rowid`)
- **Timing**: a test that waits for a process or server to stop must poll until a deadline, not `sleep` a fixed time.
  The macOS runners are slow (487 tests took 527s in one run).
  (Flaky: `test_dispatch ... releases_a_skipped_reservation_after_the_server_stops`,
  `test_worktree_dev ... fixed_port_in_a_custom_package_script`)
- **Ports**: never use a fixed port. Bind to port 0 or take a free port.
- **Parallel files**: CI runs four `tests/test_*.py` files at once (only `test_devserver.py` and
  `test_worktree_dev.py` run alone). Tests must not share fixed file paths, ports or a DB outside their own temp dir.

When the PR changes tests, or code these tests reach (paths, SQLite, subprocesses, servers), check the points above
even if the agent's local run passed.

## 2. Architecture map

The `architecture-map` check (`scripts/check_architecture_map.py`) fails when a PR changes code but leaves
`docs/architecture.md` as it was. It only checks that the file content changed. The reviewer checks that the map
content matches: when files, functions or routes are added, renamed or removed, the map in the same PR describes them
(`docs/architecture.md`, "PR에서 코드 지도 갱신"). When a PR changes what the script counts as code
(`CODE_SUFFIXES`, `CODE_FILES`), the path table in that section changes with it.

## 3. Docker and mode switch

When a PR touches `docker/`, `.dockerignore`, `ticket_pilot/update.py`, `ticket_pilot/docker_update.py`,
`ticket_pilot/docker_update_manager.py`, `ticket_pilot/mode.py`, `tests/docker_update_integration.py` or the image
build, check that these CI flows still work. They run only on the `staging` -> `main` PR (`test.yml`), so a break
shows up at release time, not on the ticket PR:
- `docker` job: `docker compose ... --profile tunnel config` stays valid, the image refuses to start without
  `TP_ADMINS` / `TP_ORG`, and "update button replaces tp and rolls back a failed image" (failed twice).
- `mode` job: `tp mode docker --apply` / `tp mode host --apply` keep the DB and the worktree folder.

## 4. Release and CI workflows

When a PR changes `.github/workflows/*` or `.github/actions/*`:
- Run names stay in their shapes, because the host finds runs by name: `test.yml` -> `test PR #<n> at <sha>`,
  `staging-ci.yml` -> `staging-ci PR #<n>`, metadata-only edits -> `PR metadata edited`.
- A metadata-only `edited` event must not cancel or replace a running check. Check the concurrency group (it uses
  `github.run_id` for those events) and the job names: on such an event the required checks
  (`deployment-tests-passed`, `staging-ci-passed`, `architecture-map`) are skipped under a `...-metadata-edit` name
  (`deployment-tests-metadata-edit`, `staging-ci-metadata-edit`, `architecture-map-metadata-edit`).
- Gate jobs depend on every job they guard. `deployment-tests-passed` lists them twice: in `needs`
  (`deployment-pr, oss-check, unit, docker, mode`) and in the hardcoded job-name list of its `jq` step
  (`oss-check`, `unit (ubuntu-latest)`, `unit (macos-latest)`, `docker`, `mode`). Adding or renaming a job changes
  both. `staging-ci-passed` needs both `staging-ubuntu` and `staging-macos`.
- `.github/actions/unit-and-web` is shared by `test.yml` and `staging-ci.yml`; a change there affects both.
