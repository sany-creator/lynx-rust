# `lynx-dioxus`

Dioxus 0.7 backend built directly on [`lynx-native-renderer`](../lynx-native-renderer) (Model 2).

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

Style precedence (highest to lowest):
1. Dioxus style attribute sugar (`namespace = "style"`, e.g. `background_color: "#2563EB"`, `padding_left: "12px"`)
2. Inline `style: "..."` attribute string
3. Stylesheet rules (`MountOptions::with_css(...)` or `MountOptions::with_compiled_css(...)`)
4. Typographic UA defaults (`h1`–`h6`, `strong`, `em`, `small`)

When a dynamic class or inline style removes a property, `lynx-dioxus` automatically reconciles it back to the next lower layer or calls `ctx.reset_style`.

- **Compiled CSS (`application/vnd.lynx.css-fragment+v1`)**: Passed directly to Lynx C++ via `add_style_sheet` (see [`LYNX_CSSC.md`](../../LYNX_CSSC.md)).
- **Plain CSS (`text/css`)**: Passed natively when the host advertises `Capabilities::TEXT_CSS`, or evaluated automatically by `lynx-dioxus`'s built-in selector matcher (`tag`, `.class`, `#id`, compound selectors like `.card.positive`) with standard CSS specificity.

## Usage Modes

### 1. Pure-Rust Desktop (`feature = "desktop"`)

```rust
#![forbid(unsafe_code)]

use lynx_dioxus::prelude::*;

fn main() {
    launch_with_config(
        App,
        WindowConfig::default().with_title("Dioxus × Lynx"),
        MountOptions::default().with_css(include_str!("app.css")),
    );
}
```

### 2. Embedded Native Shell (iOS / Android / Custom Host)

Export C entry points without writing any `unsafe` in your app crate:

```rust
#![deny(unsafe_code)]

mod app;

lynx_dioxus::launch!(app::App);
// Or custom symbol names for multiple apps in one library:
// lynx_dioxus::launch!(app::App, mount = my_mount, destroy = my_destroy);
```

### 3. Direct Embedding in Rust

```rust
let renderer = lynx_dioxus::mount_with_options(&api, host_id, App, options)?;
```

## Testing

```bash
cargo test -p lynx-dioxus
```

See [`examples/dioxus-native-demo`](../../examples/dioxus-native-demo) for a full interactive desktop app.
