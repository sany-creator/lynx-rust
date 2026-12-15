#!/usr/bin/env bash
# Downloads prebuilt Lynx SDK runtime artifacts for the current checkout from GitHub Releases
# into `.deps/lynx-sdk/<TAG>/` and updates `.deps/lynx-sdk/current`.
#
# Developers do NOT need to clone `third_party/lynx` or build any C++ code.

set -euo pipefail

ROOT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
readonly ROOT_DIR

REPO="${LYNX_SDK_REPO:-ykai55/lynx-rust}"
PLATFORM=""
TAG_OVERRIDE=""
FORCE=0

usage() {
  cat <<'EOF'
Usage: scripts/fetch-lynx-sdk.sh [options]

Options:
  --platform <macos|linux|windows|android|all>  Platform to fetch (default: host platform)
  --tag <tag>                           Override computed SDK tag
  --repo <owner/name>                   GitHub repository (default: ykai55/lynx-rust)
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

fetch_one() {
  local slot="$1"       # macos | android
  local asset_name="$2" # lynx-sdk-macos-arm64.tar.gz | lynx-sdk-android-arm64.tar.gz
  local dst="$STAGE_ROOT/$slot"

  if (( ! FORCE )) && [[ -f "$dst/manifest.json" ]]; then
    printf '==> Cached %s SDK already present: %s\n' "$slot" "$dst"
    return 0
  fi

  ensure_checksums
  local archive="$TMP_DIR/$asset_name"
  printf '==> Downloading %s (%s)\n' "$asset_name" "$SDK_TAG"
  download_asset "$asset_name" "$archive"

  local expected_sha
  expected_sha="$(awk -v name="$asset_name" '$2 == name || $2 == ("*" name) {print $1; exit}' "$SUMS_FILE")"
  if [[ -z "$expected_sha" ]]; then
    printf 'No checksum entry for %s in SHA256SUMS.txt\n' "$asset_name" >&2
    exit 1
  fi
  local actual_sha
  actual_sha="$(sha256_file "$archive")"
  if [[ "$actual_sha" != "$expected_sha" ]]; then
    printf 'Checksum mismatch for %s: expected %s, got %s\n' \
      "$asset_name" "$expected_sha" "$actual_sha" >&2
    exit 1
  fi

  rm -rf -- "$dst"
  mkdir -p -- "$dst"
  tar -C "$dst" -xzf "$archive"
  printf '==> Installed %s SDK at %s\n' "$slot" "$dst"
}

case "$PLATFORM" in
  macos)
    fetch_one macos "lynx-sdk-macos-arm64.tar.gz"
    ;;
  linux)
    fetch_one linux "lynx-sdk-linux-x86_64.tar.gz"
    ;;
  windows)
    fetch_one windows "lynx-sdk-windows-x64.tar.gz"
    ;;
  android)
    fetch_one android "lynx-sdk-android-arm64.tar.gz"
    ;;
  all)
    fetch_one macos "lynx-sdk-macos-arm64.tar.gz"
    fetch_one linux "lynx-sdk-linux-x86_64.tar.gz"
    fetch_one windows "lynx-sdk-windows-x64.tar.gz"
    fetch_one android "lynx-sdk-android-arm64.tar.gz"
    ;;
esac

mkdir -p -- "$ROOT_DIR/.deps/lynx-sdk"
ln -sfn "$SDK_TAG" "$ROOT_DIR/.deps/lynx-sdk/current"
printf '==> Active Lynx SDK: %s -> %s\n' "$ROOT_DIR/.deps/lynx-sdk/current" "$SDK_TAG"
