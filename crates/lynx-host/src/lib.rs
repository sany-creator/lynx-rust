//! Cross-platform host runtime for `lynx-renderer` (macOS/Linux/Windows desktop + Android).
//!
//! Unifies PC windows (`NSWindow` on macOS, `winit` + `softbuffer` on Linux/Windows, backed by
//! Clay `LynxView`) and mobile activities (`LynxHostActivity` + Android `LynxView`) behind one
//! platform-independent API:
//! - [`HostApp::open`]: opens a window/activity and mounts any [`Mountable`] page
//!   (static `DioxusApp`, dynamic `WasmApp`, or a raw mount closure).
//! - [`WindowHandle::replace`] / [`WindowHandle::close`]: hot-replaces the page inside the same
//!   window/activity or closes it.
//! - `Host::attach`: attaches directly to an externally managed `LynxView` (`host_token`) when
//!   embedding into an existing native app.
//!
//! # First-frame-direct presentation
//!
//! On macOS, Linux, and Windows the built-in desktop backends keep a newly opened window hidden
//! until its first rendered frame has been produced and presented, so the first visible frame is
//! page content rather than an empty/background flash. This guarantee lives in the host layer and
//! applies to every [`Mountable`] page runtime (static `DioxusApp`, dynamic `WasmApp`, or raw
//! handlers):
//! - **macOS** (`Window` / `Dialog` / `Overlay`): the window stays at `alphaValue = 0` until the first
//!   `OnFrameRasterized` frame-timing callback, which runs after the frame is committed to the
//!   view's layer. There is no fixed startup timeout. The linked static SDK provides the
//!   frame-timing client bindings. Native `Sheet` windows use AppKit's `beginSheet` animation
//!   path and are not alpha-gated.
//! - **Linux**: windows are created with `with_visible(false)`. `softbuffer` windows are revealed
//!   after a complete software frame has been stored and presented into the hidden surface; EGL/GL
//!   windows are revealed on the main thread after the first successful `on_gl_present`
//!   (`eglSwapBuffers`) callback. There is no fixed startup timeout.
//! - **Windows**: windows are created with `with_visible(false)`. The first software frame is
//!   presented after mapping the window while it is cloaked via DWM (`DWMWA_CLOAK`), then the
//!   window is uncloaked so its first visible frame already contains the rendered content. The
//!   window falls back to mapping/presenting immediately when DWM cloaking is unavailable.
//! - **Android**: presentation is owned by `LynxHostActivity` and the platform `LynxView`.
//!
//! Custom [`HostBackend`] implementations own their own window visibility policy. Platform notes
//! and capability details are also in `crates/lynx-host/README.md`.

use std::any::Any;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use lynx_renderer::{Error, Handler, HostId, Mountable, Renderer, RendererApi, Status};

#[cfg(target_os = "android")]
pub mod android;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
mod embedded_icu;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod linux_egl;
#[cfg(target_os = "linux")]
mod linux_layer_shell;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
mod resource_fetcher;
#[cfg(target_os = "windows")]
mod windows;

/// Capability bitmask describing what a host backend / window can do.
///
/// Backends advertise capabilities up front so unavailable features surface as structured
/// `Unsupported` errors before any window is created, instead of runtime panics or silent no-ops.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub struct HostCapabilities(u32);

impl HostCapabilities {
    pub const NONE: Self = Self(0);
    pub const WINDOW: Self = Self(1 << 0);
    pub const DIALOG: Self = Self(1 << 1);
    pub const SHEET: Self = Self(1 << 2);
    pub const SNAPSHOT: Self = Self(1 << 3);
    pub const HEADLESS: Self = Self(1 << 4);
    pub const MULTI_WINDOW: Self = Self(1 << 5);
    pub const TRANSPARENT: Self = Self(1 << 6);
    pub const OVERLAY: Self = Self(1 << 7);
    pub const NON_ACTIVATING: Self = Self(1 << 8);

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Returns whether the given [`WindowPresentation`] is supported.
    pub fn supports_presentation(self, presentation: WindowPresentation) -> bool {
        let required = match presentation {
            WindowPresentation::Window => Self::WINDOW,
            WindowPresentation::Dialog => Self::DIALOG,
            WindowPresentation::Sheet => Self::SHEET,
            WindowPresentation::Overlay(_) => Self::OVERLAY,
        };
        self.contains(required)
    }
}

/// Callback receiving the asynchronous result of [`WindowHandle::take_snapshot_png`].
pub type SnapshotCallback = Box<dyn FnOnce(Result<String, Error>) + Send + 'static>;

pub(crate) trait ErasedRenderer: Send + Sync {
    fn destroy_boxed(self: Box<Self>) -> Result<(), Error>;
}

impl<H: Handler> ErasedRenderer for Renderer<H> {
    fn destroy_boxed(self: Box<Self>) -> Result<(), Error> {
        (*self).destroy()
    }
}

type ErasedRendererBox = Box<dyn ErasedRenderer>;
type PageRemountFn = dyn Fn(&RendererApi, HostId) -> Result<ErasedRendererBox, Error> + Send + Sync;
type PageMountFn =
    dyn FnOnce(&RendererApi, HostId) -> Result<ErasedRendererBox, Error> + Send + 'static;

/// Replayable page prototype used to roll back a failed page replacement.
pub(crate) struct PageFactory {
    remount: Box<PageRemountFn>,
}

impl PageFactory {
    fn from_prototype<M: Mountable>(prototype: M) -> Self {
        let prototype = Mutex::new(prototype);
        Self {
            remount: Box::new(move |api, host| {
                let clone = {
                    let prototype = prototype.lock().unwrap_or_else(|p| p.into_inner());
                    prototype.try_clone().ok_or_else(|| {
                        Error::new(
                            Status::InvalidOperation,
                            "page does not support cloning for rollback",
                        )
                    })?
                };
                let renderer = clone.mount(api, host)?;
                Ok(Box::new(renderer) as Box<dyn ErasedRenderer>)
            }),
        }
    }

    fn remount(&self, api: &RendererApi, host: HostId) -> Result<Box<dyn ErasedRenderer>, Error> {
        (self.remount)(api, host)
    }
}

pub(crate) struct BoxedMountable {
    mount: Box<PageMountFn>,
    restore: Option<PageFactory>,
}

