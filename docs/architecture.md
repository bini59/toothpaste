# Architecture & Internals

> [← Back to README](../README.md) · [한국어 README](../README.ko.md) · [Operations & Setup](operations.md)

This document covers toothpaste's internal pipeline, agent execution boundaries, deterministic host checks, deploy/release engine, self-healing feedback loops, and local data model.

---

## 1. Event-Driven Wake & Tick Loop (`tp tick` / `tp wake`)

toothpaste pairs an event-driven wake mechanism (`ticket_pilot/wake.py`) with a 1-minute safety tick (`tp tick` via launchd, systemd timer, or `tp run` in Docker):

- **Event-driven wake (`tp wake`)**: State transitions—ticket creation, `tp ws-set`, agent exit, check/review completion, or dashboard actions (approvals, deploys, replies)—write a debounced wake signal (`0.5s–1.5s`) to trigger `dispatch`, `review`, `diff`, `cleanup`, `gardener`, or `release` immediately.
- **Safety tick (`tp tick`)**: Runs every minute so missed events, periodic intervals, and weekday release windows still advance reliably. Each automation runs a **deterministic Python precheck** first and spawns an AI session **only when work is queued**:

| Automation | Interval | Precheck (`bin/tp`) | AI Prompt (only when precheck exits 0) | Concurrency & Cap |
|---|---|---|---|---|
| Dispatch | 5m | `tp precheck-dispatch` | `prompts/automation_dispatch.md` (multi-repo choice) | Max 1; 60m timeout |
| PR Review | 5m | `tp precheck-review` | `prompts/automation_review.md` | Max 1; 60m timeout |
| Staging Diff | 10m | `tp precheck-diff` | `prompts/automation_diff.md` | Max 1; 60m timeout |
| Worktree Cleanup | 5m | `tp precheck-cleanup` | `prompts/automation_cleanup.md` | Max 1; 60m timeout |
| Codebase Gardener | 60m | `tp precheck-gardener` | `prompts/automation_gardener.md` | Max 1; 60m timeout |

- **Worktree prep & exit handling (`ticket_pilot/runner.py`, `pr_tracking.py`)**: On dispatch, the host runs `git worktree add <worktree_root>/<repo>/<ticket>` on branch `<branch_prefix><ticket>` (default `tp/<ticket>`), copies `.env` / `.env.*` from the main checkout (same relative paths), runs `pnpm` / `yarn` / `npm install` by lockfile plus the repo's `setup` script (unless `auto_setup: false`), and launches the configured headless CLI detached (`claude`, `codex`, or `agy`). If an agent exits without calling `tp ws-set`, exit code `0` with an open PR transitions to `in-review`; otherwise it becomes `BLOCKED` with its last output. Runs exceeding `agent_max_min` (default `240`) are stopped as `agent_timeout`, and runs exceeding `agent_max_tool_calls` (default `300`) or `agent_max_tokens` (default `40_000_000`) are stopped as `agent_limit`.
- **Logs & manual attach**: Agent stdout/stderr logs, rendered briefs, and exit codes live under `data/agents/`. `tp attach <KEY>` prints the resume command (`claude --resume <id>`, `codex resume <id>`, or `agy --conversation <id>`).

---

## 2. Ticket Stages & State Machine

```text
open (untagged)
  -> queued / needs_repo / unmapped / waiting_dep / skipped
  -> dispatched -> in_progress
  -> blocked | agent_done -> pr_open -> reviewed
  -> (approving -> staged) / deploying / merged
  -> done (verified in production; source ticket completed) / closed
```

- **Milestones**: Subtasks flow `reviewed -> approving -> milestone -> done` with their milestone; milestone tickets (`ms:<parent>:<repo>`) begin in `collecting` and pause in `ms_hold` before opening the combined `milestone/<parent> -> staging` PR.
- **Priority queue**: When `tp dispatch` allocates `max_active_runs` slots (default `3`), `blocked` tickets release their slot while waiting for a reply. Available slots go to answered `blocked` tickets first (oldest reply first), then `conflict`, then `rework`, then newly `queued` tickets.

---

## 3. Rework, Conflict & Unblock Loops (+ Handoff Snapshots)

