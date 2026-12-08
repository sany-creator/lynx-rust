# `lynx-desktop`

Pure-Rust desktop window launcher for [`lynx-native-renderer`](../lynx-native-renderer) hosts (currently macOS Clay via `objc2` / `objc2-app-kit`).

Allows any Rust binary crate to launch a native Clay-backed Lynx window directly from `fn main()` via `cargo run` — no Swift shell, `bridge.h`, `swiftc`, or `.app` packaging script required.

## Features

- **Zero-flash first screen**: Attaches a `lynx_view_client` with `on_frame_timing` and keeps the window transparent (`alphaValue = 0.0`) until Clay presents the first rasterized Metal frame (with a 250ms timeout fallback).
- **Dynamic `libLynx.dylib` & ICU discovery**: Loaded via `dlopen`/`dlsym` at runtime — no `build.rs` or hardcoded `-rpath` needed.
  - `libLynx.dylib` lookup order:
    1. `WindowConfig::lynx_dylib_path`
    2. `LYNX_DYLIB_PATH` environment variable
    3. `../Frameworks/libLynx.dylib` or `./libLynx.dylib` next to the executable
    4. Workspace `third_party/lynx/out/clay_macos/libLynx.dylib` (walking upward from executable/CWD)
  - `icudtl.dat` lookup order:
    1. `WindowConfig::icu_data_path`
    2. `LYNX_ICU_DATA_PATH` environment variable
    3. `../Resources/icudtl.dat` or workspace `third_party/lynx/third_party/icu/flutter/icudtl.dat`
- **Native macOS lifecycle**: `Cmd+Q` menu, live window resize synced to `lynx_view_update_screen_metrics_v2` + `lynx_view_set_frame`, and reentrancy-safe window teardown.

## Usage

```rust
use lynx_desktop::WindowConfig;

fn main() {
    lynx_desktop::run(
        WindowConfig::default()
            .with_title("My Lynx App")
            .with_size(480.0, 800.0),
        |api, host| {
            // Mount any `lynx_native_renderer::Handler` (e.g. Dioxus or raw Element API)
            lynx_dioxus::mount(api, host, App)
        },
    );
}
```