impl BoxedMountable {
    pub(crate) fn mount(
        self,
        api: &RendererApi,
        host: HostId,
    ) -> Result<Box<dyn ErasedRenderer>, Error> {
        (self.mount)(api, host)
    }
}

pub(crate) fn erase_mountable<M: Mountable>(page: M) -> BoxedMountable {
    let restore = page.try_clone().map(PageFactory::from_prototype);
    BoxedMountable {
        mount: Box::new(move |api, host| {
            let renderer = page.mount(api, host)?;
            Ok(Box::new(renderer) as Box<dyn ErasedRenderer>)
        }),
        restore,
    }
}

/// Type-erased page passed to a [`HostBackend`].
pub struct Page(BoxedMountable);

impl std::fmt::Debug for Page {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Page").finish_non_exhaustive()
    }
}

impl Page {
    /// Creates a type-erased page from any [`Mountable`] application.
    pub fn new<M: Mountable>(page: M) -> Self {
        Self(erase_mountable(page))
    }

    /// Mounts this page onto an explicit host and returns an owned handle.
    pub fn mount(self, api: &RendererApi, host: HostId) -> Result<MountedPage, Error> {
        Ok(MountedPage(Some(self.0.mount(api, host)?)))
    }
}

/// Owned handle to a mounted page returned by [`Page::mount`].
///
/// Dropping it destroys the native renderer (cancelling pending tasks and unmounting on the
/// owner thread).
pub struct MountedPage(Option<Box<dyn ErasedRenderer>>);

impl MountedPage {
    /// Explicitly destroys the mounted renderer.
    pub fn destroy(mut self) -> Result<(), Error> {
        match self.0.take() {
            Some(inner) => inner.destroy_boxed(),
            None => Ok(()),
        }
    }
}

impl Drop for MountedPage {
    fn drop(&mut self) {
        if let Some(inner) = self.0.take() {
            let _ = inner.destroy_boxed();
        }
    }
}

/// Injectable host backend, suitable for custom platforms, embedded hosts, and tests.
///
/// Implementations own window/activity creation and mount [`Page`]s onto host tokens. Capability
/// declarations let [`HostApp`] reject unsupported presentations or features with structured
/// errors.
pub trait HostBackend: Send + Sync {
    /// Capabilities advertised by this backend. Defaults to no capabilities.
    fn capabilities(&self) -> HostCapabilities {
        HostCapabilities::NONE
    }

    /// Opens a window/activity for `id` and mounts `page`.
    ///
    /// The built-in macOS/Linux/Windows backends keep the window hidden until the first rendered
    /// frame is presented (see the crate-level documentation); custom backends choose their own
    /// visibility policy.
    fn open(&self, id: u64, config: WindowConfig, page: Page) -> Result<(), Error>;

    /// Replaces the page mounted in existing window/activity `id`.
    fn replace(&self, id: u64, page: Page) -> Result<(), Error>;

    /// Closes window/activity `id`.
    fn close(&self, id: u64);

    /// Shows or hides window/activity `id` without tearing down its mounted page.
    fn set_visible(&self, _id: u64, _visible: bool) -> Result<(), Error> {
        Err(Error::new(
            Status::Unsupported,
            "set_visible is not supported by this host backend",
        ))
    }

    /// Requests resizing window/activity `id` to `(width, height)` in logical pixels.
    fn resize(&self, _id: u64, _width: f64, _height: f64) -> Result<(), Error> {
        Err(Error::new(
            Status::Unsupported,
            "resize is not supported by this host backend",
        ))
    }

    /// Asynchronously captures window `id` as a Base64 PNG.
    fn take_snapshot_png(
        &self,
        _id: u64,
        _max_width: usize,
        _max_height: usize,
        callback: SnapshotCallback,
    ) {
        callback(Err(Error::new(
            Status::Unsupported,
            "take_snapshot_png is not supported by this host backend",
        )));
    }
}

/// Internal backend interface used by the built-in platform backends.
pub(crate) trait PlatformApp: Send + Sync {
    fn capabilities(&self) -> HostCapabilities {
        HostCapabilities::NONE
    }
    fn open(&self, id: u64, config: WindowConfig, page: BoxedMountable) -> Result<(), Error>;
    fn replace(&self, id: u64, page: BoxedMountable) -> Result<(), Error>;
    fn close(&self, id: u64);
    fn set_visible(&self, _id: u64, _visible: bool) -> Result<(), Error> {
        Err(Error::new(
            Status::Unsupported,
            "set_visible is not supported on this platform",
        ))
    }
    fn resize(&self, _id: u64, _width: f64, _height: f64) -> Result<(), Error> {
        Err(Error::new(
            Status::Unsupported,
            "resize is not supported on this platform",
        ))
    }
    fn take_snapshot_png(
        &self,
        _id: u64,
        _max_width: usize,
        _max_height: usize,
        callback: SnapshotCallback,
    ) {
        callback(Err(Error::new(
            Status::Unsupported,
            "take_snapshot_png is not supported on this platform",
        )));
    }
}

/// Adapts a public [`HostBackend`] to the internal [`PlatformApp`] object-safe interface.
struct HostBackendAdapter(Arc<dyn HostBackend>);

impl PlatformApp for HostBackendAdapter {
    fn capabilities(&self) -> HostCapabilities {
        self.0.capabilities()
    }

    fn open(&self, id: u64, config: WindowConfig, page: BoxedMountable) -> Result<(), Error> {
        self.0.open(id, config, Page(page))
    }

    fn replace(&self, id: u64, page: BoxedMountable) -> Result<(), Error> {
        self.0.replace(id, Page(page))
    }

    fn close(&self, id: u64) {
        self.0.close(id);
    }

    fn set_visible(&self, id: u64, visible: bool) -> Result<(), Error> {
        self.0.set_visible(id, visible)
    }

    fn resize(&self, id: u64, width: f64, height: f64) -> Result<(), Error> {
        self.0.resize(id, width, height)
    }

    fn take_snapshot_png(
        &self,
        id: u64,
        max_width: usize,
        max_height: usize,
        callback: SnapshotCallback,
    ) {
        self.0
            .take_snapshot_png(id, max_width, max_height, callback);
    }
}

