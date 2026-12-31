# Known Limitations & Integration Gaps

This document records capabilities that are intentionally incomplete or not yet
verified. It is a snapshot of the current implementation, not a roadmap. Update
it whenever a listed behavior changes.

## Platform support

| Platform | Current support | Known gap |
| --- | --- | --- |
| macOS | AppKit window host + static LynxEngine Clay embedder; prebuilt static SDK for Apple Silicon and Intel (`x86_64`) | No dynamic SDK distribution for new versions; old dynamic releases remain legacy |
| Linux | `winit` host with `softbuffer` and optional EGL; prebuilt static SDK for `x86_64` and `aarch64` | No headless renderer; GUI checks require an isolated Wayland session |
| Windows | `winit` host driving the statically linked LynxEngine windowless renderer; prebuilt static SDK for `x86_64` | Software rendering only; no GPU/accelerated presentation path |
| Android | `LynxHostActivity` / `LynxView` bridge, `arm64-v8a` only | The Kotlin host runtime, lifecycle, and `<input>` behavior live in `examples/android`; no reusable AAR/library artifact and no CI device or emulator job |
| iOS | None | No host backend, SDK build, or application integration |

### Window presentation

`WindowPresentation::{Dialog, Sheet}` maps to native `NSWindow` sheets on macOS
and platform `Dialog` instances on Android. On Linux and Windows both
presentations are implemented as always-on-top frames, not native modal
windows.

### Headless rendering

`lynx_host::render_headless` and `WindowHandle::take_snapshot_png` are available
on macOS and Windows only. On Linux they return `Status::Unsupported`, so
screenshot-based regression tests cannot run on a Linux CI runner without a
display server. For Linux GUI checks, use a [background Wayland session](wayland-testing.md).

### Linux rendering

`LYNX_LINUX_RENDERER=software` skips EGL probing. Ordinary windows present
through `softbuffer` without alpha. Wayland overlays use `wl_shm` with
premultiplied ARGB buffers and support transparent corners. Check `OVERLAY`
for layer-shell support; `TRANSPARENT` describes ordinary window support.
The default prefers EGL and falls back to software if EGL setup fails.
`LYNX_LINUX_RENDERER=gl` also reports EGL initialization errors.

### Linux font fallback

The [Linux SDK source build](../scripts/build-lynx-sdk.sh) uses Fontconfig
for system and user font discovery. It requires `libfontconfig.so.1` at
runtime with the Fontconfig APIs used at build time (2.13+ for the direct
binding lookup). Glyph coverage depends on the fonts installed on the desktop.
The Linux host starts font discovery alongside window initialization using
the linked SDK's `lynx_windowless_preload_fonts`. The first view shares this
manager and waits for initialization if needed.

Prebuilt Linux static SDK archives use the same Fontconfig font manager and
scan `/usr/share/fonts/` on first use in each process. For Chinese text,
install Noto Sans CJK SC under that directory and set `font-family: Noto Sans CJK SC`.

## Interaction events

The Dioxus adapter maps a subset of HTML events onto Lynx native events:

- `onclick` → `tap`, `oncontextmenu` → `longpress`
- `onpointerdown` / `onpointermove` / `onpointerup` → `touchstart` /
  `touchmove` / `touchend` (Android and windowless Linux/Windows hosts)
- `onmousedown` / `onmousemove` / `onmouseup` pass through to the native
  `mousedown` / `mousemove` / `mouseup` events used by the macOS Clay host
- `onmounted` is synthesized after the first commit

There is no unified cross-host press event: a handler registered for
`onpointerdown` does not fire on macOS, and a handler registered for
`onmousedown` does not fire on windowless hosts.

Remaining gaps:

