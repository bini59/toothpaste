#!/usr/bin/env bash
# Fast local preflight checks scoped to changed files (TOOTHPASTE-590).
# Usage: scripts/preflight.sh [--base <ref>] [--all]
set -euo pipefail

cd "$(dirname "$0")/.."

base_ref=""
run_all=0

usage() {
  cat <<'EOF'
Usage: scripts/preflight.sh [--base <ref>] [--all]

Runs fast local checks before pushing or marking a PR in-review:
  - Always: scripts/oss-check.sh
  - Python changed (*.py, pyproject.toml, bin/*): ruff check . and pyright
  - Web changed (web/*): (cd web && npm run check)
  - Desktop changed (desktop/*): (cd desktop && cargo clippy --workspace --all-targets -- -D warnings)

Options:
  --base <ref>  Diff committed changes against <ref>...HEAD (default: auto-detect origin/staging, origin/main, staging, main)
  --all         Run all fast checks regardless of changed files
  -h, --help    Show this help message
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --base)
      if [ "$#" -lt 2 ] || [ -z "${2:-}" ]; then
        echo "preflight: --base requires a git ref" >&2
        exit 2
      fi
      base_ref="$2"
      shift 2
      ;;
    --base=*)
      base_ref="${1#--base=}"
      if [ -z "$base_ref" ]; then
        echo "preflight: --base requires a git ref" >&2
        exit 2
      fi
      shift
      ;;
    --all)
      run_all=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "preflight: unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

run_py=0
run_web=0
run_desktop=0

if [ "$run_all" -eq 1 ]; then
  run_py=1
  run_web=1
  run_desktop=1
else
  if [ -n "$base_ref" ]; then
    if ! git rev-parse --verify "${base_ref}^{commit}" >/dev/null 2>&1; then
      echo "preflight: invalid --base ref: $base_ref" >&2
      exit 2
    fi
  else
    for cand in origin/staging origin/main staging main; do
      if git rev-parse --verify "${cand}^{commit}" >/dev/null 2>&1; then
        base_ref="$cand"
        break
      fi
    done
  fi

  changed="$(
    {
      if [ -n "$base_ref" ] && git rev-parse --verify HEAD >/dev/null 2>&1; then
        if git merge-base "$base_ref" HEAD >/dev/null 2>&1; then
          git -c core.quotepath=false diff --name-only --no-renames "$base_ref...HEAD"
        else
          echo "preflight: warning: no merge base between $base_ref and HEAD; checking working tree only" >&2
        fi
      fi
      git -c core.quotepath=false diff --name-only --no-renames
      git -c core.quotepath=false diff --cached --name-only --no-renames
      git -c core.quotepath=false ls-files --others --exclude-standard
    } | sort -u
  )"

  if [ -n "$base_ref" ]; then
    echo "preflight: base=$base_ref"
  else
    echo "preflight: base=(none; checking working tree only)"
  fi

  while IFS= read -r path; do
    [ -n "$path" ] || continue
    case "$path" in
      *.py|pyproject.toml|bin/*) run_py=1 ;;
    esac
    case "$path" in
      web/*) run_web=1 ;;
    esac
    case "$path" in
      desktop/*) run_desktop=1 ;;
    esac
  done <<< "$changed"
fi

start_ts="$(date +%s)"
passed=""
failed=""
skipped=""

record_pass() { passed="${passed}${passed:+ }$1"; }
record_fail() { failed="${failed}${failed:+ }$1"; }
record_skip() { skipped="${skipped}${skipped:+ }$1"; }

run_check() {
  local name="$1"
  shift
  echo "==> preflight: $name"
  local t0
  t0="$(date +%s)"
  if "$@"; then
    echo "    ok (${name}: $(( $(date +%s) - t0 ))s)"
    record_pass "$name"
  else
    echo "    FAIL (${name}: $(( $(date +%s) - t0 ))s)" >&2
    record_fail "$name"
  fi
}

# Always run OSS/secret check
run_check "oss-check" scripts/oss-check.sh

if [ "$run_py" -eq 1 ]; then
  if command -v ruff >/dev/null 2>&1; then
    run_check "ruff" ruff check .
  else
    echo "preflight: ERROR: 'ruff' not found on PATH (rebuild the Docker image or install [dependency-groups].dev from pyproject.toml)" >&2
    record_fail "ruff(missing)"
  fi

  if command -v pyright >/dev/null 2>&1; then
    run_check "pyright" pyright
  else
    echo "preflight: ERROR: 'pyright' not found on PATH (rebuild the Docker image or install [dependency-groups].dev from pyproject.toml)" >&2
    record_fail "pyright(missing)"
  fi
else
  record_skip "ruff"
  record_skip "pyright"
fi

if [ "$run_web" -eq 1 ]; then
  if ! command -v npm >/dev/null 2>&1; then
    echo "preflight: ERROR: 'npm' not found on PATH" >&2
    record_fail "web-check(missing-npm)"
  elif [ ! -d web/node_modules ]; then
    echo "preflight: ERROR: web/node_modules not found (run 'cd web && npm ci' first)" >&2
    record_fail "web-check(missing-node_modules)"
  else
    run_check "web-check" bash -c 'cd web && npm run check'
  fi
else
  record_skip "web-check"
fi

if [ "$run_desktop" -eq 1 ]; then
  if ! command -v cargo >/dev/null 2>&1; then
    echo "preflight: ERROR: 'cargo' not found on PATH" >&2
    record_fail "desktop-clippy(missing-cargo)"
  else
    run_check "desktop-clippy" bash -c 'cd desktop && cargo clippy --workspace --all-targets -- -D warnings'
  fi
else
  record_skip "desktop-clippy"
fi

elapsed=$(( $(date +%s) - start_ts ))
echo "preflight: summary (${elapsed}s) | passed: ${passed:-none} | skipped: ${skipped:-none} | failed: ${failed:-none}"
if [ -n "$failed" ]; then
  exit 1
fi