/// Cross-platform presentation style for [`WindowConfig`].
///
/// Only overlays carry screen placement. Changing presentation replaces all
/// settings specific to the previous presentation.
///
/// ```
/// use lynx_host::{OverlayAnchor, OverlayConfig, ScreenAnchor, WindowConfig, WindowPresentation};
/// let panel = WindowConfig::default().with_presentation(WindowPresentation::Overlay(
///     OverlayConfig { anchor: OverlayAnchor::new(ScreenAnchor::TopRight, 16.0, 16.0) },
/// ));
/// ```
///
/// ```compile_fail,E0560
/// use lynx_host::{OverlayAnchor, WindowConfig, WindowPresentation};
/// let dialog = WindowConfig {
///     presentation: WindowPresentation::Dialog,
///     overlay_anchor: Some(OverlayAnchor::default()),
///     ..WindowConfig::default()
/// };
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum WindowPresentation {
    /// Standard top-level OS window (PC) or full-screen `Activity` (Android).
    #[default]
    Window,
    /// System modal dialog (macOS floating dialog window, Android system `Dialog`).
    Dialog,
    /// System sheet (macOS attached sheet, Android bottom-anchored system `Dialog`).
    Sheet,
    /// Floating desktop surface above ordinary windows. Requires [`HostCapabilities::OVERLAY`].
    /// Focus and transparency remain independent [`WindowConfig`] properties.
    Overlay(OverlayConfig),
}

/// Settings specific to [`WindowPresentation::Overlay`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OverlayConfig {
    /// Defaults to bottom center, 48 logical pixels inward.
    pub anchor: OverlayAnchor,
}

/// 9-point screen anchor position for overlays.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum ScreenAnchor {
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    #[default]
    Bottom,
    BottomRight,
}

/// Cross-platform 9-point screen anchor and logical-pixel inward offset for overlays.
///
/// Contains no platform-specific protocol fields (such as Wayland `exclusive_zone` or four-side
/// stretch margins). Backends translate `point` and `(offset_x, offset_y)` into their native
/// placement mechanism (`zwlr_layer_shell_v1` anchor/margin on Wayland, `visibleFrame` on macOS,
/// `rcWork` on Windows).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayAnchor {
    pub point: ScreenAnchor,
    /// Horizontal inward offset from the anchored edge (or rightward shift when centered),
    /// in logical pixels.
    pub offset_x: f64,
    /// Vertical inward offset from the anchored edge (or downward shift when centered),
    /// in logical pixels.
    pub offset_y: f64,
}

impl Default for OverlayAnchor {
    fn default() -> Self {
        Self {
            point: ScreenAnchor::Bottom,
            offset_x: 0.0,
            offset_y: 48.0,
        }
    }
}

impl OverlayAnchor {
    /// Creates an overlay anchor at `point` with logical-pixel inward offsets.
    pub const fn new(point: ScreenAnchor, offset_x: f64, offset_y: f64) -> Self {
        Self {
            point,
            offset_x,
            offset_y,
        }
    }

    /// Computes the window's top-left corner `(x, y)` inside a top-left-origin work area
    /// `(work_x, work_y, work_w, work_h)` for a window of size `(win_w, win_h)`.
    ///
    /// Used directly by X11/Windows backends and as a positioning helper on top-left coordinate
    /// systems; Wayland layer-shell backends map `point` and offsets straight to compositor
    /// anchors/margins instead.
    pub fn resolve_top_left(
        &self,
        work_x: f64,
        work_y: f64,
        work_w: f64,
        work_h: f64,
        win_w: f64,
        win_h: f64,
    ) -> (f64, f64) {
        let x = match self.point {
            ScreenAnchor::TopLeft | ScreenAnchor::Left | ScreenAnchor::BottomLeft => {
                work_x + self.offset_x
            }
            ScreenAnchor::Top | ScreenAnchor::Center | ScreenAnchor::Bottom => {
                work_x + (work_w - win_w) * 0.5 + self.offset_x
            }
            ScreenAnchor::TopRight | ScreenAnchor::Right | ScreenAnchor::BottomRight => {
                work_x + work_w - win_w - self.offset_x
            }
        };
        let y = match self.point {
            ScreenAnchor::TopLeft | ScreenAnchor::Top | ScreenAnchor::TopRight => {
                work_y + self.offset_y
            }
            ScreenAnchor::Left | ScreenAnchor::Center | ScreenAnchor::Right => {
                work_y + (work_h - win_h) * 0.5 + self.offset_y
            }
            ScreenAnchor::BottomLeft | ScreenAnchor::Bottom | ScreenAnchor::BottomRight => {
                work_y + work_h - win_h - self.offset_y
            }
        };
        (x, y)
    }
}

/// Window-level Linux input for keyboard-driven views. Text contains printable
/// key presses or an IME commit. Scroll is vertical, positive towards the end.
#[cfg(target_os = "linux")]
#[derive(Debug, Clone, PartialEq)]
pub enum WindowInput {
    Text(String),
    /// Current uncommitted IME text. An empty string clears the composition.
    Preedit(String),
    /// Control plus an ASCII letter, normalized to lower case.
    Ctrl(char),
    Backspace,
    Enter,
    Escape,
    Up,
    Down,
    Scroll(f64),
    FocusLost,
}

/// Type-erased resource retained until its desktop `LynxView` has been released.
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) type RetainedViewResource = Box<dyn Any + Send + 'static>;

