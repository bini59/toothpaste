<p align="right">
  <strong>English</strong> · <a href="README.ko.md">한국어</a>
</p>

<p align="center">
  <img src="docs/assets/hero.svg" alt="toothpaste — Squeeze a ticket, get a verified PR autonomously" width="100%" />
</p>

<h1 align="center">toothpaste (치약)</h1>

<p align="center">
  <strong>Squeeze a ticket, get a verified PR — locally orchestrated, multi-agent, and human-gated.</strong><br/>
  <code>tp</code> = <strong>T</strong>ooth<strong>P</strong>aste · Zero Python pip dependencies · macOS, Linux (systemd), and Docker
</p>

---

**toothpaste** turns tickets from **Asana**, **GitHub Issues**, and **Notion** into isolated git worktrees driven by headless coding agents (**Claude Code** `claude`, **Codex** `codex`, or **Antigravity** `agy` using your own CLI logins). Every PR passes host-isolated checks (`tp check`) and an AI review before reaching a human merge/deploy gate in the local dashboard (`http://127.0.0.1:43032`).

- **Zero-dependency host runtime**: Python 3.11+ stdlib only, SQLite (`data/tp.db`), `git`, and `gh`. Prebuilt React UI (`web/dist`) ships with releases—no Node.js needed to run.
- **Event-driven + safety tick**: State changes wake the pipeline in 1–2 seconds (`tp wake`), backed by a 1-minute safety tick (`tp tick`).
- **Role-based multi-agent routing**: Assign different CLIs, models, and reasoning efforts globally, per role (`work` / `review` / `check`), or per repository.
- **Strict host boundary**: Agents only write inside ticket worktrees or read-only analysis contexts; merges, deploys, worktree deletion, and invariant checks run strictly in deterministic host code.

> [!WARNING]
> Agents run unsandboxed as your OS user with your `gh` login. Read [SECURITY.md](SECURITY.md) before enabling LAN sharing or exposing Docker mode via Cloudflare Tunnel.

---

## Ticket Sources & Multi-Repo Dispatch

| Source | Sync Trigger | Key Format | Completion Behavior |
|---|---|---|---|
| **Asana** | Assigned to you, incomplete, tagged (default `tp`) | Custom `ID` field or `AS-<gid>` | Marked complete only after production verification |
| **GitHub Issues** | Open issues in mapped repos (or labeled `tp` for `source: github`) | `<PREFIX>-<number>` | Comments with release status and closes issue once live |
| **Notion** | Configured Notion database / data source + status mapping | `NT-<32-hex page ID>` | Status synced back cleanly through `notion_status_queue` |

- **Dependency & slot gating**: Tickets with open upstream blockers stay in `waiting_dep` until prerequisite PRs reach production; `max_active_runs` (default `3`) caps concurrent agents while prioritizing `conflict` → `rework` → `queued`.
- **Automatic worktree prep**: Host code checks out `<worktree_root>/<repo>/<ticket>` on branch `tp/<ticket>`, copies `.env*` files, runs lockfile package install + repo `setup`, and starts the agent detached.

---

## End-to-End Agent Pipeline

<p align="center">
  <img src="docs/assets/pipeline.svg" alt="End-to-End Agent Pipeline" width="100%" />
</p>