- Keyboard, wheel, focus, animation, transition, selection, drag, and clipboard
  event payloads are not populated; their `HtmlEventConverter` methods return
  empty data.
  Linux applications can separately observe `WindowConfig::on_input` on the
  event loop thread. This window-level callback delivers printable text,
  Ctrl+letter, Backspace, Up, Down, Enter, Escape, vertical scrolling, preedit and
  focus loss. A focused native `input` requests IME activation and reports
  the caret position. Layer-shell uses `text-input-v3` when available,
  without surrounding-text editing. Native fields receive committed text
  through the existing synthesized key path. Preedit remains available to
  `on_input` observers and is not inserted into the field. Delete, Left,
  Right, Home and End stay internal. Older SDKs lack single-line Home/End
  handling and the painted caret and placeholder corrections.
  Keyboard layout and repeat settings come from the Wayland seat. Linux
  builds link libxkbcommon.
- **Linux migration from 0.3 to 0.4 (breaking):** `WindowConfig::ime_cursor_area`
  remains available on 0.3. Its removal targets 0.4 only; do not backport
  this change to a 0.3 release. Remove the field from struct literals and
  assignments. Focus a native editor, for example
  `input { "focus": true, oninput: move |e| update(e.value()) }`.
  Native focus activates IME and the painted caret positions candidates.
  `on_input` still observes window events. Custom-drawn editors have no
  equivalent replacement for static IME activation in 0.4; stay on 0.3
  until migrated to a native editable.
- Pointer and touch payloads do not carry coordinates yet, and `MouseData`
  reports the primary button with empty modifier/held-button state.
- Event names outside the mapping table pass through unchanged and usually
  never fire, because LynxEngine does not define a matching native event.
- `<a href="...">` is mapped to a `view`; there is no navigation, deep-link, or
  external-browser integration.

## Accessibility

LynxEngine does have attribute-level accessibility support. The Rust layer
forwards these attributes verbatim through `set_attribute`, so they work when
the target platform implements them:

- `accessibility-label`, `accessibility-value`, `accessibility-status`
- `accessibility-element`, `accessibility-elements`, `accessibility-elements-hidden`
- `accessibility-traits`, `accessibility-role-description`, `accessibility-heading`
- `accessibility-actions`, `accessibility-exclusive-focus`, `a11y-id`
- `focusable`, `focus-index`

Current limitations:

- Only Android and iOS map these attributes to the platform accessibility tree.
  Clay records a semantics model, but the macOS, Linux, and Windows hosts do not
  expose it through NSAccessibility, AT-SPI, or UI Automation.
- There is no ARIA mapping (`aria-label`, `role`, `aria-hidden`, …). Standard
  Dioxus accessibility props pass through as inert attributes unless written
  with the Lynx names above.
- There is no programmatic focus API, focus traversal policy, or screen-reader
  verification in CI.

## Ecosystem integration

- **Navigation**: no router integration, history, or back-navigation contract.
  Android Back closes the activity; it cannot be intercepted by a page.
- **Assets**: no `asset!`/manganis pipeline, manifest-based asset packaging, or
  bundled-file resolution. Resources are fetched at runtime by the host's
  generic resource fetcher.
- **Developer tooling**: no Lynx DevTool protocol, element inspector, or error
  overlay. Hot reload is limited to replacing a whole Wasm page.
- **System integration**: no window menu/shortcut API, clipboard API, theme or
  appearance change notifications, application lifecycle (foreground/background)
  callbacks, permissions, notifications, or deep-link handling.
- **Custom native components**: desktop Clay backends support host-side leaf
  component registration through `WindowConfig::configure_lynx_view`
  (`LynxViewBuilder`) and the `lynx-native-view` extension crate (returning
  platform surface handles such as `IOSurfaceRef` on macOS, SHM images on Linux,
  and D3D shared `HANDLE`s on Windows). On Linux, surface-backed native views
  (`is_surface_enabled() == true`) require EGL rendering because upstream Clay's
  `EpoxyShmImageBacking::CreateSkiaRepresentation` expects a non-null GL
  `GrDirectContext`. Mobile (`Android` / `iOS`) custom component registration
  and container/transfer elements that host Lynx children are not yet exposed.

## Verification

- Engine-facing tests run against the in-memory `MockHost`. Loading a real
  `libLynx` and exercising the macOS/Android host paths is a manual step.
- There is no fuzzing, sanitizer, or leak-stress job yet.
- There are no performance benchmarks or frame-time budgets.
