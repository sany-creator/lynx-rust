# Architecture & Design

This document describes the internal architecture, crate boundaries, LynxEngine patch series, and contributor workflows for `lynx-rust`.

For getting started as an application developer, see the [README](../README.md). For unsupported capabilities and integration gaps, see [Known Limitations](limitations.md).

## Layer Architecture

The workspace is organized into three strict library layers plus examples and build tooling:

```text
+----------------------------------------------------------------------+
|  Application & Examples                                              |
|    examples/window-modal-demo  (macOS/Linux/Windows/Android Modal)   |
|    examples/dioxus-calculator  (dual-target: native + wasm32 guest)  |
|    examples/lynx-explorer      (Wasm launcher/CLI + showcases, dual) |
|    examples/dioxus-native-demo / examples/native-demo                |
+-----------------------------------+----------------------------------+
                                    |
+-----------------------------------v----------------------------------+
|  2.5 Framework-agnostic DOM Bridge (peer runtimes share this layer)   |
|    crates/lynx-dom        — tag/event/UA mappings + DomBridge        |
|                             (consolidated per-SignId NodeState)      |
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
|                             HostCapabilities + injectable HostBackend|
|                             macOS AppKit / Linux & Windows winit      |
|                             + softbuffer / Android LynxView          |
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
   - `lynx-dom` (framework-agnostic DOM bridge) owns HTML/DSL semantic mappings and consolidated Rust-side node bookkeeping; it depends only on `lynx-renderer` and has no UI-framework dependency.
   - `lynx-host` stays framework-agnostic — it only knows how to open windows/activities/dialogs/sheets and mount any `impl lynx_renderer::Mountable`. Backends advertise `HostCapabilities` and expose presentation support up front via `Unsupported` errors. The Windows backend uses `winit` + `softbuffer` and drives LynxEngine's windowless software renderer through `lynx.dll` (`HostCapabilities::{WINDOW, DIALOG, SHEET, HEADLESS, MULTI_WINDOW}`); `render_headless` is available on macOS and Windows.
   - `lynx-dioxus` and `lynx-wasm` are peer page runtimes that both implement `Mountable`; `lynx-dioxus` reuses `lynx-dom`. `scripts/check-architecture.sh` enforces these dependency boundaries in CI.
4. **Unified Static + Dynamic Mounting (`Mountable`)**: Both `DioxusApp` (compiled natively) and `WasmApp` (`.wasm` bytecode interpreted by WAMR Fast-Interp) implement `lynx_renderer::Mountable`, so `lynx-host` opens and hot-replaces them identically across desktop and Android. Cloneable pages expose a `try_clone` rollback copy so a failed replacement restores the previous page.
5. **Cross-Platform Window & Modal Abstraction**: `HostApp::open(WindowConfig, impl Mountable)` with `WindowPresentation::{Window, Dialog, Sheet}` maps to native `NSWindow` / floating dialog / attached sheet on macOS, `LynxHostActivity` / system `Dialog` on Android, and always-on-top frames on Linux / Windows. [`WindowPresentation::Overlay(OverlayConfig)`](overlay-window-design.md) requests a native floating surface and carries its screen placement. `HostApp::from_backend` accepts custom `HostBackend` implementations for embedding and tests; missing capabilities fail with structured `Unsupported` errors instead of panics.
6. **Versioned Wasm ABI & Verified FFI Layout**: The Wasm guest ABI uses a packed `major.minor` version word (`major << 16 | minor`). Guests export `lynx_wasm_abi_version()` and hosts accept any guest with the same major version (minor versions are backward compatible in both directions) while rejecting cross-major versions before invoking any other guest entry point. Within a major version the host import table and export semantics stay frozen/additive; incompatible changes require bumping `ABI_VERSION_MAJOR`. Host import names/signatures live in a shared contract table, and an integration test compiles a C probe against `include/lynx_renderer.h` to verify every Rust FFI constant, struct size, and field offset.

### Public API review

Treat a public API change as a separate design decision, even when it arrives
inside a bug fix. Before implementation, describe the proposed contract in an
issue or PR. Reviewers must check the actual public diff against that proposal
and wait for explicit maintainer approval before approving or merging it.
Reopen the decision if later commits change the contract.

For `lynx-host`, expose reusable window and platform capabilities. The backend
owns OS protocol handling, focus, IME composition and caret geometry. Applications
or editing components own shortcut schemes, command mappings and editing
preferences. For example, an editor can choose Emacs bindings without making
every window carry a keymap option. Apply the same boundary to callbacks,
feature flags and platform-specific extensions.

Every proposal must answer these questions:

1. **Who needs it?** Describe the use cases beyond the immediate application,
   why the existing API is insufficient, and which layer owns the behavior.
   Keep the implementation private when the existing contract suffices.
2. **What changes for callers?** Show the smallest public diff and example
   usage. Include defaults, event ordering, ownership and failure behavior
   where relevant. Separate optional product behavior from platform support
   so the latter can land independently.
3. **What happens on each platform?** Cover Linux, macOS, Windows and Android,
   including relevant backends and older SDKs. Specify how callers detect
   unsupported capabilities and what fallback is available. A platform-only
   API requires an explicit rationale and approval; `#[cfg]` alone only
   controls compilation.
