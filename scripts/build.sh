#!/usr/bin/env bash
# Optimized wasm build; prints hash and size.
set -euo pipefail
script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=scripts/lib-sha256.sh
# shellcheck disable=SC1091 # shellcheck runs without -x; lib-sha256.sh is linted in scripts/*.sh
source "$script_dir/lib-sha256.sh"
require_sha256_tool

cd "$script_dir/.."

stellar contract build --locked
W=target/wasm32v1-none/release/bounty_escrow.wasm
if command -v wasm-opt >/dev/null 2>&1; then
  wasm-opt -Oz "$W" -o "$W"
fi
echo "size: $(wc -c < "$W") bytes"
hash="$(sha256_of "$W")"
echo "sha256: $hash"
