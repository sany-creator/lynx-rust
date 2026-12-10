# `lynx-dioxus`

Dioxus 0.7 backend built directly on [`lynx-renderer`](../lynx-renderer).

- **`#![forbid(unsafe_code)]`**: Zero `unsafe`, zero shadow DOM, zero intermediate command buffer.
- **Standard Dioxus API**: Powered by upstream `dioxus-core`, `dioxus-html`, `dioxus-hooks`, and `dioxus-signals` (`#[component]`, `Props`, `rsx!`, `use_signal`, `use_signal_sync`, `use_memo`, `use_effect`, `use_future`, `use_resource`).

## HTML & Event Mapping

| Dioxus / HTML | Lynx Native | Notes |
| --- | --- | --- |
| `div`, `section`, `main`, `header`, `footer`, `button`, `ul`, `ol`, `li`, `a`, `form` | `view` | `div { overflow_y: "scroll" }` auto-upgrades to `<scroll-view scroll-y="true">` |
| `p`, `span`, `label`, `h1`–`h6`, `strong`, `b`, `em`, `i`, `code`, `pre`, `small` | `text` | Typographic UA defaults applied (`h1`–`h6` size/weight, `strong`/`em` weight/style; no forced margins) |
| Bare text inside non-`<text>` (e.g. `button { "+ 1" }`) | Auto-wrapped in `<text>` | Dynamic text updates stay O(1) `set_raw_text` |
| `img` | `image` | `src` forwarded directly |
| `input` | `input` | `oninput` delivers `FormEvent` (`e.value()` parsed from JSON `detail.value`) |
| `onclick`, `oncontextmenu`, `onmousedown` / `onpointerdown`, `onmousemove`, `onmouseup` | `tap`, `longpress`, `touchstart`, `touchmove`, `touchend` | `e.stop_propagation()` syncs to Lynx native bubbling |
| `onmounted` | Synthetic post-commit event | `e.get_client_rect().await` queries Lynx `ElementQuery::position_info` |

## Styling & CSS Stylesheets

All CSS selector matching, cascade, shorthand parsing, and inheritance are handled natively by **LynxEngine** (zero CSS engine logic in Rust):

- **Compiled CSS (`application/vnd.lynx.css-fragment+v1`)**: Compile `.css` files at build time with [`lynx-css-build`](../lynx-css-build) + `lynx-cssc` (see [`LYNX_CSSC.md`](../../LYNX_CSSC.md)) and install via `MountOptions::with_compiled_css(...)`.
- **Inline styles**: Both Dioxus style attribute sugar (`background_color: "#2563EB"`, `padding_left: "12px"`) and `style: "..."` map directly to `ctx.set_style` / `ctx.reset_style`.
- **Plain `text/css`**: Forwarded directly via `ctx.add_style_sheet("text/css", ...)` on hosts advertising `Capabilities::TEXT_CSS`.

## Usage Modes

### 1. Mount onto Any Host (Desktop / iOS / Android / Custom Host)

```rust
let renderer = lynx_dioxus::mount(&api, host_id, App)?;
// Or with stylesheets:
let renderer = lynx_dioxus::mount_with_options(&api, host_id, App, options)?;
```

With [`lynx-desktop`](../lynx-desktop):

```rust
use lynx_desktop::WindowConfig;
use lynx_dioxus::MountOptions;

fn main() {
    lynx_desktop::run(
        WindowConfig::default().with_title("Dioxus × Lynx"),
        |api, host| {
            lynx_dioxus::mount_with_options(
                api,
                host,
                App,
                MountOptions::default().with_compiled_css(include_bytes!(concat!(
                    env!("OUT_DIR"),
                    "/app.lynx.css"
                ))),
            )
        },
    );
}
```

### 2. Export Dynamic Artifact (`wasm32` / Native `cdylib`)

Export standard `lynx_wasm_*` guest entry points on `wasm32`, or C entry points (`lynx_dioxus_mount` / `lynx_dioxus_destroy`) on native targets without writing any `unsafe` in your app crate:

```rust
#![deny(unsafe_code)]

mod app;

lynx_dioxus::export!(app::App);
// Or with MountOptions:
// lynx_dioxus::export!(app::App, options = app::mount_options());
```

## Testing

```bash
cargo test -p lynx-dioxus
```

See [`examples/dioxus-native-demo`](../../examples/dioxus-native-demo) for a full interactive desktop app.
