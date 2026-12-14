//! Cross-platform host runtime for `lynx-renderer` (macOS/Linux desktop + Android).
//!
//! Unifies PC windows (`NSWindow` on macOS, `winit` + `softbuffer` on Linux, backed by Clay
//! `LynxView`) and mobile activities (`LynxHostActivity` + Android `LynxView`) behind one
//! platform-independent API:
//! - [`HostApp::open`]: opens a window/activity and mounts any [`Mountable`] page
//!   (static `DioxusApp`, dynamic `WasmApp`, or a raw mount closure).
//! - [`WindowHandle::replace`] / [`WindowHandle::close`]: hot-replaces the page inside the same
//!   window/activity or closes it.
//! - [`Host::attach`]: attaches directly to an externally managed `LynxView` (`host_token`) when
//!   embedding into an existing native app.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lynx_renderer::{Error, Handler, HostId, Mountable, Renderer, RendererApi};

#[cfg(target_os = "android")]
pub mod android;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod linux_egl;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod resource_fetcher;

pub(crate) trait ErasedRenderer: Send + Sync {
    fn destroy_boxed(self: Box<Self>) -> Result<(), Error>;
}

impl<H: Handler> ErasedRenderer for Renderer<H> {
    fn destroy_boxed(self: Box<Self>) -> Result<(), Error> {
        (*self).destroy()
    }
}

pub(crate) type BoxedMountable = Box<
    dyn FnOnce(&RendererApi, HostId) -> Result<Box<dyn ErasedRenderer>, Error> + Send + 'static,
>;

pub(crate) fn erase_mountable<M: Mountable>(page: M) -> BoxedMountable {
    Box::new(move |api, host| {
        let renderer = page.mount(api, host)?;
        Ok(Box::new(renderer) as Box<dyn ErasedRenderer>)
    })
}

pub(crate) type SnapshotCallback = Box<dyn FnOnce(Result<String, Error>) + Send + 'static>;

pub(crate) trait PlatformApp: Send + Sync {
    fn open(&self, id: u64, config: WindowConfig, page: BoxedMountable) -> Result<(), Error>;
    fn replace(&self, id: u64, page: BoxedMountable) -> Result<(), Error>;
    fn close(&self, id: u64);
    fn take_snapshot_png(
        &self,
        _id: u64,
        _max_width: usize,
        _max_height: usize,
        callback: SnapshotCallback,
    ) {
        callback(Err(Error::new(
            lynx_renderer::Status::Unsupported,
            "take_snapshot_png is not supported on this platform",
        )));
    }
}

/// Cross-platform presentation style for [`WindowConfig`].
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum WindowPresentation {
    /// Standard top-level OS window (PC) or full-screen `Activity` (Android).
    #[default]
    Window,
    /// System modal dialog (macOS floating dialog window, Android system `Dialog`).
    Dialog,
    /// System sheet (macOS attached sheet, Android bottom-anchored system `Dialog`).
    Sheet,
}

/// Cross-platform window / activity configuration for [`HostApp::open`].
#[derive(Clone)]
pub struct WindowConfig {
    pub title: String,
    pub width: f64,
    pub height: f64,
    /// Optional minimum content size `(width, height)` in logical pixels (desktop only).
    pub min_size: Option<(f64, f64)>,
    /// Optional maximum content size `(width, height)` in logical pixels (desktop only).
    pub max_size: Option<(f64, f64)>,
    /// Whether top-level windows can be resized by the user (desktop only; defaults to `true`).
    pub resizable: bool,
    /// Presentation style (`Window`, `Dialog`, or `Sheet`).
    pub presentation: WindowPresentation,
    /// Optional ARGB background color (e.g. `0xFF1C191C`). Applied to Android `LynxView` and
    /// desktop windows where supported.
    pub background_color: Option<u32>,
    /// Optional explicit path to `libLynx.dylib` (macOS) or `liblynx.so` (Linux).
    pub lynx_dylib_path: Option<PathBuf>,
    /// Optional explicit path to `icudtl.dat` (desktop).
    pub icu_data_path: Option<PathBuf>,
    /// Optional callback invoked when the window / activity is closed (e.g. macOS close button
    /// or Android Back navigation).
    pub on_close: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl std::fmt::Debug for WindowConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowConfig")
            .field("title", &self.title)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("min_size", &self.min_size)
            .field("max_size", &self.max_size)
            .field("resizable", &self.resizable)
            .field("presentation", &self.presentation)
            .field("background_color", &self.background_color)
            .field("lynx_dylib_path", &self.lynx_dylib_path)
            .field("icu_data_path", &self.icu_data_path)
            .field("on_close", &self.on_close.is_some())
            .finish()
    }
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            title: "Lynx Host".to_owned(),
            width: 460.0,
            height: 760.0,
            min_size: None,
            max_size: None,
            resizable: true,
            presentation: WindowPresentation::Window,
            background_color: None,
            lynx_dylib_path: None,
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
}

/// Cross-platform host bound 1:1 to a single `LynxView` (`Send + Sync`).
///
/// Owns the currently mounted renderer (static Dioxus, dynamic Wasm, or raw handler),
/// cleanly replacing it on subsequent [`Self::mount`] calls and destroying it on [`Drop`].
pub struct Host {
    api: RendererApi,
    id: HostId,
    active: Option<Box<dyn ErasedRenderer>>,
}

impl Host {
    /// Wraps an explicit `(RendererApi, HostId)` pair (works on all platforms and `MockHost`).
    pub const fn from_api(api: RendererApi, id: HostId) -> Self {
        Self {
            api,
            id,
            active: None,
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
    pub fn mount<M: Mountable>(&mut self, page: M) -> Result<(), Error> {
        self.mount_erased(erase_mountable(page))
    }

    pub(crate) fn mount_erased(&mut self, page: BoxedMountable) -> Result<(), Error> {
        self.unmount()?;
        let renderer = page(&self.api, self.id)?;
        self.active = Some(renderer);
        Ok(())
    }

    /// Unmounts the currently active renderer, if any.
    pub fn unmount(&mut self) -> Result<(), Error> {
        if let Some(active) = self.active.take() {
            active.destroy_boxed()?;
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
        not(any(target_os = "macos", target_os = "linux", target_os = "android")),
        allow(dead_code)
    )]
    pub(crate) fn new(backend: Arc<dyn PlatformApp>) -> Self {
        Self {
            backend,
            next_window_id: Arc::new(AtomicU64::new(1)),
        }
    }

    /// Opens a new window (PC) or activity (Android) and mounts `page` into its `LynxView`.
    pub fn open<M: Mountable>(&self, config: WindowConfig, page: M) -> Result<WindowHandle, Error> {
        self.open_erased(config, erase_mountable(page))
    }

    pub(crate) fn open_erased(
        &self,
        config: WindowConfig,
        page: BoxedMountable,
    ) -> Result<WindowHandle, Error> {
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

    /// Hot-replaces the page inside this window/activity without recreating the native container.
    pub fn replace<M: Mountable>(&self, page: M) -> Result<(), Error> {
        self.backend.replace(self.id, erase_mountable(page))
    }

    /// Closes this window (PC) or finishes this activity (Android).
    pub fn close(&self) {
        self.backend.close(self.id);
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

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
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

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn run_window<M: Mountable>(_config: WindowConfig, _page: M) -> ! {
    panic!("lynx_host::run_window is supported on macOS and Linux desktop only")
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
