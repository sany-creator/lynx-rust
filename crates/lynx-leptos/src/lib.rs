//! Fine-grained Leptos (`reactive_graph`) renderer backend built directly on `lynx-renderer`.
//!
//! Powered by upstream `reactive_graph` (Signals, Memos, Effects, Owners, Context) and
//! `lynx-dom` / `lynx-renderer`:
//! - Fine-grained updates without a Virtual DOM: mutating a signal updates only the affected
//!   text, style, class, attribute, or control-flow slot directly via `lynx_renderer::Context`.
//! - Leptos 0.8 builder syntax (`use lynx_leptos::{ev, html::*, prelude::*};`):
//!   `div().class(...).style(...).on(ev::click, ...).child((...))`, `Option`, `Either`,
//!   `.into_any()`, `show`, `for_each` / `keyed`.
//! - Concrete non-generic view runtime: avoids `<R: Renderer>` monomorphization across the view
//!   tree while keeping `Renderer<LeptosHandler>` `Send + Sync`.

#![forbid(unsafe_code)]

pub mod attr;
pub mod ev;
pub mod html;
pub mod runtime;
pub mod view;

pub use either_of::{self as either, Either, EitherOf3, EitherOf4};
pub use reactive_graph as reactive;

/// Provide and access data along the reactive owner tree (`provide_context` / `use_context`).
pub mod context {
    pub use reactive_graph::owner::{provide_context, use_context};
}

pub use ev::{EventDescriptor, LynxEvent, event_target_value};
#[cfg(not(target_arch = "wasm32"))]
pub use runtime::{LeptosApp, mount, mount_with_options};
pub use runtime::{LeptosHandler, LynxBridge, MountOptions, use_lynx_bridge};
pub use view::{AnyView, IntoAny, IntoView, for_each, keyed, show, show_when};

#[cfg(all(not(target_arch = "wasm32"), feature = "host"))]
pub use lynx_host::{
    Host, HostApp, OverlayAnchor, OverlayConfig, ScreenAnchor, WindowConfig, WindowHandle,
    WindowPresentation,
};

/// Launches a desktop window running `root_view` with the default [`WindowConfig`].
#[cfg(all(not(target_arch = "wasm32"), feature = "host"))]
pub fn launch<F, V>(root_view: F) -> !
where
    F: Fn() -> V + Send + Clone + 'static,
    V: IntoView,
{
    launch_with_config(WindowConfig::default(), LeptosApp::new(root_view))
}

/// Launches a desktop window running `app` with an explicit [`WindowConfig`].
#[cfg(all(not(target_arch = "wasm32"), feature = "host"))]
pub fn launch_with_config<F, V>(config: WindowConfig, app: LeptosApp<F>) -> !
where
    F: Fn() -> V + Send + Clone + 'static,
    V: IntoView,
{
    lynx_host::run_window(config, app)
}

#[doc(hidden)]
pub mod __private {
    pub use crate::runtime::mount_handler;
    pub use lynx_renderer;
}

/// Exports native C entry points (on non-wasm targets) or `lynx_wasm_*` guest entry points
/// (on `wasm32`) for a Leptos root view without exposing any FFI or `unsafe` code to the app crate.
///
/// # Examples
///
/// Default entry points (`lynx_leptos_mount` / `lynx_leptos_destroy` on native, `lynx_wasm_*` on wasm32):
/// ```ignore
/// lynx_leptos::export!(app::root);
/// ```
///
/// With custom [`MountOptions`] (e.g. precompiled Lynx CSS fragments):
/// ```ignore
/// lynx_leptos::export!(app::root, options = app::mount_options());
/// ```
///
/// Custom native symbol names (for hosting multiple apps in one dynamic library):
/// ```ignore
/// lynx_leptos::export!(app::root, mount = my_app_mount, destroy = my_app_destroy);
/// ```
#[macro_export]
macro_rules! export {
    ($($args:tt)*) => {
        $crate::__private::lynx_renderer::__export_dsl!(
            $crate::__private::mount_handler,
            $crate::MountOptions::default(),
            lynx_leptos_mount,
            lynx_leptos_destroy;
            $($args)*
        );
    };
}

pub mod prelude {
    pub use crate::attr::{IntoAttrValue, IntoClass, IntoStyle};
    pub use crate::context::{provide_context, use_context};
    pub use crate::either::{Either, EitherOf3, EitherOf4};
    pub use crate::ev::{EventDescriptor, LynxEvent, event_target_value};
    #[cfg(not(target_arch = "wasm32"))]
    pub use crate::runtime::{LeptosApp, mount, mount_with_options};
    pub use crate::runtime::{LeptosHandler, LynxBridge, MountOptions, use_lynx_bridge};
    pub use crate::view::{AnyView, IntoAny, IntoView, for_each, keyed, show, show_when};
    #[cfg(all(not(target_arch = "wasm32"), feature = "host"))]
    pub use crate::{WindowConfig, launch, launch_with_config};
    pub use reactive_graph::prelude::*;
    pub use reactive_graph::{
        computed::*,
        effect::*,
        graph::untrack,
        owner::*,
        signal::*,
        wrappers::{read::*, write::*},
    };
}
