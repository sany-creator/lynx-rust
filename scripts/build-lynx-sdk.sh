#!/usr/bin/env bash
# Builds and stages prebuilt Lynx SDK runtime artifacts for macOS (Clay), Linux (Clay),
# Windows (Clay, via Git Bash), and/or Android.
# Shared by GitHub Actions (`.github/workflows/build-lynx-sdk.yml`) and local developers
# who modify `third_party/lynx` or `patches/lynx/`.
#
# Output layout:
#   .deps/lynx-sdk/<TAG>/macos/{libLynx.dylib,icudtl.dat,manifest.json}
#   .deps/lynx-sdk/<TAG>/macos-static/{libLynx.a,libc++.a,icudtl.dat,manifest.json}      (arm64)
#   .deps/lynx-sdk/<TAG>/macos-x86_64-static/{libLynx.a,libc++.a,icudtl.dat,manifest.json}
#   .deps/lynx-sdk/<TAG>/linux/{liblynx.so,icudtl.dat,manifest.json}
#   .deps/lynx-sdk/<TAG>/linux-static/{libLynx.a,icudtl.dat,manifest.json}              (x86_64)
#   .deps/lynx-sdk/<TAG>/linux-arm64-static/{libLynx.a,icudtl.dat,manifest.json}
#   .deps/lynx-sdk/<TAG>/windows/{lynx.dll,icudtl.dat,manifest.json}
#   .deps/lynx-sdk/<TAG>/windows-static/{Lynx.lib,icudtl.dat,manifest.json}
#   .deps/lynx-sdk/<TAG>/android/{maven/...,jniLibs/arm64-v8a/,manifest.json}
#   .deps/lynx-sdk/<TAG>/host-<os>-<arch>/{lynx-cssc[.exe],manifest.json}
#   .deps/lynx-sdk/current -> <TAG>
#
# Optional `--package <dir>` also emits release tarballs:
#   <dir>/lynx-sdk-macos-arm64.tar.gz
#   <dir>/lynx-sdk-linux-x86_64.tar.gz
#   <dir>/lynx-sdk-windows-x64.tar.gz
#   <dir>/lynx-sdk-static-macos-arm64.tar.gz
#   <dir>/lynx-sdk-static-macos-x86_64.tar.gz
#   <dir>/lynx-sdk-static-linux-x86_64.tar.gz
#   <dir>/lynx-sdk-static-linux-arm64.tar.gz
#   <dir>/lynx-sdk-static-windows-x64.tar.gz
#   <dir>/lynx-sdk-android-arm64.tar.gz
#   <dir>/lynx-cssc-macos-arm64.tar.gz
#   <dir>/lynx-cssc-linux-x86_64.tar.gz
#   <dir>/lynx-cssc-windows-x64.tar.gz

set -euo pipefail

ROOT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"
readonly ROOT_DIR
readonly LYNX_SOURCE_DIR="$ROOT_DIR/third_party/lynx"
readonly HAB_EXECUTABLE="$ROOT_DIR/.deps/android/hab/hab.pex"

PLATFORM=""
PACKAGE_DIR=""
SKIP_SYNC=0

usage() {
  cat <<'EOF'
Usage: scripts/build-lynx-sdk.sh --platform <macos|linux|windows|android|all> [options]

Options:
  --platform <macos|linux|windows|android|all>  Target platform(s) to build
  --package <dir>                       Also emit .tar.gz release archives into <dir>
  --skip-sync                           Skip `hab sync .` (useful for fast local rebuilds)
  -h, --help                            Show this help
EOF
}

while (($# > 0)); do
  case "$1" in
    --platform)
      PLATFORM="${2:-}"
      shift 2
      ;;
    --package)
      PACKAGE_DIR="${2:-}"
      shift 2
      ;;
    --skip-sync)
      SKIP_SYNC=1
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

case "$PLATFORM" in
  macos|linux|windows|android|all) ;;
  *)
    printf 'Invalid or missing --platform (expected macos, linux, windows, android, or all)\n' >&2
    usage >&2
    exit 2
    ;;
esac

SDK_TAG="$("$ROOT_DIR/scripts/lynx-sdk-tag.sh" --tag)"
LYNX_SHA="$("$ROOT_DIR/scripts/lynx-sdk-tag.sh" --lynx-sha)"
PATCHES_HASH="$("$ROOT_DIR/scripts/lynx-sdk-tag.sh" --patches-hash)"
readonly LYNX_MAVEN_VERSION="${LYNX_MAVEN_VERSION:-0.0.1-${LYNX_SHA:0:8}}"
STAGE_ROOT="$ROOT_DIR/.deps/lynx-sdk/$SDK_TAG"

printf '==> Lynx SDK tag: %s\n' "$SDK_TAG"

