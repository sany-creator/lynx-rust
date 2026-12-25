# `lynx-leptos`

Fine-grained [Leptos](https://leptos.dev/) (`reactive_graph`) renderer backend built directly on `lynx-renderer` and LynxEngine.

## Highlights

- **Fine-grained updates without a Virtual DOM**: powered by upstream `reactive_graph` (`signal`, `RwSignal`, `Memo`, `Effect`, `Owner`, `provide_context` / `use_context`). Mutating a signal updates only the bound LynxEngine text, class, style, attribute, or control-flow slot in place.
- **Leptos 0.8 builder syntax**: `use lynx_leptos::{ev, html::*, prelude::*};` with `.class(...)`, `.style(...)`, `.attr(...)`, `.on(ev::click, ...)`, `.child((...))`, `Option`, `Either`, `.into_any()`, `show` / `show_when`, and keyed `for_each` / `keyed`.
- **Single concrete `Element` type**: avoids `<R: Renderer>` view-tree generic explosion while keeping `Renderer<LeptosHandler>` `Send + Sync` and `#![forbid(unsafe_code)]`.
- **Compiled external CSS**: pairs with `lynx-css-build` and `LeptosApp::with_compiled_css(...)` so styles run on LynxEngine's native CSS cascade.

## Quick start

```rust
use lynx_leptos::{ev, html::*, prelude::*};

fn counter() -> impl IntoView {
    let (count, set_count) = signal(0_i64);
    let double = Memo::new(move |_| count.get() * 2);

    div()
        .style(("display", "flex"))
        .style(("flex-direction", "column"))
        .style(("padding", "24px"))
        .child((
            p().child(("Count: ", count, " (2x = ", double, ")")),
            div().style(("flex-direction", "row")).child((
                button()
                    .on(ev::click, move |_| set_count.update(|n| *n -= 1))
                    .child("-1"),
                button()
                    .on(ev::click, move |_| set_count.update(|n| *n += 1))
                    .child("+1"),
            )),
        ))
}

fn main() {
    lynx_leptos::launch(counter);
}
```
