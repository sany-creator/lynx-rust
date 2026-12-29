#!/usr/bin/env bash
# Downloads prebuilt static desktop Lynx SDK archives (plus the Android AAR and host
# `lynx-cssc` compiler) for the current checkout from GitHub Releases into
# `.deps/lynx-sdk/<TAG>/` and updates `.deps/lynx-sdk/current`.
#
# Developers do NOT need to clone `third_party/lynx` or build any C++ code.

set -euo pipefail

ROOT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
readonly ROOT_DIR

REPO="${LYNX_SDK_REPO:-sany-creator/lynx-rust}"
PLATFORM=""
TAG_OVERRIDE=""
FORCE=0

usage() {
  cat <<'EOF'
Usage: scripts/fetch-lynx-sdk.sh [options]

Options:
  --platform <macos|linux|windows|android|all>  Platform to fetch (default: host platform)
  --tag <tag>                           Override computed SDK tag
  --repo <owner/name>                   GitHub repository (default: sany-creator/lynx-rust)
  --force                               Re-download even if already cached locally
  -h, --help                            Show this help
EOF
}

while (($# > 0)); do
  case "$1" in
    --platform)
      PLATFORM="${2:-}"
      shift 2
      ;;
    --tag)
      TAG_OVERRIDE="${2:-}"
      shift 2
      ;;
    --repo)
      REPO="${2:-}"
      shift 2
      ;;
    --force)
      FORCE=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      printf 'Unknown argument: %s\n' "$1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [[ -z "$PLATFORM" ]]; then
  case "$(uname -s)" in
    Darwin) PLATFORM="macos" ;;
    MINGW*|MSYS*|CYGWIN*) PLATFORM="windows" ;;
    *) PLATFORM="linux" ;;
  esac
fi

case "$PLATFORM" in
  macos|linux|windows|android|all) ;;
  *)
    printf 'Invalid --platform: %s (expected macos, linux, windows, android, or all)\n' "$PLATFORM" >&2
    exit 2
    ;;
esac

SDK_TAG="${TAG_OVERRIDE:-$("$ROOT_DIR/scripts/lynx-sdk-tag.sh" --tag)}"
STAGE_ROOT="$ROOT_DIR/.deps/lynx-sdk/$SDK_TAG"
BASE_URL="https://github.com/$REPO/releases/download/$SDK_TAG"

sha256_file() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    printf 'Neither sha256sum nor shasum is available\n' >&2
    exit 1
  fi
}

download_asset() {
  local asset="$1"
  local dest="$2"
  local url="$BASE_URL/$asset"
  local -a curl_args=(--fail --location --retry 3 --silent --show-error --output "$dest")
  if [[ -n "${GITHUB_TOKEN:-}" ]]; then
    curl_args+=(-H "Authorization: Bearer $GITHUB_TOKEN")
  fi
  if ! curl "${curl_args[@]}" "$url"; then
    printf '\nFailed to download %s\n' "$url" >&2
    printf 'Either CI has not published release %s yet, or the network is unavailable.\n' "$SDK_TAG" >&2
    printf '  - Trigger CI build: gh workflow run build-lynx-sdk.yml\n' >&2
    printf '  - Or build locally: ./scripts/build-lynx-sdk.sh --platform %s\n' "$PLATFORM" >&2
    return 1
  fi
}

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/lynx-sdk-fetch.XXXXXX")"
trap 'rm -rf -- "$TMP_DIR"' EXIT

SUMS_FILE=""
ensure_checksums() {
  if [[ -n "$SUMS_FILE" ]]; then
    return 0
  fi
  SUMS_FILE="$TMP_DIR/SHA256SUMS.txt"
  download_asset "SHA256SUMS.txt" "$SUMS_FILE"
}

validate_tar_archive() {
  local archive="$1"
  local entry listing
  if ! listing="$(tar -tzf "$archive")"; then
    printf 'Failed to list %s\n' "$archive" >&2
    return 1
  fi
  while IFS= read -r entry; do
    [[ -z "$entry" ]] && continue
    if [[ "$entry" == "." || "$entry" == /* || "$entry" == *\\* || "$entry" == *:* ||
        "$entry" == ".." || "$entry" == ../* || "$entry" == */../* || "$entry" == */.. ||
        "$entry" == ./* || "$entry" == */./* || "$entry" == */. ]]; then
      printf 'Unsafe tar entry path in %s: %s\n' "$archive" "$entry" >&2
      return 1
    fi
  done <<<"$listing"
  if ! tar -tvzf "$archive" | awk 'NR > 0 { c = substr($0, 1, 1); if (c != "-" && c != "d") exit 1 }'; then
    printf 'Unsafe tar entry type in %s\n' "$archive" >&2
    return 1
  fi
}