apply_patch_series() {
  local series_name="$1"
  local target_dir="$2"
  local series="$ROOT_DIR/patches/$series_name/series"
  printf '==> Ensuring patches/%s/series are applied to %s\n' "$series_name" "$target_dir"
  while IFS= read -r patch_name || [[ -n "$patch_name" ]]; do
    patch_name="${patch_name#"${patch_name%%[![:space:]]*}"}"
    patch_name="${patch_name%"${patch_name##*[![:space:]]}"}"
    [[ -z "$patch_name" || "$patch_name" == \#* ]] && continue
    local patch_file="$ROOT_DIR/patches/$series_name/$patch_name"
    if git -C "$target_dir" apply --check "$patch_file" 2>/dev/null; then
      printf '    applying %s\n' "$patch_name"
      git -C "$target_dir" apply "$patch_file"
    elif git -C "$target_dir" apply --reverse --check "$patch_file" 2>/dev/null; then
      printf '    already applied: %s\n' "$patch_name"
    else
      printf 'ERROR: failed to apply %s patch %s\n' "$series_name" "$patch_name" >&2
      git -C "$target_dir" apply --check "$patch_file"
      exit 1
    fi
  done <"$series"
}

apply_lynx_patches() {
  apply_patch_series lynx "$LYNX_SOURCE_DIR"
}

hab_file_sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    printf 'Neither sha256sum nor shasum is available\n' >&2
    exit 1
  fi
}

prepare_hab_windows() {
  local output="$1"
  # shellcheck disable=SC1091
  source "$ROOT_DIR/android/hab.lock"
  local url="https://github.com/lynx-family/habitat/releases/download/${HABITAT_VERSION}/hab.exe"
  mkdir -p -- "$(dirname -- "$output")"
  if [[ -f "$output" ]] && [[ "$(hab_file_sha256 "$output")" == "$HABITAT_WINEXE_SHA256" ]]; then
    printf 'Locked Habitat executable (Windows): %s\n' "$output"
    return 0
  fi
  local temporary="${output}.tmp.$$"
  curl --fail --location --retry 3 --output "$temporary" "$url"
  local actual_sha256
  actual_sha256="$(hab_file_sha256 "$temporary")"
  if [[ "$actual_sha256" != "$HABITAT_WINEXE_SHA256" ]]; then
    rm -f -- "$temporary"
    printf 'Habitat Windows checksum mismatch: expected %s, got %s\n' \
      "$HABITAT_WINEXE_SHA256" "$actual_sha256" >&2
    exit 1
  fi
  mv -- "$temporary" "$output"
  chmod +x "$output" 2>/dev/null || true
  printf 'Locked Habitat executable (Windows): %s\n' "$output"
}

apply_habitat_patches() {
  apply_patch_series lynx-buildroot "$LYNX_SOURCE_DIR/build"
  apply_patch_series skia "$LYNX_SOURCE_DIR/third_party/skia"
  apply_patch_series freetype2 "$LYNX_SOURCE_DIR/third_party/freetype2"
}

sync_lynx_deps() {
  if ((SKIP_SYNC)); then
    printf '==> Skipping hab sync (--skip-sync)\n'
    return 0
  fi
  local -a extra_args=("$@")
  printf '==> Materializing Habitat and syncing third_party/lynx dependencies (%s)\n' "${extra_args[*]:-default}"
  local -a hab_cmd
  case "$(uname -s)" in
    MINGW*|MSYS*|CYGWIN*)
      local windows_hab="$ROOT_DIR/.deps/lynx-sdk/hab.exe"
      prepare_hab_windows "$windows_hab"
      hab_cmd=("$windows_hab")
      ;;
    *)
      "$ROOT_DIR/scripts/prepare-hab.sh" "$HAB_EXECUTABLE"
      hab_cmd=("$HAB_EXECUTABLE")
      ;;
  esac
  (
    cd -- "$LYNX_SOURCE_DIR"
    set +u
    # shellcheck disable=SC1091
    source tools/envsetup.sh
    set -u
    local attempt
    for attempt in 1 2 3; do
      if "${hab_cmd[@]}" sync . ${extra_args[@]+"${extra_args[@]}"}; then
        break
      fi
      if ((attempt == 3)); then
        exit 1
      fi
      printf '==> hab sync failed (attempt %d/3), retrying in 5s...\n' "$attempt" >&2
      sleep 5
    done
  )
}

write_manifest() {
  local target_dir="$1"
  local platform_id="$2"
  cat >"$target_dir/manifest.json" <<EOF
{
  "tag": "$SDK_TAG",
  "platform": "$platform_id",
  "lynx_sha": "$LYNX_SHA",
  "patches_sha256": "$PATCHES_HASH",
  "maven_version": "$LYNX_MAVEN_VERSION"
}
EOF
}

collect_static_link_info() {
  local platform="$1"
  local arch="$2"
  local manifest="$3"
  local target_ninja="$4"
  local engine="$5"
  local static_archive="$6"
  local dynamic_lib="$7"
  local crt_mode="${8:-md}"
  local llvm_bin="$LYNX_SOURCE_DIR/buildtools/llvm/bin"
  local -a args=(
    --platform "$platform"
    --arch "$arch"
    --manifest "$manifest"
    --target-ninja "$target_ninja"
    --engine "$engine"
    --static-archive "$static_archive"
    --llvm-bin "$llvm_bin"
  )
  if [[ -n "$dynamic_lib" ]]; then
    args+=(--dynamic-lib "$dynamic_lib")
  fi
  if [[ "$platform" == "windows" ]]; then
    args+=(--crt-mode "$crt_mode")
  else
    args+=(--probe)
  fi
  python3 "$ROOT_DIR/scripts/collect-static-link-info.py" "${args[@]}"
}

find_llvm_gold_plugin() {
  local clang="$LYNX_SOURCE_DIR/buildtools/llvm/bin/clang"
  local major=""
  local candidate
  if [[ -x "$clang" ]]; then
    major="$("$clang" --version 2>/dev/null | sed -n 's/.*version \([0-9][0-9]*\).*/\1/p' | head -n 1)"
  fi
  local -a candidates=()
  if [[ -n "$major" ]]; then
    candidates+=("/usr/lib/llvm-$major/lib/LLVMgold.so")
  fi
  candidates+=(/usr/lib/llvm-*/lib/LLVMgold.so)
  for candidate in "${candidates[@]}"; do
    if [[ -f "$candidate" ]]; then
      printf '%s\n' "$candidate"
      return 0
    fi
  done
  return 1
}

static_slot_for_platform_id() {
  case "$1" in
    macos-arm64) printf 'macos-static\n' ;;
    macos-x86_64) printf 'macos-x86_64-static\n' ;;
    linux-x86_64) printf 'linux-static\n' ;;
    linux-arm64) printf 'linux-arm64-static\n' ;;
    windows-x64) printf 'windows-static\n' ;;
    *)
      printf 'Unsupported static SDK platform id: %s\n' "$1" >&2
      return 1
      ;;
  esac
}

mac_deployment_target() {
  local file="$LYNX_SOURCE_DIR/build/config/mac/mac_sdk.gni"
  local value=""
  if [[ -f "$file" ]]; then
    value="$(awk -F'"' '/^[[:space:]]*mac_deployment_target[[:space:]]*=/{print $2; exit}' "$file")"
  fi
  printf '%s\n' "${value:-10.13.0}"
}

