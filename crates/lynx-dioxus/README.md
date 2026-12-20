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
| `onclick`, `oncontextmenu` | `tap`, `longpress` | `e.stop_propagation()` syncs to Lynx native bubbling |
| `onpointerdown`, `onpointermove`, `onpointerup` | `touchstart`, `touchmove`, `touchend` | Touch events; used by Android and windowless Linux/Windows hosts |
| `onmousedown`, `onmousemove`, `onmouseup` | `mousedown`, `mousemove`, `mouseup` | Native mouse events on macOS; windowless hosts emit touch events instead |
| `onmounted` | Synthetic post-commit event | `e.get_client_rect().await` queries Lynx `ElementQuery::position_info` |

The mouse and pointer families are platform-specific. Register both when a
handler must run on both macOS and windowless hosts.

Keyboard, wheel, focus, animation, transition, selection, drag, and clipboard events are not mapped yet; their payloads are currently empty. See [Known Limitations](../../docs/limitations.md).

## Accessibility

LynxEngine accepts native accessibility attributes such as
`accessibility-label`, `accessibility-traits`, and `accessibility-role-description`
on Android and iOS. Write them with their native names:

```rust
rsx! {
    div { "accessibility-label": "Submit", "accessibility-traits": "button",
        "Submit"
    }
}
```

Standard ARIA/`role` props are not translated, and desktop hosts do not expose
the semantics tree yet. See [Known Limitations](../../docs/limitations.md).

## Styling & CSS Stylesheets

All CSS selector matching, cascade, shorthand parsing, and inheritance are handled natively by **LynxEngine** (zero CSS engine logic in Rust):

- **Compiled CSS (`application/vnd.lynx.css-fragment+v1`)**: Compile `.css` files at build time with [`lynx-css-build`](../lynx-css-build) + `lynx-cssc` (see [`LYNX_CSSC.md`](../../LYNX_CSSC.md)) and install via `MountOptions::with_compiled_css(...)`.
- **Inline styles**: Both Dioxus style attribute sugar (`background_color: "#2563EB"`, `padding_left: "12px"`) and `style: "..."` map directly to `ctx.set_style` / `ctx.reset_style`.
- **Plain `text/css`**: Forwarded directly via `ctx.add_style_sheet("text/css", ...)` on hosts advertising `Capabilities::TEXT_CSS`.

## Usage Modes

### 1. Mount onto Any Host (Desktop / Android / Custom Host)

```rust
let renderer = lynx_dioxus::mount(&api, host_id, App)?;
// Or with stylesheets:
let renderer = lynx_dioxus::mount_with_options(&api, host_id, App, options)?;
```

With [`lynx-host`](../lynx-host):

```rust
use lynx_dioxus::{DioxusApp, WindowConfig};

fn main() {
    lynx_host::run_window(
        WindowConfig::default().with_title("Dioxus × Lynx"),
        DioxusApp::new(App).with_compiled_css(include_bytes!(concat!(
            env!("OUT_DIR"),
            "/app.lynx.css"
        ))),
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
