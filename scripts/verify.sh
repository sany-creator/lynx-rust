#!/usr/bin/env bash

set -euo pipefail

ROOT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
readonly ROOT_DIR
readonly LYNX_SHA="fb3beae2f0d2f7e536b686fb551f1d4723d14eef"
readonly LYNX_PATCH_DIR="$ROOT_DIR/patches/lynx"
readonly BUILDROOT_PATCH_DIR="$ROOT_DIR/patches/lynx-buildroot"
readonly SKIA_PATCH_DIR="$ROOT_DIR/patches/skia"
readonly FREETYPE2_PATCH_DIR="$ROOT_DIR/patches/freetype2"
readonly SCRIPTS=(
  "$ROOT_DIR/scripts/android-build-utils.sh"
  "$ROOT_DIR/scripts/build-lynx-sdk.sh"
  "$ROOT_DIR/scripts/check-architecture.sh"
  "$ROOT_DIR/scripts/fetch-lynx-sdk.sh"
  "$ROOT_DIR/scripts/lynx-sdk-tag.sh"
  "$ROOT_DIR/scripts/prepare-hab.sh"
  "$ROOT_DIR/scripts/publish-lynx-maven.sh"
  "$ROOT_DIR/scripts/test-android-build-utils.sh"
  "$ROOT_DIR/scripts/test-lynx-cssc.sh"
  "$ROOT_DIR/scripts/verify.sh"
)

verify_submodules_and_locks() {
  local gitlink lynx_url

  gitlink="$(git -C "$ROOT_DIR" ls-files --stage -- third_party/lynx)"
  [[ "$gitlink" == "160000 $LYNX_SHA 0"$'\t'"third_party/lynx" ]] || {
    printf 'verify: Lynx gitlink does not match %s (got: %s)\n' "$LYNX_SHA" "$gitlink" >&2
    return 1
  }
  lynx_url="$(git config -f "$ROOT_DIR/.gitmodules" --get submodule.third_party/lynx.url)"
  [[ "$lynx_url" == "https://github.com/lynx-family/lynx.git" ]] || {
    printf 'verify: unexpected Lynx submodule URL: %s\n' "$lynx_url" >&2
    return 1
  }

  [[ -s "$ROOT_DIR/android/hab.lock" ]] || {
    printf 'verify: missing android/hab.lock\n' >&2
    return 1
  }
  bash -c 'set -u; source "$1"; [[ "$HABITAT_VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ && "$HABITAT_SHA256" =~ ^[0-9a-f]{64}$ && "$HABITAT_WINEXE_SHA256" =~ ^[0-9a-f]{64}$ ]]' \
    bash "$ROOT_DIR/android/hab.lock"

  local sdk_tag pinned_sdk_tag
  sdk_tag="$("$ROOT_DIR/scripts/lynx-sdk-tag.sh" --tag)"
  [[ "$sdk_tag" =~ ^lynx-sdk-[0-9a-f]{8}-[0-9a-f]{8}$ ]] || {
    printf 'verify: invalid SDK tag: %s\n' "$sdk_tag" >&2
    return 1
  }
  pinned_sdk_tag="$(
    awk -F'"' '/^pub const DEFAULT_SDK_TAG:/ { print $2; exit }' \
      "$ROOT_DIR/crates/lynx-build-support/src/sdk.rs"
  )"
  [[ "$pinned_sdk_tag" =~ ^lynx-sdk-[0-9a-f]{8}-[0-9a-f]{8}$ ]] || {
    printf 'verify: invalid DEFAULT_SDK_TAG in crates/lynx-build-support/src/sdk.rs: %s\n' \
      "$pinned_sdk_tag" >&2
    return 1
  }
  printf 'SDK tag: computed=%s pinned=%s\n' "$sdk_tag" "$pinned_sdk_tag"
  if [[ "$pinned_sdk_tag" != "$sdk_tag" ]]; then
    printf 'verify: note: pinned DEFAULT_SDK_TAG (%s) trails patches/lynx (%s); update sdk.rs after build-lynx-sdk.yml publishes %s\n' \
      "$pinned_sdk_tag" "$sdk_tag" "$sdk_tag"
  fi
}