/// Callback invoked on desktop Clay backends immediately before `lynx_view_create`.
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub type LynxViewConfigurator =
    Arc<dyn Fn(&mut LynxViewBuilder<'_>) -> Result<(), Error> + Send + Sync>;

/// Borrowed handle to a native `lynx_view_builder_t` passed to [`WindowConfig::configure_lynx_view`].
///
/// Valid strictly for the duration of the configurator callback (immediately before
/// `lynx_view_create`). Extension crates (such as `lynx-native-view`) implement extension traits
/// on this type to register host-side Clay capabilities without expanding `lynx-host`.
///
/// LynxEngine is statically linked into the desktop host binary, and any resource passed to
/// [`Self::retain_until_view_destroyed`] is kept alive until after `lynx_view_release` completes
/// (or dropped immediately if configuration or view creation fails).
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub struct LynxViewBuilder<'a> {
    raw: *mut c_void,
    retained: &'a mut Vec<RetainedViewResource>,
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
impl<'a> LynxViewBuilder<'a> {
    /// Constructs a [`LynxViewBuilder`] from raw components.
    ///
    /// Intended for custom desktop backends and extension-crate unit tests.
    ///
    /// # Safety
    ///
    /// `raw` must be a valid `lynx_view_builder_t*` for the duration `'a`.
    pub unsafe fn from_raw_parts(
        raw: *mut c_void,
        retained: &'a mut Vec<Box<dyn Any + Send + 'static>>,
    ) -> Self {
        Self { raw, retained }
    }

    /// Returns the raw `lynx_view_builder_t*` pointer, valid for the duration of the callback.
    pub fn as_raw(&self) -> *mut c_void {
        self.raw
    }

    /// Retains `value` until after the associated `LynxView` has been released.
    ///
    /// If the configurator returns an error or `lynx_view_create` fails, all retained values are
    /// dropped before opening returns.
    pub fn retain_until_view_destroyed<T: Send + 'static>(&mut self, value: T) {
        self.retained.push(Box::new(value));
    }
}

/// Cross-platform window / activity configuration for [`HostApp::open`].
#[derive(Clone)]
pub struct WindowConfig {
    /// Fixed animation clock for Linux windows and layer-shell overlays (up to 1000 fps).
    /// `None` tracks the monitor. This does not change the display mode.
    #[cfg(target_os = "linux")]
    pub target_fps: Option<std::num::NonZeroU16>,
    /// Observes input on the event loop thread without consuming renderer events.
    #[cfg(target_os = "linux")]
    pub on_input: Option<Arc<dyn Fn(WindowInput) + Send + Sync>>,
    /// Optional desktop Clay builder hook invoked immediately before `lynx_view_create`.
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    pub configure_lynx_view: Option<LynxViewConfigurator>,
    pub title: String,
    pub width: f64,
    pub height: f64,
    /// Optional minimum content size `(width, height)` in logical pixels (desktop only).
    pub min_size: Option<(f64, f64)>,
    /// Optional maximum content size `(width, height)` in logical pixels (desktop only).
    pub max_size: Option<(f64, f64)>,
    /// Whether top-level windows can be resized by the user (desktop only; defaults to `true`).
    pub resizable: bool,
    /// Whether to draw native window decorations (desktop only; defaults to `true`).
    pub decorations: bool,
    /// Whether the window backing surface preserves per-pixel alpha (defaults to `false`).
    pub transparent: bool,
    /// Whether the window should accept/request keyboard focus on show (defaults to `true`).
    pub focusable: bool,
    /// Presentation style. Defaults to [`WindowPresentation::Window`].
    pub presentation: WindowPresentation,
    /// Optional ARGB background color (e.g. `0xFF1C191C`). Applied to Android `LynxView` and
    /// desktop windows where supported.
    pub background_color: Option<u32>,
    /// Optional explicit path to `icudtl.dat` (desktop).
    pub icu_data_path: Option<PathBuf>,
    /// Optional callback invoked when the window / activity is closed (e.g. macOS close button
    /// or Android Back navigation).
    pub on_close: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl std::fmt::Debug for WindowConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut config = f.debug_struct("WindowConfig");
        #[cfg(target_os = "linux")]
        config.field("target_fps", &self.target_fps);
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        config.field("configure_lynx_view", &self.configure_lynx_view.is_some());
        config
            .field("title", &self.title)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("min_size", &self.min_size)
            .field("max_size", &self.max_size)
            .field("resizable", &self.resizable)
            .field("decorations", &self.decorations)
            .field("transparent", &self.transparent)
            .field("focusable", &self.focusable)
            .field("presentation", &self.presentation)
            .field("background_color", &self.background_color)
            .field("icu_data_path", &self.icu_data_path)
            .field("on_close", &self.on_close.is_some())
            .finish()
    }
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            title: "Lynx Host".to_owned(),
            #[cfg(target_os = "linux")]
            target_fps: None,
            #[cfg(target_os = "linux")]
            on_input: None,
            #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
            configure_lynx_view: None,
            width: 460.0,
            height: 760.0,
            min_size: None,
            max_size: None,
            resizable: true,
            decorations: true,
            transparent: false,
            focusable: true,
            presentation: WindowPresentation::Window,
            background_color: None,
            icu_data_path: None,
            on_close: None,
        }
    }
}

impl WindowConfig {
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    pub fn with_size(mut self, width: f64, height: f64) -> Self {
        self.width = width;
        self.height = height;
        self
    }

    pub fn with_min_size(mut self, width: f64, height: f64) -> Self {
        self.min_size = Some((width, height));
        self
    }

    pub fn with_max_size(mut self, width: f64, height: f64) -> Self {
        self.max_size = Some((width, height));
        self
    }

    pub fn with_resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    pub fn with_decorations(mut self, decorations: bool) -> Self {
        self.decorations = decorations;
        self
    }

    pub fn with_transparent(mut self, transparent: bool) -> Self {
        self.transparent = transparent;
        self
    }

    pub fn with_focusable(mut self, focusable: bool) -> Self {
        self.focusable = focusable;
        self
    }

    pub fn with_presentation(mut self, presentation: WindowPresentation) -> Self {
        self.presentation = presentation;
        self
    }

    pub fn with_background_color(mut self, argb: u32) -> Self {
        self.background_color = Some(argb);
        self
    }

    pub fn with_on_close(mut self, callback: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_close = Some(Arc::new(callback));
        self
    }

    /// Registers a desktop Clay builder hook invoked immediately before `lynx_view_create`.
    ///
    /// Calling this method multiple times composes hooks in registration order; if an earlier hook
    /// returns an error, later hooks are skipped and window creation fails with that error.
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    pub fn with_lynx_view_configurator<F>(mut self, configurator: F) -> Self
    where
        F: Fn(&mut LynxViewBuilder<'_>) -> Result<(), Error> + Send + Sync + 'static,
    {
        let next: LynxViewConfigurator = Arc::new(configurator);
        self.configure_lynx_view = match self.configure_lynx_view.take() {
            Some(prev) => Some(Arc::new(move |builder| {
                prev(builder)?;
                next(builder)
            })),
            None => Some(next),
        };
        self
    }
}

/// Cross-platform host bound 1:1 to a single `LynxView` (`Send + Sync`).
///
/// Owns the currently mounted renderer (static Dioxus, dynamic Wasm, or raw handler),
/// cleanly replacing it on subsequent [`Self::mount`] calls and destroying it on [`Drop`].
pub struct Host {
    api: RendererApi,
    id: HostId,
    active: Option<MountedPage>,
    restore: Option<PageFactory>,
}

impl Host {
    /// Wraps an explicit `(RendererApi, HostId)` pair (works on all platforms and `MockHost`).
    pub const fn from_api(api: RendererApi, id: HostId) -> Self {
        Self {
            api,
            id,
            active: None,
            restore: None,
        }
    }

