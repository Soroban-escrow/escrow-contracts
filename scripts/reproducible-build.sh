#!/usr/bin/env bash
#
# Builds the contract Wasm twice, each time from a fresh target directory, and
# fails if the two files differ. A reproducible build is what lets anyone check
# that a deployed Wasm came from this source.
#
#   bash scripts/reproducible-build.sh
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=scripts/lib-sha256.sh
# shellcheck disable=SC1091 # shellcheck runs without -x; lib-sha256.sh is linted in scripts/*.sh
source "$script_dir/lib-sha256.sh"
require_sha256_tool

cd "$script_dir/.."
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

for i in 1 2; do
  echo "==> build $i"
  CARGO_TARGET_DIR="$tmp/target$i" stellar contract build --out-dir "$tmp/out$i" >/dev/null
done

wasm=bounty_escrow.wasm
h1="$(sha256_of "$tmp/out1/$wasm")"
h2="$(sha256_of "$tmp/out2/$wasm")"
echo "build 1: $h1"
echo "build 2: $h2"
if [ "$h1" != "$h2" ]; then
  echo "error: the two builds differ; the build is not reproducible" >&2
  exit 1
fi
echo "ok: reproducible"
