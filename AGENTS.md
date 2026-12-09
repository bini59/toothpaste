# AGENTS.md

ticket-pilot (`bin/tp`, `web/`): ticket -> worktree + headless agent -> PR -> AI review -> deploy. See `README.md`.

- **User flow**: PRs changing tags, stages, approvals, deploys, or screens must also update `docs/guide.md` (`tp guide` / dashboard help).
- **Host & automation boundaries**: Keep the host checkout on `main`; do ticket work in worktrees. Releases (`release.py`, `deploy.py`), milestone merges (`milestone.py`), and worktree removals (`cleanup.py`) run only in host code — never merge PRs, `staging -> main`, or milestone branches, deploy, or remove worktrees from an automation prompt or agent.
- **Asana**: Read-only except production-verified completion (`release.finalize`, `track.py`) and `tp asana` (`global.agent_asana_write`). Do not add other writes unless asked.
- **CI & cross-platform**: `staging-ci` and `test` run parallel tests on Ubuntu and macOS (`Path.resolve()` temp paths, SQLite parity, deadline polling, port `0`); `docker`/`mode` jobs run only on `staging -> main` PRs (`test.yml`).
- **Offline sync test**:
  `TP_DB=/tmp/x.db bin/tp config set global.asana_workspace_gid '"1"'`
  `TP_DB=/tmp/x.db TP_ASANA_FIXTURE=<json> bin/tp sync`
- **Checks**:
  `ruff check .`
  `pyright`
  `python3 scripts/run_unit_tests.py`
  `cd web && npm ci && npm run build && npm run check`
  `scripts/oss-check.sh`
