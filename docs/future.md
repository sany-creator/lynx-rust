# Future directions

## Dioxus with native Lynx elements

**Status: proposed experiment.** Keep the Dioxus programming model (`rsx!`,
components, props, hooks and signals) and explore two ways to describe a page:

| Option | What authors write | How updates reach LynxEngine |
| --- | --- | --- |
| `lynx-dom` bridge (current) | HTML-style elements and events such as `div`, `span` and `onclick` | The adapter maps tags and events, applies default styles and inserts wrappers where needed. |
| Direct Lynx (proposed) | Lynx elements such as `view`, `text`, `image` and `scroll-view`, with Lynx attributes and events such as `tap` | The adapter sends Dioxus mutations to `lynx-renderer` without the HTML compatibility rules in `lynx-dom`. |

For example, the bridge can turn a `div` with vertical overflow into a
`scroll-view` and wrap bare text in a `text` node. In direct mode the author
would declare both elements explicitly. Explore how far the DSL can enforce
supported attributes and parent-child relationships at compile time.

The performance hypothesis is that explicit structure reduces translation
work and implicit node creation. Both options still use Dioxus reconciliation.
Compare equivalent scrolling lists on native and Wasm targets, measuring
initial mount time, update time, node count and allocations. Use those results
and the extra authoring effort to decide whether to offer both options.

## Choosing additional UI frameworks

