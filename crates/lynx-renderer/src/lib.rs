//! Safe, framework-agnostic, zero-shadow-DOM Rust bindings over the Lynx
//! Native Renderer C ABI (`include/lynx_renderer.h`) and its flat `wasm32` guest ABI.

#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(not(target_arch = "wasm32"))]
pub mod mock;
#[cfg(not(target_arch = "wasm32"))]
mod query;
#[cfg(not(target_arch = "wasm32"))]
mod renderer;
mod types;
pub mod wasm_abi;
#[cfg(target_arch = "wasm32")]
mod wasm_guest;

pub use lynx_renderer_sys as sys;
#[cfg(not(target_arch = "wasm32"))]
pub use query::{ElementIdentity, ElementPositionInfo, ElementQuery};
#[cfg(not(target_arch = "wasm32"))]
pub use renderer::{
    __native_export, Context, Dispatcher, Handler, Mountable, Renderer, RendererApi,
};
pub use types::{
    Capabilities, DomEvent, Error, Event, EventPhase, Extension, HostId, InvokeResult,
    ListenerFlags, ListenerId, NodeRelation, OwnedValue, Payload, SignId, Status, StyleSheetId,
    Value,
};
#[cfg(target_arch = "wasm32")]
pub use wasm_guest::{
    __wasm_runtime, Context, Dispatcher, ElementPositionInfo, ElementQuery, Handler,
};

/// Exports native C entry points (on non-wasm targets) and `lynx_wasm_*` guest entry points
/// (on `wasm32`) for a [`Handler`] initializer without exposing FFI or `unsafe` boilerplate
/// to application or DSL crates.
///
/// The initializer expression must evaluate to a closure implementing
/// `FnOnce(&mut Context, Dispatcher<H>) -> Result<H, Error> + Send + 'static` on native targets
/// and `FnOnce(&mut Context, Dispatcher<H>) -> Result<H, Error>` on `wasm32`.
///
/// # Examples
///
/// Default entry points (`lynx_renderer_mount` / `lynx_renderer_destroy` on native, `lynx_wasm_*`
/// on `wasm32`):
/// ```ignore
/// lynx_renderer::export_handler!(|ctx, dispatcher| {
///     mount_my_handler(ctx, dispatcher)
/// });
/// ```
///
/// Custom native symbol names (for hosting multiple apps in one dynamic library):
/// ```ignore
/// lynx_renderer::export_handler!(
///     mount = my_app_mount,
///     destroy = my_app_destroy,
///     |ctx, dispatcher| mount_my_handler(ctx, dispatcher)
/// );
/// ```
#[macro_export]
macro_rules! export_handler {
    ($init:expr $(,)?) => {
        $crate::export_handler!(
            mount = lynx_renderer_mount,
            destroy = lynx_renderer_destroy,
            $init
        );
    };
    (mount = $mount_sym:ident, destroy = $destroy_sym:ident, $init:expr $(,)?) => {
        #[cfg(not(target_arch = "wasm32"))]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $mount_sym(
            host_token: u64,
            get_api: $crate::sys::LynxRendererGetApiFn,
        ) -> *mut ::std::ffi::c_void {
            unsafe {
                $crate::__native_export::mount(stringify!($mount_sym), host_token, get_api, $init)
            }
        }

        #[cfg(not(target_arch = "wasm32"))]
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $destroy_sym(renderer_ptr: *mut ::std::ffi::c_void) {
            unsafe { $crate::__native_export::destroy(renderer_ptr) }
        }

        #[cfg(target_arch = "wasm32")]
        #[allow(unsafe_code)]
        const _: () = {
            $crate::export_wasm_guest!($init);
        };
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __export_dsl {
    (
        $mount_fn:path,
        $default_options:expr,
        $default_mount:ident,
        $default_destroy:ident;
        $app:path $(,)?
    ) => {
        $crate::export_handler!(
            mount = $default_mount,
            destroy = $default_destroy,
            move |ctx, dispatcher| $mount_fn(ctx, dispatcher, $app, $default_options)
        );
    };
    (
        $mount_fn:path,
        $default_options:expr,
        $default_mount:ident,
        $default_destroy:ident;
        $app:path,
        options = $options:expr $(,)?
    ) => {
        $crate::export_handler!(
            mount = $default_mount,
            destroy = $default_destroy,
            move |ctx, dispatcher| $mount_fn(ctx, dispatcher, $app, $options)
        );
    };
    (
        $mount_fn:path,
        $default_options:expr,
        $default_mount:ident,
        $default_destroy:ident;
        $app:path,
        mount = $mount_sym:ident,
        destroy = $destroy_sym:ident $(,)?
    ) => {
        $crate::export_handler!(
            mount = $mount_sym,
            destroy = $destroy_sym,
            move |ctx, dispatcher| $mount_fn(ctx, dispatcher, $app, $default_options)
        );
    };
    (
        $mount_fn:path,
        $default_options:expr,
        $default_mount:ident,
        $default_destroy:ident;
        $app:path,
        options = $options:expr,
        mount = $mount_sym:ident,
        destroy = $destroy_sym:ident $(,)?
    ) => {
        $crate::export_handler!(
            mount = $mount_sym,
            destroy = $destroy_sym,
            move |ctx, dispatcher| $mount_fn(ctx, dispatcher, $app, $options)
        );
    };
}