1. **Intake & Wake (`tp tick` / `tp wake`)**: Every automation starts with a fast deterministic Python precheck and spawns an LLM only when work exists.
2. **Worktree Execution & Signal**: The ticket worker implements the change, commits, pushes a draft PR, and calls `tp ws-set --status in-review` (or `BLOCKED: ...` to ask the owner).
3. **Host-Isolated Verification (`tp check`)**: Unpacks `git archive <head>` into a clean temp directory (never touching the worktree), links matching `node_modules`, and executes repo-configured commands. Failures auto-retry once (`flaky`) or route back to rework with logs.
4. **AI Code Review**: Evaluates the PR diff, `tp check` evidence, and Playwright UI screenshots (`tp screenshot`), posting a review plus structured ```` ```findings ```` JSON (`approve`, `changes`, or `blocked`). Never merges on GitHub.
5. **Human Gate → Production → Cleanup**: The owner approves merges in the dashboard (staging, direct, promote, full-staging, or weekday release train). Once verified live in production (`merge`, `cherry`, `patch`, or code comparison), `tp cleanup` closes the source ticket and removes the worktree safely.

<details>
<summary>Mermaid view: Stage transitions &amp; automated recovery paths</summary>

```mermaid
flowchart LR
  S[Asana / GitHub / Notion] --> Q[queued]
  Q --> W[Worktree + Ticket Worker]
  W -->|tp ws-set in-review| C[tp check on git archive]
  W -->|BLOCKED| B[Owner Reply / Unblock]
  B -->|Handoff Snapshot| W
  C -->|fail / timeout| R[rework]
  C -->|pass / flaky| RV[AI Reviewer]
  RV -->|changes| R
  R -->|Handoff Snapshot| W
  PR[CONFLICTING PR] -->|Handoff Snapshot| W
  RV -->|approve| G{Human Gate}
  G -->|staging / direct / train| P[Production Verify]
  P -->|live| CL[tp cleanup + close ticket]
