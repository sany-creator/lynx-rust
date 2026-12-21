# Overlay Window & Declarative Scene Design Notes

The public API separates window presentation, screen placement, keyboard focus and transparency.

## 1. Core Principle: Semantic API, Platform-Specific Backends

Desktop backends share `WindowPresentation`. Only the `Overlay` variant carries an `OverlayConfig`.

- Public `lynx-host` APIs describe **what** the window behaves like, never OS protocol names (`zwlr_layer_shell_v1`, `NSPanel`, `WS_EX_NOACTIVATE`).
- Backends advertise what they genuinely guarantee via `HostCapabilities` instead of silently faking unsupported guarantees:
  - `HostCapabilities::TRANSPARENT` — per-pixel alpha transparency is preserved.
  - `HostCapabilities::OVERLAY` — native floating surface above ordinary windows. Desktop application switchers remain platform-specific.
  - `HostCapabilities::NON_ACTIVATING` — guaranteed not to steal keyboard focus when shown or updated.
- Wayland-only options such as `exclusive_zone` (for status bars/docks), `namespace`, and four-side stretch anchors stay **out** of the cross-platform `WindowConfig`. If desktop bars/docks are needed later, expose them via a dedicated Linux extension trait or companion crate (matching `gtk4-layer-shell`, `layer-shell-qt`, and `iced_layershell`).

## 2. Industry Comparison

| Framework | Core Cross-Platform Config | Screen Positioning | Wayland `wlr-layer-shell` |
| --- | --- | --- | --- |
| **Tauri v2** | `decorations`, `transparent`, `alwaysOnTop`, `focusable`, `skipTaskbar`, `setIgnoreCursorEvents` | Separate `tauri-plugin-positioner` (`Position` presets) | Not built into core; handled via native handles / community crates |
| **Electron** | `frame`, `transparent`, `alwaysOnTop`, `focusable`, `type: 'panel'` | Manual `(x, y)` | Not natively supported on Wayland (Xwayland or external wrapper) |
| **GTK4 / Qt 6** | Standard window flags | Window geometry / compositor | Companion libraries (`gtk4-layer-shell`, `layer-shell-qt`) |
| **iced** (Rust) | Standard `winit` window settings | Window settings | Companion crate (`iced_layershell` via `sctk`) |
| **GPUI / Zed** | `WindowKind` enum | Native per-kind options | Directly exposes `WindowKind::LayerShell(LayerShellOptions)` |

**Decision for `lynx-rust`:** Follow the **core-minimal + platform-extension** model (Tauri / GTK4 / Qt 6 / iced) rather than adding a Wayland-specific variant to the cross-platform core enum, since `lynx-rust` targets macOS, Linux, Windows, and Android equally.

## 3. Presentation and placement

```rust
let panel = WindowConfig::default()
    .with_presentation(WindowPresentation::Overlay(OverlayConfig {
        anchor: OverlayAnchor::new(ScreenAnchor::TopRight, 16.0, 16.0),
    }))
    .with_focusable(false);
```

`OverlayConfig` always contains an anchor. Its default is bottom center, 48 logical pixels
inward. `Window`, `Dialog` and `Sheet` are unit variants. Changing the presentation to one
of these discards the overlay configuration and leaves placement to the desktop or parent.

`HostApp::open` checks the presentation capability before queueing a request. Hosts that
lack `OVERLAY` return `Unsupported`. Applications can choose a normal window explicitly.
Native surface creation can still fail after queueing.

Offsets use logical pixels inward from the selected edges. Centered axes shift right or down.
Focus, alpha and decorations retain the values supplied by the caller.

| Platform | Placement | Overlay |
| --- | --- | --- |
| Linux | Wayland controls ordinary toplevel positions. | Requires `zwlr_layer_shell_v1` and either EGL or `wl_shm`. Use `Layer::Overlay` with anchor bits and margins. Reuse the placement on remap. |
| macOS | Resolve against `NSScreen.visibleFrame` and convert the top-left coordinates to AppKit points. | Floating `NSPanel` across spaces. Non-focusable panels use `NonactivatingPanel` and show without activating the app. |
| Windows | Resolve against the foreground monitor work area on show, using its DPI. | Topmost tool window excluded from the taskbar. |
| Android | Activity and dialog placement remains system-managed. | Unsupported. |

