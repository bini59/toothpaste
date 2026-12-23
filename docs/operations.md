# Operations, Setup & CLI Reference

> [← Back to README](../README.md) · [한국어 README](../README.ko.md) · [Architecture & Internals](architecture.md)

This guide covers host installation, Docker mode, Cloudflare Tunnel exposure, host <-> Docker switching, ticket source credentials, automated updates, settings management, and the complete `bin/tp` CLI reference.

---

## 1. Host Installation (`tp setup`)

Supported host platforms: **macOS** (launchd user agents) and **Linux with systemd** (systemd user units, tested on Ubuntu). Optional: **Docker**. Windows and WSL are not supported.

### Prerequisites
`bin/tp setup` validates all prerequisites before changing anything:
- **Python 3.11+** (`python3`): On macOS, install [python.org Python 3](https://www.python.org/downloads/macos/) (see [macOS Python & Local Network](#macos-python--local-network-permission) below).
- **`git` and `gh`**: Authenticated via `gh auth login`.
- **At least one agent CLI**: `claude`, `codex`, or `agy`, logged in.
- **Linux only**: A working `systemctl --user` session (log in directly over SSH or desktop, not `su`) and `lsof`.

### Install Steps
```bash
gh repo clone bini59/toothpaste ~/tp-work/app
~/tp-work/app/bin/tp setup
```

`bin/tp setup` is idempotent:
1. Runs prechecks for Python, `git`, `gh`, agent CLIs, and Linux `systemd`/`lsof`.
2. Ensures `web/dist` exists (downloads the release's `web-dist.tar.gz` asset or runs `npm ci && npm run build`).
3. Chooses `dashboard_port` (defaults to `43032`, or the next free port if occupied).
4. Installs and starts `launchd/install.sh` (hands over to `systemd/install.sh` on Linux), waiting for `/api/state`.
5. Opens `http://127.0.0.1:<port>/#start` (or prints the URL on headless servers) for onboarding: Asana (optional), GitHub Device Flow, active agent check, owner name, and first project.

### Directory Layout (`~/tp-work/`)
Paths avoid a leading dot because static dev servers reject dot-prefixed folders:
```text
~/tp-work/
  app/         toothpaste checkout (with data/)
  worktrees/   <repo>/<ticket slug>          (setting: worktree_root)
  repos/       repos cloned by onboarding    (setting: clone_root)
  logs/        dashboard.log, tick.log       (override with TP_LOG_DIR)
```

### macOS Python & Local Network Permission
Install from python.org, run `Install Certificates.command` in `/Applications/Python 3.x/`, and grant Python **Local Network** permission under **System Settings -> Privacy & Security** (if the checkout is inside `~/Desktop`, also grant Full Disk Access to `/Library/Frameworks/Python.framework/Versions/Current/Resources/Python.app`). `install.sh` prefers `/Library/Frameworks/Python.framework/Versions/Current/bin/python3` over Homebrew Python because Homebrew's ad-hoc signature loses Local Network permissions on every upgrade (`No route to host`).

### Linux (`systemd` User Units)
`systemd/install.sh` installs `ticket-pilot-dashboard.service`, `ticket-pilot-tick.service`, and `ticket-pilot-tick.timer` (1-minute interval) into `~/.config/systemd/user/`.
- Enable linger so services continue running after logout: `sudo loginctl enable-linger $USER` (`tp setup` warns without running `sudo`).
- Restart manually: `systemctl --user restart ticket-pilot-dashboard`.
- Secrets are stored in `~/.config/ticket-pilot/secrets.json` (mode `0600` in a `0700` directory; `tp` refuses wider permissions; `ASANA_PAT` env var overrides).

### Manual Host Install (Without `tp setup`)
```bash
mkdir -p web/dist
gh release download "$(git describe --tags --abbrev=0)" -p web-dist.tar.gz -O - | tar -xz -C web/dist
./launchd/install.sh
```
For local UI development with hot reload, run `cd web && npm ci && npm run dev` (proxies `/api` to `:43032`). On macOS, `launchd/install.sh` also disables any legacy automation pointing at the same `bin/tp` checkout so ticks never double-dispatch. Restart the dashboard after Python edits with `launchctl kickstart -k gui/$(id -u)/com.ticket-pilot.dashboard`.

---

## 2. Docker Mode (`docker/`)

`docker/Dockerfile` (Debian slim, Node LTS, Python 3, `git`, `gh`, `pnpm`/`yarn` via corepack, Rust stable via rustup with Linux GPUI/keyring build deps, `claude`, `codex`, built `web/dist`, non-root user `node`) and `docker/compose.yaml` run both the dashboard and the 1-minute tick loop in a single `tp run` process (`stop_grace_period: 5m`).

### Fresh Docker Install
```bash
gh repo clone bini59/toothpaste tp && cd tp
cp docker/.env.example docker/.env      # set TP_ADMINS=<github_login> and/or TP_ORG=<org>
python3 -m ticket_pilot.docker_update_manager install
(cd docker && docker compose exec tp git config --global user.name "<name>")
(cd docker && docker compose exec tp git config --global user.email "<email>")
```
Open `http://127.0.0.1:${TP_PORT:-3032}` and sign in with GitHub.

### Docker Auth, Volumes & Constraints
- **Mandatory login (`TP_MODE=docker`)**: Every request—including `127.0.0.1`—requires GitHub Device Flow login from `TP_ADMINS` (comma-separated) or `TP_ORG` members. If both are empty, `tp run` exits with a message. Admin-only operations (force logout, updates, tunnel status) require `TP_ADMINS`. Writes enforce `Origin == Host`.
- **Named volumes**: `tp-data` (`data/`: `tp.db`, logs, `secrets.json`, `gh` config), `tp-home` (`/home/node`), `tp-work` (`worktrees/`, `repos/`). **Never bind-mount a single `tp.db` between host and container**—SQLite file locks do not cross Docker Desktop bind mounts and will corrupt the database.
- **Dashboard updates (`Settings -> Advanced -> Update`)**: `TP_ADMINS` users can update from the dashboard via the host `docker_update_manager`, which pulls the published GHCR image and refuses to interrupt active runs. For manual Compose maintenance, pass `-f compose.yaml` (plus `-f compose.override.yaml` if present) and `-f compose.update.yaml` from `docker/`.
- **Pinned toolchain & agent CLI build ARGs**: `docker/Dockerfile` installs `rustup-init` from the official Rust archive with per-architecture SHA-256 verification (`RUSTUP_VERSION`, `RUSTUP_INIT_SHA256_AMD64`, `RUSTUP_INIT_SHA256_ARM64`, `RUST_TOOLCHAIN=stable`) and pins agent CLIs via `CLAUDE_CODE_VERSION` and `CODEX_VERSION`. `/usr/local/rustup` and `/usr/local/cargo` stay root-owned and read-only for `node` (`CARGO_HOME=/home/node/.cargo` remains writable for crate caches). Local builds can override versions with `--build-arg`; release builds (`release.yml`) and `docker_update_manager` pull images built with the committed defaults (bump defaults in `docker/Dockerfile` via a PR to `staging` so `staging-docker`/`staging-mode` CI verifies them before release).
- **Disabled in Docker mode**: `tp setup`, `tp migrate`, `tp update`, LAN sharing, and system automation inspection.
- **Limits**: Stopping or rebuilding the container stops active agents inside it; repositories whose agents require a Docker daemon are unsupported inside the container; macOS Docker Desktop volume I/O is slower than native host execution.

### Sharing Host Agent Settings (`tp mode agents`)
Run `bin/tp mode agents` (preview) then `bin/tp mode agents --apply` on the host to generate `docker/compose.override.yaml` (gitignored, signed with `# tp-sha256:`) mounting host agent instructions, skills, and configs **read-only** under `/home/node`:
- Mounted entries (when present): `~/.claude/{CLAUDE.md,settings.json,agents,skills,commands}`, `~/.codex/{config.toml,AGENTS.md,AGENTS.override.md,skills,prompts}` (honoring `CLAUDE_CONFIG_DIR` / `CODEX_HOME`), `~/.agents/skills`, and `~/.gemini/{GEMINI.md,AGENTS.md,settings.json,commands,skills,config/{GEMINI.md,AGENTS.md,mcp_config.json,skills},antigravity-cli/{settings.json,skills}}`.
- **Logins & runtime state are never mounted** (`.credentials.json`, `auth.json`, `projects/`, `sessions/`, caches, `~/.claude.json`): sharing live OAuth refresh tokens across host and container logs sessions out. Log agents into the container via **Settings -> Agents -> Active Accounts** (Codex Device Flow, Claude `setup-token` / API key, or Gemini API key).
- Folders containing any login/credential file (`.netrc`, `id_rsa`, `.env`, `auth.json`, `.credentials.json`, etc.) or >5,000 entries are skipped with warnings; symlinks escaping a mounted directory or referencing localhost/host paths are flagged in the preview. While mounted `:ro`, container skill/instruction/MCP editors cannot edit those files and bundled skill sync skips mounted skill directories (run `bin/tp skills sync` on the host instead).

---

## 3. Public Exposure: Cloudflare Tunnel

Available in **Docker mode only** (host installs trust `127.0.0.1` without authentication and must never be exposed publicly). The `tunnel` Compose profile adds a `cloudflared` container while keeping the host port bound to `127.0.0.1`:

1. In Cloudflare Zero Trust -> Networks -> Tunnels, create a tunnel and copy its token into `docker/.env` as `TUNNEL_TOKEN`.
2. Add a public hostname (e.g., `tp.example.com`) pointing to `http://tp:3032`.
3. Set `TP_PUBLIC_URL=https://tp.example.com` (`https://` origin with no path) in `docker/.env` and start from `docker/`:
   ```bash
   docker compose -f compose.yaml -f compose.update.yaml --profile tunnel up -d
   ```
   (Include `-f compose.override.yaml` before `-f compose.update.yaml` if present.)
4. **Strongly recommended**: Put a **Cloudflare Access** policy (company email or IdP) in front of the hostname as a second gate before GitHub login.
5. **Security note**: Anyone who signs in can execute commands inside the container via chat agents and access tokens stored in the container.

When `TP_PUBLIC_URL` is set, session cookies gain `Secure`, write `Origin` checks accept `TP_PUBLIC_URL` or `http://127.0.0.1:<port>`, login events log `Cf-Connecting-IP` (for auditing only, never access decisions), and **Settings -> Advanced -> Public Exposure** displays tunnel readiness (`:2000/ready`).

---

## 4. Switching Execution Modes: Host <-> Docker (`tp mode`)

```bash
bin/tp mode                              # check Docker daemon, Compose v2, disk, CPU, file sharing
bin/tp mode docker [--admins a,b]        # dry-run preview (mounts, admins, warnings)
bin/tp mode docker --apply [--admins a,b]
bin/tp mode host [--apply]               # run on the host to migrate back from Docker
bin/tp mode agents [--apply]             # re-sync read-only host agent settings into override
```

- **Host -> Docker**: Refuses while any ticket agent, automation, chat, dev server, or `tp check` is active. Stops launchd/systemd services, backs up `tp.db` to `data/backups/`, mounts `repos.path`, `worktree_root`, `clone_root`, and `~/.gitconfig` (`:ro`) at the **exact same absolute paths**, writes `docker/.env`, migrates `tp.db` and keychain/file secrets into `tp-data`, boots Compose, waits for `/api/state` (`401`), and `chmod 444`s the host `tp.db` as a read-only backup.
- **Docker -> Host**: Gracefully stops the container (`docker compose stop`), backs up the host DB, copies `tp.db` and secrets back from `tp-data`, runs `docker compose down` (volumes remain unless `-v` is passed), and restores host services if previously installed.
- Progress is checkpointed in `~/tp-work/mode-state.json` (logs in `~/tp-work/logs/mode.log`), so rerunning the same command resumes after failures.

---

## 5. Moving an Existing Install (`tp migrate`)

Moving folders manually breaks absolute DB paths, git worktree links, launchd plists, and Claude session directories. Use `tp migrate` instead:

```bash
bin/tp migrate --to ~/tp-work          # dry-run preview
bin/tp migrate --to ~/tp-work --apply  # execute when nothing is running
```

`--apply` backs up `tp.db`, moves `worktree_root` and the checkout (`data/`), runs `git worktree repair` across registered repositories, updates absolute text paths in SQLite (`worktree_root`, `clone_root`), copies `~/.claude/projects/<path>` session directories so `claude --resume` keeps working, and reinstalls host services. Repositories themselves (`repos.path`) stay untouched. Progress is saved in `<to>/migrate-state.json` so re-running resumes safely.

---

## 6. Ticket Sources & Credentials

### Asana
- Store a Personal Access Token via **Settings -> Asana** (saved to macOS Keychain `ticket-pilot-asana` or Linux/Docker `secrets.json`), via `ASANA_PAT`, or via terminal:
  ```bash
  security add-generic-password -U -s ticket-pilot-asana -a asana -w
  ```
- Tag tasks assigned to you with `asana_tag` (default `tp`) to dispatch automatically, or disable Asana completely in Settings if using GitHub Issues or Notion exclusively.

### GitHub Issues & Custom OAuth
- Projects with `source: github` sync open issues labeled `tp` (or `github_issues` repo prefix mappings, key `<PREFIX>-<n>`, gid `gh:<owner/repo>#<n>`). Removing the label drops the ticket; production verification comments on and closes the issue.
- GitHub Device Flow uses the built-in public OAuth client ID by default. To use your own GitHub OAuth App (with **Enable Device Flow** checked), store its client ID in `data/github-oauth.json` (`{"client_id": "<id>"}`) or Keychain (`security add-generic-password -U -s ticket-pilot-github-oauth -a client_id -w <id>`).

### Notion
- Connect a Notion workspace via **Settings -> Notion** (or `bin/tp notion-app` for self-hosted OAuth app credentials) and bind a project's `source: notion` to a Notion database/data source ID and status/milestone mappings (`docs/guide.md`).

---

## 7. Versioning, Branch Protection & `tp update`

- Releases are git tags `vX.Y.Z` created when a verified `staging -> main` PR merges and `.github/workflows/release.yml` confirms the `test` workflow (`deployment-tests-passed`) passed on the exact tested tree.
- **Branch protection for `main`**: Require pull requests and the `deployment-tests-passed` status check, enable **Require branches to be up to date before merging** and **Do not allow bypassing the above settings**, leave the bypass list empty, and allow merge commits. After releasing, open a `main -> staging` PR and select **Create a merge commit** (even when fast-forwardable) so the exact `main` SHA becomes an ancestor of `staging`.
- Add a `minor` or `major` PR label before merging to bump beyond patch; `release.yml` tags `main`, publishes the GitHub Release + `web-dist.tar.gz`, and pushes the GHCR Docker image.
- **Host updates**: `bin/tp update` (or `--to <tag|sha>`, `--build`) fast-forwards `main`, swaps `web/dist` atomically from `web-dist.tar.gz` (or rebuilds when `--build` is passed), and restarts services. `tp tick` checks tags every `update.check_min` minutes (default `360`; manual trigger via `POST /api/update/check`), and `update.auto` auto-applies releases when the checkout is clean on `main`.
- **OSS export check**: `scripts/export-public.sh <empty-dir>` exports `HEAD` via `git archive` (honoring `.gitattributes`) and runs `scripts/oss-check.sh` to guard against hardcoded home paths, token-shaped strings, PEM private keys, and optional custom patterns (`OSS_CHECK_EXTRA_PATTERN_FILE`).

---

## 8. Settings (`data/tp.db`, `tp config`)

Settings live in SQLite (`config_global`, `config_repos`, `config_projects`, `config_project_repos`, `config_hidden`, `settings_history`), never in git. On first start of an empty DB, `config/settings.json` and `config/project_map.json` are imported once if present (`config/*.example.json` show formats). Every edit is validated before saving, logged in `settings_history`, and backed up to `data/backups/config-<time>.json` (last 50 kept).

```bash
bin/tp config get [PATH]                  # inspect all settings or a dotted path
bin/tp config set PATH JSON [--dry-run]   # e.g. repo.web-app.deploy.staging.branch '"staging"' (null unsets)
bin/tp config export [FILE]               # export {"settings": ..., "project_map": ...}
bin/tp config import FILE                 # import export or data/backups/config-*.json
bin/tp config history [SCOPE]             # SCOPE = global | <repo> | project:<id>
```

Key path namespaces:
- `global.<key>` (`agent`, `agents.{work,review,check}`, `max_active_runs`, `worktree_root`, `branch_prefix`, `clone_root`, `agent_max_min`, `agent_max_tool_calls`, `agent_max_tokens`, `agent_instructions`, `agent_asana_write`, `theme`, `review.*`, `check.*`, `release.*`, `deploy.deploy_timeout_min`, `update.*`, `garden.*`, `notifications.*`, `lan_share.*`)
- `repo.<name>.<path|github|description|setup|worktree_base|agent|agent_instructions|auto_setup|dev|depends_on|garden|checks|ci|review|deploy|links>`
- `project.<id>.<name|source|asana_gid|repos|confidence|note>`

---

## 9. Complete CLI Reference (`bin/tp`)

```bash
# Core pipeline & daemon
bin/tp setup                                       # idempotent host install (launchd/systemd + web/dist + start)
bin/tp serve [--port N]                            # start local dashboard HTTP server
bin/tp run                                         # dashboard + 1-min tick in one process (Docker entrypoint)
bin/tp tick [--only dispatch review diff cleanup gardener] [--wake ...] [--force]
bin/tp wake <dispatch|review|diff|cleanup|gardener|release>
bin/tp doctor [--json]                             # verify runtime DB, worktree, and PR invariants

# Tickets, sync, dispatch & agent workspace
bin/tp sync | scan | dispatch [--dry-run] [--only KEY]
bin/tp list [--stage queued needs_repo ...] [--json]
bin/tp show KEY                                    # JSON details for a ticket or milestone
bin/tp assign KEY REPO | skip KEY | unskip KEY | drop KEY
bin/tp adopt KEY <worktree name|path>              # link an existing manual worktree
bin/tp attach KEY                                  # print command to resume ticket agent session
bin/tp ws-set --status in-review|todo --comment "..."
bin/tp ticket create --project ID --title TITLE [--body BODY] [--parent KEY | --milestone KEY]
bin/tp milestone create --project ID --title TITLE [--subtask TITLE]...
bin/tp milestone-done <parent_gid>

# Checks, AI reviews, findings & Gardener
bin/tp check [--pr URL [--sha SHA]] [--repo NAME --ref REF]
bin/tp check-override KEY "reason"
bin/tp review-queue --json | review-start --pr URL
bin/tp review-save --pr URL --sha SHA --verdict approve|changes|blocked --summary "..." --file review.md [--shot a.png ...] [--findings f.json] [--no-post]
bin/tp review-findings list|summary|update ...
bin/tp gardener status|queue|propose|record|prose-audit ...
bin/tp screenshot --url URL --out shot.png [--repo DIR] [--device "iPhone 12"] [--js EXPR] [--wait-ms N]

# Approvals, deploys, tracking & cleanup
bin/tp approve KEY [--cancel] [--override "..."] [--override-review "..."] | approvals
bin/tp milestones | deploy {staging|direct|promote|all|preview} [--ticket KEY] [--repo NAME]
bin/tp deploys | deploy-cancel ID | release-tick [--force] | release-status
bin/tp diff-scan | diff-queue --json | diff-note --repo R --head SHA --level ok|check|hold --file note.md
bin/tp track | cleanup [--dry-run] | cleanup-queue --json | cleanup-verdict --path P --prod-sha S --verdict live|not_live --note "..."

# Chat, routines, dev server, integrations, settings & maintenance
bin/tp chat ...                                    # project chat & `tp chat attach <path>...`
bin/tp routine ...                                 # manage user-defined scheduled routines
bin/tp dev ...                                     # manage milestone/worktree dev servers
bin/tp asana comment|create|update|tag ... | notion ... | notion-app ...
bin/tp config get|set|export|import|history ...
bin/tp skills sync                                 # sync bundled skills to agent global dirs
bin/tp mode [docker|host|agents] [--apply] | migrate --to DIR [--apply]
bin/tp update [--to TAG|SHA] [--build] | guide [topic] | mark ...
```
