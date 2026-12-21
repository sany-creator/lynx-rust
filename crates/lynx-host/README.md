# `lynx-host`

Cross-platform host runtime for [`lynx-renderer`](../lynx-renderer). It unifies desktop
windows (`NSWindow` on macOS, `winit` + `softbuffer`/EGL on Linux, `winit` + `softbuffer` on
Windows) and Android `LynxView`
hosting behind one API (`HostApp`, `WindowHandle`, `Host`, `HostBackend`,
`HostCapabilities`, `WindowConfig`, `WindowPresentation`).

Linux builds require libxkbcommon development files (`libxkbcommon-dev`
on Debian and Ubuntu), including when using the prebuilt Lynx SDK.

## First-frame-direct presentation

On desktop, the built-in backends guarantee that a newly opened window's first visible
frame is real page content rather than an empty or background flash. The host keeps the
window hidden until its first rendered frame has been produced and presented:

- **macOS** — `Window`, `Overlay` and `Dialog` windows stay at `alphaValue = 0` until the first
  `OnFrameRasterized` frame-timing callback, which fires after the frame has been
  committed to the view's layer. There is no fixed startup timeout, so a slow cold start
  still waits for the complete first frame instead of revealing early. When the loaded
  `libLynx.dylib` does not export the frame-timing client bindings, the window falls back
  to being shown immediately. Native `Sheet` windows use AppKit's `beginSheet` animation
  path and are not alpha-gated.
- **Linux** — windows are created with `with_visible(false)`. `softbuffer` windows are
  revealed only after a complete software frame has been stored and presented into the
  hidden surface; the host presents once more after mapping and requests a redraw so the
  first mapped frame already contains the rendered content. EGL/GL windows are revealed
  on the main thread after the first successful `on_gl_present` (`eglSwapBuffers`)
  callback. There is no fixed startup timeout.
- **Windows** — windows are created with `with_visible(false)`. Once the first software
  frame is available, the host maps the window, presents the frame, and uncloaks it only
  after the mapped surface already holds the rendered content (DWM cloak); the window is
  revealed without a blank/background flash. If DWM cloaking is unavailable, the fallback
  path still maps and presents immediately.
- **Android** — presentation is owned by `LynxHostActivity` and the platform `LynxView`;
  the host does not insert an alpha or visibility gate.

This is a host-layer guarantee: every page runtime mounted through `lynx-host`
(`DioxusApp`, `WasmApp`, or a raw `Mountable`) gets first-frame-direct desktop window
presentation without implementing anything itself. Custom `HostBackend` implementations
own their own window visibility policy.

## Host capabilities

`HostCapabilities` advertises backend support up front so unsupported features fail with
structured `Status::Unsupported` errors before a window is created instead of panicking
at runtime.

| Platform | Capabilities |
| --- | --- |
| macOS | `OVERLAY`, `NON_ACTIVATING`, `WINDOW`, `DIALOG`, `SHEET`, `HEADLESS`, `MULTI_WINDOW`, plus `SNAPSHOT` when `libLynx.dylib` exports `lynx_view_take_snapshot` |
| Linux | `WINDOW`, `DIALOG`, `SHEET`, `MULTI_WINDOW`, plus `TRANSPARENT` for ordinary windows when EGL is available. `OVERLAY` and `NON_ACTIVATING` require `zwlr_layer_shell_v1` and either EGL or `wl_shm`. Both overlay renderers preserve alpha. |
| Windows | `OVERLAY`, `NON_ACTIVATING`, `TRANSPARENT`, `WINDOW`, `DIALOG`, `SHEET`, `HEADLESS`, `MULTI_WINDOW` |
| Android | `WINDOW`, `DIALOG`, `SHEET`, `MULTI_WINDOW` |

`HostApp::from_backend` accepts a custom `HostBackend` for embedding, tests, or additional
platforms.

## Overlay & window controls

Use `WindowPresentation::Overlay(OverlayConfig)` to request a native floating surface.
Check `app.capabilities().contains(HostCapabilities::OVERLAY)` before choosing a presentation.
A host without this capability returns `Status::Unsupported` for overlays.

```rust
use lynx_host::{OverlayAnchor, OverlayConfig, ScreenAnchor, WindowConfig, WindowPresentation};

let overlay = WindowConfig::default().with_presentation(
    WindowPresentation::Overlay(OverlayConfig {
        anchor: OverlayAnchor::new(ScreenAnchor::TopRight, 16.0, 16.0),
    }),
);
```

- `WindowPresentation::Overlay(Default::default())` uses bottom center, 48 logical pixels
  inward. Decorations, transparency and focus remain independent.
- When migrating, move the former `WindowConfig::overlay_anchor` into `OverlayConfig::anchor`
  and match `WindowPresentation::Overlay(config)`. The other variants have no anchor.
  The floating-point offsets mean `WindowPresentation` supports `PartialEq` only for equality.
  See [desktop behavior and constraints](../../docs/overlay-window-design.md).
- `WindowHandle::set_visible(bool)` and `WindowHandle::resize(width, height)` control existing
  windows without destroying their `LynxView` (defaulting to `Status::Unsupported` for backends
  that do not override them). On Wayland, `winit` cannot hide an `xdg_toplevel` surface via
  `Window::set_visible`.

## Page lifecycle

- `HostApp::open` / `WindowHandle::replace` mount any `Mountable` page.
- `Host::mount` and `WindowHandle::replace` roll back to the previous page when the new
  page's mount fails, provided the page implements `Mountable::try_clone`.
- `Host::attach` attaches directly to an externally managed `LynxView` host token on
  Android.

## Testing

```bash
cargo test -p lynx-host --lib
```