fetch_one() {
  local slot="$1"        # <target>-static | android | host-<os>-<arch>
  local asset_name="$2"  # lynx-sdk-*.tar.gz | lynx-cssc-*.tar.gz
  shift 2
  local -a required=("$@")
  if ((${#required[@]} == 0)); then
    required=(manifest.json)
  fi
  local dst="$STAGE_ROOT/$slot"

  if (( ! FORCE )); then
    local all_present=1 marker
    for marker in "${required[@]}"; do
      if [[ ! -f "$dst/$marker" ]]; then
        all_present=0
        break
      fi
    done
    if ((all_present)); then
      printf '==> Cached %s artifact already present: %s\n' "$slot" "$dst"
      return 0
    fi
  fi

  ensure_checksums || return 1
  local archive="$TMP_DIR/$asset_name"
  printf '==> Downloading %s (%s)\n' "$asset_name" "$SDK_TAG"
  if ! download_asset "$asset_name" "$archive"; then
    return 1
  fi

  local expected_sha
  expected_sha="$(awk -v name="$asset_name" '$2 == name || $2 == ("*" name) {print $1; exit}' "$SUMS_FILE")"
  if [[ -z "$expected_sha" ]]; then
    printf 'No checksum entry for %s in SHA256SUMS.txt\n' "$asset_name" >&2
    return 1
  fi
  local actual_sha
  actual_sha="$(sha256_file "$archive")"
  if [[ "$actual_sha" != "$expected_sha" ]]; then
    printf 'Checksum mismatch for %s: expected %s, got %s\n' \
      "$asset_name" "$expected_sha" "$actual_sha" >&2
    return 1
  fi

  if ! validate_tar_archive "$archive"; then
    return 1
  fi
  rm -rf -- "$dst"
  mkdir -p -- "$dst"
  if ! tar -C "$dst" -xzf "$archive"; then
    printf 'Failed to extract %s\n' "$asset_name" >&2
    rm -rf -- "$dst"
    return 1
  fi
  local marker
  for marker in "${required[@]}"; do
    if [[ ! -f "$dst/$marker" ]]; then
      printf 'Extracted %s but required file %s is missing\n' "$asset_name" "$marker" >&2
      rm -rf -- "$dst"
      return 1
    fi
  done
  printf '==> Installed %s artifact at %s\n' "$slot" "$dst"
}

host_platform_id() {
  local os arch
  os="$(uname -s)"
  arch="$(uname -m)"
  case "${os}-${arch}" in
    Darwin-arm64) printf 'macos-arm64\n' ;;
    Darwin-x86_64) printf 'macos-x86_64\n' ;;
    Linux-x86_64) printf 'linux-x86_64\n' ;;
    Linux-aarch64|Linux-arm64) printf 'linux-arm64\n' ;;
    MINGW*-x86_64|MSYS*-x86_64|CYGWIN*-x86_64|MINGW*-amd64|MSYS*-amd64|CYGWIN*-amd64)
      printf 'windows-x64\n' ;;
    *) return 1 ;;
  esac
}

host_binary_name() {
  case "$1" in
    windows-*) printf 'lynx-cssc.exe\n' ;;
    *) printf 'lynx-cssc\n' ;;
  esac
}