When an agent is relaunched in an existing worktree—due to a review `changes` verdict (`prompts/rework_brief.md`), a `CONFLICTING` PR (`prompts/conflict_brief.md`), or an owner answer to a `BLOCKED` question (`prompts/unblock_brief.md`)—`ticket_pilot/briefs.py` deterministically injects a bounded, secret-redacted **worktree & previous-run handoff snapshot** (`{{HANDOFF}}`) directly into the brief:

1. **Worktree git state**: Current branch (or detached HEAD), commits ahead of base (up to 10), `git status --short` (up to 20 paths), and `--stat` against the base branch (up to 25 lines).
2. **Previous run outcome**: Last run exit code / signal / `ws_status` / `ws_comment` and a bounded stderr/stdout log tail, scrubbed via `visible_text` so secrets never leak into prompts.
3. **Bounded size**: Capped at 2,600 characters so prompts stay compact while preventing redundant exploration or lost uncommitted work.

### Loop Rules
- **Rework (`rework`)**: AI review `changes` or failed `tp check` moves the ticket back to `rework`. From round 2 onward, the AI reviewer evaluates only the diff since the previously reviewed commit (`<prev_sha>..<head_sha>`). Exceeding `review.max_rework_rounds` (default `3`, `0` = unlimited) escalates to `blocked` (`rework_cap`) for owner intervention; replying resets the counter.
- **PR conflicts (`conflict`)**: Any open PR reported `CONFLICTING` by GitHub is moved mechanically to `conflict` (clearing any stale approval), once per head SHA (`prs.conflict_sha`). The agent merges `origin/<base>`, preserves both sides, verifies checks, pushes, and signals `tp ws-set --status in-review`.
- **Unblock (`blocked`)**: Agents stopped on `BLOCKED: ...` wait for the owner's reply on the dashboard (or `Project -> Blocked` chat). Replying relaunches the agent in the same worktree; dropping (`그만두기`) abandons the run and skips the ticket.

---

## 4. `tp check`: Isolated PR Checks (`ticket_pilot/checks.py`)

Commands are defined in repository settings (`repo.<name>.checks = [{"name", "cmd", "dir"?}]`, or `"ci": true` to read GitHub Actions checks via `gh pr checks`)—never invented by a model.

- **Clean archive execution**: For every `in-review` open PR head without results, `tp check --pr` unpacks `git archive <head>` into a temporary directory (the live worktree and branch are untouched), links matching `node_modules` from the worktree or main checkout when the lockfile matches (otherwise installs from the lockfile), and runs each command up to `check.timeout_min` (default `10`).
- **Flaky tolerance & failure routing**: A failed command is retried once; passing on retry records `flaky`. A persistent `fail` or `timeout` inserts a `changes` review with `reviews.source='check'` (`check_fail` event) and sends the failing command plus the last 80 log lines back through the rework loop.
- **Approval gate**: Both the AI review queue and dashboard staging approval wait until all checks on that head are `pass` or `flaky`. If an infrastructure error (`error`) or broken base blocks checks, the owner can ignore checks to trigger AI review or approve that exact head SHA with a written reason (`check_override`).
- **Base-branch trial run**: Settings -> `Test on base branch` executes `bin/tp check --repo <name> --ref origin/<base>` without DB writes so only green commands are enabled.

---

## 5. Deploy Rules, Staging Approval & Weekday Release Train

Per-repo rules live in `repo.<name>.deploy` (see `config/settings.example.json`):

| Mode | Behavior |
|---|---|
| `staging` | Merges an AI-approved PR targeting the staging branch (e.g., `staging` or `dev`) with a merge commit (`--no-ff`). |
| `direct` | Merges directly into the prod target branch (or cherry-picks PR commits onto `release/<key>-<stamp>` and merges back to staging to prevent drift). |
| `promote` | Cherry-picks an already-staged PR's commits onto a release branch targeting production. |
| `all` | Verifies the staging pipeline is green, then opens/merges `staging -> <prod>` (or `via: main` with `version: npm-patch` bump + `main -> production` + git tag + GitHub Release). |

- **Staging approval**: Clicking `<staging> 머지 승인` (or `tp approve KEY`) records a request. `tp approvals` re-verifies head SHA, base branch, checks, and mergeability, marks draft PRs ready, and merges via the host's GitHub token -> stage `staged`.
- **Weekday release train (`tp release-tick`)**: During the configured window (e.g., weekdays 10:00–12:00 `Asia/Seoul`), repos with `train: true` verify that `main...staging` contains only staged PR commits and a green staging pipeline, open/merge `staging -> main`, and poll prod CI/CodePipeline/ECS/smoke URLs. Any failure aborts the remaining train for the day without automatic rollback.
- **Staging diff awareness (`diffs.py`)**: Every 10 minutes, `tp precheck-diff` compares `<prod>...<staging>` (cherry-pick aware), lists what would ship and prod-only hotfix risks, and optionally asks an AI step (`tp diff-note --level ok|check|hold`) for a risk summary on the Deploy page.