    /// Attaches to an existing native `LynxView` host token on Android (resolving `liblynx.so`).
    #[cfg(target_os = "android")]
    pub fn attach(host_token: u64) -> Result<Self, Error> {
        android::attach(host_token)
    }

    pub const fn api(&self) -> &RendererApi {
        &self.api
    }

    pub const fn id(&self) -> HostId {
        self.id
    }

    /// Mounts `page` onto this host, first unmounting any previously active renderer.
    ///
    /// Replacement is transactional for cloneable pages ([`Mountable::try_clone`]): if mounting
    /// the new page fails, the previous page is re-mounted and the original error is returned.
    pub fn mount<M: Mountable>(&mut self, page: M) -> Result<(), Error> {
        self.mount_erased(erase_mountable(page))
    }

    pub(crate) fn mount_erased(&mut self, page: BoxedMountable) -> Result<(), Error> {
        let BoxedMountable { mount, restore } = page;
        let previous_restore = self.restore.take();
        if let Some(active) = self.active.take()
            && let Err(err) = active.destroy()
        {
            self.restore = previous_restore;
            return Err(err);
        }
        match mount(&self.api, self.id) {
            Ok(renderer) => {
                self.active = Some(MountedPage(Some(renderer)));
                self.restore = restore;
                Ok(())
            }
            Err(err) => {
                if let Some(factory) = previous_restore {
                    match factory.remount(&self.api, self.id) {
                        Ok(restored) => {
                            self.active = Some(MountedPage(Some(restored)));
                            self.restore = Some(factory);
                        }
                        Err(rollback_err) => {
                            return Err(Error::new(
                                err.status,
                                format!("{err}; rollback of previous page failed: {rollback_err}"),
                            ));
                        }
                    }
                }
                Err(err)
            }
        }
    }

    /// Unmounts the currently active renderer, if any.
    pub fn unmount(&mut self) -> Result<(), Error> {
        self.restore = None;
        if let Some(active) = self.active.take() {
            active.destroy()?;
        }
        Ok(())
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.unmount();
    }
}

/// Cross-platform application handle (`Clone + Send + Sync`) for opening windows / activities.
#[derive(Clone)]
pub struct HostApp {
    backend: Arc<dyn PlatformApp>,
    next_window_id: Arc<AtomicU64>,
}

impl HostApp {
    #[cfg_attr(
        not(any(
            target_os = "macos",
            target_os = "linux",
            target_os = "windows",
            target_os = "android"
        )),
        allow(dead_code)
    )]
    pub(crate) fn new(backend: Arc<dyn PlatformApp>) -> Self {
        Self {
            backend,
            next_window_id: Arc::new(AtomicU64::new(1)),
        }
    }

    /// Wraps a custom or test [`HostBackend`].
    pub fn from_backend(backend: Arc<dyn HostBackend>) -> Self {
        Self::new(Arc::new(HostBackendAdapter(backend)))
    }

    /// Capabilities advertised by the underlying platform backend.
    pub fn capabilities(&self) -> HostCapabilities {
        self.backend.capabilities()
    }

    /// Requests a new window (PC) or activity (Android) with `page` mounted in its `LynxView`.
    /// On asynchronous backends, success means the request was queued; mounting can still fail.
    pub fn open<M: Mountable>(&self, config: WindowConfig, page: M) -> Result<WindowHandle, Error> {
        self.open_erased(config, erase_mountable(page))
    }

    pub(crate) fn open_erased(
        &self,
        config: WindowConfig,
        page: BoxedMountable,
    ) -> Result<WindowHandle, Error> {
        let capabilities = self.backend.capabilities();
        if !capabilities.supports_presentation(config.presentation) {
            return Err(Error::new(
                Status::Unsupported,
                format!(
                    "window presentation {:?} is not supported by this host backend",
                    config.presentation
                ),
            ));
        }
        let id = self.next_window_id.fetch_add(1, Ordering::Relaxed);
        self.backend.open(id, config, page)?;
        Ok(WindowHandle {
            backend: Arc::clone(&self.backend),
            id,
        })
    }
}

/// Handle to an opened window (PC) or activity (Android) (`Clone + Send + Sync`).
#[derive(Clone)]
pub struct WindowHandle {
    backend: Arc<dyn PlatformApp>,
    id: u64,
}

impl WindowHandle {
    pub const fn id(&self) -> u64 {
        self.id
    }

    /// Capabilities advertised by the underlying platform backend.
    pub fn capabilities(&self) -> HostCapabilities {
        self.backend.capabilities()
    }

    /// Hot-replaces the page inside this window/activity without recreating the native container.
    ///
    /// The mounted page is left intact if the replacement fails and the page supports rollback.
    pub fn replace<M: Mountable>(&self, page: M) -> Result<(), Error> {
        self.backend.replace(self.id, erase_mountable(page))
    }

    /// Closes this window (PC) or finishes this activity (Android).
    pub fn close(&self) {
        self.backend.close(self.id);
    }

    /// Shows or hides this window without destroying its `LynxView` or mounted page.
    ///
    /// On Wayland, `winit` cannot hide an `xdg_toplevel` surface via `Window::set_visible`.
    pub fn set_visible(&self, visible: bool) -> Result<(), Error> {
        self.backend.set_visible(self.id, visible)
    }

