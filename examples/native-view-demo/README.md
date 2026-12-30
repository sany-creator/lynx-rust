# `lynx-native-view-demo`

Desktop Clay custom native view demo powered by `lynx-host`'s `LynxViewBuilder` hook and `lynx-native-view`.

Registers a custom `<x-gradient-pad>` element on the native host side and exercises:
- attribute updates (`color`)
- surface rendering (writes live BGRA pixels into the acquired `IOSurfaceRef` on macOS)
- pointer input forwarding + custom DOM event dispatch (`press`) back to the page
- UI method invocation (`ping`) with structured reply payloads
- identical behavior across static Rust pages and dynamic `wasm32` guests (`lynx-wasm`)

## Run

Static native page (macOS / Linux / Windows):

```bash
cargo run -p lynx-native-view-demo
```

Dynamic Wasm guest using the exact same host-registered `<x-gradient-pad>`:

```bash
cargo build -p lynx-native-view-demo --lib --target wasm32-unknown-unknown --release
cargo run -p lynx-native-view-demo -- target/wasm32-unknown-unknown/release/lynx_native_view_demo.wasm
```

## End-to-End Tests

Cross-platform headless E2E (macOS / Linux / Windows, both static and Wasm pages against the statically linked LynxEngine archive):

```bash
cargo test -p lynx-native-view-demo --test live_native_view -- --nocapture
```

Opt-in macOS AppKit + Metal `IOSurface` readback E2E:

```bash
cargo build -p lynx-native-view-demo --lib --target wasm32-unknown-unknown --release
LYNX_RUN_MACOS_E2E=1 cargo test -p lynx-native-view-demo --test e2e_macos_host -- --nocapture
```
