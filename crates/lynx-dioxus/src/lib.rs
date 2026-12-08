//! Dioxus 0.7 DSL adapter built directly on `lynx-native-renderer` (Model 2).
//!
//! No shadow DOM tree, no intermediate `CommandBatch` serialization, and no per-platform
//! runtime fork: `dioxus_core::WriteMutations` drives `lynx_native_renderer::Context` directly
//! on the host's TASM thread, while `Renderer<DioxusHandler>` stays `Send + Sync`.

#![forbid(unsafe_code)]

mod elements;
mod mutations;
mod runtime;

pub use elements::{LynxEventData, dioxus_elements};
pub use runtime::{
    DioxusHandler, LynxBridge, MountOptions, mount, mount_with_options, use_lynx_bridge,
};

/// Creates a reactive [`dioxus_signals::Signal`] scoped to the current component.
pub fn use_signal<T: 'static>(init: impl FnOnce() -> T) -> dioxus_signals::Signal<T> {
    dioxus_core::use_hook(|| dioxus_signals::Signal::new(init()))
}

/// Creates a thread-safe [`dioxus_signals::SyncSignal`] (`Send + Sync`) scoped to the current
/// component so background threads can mutate it directly before waking the TASM thread.
pub fn use_signal_sync<T: Send + Sync + 'static>(
    init: impl FnOnce() -> T,
) -> dioxus_signals::SyncSignal<T> {
    dioxus_core::use_hook(|| dioxus_signals::Signal::new_maybe_sync(init()))
}

#[doc(hidden)]
pub mod __private {
    pub use lynx_native_renderer::{HostId, Renderer, RendererApi, sys};
}

/// Exports C entry points for hosting a Dioxus root component inside a native shell
/// (macOS Swift / iOS / desktop) without exposing any FFI or `unsafe` code to the app crate.
///
/// # Examples
///
/// Default symbol names (`lynx_dioxus_mount` / `lynx_dioxus_destroy`):
/// ```ignore
/// lynx_dioxus::launch!(app::App);
/// ```
///
/// Custom symbol names (for hosting multiple apps in one dynamic library):
/// ```ignore
/// lynx_dioxus::launch!(app::App, mount = my_app_mount, destroy = my_app_destroy);
/// ```
#[macro_export]
macro_rules! launch {
    ($app:path) => {
        $crate::launch!(
            $app,
            mount = lynx_dioxus_mount,
            destroy = lynx_dioxus_destroy
        );
    };
    ($app:path, mount = $mount_sym:ident, destroy = $destroy_sym:ident $(,)?) => {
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
            match $crate::mount(&api, host, $app) {
                Ok(renderer) => ::std::boxed::Box::into_raw(::std::boxed::Box::new(renderer))
                    .cast::<::std::ffi::c_void>(),
                Err(_) => ::std::ptr::null_mut(),
            }
        }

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
    };
}

pub mod prelude {
    pub use crate::elements::{LynxEventData, dioxus_elements};
    pub use crate::runtime::{
        DioxusHandler, LynxBridge, MountOptions, mount, mount_with_options, use_lynx_bridge,
    };
    pub use crate::{use_signal, use_signal_sync};
    pub use dioxus_core;
    pub use dioxus_core::{
        Element, ElementId, Event, EventHandler, IntoDynNode, ScopeId, consume_context,
        provide_context, schedule_update, spawn, use_hook,
    };
    pub use dioxus_core_macro::rsx;
    pub use dioxus_signals;
    pub use dioxus_signals::*;
}