    /// Requests resizing this window's inner content area to `(width, height)` in logical pixels.
    pub fn resize(&self, width: f64, height: f64) -> Result<(), Error> {
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return Err(Error::new(
                Status::InvalidArgument,
                "window size must be finite and positive",
            ));
        }
        self.backend.resize(self.id, width, height)
    }

    /// Asynchronously captures the window's rendered `LynxView` as a Base64-encoded PNG.
    ///
    /// Works in-process via LynxEngine's `lynx_view_take_snapshot` without requiring OS screen
    /// recording permissions or an unlocked display.
    pub fn take_snapshot_png<F>(&self, max_width: usize, max_height: usize, callback: F)
    where
        F: FnOnce(Result<String, Error>) + Send + 'static,
    {
        self.backend
            .take_snapshot_png(self.id, max_width, max_height, Box::new(callback));
    }
}

/// Starts the desktop application event loop and invokes `start` with a [`HostApp`].
#[cfg(target_os = "macos")]
pub fn run<F>(start: F) -> !
where
    F: FnOnce(&HostApp) + 'static,
{
    macos::run(start)
}

/// Starts the desktop application event loop and invokes `start` with a [`HostApp`].
#[cfg(target_os = "linux")]
pub fn run<F>(start: F) -> !
where
    F: FnOnce(&HostApp) + 'static,
{
    linux::run(start)
}