**Status: open.** Dioxus is the working baseline. What would a second
framework let application authors do more easily or efficiently? Evaluate
that separately from the [choice of elements](#dioxus-with-native-lynx-elements).
For example, a counter can use a Lynx `text` element with either Dioxus
reconciliation or a signal bound directly to the text node.

| Candidate | Reason to consider it | What to verify |
| --- | --- | --- |
| Dioxus (current) | Reuse `rsx!`, hooks, static templates and the existing `WriteMutations` adapter. | How much time do component execution and reconciliation take relative to layout and painting? |
| Leptos / Tachys | Explore fine-grained updates while retaining `view!` and existing components. | Can the views, events and mounting logic work without a browser DOM or a maintained fork? |
| Sycamore | Explore fine-grained updates with a Rust-style `view!` syntax. | Which parts of the view and event APIs can target LynxEngine unchanged? |
| Yew | Support teams bringing existing Yew components and message-based state management. | How much application code survives the move from browser APIs, and does that justify maintaining another virtual DOM adapter? |
| `reactive_graph` with Lynx bindings | Measure the cost of binding a signal directly to a node without adapting a full framework. | Who owns subscriptions, disposes them on unmount and handles conditional branches and keyed lists? |

Start with a small experiment using the same element tree, styles and
renderer on both sides. Update one text node in a large static page, then
reorder a keyed list and repeatedly replace the page. The first case tests
binding overhead; the others expose reconciliation costs and stale event
handlers or subscriptions. Compare mount time, update latency, renderer
calls and allocations on native and Wasm targets. Measure layout and paint
separately so a faster binding is distinguishable from a faster frame.

Keep any adapter in a separate page runtime behind `Mountable`. Share
`lynx-dom` where HTML compatibility is useful and keep framework dependencies
out of `lynx-host` and `lynx-renderer`. Adopt an adapter only when measured
gains or concrete component reuse justify its ongoing maintenance and
upstream upgrade costs.

## SDK portability and runtime dependencies

**Status: audit baseline; minimum supported systems remain open.** The table
below records a historical audit of the pre-static dynamic desktop SDKs
([legacy GitHub SDK archives](https://github.com/sany-creator/lynx-rust/releases/tag/lynx-sdk-fb3beae2-429158e2)).
New desktop SDK releases are static-only (`lynx-sdk-static-*.tar.gz`); repeat
this audit against the final statically linked executables after publishing a
new SDK tag. An application can require a newer OS through its own Rust
executable, graphics drivers, plugins or other dependencies. The `lynx-cssc`
host tool runs at build time.

| Target | Runtime observations | Packaging and compatibility checks |
| --- | --- | --- |
| Linux x86-64 (legacy dynamic) | `liblynx.so` imports glibc symbols through `GLIBC_2.18` and requires `libepoxy.so.0` and `libfontconfig.so.1` even with software rendering. | Ship `icudtl.dat`. The Rust host links libxkbcommon. Check the final executable separately. Test software fallback and EGL; Wayland overlays also need `zwlr_layer_shell_v1`. |
| macOS arm64 (legacy dynamic) | `libLynx.dylib` targets macOS 11.0 and links system libraries and frameworks including WebKit, JavaScriptCore and Metal. | Verify the signed app resolves `@rpath/libLynx.dylib` and bundles ICU data. Check the deployment target of the executable too. |
| Windows x64 (legacy dynamic) | `lynx.dll` imports Windows system DLLs including DXGI, Direct3D 9 and OpenGL. No direct MSVC runtime DLL imports were found. | Test the packaged app on a clean Windows image without development tools. Check the executable's imports separately. |
| Android arm64-v8a | `liblynx.so` requires `liblynxbase.so`, `liblynxgfx.so` and `libquick.so` alongside system libraries. The first two come from companion AARs; `libquick.so` ships separately in `jniLibs/arm64-v8a/`. | Inspect the final APK for all native libraries, including the Rust bridge. The AAR manifests declare API 16 and the demo uses API 24. Verify APK alignment and runtime behavior on 16 KB page devices. |

The Linux CSS compiler imports `GLIBC_2.17` and `GLIBCXX_3.4.22`. The
Windows compiler imports `MSVCP140.dll`, `VCRUNTIME140.dll`,
`VCRUNTIME140_1.dll` and Universal CRT APIs. The macOS compiler targets
11.0 and uses system libraries. Check these on clean build hosts separately
from end-user application launches.

For each SDK release, compare `readelf -d -V` on ELF files (including the
libraries inside AARs), `llvm-objdump --macho --dylibs-used --private-headers`
on Mach-O files and `llvm-readobj --coff-imports` on PE files. Decide which
minimum OS versions to guarantee after testing packaged applications on
those systems. Track iOS separately when a native SDK is available.

## Wasm application boundary

**Status: open.** Should a guest remain an embeddable page, or can it also
serve as an application that requests native windows and system services?
The [current architecture](architecture.md#open-question-wasm-pages-or-standalone-applications)
supports host-managed pages.

Use concrete examples to decide:

- **Initial presentation:** Should a calculator guest be able to suggest a
  size and title before mounting? How should an embedding host handle those
  preferences when replacing a page inside an existing window?
- **Runtime control:** Should a guest be able to request resizing, closing or
  opening another window? What happens when the host or platform declines?
- **Permissions and compatibility:** Which capabilities, if any, should a
  downloaded guest receive? How would guests discover them and continue to
  run on older hosts or platforms without desktop windows?

These questions do not reserve ABI names or commit the project to a new API.

### Proposed unification: `wasm32` as a `lynx-host` backend

**Status: proposed plan.** Keep the native platform layer and the Wasm guest
environment consistent by treating `wasm32` as a fifth `lynx-host` backend
alongside macOS, Linux, Windows and Android. Applications can then share a
single `fn main()` entry point (`lynx_host::run_window`, `HostApp`,
`WindowConfig`, `WindowHandle`, `HostCapabilities` and `#![forbid(unsafe_code)]`)
across native and Wasm targets without `cdylib` splits, `#[cfg(target_arch = "wasm32")]`
guards or per-DSL `export!` macros.

- **Cross-platform `Mountable` and static Wasm exports (`lynx-renderer`):**
  Unify `Mountable` around `mount_handler(self, ctx, dispatcher)` on both native
  and `wasm32`. Move the 8 `lynx_wasm_*` ABI exports directly into
  `lynx-renderer`'s `wasm32` guest module backed by a guest registration slot so
  ordinary `[[bin]]` crates export them automatically when linking
  `lynx-renderer`.
- **`wasm32` host backend (`lynx-host`):** Add a `#[cfg(target_arch = "wasm32")]`
  backend with zero OS windowing dependencies and skip native SDK fetching in
  `build.rs`. Change `run_window` and DSL `launch` helpers from `-> !` to
  `-> ()` so `fn main()` registers the root `Mountable` (and `WindowConfig`) and
  returns cleanly to the host. Expose granted features via `HostCapabilities`
  (starting with single-window mount and in-place `WindowHandle::replace`,
  returning `Status::Unsupported` for ungranted capabilities such as
  `MULTI_WINDOW`, `OVERLAY`, `SNAPSHOT` or `HEADLESS`).
- **Host startup sequence (`lynx-wasm`):** After instantiating a guest and
  checking `lynx_wasm_abi_version()`, invoke the standard compiler-exported
  `main(0, 0)` (when present) before `lynx_wasm_mount(root_sign)`. Treating
  `main` as optional preserves compatibility with existing v1 macro-exported
  `.wasm` guests during migration.
- **Zero-macro DSL runtimes (`lynx-dioxus`, `lynx-leptos`, future DSLs):**
  Remove `#[cfg(not(target_arch = "wasm32"))]` from `DioxusApp`, `LeptosApp`
  and `launch*`, and retire per-DSL `export!` macros once migrated. Any new DSL
  implementing `Mountable` automatically runs on macOS, Linux, Windows, Android
  and Wasm.

Open items before implementation:

- **Release/LTO export regression tests:** Add CI coverage verifying that
  `[[bin]]` Wasm builds under `--release` and `lto = "fat"` reliably export both
  `main` and all `lynx_wasm_*` symbols from `lynx-renderer`.
- **Advisory `WindowConfig` delivery:** Decide whether Phase 1 keeps
  `WindowConfig` guest-local or adds a capability-gated Wasm export/import so
  standalone Wasm hosts can apply title and initial size hints while embedded
  hosts ignore them.
- **Breaking-change review:** Changing `run_window` / `launch` from `!` to `()`
  and reshaping `Mountable` require a
  [public API review](architecture.md#public-api-review) and a documented
  migration note.

## Host window focus / activation API

**Status: proposed TODO.** Add a best-effort `focus` / `activate` method on
`WindowHandle` and `HostBackend` (e.g., to raise an existing window from a
single-instance lock handler). Callers should treat `Ok(())` as "activation
request sent", not a guarantee that focus changed, since modern desktops apply
focus-stealing prevention.

Model an optional activation token explicitly in the request (for example,
`FocusRequest { activation_token: Option<String> }`) so Wayland can consume an
`XDG_ACTIVATION_TOKEN` forwarded from the launcher while other platforms ignore
it:

| Platform | Planned mechanism | Key constraint |
| --- | --- | --- |
| macOS (`objc2-app-kit`) | `deminiaturize` if minimized, `NSApplication::activate` (`activateIgnoringOtherApps` on older releases), then `makeKeyAndOrderFront` | System may still restrict activation without foreground privileges. |
| Windows (`winit`) | `set_minimized(false)` if minimized, then `Window::focus_window()` (`SetForegroundWindow`) | Foreground lock blocks background callers unless permission is granted (`AllowSetForegroundWindow`); falls back to taskbar attention. |
| Linux X11 (`winit`) | `Window::focus_window()` (`_NET_ACTIVE_WINDOW`) | Strict WMs may downgrade the request to an urgency hint. |
| Linux Wayland (`wayland-client`) | Consume `XDG_ACTIVATION_TOKEN` via `xdg_activation_v1::activate(token, wl_surface)` | Unauthenticated `focus_window()` calls are generally ignored by compositors; without a token, fall back to `request_user_attention`. |

Do not put compositor-specific IPC (such as `niri` commands) in `lynx-host`;
keep any compositor-specific fallback in the embedding app.

## Desktop custom native views (Clay)

**Status: proposed design.** Enable desktop applications to register custom
host-rendered components (for example, an embedded terminal or custom GPU
surface) without expanding `lynx-renderer` or forcing a single native-component
abstraction across desktop and mobile.

### Platform scope

Custom component registration differs by rendering backend:

| Platform | Rendering backend | Engine registration mechanism |
| --- | --- | --- |
| Linux | Clay | `lynx_view_builder_register_native_view` (`NativeViewServiceEmbedder::SetViewFactories`) |
| Windows | Clay | `lynx_view_builder_register_native_view` (`NativeViewServiceEmbedder::SetViewFactories`) |
| macOS | Clay | `lynx_view_builder_register_native_view` (`NativeViewServiceEmbedder::SetViewFactories`) |
| Android | Android Native | `addBehavior` (platform `View` hierarchy) |
| iOS | UIKit | Platform native component registration |

Because Clay components provide a composited drawing surface and handle
forwarded input events—whereas mobile components integrate with Android `View`
or UIKit hierarchies—this registration API should be explicitly desktop-only
(gated with `cfg` on Clay targets). Pages can still share a cross-platform
protocol of custom tag names, attributes, events and UI methods while leaving
implementations to each backend.

Host-registered components are implemented on the native host side, while pages
that render the custom tag can be either static Rust pages or dynamically loaded
Wasm pages (the latter should be verified end-to-end for attributes, events and
UI methods).

### Proposed layering: `LynxViewBuilder` hook + extension crate

Component registration occurs when constructing a `LynxView`, before any page is
mounted. It belongs to `lynx-host` rather than `lynx-renderer`'s extension
mechanism.

To avoid growing `lynx-host`'s public API every time a new engine builder
capability is needed (native views, native modules, extension modules), prefer a
small, lifetime-bounded builder hook on `WindowConfig` paired with extension
traits in optional crates (similar to `raw-window-handle`):

- **`lynx-host` (minimal desktop hook):**
  - Provide a `WindowConfig::configure_lynx_view` callback invoked after the
    host applies its base window/renderer/VSync configuration and immediately
    before `lynx_view_create`.
  - Pass a borrowed `LynxViewBuilder<'a>` handle that exposes bounded raw access
    (`as_raw`) and symbol lookup against the linked LynxEngine C API.
  - Provide a resource-retention mechanism (such as
    `retain_until_view_destroyed`) so registered factories and FFI state outlive
    the builder, stay alive for the full lifetime of the `LynxView`, and are
    cleaned up on view destruction or creation failure.
- **Optional `lynx-native-view` crate (safe abstraction):**
  - Implement a `NativeViewBuilderExt` extension trait on `LynxViewBuilder<'_>`
    wrapping `lynx_view_builder_register_native_view`.
  - Define a `NativeView` trait (lifecycle, layout, property updates, pointer
    events, UI method dispatch) plus a view context for surface submission,
    redraw requests, focus and custom events, using Rust `Drop` for teardown.
- **Core and page runtime crates (`lynx-renderer`, `lynx-dioxus`, `lynx-leptos`,
  `lynx-wasm`):**
  - No rendering ABI changes or core API additions required.

### Open questions before upstreaming

- **Safety invariants:** Specify thread affinity for builder callbacks and
  retained resources, and ensure statically linked LynxEngine initialization
  outlives all retained component state.
- **Surface interop:** Define how `lynx-native-view` exposes platform graphics
  surfaces (EGL, Metal, software buffers) cleanly across Linux, macOS and
  Windows.
- **Wasm verification:** Confirm that dynamic Wasm guests can mount a
  host-registered custom tag, receive events and invoke UI methods without ABI
  changes.
- **Public API review:** Any new `WindowConfig` hook or `LynxViewBuilder` type
  must go through the [public API review](architecture.md#public-api-review)
  before landing.

## Per-window software / hardware rendering selection

**Status: proposed TODO.** Add a backend-agnostic rendering preference on
`WindowConfig` (e.g., `Auto`, `Software`, `Hardware`) so callers can select
CPU software rendering or GPU rendering per window instead of relying on
platform-specific environment variables (`LYNX_LINUX_RENDERER`).

- **Planned scope:** Wire the option into Linux's existing EGL / software
  selection, add a `lynx_windowless_renderer` software window path on macOS,
  and define fallback vs `Unsupported` semantics for Windows (software-only)
  and Android (native `LynxView`). Requires a
  [public API review](architecture.md#public-api-review).
- **Potential conflicts with SPA multi-window rendering:**
  - **Single LynxEngine tree with mixed backends:** A single LynxEngine / Clay
    tree currently binds `enable_software_rendering`, `Rasterizer` and
    `RasterCache` at the `Shell`/`Engine` level; supporting mixed CPU and GPU
    windows under one tree requires per-window `Rasterizer`/`RasterCache`
    isolation and backend-agnostic `ImageResource` handling (avoiding
    GPU-only `SkImage` textures bound to a single `GrDirectContext`).
  - **Process-wide GPU initialization:** Mixing CPU and GPU windows in the same
    process still triggers platform GPU driver initialization (and transient
    driver memory overhead on macOS Metal) as soon as any GPU window opens.
  - **Multi-`LynxView` portal alternative:** Using one `LynxView` per window
    avoids engine-side backend decoupling, but requires page runtimes to route
    portal subtrees, stylesheets and window lifecycle across multiple
    `DomBridge`/`Host` instances.
