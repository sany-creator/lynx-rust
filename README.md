# Lynx Native Renderer & Rust UI

English | [简体中文](README.zh-CN.md)

> [!WARNING]
> **Experimental research project.** Not an officially supported Lynx or Dioxus integration.

Drive Lynx's native Fiber element engine and Clay renderer directly from Rust (both static native binaries and dynamic `wasm32` modules via WAMR) — **no JavaScript runtime, no MTS/Lepus template bundle, no shadow DOM, and no intermediate command serialization**.

## Architecture

The workspace is organized into four clean, independent layers:

```text
+----------------------------------------------------------------------+
|  Application & Examples                                              |
|    examples/window-modal-demo  (macOS & Android Window/Dialog/Sheet) |
|    examples/dioxus-calculator  (dual-target: native + wasm32 guest)  |
|    examples/wasm-runner        (host runner loading .wasm modules)   |
|    examples/dioxus-native-demo / examples/native-demo                |
+-----------------------------------+----------------------------------+
                                    |
+-----------------------------------v----------------------------------+
|  DSL & Dynamic Runtime Layer                                         |
|    crates/lynx-dioxus     — Dioxus 0.7 (dioxus-html + dioxus-hooks)  |
|    crates/lynx-wasm-host  — WAMR Fast-Interp host (WasmApp/Handler)  |
+-----------------------------------+----------------------------------+
                                    |
+-----------------------------------v----------------------------------+
|  Core Renderer Layer (Send+Sync Renderer/Dispatcher, !Send Handler)  |
|    crates/lynx-renderer     — Safe Rust API + wasm32 guest ABI       |
|    crates/lynx-renderer-sys — 1:1 #[repr(C)] FFI bindings            |
|    include/lynx_renderer.h  — 20-primitive C ABI + element_query v1  |
+-----------------------------------+----------------------------------+
                                    |
+-----------------------------------v----------------------------------+
|  Cross-Platform Host Layer                                           |
|    crates/lynx-host       — Host / HostApp / WindowHandle / <Window> |
|                             macOS Clay (NSWindow/Sheet) + Android    |
|    examples/android       — Android LynxHostRuntime & demo APK       |
|    patches/lynx/          — Lynx Fiber C ABI + Clay/Android host API |
+----------------------------------------------------------------------+
```

### Core Design Principles

1. **LynxEngine Single Source of Truth (SSOT)**: Elements use LynxEngine's native `int32_t` sign (`SignId`) directly. Rust and Wasm guests never duplicate the DOM tree or buffer commands into a batch wire format.
2. **20 Core Primitives + Versioned Extensions**: Only irreducible retained-mode primitives live in `include/lynx_renderer.h`; read-only queries (`"lynx.element_query"` v1) and future capabilities plug in via `get_extension`.
3. **Unified Static + Dynamic Mounting (`Mountable`)**: Both `DioxusApp` (compiled natively) and `WasmApp` (`.wasm` bytecode interpreted by WAMR) implement `lynx_renderer::Mountable`, so `lynx-host` opens and hot-replaces them identically across macOS and Android.
4. **Cross-Platform Window & Modal Abstraction**: `HostApp::open(WindowConfig, impl Mountable)` and declarative `<Window presentation={Window | Dialog | Sheet}>` map cleanly to native `NSWindow` / floating dialog / attached sheet on macOS and `LynxHostActivity` / system `Dialog` on Android.

## Workspace Packages & Documentation

| Layer | Package / Path | Responsibility | Docs |
| --- | --- | --- | --- |
| **Core ABI** | [`include/lynx_renderer.h`](include/lynx_renderer.h) | 20-primitive C ABI + `"lynx.element_query"` v1 | [API Spec](docs/native-renderer-api.md) |
| **Core (FFI)** | [`crates/lynx-renderer-sys`](crates/lynx-renderer-sys) | Minimal `#[repr(C)]` FFI bindings | [API Spec](docs/native-renderer-api.md) |
| **Core (Safe)** | [`crates/lynx-renderer`](crates/lynx-renderer) | Safe Rust API, `Mountable`, `ElementQuery`, `MockHost`, `wasm32` guest ABI | [Core README](crates/lynx-renderer/README.md) |
| **DSL** | [`crates/lynx-dioxus`](crates/lynx-dioxus) | Dioxus 0.7 backend (`dioxus-html`, `dioxus-hooks`, `<Modal>`, `MountedData`) | [Dioxus README](crates/lynx-dioxus/README.md) |
| **Wasm Host** | [`crates/lynx-wasm-host`](crates/lynx-wasm-host) | WAMR Fast-Interp runtime (`WasmApp`, `WasmHandler`) | — |
| **Host** | [`crates/lynx-host`](crates/lynx-host) | Cross-platform host (`Host`, `HostApp`, `WindowHandle`, `<Window>`) for macOS Clay & Android | — |
| **CSS Tooling** | [`crates/lynx-css-build`](crates/lynx-css-build), [`tools/stylist-lynx-cssc`](tools/stylist-lynx-cssc) | Build-time compiler for Lynx CSS fragments | [LYNX_CSSC.md](LYNX_CSSC.md) |
| **SDK Delivery** | [`scripts/fetch-lynx-sdk.sh`](scripts/fetch-lynx-sdk.sh), [`scripts/build-lynx-sdk.sh`](scripts/build-lynx-sdk.sh) | Prebuilt macOS & Android Lynx SDK download and CI/local build scripts | [Size Optimization Plan](docs/lynx-sdk-size-optimization.md) |
| **Examples** | [`examples/window-modal-demo`](examples/window-modal-demo), [`examples/dioxus-calculator`](examples/dioxus-calculator), [`examples/wasm-runner`](examples/wasm-runner), [`examples/android`](examples/android) | Multi-window/dialog/sheet demo, native + Wasm calculator, Android APK | — |

