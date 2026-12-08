//! Cross-platform host runtime for `lynx-renderer`.
//!
//! Provides the platform host layer that obtains `(RendererApi, HostId)` and mounts any
//! `lynx_renderer::Handler` (static `lynx_dioxus::mount` or dynamic `lynx_wasm_host::mount`):
//! - **macOS desktop** ([`run`]): creates a native Clay `LynxView` window directly from `fn main()`.
//! - **Android** ([`android`]): resolves `liblynx.so`'s `lynx_renderer_get_api` and mounts onto
//!   an Android `LynxView`'s registered `host_token`.

use std::path::PathBuf;

use lynx_renderer::{Error, Handler, HostId, Renderer, RendererApi};

#[cfg(target_os = "android")]
pub mod android;
#[cfg(target_os = "macos")]
mod macos;

/// Type-erased owning handle to any mounted [`Renderer<H>`] (`Send + Sync`).
///
/// Allows multi-mode shells (e.g. Android JNI hosting both static Dioxus and dynamic Wasm pages)
/// to store and destroy any mounted renderer uniformly.
pub struct MountedHost {
    inner: Option<Box<dyn ErasedRenderer>>,
}

trait ErasedRenderer: Send + Sync {
    fn destroy_boxed(self: Box<Self>) -> Result<(), Error>;
}

impl<H: Handler> ErasedRenderer for Renderer<H> {
    fn destroy_boxed(self: Box<Self>) -> Result<(), Error> {
        (*self).destroy()
    }
}

impl MountedHost {
    pub fn new<H: Handler>(renderer: Renderer<H>) -> Self {
        Self {
            inner: Some(Box::new(renderer)),
        }
    }

    pub fn destroy(mut self) -> Result<(), Error> {
        if let Some(inner) = self.inner.take() {
            inner.destroy_boxed()
        } else {
            Ok(())
        }
    }

    /// Transfers ownership into an opaque raw handle (`i64`, non-zero) for FFI / JNI callers.
    pub fn into_raw(self) -> i64 {
        Box::into_raw(Box::new(self)) as usize as i64
    }

    /// Reclaims ownership from a raw handle previously returned by [`Self::into_raw`].
    ///
    /// # Safety
    ///
    /// `raw` must be `0` or a live handle previously produced by [`Self::into_raw`] that has not
    /// already been reclaimed.
    pub unsafe fn from_raw(raw: i64) -> Option<Self> {
        if raw == 0 {
            return None;
        }
        // SAFETY: Caller guarantees `raw` is a valid pointer from `into_raw`.
        Some(unsafe { *Box::from_raw(raw as usize as *mut Self) })
    }
}

/// Window and runtime configuration for desktop [`run`].
#[derive(Clone, Debug)]
pub struct WindowConfig {
    pub title: String,
    pub width: f64,
    pub height: f64,
    /// Optional explicit path to `libLynx.dylib`.
    /// When `None`, `lynx-host` checks `LYNX_DYLIB_PATH`, standard bundle locations,
    /// and workspace `third_party/lynx/out/clay_macos/libLynx.dylib`.
    pub lynx_dylib_path: Option<PathBuf>,
    /// Optional explicit path to `icudtl.dat`.
    /// When `None`, `lynx-host` checks `LYNX_ICU_DATA_PATH` and workspace defaults.
    pub icu_data_path: Option<PathBuf>,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            title: "Lynx Host".to_owned(),
            width: 460.0,
            height: 760.0,
            lynx_dylib_path: None,
            icu_data_path: None,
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
}

/// Starts the native desktop event loop, creates a Clay `LynxView` window, mounts the
/// `lynx-renderer` handler via `mount`, and runs until the window is closed.
#[cfg(target_os = "macos")]
pub fn run<H, F>(config: WindowConfig, mount: F) -> !
where
    H: Handler + 'static,
    F: FnOnce(&RendererApi, HostId) -> Result<Renderer<H>, Error> + 'static,
{
    macos::run(config, mount)
}

#[cfg(not(target_os = "macos"))]
pub fn run<H, F>(_config: WindowConfig, _mount: F) -> !
where
    H: Handler + 'static,
    F: FnOnce(&RendererApi, HostId) -> Result<Renderer<H>, Error> + 'static,
{
    panic!("lynx_host::run is currently supported on macOS desktop only")
}
