#!/usr/bin/env bash

set -euo pipefail

ROOT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
readonly ROOT_DIR
readonly LYNX_SHA="fb3beae2f0d2f7e536b686fb551f1d4723d14eef"
readonly LYNX_PATCH_DIR="$ROOT_DIR/patches/lynx"
readonly BUILDROOT_PATCH_DIR="$ROOT_DIR/patches/lynx-buildroot"
readonly WAMR_SHA="25bd7eb63e828e4bd242cc9b38d260b4b31c6605"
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
  local gitlink lynx_url wamr_gitlink wamr_url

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

  wamr_gitlink="$(git -C "$ROOT_DIR" ls-files --stage -- third_party/wasm-micro-runtime)"
  [[ "$wamr_gitlink" == "160000 $WAMR_SHA 0"$'\t'"third_party/wasm-micro-runtime" ]] || {
    printf 'verify: WAMR gitlink does not match %s (got: %s)\n' "$WAMR_SHA" "$wamr_gitlink" >&2
    return 1
  }
  wamr_url="$(git config -f "$ROOT_DIR/.gitmodules" --get submodule.third_party/wasm-micro-runtime.url)"
  [[ "$wamr_url" == "https://github.com/bytecodealliance/wasm-micro-runtime.git" ]] || {
    printf 'verify: unexpected WAMR submodule URL: %s\n' "$wamr_url" >&2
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

verify_lynx_patches() {
  local apply_status=0
  local verification_status=0
  local i patch_file patch_name tracked_changes
  local -a applied_patch_files=()
  local -a patch_files=()

  [[ -s "$LYNX_PATCH_DIR/series" ]] || {
    printf 'verify: missing Lynx patch series\n' >&2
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
    patch_file="$LYNX_PATCH_DIR/$patch_name"
    [[ -f "$patch_file" ]] || {
      printf 'verify: missing patch listed in series: %s\n' "$patch_file" >&2
      return 1
    }
    git patch-id --stable < "$patch_file" | grep -Eq '^[0-9a-f]{40} [0-9a-f]{40}$'
    patch_files+=("$patch_file")
  done < "$LYNX_PATCH_DIR/series"
  ((${#patch_files[@]} > 0)) || return 1

  if [[ ! -d "$ROOT_DIR/third_party/lynx/.git" && ! -f "$ROOT_DIR/third_party/lynx/.git" ]]; then
    printf 'verify: third_party/lynx submodule not initialized; skipping live apply check\n'
    return 0
  fi

  tracked_changes="$(git -C "$ROOT_DIR/third_party/lynx" status --porcelain=v1 --untracked-files=no)"
  if [[ -n "$tracked_changes" ]]; then
    printf 'verify: third_party/lynx already has local edits; verifying public header match\n'
    cmp -s \
      "$ROOT_DIR/third_party/lynx/core/public/lynx_renderer.h" \
      "$ROOT_DIR/include/lynx_renderer.h" || {
      printf 'verify: third_party/lynx/core/public/lynx_renderer.h differs from include/lynx_renderer.h\n' >&2
      return 1
    }
    return 0
  fi

  for patch_file in "${patch_files[@]}"; do
    if ! git -C "$ROOT_DIR/third_party/lynx" apply --check "$patch_file" \
        || ! git -C "$ROOT_DIR/third_party/lynx" apply "$patch_file"; then
      apply_status=1
      break
    fi
    applied_patch_files+=("$patch_file")
  done
  if ((apply_status == 0)) &&
      ! cmp -s \
        "$ROOT_DIR/third_party/lynx/core/public/lynx_renderer.h" \
        "$ROOT_DIR/include/lynx_renderer.h"; then
    printf 'verify: patched Lynx public C header differs from include/lynx_renderer.h\n' >&2
    verification_status=1
  fi
  for ((i = ${#applied_patch_files[@]} - 1; i >= 0; --i)); do
    if ! git -C "$ROOT_DIR/third_party/lynx" apply --reverse \
        "${applied_patch_files[$i]}"; then
      printf 'verify: failed to revert temporary Lynx patch %s\n' \
        "${applied_patch_files[$i]}" >&2
      apply_status=1
    fi
  done
  ((apply_status == 0 && verification_status == 0))
}

verify_buildroot_patches() {
  local series="$BUILDROOT_PATCH_DIR/series"
  local patch_name patch_file

  [[ -s "$series" ]] || {
    printf 'verify: missing buildroot patch series\n' >&2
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
    patch_file="$BUILDROOT_PATCH_DIR/$patch_name"
    [[ -f "$patch_file" ]] || {
      printf 'verify: missing patch listed in series: %s\n' "$patch_file" >&2
      return 1
    }
    git patch-id --stable < "$patch_file" | grep -Eq '^[0-9a-f]{40} [0-9a-f]{40}$'
  done < "$series"
}

printf '==> Checking shell scripts\n'
bash -n "${SCRIPTS[@]}"
if command -v shellcheck >/dev/null 2>&1; then
  shellcheck -x -P SCRIPTDIR "${SCRIPTS[@]}"
else
  printf 'shellcheck not found; skipping optional lint\n'
fi
git -C "$ROOT_DIR" diff --check

printf '==> Checking submodules and lock metadata\n'
verify_submodules_and_locks

printf '==> Checking pinned Lynx patch series\n'
verify_lynx_patches

printf '==> Checking pinned Lynx buildroot patch series\n'
verify_buildroot_patches

printf '==> Checking crate architecture boundaries\n'
"$ROOT_DIR/scripts/check-architecture.sh"

printf '==> Running shell utility tests\n'
"$ROOT_DIR/scripts/test-android-build-utils.sh"

printf '==> Checking Rust formatting\n'
cargo fmt --manifest-path "$ROOT_DIR/Cargo.toml" --all -- --check

printf '==> Building wasm32 guest artifact (lynx-dioxus-calculator)\n'
cargo build --manifest-path "$ROOT_DIR/Cargo.toml" \
  -p lynx-dioxus-calculator --target wasm32-unknown-unknown --release --locked

printf '==> Checking Rust workspace\n'
cargo check --manifest-path "$ROOT_DIR/Cargo.toml" --workspace --all-targets --locked

printf '==> Testing Rust workspace (including real WAMR integration tests)\n'
cargo test --manifest-path "$ROOT_DIR/Cargo.toml" --workspace --all-targets --locked

printf '==> Linting Rust workspace\n'
cargo clippy --manifest-path "$ROOT_DIR/Cargo.toml" \
  --workspace --all-targets --locked -- -D warnings

printf '==> Verification complete\n'
