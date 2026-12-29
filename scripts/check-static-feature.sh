#!/usr/bin/env bash
# Compiles and lints `lynx-host` with the opt-in `static-link` feature against
# a minimal local static SDK fixture. This exercises static-only code paths and
# build.rs manifest validation in CI without downloading a real SDK archive.

set -euo pipefail

ROOT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
readonly ROOT_DIR

MACHINE="$(uname -m)"
case "$(uname -s):$MACHINE" in
  Linux:x86_64)
    platform_id="linux-x86_64"
    engine="libLynx.a"
    crt_mode="null"
    cpp_runtime="null"
    ;;
  Linux:aarch64|Linux:arm64)
    platform_id="linux-arm64"
    engine="libLynx.a"
    crt_mode="null"
    cpp_runtime="null"
    ;;
  Darwin:arm64)
    platform_id="macos-arm64"
    engine="libLynx.a"
    crt_mode="null"
    cpp_runtime="null"
    ;;
  Darwin:x86_64)
    platform_id="macos-x86_64"
    engine="libLynx.a"
    crt_mode="null"
    cpp_runtime="null"
    ;;
  MINGW*:x86_64|MINGW*:amd64|MSYS*:x86_64|MSYS*:amd64|CYGWIN*:x86_64|CYGWIN*:amd64)
    platform_id="windows-x64"
    engine="Lynx.lib"
    crt_mode='"md"'
    cpp_runtime='"msvcprt"'
    ;;
  *)
    printf 'Unsupported host platform for static feature check: %s-%s\n' \
      "$(uname -s)" "$MACHINE" >&2
    exit 1
    ;;
esac

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/lynx-static-feature.XXXXXX")"
trap 'rm -rf -- "$TMP_DIR"' EXIT

printf 'static feature check fixture\n' >"$TMP_DIR/$engine"
printf 'icu fixture\n' >"$TMP_DIR/icudtl.dat"
cat >"$TMP_DIR/manifest.json" <<MANIFEST
{
  "schema": 1,
  "tag": "static-feature-check",
  "platform": "$platform_id",
  "variant": "static",
  "engine": "$engine",
  "link": {
    "libraries": [],
    "library_dirs": [],
    "frameworks": [],
    "weak_frameworks": [],
    "framework_dirs": [],
    "linker_args": [],
    "whole_archive_libraries": []
  },
  "requirements": {
    "crt_mode": $crt_mode,
    "cpp_runtime": $cpp_runtime,
    "bundled_libs": [],
    "rust_target_features": []
  }
}
MANIFEST

fixture_dir="$TMP_DIR"
if command -v cygpath >/dev/null 2>&1; then
  fixture_dir="$(cygpath -m "$TMP_DIR")"
fi
export LYNX_STATIC_LIB="$fixture_dir/$engine"
export LYNX_ICU_DATA_PATH="$fixture_dir/icudtl.dat"
export CI=true

cd -- "$ROOT_DIR"
cargo check -p lynx-host --all-targets --locked --features static-link
cargo clippy -p lynx-host --all-targets --locked --features static-link -- -D warnings