update_current_symlink() {
  mkdir -p -- "$ROOT_DIR/.deps/lynx-sdk"
  if ! ln -sfn "$SDK_TAG" "$ROOT_DIR/.deps/lynx-sdk/current" 2>/dev/null; then
    # Git Bash without symlink privileges falls back to a copied directory.
    rm -rf -- "$ROOT_DIR/.deps/lynx-sdk/current"
    cp -R -- "$STAGE_ROOT" "$ROOT_DIR/.deps/lynx-sdk/current"
  fi
}

stage_host_cssc() {
  local platform_id="$1"
  local src="$2"
  local binary="$3"
  [[ -f "$src" ]] || { printf 'Missing %s\n' "$src" >&2; exit 1; }

  local dst="$STAGE_ROOT/host-${platform_id}"
  rm -rf -- "$dst"
  mkdir -p -- "$dst"
  cp -- "$src" "$dst/$binary"
  chmod +x -- "$dst/$binary" 2>/dev/null || true
  write_manifest "$dst" "host-${platform_id}"
  printf '==> Staged host %s at %s\n' "$binary" "$dst"

  if [[ -n "$PACKAGE_DIR" ]]; then
    mkdir -p -- "$PACKAGE_DIR"
    local archive="$PACKAGE_DIR/lynx-cssc-${platform_id}.tar.gz"
    COPYFILE_DISABLE=1 tar -C "$dst" -czf "$archive" "$binary" manifest.json
    printf '==> Packaged %s\n' "$archive"
  fi
}

