#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../../.." && pwd)"
LYNX_DIR="${ROOT_DIR}/third_party/lynx"
LYNX_OUT="${LYNX_OUT:-${LYNX_DIR}/out/clay_macos}"
BUILD_DIR="${ROOT_DIR}/target/macos-dioxus-demo"
APP_BUNDLE="${BUILD_DIR}/LynxDioxusDemo.app"

if [[ ! -f "${LYNX_OUT}/libLynx.dylib" ]]; then
  echo "error: ${LYNX_OUT}/libLynx.dylib not found; build platform/darwin/macos:lynx_shared_library first" >&2
  exit 1
fi

export PATH="$(dirname "$(rustup which cargo)"):$PATH"
cargo build --release -p lynx-dioxus-native-demo

mkdir -p "${APP_BUNDLE}/Contents/MacOS" "${APP_BUNDLE}/Contents/Frameworks" "${APP_BUNDLE}/Contents/Resources"

cp -f "${LYNX_OUT}/libLynx.dylib" "${APP_BUNDLE}/Contents/Frameworks/libLynx.dylib"
cp -f "${ROOT_DIR}/target/release/liblynx_dioxus_native_demo.dylib" "${APP_BUNDLE}/Contents/Frameworks/liblynx_dioxus_native_demo.dylib"
install_name_tool -id @rpath/liblynx_dioxus_native_demo.dylib "${APP_BUNDLE}/Contents/Frameworks/liblynx_dioxus_native_demo.dylib"
codesign --force --sign - "${APP_BUNDLE}/Contents/Frameworks/libLynx.dylib" >/dev/null 2>&1
codesign --force --sign - "${APP_BUNDLE}/Contents/Frameworks/liblynx_dioxus_native_demo.dylib" >/dev/null 2>&1

if [[ -f "${LYNX_DIR}/third_party/icu/flutter/icudtl.dat" ]]; then
  cp -f "${LYNX_DIR}/third_party/icu/flutter/icudtl.dat" "${APP_BUNDLE}/Contents/Resources/icudtl.dat"
fi

cat > "${APP_BUNDLE}/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key>
  <string>LynxDioxusDemo</string>
  <key>CFBundleIdentifier</key>
  <string>com.yew.lynx.dioxusdemo</string>
  <key>CFBundleName</key>
  <string>LynxDioxusDemo</string>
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
  -import-objc-header "${ROOT_DIR}/examples/dioxus-native-demo/macos/bridge.h" \
  -Xcc -I"${ROOT_DIR}" \
  -Xcc -I"${LYNX_DIR}" \
  -Xcc -I"${LYNX_DIR}/platform/embedder/public/capi" \
  "${ROOT_DIR}/examples/dioxus-native-demo/macos/main.swift" \
  -L"${APP_BUNDLE}/Contents/Frameworks" \
  -lLynx -llynx_dioxus_native_demo \
  -Xlinker -rpath -Xlinker @executable_path/../Frameworks \
  -framework AppKit \
  -o "${APP_BUNDLE}/Contents/MacOS/LynxDioxusDemo"

codesign --force --sign - "${APP_BUNDLE}/Contents/MacOS/LynxDioxusDemo" >/dev/null 2>&1

echo "Built ${APP_BUNDLE}"
if [[ "${1:-}" != "--build-only" ]]; then
  exec "${APP_BUNDLE}/Contents/MacOS/LynxDioxusDemo"
fi
