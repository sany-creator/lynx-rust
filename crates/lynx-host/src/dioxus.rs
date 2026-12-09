//! Declarative Dioxus [`Window`] component backed by [`HostApp::open`] / [`WindowHandle::close`].
//!
//! Renders an independent OS window (macOS `NSWindow`) or Android `LynxHostActivity` whenever the
//! `<Window>` component is mounted, automatically closing it on unmount and forwarding OS-driven
//! close events (macOS close button / Android Back) back to `onclose`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use lynx_dioxus::prelude::*;
use lynx_renderer::Mountable;

use crate::{
    BoxedMountable, HostApp, WindowConfig, WindowHandle, WindowPresentation, erase_mountable,
};

static NEXT_CONTENT_ID: AtomicU64 = AtomicU64::new(1);

/// Mountable page content passed to [`Window`].
///
/// Wraps a factory producing any [`Mountable`] (such as `DioxusApp` or `WasmApp`) while
/// implementing `Clone + PartialEq` for Dioxus component props.
#[derive(Clone)]
pub struct WindowContent {
    id: u64,
    factory: Arc<dyn Fn() -> BoxedMountable + Send + Sync>,
}

impl WindowContent {
    pub fn new<M, F>(factory: F) -> Self
    where
        M: Mountable,
        F: Fn() -> M + Send + Sync + 'static,
    {
        Self {
            id: NEXT_CONTENT_ID.fetch_add(1, Ordering::Relaxed),
            factory: Arc::new(move || erase_mountable(factory())),
        }
    }

    pub(crate) fn build(&self) -> BoxedMountable {
        (self.factory)()
    }
}

impl PartialEq for WindowContent {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

/// Injects [`HostApp`] into a [`DioxusApp`]'s root context so any descendant component can use
/// [`Window`] or [`use_host_app`].
pub fn with_host_app(app: &HostApp, dioxus_app: DioxusApp) -> DioxusApp {
    dioxus_app.with_context(app.clone())
}

/// Hook returning the current [`HostApp`] from Dioxus root context.
pub fn use_host_app() -> HostApp {
    use_context::<HostApp>()
}

/// Declarative multi-window / multi-activity component.
///
/// - Mounting `<Window>` calls `HostApp::open(config, content)`.
/// - Updating `content` hot-replaces the page inside the same window/activity via
///   [`WindowHandle::replace`].
/// - Unmounting `<Window>` calls [`WindowHandle::close`].
/// - External close (macOS red close button / Android Back) invokes `onclose` on the parent
///   renderer's TASM thread.
#[component]
pub fn Window(
    #[props(default = "Lynx Window".to_owned())] title: String,
    #[props(default = 360.0)] width: f64,
    #[props(default = 520.0)] height: f64,
    #[props(default)] presentation: WindowPresentation,
    #[props(default)] background_color: Option<u32>,
    #[props(default)] onclose: Option<EventHandler<()>>,
    content: WindowContent,
) -> Element {
    let app = use_host_app();
    let bridge = use_lynx_bridge();
    let handle_slot = use_hook(|| {
        struct WindowSlot {
            handle: std::cell::RefCell<Option<WindowHandle>>,
            unmounted: Arc<AtomicBool>,
        }
        impl Drop for WindowSlot {
            fn drop(&mut self) {
                self.unmounted.store(true, Ordering::Release);
                if let Some(win) = self.handle.borrow_mut().take() {
                    win.close();
                }
            }
        }
        std::rc::Rc::new(WindowSlot {
            handle: std::cell::RefCell::new(None),
            unmounted: Arc::new(AtomicBool::new(false)),
        })
    });
    let mounted_content_id = use_hook(|| std::rc::Rc::new(std::cell::Cell::new(0u64)));
    let closed_signal = use_signal_sync(|| false);

    use_effect(move || {
        if closed_signal() {
            if let Some(handler) = &onclose {
                handler.call(());
            }
        }
    });

    // Open once on first render; if `content` identity changes later, hot-replace in place.
    let current_id = content.id;
    if handle_slot.handle.borrow().is_none() {
        let mut cfg = WindowConfig::default()
            .with_title(title)
            .with_size(width, height)
            .with_presentation(presentation);
        if let Some(bg) = background_color {
            cfg = cfg.with_background_color(bg);
        }
        let flag = Arc::clone(&handle_slot.unmounted);
        let bridge_cb = bridge.clone();
        cfg = cfg.with_on_close(move || {
            if !flag.load(Ordering::Acquire) {
                let mut sig = closed_signal;
                sig.set(true);
                let _ = bridge_cb.schedule_render();
            }
        });
        if let Ok(win) = app.open_erased(cfg, content.build()) {
            *handle_slot.handle.borrow_mut() = Some(win);
            mounted_content_id.set(current_id);
        }
    } else if mounted_content_id.get() != current_id {
        if let Some(win) = handle_slot.handle.borrow().as_ref() {
            let _ = win.backend.replace(win.id, content.build());
            mounted_content_id.set(current_id);
        }
    }

    rsx! {}
}