/// Starts the desktop application event loop and invokes `start` with a [`HostApp`].
#[cfg(target_os = "windows")]
pub fn run<F>(start: F) -> !
where
    F: FnOnce(&HostApp) + 'static,
{
    windows::run(start)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub fn run<F>(_start: F) -> !
where
    F: FnOnce(&HostApp) + 'static,
{
    panic!("lynx_host::run is for desktop standalone apps; on Android use lynx_host::android_main!")
}

/// Convenience shortcut for desktop apps that open a single window and run until it closes.
#[cfg(target_os = "macos")]
pub fn run_window<M: Mountable>(config: WindowConfig, page: M) -> ! {
    macos::run_window(config, erase_mountable(page))
}

/// Convenience shortcut for desktop apps that open a single window and run until it closes.
#[cfg(target_os = "linux")]
pub fn run_window<M: Mountable>(config: WindowConfig, page: M) -> ! {
    linux::run_window(config, erase_mountable(page))
}

/// Convenience shortcut for desktop apps that open a single window and run until it closes.
#[cfg(target_os = "windows")]
pub fn run_window<M: Mountable>(config: WindowConfig, page: M) -> ! {
    windows::run_window(config, erase_mountable(page))
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub fn run_window<M: Mountable>(_config: WindowConfig, _page: M) -> ! {
    panic!("lynx_host::run_window is supported on macOS, Linux, and Windows desktop only")
}

/// Result of a headless software render pass (e.g. [`render_headless`]).
#[derive(Clone, Debug)]
pub struct HeadlessFrame {
    pub width: u32,
    pub height: u32,
    /// Straight/premultiplied 8-bit RGBA pixels, top-down, `width * height * 4` bytes.
    pub rgba: Vec<u8>,
}

/// Renders `page` offscreen using LynxEngine's CPU software windowless renderer and returns the
/// rendered RGBA frame. Works without a visible OS window, VSync, or unlocked display.
#[cfg(target_os = "macos")]
pub fn render_headless<M: Mountable>(
    width: u32,
    height: u32,
    scale: f32,
    page: M,
) -> Result<HeadlessFrame, Error> {
    macos::render_headless(width, height, scale, erase_mountable(page))
}

/// Renders `page` offscreen using LynxEngine's CPU software windowless renderer and returns the
/// rendered RGBA frame. Works without a visible OS window, VSync, or unlocked display.
#[cfg(target_os = "windows")]
pub fn render_headless<M: Mountable>(
    width: u32,
    height: u32,
    scale: f32,
    page: M,
) -> Result<HeadlessFrame, Error> {
    windows::render_headless(width, height, scale, erase_mountable(page))
}

/// Renders `page` offscreen using LynxEngine's CPU software windowless renderer and returns the
/// rendered RGBA frame.
///
/// Headless rendering is implemented on macOS and Windows; other platforms return
/// [`Status::Unsupported`]. Check [`HostCapabilities::HEADLESS`] to detect availability.
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn render_headless<M: Mountable>(
    _width: u32,
    _height: u32,
    _scale: f32,
    _page: M,
) -> Result<HeadlessFrame, Error> {
    Err(Error::new(
        Status::Unsupported,
        "headless rendering is not supported on this platform",
    ))
}

/// Exports the standard Android `com.lynx.host.LynxHostRuntime` JNI entry points and invokes
/// `$start` with a cross-platform [`HostApp`] when the Android app initializes.
#[macro_export]
macro_rules! android_main {
    ($start:expr) => {
        #[cfg(target_os = "android")]
        mod __lynx_host_android_jni {
            use super::*;
            use ::std::ffi::c_void;

            #[unsafe(no_mangle)]
            pub unsafe extern "system" fn Java_com_lynx_host_LynxHostRuntime_nativeInit(
                env: *mut c_void,
                _class: *mut c_void,
                runtime_obj: *mut c_void,
            ) {
                unsafe {
                    $crate::android::__jni_runtime::init(env, runtime_obj, $start);
                }
            }

            #[unsafe(no_mangle)]
            pub extern "system" fn Java_com_lynx_host_LynxHostRuntime_nativeAttachWindow(
                _env: *mut c_void,
                _class: *mut c_void,
                window_id: i64,
                host_token: i64,
            ) -> u8 {
                $crate::android::__jni_runtime::attach_window(window_id, host_token)
            }

            #[unsafe(no_mangle)]
            pub extern "system" fn Java_com_lynx_host_LynxHostRuntime_nativeDetachWindow(
                _env: *mut c_void,
                _class: *mut c_void,
                window_id: i64,
            ) {
                $crate::android::__jni_runtime::detach_window(window_id);
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use lynx_renderer::mock::MockHost;
    use lynx_renderer::{Context, Dispatcher, Event, Handler, Renderer};

    #[derive(Clone, Copy)]
    struct TestPage {
        tag: &'static str,
        fail: bool,
    }

    struct NoopHandler;

    impl Handler for NoopHandler {
        fn on_event(&mut self, _ctx: &mut Context, _event: Event<'_>) -> Result<(), Error> {
            Ok(())
        }
    }

    impl Mountable for TestPage {
        type Handler = NoopHandler;

        fn mount(self, api: &RendererApi, host: HostId) -> Result<Renderer<Self::Handler>, Error> {
            if self.fail {
                return Err(Error::new(Status::HostError, "synthetic mount failure"));
            }
            let tag = self.tag;
            api.create_renderer(host, move |ctx, _dispatcher: Dispatcher<NoopHandler>| {
                let root = ctx.root();
                let node = ctx.create_element(tag)?;
                ctx.append_child(root, node)?;
                ctx.flush()?;
                Ok(NoopHandler)
            })
        }

        fn try_clone(&self) -> Option<Self> {
            Some(*self)
        }
    }

    #[test]
    fn failed_replace_rolls_back_to_previous_cloneable_page() {
        let mock = MockHost::new();
        let api = MockHost::api();
        let mut host = Host::from_api(api, mock.id());

        host.mount(TestPage {
            tag: "first-page",
            fail: false,
        })
        .expect("initial mount");
        let snapshot = mock.snapshot().expect("snapshot");
        assert_eq!(snapshot.children[0].tag.as_deref(), Some("first-page"));

        let err = host
            .mount(TestPage {
                tag: "unused",
                fail: true,
            })
            .expect_err("failing page must be rejected");
        assert_eq!(err.status, Status::HostError);

        let snapshot = mock.snapshot().expect("snapshot after rollback");
        assert_eq!(
            snapshot.children[0].tag.as_deref(),
            Some("first-page"),
            "previous page must be restored after a failed replace"
        );

        host.mount(TestPage {
            tag: "second-page",
            fail: false,
        })
        .expect("replacement mount");
        let snapshot = mock.snapshot().expect("snapshot after replace");
        assert_eq!(snapshot.children[0].tag.as_deref(), Some("second-page"));
        host.unmount().expect("unmount");
    }

    #[derive(Default)]
    struct FakeBackend {
        capabilities: HostCapabilities,
        opened: Mutex<Vec<WindowConfig>>,
    }

    impl HostBackend for FakeBackend {
        fn capabilities(&self) -> HostCapabilities {
            self.capabilities
        }

        fn open(&self, _id: u64, config: WindowConfig, _page: Page) -> Result<(), Error> {
            self.opened.lock().unwrap().push(config);
            Ok(())
        }

        fn replace(&self, _id: u64, _page: Page) -> Result<(), Error> {
            Ok(())
        }

        fn close(&self, _id: u64) {}
    }

    #[test]
    fn host_app_rejects_unsupported_presentation_via_capabilities() {
        let app = HostApp::from_backend(Arc::new(FakeBackend {
            capabilities: HostCapabilities::WINDOW,
            ..Default::default()
        }));
        assert!(app.capabilities().contains(HostCapabilities::WINDOW));
        assert!(!app.capabilities().contains(HostCapabilities::SHEET));

        let ok = app
            .open(
                WindowConfig::default(),
                TestPage {
                    tag: "ok",
                    fail: false,
                },
            )
            .expect("window presentation supported");
        assert!(ok.capabilities().contains(HostCapabilities::WINDOW));

        let err = app
            .open(
                WindowConfig::default().with_presentation(WindowPresentation::Sheet),
                TestPage {
                    tag: "nope",
                    fail: false,
                },
            )
            .err()
            .expect("sheet must be rejected up front");
        assert_eq!(err.status, Status::Unsupported);
    }

    #[test]
    fn overlay_config_defaults_and_capabilities() {
        let caps = HostCapabilities::WINDOW
            .union(HostCapabilities::TRANSPARENT)
            .union(HostCapabilities::OVERLAY)
            .union(HostCapabilities::NON_ACTIVATING);
        assert!(caps.contains(HostCapabilities::WINDOW));
        assert!(caps.contains(HostCapabilities::TRANSPARENT));
        assert!(caps.contains(HostCapabilities::OVERLAY));
        assert!(caps.contains(HostCapabilities::NON_ACTIVATING));
        assert!(!caps.contains(HostCapabilities::HEADLESS));

        let default_anchor = OverlayAnchor::default();
        assert_eq!(default_anchor.point, ScreenAnchor::Bottom);
        assert_eq!(default_anchor.offset_x, 0.0);
        assert_eq!(default_anchor.offset_y, 48.0);

        let default_cfg = WindowConfig::default();
        assert!(default_cfg.decorations);
        assert!(!default_cfg.transparent);
        assert!(default_cfg.focusable);
        assert_eq!(default_cfg.presentation, WindowPresentation::Window);
        assert_eq!(OverlayConfig::default().anchor, default_anchor);
        assert!(caps.supports_presentation(WindowPresentation::Overlay(Default::default())));
    }

    #[test]
    fn overlay_settings_follow_the_presentation() {
        let backend = Arc::new(FakeBackend {
            capabilities: HostCapabilities::WINDOW
                .union(HostCapabilities::OVERLAY)
                .union(HostCapabilities::DIALOG)
                .union(HostCapabilities::SHEET),
            ..Default::default()
        });
        let app = HostApp::from_backend(backend.clone());
        let page = || TestPage {
            tag: "test",
            fail: false,
        };
        let overlay = WindowPresentation::Overlay(OverlayConfig {
            anchor: OverlayAnchor::new(ScreenAnchor::TopRight, 24.0, 16.0),
        });
        let cfg = WindowConfig::default()
            .with_presentation(overlay)
            .with_decorations(false)
            .with_transparent(true)
            .with_focusable(false);
        for kind in [
            overlay,
            WindowPresentation::Window,
            WindowPresentation::Dialog,
            WindowPresentation::Sheet,
        ] {
            app.open(cfg.clone().with_presentation(kind), page())
                .unwrap();
            let opened = backend.opened.lock().unwrap();
            let actual = opened.last().unwrap();
            assert_eq!(actual.presentation, kind);
            assert!(!actual.decorations && actual.transparent && !actual.focusable);
        }

        let ordinary = HostApp::from_backend(Arc::new(FakeBackend {
            capabilities: HostCapabilities::WINDOW,
            ..Default::default()
        }));
        assert_eq!(
            ordinary.open(cfg, page()).err().unwrap().status,
            Status::Unsupported
        );
    }

    #[test]
    fn overlay_anchor_resolves_all_nine_grid_points() {
        // Work area: (100, 50) size 1000x800; window size: 200x100; offset: (20, 30)
        let cases = [
            (ScreenAnchor::TopLeft, (120.0, 80.0)),
            (ScreenAnchor::Top, (520.0, 80.0)),
            (ScreenAnchor::TopRight, (880.0, 80.0)),
            (ScreenAnchor::Left, (120.0, 430.0)),
            (ScreenAnchor::Center, (520.0, 430.0)),
            (ScreenAnchor::Right, (880.0, 430.0)),
            (ScreenAnchor::BottomLeft, (120.0, 720.0)),
            (ScreenAnchor::Bottom, (520.0, 720.0)),
            (ScreenAnchor::BottomRight, (880.0, 720.0)),
        ];
        for (point, expected) in cases {
            let anchor = OverlayAnchor::new(point, 20.0, 30.0);
            assert_eq!(
                anchor.resolve_top_left(100.0, 50.0, 1000.0, 800.0, 200.0, 100.0),
                expected,
                "anchor {point:?}"
            );
        }
    }

    #[test]
    fn window_handle_set_visible_and_resize_defaults_and_validation() {
        let app = HostApp::from_backend(Arc::new(FakeBackend {
            capabilities: HostCapabilities::WINDOW,
            ..Default::default()
        }));
        let handle = app
            .open(
                WindowConfig::default(),
                TestPage {
                    tag: "ok",
                    fail: false,
                },
            )
            .expect("open window");

        assert_eq!(
            handle
                .set_visible(false)
                .expect_err("default unsupported")
                .status,
            Status::Unsupported
        );
        assert_eq!(
            handle
                .resize(420.0, 104.0)
                .expect_err("default unsupported")
                .status,
            Status::Unsupported
        );
        for (w, h) in [
            (0.0, 100.0),
            (100.0, -5.0),
            (f64::NAN, 100.0),
            (100.0, f64::INFINITY),
        ] {
            assert_eq!(
                handle
                    .resize(w, h)
                    .expect_err("invalid size rejected")
                    .status,
                Status::InvalidArgument
            );
        }
    }

    struct RecordingBackend {
        events: Mutex<Vec<(u64, String)>>,
    }

    impl HostBackend for RecordingBackend {
        fn capabilities(&self) -> HostCapabilities {
            HostCapabilities::WINDOW
        }

        fn open(&self, _id: u64, _config: WindowConfig, _page: Page) -> Result<(), Error> {
            Ok(())
        }

        fn replace(&self, _id: u64, _page: Page) -> Result<(), Error> {
            Ok(())
        }

        fn close(&self, _id: u64) {}

        fn set_visible(&self, id: u64, visible: bool) -> Result<(), Error> {
            self.events
                .lock()
                .expect("lock events")
                .push((id, format!("visible:{visible}")));
            Ok(())
        }

        fn resize(&self, id: u64, width: f64, height: f64) -> Result<(), Error> {
            self.events
                .lock()
                .expect("lock events")
                .push((id, format!("resize:{width}x{height}")));
            Ok(())
        }
    }

    #[test]
    fn window_handle_forwards_set_visible_and_resize_to_backend() {
        let backend = Arc::new(RecordingBackend {
            events: Mutex::new(Vec::new()),
        });
        let app = HostApp::from_backend(backend.clone());
        let handle = app
            .open(
                WindowConfig::default(),
                TestPage {
                    tag: "ok",
                    fail: false,
                },
            )
            .expect("open window");

        handle.set_visible(false).expect("hide");
        handle.resize(420.0, 152.0).expect("resize");
        handle.set_visible(true).expect("show");

        let events = backend.events.lock().expect("lock events");
        assert_eq!(
            *events,
            vec![
                (handle.id(), "visible:false".to_owned()),
                (handle.id(), "resize:420x152".to_owned()),
                (handle.id(), "visible:true".to_owned()),
            ]
        );
    }

    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    #[test]
    fn lynx_view_builder_composes_configurators_and_retains_resources() {
        use std::sync::atomic::{AtomicBool, Ordering};

        struct DropFlag(Arc<AtomicBool>);
        impl Drop for DropFlag {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }

        let order = Arc::new(Mutex::new(Vec::<&'static str>::new()));
        let dropped = Arc::new(AtomicBool::new(false));

        let order_a = Arc::clone(&order);
        let dropped_a = Arc::clone(&dropped);
        let order_b = Arc::clone(&order);

        let config = WindowConfig::default()
            .with_lynx_view_configurator(move |builder| {
                assert!(!builder.as_raw().is_null());
                builder.retain_until_view_destroyed(DropFlag(Arc::clone(&dropped_a)));
                order_a.lock().unwrap().push("first");
                Ok(())
            })
            .with_lynx_view_configurator(move |_builder| {
                order_b.lock().unwrap().push("second");
                Ok(())
            });

        let mut retained = Vec::new();
        let mut fake_builder = 0u8;
        {
            let mut builder = unsafe {
                LynxViewBuilder::from_raw_parts(
                    (&mut fake_builder as *mut u8).cast(),
                    &mut retained,
                )
            };
            let configure = config.configure_lynx_view.as_ref().expect("configurator");
            configure(&mut builder).expect("configure ok");
        }

        assert_eq!(*order.lock().unwrap(), vec!["first", "second"]);
        assert!(!dropped.load(Ordering::SeqCst));
        drop(retained);
        assert!(dropped.load(Ordering::SeqCst));
    }

    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    #[test]
    fn lynx_view_builder_short_circuits_on_configurator_error() {
        let second_ran = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let second_flag = Arc::clone(&second_ran);
        let config = WindowConfig::default()
            .with_lynx_view_configurator(|_| Err(Error::new(Status::InvalidArgument, "bad tag")))
            .with_lynx_view_configurator(move |_| {
                second_flag.store(true, Ordering::SeqCst);
                Ok(())
            });

        let mut retained = Vec::new();
        let mut fake_builder = 0u8;
        let mut builder = unsafe {
            LynxViewBuilder::from_raw_parts((&mut fake_builder as *mut u8).cast(), &mut retained)
        };
        let err = (config.configure_lynx_view.as_ref().unwrap())(&mut builder)
            .expect_err("first configurator should fail");
        assert_eq!(err.status, Status::InvalidArgument);
        assert!(!second_ran.load(Ordering::SeqCst));
    }
}
