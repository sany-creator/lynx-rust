#!/usr/bin/env bash
# Computes the deterministic prebuilt Lynx SDK tag for the current checkout:
#   lynx-sdk-<lynx_submodule_sha8>-<patches_sha8>
#
# Works even when `third_party/lynx` is not initialized as a submodule checkout,
# because the submodule commit SHA is read directly from the superproject tree.

set -euo pipefail

ROOT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
readonly ROOT_DIR

sha256_stdin() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 | awk '{print $1}'
  else
    printf 'Neither sha256sum nor shasum is available\n' >&2
    exit 1
  fi
}

lynx_commit_sha() {
  local sha=""
  # Prefer the superproject gitlink so developers don't even need `third_party/lynx` cloned.
  sha="$(git -C "$ROOT_DIR" ls-tree HEAD third_party/lynx 2>/dev/null | awk '{print $3}' || true)"
  if [[ -z "$sha" && -d "$ROOT_DIR/third_party/lynx/.git" || -f "$ROOT_DIR/third_party/lynx/.git" ]]; then
    sha="$(git -C "$ROOT_DIR/third_party/lynx" rev-parse HEAD 2>/dev/null || true)"
  fi
  if [[ -z "$sha" ]]; then
    printf 'Unable to determine third_party/lynx commit SHA\n' >&2
    exit 1
  fi
  printf '%s\n' "$sha"
}

patches_sha256() {
  local patch_dir series patch_file patch_name
  {
    for patch_dir in lynx lynx-buildroot skia freetype2; do
      series="$ROOT_DIR/patches/$patch_dir/series"
      if [[ ! -f "$series" ]]; then
        printf 'Missing %s\n' "$series" >&2
        exit 1
      fi
      printf 'series %s\n' "$patch_dir"
      cat -- "$series"
      while IFS= read -r patch_name || [[ -n "$patch_name" ]]; do
        patch_name="${patch_name#"${patch_name%%[![:space:]]*}"}"
        patch_name="${patch_name%"${patch_name##*[![:space:]]}"}"
        [[ -z "$patch_name" || "$patch_name" == \#* ]] && continue
        patch_file="$ROOT_DIR/patches/$patch_dir/$patch_name"
        if [[ ! -f "$patch_file" ]]; then
          printf 'Missing patch listed in series: %s\n' "$patch_file" >&2
          exit 1
        fi
        printf '\n--- patches/%s/%s ---\n' "$patch_dir" "$patch_name"
        cat -- "$patch_file"
      done <"$series"
    done
    for helper in build-lynx-sdk.sh collect-static-link-info.py; do
      if [[ -f "$ROOT_DIR/scripts/$helper" ]]; then
        printf '\n--- scripts/%s ---\n' "$helper"
        cat -- "$ROOT_DIR/scripts/$helper"
      fi
    done
  } | sha256_stdin
}

LYNX_SHA="$(lynx_commit_sha)"
PATCHES_HASH="$(patches_sha256)"
LYNX_SHA8="${LYNX_SHA:0:8}"
PATCHES_HASH8="${PATCHES_HASH:0:8}"
TAG="lynx-sdk-${LYNX_SHA8}-${PATCHES_HASH8}"

case "${1:---tag}" in
  --tag)
    printf '%s\n' "$TAG"
    ;;
  --lynx-sha)
    printf '%s\n' "$LYNX_SHA"
    ;;
  --patches-hash)
    printf '%s\n' "$PATCHES_HASH"
    ;;
  --json)
    printf '{"tag":"%s","lynx_sha":"%s","patches_sha256":"%s"}\n' \
      "$TAG" "$LYNX_SHA" "$PATCHES_HASH"
    ;;
  *)
    printf 'Usage: %s [--tag|--lynx-sha|--patches-hash|--json]\n' "$0" >&2
    exit 2
    ;;
esac
