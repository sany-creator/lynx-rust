# Architecture & Design

This document describes the internal architecture, crate boundaries, LynxEngine patch series, and contributor workflows for `lynx-rust`.

For getting started as an application developer, see the [README](../README.md).

## Layer Architecture

The workspace is organized into three strict library layers plus examples and build tooling:

```text
+----------------------------------------------------------------------+
|  Application & Examples                                              |
|    examples/window-modal-demo  (macOS/Linux/Android Window/Modal)    |
|    examples/dioxus-calculator  (dual-target: native + wasm32 guest)  |
|    examples/wasm-runner        (host runner loading .wasm modules)   |
|    examples/wasm-browser       (URL bar fetching & opening .wasm)    |
|    examples/lynx-explorer      (dual-target: native + wasm32 guest)  |
|    examples/dioxus-native-demo / examples/native-demo                |
+-----------------------------------+----------------------------------+
                                    |
+-----------------------------------v----------------------------------+
|  3. Page Runtime Layer (peer `impl Mountable` crates)                |
|    crates/lynx-dioxus     — Static Dioxus 0.7 pages                  |
|    crates/lynx-wasm       — Dynamic Wasm pages via WAMR Fast-Interp  |
+-----------------------------------+----------------------------------+
                                    |
+-----------------------------------v----------------------------------+
|  2. Platform Container Layer (framework-agnostic)                    |
|    crates/lynx-host       — Host / HostApp / WindowHandle            |
|                             macOS / Linux Clay + Android             |
|    examples/android       — Android LynxHostRuntime & demo APK       |
+-----------------------------------+----------------------------------+
                                    |
+-----------------------------------v----------------------------------+
|  1. Core Rendering Protocol (zero OS / UI-framework dependencies)    |
|    crates/lynx-renderer     — Safe Rust API + wasm32 guest ABI       |
|    crates/lynx-renderer-sys — 1:1 #[repr(C)] FFI bindings            |
|    include/lynx_renderer.h  — 20-primitive C ABI + element_query v1  |
+----------------------------------------------------------------------+
                                    |
+-----------------------------------v----------------------------------+
|  LynxEngine (prebuilt SDK or local build via patches/lynx/)          |
|    Fiber Element Engine + Clay Renderer / Android Native Views       |
+----------------------------------------------------------------------+
```

### Core Design Principles

1. **LynxEngine Single Source of Truth (SSOT)**: Elements use LynxEngine's native `int32_t` sign (`SignId`) directly. Rust and Wasm guests never maintain a shadow DOM tree or serialize mutations into an intermediate command batch.
2. **20 Orthogonal Primitives + Versioned Extensions**: Only irreducible retained-mode primitives live in [`include/lynx_renderer.h`](../include/lynx_renderer.h). Read-only queries (`"lynx.element_query"` v1) and future capabilities plug in via `get_extension`.
3. **Strict Layer Separation**:
   - `lynx-renderer-sys` and `lynx-renderer` have zero OS/windowing dependencies and zero UI framework dependencies.
   - `lynx-host` stays framework-agnostic — it only knows how to open windows/activities/dialogs/sheets and mount any `impl lynx_renderer::Mountable`.
   - `lynx-dioxus` and `lynx-wasm` are peer page runtimes that both implement `Mountable`.
4. **Unified Static + Dynamic Mounting (`Mountable`)**: Both `DioxusApp` (compiled natively) and `WasmApp` (`.wasm` bytecode interpreted by WAMR Fast-Interp) implement `lynx_renderer::Mountable`, so `lynx-host` opens and hot-replaces them identically across desktop and Android.
5. **Cross-Platform Window & Modal Abstraction**: `HostApp::open(WindowConfig, impl Mountable)` with `WindowPresentation::{Window, Dialog, Sheet}` maps to native `NSWindow` / floating dialog / attached sheet on macOS and `LynxHostActivity` / system `Dialog` on Android.

## Workspace Packages