fetch_desktop_static() {
  local platform="$1"
  case "$platform" in
    macos)
      case "$(uname -s)-$(uname -m)" in
        Darwin-arm64)
          fetch_one macos-static "lynx-sdk-static-macos-arm64.tar.gz" manifest.json libLynx.a libc++.a icudtl.dat || exit 1
          ;;
        Darwin-x86_64)
          fetch_one macos-x86_64-static "lynx-sdk-static-macos-x86_64.tar.gz" manifest.json libLynx.a libc++.a icudtl.dat || exit 1
          ;;
        *)
          fetch_one macos-static "lynx-sdk-static-macos-arm64.tar.gz" manifest.json libLynx.a libc++.a icudtl.dat || exit 1
          fetch_one macos-x86_64-static "lynx-sdk-static-macos-x86_64.tar.gz" manifest.json libLynx.a libc++.a icudtl.dat || exit 1
          ;;
      esac
      ;;
    linux)
      case "$(uname -s)-$(uname -m)" in
        Linux-aarch64|Linux-arm64)
          fetch_one linux-arm64-static "lynx-sdk-static-linux-arm64.tar.gz" manifest.json libLynx.a icudtl.dat || exit 1
          ;;
        Linux-x86_64)
          fetch_one linux-static "lynx-sdk-static-linux-x86_64.tar.gz" manifest.json libLynx.a icudtl.dat || exit 1
          ;;
        *)
          fetch_one linux-static "lynx-sdk-static-linux-x86_64.tar.gz" manifest.json libLynx.a icudtl.dat || exit 1
          fetch_one linux-arm64-static "lynx-sdk-static-linux-arm64.tar.gz" manifest.json libLynx.a icudtl.dat || exit 1
          ;;
      esac
      ;;
    windows)
      fetch_one windows-static "lynx-sdk-static-windows-x64.tar.gz" manifest.json Lynx.lib icudtl.dat || exit 1
      ;;
    all)
      fetch_one macos-static "lynx-sdk-static-macos-arm64.tar.gz" manifest.json libLynx.a libc++.a icudtl.dat || exit 1
      fetch_one macos-x86_64-static "lynx-sdk-static-macos-x86_64.tar.gz" manifest.json libLynx.a libc++.a icudtl.dat || exit 1
      fetch_one linux-static "lynx-sdk-static-linux-x86_64.tar.gz" manifest.json libLynx.a icudtl.dat || exit 1
      fetch_one linux-arm64-static "lynx-sdk-static-linux-arm64.tar.gz" manifest.json libLynx.a icudtl.dat || exit 1
      fetch_one windows-static "lynx-sdk-static-windows-x64.tar.gz" manifest.json Lynx.lib icudtl.dat || exit 1
      ;;
  esac
}

fetch_host_cssc() {
  local host_id slot asset dst binary
  host_id="$(host_platform_id)" || return 0
  binary="$(host_binary_name "$host_id")"
  slot="host-${host_id}"
  asset="lynx-cssc-${host_id}.tar.gz"
  dst="$STAGE_ROOT/$slot"

  if (( ! FORCE )) && [[ -f "$dst/$binary" && -f "$dst/manifest.json" ]]; then
    printf '==> Cached host %s already present: %s\n' "$binary" "$dst"
    return 0
  fi
  if ! ensure_checksums; then
    printf 'Warning: failed to read SHA256SUMS.txt; skipping host %s fetch\n' "$binary" >&2
    return 0
  fi
  if ! awk -v name="$asset" '$2 == name || $2 == ("*" name) {found=1} END {exit !found}' "$SUMS_FILE"; then
    printf 'Warning: %s is not present in release %s; set LYNX_CSSC or build third_party/lynx/out/lynx-cssc/lynx-cssc\n' \
      "$asset" "$SDK_TAG" >&2
    return 0
  fi
  if ! fetch_one "$slot" "$asset" manifest.json "$binary"; then
    printf 'Warning: failed to fetch prebuilt host %s; set LYNX_CSSC or build third_party/lynx/out/lynx-cssc/lynx-cssc\n' \
      "$binary" >&2
  fi
}

case "$PLATFORM" in
  macos|linux|windows)
    fetch_desktop_static "$PLATFORM"
    ;;
  android)
    fetch_one android "lynx-sdk-android-arm64.tar.gz" || exit 1
    ;;
  all)
    fetch_desktop_static all
    fetch_one android "lynx-sdk-android-arm64.tar.gz" || exit 1
    ;;
esac
fetch_host_cssc

mkdir -p -- "$ROOT_DIR/.deps/lynx-sdk"
CURRENT_LINK="$ROOT_DIR/.deps/lynx-sdk/current"
if [[ -d "$CURRENT_LINK" && ! -L "$CURRENT_LINK" ]]; then
  rm -rf -- "$CURRENT_LINK"
fi
if ! (cd -- "$ROOT_DIR/.deps/lynx-sdk" && ln -sfn "$SDK_TAG" current) 2>/dev/null; then
  rm -rf -- "$CURRENT_LINK"
  cp -R -- "$STAGE_ROOT" "$CURRENT_LINK"
fi
printf '==> Active Lynx SDK: %s -> %s\n' "$CURRENT_LINK" "$SDK_TAG"
