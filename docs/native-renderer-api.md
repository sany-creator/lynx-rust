# Lynx Native Renderer API Specification

This document defines the clean-slate C ABI (`include/lynx_renderer.h`) and dual-layer Rust library (`lynx-native-renderer-sys` + `lynx-native-renderer`) for driving Lynx's Fiber element engine directly from native code without a JavaScript/template runtime.

---

## 1. Design Principles

1. **C++ Single Source of Truth (SSOT)**:
   The Lynx C++ `ElementManager` owns the live element tree, styles, stylesheets, and listeners. Elements are identified directly by Lynx Core's native `sign` (`Element::impl_id()`, `int32_t`, `LYNX_INVALID_SIGN = -1`), eliminating any duplicate handle table or ID translation layer between write APIs and `LynxElementQuery`. Rust wraps `LynxSign` in a zero-cost `SignId` newtype and never maintains a shadow DOM or intermediate command batch.
2. **Restraint & Orthogonality (20 Core Primitives)**:
   The core function table contains only irreducible retained-mode rendering primitives plus a single thread-safe owner-thread task poster (`post`). Timers, framework scheduling, VDOM diffing, and coalescing stay in the upper-layer DSL/runtime.
3. **Clear Invalid Sentinels**:
   - `LynxSign` (`int32_t`) uses `LYNX_INVALID_SIGN` (`-1`), matching `LynxElementQuery::kInvalidSign`; valid signs are `>= 0` and monotonically assigned per `ElementManager`.
   - Renderer-scoped handles (`LynxHost`, `LynxRenderer`, `LynxListener`, `LynxStyleSheet`) use `0` as invalid/absent.
   - Tree insertion uses distinct `append_child(parent, child)` and `insert_before(anchor, child)` primitives with all element signs required and valid.
4. **Uniform Borrowed Spans**:
   `LynxStr` and `LynxBytes` are borrowed strictly for the duration of one call. For every span across the entire ABI:
   - `len == 0` is always a valid empty span (`data` may be `NULL`).
   - `len > 0 && data == NULL` is always `LYNX_STATUS_INVALID_ARGUMENT`.
   - Every `LynxStr` must be valid UTF-8.
5. **Typed Zero-Copy Values**:
   `LynxValue` carries flat scalars (`Null`, `Bool`, `I64`, `F64`, `Str`, `Bytes`) with zero serialization overhead and `Json` (UTF-8 JSON text) for structured objects/arrays. Passing `NULL` or `LYNX_VALUE_NULL` uniformly removes an attribute or resets an inline style property.
6. **Forward Extensibility**:
   - Single exported entry point `lynx_renderer_get_api(void)` returning `const LynxRendererApi*` (internal `abi_version` + `struct_size` guardrail validated transparently by bindings).
   - Within a major ABI version, backward-compatible additions append to the tail of `LynxRendererApi` (validated via `abi_version` and `struct_size`), plus `capabilities` bitflags.
   - Read-only queries (`"lynx.element_query"` v1) and future domain-specific capabilities (`<list>` virtualization, VSync, DevTool, accessibility) plug in via named, versioned `get_extension(renderer, name, min_version)`.

---

## 2. Threading, Ownership, and Lifetime Contracts

### 2.1 Threading Model (Cross-Thread Host, TASM-Thread State)
- **Thread-safe control functions (callable from ANY thread)**: `create_renderer`, `destroy_renderer`, `post`.
  - Compatible with all four Lynx thread strategies (`ALL_ON_UI`, `PART_ON_LAYOUT`, `MOST_ON_TASM`, `MULTI_THREADS`).
- **TASM-thread-only rendering functions**: all other 17 primitives and renderer extensions MUST be called only on the host's TASM thread (inside `on_mount`, `on_event`, or `post` callbacks). Calling off the TASM thread returns `LYNX_STATUS_WRONG_THREAD`.
- **Guest state (`H`) thread affinity**: `on_mount`, `on_event`, live `post` callbacks, and `on_unmount` all execute exclusively on the host's TASM thread. Even when `Renderer<H>` is held and dropped on a UI thread, `H` (which may be `!Send + !Sync`) is created, mutated, and dropped strictly on the TASM thread.

