#!/usr/bin/env bash
# Tests and compiles the desktop client exactly the way the release jobs do.
#
# Shared by release.yml (tag builds) and release-cache.yml (cache warming on
# main). A tag build can only restore Actions caches saved on its own tag or on
# main, so both workflows must produce identical artifacts for the warmed cache
# to be reused: change build commands, targets or CARGO_* settings here, never
# inline in one workflow.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$REPO_ROOT"

MANIFEST="desktop/Cargo.toml"

# The unit tests need no debuginfo. Dropping it makes the debug build faster
# and the cached target dir smaller, which matters most on Windows runners.
export CARGO_PROFILE_DEV_DEBUG=0

case "$(uname -s)" in
  Darwin)
    cargo test --manifest-path "$MANIFEST"
    # One invocation builds both architectures concurrently, so their
    # single-threaded LTO phases overlap instead of running back to back.
    cargo build --manifest-path "$MANIFEST" --release \
      --target aarch64-apple-darwin --target x86_64-apple-darwin
    ;;
  MINGW*|MSYS*|CYGWIN*)
    cargo test --manifest-path "$MANIFEST"
    cargo build --manifest-path "$MANIFEST" --release --target x86_64-pc-windows-msvc
    PS_BIN="$(command -v pwsh || command -v powershell.exe || command -v powershell)"
    "$PS_BIN" -NoProfile -NonInteractive -ExecutionPolicy Bypass \
      -File desktop/scripts/verify-win-imports.ps1 \
      -Path desktop/target/x86_64-pc-windows-msvc/release/DeskBridge.exe
    ;;
  *)
    echo "ci-build.sh: unsupported OS '$(uname -s)'" >&2
    exit 1
    ;;
esac
