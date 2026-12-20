//! Dioxus 0.7 DSL adapter built directly on `lynx-renderer`.
//!
//! Powered by upstream `dioxus-core`, `dioxus-html`, `dioxus-hooks`, and `dioxus-signals`:
//! - Full standard HTML elements, CSS style attribute sugar (`background_color`, `padding_left`,
//!   etc.), `#[component]`, `Props`, and hooks (`use_signal`, `use_memo`, `use_effect`,
//!   `use_future`, `use_resource`, ...).
//! - Standard HTML events (`onclick`, `oninput`, `onscroll`, `onmounted`, ...) backed by
//!   `dioxus_html::HtmlEventConverter`.
//! - No shadow DOM tree, no intermediate `CommandBatch` serialization, and no per-platform
//!   runtime fork: `dioxus_core::WriteMutations` drives `lynx_renderer::Context` directly
//!   on the host's TASM thread, while `Renderer<DioxusHandler>` stays `Send + Sync`.

#![forbid(unsafe_code)]

mod components;
mod events;
mod mutations;
mod runtime;

pub use components::{Modal, ModalPresentation};
pub use dioxus_hooks;
pub use dioxus_html;
pub use dioxus_html as dioxus_elements;
pub use events::LynxEventData;
#[cfg(not(target_arch = "wasm32"))]
pub use runtime::{DioxusApp, mount, mount_with_options};
pub use runtime::{DioxusHandler, LynxBridge, MountOptions, use_lynx_bridge};

#[cfg(all(not(target_arch = "wasm32"), feature = "host"))]
pub use lynx_host::{
    Host, HostApp, OverlayAnchor, OverlayConfig, ScreenAnchor, WindowConfig, WindowHandle,
    WindowPresentation,
};

/// Launches a desktop window running `root` with the default [`WindowConfig`].
#[cfg(all(not(target_arch = "wasm32"), feature = "host"))]
pub fn launch(root: fn() -> dioxus_core::Element) -> ! {
    launch_with_config(WindowConfig::default(), DioxusApp::new(root))
}

/// Launches a desktop window running `app` with an explicit [`WindowConfig`].
#[cfg(all(not(target_arch = "wasm32"), feature = "host"))]
pub fn launch_with_config(config: WindowConfig, app: DioxusApp) -> ! {
    lynx_host::run_window(config, app)
}

#[doc(hidden)]
pub mod __private {
    pub use crate::runtime::mount_handler;
    pub use lynx_renderer;
    #[cfg(not(target_arch = "wasm32"))]
    pub use lynx_renderer::{HostId, Renderer, RendererApi, sys};

    /// Reports a mount failure that occurs behind a C ABI that can only return a null handle.
    pub fn report_mount_error(symbol: &str, err: &lynx_renderer::Error) {
        eprintln!("[lynx-dioxus] export `{symbol}` failed to mount: {err}");
    }
}

/// Exports native C entry points (on non-wasm targets) or `lynx_wasm_*` guest entry points
/// (on `wasm32`) for a Dioxus root component without exposing any FFI or `unsafe` code
/// to the app crate.
///
/// # Examples
///
/// Default entry points (`lynx_dioxus_mount` / `lynx_dioxus_destroy` on native, `lynx_wasm_*` on wasm32):
/// ```ignore
/// lynx_dioxus::export!(app::App);
/// ```
///
/// With custom [`MountOptions`] (e.g. precompiled Lynx CSS fragments):
/// ```ignore
/// lynx_dioxus::export!(app::App, options = app::mount_options());
/// ```
///
/// Custom native symbol names (for hosting multiple apps in one dynamic library):
/// ```ignore
/// lynx_dioxus::export!(app::App, mount = my_app_mount, destroy = my_app_destroy);
/// ```
#[macro_export]
macro_rules! export {
    ($app:path) => {
        $crate::export!(
            $app,
            options = $crate::MountOptions::default(),
            mount = lynx_dioxus_mount,
            destroy = lynx_dioxus_destroy
        );
    };
    ($app:path, options = $options:expr $(,)?) => {
        $crate::export!(
            $app,
            options = $options,
            mount = lynx_dioxus_mount,
            destroy = lynx_dioxus_destroy
        );
    };
    ($app:path, mount = $mount_sym:ident, destroy = $destroy_sym:ident $(,)?) => {
        $crate::export!(
            $app,
            options = $crate::MountOptions::default(),
            mount = $mount_sym,
            destroy = $destroy_sym
        );
    };
    (
        $app:path,
        options = $options:expr,
        mount = $mount_sym:ident,
        destroy = $destroy_sym:ident $(,)?
    ) => {
        #[cfg(not(target_arch = "wasm32"))]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $mount_sym(
            host_token: u64,
            get_api: $crate::__private::sys::LynxRendererGetApiFn,
        ) -> *mut ::std::ffi::c_void {
            let Some(host) = $crate::__private::HostId::new(host_token) else {
                return ::std::ptr::null_mut();
            };
            let Ok(api) = (unsafe { $crate::__private::RendererApi::from_get_api(get_api) }) else {
                return ::std::ptr::null_mut();
            };
            match $crate::mount_with_options(&api, host, $app, $options) {
                Ok(renderer) => ::std::boxed::Box::into_raw(::std::boxed::Box::new(renderer))
                    .cast::<::std::ffi::c_void>(),
                Err(err) => {
                    $crate::__private::report_mount_error(stringify!($mount_sym), &err);
                    ::std::ptr::null_mut()
                }
            }
        }

        #[cfg(not(target_arch = "wasm32"))]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $destroy_sym(renderer_ptr: *mut ::std::ffi::c_void) {
            if renderer_ptr.is_null() {
                return;
            }
            let renderer = unsafe {
                ::std::boxed::Box::from_raw(
                    renderer_ptr.cast::<$crate::__private::Renderer<$crate::DioxusHandler>>(),
                )
            };
            let _ = renderer.destroy();
        }

        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        mod __lynx_dioxus_wasm_exports {
            use super::*;

            $crate::__private::lynx_renderer::export_wasm_guest!(|ctx, dispatcher| {
                $crate::__private::mount_handler(ctx, dispatcher, $app, $options)
            });
        }
    };
}

pub mod prelude {
    pub use crate::components::{Modal, ModalPresentation};
    pub use crate::events::LynxEventData;
    #[cfg(not(target_arch = "wasm32"))]
    pub use crate::runtime::{DioxusApp, mount, mount_with_options};
    pub use crate::runtime::{DioxusHandler, LynxBridge, MountOptions, use_lynx_bridge};
    #[cfg(all(not(target_arch = "wasm32"), feature = "host"))]
    pub use crate::{WindowConfig, launch, launch_with_config};
    pub use dioxus_core;
    pub use dioxus_core::{
        Element, ElementId, Event, EventHandler, IntoDynNode, ScopeId, VNode, VirtualDom,
        consume_context, provide_context, schedule_update, spawn, use_hook,
    };
    pub use dioxus_core_macro::{Props, component, rsx};
    pub use dioxus_hooks::*;
    pub use dioxus_html as dioxus_elements;
    pub use dioxus_html::geometry::PixelsVector2D;
    pub use dioxus_html::{
        FormData, FormEvent, GlobalAttributesExtension, Key, KeyboardData, KeyboardEvent,
        MountedData, MountedEvent, MouseData, MouseEvent, PointerData, PointerEvent,
        ScrollBehavior, ScrollData, ScrollEvent, SvgAttributesExtension, TouchData, TouchEvent,
        events::*, extensions::*,
    };
    pub use dioxus_signals;
    pub use dioxus_signals::*;
}