### 2.2 Reentrancy & Panic Containment
- **No Synchronous Reentrancy**: The host MUST NOT synchronously invoke `on_event` or a `post` task from inside any rendering API call (`flush`, `invoke`, `set_attribute`, `destroy_node`, etc.).
- **Defense in Depth**: The safe Rust wrapper (`lynx-native-renderer`) maintains an internal reentrancy guard (`AtomicBool`) and wraps all `extern "C"` callbacks in `catch_unwind`. Reentrant entry returns `LYNX_STATUS_REENTRANT`; a Rust panic poisons the renderer and returns `LYNX_STATUS_PANIC`.

### 2.3 Element Sign Identity & Ownership
- Every `Element` in Lynx's `ElementManager` receives a monotonically increasing `int32_t` sign (`Element::impl_id()`), automatically registered in `ElementManager::node_manager()` on construction and erased on destruction. Because signs are never reused within an `ElementManager`, stale signs naturally resolve to `nullptr` (`LYNX_STATUS_INVALID_HANDLE`).
- Because `NodeManager` stores non-owning raw `Element*`, the native renderer retains `fml::RefPtr<Element>` for renderer-created elements so detached elements (`create_element` before `append_child`, or after `remove_node`) remain alive until `destroy_node` or `destroy_renderer`.
- `LynxHost`, `LynxRenderer`, `LynxListener`, and `LynxStyleSheet` remain opaque, non-zero generational handles.
- `create_renderer` allocates `LynxRenderer` synchronously and dispatches `on_mount` onto the TASM thread in FIFO order before any subsequent `post()`. If `destroy_renderer` runs before `on_mount`, `on_mount` is called once with `LYNX_STATUS_INVALID_RENDERER` to free `init_userdata`.
- `destroy_node(renderer, sign)` detaches `sign` if attached and recursively destroys its subtree and all listeners attached to elements in that subtree; all destroyed signs and listener handles immediately become invalid. Destroying `root` returns `LYNX_STATUS_INVALID_OPERATION`.
- `destroy_renderer(renderer)` is thread-safe, marks the renderer inactive, cancels pending tasks, and runs `on_unmount(app_state)` + native teardown on the TASM thread. Repeated or stale `destroy_renderer` returns `LYNX_STATUS_INVALID_RENDERER`.

### 2.4 Exactly-Once Ownership for `on_mount` and `post`
Both `create_renderer` (`on_mount`) and `post` (`LynxTaskFn`) obey the same exactly-once ownership contract:
- If the call returns a non-`OK` status, the callback **will NOT be called**; the caller retains ownership of its userdata and frees it immediately.
- If the call returns `LYNX_STATUS_OK`, the host guarantees the callback is called **EXACTLY ONCE**:
  - **Live delivery** (on TASM thread): `status == LYNX_STATUS_OK`.
  - **Cancelled / torn down**: `status == LYNX_STATUS_INVALID_RENDERER` (`app_state == NULL`, `renderer == 0`). The callback MUST only free its boxed closure and MUST NOT touch renderer state.

---

## 3. Core C ABI Summary (`include/lynx_renderer.h`)

### 3.1 Status Codes (`LynxStatus`)

| Value | Constant | Meaning |
| --- | --- | --- |
| `0` | `LYNX_STATUS_OK` | Success |
| `1` | `LYNX_STATUS_INVALID_ARGUMENT` | Malformed span, invalid UTF-8, null required out-pointer, invalid enum/flags |
| `2` | `LYNX_STATUS_INVALID_RENDERER` | Stale, unknown, or released host/renderer handle |
| `3` | `LYNX_STATUS_INVALID_HANDLE` | Stale, invalid, or foreign sign/listener/stylesheet |
| `4` | `LYNX_STATUS_INVALID_OPERATION` | Tree cycle, destroying root, invalid parent/child constraint, host already acquired |
| `5` | `LYNX_STATUS_WRONG_THREAD` | Owner-thread API called from a different thread |
| `6` | `LYNX_STATUS_REENTRANT` | Disallowed synchronous callback re-entry |
| `7` | `LYNX_STATUS_UNSUPPORTED` | Unsupported capability, stylesheet format, or extension |
| `8` | `LYNX_STATUS_RESOURCE_EXHAUSTED` | Handle table full or allocation failure |
| `9` | `LYNX_STATUS_HOST_ERROR` | Underlying Lynx engine or platform failure |
| `10` | `LYNX_STATUS_PANIC` | C++ exception or Rust panic caught at the FFI boundary |
| `11` | `LYNX_STATUS_INTERNAL_ERROR` | Unexpected internal invariant failure |

