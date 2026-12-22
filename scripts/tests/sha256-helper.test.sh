#!/usr/bin/env bash
#
# Stub-based tests for scripts/lib-sha256.sh and scripts/verify-deployment.sh.
# Verifies sha256sum-only, shasum-only, and neither-tool-available paths
# without touching the network.
#
#   bash scripts/tests/sha256-helper.test.sh
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
# shellcheck source=scripts/lib-sha256.sh
# shellcheck disable=SC1091 # shellcheck runs without -x; lib-sha256.sh is linted in scripts/*.sh
source "$root/scripts/lib-sha256.sh"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

bash_bin="$(command -v bash)"
cut_bin="$(command -v cut)"
dirname_bin="$(command -v dirname)"

printf 'sample payload' > "$tmp/sample.bin"

# 1. Environment with sha256sum only (no shasum).
mkdir -p "$tmp/bin-sha256sum"
ln -s "$cut_bin" "$tmp/bin-sha256sum/cut"
{
  printf '#!%s\n' "$bash_bin"
  cat <<'EOF'
printf 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  %s\n' "$1"
EOF
} > "$tmp/bin-sha256sum/sha256sum"
chmod +x "$tmp/bin-sha256sum/sha256sum"

# 2. Environment with shasum only (no sha256sum).
mkdir -p "$tmp/bin-shasum"
ln -s "$cut_bin" "$tmp/bin-shasum/cut"
{
  printf '#!%s\n' "$bash_bin"
  cat <<'EOF'
if [ "$1" != "-a" ] || [ "$2" != "256" ]; then
  echo "unexpected shasum args: $*" >&2
  exit 98
fi
printf 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb  %s\n' "$3"
EOF
} > "$tmp/bin-shasum/shasum"
chmod +x "$tmp/bin-shasum/shasum"

# 3. Environment with neither sha256sum nor shasum, plus a trap stellar stub.
mkdir -p "$tmp/bin-none"
ln -s "$dirname_bin" "$tmp/bin-none/dirname"
{
  printf '#!%s\n' "$bash_bin"
  cat <<'EOF'
echo "unexpected stellar call: $*" >&2
exit 99
EOF
} > "$tmp/bin-none/stellar"
chmod +x "$tmp/bin-none/stellar"

failed=0

got_sha256sum="$(
  export PATH="$tmp/bin-sha256sum"
  hash -r
  require_sha256_tool
  sha256_of "$tmp/sample.bin"
)"
if [ "$got_sha256sum" = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" ]; then
  echo "ok    sha256_of uses sha256sum when only sha256sum is present"
else
  echo "FAIL  sha256sum-only path returned '$got_sha256sum'"
  failed=1
fi

got_shasum="$(
  export PATH="$tmp/bin-shasum"
  hash -r
  require_sha256_tool
  sha256_of "$tmp/sample.bin"
)"
if [ "$got_shasum" = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb" ]; then
  echo "ok    sha256_of falls back to shasum when only shasum is present"
else
  echo "FAIL  shasum-only path returned '$got_shasum'"
  failed=1
fi

code=0
err_out="$(
  export PATH="$tmp/bin-none"
  hash -r
  require_sha256_tool 2>&1
)" || code=$?
if [ "$code" -ne 0 ] && [[ "$err_out" == *"neither sha256sum nor shasum"* ]]; then
  echo "ok    require_sha256_tool fails clearly when neither tool exists"
else
  echo "FAIL  require_sha256_tool missing-tools case (exit $code): $err_out"
  failed=1
fi

code=0
verify_out="$(
  PATH="$tmp/bin-none" "$bash_bin" "$root/scripts/verify-deployment.sh" testnet 2>&1
)" || code=$?
if [ "$code" -eq 1 ] && [[ "$verify_out" == *"neither sha256sum nor shasum"* ]]; then
  echo "ok    verify-deployment.sh fails early before invoking stellar when neither tool exists"
else
  echo "FAIL  verify-deployment.sh early failure check (exit $code): $verify_out"
  failed=1
fi

exit "$failed"