build_macos() {
  if [[ "$(uname -s)" != "Darwin" ]]; then
    printf 'macOS Clay SDK build requires macOS host\n' >&2
    exit 1
  fi
  local arch
  arch="$(uname -m)"
  local platform_id="macos-arm64"
  if [[ "$arch" == "x86_64" ]]; then
    platform_id="macos-x86_64"
  fi
  if [[ "${LYNX_MACOS_TARGET_CPU:-}" == arm64 ]]; then
    platform_id="macos-arm64"
  elif [[ "${LYNX_MACOS_TARGET_CPU:-}" == x64 || "${LYNX_MACOS_TARGET_CPU:-}" == x86_64 ]]; then
    platform_id="macos-x86_64"
  fi

  apply_lynx_patches
  sync_lynx_deps --target clay
  apply_habitat_patches

  local out_dir="$LYNX_SOURCE_DIR/out/clay_macos"
  mkdir -p -- "$out_dir"
  cat >"$out_dir/args.gn" <<'EOF'
desktop_enable_embedder_layer = true
enable_clay_standalone = true
disable_visibility_hidden = false
disable_cpp_exceptions = true
use_standard_stack_protector = true
use_ndk_static_cxx = false
enable_linker_map = false
enable_clay = true
is_headless = true
skia_enable_flutter_defines = true
skia_enable_optimize_size = true
skia_enable_precompile = false
skia_enable_sksl_in_raster_pipeline = false
skia_use_dng_sdk = false
skia_use_sfntly = false
skia_enable_pdf = false
skia_enable_svg = false
enable_svg = false
skia_enable_skottie = false
skia_use_x11 = false
skia_use_wuffs = true
skia_use_expat = false
skia_use_fontconfig = false
skia_use_perfetto = false
skia_use_piex = false
skia_use_libwebp_encode = false
skia_use_no_webp_encode = true
skia_use_libjpeg_turbo_encode = false
skia_use_no_jpeg_encode = true
clay_enable_skshaper = true
skia_use_icu = true
skia_gl_standard = ""
skia_use_gl = false
shell_enable_gl = false
skia_use_metal = true
shell_enable_metal = true
use_net_loader = false
enable_clay_map = false
enable_clay_bounce = false
enable_clay_nested_scroll = false
enable_non_builtin_views = false
allow_deprecated_api_calls = true
stripped_symbols = true
is_official_build = true
use_clang_static_analyzer = false
enable_lite = true
enable_lite_production = true
enable_embedder_lite = false
enable_native_renderer_only = true
enable_lto = true
enable_v8 = false
enable_lepusng_worklet = false
enable_napi_binding = false
enable_inspector = false
enable_inspector_test = false
enable_logbox = false
disable_rts_ng = true
disable_rts_devtool = true
build_lepus_compile = false
jsengine_type = "quickjs"
use_flutter_cxx = false
is_debug = false
use_primjs_napi = false
use_weak_suffix_napi = false
EOF

  local cssc_args='enable_unittests=true is_debug=false use_flutter_cxx=false'
  if [[ "$platform_id" == macos-arm64 ]]; then
    echo 'target_cpu="arm64"' >>"$out_dir/args.gn"
    cssc_args+=' target_cpu="arm64"'
  elif [[ "$platform_id" == macos-x86_64 ]]; then
    echo 'target_cpu="x64"' >>"$out_dir/args.gn"
    cssc_args+=' target_cpu="x64"'
  fi
  printf '==> Building macOS Clay libLynx.dylib (%s)\n' "$platform_id"
  (
    cd -- "$LYNX_SOURCE_DIR"
    set +u
    # shellcheck disable=SC1091
    source tools/envsetup.sh
    set -u
    gn gen out/clay_macos
    ninja -C out/clay_macos lynx_shared_library
    ninja -C out/clay_macos lynx_static_library
  )

  printf '==> Building macOS host lynx-cssc\n'
  (
    cd -- "$LYNX_SOURCE_DIR"
    set +u
    # shellcheck disable=SC1091
    source tools/envsetup.sh
    set -u
    gn gen out/lynx-cssc --args="$cssc_args"
    ninja -C out/lynx-cssc lynx-cssc
  )
  local cssc_src="$LYNX_SOURCE_DIR/out/lynx-cssc/lynx-cssc"

  local dylib_src="$out_dir/libLynx.dylib"
  lipo "$dylib_src" -verify_arch "${platform_id#macos-}"
  lipo "$cssc_src" -verify_arch "${platform_id#macos-}"
  local icu_src="$LYNX_SOURCE_DIR/third_party/icu/flutter/icudtl.dat"
  [[ -f "$dylib_src" ]] || { printf 'Missing %s\n' "$dylib_src" >&2; exit 1; }
  [[ -f "$icu_src" ]] || { printf 'Missing %s\n' "$icu_src" >&2; exit 1; }

  local dst="$STAGE_ROOT/macos"
  rm -rf -- "$dst"
  mkdir -p -- "$dst"
  cp -- "$dylib_src" "$dst/libLynx.dylib"
  strip -x "$dst/libLynx.dylib"
  cp -- "$icu_src" "$dst/icudtl.dat"
  write_manifest "$dst" "$platform_id"
  stage_host_cssc "$platform_id" "$cssc_src" "lynx-cssc"
  update_current_symlink

  printf '==> Staged macOS SDK at %s\n' "$dst"

  if [[ -n "$PACKAGE_DIR" ]]; then
    mkdir -p -- "$PACKAGE_DIR"
    local archive="$PACKAGE_DIR/lynx-sdk-${platform_id}.tar.gz"
    COPYFILE_DISABLE=1 tar -C "$dst" -czf "$archive" libLynx.dylib icudtl.dat manifest.json
    printf '==> Packaged %s\n' "$archive"
  fi

  local static_slot
  static_slot="$(static_slot_for_platform_id "$platform_id")"
  local static_dst="$STAGE_ROOT/$static_slot"
  rm -rf -- "$static_dst"
  mkdir -p -- "$static_dst"
  local static_archive_src="$out_dir/obj/platform/darwin/macos/libLynx.a"
  [[ -f "$static_archive_src" ]] || {
    printf 'Missing macOS static archive: %s\n' "$static_archive_src" >&2
    exit 1
  }
  local tool
  for tool in strip ar lipo; do
    command -v "$tool" >/dev/null 2>&1 || {
      printf 'Missing required macOS tool: %s\n' "$tool" >&2
      exit 1
    }
  done
  if [[ ! -x /usr/bin/clang++ ]]; then
    printf 'Missing required macOS tool: /usr/bin/clang++\n' >&2
    exit 1
  fi
  local llvm_bin="$LYNX_SOURCE_DIR/buildtools/llvm/bin"
  local roots_file="$out_dir/static-roots.txt"
  "$llvm_bin/llvm-nm" -g --defined-only "$static_archive_src" 2>/dev/null |
    awk '$2 ~ /^[TDSBWV]$/ && $3 ~ /^_lynx_/ {print $3}' | sort -u >"$roots_file"
  [[ -s "$roots_file" ]] || {
    printf 'No _lynx_* roots found in %s\n' "$static_archive_src" >&2
    exit 1
  }
  local target_arch="${platform_id#macos-}"
  local sdk_path="${LYNX_MACOS_SDK_PATH:-$(xcrun --show-sdk-path)}"
  local deployment_target="${LYNX_MACOS_DEPLOYMENT_TARGET:-$(mac_deployment_target)}"
  local -a static_link_args=()
  while IFS= read -r root; do
    static_link_args+=("-Wl,-u,$root")
  done <"$roots_file"
  local lto_object="$out_dir/libLynx.static.o"
  /usr/bin/clang++ -flto=thin -arch "$target_arch" \
    -mmacosx-version-min="$deployment_target" \
    -isysroot "$sdk_path" -nostdlib -r -Wl,-ObjC \
    "${static_link_args[@]}" "$static_archive_src" -o "$lto_object"
  strip -x "$lto_object"
  ar rcs "$static_dst/libLynx.a" "$lto_object"
  local libcxx_archive="$LYNX_SOURCE_DIR/buildtools/llvm/lib/libc++.a"
  if [[ -f "$libcxx_archive" ]]; then
    local libcxx_info
    libcxx_info="$(lipo -info "$libcxx_archive" 2>&1)" || {
      printf 'Failed to inspect %s: %s\n' "$libcxx_archive" "$libcxx_info" >&2
      exit 1
    }
    if [[ "$libcxx_info" == *"Architectures in the fat file"* ]]; then
      lipo -thin "$target_arch" "$libcxx_archive" -output "$static_dst/libc++.a"
    else
      lipo -verify_arch "$target_arch" "$libcxx_archive"
      cp -- "$libcxx_archive" "$static_dst/libc++.a"
    fi
  else
    printf 'Missing bundled libc++.a at %s\n' "$libcxx_archive" >&2
    exit 1
  fi
  cp -- "$icu_src" "$static_dst/icudtl.dat"
  write_manifest "$static_dst" "$platform_id"
  SDKROOT="$sdk_path" LYNX_MACOS_DEPLOYMENT_TARGET="$deployment_target" \
    collect_static_link_info \
    macos "$target_arch" \
    "$static_dst/manifest.json" \
    "$out_dir/obj/platform/darwin/macos/lynx_shared_library.ninja" \
    libLynx.a "$static_dst/libLynx.a" "$dylib_src"
  update_current_symlink
  printf '==> Staged static macOS SDK at %s\n' "$static_dst"
  if [[ -n "$PACKAGE_DIR" ]]; then
    mkdir -p -- "$PACKAGE_DIR"
    local static_archive="$PACKAGE_DIR/lynx-sdk-static-${platform_id}.tar.gz"
    COPYFILE_DISABLE=1 tar -C "$static_dst" -czf "$static_archive" \
      libLynx.a libc++.a icudtl.dat manifest.json
    printf '==> Packaged %s\n' "$static_archive"
  fi
}