### Overlay visibility

`WindowHandle::set_visible(bool)` is the only call an application needs to
hide or show an existing overlay. Hiding preserves the mounted page and its
state. On show, the host backend must restore the current content even when
the page is static and the size and scale are unchanged. The call requests
the transition; returning `Ok(())` does not mean a frame is already on screen.

Each backend owns surface recreation, buffer submission and any required
redraw. Keep these details out of the public window API, page runtimes and
rendering primitives. To verify restoration, hide and show a static overlay
without resizing it or changing page state, then compare the visible pixels
before and after.

On Linux the host recreates the layer surface on remap and waits for its
initial configure event. The host prefers EGL unless the application sets
`LYNX_LINUX_RENDERER=software` or EGL initialization fails.

- **EGL:** The host rebinds the renderer, enables presentation and requests
  a frame through `lynx_windowless_renderer_request_redraw` when available
  (patch `0016`). Older SDKs can leave static overlays blank after remapping
  because Clay skips unchanged viewport metrics.
- **Software:** The host submits premultiplied ARGB8888 pixels through
  `wl_shm`. Each surface has up to two buffers. When both are busy, the
  next `wl_buffer.release` triggers a retry with the latest frame. On remap,
  the host updates the viewport and copies the cached frame into a new buffer
  if its physical dimensions match. Otherwise it waits for a matching frame.

### Windows configuration

- Regular windows keep their ordinary Z order and remain eligible to parent a sheet. Overlays are excluded from sheet parent selection.
- Per-pixel transparency requires a borderless window (`with_decorations(false)`). The native layered surface supplies the whole window. With decorations enabled, requesting transparency returns `Unsupported`. An explicit background color still takes precedence over the clear default.
- `with_focusable(false)` prevents activation on show and update. Visible content remains interactive. Fully transparent pixels use native layered-window hit testing.
- Showing an overlay selects the foreground monitor again. Resizing or changing DPI reflows it on its own monitor. Ordinary redraws never change which screen it occupies.
- Run `cargo test -p lynx-host --lib isolated_layered_window_lifecycle -- --ignored` on Windows with permission to create a separate desktop. It verifies repeated hide/show, frame size checks and bitmap reuse.

## 4. Why Not a Full-Screen Transparent "Desktop Root" Canvas?

Treating the whole screen as one giant transparent `LynxView` root makes multi-overlay CSS layout easy, **but** carries steep real-world costs:

1. **Input pass-through sync:** Every layout change must sync clickable rectangles (`wl_surface.set_input_region` / OS hit-testing) or the desktop becomes unclickable.
2. **Memory & compositing cost:** A 4K transparent canvas is ~33 MB/frame (~100 MB triple-buffered) even for a 420×104 voice pill.
3. **Multi-monitor & mixed DPI:** L-shaped displays with 100%/200% scaling break the single-root assumption.
4. **Loss of OS window semantics:** Breaks tiling (`niri`), taskbar, Alt+Tab, and accessibility.

**Preferred middle ground:** Keep a **compact OS surface per overlay** (sizing only the pill itself). When several small overlays are tightly coupled (e.g. voice pill + candidate strip + error badge), placing them inside one modest local transparent surface (e.g. 560×260) gets unified box-model layout and transitions without the 4K overhead.

## 5. Declarative Windows / Overlays Inside Components (Future)

No cross-texture projection is needed because `lynx-rust` renders via retained-mode element tree mutations directly into each `LynxView`:

- **Plan A (lightweight, recommended first):** Add a non-`wasm32` declarative wrapper component in `lynx-dioxus` (e.g. `<OverlayWindow>`) that accepts a child component/`Mountable`, opens/shows/hides via `HostApp` inside `use_effect`, and closes on `Drop`, sharing state via `GlobalSignal` or channels. Zero changes to `lynx-renderer`, `lynx-dom`, or the C/Wasm ABI.
- **Plan B (SwiftUI-like, heavier):** Route one `VirtualDom` across multiple `HostId`s so sibling windows share local `use_signal` directly. Requires tracking `HostId` ownership through `WriteMutations`.
- **Wasm guests:** Still governed by the open question in [`future.md`](future.md#wasm-application-boundary) (whether guests can request windows/overlays, permission checks, and graceful fallback to in-view `<Modal>`).