---

## 6. Milestones & Integrated Dev Server (`milestone.py`, `devserver.py`)

Group multiple tickets into one coordinated `milestone/<parent>` branch:

1. The first dispatched subtask creates `milestone/<parent>` from staging and a milestone ticket `ms:<parent>:<repo>` (`collecting`). Subtask worktrees branch from and target `milestone/<parent>`.
2. Approved subtask PRs auto-merge into `milestone/<parent>` on the next tick without manual approval, while staging is merged into the milestone branch to stay current.
3. When all tagged subtasks are merged/done/skipped, the milestone pauses at `ms_hold` until the owner clicks **Complete milestone work** (`tp milestone-done <parent>`), which opens `milestone/<parent> -> staging` for AI review, staging approval, and release train shipping.
4. Once live in production, the milestone ticket, merged subtasks, and source parent are completed. Follow-up subtasks added later start a new round cleanly.

**Integrated dev server (`devserver.py`)**: On the Milestones page (or `tp dev`), toothpaste checks out/fast-forwards the milestone branch, copies missing `.env` files, warns about missing `.env.example` keys (never exposing values), detects port collisions with `lsof`, and starts detached dev servers (`data/dev/`) that survive dashboard restarts.

---

## 7. Production Tracking & Verified Worktree Cleanup (`track.py`, `cleanup.py`)

A PR merge is not assumed to be in production. Every review precheck runs `tp track` against each repo's deployed production SHA (`deploy.repos.*.prod`), moving externally merged PRs from `merged`/`staged` to `done` only when verified live.

`tp cleanup` removes **only** ticket worktrees (`runs.worktree_path`, never manual worktrees) once every merged PR from that worktree is confirmed live in production via four ordered checks:

1. `merge`: Merge/squash commit is an ancestor of `deployed_sha`.
2. `cherry`: Every non-merge commit has a patch-equivalent in `deployed_sha` (`git cherry`).
3. `patch`: The full PR diff reverse-applies cleanly onto the deployed tree.
4. `agent`: If 1–3 fail but production references the PR/key/files, `automation_cleanup.md` compares the code and records `tp cleanup-verdict --verdict live|not_live` (it never deletes files itself).

**Safety guards before removal**: Refuses removal if uncommitted changes exist, unpushed local commits are missing from production, an open PR exists, a ticket agent is running, or a process listens on a port from inside the worktree. Executes `git worktree remove` (no `--force`) + `git branch -D`, then prunes unused Docker build cache and images older than 24h.

---

## 8. Runtime Invariants (`tp doctor`) & Rule Auditor

- **`tp doctor` (`ticket_pilot/doctor.py`)**: Runs periodically inside `tp tick` (every 5 min) and on demand via `bin/tp doctor`. Checks SQLite invariants across tickets, active runs, worktrees, and PR states, deduplicates findings by fingerprint, raises urgent `doctor_alert` inbox notifications on errors, and emits `doctor_recovered` once resolved.
- **Post-hoc push/merge violation audit (`pr_tracking._audit_repo_pushes`)**: Because agents run with the owner's `gh` CLI and base branches may lack GitHub rulesets, every scan checks for `[KEY]` commits pushed directly to protected/deploy branches (`main`, `master`, `staging`, `dev`, `develop`, `production`) or PRs merged while a ticket agent was active. Any match kills the agent, blocks the ticket (`BLOCKED: 규칙 위반: ...`), and logs a `violation` event.

---

## 9. Project Chat, Routines & Codebase Gardener