publish_android_aar() {
  local maven_dir="$1"
  local artifact="$2"
  local source_aar="$3"
  local dependencies="$4"
  local artifact_dir="$maven_dir/org/lynxsdk/lynx/$artifact/$LYNX_MAVEN_VERSION"
  [[ -f "$source_aar" ]] || { printf 'Missing Android AAR: %s\n' "$source_aar" >&2; exit 1; }
  mkdir -p -- "$artifact_dir"
  cp -- "$source_aar" "$artifact_dir/$artifact-$LYNX_MAVEN_VERSION.aar"
  cat >"$artifact_dir/$artifact-$LYNX_MAVEN_VERSION.pom" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<project xmlns="http://maven.apache.org/POM/4.0.0"
    xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"
    xsi:schemaLocation="http://maven.apache.org/POM/4.0.0 https://maven.apache.org/xsd/maven-4.0.0.xsd">
  <modelVersion>4.0.0</modelVersion>
  <groupId>org.lynxsdk.lynx</groupId>
  <artifactId>$artifact</artifactId>
  <version>$LYNX_MAVEN_VERSION</version>
  <packaging>aar</packaging>
  <name>$artifact</name>
  <description>Prebuilt Lynx Android native-renderer artifact ($SDK_TAG).</description>
  <dependencies>
$dependencies
  </dependencies>
</project>
EOF
}

maven_dep() {
  cat <<EOF
    <dependency>
      <groupId>$1</groupId>
      <artifactId>$2</artifactId>
      <version>$3</version>
      <scope>$4</scope>
    </dependency>
EOF
}

build_android() {
  apply_lynx_patches
  sync_lynx_deps

  printf '==> Building Android native-renderer AARs (arm64-v8a)\n'
  (
    cd -- "$LYNX_SOURCE_DIR"
    set +u
    # shellcheck disable=SC1091
    source tools/envsetup.sh
    set -u
    platform/android/gradlew -p platform/android \
      :ServiceAPI:assembleNoasanRelease \
      :LynxBase:assembleNoasanRelease \
      :LynxGfx:assembleNoasanRelease \
      :LynxTrace:assembleNoasanRelease \
      :LynxAndroid:assembleNoasanRelease \
      -Pversion="$LYNX_MAVEN_VERSION" \
      -PVERSION="$LYNX_MAVEN_VERSION" \
      -Penable_lite=true \
      -Penable_lite_production=true \
      -Penable_lite_keep_lepus_vm=false \
      -Penable_napi_binding=false \
      -Penable_lepusng_worklet=false \
      -Penable_v8=false \
      -Penable_native_renderer_only=true \
      -Penable_packrel=true \
      -Penable_trace=none \
      -PbuildLynxDebugSo=true \
      -Pcompiler_optimization_level=Oz \
      -PabiList=arm64-v8a \
      --no-daemon
  )

  local dst="$STAGE_ROOT/android"
  local maven_dir="$dst/maven"
  local jni_dir="$dst/jniLibs/arm64-v8a"
  rm -rf -- "$dst"
  mkdir -p -- "$maven_dir" "$jni_dir"

  publish_android_aar "$maven_dir" service-api \
    "$LYNX_SOURCE_DIR/platform/android/service_api/build/outputs/aar/ServiceAPI-noasan-release.aar" \
    "$(maven_dep androidx.annotation annotation 1.0.0 runtime)"

  publish_android_aar "$maven_dir" lynx-base \
    "$LYNX_SOURCE_DIR/base/platform/android/build/outputs/aar/LynxBase-noasan-release.aar" \
    "$(maven_dep org.lynxsdk.lynx service-api "$LYNX_MAVEN_VERSION" compile)"

  publish_android_aar "$maven_dir" lynx-gfx \
    "$LYNX_SOURCE_DIR/gfx/platform/android/build/outputs/aar/LynxGfx-noasan-release.aar" \
    "$(maven_dep org.lynxsdk.lynx lynx-base "$LYNX_MAVEN_VERSION" runtime)"

  publish_android_aar "$maven_dir" lynx-trace \
    "$LYNX_SOURCE_DIR/base/trace/android/build/outputs/aar/LynxTrace-noasan-release.aar" \
    "$(maven_dep org.lynxsdk.lynx lynx-base "$LYNX_MAVEN_VERSION" runtime)"

  local native_deps
  native_deps="$({
    maven_dep org.lynxsdk.lynx lynx-base "$LYNX_MAVEN_VERSION" runtime
    maven_dep org.lynxsdk.lynx lynx-gfx "$LYNX_MAVEN_VERSION" runtime
    maven_dep org.lynxsdk.lynx lynx-trace "$LYNX_MAVEN_VERSION" runtime
    maven_dep androidx.core core 1.1.0 runtime
    maven_dep org.lynxsdk.lynx service-api "$LYNX_MAVEN_VERSION" compile
  })"
  local android_aar="$LYNX_SOURCE_DIR/platform/android/lynx_android/build/outputs/aar/LynxAndroid-noasan-release.aar"
  local tmp_so
  tmp_so="$(mktemp)"
  unzip -p "$android_aar" jni/arm64-v8a/liblynx.so >"$tmp_so"
  local nm_bin=""
  if [[ -n "${ANDROID_NDK_HOME:-}" ]]; then
    nm_bin="$(find "$ANDROID_NDK_HOME/toolchains/llvm/prebuilt" -name llvm-nm -type f 2>/dev/null | head -n 1 || true)"
  fi
  if [[ -z "$nm_bin" ]] && command -v llvm-nm >/dev/null 2>&1; then
    nm_bin="llvm-nm"
  fi
  if [[ -n "$nm_bin" ]]; then
    if ! "$nm_bin" -D "$tmp_so" | grep "lynx_renderer_get_api" >/dev/null; then
      rm -f -- "$tmp_so"
      printf 'ERROR: liblynx.so in %s does not export lynx_renderer_get_api\n' "$android_aar" >&2
      exit 1
    fi
  elif command -v readelf >/dev/null 2>&1; then
    if ! readelf --dyn-syms -W "$tmp_so" | grep "lynx_renderer_get_api" >/dev/null; then
      rm -f -- "$tmp_so"
      printf 'ERROR: liblynx.so in %s does not export lynx_renderer_get_api\n' "$android_aar" >&2
      exit 1
    fi
  fi
  local readelf_bin=""
  if [[ -n "${ANDROID_NDK_HOME:-}" ]]; then
    readelf_bin="$(find "$ANDROID_NDK_HOME/toolchains/llvm/prebuilt" -name llvm-readelf -type f 2>/dev/null | head -n 1 || true)"
  fi
  if [[ -z "$readelf_bin" ]] && command -v llvm-readelf >/dev/null 2>&1; then
    readelf_bin="llvm-readelf"
  elif [[ -z "$readelf_bin" ]] && command -v readelf >/dev/null 2>&1; then
    readelf_bin="readelf"
  fi
  if [[ -z "$readelf_bin" ]]; then
    rm -f -- "$tmp_so"
    printf 'ERROR: neither llvm-readelf nor readelf is available to verify %s\n' "$android_aar" >&2
    exit 1
  fi
  local dynamic_section
  dynamic_section="$("$readelf_bin" -d "$tmp_so")"
  if grep -q "libquick\.so" <<<"$dynamic_section"; then
    rm -f -- "$tmp_so"
    printf 'ERROR: liblynx.so in %s unexpectedly depends on libquick.so\n' "$android_aar" >&2
    exit 1
  fi
  rm -f -- "$tmp_so"

  publish_android_aar "$maven_dir" lynx-native-renderer \
    "$android_aar" \
    "$native_deps"

  write_manifest "$dst" "android-arm64"
  update_current_symlink

  printf '==> Staged Android SDK at %s\n' "$dst"

  if [[ -n "$PACKAGE_DIR" ]]; then
    mkdir -p -- "$PACKAGE_DIR"
    local archive="$PACKAGE_DIR/lynx-sdk-android-arm64.tar.gz"
    tar -C "$dst" -czf "$archive" maven jniLibs manifest.json
    printf '==> Packaged %s\n' "$archive"
  fi
}

