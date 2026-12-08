# Lynx Native Renderer & Rust UI

English | [简体中文](README.zh-CN.md)

> [!WARNING]
> **Experimental research project.** Not an officially supported Lynx or Dioxus integration.

Drive Lynx's native Fiber element engine and Clay renderer directly from Rust — **no JavaScript runtime, no MTS/Lepus template bundle, no shadow DOM, and no intermediate command serialization**.

## Architecture

The workspace is organized into four clean, independent layers:

```text
+----------------------------------------------------------------------+
|  Application Layer                                                   |
|    examples/dioxus-native-demo (fn main() -> cargo run)              |
|    examples/native-demo        (zero-DSL pure Rust)                  |
+-----------------------------------+----------------------------------+
                                    |
+-----------------------------------v----------------------------------+
|  DSL Layer  (zero unsafe, standard upstream Rust UI APIs)            |
|    crates/lynx-dioxus  — Dioxus 0.7 (dioxus-html + dioxus-hooks)     |
+-----------------------------------+----------------------------------+
                                    |
+-----------------------------------v----------------------------------+
|  Core Layer (Model 2: Send+Sync Renderer/Dispatcher, !Send Handler)  |
|    crates/lynx-native-renderer     — Safe Rust API + ElementQuery    |
|    crates/lynx-native-renderer-sys — 1:1 #[repr(C)] FFI bindings     |
|    include/lynx_renderer.h         — 20-primitive C ABI              |
+-----------------------------------+----------------------------------+
                                    |
+-----------------------------------v----------------------------------+
|  Platform / Host Layer                                               |
|    crates/lynx-desktop   — Pure-Rust macOS Clay window launcher      |
|    adapters/android      — Android LynxView JNI integration          |
|    patches/lynx/         — Lynx Fiber C ABI + Clay/Android host API  |
+----------------------------------------------------------------------+
```

### Core Design Principles

1. **C++ Single Source of Truth (SSOT)**: Elements use Lynx Core's native `int32_t` sign (`SignId`) directly. Rust never duplicates the DOM tree or buffers commands into a `CommandBatch`.
2. **20 Core Primitives + Versioned Extensions**: Only irreducible retained-mode primitives live in `include/lynx_renderer.h`; read-only queries (`"lynx.element_query"` v1) and future capabilities plug in via `get_extension`.
3. **Model 2 Threading**: `Renderer<H>` and `Dispatcher<H>` are `Send + Sync` (callable from UI, Tokio, or background threads), while guest state `H` (e.g. Dioxus `VirtualDom`) may be `!Send` and lives strictly on Lynx's TASM thread.
4. **Standard DSL Experience**: Business components write standard `dioxus-html` / `dioxus-hooks` (`#[component]`, `div`/`h1`/`button`/`input`, `onclick`/`oninput`/`onmounted`, `use_signal`/`use_memo`/`use_effect`, CSS classes) with `#![forbid(unsafe_code)]`.

## Workspace Packages & Documentation

| Layer | Package / Path | Responsibility | Docs |
| --- | --- | --- | --- |
| **Core ABI** | [`include/lynx_renderer.h`](include/lynx_renderer.h) | 20-primitive C ABI + `"lynx.element_query"` v1 | [API Spec](docs/native-renderer-api.md) |
| **Core (FFI)** | [`crates/lynx-native-renderer-sys`](crates/lynx-native-renderer-sys) | Minimal `#[repr(C)]` FFI bindings | [API Spec](docs/native-renderer-api.md) |
| **Core (Safe)** | [`crates/lynx-native-renderer`](crates/lynx-native-renderer) | Safe Model 2 Rust API, `ElementQuery`, in-memory `MockHost` | [Core README](crates/lynx-native-renderer/README.md) |
| **DSL** | [`crates/lynx-dioxus`](crates/lynx-dioxus) | Dioxus 0.7 backend (`dioxus-html`, `dioxus-hooks`, CSS matcher, `MountedData`) | [Dioxus README](crates/lynx-dioxus/README.md) |
| **Platform** | [`crates/lynx-desktop`](crates/lynx-desktop) | Pure-Rust macOS Clay window launcher (`cargo run`, zero-flash first frame) | [Desktop README](crates/lynx-desktop/README.md) |
| **Platform** | [`adapters/android`](adapters/android), [`examples/android`](examples/android) | Android `LynxView` host bridge & demo app | [Android README](adapters/android/README.md) |
| **CSS Tooling** | [`crates/lynx-css-build`](crates/lynx-css-build), [`tools/stylist-lynx-cssc`](tools/stylist-lynx-cssc) | Build-time compiler for raw Lynx CSS fragments | [LYNX_CSSC.md](LYNX_CSSC.md) |
| **Examples** | [`examples/dioxus-native-demo`](examples/dioxus-native-demo) | Interactive Dioxus 0.7 macOS Clay desktop app | — |
| **Examples** | [`examples/native-demo`](examples/native-demo) | Zero-DSL pure-Rust counter & layout inspection demo | — |

## Quick Start

### 1. Run Host Tests & Lint (No Native Lynx Build Required)

All Core, DSL, and CSS tests run against the pure-Rust in-memory `MockHost`:

```bash
cargo test --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
```

### 2. Run the Dioxus 0.7 Desktop App on macOS Clay

Requires a built `third_party/lynx/out/clay_macos/libLynx.dylib` (from `patches/lynx/`):

```bash
cargo run -p lynx-dioxus-native-demo
```

`lynx-desktop` automatically discovers `libLynx.dylib` and `icudtl.dat` in the workspace (or via `LYNX_DYLIB_PATH` / `LYNX_ICU_DATA_PATH`) and opens a native macOS window with zero-flash first-frame reveal.

## Lynx Patches

All native engine changes are maintained as clean git patches under [`patches/lynx/`](patches/lynx/README.md):

1. `0001-Add-native-renderer-C-API-20-primitive-v1.patch` — Core 20-primitive C ABI & `"lynx.element_query"` v1
2. `0002-Add-lynx-cssc-host-tool.patch` — Build-time `lynx-cssc` compiler
3. `0003-Add-Android-native-renderer-host-LynxJNI.patch` — Android `LynxView` host registration
4. `0004-Add-Clay-embedder-native-renderer-host-CAPI.patch` — Clay embedder host CAPI (`lynx_view_register_native_renderer_host`)

## License

Apache-2.0. See [LICENSE](LICENSE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
