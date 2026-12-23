#!/bin/sh
# Pre-publication check (TP-158): fails when tracked or new, non-ignored files contain hardcoded personal home paths,
# token-shaped strings, PEM private keys, or optional caller-supplied patterns. Run from anywhere: scripts/oss-check.sh
#
# Optional environment variables:
#   OSS_CHECK_EXTRA_PATTERN_FILE  Path to a file of extra POSIX ERE patterns (one per line, matched case-insensitively;
#                                 blank lines and '#' comment lines are ignored).
set -u

extra_file="${OSS_CHECK_EXTRA_PATTERN_FILE:-}"
if [ -n "$extra_file" ]; then
  case "$extra_file" in
    /*) ;;
    *) extra_file="$(pwd)/$extra_file" ;;
  esac
fi

cd "$(dirname "$0")/.." || exit 2

# Hardcoded personal home paths
HOMES='/Users/'
# Token shapes:
# - GitHub classic/OAuth/server/refresh (ghp_/gho_/ghu_/ghs_/ghr_) and fine-grained PAT (github_pat_)
# - OpenAI / Anthropic API keys (sk-...)
# - Slack tokens (xoxb-/xoxp-/xoxa-/xoxr-/xoxs-/xoxe-/...)
# - Asana PAT (1/<gid>:<32 hex> or 2/<gid>/<gid>:<32 hex>)
# - Notion tokens (ntn_... and legacy secret_...)
TOKENS='(^|[^A-Za-z0-9_])(gh[pousr]_[A-Za-z0-9_]{20,}|github_pat_[A-Za-z0-9_]{20,}|sk-[A-Za-z0-9_-]{20,}|xox[a-zA-Z]-[A-Za-z0-9-]{10,}|[0-9]/[0-9]{6,}(/[0-9]{6,})?:[0-9a-fA-F]{32}|ntn_[A-Za-z0-9]{20,}|secret_[A-Za-z0-9]{20,})'
# PEM private key block headers (RSA, EC, DSA, OPENSSH, PKCS#8, ENCRYPTED, PGP, etc.)
PRIVATE_KEYS='-----BEGIN [A-Z0-9 -]*PRIVATE KEY( BLOCK)?-----'

# Allowed hits, one ERE per line, matched against "path:line:text"
ALLOW='^ticket_pilot/mode_env\.py:[0-9]+:HOST_VALUE_RE = r"localhost\|127\\\.0\\\.0\\\.1\|/Users/\|/opt/homebrew\|/Applications/"$
^tests/test_handoff_snapshot\.py:[0-9]+:[[:space:]]*"-----BEGIN RSA PRIVATE KEY-----\\n"$'

tmp_base="${TMPDIR:-/tmp}"
tmp_base="${tmp_base%/}"
tmp_dir=$(mktemp -d "${tmp_base:-/}/oss-check.XXXXXX") || exit 2
trap 'rm -rf "$tmp_dir"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
raw_hits="$tmp_dir/hits.txt"
sorted_hits="$tmp_dir/sorted-hits.txt"
: > "$raw_hits"

scan() {
  git grep --no-color -n -I -E --untracked "$@" -- . ':!scripts/oss-check.sh' >> "$raw_hits"
  rc=$?
  if [ "$rc" -gt 1 ]; then
    echo "oss-check: git grep failed (exit $rc)" >&2
    exit "$rc"
  fi
}

scan -e "$HOMES"
scan -e "$TOKENS"
scan -e "$PRIVATE_KEYS"

if [ -n "$extra_file" ]; then
  if [ ! -r "$extra_file" ] || [ -d "$extra_file" ]; then
    echo "oss-check: OSS_CHECK_EXTRA_PATTERN_FILE is not readable: $extra_file" >&2
    exit 2
  fi
  extra_nocrlf="$tmp_dir/extra-nocrlf.txt"
  extra_clean="$tmp_dir/extra-patterns.txt"
  if ! tr -d '\r' < "$extra_file" > "$extra_nocrlf"; then
    echo "oss-check: failed to read OSS_CHECK_EXTRA_PATTERN_FILE: $extra_file" >&2
    exit 2
  fi
  grep -v -E '^[[:space:]]*(#|$)' "$extra_nocrlf" > "$extra_clean"
  rc=$?
  if [ "$rc" -gt 1 ]; then
    echo "oss-check: failed to filter OSS_CHECK_EXTRA_PATTERN_FILE (exit $rc)" >&2
    exit "$rc"
  fi
  if [ -s "$extra_clean" ]; then
    scan -i -f "$extra_clean"
  fi
fi

if ! sort -u "$raw_hits" > "$sorted_hits"; then
  echo "oss-check: failed to sort matches" >&2
  exit 2
fi
hits=$(grep -v -E "$ALLOW" "$sorted_hits")
rc=$?
if [ "$rc" -gt 1 ]; then
  echo "oss-check: allowlist filter failed (exit $rc)" >&2
  exit "$rc"
fi

if [ -n "$hits" ]; then
  printf '%s\n' "$hits"
  echo "oss-check: $(printf '%s\n' "$hits" | wc -l | tr -d ' ') line(s) above; fix them or add an exception in scripts/oss-check.sh" >&2
  exit 1
fi
echo "oss-check: ok"