## Quick Start (No LynxEngine Build Required)

If you cloned without `--recursive`, initialize only the lightweight WAMR submodule (no need to initialize `third_party/lynx`):

```bash
git submodule update --init --depth 1 third_party/wasm-micro-runtime
```

### 1. Run Workspace Tests & Lint

All Core, DSL, CSS, and WAMR integration tests run against the pure-Rust in-memory `MockHost`:

```bash
cargo build -p lynx-dioxus-calculator --target wasm32-unknown-unknown --release
cargo test --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
```

### 2. Run on macOS Clay (Auto-Fetches Prebuilt Lynx SDK)

On first run, `crates/lynx-host/build.rs` automatically downloads the matching prebuilt macOS Lynx SDK from GitHub Releases into `.deps/lynx-sdk/current/macos/` (no `third_party/lynx` submodule clone or local LynxEngine build required; set `LYNX_SDK_NO_AUTO_FETCH=1` to disable):

```bash
# Multi-window + native macOS Dialog / Sheet demo
cargo run -p lynx-window-modal-demo

# Static Dioxus calculator
cargo run -p lynx-dioxus-calculator

# Dynamic Wasm calculator via WAMR
cargo run -p lynx-wasm-runner -- target/wasm32-unknown-unknown/release/lynx_dioxus_calculator.wasm
```

`lynx-host` automatically discovers `libLynx.dylib` and `icudtl.dat` in `.deps/lynx-sdk/current/macos/` (falling back to `third_party/lynx/out/clay_macos/` or `LYNX_DYLIB_PATH` / `LYNX_ICU_DATA_PATH`). You can also pre-fetch manually via `./scripts/fetch-lynx-sdk.sh --platform macos`.

### 3. Build & Run on Android (`arm64-v8a`)

Prerequisites: JDK 11, Android SDK 33, Android NDK r23+ (`25.2.9519653` recommended, via `ANDROID_NDK_HOME` or installed under `$ANDROID_HOME/ndk/`), CMake 3.22+, and Rust targets `wasm32-unknown-unknown` & `aarch64-linux-android`.

`examples/android` automatically fetches the prebuilt Android Lynx SDK into `.deps/lynx-sdk/current/android/`, wires the NDK Clang linker, builds both Rust artifacts (`lynx-dioxus-calculator` + `lynx-android-bridge`), and packages the APK in a single command (pass `-PskipCargoBuild=true` or `LYNX_SKIP_CARGO_BUILD=1` to reuse prebuilt Rust outputs):

```bash
(cd examples/android && ./gradlew :app:assembleDebug)
```

## Lynx Patches

All native engine changes are maintained as ordered git patches under [`patches/lynx/`](patches/lynx/README.md):

1. `0001-Add-native-renderer-C-API-20-primitive-v1.patch` — Core 20-primitive C ABI & `"lynx.element_query"` v1
2. `0002-Add-lynx-cssc-host-tool.patch` — Build-time `lynx-cssc` compiler
3. `0003-Add-Android-native-renderer-host-LynxJNI.patch` — Android `LynxView` host registration
4. `0004-Add-Clay-embedder-native-renderer-host-CAPI.patch` — Clay embedder host CAPI (`lynx_view_register_native_renderer_host`)

When modifying `third_party/lynx` or `patches/lynx/`, GitHub Actions ([`.github/workflows/build-lynx-sdk.yml`](.github/workflows/build-lynx-sdk.yml)) automatically builds and publishes a new content-addressed SDK release (`lynx-sdk-<lynx_sha8>-<patches_sha8>`), or you can build locally via `./scripts/build-lynx-sdk.sh --platform macos|android`.

## License

Apache-2.0. See [LICENSE](LICENSE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