4. **How will existing users migrate?** Check struct literals, exhaustive
   matches, callbacks, defaults and ABI compatibility. Document any breaking
   change, migration path and version impact. Include tests for the supported
   behavior and for unavailable capabilities.

If the proposal is missing or unresolved, request changes. Split out the
public change when the internal fix can ship independently.

### Linux windows and frame scheduling

`LinuxDesktopApp` keeps one map of host IDs to `LinuxWindow` instances.
Each window owns a `MountedLynxView` for page replacement, renderer tasks,
pointer state and frame scheduling. `WindowBackend` selects winit or
Wayland layer-shell for native surfaces, visibility and output tracking.
Recreating a layer surface preserves the mounted page and its frame clock.

For native and Wasm pages in Linux windows, `lynx-host` supplies LynxEngine
with a per-window VSync monitor. Each request reads the current output's
refresh rate in millihertz (60 Hz if unavailable). Regular Wayland windows use
winit's `pre_present_notify` before EGL and softbuffer commits. Layer-shell
overlays track the current modes of the outputs entered by their `wl_surface`,
use the highest reported refresh rate when spanning outputs, and request
`wl_surface.frame` callbacks on their own Wayland connection. A redraw near the
next deadline can deliver the pending tick; the event loop also wakes at
the deadline so an animation can progress without a surface commit.
Idle windows have no VSync deadline. This targets the output rate without
guaranteeing presentation timing or variable refresh rate synchronization.
SDKs without custom VSync use the engine clock.
For a controlled comparison, `WindowConfig::target_fps` selects a fixed
clock for a single Linux window or overlay. The standalone [frame-rate example](../examples/frame-rate/)
runs the same motion in one window per requested rate (default: 60 and 144 FPS).

### Open question: Dioxus element vocabulary