build_linux() {
  if [[ "$(uname -s)" != "Linux" ]]; then
    printf 'Linux Clay SDK build requires Linux host\n' >&2
    exit 1
  fi
  local arch
  arch="$(uname -m)"
  local target_cpu="x64"
  local platform_id="linux-x86_64"
  if ! pkg-config --exists fontconfig; then
    printf 'Linux Clay SDK requires Fontconfig development files (pkg-config fontconfig).\n' >&2
    exit 1
  fi
  if [[ "$arch" == "aarch64" || "$arch" == "arm64" ]]; then
    target_cpu="arm64"
    platform_id="linux-arm64"
    if [[ ! -x "$LYNX_SOURCE_DIR/buildtools/gperf/bin/gperf" ]] && ! command -v gperf >/dev/null 2>&1; then
      printf 'Linux arm64 Clay SDK requires gperf on PATH (e.g. apt install gperf).\n' >&2
      exit 1
    fi
  fi

  apply_lynx_patches
  sync_lynx_deps --target clay
  apply_habitat_patches

  local out_dir="$LYNX_SOURCE_DIR/out/clay_linux"
  mkdir -p -- "$out_dir"
  cat >"$out_dir/args.gn" <<EOF
target_cpu = "$target_cpu"
enable_clay_standalone = true
disable_cpp_exceptions = true
use_ndk_static_cxx = false
enable_linker_map = false
enable_clay = true
is_headless = true
skia_enable_flutter_defines = true
skia_enable_optimize_size = true
skia_enable_precompile = false
skia_enable_sksl_in_raster_pipeline = false
skia_use_dng_sdk = false
skia_use_sfntly = false
skia_enable_pdf = false
skia_enable_svg = false
enable_svg = false
skia_enable_skottie = false
skia_use_x11 = false
skia_use_wuffs = true
skia_use_expat = false
skia_use_fontconfig = true
flutter_use_fontconfig = true
use_system_freetype = true
skia_use_perfetto = false
skia_use_piex = false
skia_use_libwebp_encode = false
skia_use_no_webp_encode = true
skia_use_libjpeg_turbo_encode = false
skia_use_no_jpeg_encode = true
clay_enable_skshaper = true
skia_use_icu = true
skia_gl_standard = ""
use_net_loader = false
enable_clay_map = false
enable_clay_bounce = false
enable_clay_nested_scroll = false
enable_non_builtin_views = false
allow_deprecated_api_calls = true
stripped_symbols = true
is_official_build = true
use_clang_static_analyzer = false
enable_lite = true
enable_lite_production = true
enable_embedder_lite = false
enable_native_renderer_only = true
enable_lto = true
enable_v8 = false
enable_lepusng_worklet = false
enable_napi_binding = false
enable_inspector = false
enable_inspector_test = false
enable_logbox = false
disable_rts_ng = true
disable_rts_devtool = true
build_lepus_compile = false
jsengine_type = "quickjs"
use_flutter_cxx = true
is_debug = false
use_primjs_napi = false
use_weak_suffix_napi = false
EOF

  printf '==> Building Linux Clay liblynx.so (%s)\n' "$platform_id"
  (
    cd -- "$LYNX_SOURCE_DIR"
    set +u
    # shellcheck disable=SC1091
    source tools/envsetup.sh
    set -u
    gn gen out/clay_linux --root-target=//platform/linux:linux
    ninja -C out/clay_linux platform/linux:linux
    ninja -C out/clay_linux platform/linux:linux_static
  )

  printf '==> Building Linux host lynx-cssc\n'
  (
    cd -- "$LYNX_SOURCE_DIR"
    set +u
    # shellcheck disable=SC1091
    source tools/envsetup.sh
    set -u
    gn gen out/lynx-cssc --args='enable_unittests=true is_debug=false use_flutter_cxx=false'
    ninja -C out/lynx-cssc lynx-cssc
  )
  local cssc_src="$LYNX_SOURCE_DIR/out/lynx-cssc/lynx-cssc"

  local lib_src="$out_dir/liblynx.so"
  local icu_src="$LYNX_SOURCE_DIR/third_party/icu/flutter/icudtl.dat"
  [[ -f "$lib_src" ]] || { printf 'Missing %s\n' "$lib_src" >&2; exit 1; }
  [[ -f "$icu_src" ]] || { printf 'Missing %s\n' "$icu_src" >&2; exit 1; }

  local dst="$STAGE_ROOT/linux"
  rm -rf -- "$dst"
  mkdir -p -- "$dst"
  cp -- "$lib_src" "$dst/liblynx.so"
  if command -v strip >/dev/null 2>&1; then
    strip --strip-unneeded -R .comment -R .note.gnu.gold-version "$dst/liblynx.so"
  fi
  cp -- "$icu_src" "$dst/icudtl.dat"
  write_manifest "$dst" "$platform_id"
  stage_host_cssc "$platform_id" "$cssc_src" "lynx-cssc"
  update_current_symlink

  printf '==> Staged Linux SDK at %s\n' "$dst"

  if [[ -n "$PACKAGE_DIR" ]]; then
    mkdir -p -- "$PACKAGE_DIR"
    local archive="$PACKAGE_DIR/lynx-sdk-${platform_id}.tar.gz"
    tar -C "$dst" -czf "$archive" liblynx.so icudtl.dat manifest.json
    printf '==> Packaged %s\n' "$archive"
  fi

  local static_slot
  static_slot="$(static_slot_for_platform_id "$platform_id")"
  local static_dst="$STAGE_ROOT/$static_slot"
  rm -rf -- "$static_dst"
  mkdir -p -- "$static_dst"
  local static_archive_src="$out_dir/obj/platform/linux/libLynx.a"
  [[ -f "$static_archive_src" ]] || {
    printf 'Missing Linux static archive: %s\n' "$static_archive_src" >&2
    exit 1
  }
  local tool
  for tool in ld strip ar; do
    command -v "$tool" >/dev/null 2>&1 || {
      printf 'Missing required Linux tool: %s\n' "$tool" >&2
      exit 1
    }
  done
  local llvm_bin="$LYNX_SOURCE_DIR/buildtools/llvm/bin"
  local roots_file="$out_dir/static-roots.txt"
  "$llvm_bin/llvm-nm" -g --defined-only "$static_archive_src" 2>/dev/null |
    awk '$2 ~ /^[TDSBWV]$/ && $3 ~ /^_?lynx_/ {print $3}' | sort -u >"$roots_file"
  [[ -s "$roots_file" ]] || {
    printf 'No lynx_* roots found in %s\n' "$static_archive_src" >&2
    exit 1
  }
  local gold_plugin
  gold_plugin="$(find_llvm_gold_plugin)" || {
    printf 'LLVMgold plugin not found (install llvm-18-linker-tools on Linux CI)\n' >&2
    exit 1
  }
  local -a root_args=()
  while IFS= read -r root; do
    root_args+=(-u "$root")
  done <"$roots_file"
  local native_object="$out_dir/libLynx.static.o"
  local stripped_object="$out_dir/libLynx.static.strip.o"
  ld -r --gc-sections --gc-keep-exported \
    --plugin "$gold_plugin" \
    -plugin-opt=O2 \
    -plugin-opt=-function-sections -plugin-opt=-data-sections \
    "${root_args[@]}" "$static_archive_src" -o "$native_object"
  strip --strip-unneeded -R .comment -o "$stripped_object" "$native_object"
  ar rcs "$static_dst/libLynx.a" "$stripped_object"
  cp -- "$icu_src" "$static_dst/icudtl.dat"
  write_manifest "$static_dst" "$platform_id"
  collect_static_link_info \
    linux "${platform_id#linux-}" \
    "$static_dst/manifest.json" \
    "$out_dir/obj/platform/linux/linux.ninja" \
    libLynx.a "$static_dst/libLynx.a" "$lib_src"
  update_current_symlink
  printf '==> Staged static Linux SDK at %s\n' "$static_dst"
  if [[ -n "$PACKAGE_DIR" ]]; then
    mkdir -p -- "$PACKAGE_DIR"
    local static_archive="$PACKAGE_DIR/lynx-sdk-static-${platform_id}.tar.gz"
    tar -C "$static_dst" -czf "$static_archive" \
      libLynx.a icudtl.dat manifest.json
    printf '==> Packaged %s\n' "$static_archive"
  fi
}


