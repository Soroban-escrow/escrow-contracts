#!/usr/bin/env bash
# Fails if the built contract Wasm exceeds the configured size ceiling.
# The default ceiling is read from the repository-root `wasm-size-limit` file
# (bytes) so the script, Makefile and CI share one source of truth.
# Override with MAX_WASM_BYTES for a one-off run.
set -euo pipefail
cd "$(dirname "$0")/.."

WASM=${WASM:-target/wasm32v1-none/release/bounty_escrow.wasm}
LIMIT_FILE=${WASM_SIZE_LIMIT_FILE:-wasm-size-limit}

if [ -n "${MAX_WASM_BYTES:-}" ]; then
  ceiling_source="MAX_WASM_BYTES"
else
  if [ ! -f "$LIMIT_FILE" ]; then
    echo "error: Wasm size limit file not found at $LIMIT_FILE" >&2
    exit 1
  fi
  MAX_WASM_BYTES="$(tr -d '[:space:]' < "$LIMIT_FILE")"
  ceiling_source="$LIMIT_FILE"
fi

if ! [[ "$MAX_WASM_BYTES" =~ ^[0-9]+$ ]] || (( MAX_WASM_BYTES == 0 )); then
  echo "error: invalid Wasm size ceiling '$MAX_WASM_BYTES' from $ceiling_source (expected a positive integer in bytes)" >&2
  exit 1
fi

if [ ! -f "$WASM" ]; then
  echo "error: $WASM not found; run ./scripts/build.sh first" >&2
  exit 1
fi

size=$(wc -c < "$WASM" | tr -d ' ')
if command -v sha256sum >/dev/null 2>&1; then
  hash=$(sha256sum "$WASM" | cut -d' ' -f1)
elif command -v shasum >/dev/null 2>&1; then
  hash=$(shasum -a 256 "$WASM" | cut -d' ' -f1)
else
  echo "error: neither sha256sum nor shasum is available; install coreutils or perl" >&2
  exit 1
fi

headroom=$(( MAX_WASM_BYTES - size ))
ceiling_kib=$(( MAX_WASM_BYTES / 1024 ))
echo "wasm size: $size bytes (ceiling: $MAX_WASM_BYTES bytes / ${ceiling_kib} KiB from $ceiling_source, headroom: $headroom bytes)"
echo "wasm sha256: $hash"

if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  {
    echo '### Wasm size'
    echo
    echo '| Metric | Value |'
    echo '|---|---:|'
    echo "| Size | $size bytes |"
    echo "| Ceiling | $MAX_WASM_BYTES bytes (${ceiling_kib} KiB, from \`$ceiling_source\`) |"
    echo "| Headroom | $headroom bytes |"
    echo "| SHA-256 | \`$hash\` |"
  } >> "$GITHUB_STEP_SUMMARY"
fi

if (( size > MAX_WASM_BYTES )); then
  echo "error: $WASM is $size bytes, above the $MAX_WASM_BYTES-byte ceiling ($ceiling_source)" >&2
  exit 1
fi