`lynx-dioxus` currently uses `lynx-dom` to translate HTML-style RSX into Lynx
elements and events. A [proposed direct Lynx option](future.md#dioxus-with-native-lynx-elements)
would keep Dioxus components, hooks and `rsx!` while restricting the element
tree to structures LynxEngine supports directly.

The choice of update model is independent of the element vocabulary. See
[Choosing additional UI frameworks](future.md#choosing-additional-ui-frameworks)
for the trade-offs between component reconciliation and fine-grained bindings.

### Open question: Wasm pages or standalone applications?

Today a Wasm guest renders content inside a host-owned container. The host
chooses the initial window size, constraints and title before mounting the
guest. The [Wasm ABI](../crates/lynx-renderer/src/wasm_abi.rs) exposes rendering
operations and events; it has no native window controls.

Whether guests should also act as standalone applications remains open.
See [Future directions](future.md#wasm-application-boundary) for the decisions
that would shape any extension to this contract.

## Workspace Packages

| Layer | Package / Path | Responsibility | Docs |
| --- | --- | --- | --- |
| **Core ABI** | [`include/lynx_renderer.h`](../include/lynx_renderer.h) | 20-primitive C ABI + `"lynx.element_query"` v1 | [API Spec](native-renderer-api.md) |
| **Core (FFI)** | [`crates/lynx-renderer-sys`](../crates/lynx-renderer-sys) | Minimal `#[repr(C)]` FFI bindings | [API Spec](native-renderer-api.md) |
| **Core (Safe)** | [`crates/lynx-renderer`](../crates/lynx-renderer) | Safe Rust API, `Mountable`, `ElementQuery`, `MockHost`, `wasm32` guest ABI | [Core README](../crates/lynx-renderer/README.md) |
| **DOM Bridge** | [`crates/lynx-dom`](../crates/lynx-dom) | Framework-agnostic tag/event/UA mappings and `DomBridge` consolidated `NodeState` bookkeeping | — |
| **Host** | [`crates/lynx-host`](../crates/lynx-host) | Cross-platform host (`Host`, `HostApp`, `HostCapabilities`, `HostBackend`, `WindowHandle`, `WindowPresentation`); desktop backends guarantee first-frame-direct window reveal | [Host README](../crates/lynx-host/README.md) |
| **Build Support** | [`crates/lynx-build-support`](../crates/lynx-build-support) | Shared native SDK download/checksum helpers, cache dir discovery, offline policy, WAMR cache support | — |
| **DSL** | [`crates/lynx-dioxus`](../crates/lynx-dioxus) | Dioxus 0.7 backend (`dioxus-html`, `dioxus-hooks`, `<Modal>`, `MountedData`, `launch`) | [Dioxus README](../crates/lynx-dioxus/README.md) |
| **Wasm Runtime** | [`crates/lynx-wasm`](../crates/lynx-wasm) | WAMR Fast-Interp runtime (`WasmApp`, `WasmHandler`) | — |
| **CSS Tooling** | [`crates/lynx-css-build`](../crates/lynx-css-build), [`tools/lynx-stylist-cssc`](../tools/lynx-stylist-cssc) | Build-time compiler for Lynx binary CSS fragments | [LYNX_CSSC.md](../LYNX_CSSC.md) |
| **SDK Delivery** | [`scripts/fetch-lynx-sdk.sh`](../scripts/fetch-lynx-sdk.sh), [`scripts/build-lynx-sdk.sh`](../scripts/build-lynx-sdk.sh) | Prebuilt macOS, Linux, Windows & Android LynxEngine SDK download and CI/local build scripts | [Size Optimization Plan](lynx-sdk-size-optimization.md) |
| **Examples** | [`examples/`](../examples/) | `window-modal-demo`, `dioxus-calculator`, `dialect-demo`, `dioxus-native-demo`, `lynx-explorer`, `android` | — |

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
9. `0009-Enable-default-PageConfig-CSS-and-layout-features-in.patch` — Enable default `PageConfig` CSS and layout features in the native renderer
10. `0010-Add-napi-env-dependency-for-Windows-lite-builds.patch` — Link `third_party/napi:env` into the Windows lite build so `core/shell`'s `Napi::` wrapper references resolve when `enable_napi_binding = false`
11. `0011-Add-Linux-symbol-export-filter-for-liblynx.patch` — Restrict Linux `liblynx.so` dynamic exports to the public C API via a GNU version script
12. `0012-Port-lynx-cssc-binary-writer-to-Windows.patch` — Port the template binary writer's directory helpers to Win32 and neutralize the `windows.h` `GetObject` macro
13. `0013-Enable-host-tool-sources-on-Windows.patch` — Let Windows host tools keep the Lepus encoder, QuickJS, and default `LynxEnv` sources via `enable_host_tool`
14. `0014-Use-Google-Maven-mirror-for-Jacoco.patch` — Download JaCoCo from Google's Maven Central mirror to avoid CI 429s
15. `0015-Cache-Linux-default-font-manager.patch` — Reuse the Linux default font manager across text nodes
16. `0016-Redraw-replaced-GLDirect-surfaces.patch` — Request a frame for a replacement GLDirect surface without changing the viewport
17. `0017-Prewarm-Linux-font-manager.patch` — Expose an optional hook to initialize the shared Fontconfig font manager during Linux host startup
18. `0018-Reuse-Linux-system-family-check.patch` — Cache the most recent successful Linux system font family lookup per thread
19. `0019-Report-painted-Linux-caret.patch` — Report the painted Linux caret after alignment and scrolling
20. `0020-Align-single-line-input-placeholder.patch` — Align single-line placeholder text with the caret gutter and shaped line height
21. `0021-Linux-single-line-Home-End.patch` — Support Home and End in Linux windowless single-line inputs

The canonical list is always [`patches/lynx/series`](../patches/lynx/series); update this summary whenever the series changes. Compiler-config patches for the Habitat-synced `third_party/lynx/build` checkout are kept separately in [`patches/lynx-buildroot/`](../patches/lynx-buildroot/) and applied by the SDK build script after `hab sync`.

## Prebuilt SDK Delivery & CI

`scripts/lynx-sdk-tag.sh` computes a content-addressed SDK tag (`lynx-sdk-<lynx_sha8>-<patches_sha8>`) from `third_party/lynx` HEAD plus `patches/lynx/` and `patches/lynx-buildroot/` series and all listed patches.

- On changes to `third_party/lynx`, `patches/lynx/`, or `patches/lynx-buildroot/`, GitHub Actions ([`.github/workflows/build-lynx-sdk.yml`](../.github/workflows/build-lynx-sdk.yml)) builds and publishes prebuilt SDK archives to GitHub Releases.
- `crates/lynx-build-support/src/sdk.rs` is the single source of truth for the pinned `DEFAULT_SDK_TAG` and release SHA-256 checksums for all desktop runtimes, `lynx-cssc` host compilers, and the Android runtime. `lynx-host`, `lynx-css-build`, `xtask`, and `examples/android` (via `cargo xtask fetch-sdk`) all resolve and fetch through it.
- Inside this repository, `.cargo/config.toml` sets `LYNX_CACHE_DIR` to `.deps` so all build scripts share one `.deps/lynx-sdk/<TAG>/` cache. Standalone crates.io applications default to Cargo's `$OUT_DIR/lynx-sdk/<TAG>/` and can optionally set `LYNX_CACHE_DIR` to share one cache across multiple crates or projects. Set `LYNX_SDK_NO_AUTO_FETCH=1` or `LYNX_OFFLINE=1` / `CARGO_NET_OFFLINE=1` to disable network access, or override individual artifacts with `LYNX_DYLIB_PATH`, `LYNX_ICU_DATA_PATH`, and `LYNX_CSSC`. `lynx-wasm` caches built `libiwasm.a` per WAMR revision/target under `$LYNX_CACHE_DIR/wamr/` (or `$OUT_DIR/native-deps/wamr/`) and accepts a prebuilt `LYNX_WAMR_LIB_DIR` / `LYNX_WAMR_CACHE_DIR` override.
- `scripts/check-architecture.sh` enforces crate dependency boundaries (run as part of `scripts/verify.sh`), and `crates/lynx-renderer-sys/tests/header_layout.rs` compiles a C probe against `include/lynx_renderer.h` to catch Rust FFI layout/constant drift.
- The `xtask` crate plus `.cargo/config.toml` aliases (`cargo package-macos` / `cargo xtask package-macos`) assemble a self-contained macOS `.app` bundle (`Contents/MacOS/<binary>`, `Contents/Frameworks/libLynx.dylib`, `Contents/Resources/icudtl.dat`, ad-hoc signed by default). The macOS loader already prefers `Contents/Frameworks/libLynx.dylib` and `Contents/Resources/icudtl.dat`, so bundled apps run without the repository or `.deps` cache.
- To build the SDK locally:

```bash
./scripts/build-lynx-sdk.sh --platform macos|linux|windows|android
```

Windows SDK builds are assembled into `.deps/lynx-sdk/<TAG>/windows/{lynx.dll,icudtl.dat,manifest.json}` from Git Bash and use `buildtools/gn/gn.exe` + `buildtools/ninja/ninja.exe` with Visual Studio 2022's Clang/LLVM toolchain (`is_clang = true`), targeting `//platform/windows:windows`. The same job also builds `host-windows-x64/lynx-cssc.exe` from a standalone GN out directory. Patch `0001` exports `lynx_renderer_get_api` with `__declspec(dllexport)` on Windows so the host can `GetProcAddress` it from `lynx.dll`.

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
