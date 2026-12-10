//! Declarative Dioxus `<Window>` helper built on top of `lynx-host`'s imperative
//! [`HostApp::open`] / [`WindowHandle::replace`] / [`WindowHandle::close`] primitives.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use lynx_dioxus::prelude::*;
use lynx_host::{HostApp, WindowConfig, WindowHandle, WindowPresentation};
use lynx_renderer::{Error, Mountable};

static NEXT_CONTENT_ID: AtomicU64 = AtomicU64::new(1);

type OpenFn = Arc<dyn Fn(&HostApp, WindowConfig) -> Result<WindowHandle, Error> + Send + Sync>;
type ReplaceFn = Arc<dyn Fn(&WindowHandle) -> Result<(), Error> + Send + Sync>;

/// Mountable page content passed to [`Window`].
#[derive(Clone)]
pub struct WindowContent {
    id: u64,
    opener: OpenFn,
    replacer: ReplaceFn,
}

impl WindowContent {
    pub fn new<M, F>(factory: F) -> Self
    where
        M: Mountable,
        F: Fn() -> M + Send + Sync + 'static,
    {
        let factory = Arc::new(factory);
        let open_factory = Arc::clone(&factory);
        let replace_factory = factory;
        Self {
            id: NEXT_CONTENT_ID.fetch_add(1, Ordering::Relaxed),
            opener: Arc::new(move |app, cfg| app.open(cfg, open_factory())),
            replacer: Arc::new(move |win| win.replace(replace_factory())),
        }
    }

    fn open(&self, app: &HostApp, cfg: WindowConfig) -> Result<WindowHandle, Error> {
        (self.opener)(app, cfg)
    }

    fn replace(&self, win: &WindowHandle) -> Result<(), Error> {
        (self.replacer)(win)
    }
}

impl PartialEq for WindowContent {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

/// Injects [`HostApp`] into a [`DioxusApp`]'s root context so descendants can open windows.
pub fn with_host_app(app: &HostApp, dioxus_app: DioxusApp) -> DioxusApp {
    dioxus_app.with_context(app.clone())
}

/// Declarative multi-window / dialog / sheet demo component.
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
    let app = use_context::<HostApp>();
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
        if let Ok(win) = content.open(&app, cfg) {
            *handle_slot.handle.borrow_mut() = Some(win);
            mounted_content_id.set(current_id);
        }
    } else if mounted_content_id.get() != current_id {
        if let Some(win) = handle_slot.handle.borrow().as_ref() {
            let _ = content.replace(win);
            mounted_content_id.set(current_id);
        }
    }

    rsx! {}
}
