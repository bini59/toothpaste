# Contributing to toothpaste

Thank you for your interest in contributing to **toothpaste**! This guide covers local development setup, required verification checks, and the issue/PR workflow.

> [!IMPORTANT]
> **Security vulnerabilities**: Do **not** open a public issue or PR for security reports. Follow the private reporting process in [SECURITY.md](SECURITY.md#reporting-a-vulnerability).

---

## Local Development Setup

toothpaste has three components in this repository:

### 1. Host Runtime & CLI (Python 3.11+, stdlib only)

- **Requirements**: Python 3.11+, `git`, and the GitHub CLI (`gh`).
- Runtime code in `ticket_pilot/` and `bin/tp` uses **only the Python standard library** — do not add third-party runtime dependencies.
- Dev tools (`ruff`, `pyright`) are defined in `pyproject.toml` under `[dependency-groups].dev`:
  ```bash
  # Optional: install lint/typecheck tools into a local venv
  python3 -m venv .venv && source .venv/bin/activate
  pip install "ruff==0.17.6" "pyright==1.1.414"
  ```
- Offline sync testing (uses a temporary SQLite DB):
  ```bash
  TP_DB=/tmp/tp-dev.db bin/tp config set global.asana_workspace_gid '"1"'
  TP_DB=/tmp/tp-dev.db TP_ASANA_FIXTURE=<fixture.json> bin/tp sync
  ```

### 2. Web Dashboard (`web/`, React + Vite + TypeScript)

- **Requirements**: Node.js and `npm`.
  ```bash
  cd web
  npm ci
  npm run dev     # start Vite dev server
  npm run build   # typecheck (tsc --noEmit) and build web/dist
  ```

### 3. Desktop App (`desktop/`, Rust + GPUI)

- **Requirements**: Rust stable (`rustup`), plus platform build tools:
  - **macOS**: Xcode Command Line Tools.
  - **Windows**: Visual Studio C++ Build Tools (and WiX Toolset v3 only if packaging `.msi`).
  ```bash
  cd desktop
  cargo run -p tp-desktop
  ```
- See [README.md](README.md#optional-native-desktop-app-macos--windows-gpui) for packaging scripts (`package-macos.sh` / `package-windows.ps1`).

---

## Required Checks Before Opening a PR

Run the fast preflight script scoped to your changed files first:

```bash
scripts/preflight.sh
# Or explicitly pass a base branch / run all fast checks:
scripts/preflight.sh --base origin/main
scripts/preflight.sh --all
```

Full check suite by area:

| Area | Command | What it verifies |
|---|---|---|
| **OSS / Secret Hygiene** *(always required)* | `scripts/oss-check.sh` | No hardcoded home paths, token-shaped strings, or PEM private keys in tracked/new files (plus optional `OSS_CHECK_EXTRA_PATTERN_FILE`) |
| **Python lint & types** | `ruff check . && pyright` | Style rules and strict typing for listed modules in `pyproject.toml` |
| **Python unit & invariant tests** | `python3 scripts/run_unit_tests.py` *(or `--changed`)* | Unit tests, API contracts, architecture boundaries, and guide sync invariants |
| **Web dashboard** | `cd web && npm run check` | Biome lint, Knip unused-export check, and `*.check.*` node tests (also run `npm run build` for UI changes) |
| **Desktop app** | `cd desktop && cargo test --workspace` | Unit & backend contract tests (plus `cargo clippy --workspace --all-targets -- -D warnings`) |

---

## Project Conventions

- Read [AGENTS.md](AGENTS.md) before making architectural or workflow changes.
- **User-facing docs**: When changing pipeline stages, CLI commands, web/desktop navigation, or chat defaults, update [docs/guide.md](docs/guide.md) in the same PR (enforced by `tests/test_repo_invariants.py`).
- **Host safety boundaries**: Keep merges, deploys, worktree deletion, and invariant checks in deterministic host Python code — never in agent prompts.
- **Asana**: Do not add new Asana write paths unless explicitly requested.
- **Architecture & hygiene**: Respect one-way layer imports and avoid unused Python symbols (`tests/test_repo_invariants.py` enforces these).

---

## Issues, Feature Requests & Pull Request Workflow

1. **Bug reports**: Open an issue using the [Bug report](.github/ISSUE_TEMPLATE/bug_report.md) template. Include your OS, run mode (host/Docker), version, agent CLI version, and redacted logs.
2. **Feature requests**: Open an issue using the [Feature request](.github/ISSUE_TEMPLATE/feature_request.md) template describing the problem and proposed solution.
3. **Pull requests**:
   - Fork the repository and create a branch from `main` (or the relevant milestone branch when coordinated).
   - Keep changes focused and minimal; avoid unrelated edits.
   - Run the applicable checks above and verify `scripts/oss-check.sh` passes.
   - Open a PR using [.github/PULL_REQUEST_TEMPLATE.md](.github/PULL_REQUEST_TEMPLATE.md) and fill out the testing, risk, and checklist sections.
   - **Never** commit secrets, tokens, personal data, or local `.env` files.
4. **Security reports**: Report vulnerabilities privately via [SECURITY.md](SECURITY.md#reporting-a-vulnerability) (**Security → Report a vulnerability** on GitHub).

---

## Related Documentation

- [README.md](README.md) / [README.ko.md](README.ko.md) — Overview and installation
- [docs/architecture.md](docs/architecture.md) — Pipeline architecture and internals
- [docs/operations.md](docs/operations.md) — Host/Docker operations, Tunnel setup, CLI reference
- [docs/guide.md](docs/guide.md) — In-app Korean user manual
- [SECURITY.md](SECURITY.md) — Threat model and private vulnerability reporting