verify_patch_series() {
  local label="$1"
  local patch_dir="$2"
  local target_repo="$3"
  local check_renderer_header="$4"
  local apply_status=0
  local verification_status=0
  local i patch_file patch_name tracked_changes existing_patch listed found
  local -a applied_patch_files=()
  local -a patch_files=()

  [[ -s "$patch_dir/series" ]] || {
    printf 'verify: missing %s patch series\n' "$label" >&2
    return 1
  }
  while IFS= read -r patch_name || [[ -n "$patch_name" ]]; do
    patch_name="${patch_name%$'\r'}"
    case "$patch_name" in
      '' | \#*) continue ;;
    esac
    case "/$patch_name/" in
      */../* | */./*) return 1 ;;
    esac
    [[ "$patch_name" != /* ]] || return 1
    patch_file="$patch_dir/$patch_name"
    [[ -f "$patch_file" ]] || {
      printf 'verify: missing patch listed in %s/series: %s\n' "$label" "$patch_file" >&2
      return 1
    }
    git patch-id --stable < "$patch_file" | grep -Eq '^[0-9a-f]{40} [0-9a-f]{40}$'
    patch_files+=("$patch_file")
  done < "$patch_dir/series"
  ((${#patch_files[@]} > 0)) || return 1

  for existing_patch in "$patch_dir"/*.patch; do
    [[ -e "$existing_patch" ]] || continue
    found=0
    for listed in "${patch_files[@]}"; do
      if [[ "$existing_patch" == "$listed" ]]; then
        found=1
        break
      fi
    done
    if ((found == 0)); then
      printf 'verify: unlisted patch file in %s: %s\n' "$label" "$existing_patch" >&2
      return 1
    fi
  done

  if [[ ! -d "$target_repo/.git" && ! -f "$target_repo/.git" ]]; then
    printf 'verify: %s checkout not initialized; skipping live apply check\n' "$label"
    return 0
  fi

  tracked_changes="$(git -C "$target_repo" status --porcelain=v1 --untracked-files=no)"
  if [[ -n "$tracked_changes" ]]; then
    if [[ "$check_renderer_header" == "1" ]]; then
      printf 'verify: third_party/lynx already has local edits; verifying public header match\n'
      cmp -s \
        "$ROOT_DIR/third_party/lynx/core/public/lynx_renderer.h" \
        "$ROOT_DIR/include/lynx_renderer.h" || {
        printf 'verify: third_party/lynx/core/public/lynx_renderer.h differs from include/lynx_renderer.h\n' >&2
        return 1
      }
    else
      printf 'verify: %s checkout already has local edits; skipping live apply check\n' "$label"
    fi
    return 0
  fi

  for patch_file in "${patch_files[@]}"; do
    if ! git -C "$target_repo" apply --check "$patch_file" \
        || ! git -C "$target_repo" apply "$patch_file"; then
      apply_status=1
      break
    fi
    applied_patch_files+=("$patch_file")
  done
  if ((apply_status == 0)) && [[ "$check_renderer_header" == "1" ]] &&
      ! cmp -s \
        "$ROOT_DIR/third_party/lynx/core/public/lynx_renderer.h" \
        "$ROOT_DIR/include/lynx_renderer.h"; then
    printf 'verify: patched Lynx public C header differs from include/lynx_renderer.h\n' >&2
    verification_status=1
  fi
  for ((i = ${#applied_patch_files[@]} - 1; i >= 0; --i)); do
    if ! git -C "$target_repo" apply --reverse \
        "${applied_patch_files[$i]}"; then
      printf 'verify: failed to revert temporary %s patch %s\n' \
        "$label" "${applied_patch_files[$i]}" >&2
      apply_status=1
    fi
  done
  ((apply_status == 0 && verification_status == 0))
}

printf '==> Checking shell scripts\n'
bash -n "${SCRIPTS[@]}"
if command -v python3 >/dev/null 2>&1; then
  python3 -c 'import ast, sys; ast.parse(open(sys.argv[1], encoding="utf-8").read(), filename=sys.argv[1])' \
    "$ROOT_DIR/scripts/collect-static-link-info.py"
  python3 -m unittest discover -s "$ROOT_DIR/scripts/tests" -p 'test_*.py'
fi
if command -v shellcheck >/dev/null 2>&1; then
  shellcheck -x -P SCRIPTDIR "${SCRIPTS[@]}"
else
  printf 'shellcheck not found; skipping optional lint\n'
fi
git -C "$ROOT_DIR" diff --check

printf '==> Checking submodules and lock metadata\n'
verify_submodules_and_locks

printf '==> Checking pinned Lynx patch series\n'
verify_patch_series lynx "$LYNX_PATCH_DIR" "$ROOT_DIR/third_party/lynx" 1

printf '==> Checking pinned Habitat patch series (lynx-buildroot, skia, freetype2)\n'
verify_patch_series lynx-buildroot "$BUILDROOT_PATCH_DIR" "$ROOT_DIR/third_party/lynx/build" 0
verify_patch_series skia "$SKIA_PATCH_DIR" "$ROOT_DIR/third_party/lynx/third_party/skia" 0
verify_patch_series freetype2 "$FREETYPE2_PATCH_DIR" "$ROOT_DIR/third_party/lynx/third_party/freetype2" 0

printf '==> Checking crate architecture boundaries\n'
"$ROOT_DIR/scripts/check-architecture.sh"

printf '==> Running shell utility tests\n'
"$ROOT_DIR/scripts/test-android-build-utils.sh"

printf '==> Checking Rust formatting\n'
cargo fmt --manifest-path "$ROOT_DIR/Cargo.toml" --all -- --check

printf '==> Building wasm32 guest artifacts (lynx-dioxus-calculator, lynx-native-view-demo)\n'
cargo build --manifest-path "$ROOT_DIR/Cargo.toml" \
  -p lynx-dioxus-calculator --target wasm32-unknown-unknown --release --locked
cargo build --manifest-path "$ROOT_DIR/Cargo.toml" \
  -p lynx-native-view-demo --lib --target wasm32-unknown-unknown --release --locked

printf '==> Checking Rust workspace\n'
cargo check --manifest-path "$ROOT_DIR/Cargo.toml" --workspace --all-targets --locked

printf '==> Testing Rust workspace (including real Wasm integration tests)\n'
cargo test --manifest-path "$ROOT_DIR/Cargo.toml" --workspace --all-targets --locked

printf '==> Linting Rust workspace\n'
cargo clippy --manifest-path "$ROOT_DIR/Cargo.toml" \
  --workspace --all-targets --locked -- -D warnings

printf '==> Verification complete\n'
