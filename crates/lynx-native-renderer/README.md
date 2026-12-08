# `lynx-native-renderer`

Safe, framework-agnostic Rust bindings for the Lynx Native Renderer C ABI ([`include/lynx_renderer.h`](../../include/lynx_renderer.h)).

Full ABI and threading contract specification: **[`docs/native-renderer-api.md`](../../docs/native-renderer-api.md)**.

## Architecture Highlights

- **C++ Single Source of Truth (SSOT)**: Elements are addressed directly by Lynx Core's native `sign` (`SignId`, wrapping `int32_t`). No shadow DOM tree or intermediate `CommandBatch`.
- **20 Core Primitives + Versioned Extensions**: Irreducible retained-mode tree, attribute, inline style, stylesheet, event, `invoke`, `flush`, and cross-thread `post` primitives, plus typed read-only layout/tree queries via `"lynx.element_query"` v1 (`ElementQuery`).
- **Model 2 Threading (Cross-Thread Host, TASM-Thread State)**:
  - `Renderer<H>` and `Dispatcher<H>` are **`Send + Sync`** — construct, post tasks, and destroy from any thread (UI, Tokio, background workers).
  - `H: Handler` may be **`!Send + !Sync`** (e.g., `Rc`, `RefCell`, Dioxus `VirtualDom`) — guaranteed to be constructed, accessed, and dropped strictly on the host's TASM thread.
  - `&mut Context` is a short-lived TASM-thread borrow, enforcing thread affinity at compile time.
- **Safety at the Boundary**: Reentrancy guard + `catch_unwind` panic containment + exactly-once delivery/cancellation for `on_mount` and `post`.

## Minimal Example

```rust
use lynx_native_renderer::{Context, Error, Event, Handler, HostId, ListenerFlags, Renderer, RendererApi, SignId};

struct Counter {
    count: i64,
    label: SignId,
}

impl Handler for Counter {
    fn on_event(&mut self, ctx: &mut Context, event: Event<'_>) -> Result<(), Error> {
        if let Event::Dom(dom) = event {
            if dom.tag == 1 {
                self.count += 1;
                ctx.set_raw_text(self.label, &format!("Count: {}", self.count))?;
                ctx.flush()?;
            }
        }
        Ok(())
    }
}

pub fn mount_counter(api: &RendererApi, host: HostId) -> Result<Renderer<Counter>, Error> {
    api.create_renderer(host, |ctx, _dispatcher| {
        let btn = ctx.create_element("view")?;
        let text = ctx.create_element("text")?;
        let label = ctx.create_raw_text("Count: 0")?;
        ctx.append_child(text, label)?;
        ctx.append_child(btn, text)?;
        ctx.append_child(ctx.root(), btn)?;
        ctx.add_event_listener(btn, "tap", ListenerFlags::BUBBLE, 1)?;
        ctx.flush()?;
        Ok(Counter { count: 0, label })
    })
}
```

## Testing Without Native Lynx (`mock`)

`lynx_native_renderer::mock::MockHost` implements the full `include/lynx_renderer.h` C ABI function table and `"lynx.element_query"` v1 in pure Rust memory, including deferred mount (`MockHost::with_deferred_mount()`), task queue draining, event bubbling, `stop_propagation`, and `set_position_info`.

```bash
cargo test -p lynx-native-renderer
```

See [`examples/native-demo`](../../examples/native-demo) for a complete zero-DSL application.