build_windows() {
  case "$(uname -s)" in
    MINGW*|MSYS*|CYGWIN*) ;;
    *)
      printf 'Windows Clay SDK build requires Windows host with Git Bash\n' >&2
      exit 1
      ;;
  esac
  local arch
  arch="$(uname -m)"
  if [[ "$arch" != "x86_64" && "$arch" != "amd64" ]]; then
    printf 'Unsupported Windows host architecture: %s (only x86_64 is supported)\n' "$arch" >&2
    exit 1
  fi

  apply_lynx_patches
  sync_lynx_deps --target clay
  apply_habitat_patches

  local out_dir="$LYNX_SOURCE_DIR/out/clay_windows"
  mkdir -p -- "$out_dir"
  cat >"$out_dir/args.gn" <<'GNARGS'
target_cpu = "x64"
desktop_enable_embedder_layer = true
enable_clay_standalone = true
disable_visibility_hidden = true
use_ndk_static_cxx = false
enable_linker_map = false
enable_clay = true
is_headless = true
skia_enable_flutter_defines = true
skia_enable_optimize_size = true
skia_enable_precompile = false
skia_enable_sksl_in_raster_pipeline = false
skia_use_dng_sdk = false
skia_use_sfntly = false
skia_enable_pdf = false
skia_enable_svg = false
enable_svg = false
skia_enable_skottie = false
skia_use_x11 = false
skia_use_wuffs = true
skia_use_expat = false
skia_use_fontconfig = false
skia_use_perfetto = false
skia_use_piex = false
skia_use_libwebp_encode = false
skia_use_no_webp_encode = true
skia_use_libjpeg_turbo_encode = false
skia_use_no_jpeg_encode = true
clay_enable_skshaper = true
skia_use_icu = true
skia_gl_standard = ""
use_net_loader = false
enable_clay_map = false
enable_clay_bounce = false
enable_clay_nested_scroll = false
enable_non_builtin_views = false
allow_deprecated_api_calls = true
stripped_symbols = true
is_official_build = true
enable_lite = true
enable_lite_production = true
enable_embedder_lite = false
enable_native_renderer_only = true
enable_lto = false
enable_v8 = false
enable_lepusng_worklet = false
enable_napi_binding = false
enable_inspector = false
enable_inspector_test = false
enable_logbox = false
disable_rts_ng = true
disable_rts_devtool = true
build_lepus_compile = false
jsengine_type = "quickjs"
use_flutter_cxx = true
is_debug = false
use_primjs_napi = false
use_weak_suffix_napi = false
is_clang = true
GNARGS

  local gn_exe="$LYNX_SOURCE_DIR/buildtools/gn/gn.exe"
  local ninja_exe="$LYNX_SOURCE_DIR/buildtools/ninja/ninja.exe"
  [[ -x "$gn_exe" || -f "$gn_exe" ]] || { printf 'Missing Windows GN at %s\n' "$gn_exe" >&2; exit 1; }
  [[ -x "$ninja_exe" || -f "$ninja_exe" ]] || { printf 'Missing Windows Ninja at %s\n' "$ninja_exe" >&2; exit 1; }

  local static_out_dir="$LYNX_SOURCE_DIR/out/clay_windows_static"
  mkdir -p -- "$static_out_dir"
  cp -- "$out_dir/args.gn" "$static_out_dir/args.gn"
  cat >>"$static_out_dir/args.gn" <<'EOF'
