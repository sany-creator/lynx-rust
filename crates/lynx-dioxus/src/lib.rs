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

mod events;
mod mutations;
mod runtime;

pub use dioxus_hooks;
pub use dioxus_html;
pub use dioxus_html as dioxus_elements;
pub use events::LynxEventData;
#[cfg(feature = "desktop")]
pub use lynx_desktop::WindowConfig;
pub use runtime::{
    DioxusHandler, LynxBridge, MountOptions, mount, mount_with_options, use_lynx_bridge,
};

/// Launches a Dioxus root component in a native desktop window (macOS Clay) directly from
/// `fn main()` without any external Swift/Objective-C shell.
#[cfg(feature = "desktop")]
pub fn launch(root_component: fn() -> dioxus_core::Element) -> ! {
    launch_with_config(
        root_component,
        WindowConfig::default().with_title("Dioxus × Lynx"),
        MountOptions::default(),
    )
}

/// Launches a Dioxus root component in a native desktop window with custom [`WindowConfig`]
/// and [`MountOptions`].
#[cfg(feature = "desktop")]
pub fn launch_with_config(
    root_component: fn() -> dioxus_core::Element,
    window: WindowConfig,
    options: MountOptions,
) -> ! {
    lynx_desktop::run(window, move |api, host| {
        mount_with_options(api, host, root_component, options)
    })
}

#[doc(hidden)]
pub mod __private {
    pub use lynx_renderer::{HostId, Renderer, RendererApi, sys};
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
    pub use crate::events::LynxEventData;
    pub use crate::runtime::{
        DioxusHandler, LynxBridge, MountOptions, mount, mount_with_options, use_lynx_bridge,
    };
    #[cfg(feature = "desktop")]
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