```

</details>

---

## Multi-Agent Routing & 6 Specialized Roles

Pair the strongest CLI and model with each phase using `tp config` or **Settings → Agents**:

```bash
# Example: Codex implements worktrees, Claude Opus reviews PRs, Claude Sonnet runs check/routine tasks
bin/tp config set global.agents.work   '{"tool":"codex","effort":"high"}'
bin/tp config set global.agents.review '{"tool":"claude","model":"opus","effort":"high"}'
bin/tp config set global.agents.check  '{"tool":"claude","model":"sonnet","effort":"medium"}'
```

Antigravity (`agy`) is supported alongside `claude` and `codex`, and any repository can override the tool, model, or reasoning effort independently. Each role runs under explicit permission boundaries:

<p align="center">
  <img src="docs/assets/agent-roles.svg" alt="Multi-Agent Role and Isolation Map" width="100%" />
</p>

| Role | Prompt / Entry | Inputs & Context | Outputs & Isolation Boundary |
|---|---|---|---|
| **1. Ticket Worker** | `prompts/work_brief.md` | Ticket spec, repo instructions, base branch | Edits & commits **only** in its dedicated worktree; opens draft PR and calls `tp ws-set`. |
| **2. Rework / Conflict / Unblock** | `prompts/*_brief.md` | Review findings, `CONFLICTING` status, or owner reply + **handoff snapshot** | Relaunches in the **same worktree** with bounded, secret-redacted git & previous-run state. No rebase/force-push. |
| **3. AI Reviewer** | `prompts/automation_review.md` | Queue item, `tp check` logs, PR diff, UI shots | Posts PR comment + structured ```` ```findings ````; diff-only from round 2+. **Read-only**; never approves/merges on GitHub. |
| **4. Project Chat Assistant** | `prompts/chat.md` | Main checkout (read-only), conversation history | Live SSE replies, image annotations, **inline sandboxed HTML/SVG artifacts**, and `tp ticket create`. |
| **5. Routines & Builder** | `prompts/routine_*.md` | Cron / interval / daily / weekly schedule or builder chat | Conversational `routine-draft` JSON configs, scheduled reports, and `[NO_ALERT]` suppression. **Read-only** repo access. |
| **6. Codebase Gardener** | `prompts/automation_gardener.md` | Open `review_findings`, check stats, git reverts | Clusters recurring mistakes into `/correct` guardrail proposals or auto-tickets, plus `/no-prose` audits. **Read-only**. |

---

## Self-Healing & Continuous Improvement Loops

toothpaste pairs fast per-ticket recovery with repository-wide structural learning:

<p align="center">
  <img src="docs/assets/self-healing-loop.svg" alt="Self-Healing and Continuous Improvement Loops" width="100%" />
</p>

### Inner Loop: Deterministic Handoff Snapshot Relaunch
When a PR fails `tp check`, receives `changes` from AI review, hits a merge conflict, or resumes after an owner answers a `BLOCKED` question, the next agent starts with zero wasted discovery. `ticket_pilot/briefs.py` deterministically injects a **worktree & previous-run handoff snapshot** containing:
- Current branch, commits ahead of base, `git status --short`, and `--stat` against base.
- Previous run exit code / signal / `ws_status` / comment and a bounded log tail—automatically redacted against secret patterns.
- Conflict resolution runs ahead of rework and new tickets; exceeding `review.max_rework_rounds` (default `3`) escalates cleanly to the owner.

### Outer Loop: Codebase Gardener
Instead of repeating the same review comments across PRs, Gardener tracks structured `review_findings` (deduplicated per PR), costly zero-failure checks, and reverts:
- When distinct PR occurrences cross `min_occurrences`, Gardener proposes a `/correct` ticket targeting the highest mechanical enforcement layer (**Architecture → Type → Lint/Static → Test → Docs**), complete with past-failure proof and `AGENTS.md` rule-table updates.
- Approved proposals issue tracked tickets; once shipped, linked findings transition to `encoded` and Gardener tracks the drop in recurrence rate.

---

## Deterministic Host Safety Boundaries

LLMs never decide merges, deploys, or deletions. Deterministic Python modules enforce the guardrails:

- **Clean-archive checks (`tp check`)**: Runs repo-configured commands (or GitHub CI checks) on an unpacked `git archive <head>` copy—never trusting agent self-reports and never mutating the active worktree.
- **Human approval & post-hoc push/merge audit**: Staging merges, `direct`/`promote`/`all` releases, milestones, and the weekday release train execute via deterministic host code after explicit dashboard or CLI approval. Every scan audits for `[KEY]` commits pushed directly to protected branches or PRs merged mid-run—immediately stopping the agent and blocking the ticket.
- **Production-verified cleanup (`tp cleanup`)**: Worktrees are removed **only** after verifying the PR's changes exist in production (`merge` ancestry → `git cherry` → diff reverse-apply → optional code comparison), and never while uncommitted changes, unpushed commits, open PRs, active agents, or listening dev servers remain.
- **Runtime invariants (`tp doctor`)**: Runs every 5 minutes inside `tp tick` and on demand (`bin/tp doctor`) to catch SQLite, worktree, and PR state drift, raising urgent inbox alerts until resolved.

---

## Milestones, Deploy Modes, Chat Artifacts & Usage Telemetry

| Deploy Mode | Flow |
|---|---|
| `staging` | Merges an AI-approved PR targeting the staging branch (e.g., `staging` or `dev`) with a merge commit. |
| `direct` | Merges directly into production (or cherry-picks onto a release branch and syncs back to staging). |
| `promote` | Cherry-picks an already-staged PR's commits onto a release branch targeting production. |
| `all` | Verifies the staging pipeline is green, then opens/merges `staging → <prod>` (or `via: main` + tag/release). |

- **Weekday release train**: Repositories with `train: true` batch staged PRs during the configured window (`release.weekdays` / `release.at`), aborting cleanly on unexpected commits or failed staging pipelines.
- **Coordinated milestones & dev server**: Group multi-ticket releases onto `milestone/<parent>` branches where approved subtasks auto-merge, preview the combined branch via a managed dev server (with `.env` validation and `lsof` port collision checks), and ship together via one milestone PR.
- **Project chat & inline artifacts**: Real-time SSE chat turns attach images (with an in-browser pen/arrow/text annotator) or self-contained `.html` / `.svg` files rendered safely inside `sandbox="allow-scripts"` cards with fullscreen inspection. Long Claude conversations auto-compact after 50 minutes idle above 100k tokens.
- **Live quota bars**: The sidebar footer polls **Claude** (read-only OAuth without token refresh), **Codex** (`codex app-server` stdio), and **Antigravity** (`agy -p /usage`) in background threads without ever exposing tokens or blocking requests.

---

## Dashboard Tour

<details open>
<summary><strong>Kanban Board — Stage Flow, Check Badges &amp; Staging Approval</strong></summary>
<p>Tracks every ticket across <code>Waiting</code>, <code>In Progress</code>, <code>Blocked</code>, <code>PR / Review</code>, <code>Reviewed</code>, and <code>Staged</code>, with live <code>tp check</code> badges, AI review verdicts, and one-click staging merge approval.</p>
<img src="docs/assets/dashboard-board.png" alt="toothpaste Kanban Board" width="100%" />
</details>

<details open>
<summary><strong>AI Reviewer — Evidence-Backed Verdicts &amp; Structured Findings</strong></summary>
<p>Displays full AI review reports citing host <code>tp check</code> timings, diff-scoped findings, and links to posted PR comments.</p>
<img src="docs/assets/dashboard-reviews.png" alt="toothpaste AI Reviewer view" width="100%" />
</details>

<details open>
<summary><strong>Project Chat — Sandboxed Inline HTML/SVG Artifacts</strong></summary>
<p>Streams agent responses via SSE and renders attached <code>.html</code> / <code>.svg</code> files inside isolated <code>sandbox="allow-scripts"</code> cards with preview/code toggle, height resize, download, and fullscreen viewer—alongside live Claude, Codex, and Antigravity quota bars in the sidebar.</p>
<img src="docs/assets/dashboard-chat-artifact.png" alt="toothpaste Project Chat inline HTML artifact preview" width="100%" />
</details>

<details open>
<summary><strong>Routines — Scheduled Automations &amp; Conversational Builder</strong></summary>
<p>Manage cron, interval, daily, and weekly agent routines with <code>on_change</code> / <code>[NO_ALERT]</code> policies, manual triggers, and an AI-assisted routine builder.</p>
<img src="docs/assets/dashboard-automations.png" alt="toothpaste Routines view" width="100%" />
</details>

<details open>
<summary><strong>Codebase Gardener — Recurrence Analysis &amp; Proposal Approval Gate</strong></summary>
<p>Inspect open <code>review_findings</code>, trigger manual analysis or <code>/no-prose</code> audits, and approve or dismiss structural guardrail proposals per repository.</p>
<img src="docs/assets/dashboard-gardener.png" alt="toothpaste Codebase Gardener view" width="100%" />
</details>

---

## Quick Start

### Host Install (macOS launchd / Linux systemd)

Requires Python 3.11+, `git`, logged-in `gh`, and at least one logged-in agent CLI (`claude`, `codex`, or `agy`). On Linux, ensure `systemctl --user` and `lsof` are available.

```bash
gh repo clone bini59/toothpaste ~/tp-work/app
~/tp-work/app/bin/tp setup
```

`tp setup` checks prerequisites, installs `web/dist` (no Node required), starts the background dashboard and 1-minute `tp tick` service, and opens `http://127.0.0.1:43032/#start` to finish onboarding:

1. **Asana** *(optional)* — Connect a Personal Access Token (or disable Asana if using GitHub Issues / Notion only).
2. **GitHub** — Authorize via Device Flow.
3. **Agent CLI** — Confirm active logins for `claude`, `codex`, or `agy`.
4. **Owner Name** — Name used when agents ask `BLOCKED` questions or report summaries.
5. **First Project** — Link repositories, configure checks (`repo.<name>.checks`), and select your ticket source.

All host files live under `~/tp-work/` (`app/`, `worktrees/`, `repos/`, `logs/`) and settings persist in SQLite (`data/tp.db`) with validation, `settings_history`, and automatic JSON backups.

```bash
# Configure isolated host checks and staging -> main deploy for a repository
bin/tp config set repo.web-app.checks '[{"name":"types","cmd":"npm run typecheck"},{"name":"tests","cmd":"npm test"}]'
bin/tp config set repo.web-app.deploy '{"train":true,"modes":["staging","direct","promote","all"],"staging":{"branch":"staging"},"prod":{"branch":"main"}}'
```

### Optional: Docker Mode

Run the dashboard and tick loop inside a non-root container with mandatory GitHub Device Flow login (`TP_ADMINS` / `TP_ORG`) and optional Cloudflare Tunnel exposure:

```bash
gh repo clone bini59/toothpaste tp && cd tp
cp docker/.env.example docker/.env   # set TP_ADMINS=<github_login> and/or TP_ORG=<org>
python3 -m ticket_pilot.docker_update_manager install
```

To mount host agent instructions and skills read-only without leaking credentials, run `bin/tp mode agents --apply` on the host. See [docs/operations.md](docs/operations.md) for host ↔ Docker mode switching (`tp mode`), Cloudflare Tunnel setup, and Linux/macOS details.

### Optional: Native Desktop App (macOS & Windows, GPUI)

A native Rust + GPUI desktop client (`desktop/`) connects to one or more local or remote `toothpaste` servers with full dashboard parity, OS native notifications with deep-linking, system tray / macOS menu bar residency, keyboard shortcuts, and in-app auto-updates.

> [!NOTE]
> Prebuilt desktop release binaries (`.dmg`, `.msi`, `.zip`) are currently **unsigned / unnotarized beta builds**. For the smoothest setup, prefer the **Host Install** or **Docker Mode** web dashboard above, or build the desktop client from source below.

- **Install (macOS Apple Silicon `arm64`)**: Download `toothpaste-<version>-macos-arm64.dmg` from [GitHub Releases](https://github.com/bini59/toothpaste/releases), open the disk image, and drag `toothpaste.app` into `Applications`.
  - Release `.dmg` builds are ad-hoc signed (not Apple notarized yet). On first launch, right-click `toothpaste.app` → **Open** (or run `xattr -dr com.apple.quarantine /Applications/toothpaste.app`).
- **Install (Windows `x64`)**: Download `toothpaste-<version>-windows-x64.msi` (per-user installer, installs to `%LOCALAPPDATA%\Programs\toothpaste` with a Start Menu shortcut) or the portable `toothpaste-<version>-windows-x64.zip` from [GitHub Releases](https://github.com/bini59/toothpaste/releases).
  - Release binaries are not Authenticode-signed yet. If Windows Defender SmartScreen prompts on first run, click **More info** → **Run anyway**.
  - Profiles are stored in `%APPDATA%\toothpaste\profiles.json` and remote server tokens are stored in Windows Credential Manager.
- **OS Native Notifications & Tray / Menu Bar Residency**:
  - Background multi-profile SSE/inbox streams dispatch deduplicated OS native notifications whenever a new alert or unread chat meets each server's `push_min_priority` (default `action`), displaying `[Profile Name] Title` and focusing/deep-linking straight to the matching server profile and view (blocked ticket, chat thread, automation run, etc.) on click.
  - Closing the window keeps the app resident in the Windows system tray or macOS menu bar by default (toggleable in **Settings → Notifications**), showing urgent/action/chat counts in the tooltip and badge (with an urgent dot indicator) plus a context menu (**Open**, **Check for Updates**, **Quit**).
- **Keyboard Shortcuts**:
  - **Command Palette**: `Cmd+K` (macOS) / `Ctrl+K` (Windows) — jump to tickets, projects, views, or server profiles.
  - **UI Scale (`90%–140%`)**: `Cmd+=` / `Cmd+-` / `Cmd+0` (macOS) or `Ctrl+=` / `Ctrl+-` / `Ctrl+0` (Windows).
  - **Chat Send**: `Enter` or `Cmd+Enter` / `Ctrl+Enter` to send, `Shift+Enter` for newline.
- **In-app auto-updates**: On startup (and manually from **Settings → Advanced → App Updates** or the tray **Check for Updates** item), the desktop app checks GitHub Releases for the latest release containing an asset for the current OS/architecture, displays an update banner and sidebar badge when a newer version is available, streams the download with progress, verifies the SHA-256 digest against `desktop-SHA256SUMS.txt`, and performs an OS-specific replacement and relaunch (atomic `.app` swap via `.app.tar.gz` on macOS, `msiexec /i ... /passive` for Windows MSI installs, or PowerShell helper replacement for Windows portable ZIP).
- **Local build & packaging**:
  - macOS requires Rust stable (`rustup`) and Xcode Command Line Tools (`.icns` icons are generated from `web/public/icon-512.png` using built-in `sips` and `iconutil`).
  - Windows requires Rust stable (`x86_64-pc-windows-msvc`), Visual Studio C++ Build Tools, and WiX Toolset v3 for `.msi` builds (pass `-SkipMsi` to build portable `.zip` only; `build.rs` embeds the `.ico` icon from `web/public/icon.svg` and executable metadata automatically).

```bash
# Run directly in development
cd desktop && cargo run -p tp-desktop

# macOS: build and package toothpaste.app + .app.tar.gz + .dmg
desktop/macos/package-macos.sh
desktop/macos/verify-bundle.sh desktop/dist/toothpaste.app desktop/dist/toothpaste-<version>-macos-arm64.dmg --tarball desktop/dist/toothpaste-<version>-macos-arm64.app.tar.gz --expected-arch arm64

# Windows (PowerShell): build and package .msi + portable .zip
pwsh -File desktop/windows/package-windows.ps1
pwsh -File desktop/windows/verify-package.ps1 -ZipPath desktop/dist/toothpaste-<version>-windows-x64.zip -MsiPath desktop/dist/toothpaste-<version>-windows-x64.msi -ExpectedSubsystem gui
```

| Area | GPUI Desktop App (`desktop/`) | Web Dashboard (`web/`) |
|---|---|---|
| **Multi-server profiles & auth** | Local + remote HTTPS switcher, `/api/meta` compatibility banner, GitHub Device Flow (OS Keychain token storage) | Same (browser `localStorage` + PWA shell) |
| **Unified Inbox & Notifications** | All-servers / active-server feed, priority & kind filters, read sync, background SSE + **OS native notifications with deep-linking**, **tray / macOS menu bar residency** | Same + Web Push notifications when closed |
| **Kanban Board, Tickets & Blocked** | Stage columns, ticket detail & timeline, repo assignment, staging approval/override, blocked-ticket reply, project board/tickets/blocked, local dev server controls | Full parity |
| **Milestones & Release** | Milestone Kanban & detail, subtask completion/conflict controls, release candidates, version bumps, diff review, staging/prod deploy | Full parity |
| **Project Chat** | Starred projects, live SSE streaming with polling fallback, stop turn, file/image attachments & image viewer, read cursor sync | Same + image annotation editor & inline HTML/SVG artifact preview (accessible via **Open in Web**) |
| **Automations (Routines) & Gardener** | Routine CRUD, AI builder, run monitoring & logs, Gardener overview, proposals, findings, recurrence metrics & logs | Full parity |
| **Monitoring, Office, Help & Start** | Metrics (overview, trends, comparison, CI/CD, compactions), Reviewers, Logs, System Jobs, Settings History, Office, Help (`/api/guide`), Start onboarding | Full parity |
| **Settings & Updates** | Full global/project/repo settings, server updates, theme & UI scale (`90%–140%`), **in-app desktop auto-updates** (SHA-256 verified) | Full server settings & server updates |

### Useful Diagnostics

```bash
bin/tp doctor                                      # verify DB, worktree, and PR invariants
bin/tp attach KEY                                  # print CLI command to resume a ticket session
bin/tp check --repo <name> --ref origin/main       # test check commands on base branch
```

---

## Documentation

| Document | Contents |
|---|---|
| [docs/architecture.md](docs/architecture.md) | `tp tick`/`tp wake`, stages, handoff snapshots, `tp check`, deploy/train, milestones, cleanup, `tp doctor`, Gardener, usage bars, SQLite schema |
| [docs/operations.md](docs/operations.md) | Host install, Docker mode, Cloudflare Tunnel, `tp mode`, `tp migrate`, Asana/GitHub/Notion setup, `tp update`, settings & full CLI reference |
| [docs/guide.md](docs/guide.md) | In-app Korean user manual (`tp guide [topic]`) |
| [CONTRIBUTING.md](CONTRIBUTING.md) | Local dev setup, preflight checks, issue/PR workflow |
| [SECURITY.md](SECURITY.md) | Threat model, local/LAN/Docker auth boundaries, secret storage, vulnerability reporting |

---

## License

MIT — see [LICENSE](LICENSE). Before publishing or exporting snapshots, run `scripts/oss-check.sh` (or `scripts/export-public.sh <dir>`) to verify zero hardcoded home paths, token-shaped strings, or PEM private keys appear in tracked files (set `OSS_CHECK_EXTRA_PATTERN_FILE` for additional custom patterns).
