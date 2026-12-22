#!/usr/bin/env bash
# Shared SHA-256 hashing helpers sourced by build, deploy and verification scripts.
# Prefers sha256sum (GNU coreutils, common on Linux/CI) and falls back to
# shasum -a 256 (macOS / perl).

# Verify that at least one SHA-256 CLI tool is available on PATH.
# Call early before expensive builds or network fetches.
require_sha256_tool() {
  if command -v sha256sum >/dev/null 2>&1 || command -v shasum >/dev/null 2>&1; then
    return 0
  fi
  echo "error: neither sha256sum nor shasum is available on PATH; install coreutils or perl" >&2
  return 1
}

# Print the lowercase SHA-256 hex digest of a file.
# Both tools print "<hash>  <file>", so the first field is extracted.
sha256_of() {
  local file="${1:?usage: sha256_of <file>}"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$file" | cut -d' ' -f1
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$file" | cut -d' ' -f1
  else
    echo "error: neither sha256sum nor shasum is available on PATH; install coreutils or perl to hash $file" >&2
    return 1
  fi
}