### 3.2 Function Table (20 Primitives)

| Group | Functions |
| --- | --- |
| Lifecycle & Extensions (3) | `create_renderer`, `destroy_renderer`, `get_extension` |
| Tree & Topology SSOT (8) | `create_element`, `create_raw_text`, `set_raw_text`, `append_child`, `insert_before`, `remove_node`, `destroy_node`, `get_related_node` |
| Attributes & Inline Styles (2) | `set_attribute`, `set_style` |
| StyleSheets (2) | `add_style_sheet`, `remove_style_sheet` |
| Events (2) | `add_event_listener`, `remove_event_listener` |
| Native UI Methods (1) | `invoke` |
| Commit & Cross-Thread Dispatch (2) | `flush`, `post` *(thread-safe)* |

### 3.3 Events (`LynxEvent`)
Two pure element-layer event kinds:
1. **`LYNX_EVENT_DOM` (`LynxDomEvent`)**:
   - `target` (`LynxSign`, originating hit sign, `LYNX_INVALID_SIGN` if unknown), `current_target` (`LynxSign`), `listener` (`LynxListener`), `phase` (`CAPTURING=1 | AT_TARGET=2 | BUBBLING=3`), `timestamp_ms` (`int64_t`), `tag` (`uint64_t`), `name` (`LynxStr`), `content_type` (`LynxStr`), `payload` (`LynxBytes`), `out_actions` (`uint32_t*` supporting dynamic `STOP_PROPAGATION` and `STOP_IMMEDIATE_PROPAGATION`).
2. **`LYNX_EVENT_INVOKE_RESULT` (`LynxInvokeResultEvent`)**:
   - `tag` (`uint64_t`), `call_status` (`LynxStatus`), `content_type` (`LynxStr`), `payload` (`LynxBytes`).

Unknown event kinds MUST be ignored by guests and return `LYNX_STATUS_OK`.

### 3.4 Attributes & Inline Style Semantics
- `set_attribute(renderer, sign, name, value)`:
  - `value == NULL` or `value->tag == LYNX_VALUE_NULL` removes the attribute.
  - Special DOM-aligned attribute names handled natively by Lynx:
    - `"id"` -> element ID selector (`SetIdSelector`).
    - `"class"` -> whitespace-separated class list (`SetClasses`).
    - `"style"` -> raw inline CSS declaration block (`SetRawInlineStyles`, replaces all inline styles).
    - `"data-*"` -> element dataset (`SetDataSet`).
    - All other names -> typed component attributes (`SetAttribute`).
- `set_style(renderer, sign, property, value)`:
  - O(1) single CSS property update (e.g. `"width"`, `"opacity"`, `"background-color"`).
  - `value == NULL` or `value->tag == LYNX_VALUE_NULL` resets that single property without disturbing other inline styles.

### 3.5 StyleSheet Content Types
- `"application/vnd.lynx.css-fragment+v1"`: Raw binary CSS fragment compiled with the matching Lynx native CSS encoder profile (`LYNX_CAP_COMPILED_CSS`).
- `"text/css"`: Standard CSS text when supported by host (`LYNX_CAP_TEXT_CSS`).

### 3.6 Standard Extension: `"lynx.element_query"` v1 (`LynxElementQueryExtV1`)
Obtained via `api->get_extension(renderer, "lynx.element_query", 1)` and backed directly by upstream Lynx `LynxElementQuery` (`core/renderer/dom/lynx_element_query.h`) using the exact same `LynxSign` identifiers:

| Function | Mirrors `LynxElementQuery` | Delivery |
| --- | --- | --- |
| `is_alive(renderer, sign, out_alive)` | `IsAlive` | `uint8_t` (`0`/`1`) |
| `get_identity(renderer, sign, visitor, ud)` | `GetIdentity` | Sync borrowed `{ sign, tag, id }` |
| `get_children(renderer, sign, visitor, ud)` | `GetChildrenSigns` | Sync borrowed `const LynxSign*` slice |
| `find_by_id(renderer, root_sign, id, out_sign)` | `FindById` | `LynxSign` (`LYNX_INVALID_SIGN` if missing) |
| `get_position_info(renderer, sign, out_info)` | `GetPositionInfo` | 16-float POD `LynxElementPositionInfo` |
| `get_attribute(renderer, sign, name, visitor, ud)` | `GetAttribute` | Sync borrowed `LynxValue` (`NULL` if absent) |
| `get_attributes_json(renderer, sign, visitor, ud)` | `GetAttributes` | Sync borrowed UTF-8 JSON object |
| `get_dataset_json(renderer, sign, visitor, ud)` | `GetDataset` | Sync borrowed UTF-8 JSON object |
| `to_json(renderer, root_sign, visitor, ud)` | `ToJSONString` | Sync borrowed UTF-8 JSON subtree dump |