windows_runtime_library_mode = "md"
symbol_level = 0
EOF

  printf '==> Building Windows Clay lynx.dll (windows-x64)\n'
  (
    cd -- "$LYNX_SOURCE_DIR"
    set +u
    # shellcheck disable=SC1091
    source tools/envsetup.sh
    set -u
    "$gn_exe" gen out/clay_windows --root-target=//platform/windows:windows
    "$ninja_exe" -C out/clay_windows platform/windows:windows
    "$gn_exe" gen out/clay_windows_static --root-target=//platform/windows:windows
    "$ninja_exe" -C out/clay_windows_static platform/windows:windows_static
  )

  printf '==> Building Windows host lynx-cssc.exe\n'
  (
    cd -- "$LYNX_SOURCE_DIR"
    set +u
    # shellcheck disable=SC1091
    source tools/envsetup.sh
    set -u
    "$gn_exe" gen out/lynx-cssc --args='target_cpu="x64" is_debug=false use_flutter_cxx=false is_clang=true enable_unittests=true enable_win_exceptions=true enable_host_tool=true windows_runtime_library_mode="md"'
    "$ninja_exe" -C out/lynx-cssc lynx-cssc
  )
  local cssc_src="$LYNX_SOURCE_DIR/out/lynx-cssc/lynx-cssc.exe"

  local dll_src="$out_dir/lynx.dll"
  local icu_src="$LYNX_SOURCE_DIR/third_party/icu/flutter/icudtl.dat"
  [[ -f "$dll_src" ]] || { printf 'Missing %s\n' "$dll_src" >&2; exit 1; }
  [[ -f "$icu_src" ]] || { printf 'Missing %s\n' "$icu_src" >&2; exit 1; }

  local dst="$STAGE_ROOT/windows"
  rm -rf -- "$dst"
  mkdir -p -- "$dst"
  cp -- "$dll_src" "$dst/lynx.dll"
  cp -- "$icu_src" "$dst/icudtl.dat"
  write_manifest "$dst" "windows-x64"
  stage_host_cssc "windows-x64" "$cssc_src" "lynx-cssc.exe"
  update_current_symlink

  printf '==> Staged Windows SDK at %s\n' "$dst"

  if [[ -n "$PACKAGE_DIR" ]]; then
    mkdir -p -- "$PACKAGE_DIR"
    local archive="$PACKAGE_DIR/lynx-sdk-windows-x64.tar.gz"
    tar -C "$dst" -czf "$archive" lynx.dll icudtl.dat manifest.json
    printf '==> Packaged %s\n' "$archive"
  fi

  local static_slot
  static_slot="$(static_slot_for_platform_id "windows-x64")"
  local static_dst="$STAGE_ROOT/$static_slot"
  rm -rf -- "$static_dst"
  mkdir -p -- "$static_dst"
  local static_archive_src="$static_out_dir/obj/platform/windows/Lynx.lib"
  [[ -f "$static_archive_src" ]] || {
    printf 'Missing Windows static archive: %s\n' "$static_archive_src" >&2
    exit 1
  }
  local objcopy_exe="$LYNX_SOURCE_DIR/buildtools/llvm/bin/llvm-objcopy.exe"
  if [[ -x "$objcopy_exe" || -f "$objcopy_exe" ]]; then
    "$objcopy_exe" --strip-debug --remove-section=.llvm_addrsig \
      "$static_archive_src" "$static_dst/Lynx.lib"
  else
    printf 'Warning: %s not found; packaging unstripped %s\n' \
      "$objcopy_exe" "$static_archive_src" >&2
    cp -- "$static_archive_src" "$static_dst/Lynx.lib"
  fi
  cp -- "$icu_src" "$static_dst/icudtl.dat"
  write_manifest "$static_dst" "windows-x64"
  # The static target itself has no link step/Ninja link variables; the
  # matching dynamic target's generated Ninja file carries the resolved system
  # import libraries, and parse_windows overrides CRT metadata to /MD.
  collect_static_link_info \
    windows x64 \
    "$static_dst/manifest.json" \
    "$out_dir/obj/platform/windows/windows.ninja" \
    Lynx.lib "$static_dst/Lynx.lib" "$dll_src" md
  update_current_symlink
  printf '==> Staged static Windows SDK at %s\n' "$static_dst"
  if [[ -n "$PACKAGE_DIR" ]]; then
    mkdir -p -- "$PACKAGE_DIR"
    local static_archive="$PACKAGE_DIR/lynx-sdk-static-windows-x64.tar.gz"
    tar -C "$static_dst" -czf "$static_archive" \
      Lynx.lib icudtl.dat manifest.json
    printf '==> Packaged %s\n' "$static_archive"
  fi
}

case "$PLATFORM" in
  macos) build_macos ;;
  linux) build_linux ;;
  windows) build_windows ;;
  android) build_android ;;
  all)
    case "$(uname -s)" in
      Darwin) build_macos ;;
      MINGW*|MSYS*|CYGWIN*) build_windows ;;
      *) build_linux ;;
    esac
    build_android
    ;;
esac
