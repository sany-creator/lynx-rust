# lynx-rust

English | [简体中文](README.zh-CN.md)

[![Crates.io](https://img.shields.io/crates/v/lynx-dioxus.svg)](https://crates.io/crates/lynx-dioxus)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

**Build native cross-platform UIs in Rust powered by LynxEngine — with Dioxus 0.7 ergonomics, zero JavaScript runtime, and optional dynamic `.wasm` hot-loading.**

> [!NOTE]
> Experimental project — not an officially supported Lynx or Dioxus integration.

## Highlights

- **Write UI in idiomatic Rust (`rsx!` + hooks)** — Powered by Dioxus 0.7 (`use_signal`, `use_memo`, `use_effect`, standard HTML elements, CSS inline styles & compiled stylesheets).
- **Native performance, zero JS overhead** — Drives LynxEngine's native Fiber element tree and Clay / Android native rendering pipeline directly, with no JS engine and no shadow DOM.
- **Zero local engine setup** — Prebuilt LynxEngine SDKs are downloaded automatically on your first `cargo run`.
- **Static native + Dynamic Wasm** — Compile your UI directly into the binary, or compile the exact same Dioxus code to `wasm32` and hot-load it via embedded WAMR.
- **Cross-platform windows & modals** — Open windows, floating dialogs, and attached sheets across macOS, Linux, Windows, and Android through one unified API (`lynx-host`).

## Quick Start

Create a new Rust binary and add a single dependency:

```bash
cargo new my-lynx-app
cd my-lynx-app
cargo add lynx-dioxus
```

Replace `src/main.rs`:

```rust
use lynx_dioxus::prelude::*;

fn main() {
    lynx_dioxus::launch(App);
}

#[component]
fn App() -> Element {
    let mut count = use_signal(|| 0);

    rsx! {
        div {
            display: "flex",
            flex_direction: "column",
            align_items: "center",
            justify_content: "center",
            width: "100%",
            height: "100%",
            background_color: "#f5f5f7",
            p {
                font_size: "36px",
                font_weight: "700",
                color: "#1d1d1f",
                "Count: {count}"
            }
            div {
                margin_top: "16px",
                padding: "10px 24px",
                border_radius: "8px",
                background_color: "#007aff",
                onclick: move |_| count += 1,
                p {
                    color: "#ffffff",
                    font_size: "16px",
                    "Increment"
                }
            }
        }
    }
}
```

Run it:

```bash
cargo run
```

On the first build, `lynx-host` automatically fetches the matching prebuilt LynxEngine SDK from GitHub Releases — no manual engine build required.

> **Windows:** `lynx-host` loads `lynx.dll` + `icudtl.dat` via the same SDK resolution (`.deps/lynx-sdk/current/windows/`, `LYNX_DYLIB_PATH` / `LYNX_ICU_DATA_PATH`, or `third_party/lynx/out/clay_windows/`). To build the engine locally on Windows, run `./scripts/build-lynx-sdk.sh --platform windows` from Git Bash with Visual Studio 2022 (including the Clang/LLVM component) and Python installed. GUI binaries should add `#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]` (as the examples do) so Windows does not open a console window when the executable is launched.

### Custom Window Configuration

```rust
use lynx_dioxus::{DioxusApp, WindowConfig};

fn main() {
    lynx_dioxus::launch_with_config(
        WindowConfig::default()
            .with_title("My Lynx App")
            .with_size(640.0, 480.0),
        DioxusApp::new(App),
    );
}
```

### Multi-Window, Dialogs & Sheets

Use `HostApp` to open secondary windows, floating dialogs, or attached sheets backed by native `NSWindow` / sheets on macOS, `Activity` / system `Dialog` on Android, and always-on-top frames on Linux / Windows:

```rust
use lynx_dioxus::{DioxusApp, HostApp, WindowConfig, WindowPresentation};

// Inside a running HostApp:
let dialog = host.open(
    WindowConfig::default()
        .with_title("Settings")
        .with_size(360.0, 260.0)
        .with_presentation(WindowPresentation::Sheet),
    DioxusApp::new(SettingsDialog),
)?;
```

See [`examples/window-modal-demo`](examples/window-modal-demo) for a complete multi-window + dialog/sheet example.

### Dynamic Wasm Pages (Optional)

The exact same Dioxus component can be exported as a `wasm32-unknown-unknown` module with `lynx_dioxus::export!(App);` and loaded dynamically at runtime via `lynx-wasm`:

```rust
use lynx_host::{WindowConfig, run_window};
use lynx_wasm::WasmApp;

fn main() {
    let wasm_bytes = std::fs::read("my_page.wasm").unwrap();
    run_window(
        WindowConfig::default().with_title("Dynamic Wasm Page"),
        WasmApp::new(wasm_bytes),
    );
}
```

## Try the Examples

Clone the repo (no need to initialize `third_party/lynx`):

```bash
git clone https://github.com/sany-creator/lynx-rust.git
cd lynx-rust
git submodule update --init --depth 1 third_party/wasm-micro-runtime
```

Linux applications using `lynx-host` link against libxkbcommon for Wayland
keyboard input. Install the development package before building, even with
a prebuilt Lynx SDK (`sudo apt install libxkbcommon-dev` on Debian/Ubuntu).

Run desktop examples (macOS / Linux / Windows):

```bash
# Multi-window + Dialog / Sheet demo
cargo run -p lynx-window-modal-demo

# Static Dioxus calculator
cargo run -p lynx-dioxus-calculator

# Dynamic Wasm calculator via WAMR (local path or http(s):// URL)
cargo build -p lynx-dioxus-calculator --target wasm32-unknown-unknown --release
cargo run -p lynx-explorer -- target/wasm32-unknown-unknown/release/lynx_dioxus_calculator.wasm

# Lynx Explorer — Wasm URL launcher + Settings + Theme + interactive showcase gallery
cargo run -p lynx-explorer
# Optional first arg jumps straight to a page (showcases, settings, view, layout,
# text, scroll, css, animation, image) or directly launches a .wasm path / http(s):// URL.
# The same Explorer UI also builds as a wasm32 guest .wasm:
cargo build -p lynx-explorer --lib --target wasm32-unknown-unknown --release

# Linux: compare 60 and 144 FPS on the same high-refresh display, or specify one rate per window.
cargo run -p frame-rate
cargo run -p frame-rate -- 60 120
```

Build the Android demo APK (`arm64-v8a`, requires JDK 11, Android SDK 33, NDK r23+, and Rust target `aarch64-linux-android`):

```bash
(cd examples/android && ./gradlew :app:assembleDebug)
```

### Package a macOS `.app` bundle

On macOS, package any workspace binary that uses `lynx-host` into a self-contained `.app` with `libLynx.dylib` in `Contents/Frameworks` and `icudtl.dat` in `Contents/Resources`:

```bash
cargo package-macos --package lynx-dioxus-calculator --app-name "Lynx Calculator"
# -> target/macos-package/Lynx Calculator.app

cargo package-macos --package lynx-dialect-demo --app-name "Lynx Dialect Demo" --run
```

`cargo package-macos` is a Cargo alias for `cargo xtask package-macos` (configured in `.cargo/config.toml`). The bundle is ad-hoc signed by default and can be copied outside the repository (the runtime loader prefers `Contents/Frameworks` and `Contents/Resources`). Use `--output-dir`, `--dylib` / `--icu`, `--sign-identity`, `--skip-build`, or `--skip-sign` as needed; pass extra cargo flags after `--` (for example `-- --locked`). Run `cargo package-macos --help` for all options.

## How It Works (In Brief)

Rather than embedding a JS engine or serializing a virtual DOM over a bridge, `lynx-rust` connects Rust directly to LynxEngine's Fiber element tree through a minimal 20-primitive C ABI:

- **Direct mutations**: Dioxus `WriteMutations` calls LynxEngine element primitives (`create_element`, `set_style`, `add_event_listener`, `flush`, …) directly using LynxEngine's native `SignId` — no shadow DOM and no intermediate command batch.
- **Unified hosting**: Both static `DioxusApp` and dynamic `WasmApp` (running inside WAMR Fast-Interp) implement the same `Mountable` trait, so `lynx-host` mounts and hot-replaces them identically across platforms.

For the full layer diagram, crate boundaries, C ABI spec, and LynxEngine patch workflow, see:

- **[Architecture & Design](docs/architecture.md)**
- **[Native Renderer C ABI Spec](docs/native-renderer-api.md)**
- **[Known Limitations & Integration Gaps](docs/limitations.md)**
- **[LynxEngine SDK Size Optimization Plan](docs/lynx-sdk-size-optimization.md)**
- **[Wayland Testing on Linux](docs/wayland-testing.md)** — run GUI checks in a separate background session without taking keyboard focus

## License

Apache-2.0. See [LICENSE](LICENSE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
on.md)**

## License

Apache-2.0. See [LICENSE](LICENSE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