### Project Chat (`ticket_pilot/chat.py`)
- Per-project/repo conversational sessions running in the repo's main checkout (`prompts/chat.md` instructs read-only inspection, `/tmp` cloning for experiments, and `tp ticket create` when requested).
- **Live SSE streaming**: `/api/chat/stream` streams assistant text deltas, active tool calls, and stderr progress with exponential-backoff reconnect and polling fallback.
- **Attachments & Sandbox Artifacts**: `tp chat attach <path>...` attaches up to 10 files (20 MB max each). Images open in an interactive viewer with pan/zoom and pen/arrow/text annotations (`<name>-annotated.png`). `.html`, `.htm`, and `.svg` attachments render inline in an isolated `<iframe sandbox="allow-scripts">` card with preview/source toggle, drag-to-resize height, reload, download, and fullscreen modal (files > 5 MB skip auto-render).
- **Claude auto-compaction**: After 50 minutes of idle time, conversations exceeding 100k tokens are summarized into a fresh session with a visible compaction divider.

### Routines & Routine Builder (`routines.py`, `routine_builder.py`)
- User-defined scheduled agent tasks (`interval`, `daily`, `weekly`, `cron` with IANA timezone, e.g., `Asia/Seoul` or `UTC`).
- **Conversational Builder (`#automations/new`)**: An interactive read-only assistant (`prompts/routine_builder.md`) emits live ```` ```routine-draft ```` JSON blocks synced to the UI form.
- **Notification policies**: `always`, `on_error`, `on_change` (suppresses alert when output ends with `[NO_ALERT]`), or `never`.

### Codebase Gardener (`ticket_pilot/gardener/`)
- Aggregates structured ```` ```findings ```` blocks from AI reviews (`review_findings` table, deduplicated per PR), check failure/flaky/cost stats (`zero_fail_costly_candidate`), and git reverts.
- When distinct PR occurrences reach `garden.min_occurrences`, Gardener drafts `/correct` proposals prioritizing the highest mechanical enforcement layer (**Architecture -> Type -> Lint/Static -> Test -> Docs**) alongside past-failure proof and `AGENTS.md` rule-table updates.
- Supports `propose` mode (dashboard approval gate with optional `wontfix` on dismissal) or `auto_ticket` mode, tracks recurrence rate drop after findings are marked `encoded`, and supports manual `/no-prose` audits.

---

## 10. Sidebar Usage Bars, Web UI & Themes

- **Usage bars (`usage.py`, `codex_usage.py`, `antigravity.py`)**: Background-cached every `TTL` (`300s`), never blocking `/api/state` and never logging tokens or raw payloads.
  - **Claude**: Reads Claude Code's OAuth token read-only from keychain/credentials (selecting the longest-lived valid token) without refreshing it, so active CLI logins are never rotated out.
  - **Codex**: Runs `codex app-server` over stdio with `initialize` / `initialized` / `account/rateLimits/read` (10s deadline, 1 MiB cap).
  - **Antigravity**: Probes local `agy -p /usage --output-format json` quota groups (disabled when using a Gemini API key).
- **Web UI (`web/`)**: Vite + React 19 + TypeScript + Tailwind v4. Prebuilt `web/dist/` ships in release asset `web-dist.tar.gz` so standard installs do not require Node.js.
- **Custom themes (`themes.py`)**: Built-in `light` and `dark` (`web/themes/*.json`), plus user themes in `../themes/*.json` (`~/tp-work/themes/`). Only `#rrggbb` hex tokens from `web/src/theme/tokens.css` and `font-sans` are accepted to prevent CSS injection.

---

## 11. SQLite Data Layout (`data/tp.db`)

All state lives locally in SQLite (`data/tp.db`, WAL mode) and gitignored `data/` subdirectories:

- **Core tables**: `tickets`, `repos`, `project_map`, `runs`, `prs`, `reviews`, `review_findings`, `events`, `ticket_history_event_details`, `notifications`, `meta`, `sessions`
- **Config tables**: `config_global`, `config_repos`, `config_projects`, `config_project_repos`, `config_hidden`, `settings_history`, `config_check_runs`
- **Pipeline & automation tables**: `checks`, `releases`, `staging_diffs`, `cleanups`, `notion_connections`, `notion_status_queue`, `routines`, `routine_runs`, `routine_builder_chats`, `routine_builder_messages`, `gardener_runs`, `gardener_proposals`
- **Chat & metrics tables**: `chat_conversations`, `chat_messages`, `metric_markers`, `metric_agent_runs`, `metric_review_starts`, `metric_review_tokens`, `metric_review_token_split`, `metric_ci_runs`
- **Local directories**: `data/agents/`, `data/briefs/`, `data/reviews/`, `data/checks/`, `data/dev/`, `data/backups/`
