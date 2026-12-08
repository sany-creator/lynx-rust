//! Pure-Rust desktop window launcher for `lynx-native-renderer` (macOS Clay).
//!
//! Eliminates the need for an external Swift/Objective-C shell, `bridge.h`, or `swiftc`:
//! applications can launch directly from `fn main()` via `cargo run`.

use std::path::PathBuf;

use lynx_native_renderer::{Error, Handler, HostId, Renderer, RendererApi};

#[cfg(target_os = "macos")]
mod macos;

/// Window and runtime configuration for [`run`].
#[derive(Clone, Debug)]
pub struct WindowConfig {
    pub title: String,
    pub width: f64,
    pub height: f64,
    /// Optional explicit path to `libLynx.dylib`.
    /// When `None`, `lynx-desktop` checks `LYNX_DYLIB_PATH`, standard bundle locations,
    /// and workspace `third_party/lynx/out/clay_macos/libLynx.dylib`.
    pub lynx_dylib_path: Option<PathBuf>,
    /// Optional explicit path to `icudtl.dat`.
    /// When `None`, `lynx-desktop` checks `LYNX_ICU_DATA_PATH` and workspace defaults.
    pub icu_data_path: Option<PathBuf>,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            title: "Lynx Desktop".to_owned(),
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
/// `lynx-native-renderer` handler via `mount`, and runs until the window is closed.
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
    panic!("lynx-desktop currently supports macOS only")
}
