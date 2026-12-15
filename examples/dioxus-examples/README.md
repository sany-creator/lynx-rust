# Dioxus examples migrated to `lynx-dioxus`

A collection of small examples ported from Dioxus `v0.7.10`
(`examples/02-building-ui`, `03-assets-styling`, `04-managing-state`, `08-apis`).
Each example is a normal Dioxus component in `src/pages/` plus a thin launcher in
`src/bin/`, so they compile together but run individually:

```bash
cargo run -p lynx-dioxus-examples --bin lists
cargo run -p lynx-dioxus-examples --bin nested_listeners
cargo run -p lynx-dioxus-examples --bin event_handler_prop
cargo run -p lynx-dioxus-examples --bin use_effect
cargo run -p lynx-dioxus-examples --bin custom_hook
cargo run -p lynx-dioxus-examples --bin lifting_state
cargo run -p lynx-dioxus-examples --bin read_signal
cargo run -p lynx-dioxus-examples --bin struct_signal
cargo run -p lynx-dioxus-examples --bin inline_styles
cargo run -p lynx-dioxus-examples --bin read_size
cargo run -p lynx-dioxus-examples --bin scroll_to_offset
```

## Source mapping

| Bin | Upstream example |
| --- | --- |
| `lists` | `examples/02-building-ui/lists.rs` |
| `nested_listeners` | `examples/02-building-ui/nested_listeners.rs` |
| `event_handler_prop` | `examples/02-building-ui/event_handler_prop.rs` |
| `use_effect` | `examples/04-managing-state/use_effect.rs` |
| `custom_hook` | `examples/04-managing-state/custom_hook.rs` |
| `lifting_state` | `examples/04-managing-state/lifting_state.rs` |
| `read_signal` | `examples/04-managing-state/read_signal.rs` |
| `struct_signal` | `examples/04-managing-state/struct_signal.rs` |
| `inline_styles` | `examples/03-assets-styling/inline_styles.rs` |
| `read_size` | `examples/08-apis/read_size.rs` |
| `scroll_to_offset` | `examples/08-apis/scroll_to_offset.rs` |

## Migration adaptations

- `use dioxus::prelude::*` -> `use lynx_dioxus::prelude::*`
- `dioxus::launch(app)` -> shared `lynx_dioxus_examples::run` helper
- Pages are wrapped in a minimal flex-column root style (`ROOT_STYLE`) because Lynx
  has no browser UA layout/default margins
- `asset!` / `Stylesheet` usage was removed from `read_size`; the behavior being
  demonstrated (`MountedData::get_client_rect`) is unchanged
- `scroll_to_offset` relies on `overflow_y: "auto"` being auto-upgraded to a native
  `<scroll-view>` by `lynx-dioxus`

Examples that depend on unsupported mapping/APIs for now (`forms`, `inputs`,
`checkbox_radio`, `todomvc`, `scroll_to_top`, async timer examples, router/fullstack
examples) are intentionally not included yet.