Using synchronous visitor callbacks avoids cross-ABI allocator ownership (`malloc`/`free`) and double-serialization overhead while keeping every span strictly single-call borrowed.

---

## 4. Dual-Layer Rust Library Design

### 4.1 `crates/lynx-native-renderer-sys`
Minimal, `no_std`-friendly `#[repr(C)]` FFI bindings mirroring `include/lynx_renderer.h` 1:1 (including `LynxSign`, `LYNX_INVALID_SIGN`, and `LynxElementQueryExtV1`).

### 4.2 `crates/lynx-native-renderer`
Framework-agnostic, zero-shadow-DOM, safe Rust API:

- **Identifiers & Handles**: `SignId` (`#[repr(transparent)]` newtype over non-negative `i32` `LynxSign`), `HostId(NonZeroU64)`, `ListenerId(NonZeroU32)`, `StyleSheetId(NonZeroU32)`.
- **Values**: `Value<'a>` (`Null`, `Bool`, `I64`, `F64`, `Str`, `Bytes`, `Json`) with `From` impls for Rust primitives, `&str`, `&[u8]`, and `Option<T>`, plus `OwnedValue` for read/query results.
- **Events**: `Event<'a>` (`Dom(DomEvent<'a>)`, `InvokeResult(InvokeResult<'a>)`, `Unknown(u32)` — `#[non_exhaustive]`). `DomEvent` provides `stop_propagation()` and `stop_immediate_propagation()`.
- **Handler**:
  ```rust
  pub trait Handler: 'static {
      fn on_event(&mut self, ctx: &mut Context, event: Event<'_>) -> Result<(), Error>;
  }
  ```
  Blanket-implemented for `F: FnMut(&mut Context, Event<'_>) -> Result<(), Error> + 'static`, so both closures and stateful framework runtimes work seamlessly.
- **Renderer (`Send + Sync`, exclusive owner)**:
  Created from any thread via `api.create_renderer(host, move |ctx, dispatcher| -> Result<H, Error> { ... })`. `init` is `Send + 'static`, while the constructed `H` may be `!Send + !Sync` (created, mutated, and dropped strictly on the TASM thread).
  - `post(&self, f: impl FnOnce(&mut Context, &mut H) -> Result<(), Error> + Send + 'static) -> Result<(), Error>`
  - `dispatcher(&self) -> Dispatcher<H>` (`Clone + Send + Sync` non-owning weak handle for background threads / inside `H`)
  - `destroy(self) -> Result<(), Error>` (and `Drop` calls `destroy_renderer` cleanly from any thread)
- **Context (`!Send`, `!Sync`, short-lived TASM-thread borrow)**:
  Only obtainable as `&mut Context` inside `init`, `Handler::on_event`, and `post` closures — compile-time enforcement that DOM APIs are never called off the TASM thread.
- **Read-Only Element Query (`ElementQuery`)**:
  Implements `Extension` (`"lynx.element_query"` v1) with safe, strongly typed methods (`is_alive`, `identity`, `children`, `find_by_id`, `position_info`, `attribute`, `with_attribute`, `attributes_json`, `dataset_json`, `to_json`) using `SignId` directly.
- **Dispatcher (`Clone + Send + Sync`)**:
  Non-owning weak counterpart of `Renderer<H>` exposing `post(move |ctx, handler| { ... })`. Safely hops from any background/Tokio thread onto the TASM thread, backed by the C ABI's exactly-once cancellation contract.
- **Testing (`mock` module)**:
  Pure-Rust in-memory `MockHost` implementing the exact `include/lynx_renderer.h` C ABI function table AND the `"lynx.element_query"` v1 extension (monotonic `SignId`s, topology SSOT, listeners, dynamic `stop_propagation`, `invoke`, thread checks, `post` queue + cancel-on-release, and `set_position_info` test hook).
