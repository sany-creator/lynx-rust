# Overlay Window & Declarative Scene Design Notes

Status: **Converged initial contract (9-point `OverlayAnchor` in `WindowConfig`)**, with future directions recorded for reference.

## 1. Core Principle: Semantic API, Platform-Specific Backends

Follow the same pattern as `WindowPresentation::{Window, Dialog, Sheet}`:

- Public `lynx-host` APIs describe **what** the window behaves like, never OS protocol names (`zwlr_layer_shell_v1`, `NSPanel`, `WS_EX_NOACTIVATE`).
- Backends advertise what they genuinely guarantee via `HostCapabilities` instead of silently faking unsupported guarantees:
  - `HostCapabilities::TRANSPARENT` — per-pixel alpha transparency is preserved.
  - `HostCapabilities::OVERLAY` — native system overlay layer (stays above normal windows, avoids tiling/taskbar/Alt+Tab).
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

## 3. Initial Converged Contract (`WindowConfig::overlay_anchor`)

```rust
pub enum ScreenAnchor {
    TopLeft,    Top,    TopRight,
    Left,       Center, Right,
    BottomLeft, Bottom, BottomRight,
}

pub struct OverlayAnchor {
    pub point: ScreenAnchor,
    pub offset_x: f64, // logical pixels, inward from edge (or rightward when centered)
    pub offset_y: f64, // logical pixels, inward from edge (or downward when centered)
}
```

Platform mapping:

| Platform | Placement Mapping | Focus / Layering |
| --- | --- | --- |
| **Linux (Wayland with `zwlr_layer_shell_v1`)** *(planned backend)* | `point` → layer-shell edge anchor bits; `(offset_x, offset_y)` → margin; `exclusive_zone = 0` | `Layer::Overlay` + `KeyboardInteractivity::None` |
| **Linux (Mutter / X11 fallback, current)** | `resolve_top_left()` against primary monitor (applied on X11; Wayland ignores `xdg_toplevel` self-positioning) | `WindowLevel::AlwaysOnTop`, `OVERLAY`/`NON_ACTIVATING` kept `false` |
| **macOS** *(planned)* | `resolve_top_left()` against `NSScreen.visibleFrame` (bottom-left origin conversion) | `NSPanel` (`NonactivatingPanel`, `CanJoinAllSpaces`) |
| **Windows** | Resolve against the foreground monitor work area on show, using its DPI | Anchors select a topmost tool window. Keyboard activation and per-pixel alpha are independent. |
| **Android** *(planned)* | `Gravity` + `(offset_x, offset_y)` | `TYPE_APPLICATION_OVERLAY` + `FLAG_NOT_FOCUSABLE` |

### Windows configuration

- A screen anchor applies to ordinary windows only. Windows rejects anchored dialogs and sheets before queueing a window request so their placement remains unambiguous.
- Per-pixel transparency requires a borderless window (`with_decorations(false)`). The native layered surface supplies the whole window. With decorations enabled, requesting transparency returns `Unsupported`. An explicit background color still takes precedence over the clear default.
- `with_focusable(false)` prevents activation on show and update. Visible content remains interactive. Fully transparent pixels use native layered-window hit testing.
- Showing an anchored window selects the foreground monitor again. Resizing or changing DPI reflows it on its own monitor. Ordinary redraws never change which screen it occupies.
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

## 6. Follow-Up Milestones

1. Implement a dedicated Linux `zwlr_layer_shell_v1` backend path (via `wayland-client` + `wayland-protocols-wlr`) so `OVERLAY`, `NON_ACTIVATING`, and real hide/show (`set_visible`) activate on niri / Sway / Hyprland / KDE.
2. Add macOS `NSPanel` and Windows `WS_EX_NOACTIVATE` backends mapping the same `OverlayAnchor`.
3. Optionally prototype Plan A declarative `<OverlayWindow>` in `lynx-dioxus` using `LynxVoice` as the first consumer.