| Layer | Package / Path | Responsibility | Docs |
| --- | --- | --- | --- |
| **Core ABI** | [`include/lynx_renderer.h`](../include/lynx_renderer.h) | 20-primitive C ABI + `"lynx.element_query"` v1 | [API Spec](native-renderer-api.md) |
| **Core (FFI)** | [`crates/lynx-renderer-sys`](../crates/lynx-renderer-sys) | Minimal `#[repr(C)]` FFI bindings | [API Spec](native-renderer-api.md) |
| **Core (Safe)** | [`crates/lynx-renderer`](../crates/lynx-renderer) | Safe Rust API, `Mountable`, `ElementQuery`, `MockHost`, `wasm32` guest ABI | [Core README](../crates/lynx-renderer/README.md) |
| **Host** | [`crates/lynx-host`](../crates/lynx-host) | Cross-platform host (`Host`, `HostApp`, `WindowHandle`, `WindowPresentation`) | — |
| **DSL** | [`crates/lynx-dioxus`](../crates/lynx-dioxus) | Dioxus 0.7 backend (`dioxus-html`, `dioxus-hooks`, `<Modal>`, `MountedData`, `launch`) | [Dioxus README](../crates/lynx-dioxus/README.md) |
| **Wasm Runtime** | [`crates/lynx-wasm`](../crates/lynx-wasm) | WAMR Fast-Interp runtime (`WasmApp`, `WasmHandler`) | — |
| **CSS Tooling** | [`crates/lynx-css-build`](../crates/lynx-css-build), [`tools/stylist-lynx-cssc`](../tools/stylist-lynx-cssc) | Build-time compiler for Lynx binary CSS fragments | [LYNX_CSSC.md](../LYNX_CSSC.md) |
| **SDK Delivery** | [`scripts/fetch-lynx-sdk.sh`](../scripts/fetch-lynx-sdk.sh), [`scripts/build-lynx-sdk.sh`](../scripts/build-lynx-sdk.sh) | Prebuilt macOS, Linux & Android LynxEngine SDK download and CI/local build scripts | [Size Optimization Plan](lynx-sdk-size-optimization.md) |
| **Examples** | [`examples/`](../examples/) | `window-modal-demo`, `dioxus-calculator`, `wasm-runner`, `dioxus-native-demo`, `lynx-explorer`, `android` | — |

## LynxEngine Patch Series

All native engine changes are maintained as an ordered Quilt-style patch series under [`patches/lynx/`](../patches/lynx/README.md) (listed in [`patches/lynx/series`](../patches/lynx/series)), with one feature or bugfix per patch so each change can be upstreamed independently:

1. `0001-Add-native-renderer-C-API-20-primitive-v1.patch` — Core 20-primitive C ABI & `"lynx.element_query"` v1
2. `0002-Add-lynx-cssc-host-tool.patch` — Build-time `lynx-cssc` compiler
3. `0003-Add-Android-native-renderer-host-LynxJNI.patch` — Android `LynxView` host registration
4. `0004-Add-Clay-embedder-native-renderer-host-CAPI.patch` — Clay embedder host CAPI (`lynx_view_register_native_renderer_host`)
5. `0005-Downgrade-teardown-lifecycle-logs-from-LOGE.patch` — Downgrade routine teardown lifecycle logs (`ElementManager::WillDestroy`, `LayoutContext::UnlinkNode*`) from `LOGE`
6. `0006-Downgrade-missing-view-log-in-ViewContext-RemoveView.patch` — Downgrade missing-view log in Clay `ViewContext::RemoveView` to `FML_DLOG`
7. `0007-Release-ServiceManager-before-EmbedderThreadHost-teardown.patch` — Release Clay `ServiceManager` before `EmbedderThreadHost` teardown so `Actor<UIFrameService>` shuts down on a live `EmbedderTaskRunner`
8. `0008-Destroy-pending-tasks-before-marking-EmbedderTaskRunner-destroyed.patch` — Drain and destroy pending closures in `EmbedderTaskRunner::OnThreadHostDestroyed()` before setting `thread_host_destroyed_ = true`

## Prebuilt SDK Delivery & CI

`scripts/lynx-sdk-tag.sh` computes a content-addressed SDK tag (`lynx-sdk-<lynx_sha8>-<patches_sha8>`) from `third_party/lynx` HEAD and `patches/lynx/series` + all listed patches.

- On changes to `third_party/lynx` or `patches/lynx/`, GitHub Actions ([`.github/workflows/build-lynx-sdk.yml`](../.github/workflows/build-lynx-sdk.yml)) builds and publishes prebuilt SDK archives to GitHub Releases.
- `crates/lynx-host/build.rs` automatically downloads and verifies the matching desktop SDK on first build (set `LYNX_SDK_NO_AUTO_FETCH=1` to disable, or override with `LYNX_DYLIB_PATH` / `LYNX_ICU_DATA_PATH`).
- To build the SDK locally:

```bash
./scripts/build-lynx-sdk.sh --platform macos|linux|android
```

## Contributing & Running Tests

If you cloned without `--recursive`, initialize only the lightweight WAMR submodule (no need to initialize `third_party/lynx`):

```bash
git submodule update --init --depth 1 third_party/wasm-micro-runtime
```

All Core, DSL, CSS, and WAMR integration tests run against the pure-Rust in-memory `MockHost` without requiring a local LynxEngine build:

```bash
cargo build -p lynx-dioxus-calculator --target wasm32-unknown-unknown --release
cargo test --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
```

The `lynx-explorer` example ships the same Home/Settings/Showcase UI as both a native desktop binary and a wasm32 guest:

```bash
cargo run -p lynx-explorer                       # desktop (optional arg: a page or .wasm URL)
cargo build -p lynx-explorer --lib --target wasm32-unknown-unknown --release
```
