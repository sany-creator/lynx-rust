#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../../.." && pwd)"
BUILD_DIR="${ROOT_DIR}/target/macos-native-demo"
APP_BUNDLE="${BUILD_DIR}/LynxNativeDemo.app"

case "$(uname -m)" in
  arm64) STATIC_SLOT="macos-static" ;;
  x86_64) STATIC_SLOT="macos-x86_64-static" ;;
  *)
    echo "error: unsupported macOS architecture: $(uname -m)" >&2
    exit 1
    ;;
esac
STATIC_DIR="${LYNX_STATIC_DIR:-${ROOT_DIR}/.deps/lynx-sdk/current/${STATIC_SLOT}}"
if [[ ! -f "${STATIC_DIR}/libLynx.a" || ! -f "${STATIC_DIR}/manifest.json" || ! -f "${STATIC_DIR}/icudtl.dat" ]]; then
  echo "error: static Lynx SDK not found at ${STATIC_DIR}" >&2
  echo "       run 'cargo xtask fetch-sdk --platform macos' or set LYNX_STATIC_DIR" >&2
  exit 1
fi

export PATH="$(dirname "$(rustup which cargo)"):$PATH"
cargo build --release -p lynx-native-demo

LINK_FLAGS=()
while IFS= read -r flag; do
  [[ -n "$flag" ]] && LINK_FLAGS+=("$flag")
done < <(python3 - "${STATIC_DIR}" <<'PY'
import json
import sys
from pathlib import Path

root = Path(sys.argv[1])
manifest = json.loads((root / "manifest.json").read_text())
link = manifest.get("link", {})
bundled = manifest.get("requirements", {}).get("bundled_libs", [])
for lib in bundled:
    archive = root / f"lib{lib}.a"
    print(archive if archive.is_file() else f"-l{lib}")
for lib in link.get("libraries", []):
    if lib not in bundled:
        print(f"-l{lib}")
for framework in link.get("frameworks", []):
    print("-framework")
    print(framework)
PY
)

mkdir -p "${APP_BUNDLE}/Contents/MacOS" "${APP_BUNDLE}/Contents/Resources"
cp -f "${STATIC_DIR}/icudtl.dat" "${APP_BUNDLE}/Contents/Resources/icudtl.dat"

cat > "${APP_BUNDLE}/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key>
  <string>LynxNativeDemo</string>
  <key>CFBundleIdentifier</key>
  <string>com.lynx.rust.nativedemo</string>
  <key>CFBundleName</key>
  <string>LynxNativeDemo</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>0.1.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
PLIST

swiftc \
  -import-objc-header "${ROOT_DIR}/examples/native-demo/macos/bridge.h" \
  -Xcc -I"${ROOT_DIR}" \
  -Xcc -I"${ROOT_DIR}/third_party/lynx" \
  -Xcc -I"${ROOT_DIR}/third_party/lynx/platform/embedder/public/capi" \
  "${ROOT_DIR}/examples/native-demo/macos/main.swift" \
  -L"${STATIC_DIR}" \
  -lLynx "${ROOT_DIR}/target/release/liblynx_native_demo.a" \
  "${LINK_FLAGS[@]}" \
  -framework AppKit \
  -o "${APP_BUNDLE}/Contents/MacOS/LynxNativeDemo"

codesign --force --sign - "${APP_BUNDLE}/Contents/MacOS/LynxNativeDemo" >/dev/null 2>&1

echo "Built ${APP_BUNDLE}"
if [[ "${1:-}" != "--build-only" ]]; then
  exec "${APP_BUNDLE}/Contents/MacOS/LynxNativeDemo"
fi
