//! TASM-thread `lynx_renderer::Handler` hosting a Dioxus `VirtualDom` on the TASM thread.

use std::collections::HashMap;
use std::future::Future;
use std::num::NonZeroU64;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context as TaskContext, Poll, Wake, Waker};

use dioxus_core::{Element, ElementId, Event as DioxusEvent, ScopeId, VirtualDom};
use dioxus_html::PlatformEventData;
use lynx_renderer::{Context, Dispatcher, Error, Event, Handler, SignId, Value};
#[cfg(not(target_arch = "wasm32"))]
use lynx_renderer::{HostId, Mountable, Renderer, RendererApi};

use crate::events::{InvokeSlot, LynxEventData, LynxMountedPayload, ensure_event_converter};
use crate::mutations::MutationWriter;
use lynx_dom::DomBridge;

/// Options passed to [`mount_with_options`].
#[derive(Clone, Default)]
pub struct MountOptions {
    /// Compiled Lynx CSS fragments (`application/vnd.lynx.css-fragment+v1`) to install on the
    /// renderer before the initial `VirtualDom::rebuild`.
    pub compiled_style_sheets: Vec<Vec<u8>>,
    /// Plain CSS stylesheets (`text/css`, supported on hosts advertising `Capabilities::TEXT_CSS`).
    pub text_style_sheets: Vec<String>,
    /// Closures invoked inside `ScopeId::ROOT` before initial rebuild to provide root contexts.
    pub(crate) context_providers: Vec<Arc<dyn Fn() + Send + Sync>>,
}

impl std::fmt::Debug for MountOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MountOptions")
            .field("compiled_style_sheets", &self.compiled_style_sheets.len())
            .field("text_style_sheets", &self.text_style_sheets.len())
            .field("context_providers", &self.context_providers.len())
            .finish()
    }
}

impl MountOptions {
    /// Adds a plain `text/css` stylesheet (e.g. `include_str!("app.css")`).
    pub fn with_css(mut self, css: impl Into<String>) -> Self {
        self.text_style_sheets.push(css.into());
        self
    }

    /// Adds a precompiled Lynx CSS fragment (`application/vnd.lynx.css-fragment+v1`).
    pub fn with_compiled_css(mut self, fragment: impl Into<Vec<u8>>) -> Self {
        self.compiled_style_sheets.push(fragment.into());
        self
    }

    /// Provides a `Clone + Send + Sync + 'static` value into the Dioxus root scope context
    /// (`use_context::<T>()`).
    pub fn with_context<T: Clone + Send + Sync + 'static>(mut self, value: T) -> Self {
        self.context_providers.push(Arc::new(move || {
            dioxus_core::provide_context(value.clone());
        }));
        self
    }
}

/// Coalescing `std::task::Wake` that schedules a single `poll_and_render` pass onto the TASM
/// thread via `Dispatcher<DioxusHandler>`.
struct DioxusWaker {
    dispatcher: Dispatcher<DioxusHandler>,
    scheduled: AtomicBool,
}

impl DioxusWaker {
    fn new(dispatcher: Dispatcher<DioxusHandler>) -> Arc<Self> {
        Arc::new(Self {
            dispatcher,
            scheduled: AtomicBool::new(false),
        })
    }

    fn schedule(&self) {
        if !self.scheduled.swap(true, Ordering::AcqRel) {
            let _ = self
                .dispatcher
                .post(|ctx, handler| handler.poll_and_render(ctx));
        }
    }
}

impl Wake for DioxusWaker {
    fn wake(self: Arc<Self>) {
        self.schedule();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.schedule();
    }
}

/// Thread-safe handle provided into Dioxus root context (`use_context::<LynxBridge>()`) so
/// components can run background work and hop back onto the TASM thread with full access to
/// `(&mut Context, &mut DioxusHandler)` (e.g. `ElementQuery` or waking a re-render).
#[derive(Clone)]
pub struct LynxBridge {
    dispatcher: Dispatcher<DioxusHandler>,
}

impl LynxBridge {
    /// Schedules `task` to run on the TASM thread with access to `&mut Context` and
    /// `&mut DioxusHandler`, followed by an automatic Dioxus re-render and `ctx.flush()`.
    pub fn post_with_context<F>(&self, task: F) -> Result<(), Error>
    where
        F: FnOnce(&mut Context, &mut DioxusHandler) -> Result<(), Error> + Send + 'static,
    {
        self.dispatcher.post(move |ctx, handler| {
            task(ctx, handler)?;
            handler.poll_and_render(ctx)
        })
    }

    /// Triggers a Dioxus poll + render + flush cycle on the TASM thread (useful after mutating a
    /// `SyncSignal` from a background thread).
    pub fn schedule_render(&self) -> Result<(), Error> {
        self.dispatcher
            .post(|ctx, handler| handler.poll_and_render(ctx))
    }
}

/// Hook returning the current renderer's thread-safe [`LynxBridge`].
pub fn use_lynx_bridge() -> LynxBridge {
    dioxus_core::use_hook(dioxus_core::consume_context::<LynxBridge>)
}

/// TASM-thread-exclusive Dioxus host implementing [`lynx_renderer::Handler`].
///
/// `DioxusHandler` is intentionally `!Send + !Sync` (it owns `dioxus_core::VirtualDom`). `lynx-renderer` guarantees `DioxusHandler` is created, accessed, and dropped
/// strictly on the host's TASM thread while `Renderer<DioxusHandler>` remains `Send + Sync`.
pub struct DioxusHandler {
    vdom: VirtualDom,
    bridge: DomBridge,
    waker: Arc<DioxusWaker>,
    pending_invokes: HashMap<NonZeroU64, Arc<Mutex<InvokeSlot>>>,
    next_invoke_tag: u64,
}

impl DioxusHandler {
    fn mount_inner(
        ctx: &mut Context,
        dispatcher: Dispatcher<Self>,
        root_component: fn() -> Element,
        options: MountOptions,
    ) -> Result<Self, Error> {
        ensure_event_converter();
        for fragment in &options.compiled_style_sheets {
            ctx.add_style_sheet("application/vnd.lynx.css-fragment+v1", fragment)?;
        }
        for css in &options.text_style_sheets {
            ctx.add_style_sheet("text/css", css.as_bytes())?;
        }

        let mut vdom = VirtualDom::new(root_component);
        let lynx_bridge = LynxBridge {
            dispatcher: dispatcher.clone(),
        };
        vdom.in_scope(ScopeId::ROOT, || {
            dioxus_core::provide_context(lynx_bridge);
            for provider in &options.context_providers {
                provider();
            }
        });

        let mut bridge = DomBridge::new(ctx.root());
        {
            let mut writer = MutationWriter::new(&mut bridge, ctx);
            vdom.rebuild(&mut writer);
            writer.finish()?;
        }

        let waker = DioxusWaker::new(dispatcher);
        let mut handler = Self {
            vdom,
            bridge,
            waker,
            pending_invokes: HashMap::new(),
            next_invoke_tag: 1,
        };
        // Poll any immediately-ready futures (e.g. `use_future` / `spawn` created during mount)
        // and arm our coalescing waker with the Dioxus runtime.
        handler.drain_ready_work(ctx)?;
        ctx.flush()?;
        Ok(handler)
    }

    /// Returns the live Lynx [`SignId`] currently mapped to a Dioxus [`ElementId`], if any.
    pub fn sign_for(&self, id: ElementId) -> Option<SignId> {
        self.bridge.sign_for(id.0 as u64)
    }

    pub(crate) fn start_invoke(
        &mut self,
        ctx: &mut Context,
        element: ElementId,
        method: &str,
        params: Value<'_>,
        slot: Arc<Mutex<InvokeSlot>>,
    ) {
        let Some(sign) = self.bridge.sign_for(element.0 as u64) else {
            InvokeSlot::complete(
                &slot,
                Err(format!("element {:?} is no longer mounted", element)),
            );
            return;
        };
        let raw_tag = self.next_invoke_tag;
        self.next_invoke_tag = self.next_invoke_tag.wrapping_add(1).max(1);
        let tag = NonZeroU64::new(raw_tag).expect("non-zero invoke tag");
        self.pending_invokes.insert(tag, Arc::clone(&slot));

        if let Err(err) = ctx.invoke(sign, method, params, Some(tag)) {
            self.pending_invokes.remove(&tag);
            InvokeSlot::complete(&slot, Err(err.to_string()));
        }
    }

    /// Runs a closure inside the Dioxus root scope (e.g. to read or mutate a signal captured
    /// via `post_with_context`), then flushes any resulting mutations.
    pub fn in_root_scope<R>(&mut self, f: impl FnOnce() -> R) -> R {
        self.vdom.in_scope(ScopeId::ROOT, f)
    }

    /// Polls pending Dioxus async tasks / dirty scopes, applies mutations directly to `ctx`,
    /// and flushes to Lynx if anything changed.
    pub fn poll_and_render(&mut self, ctx: &mut Context) -> Result<(), Error> {
        // Clear coalescing flag BEFORE polling so any wake arriving mid-poll schedules a follow-up.
        self.waker.scheduled.store(false, Ordering::Release);
        let did_render = self.drain_ready_work(ctx)?;
        if did_render {
            ctx.flush()?;
        }
        Ok(())
    }

    fn dispatch_pending_mounted(&mut self, ctx: &mut Context) -> Result<(), Error> {
        let mounted = self.bridge.take_pending_mounted();
        if mounted.is_empty() {
            return Ok(());
        }
        for key in mounted {
            let element = ElementId(key as usize);
            let platform_event = PlatformEventData::new(Box::new(LynxMountedPayload {
                element,
                dispatcher: self.waker.dispatcher.clone(),
            }));
            let dx_event = DioxusEvent::new(Rc::new(platform_event), false);
            self.vdom
                .runtime()
                .handle_event("mounted", dx_event.into_any(), element);
        }
        let mut writer = MutationWriter::new(&mut self.bridge, ctx);
        self.vdom.render_immediate(&mut writer);
        writer.finish()
    }

    fn drain_ready_work(&mut self, ctx: &mut Context) -> Result<bool, Error> {
        // First flush any synchronously dirtied scopes (e.g. from `on_event` or `SyncSignal`).
        {
            let mut writer = MutationWriter::new(&mut self.bridge, ctx);
            self.vdom.render_immediate(&mut writer);
            writer.finish()?;
        }
        self.dispatch_pending_mounted(ctx)?;
        let mut did_render = true;

        // Poll `vdom.wait_for_work()` with our coalescing `Waker` so futures spawned inside
        // Dioxus advance and register interest for future wakeups.
        let std_waker = Waker::from(Arc::clone(&self.waker));
        let mut task_cx = TaskContext::from_waker(&std_waker);

        const MAX_POLL_STEPS: usize = 64;
        for _ in 0..MAX_POLL_STEPS {
            let poll = {
                let fut = self.vdom.wait_for_work();
                let mut pinned = std::pin::pin!(fut);
                Pin::as_mut(&mut pinned).poll(&mut task_cx)
            };
            match poll {
                Poll::Ready(()) => {
                    let mut writer = MutationWriter::new(&mut self.bridge, ctx);
                    self.vdom.render_immediate(&mut writer);
                    writer.finish()?;
                    self.dispatch_pending_mounted(ctx)?;
                    did_render = true;
                }
                Poll::Pending => break,
            }
        }
        Ok(did_render)
    }
}

impl Handler for DioxusHandler {
    fn on_event(&mut self, ctx: &mut Context, event: Event<'_>) -> Result<(), Error> {
        match event {
            Event::Dom(mut dom) => {
                let Some(binding) = self.bridge.resolve_tag(dom.tag) else {
                    return Ok(());
                };

                let payload = LynxEventData {
                    name: dom.name.to_owned(),
                    content_type: dom.payload.content_type.to_owned(),
                    payload: dom.payload.bytes.to_vec(),
                    timestamp_ms: dom.timestamp_ms,
                };
                let platform_event = PlatformEventData::new(Box::new(payload));
                let dx_event = DioxusEvent::new(Rc::new(platform_event), true);
                let propagation_probe = dx_event.map(|_| ());
                let element = ElementId(binding.key as usize);
                self.vdom
                    .runtime()
                    .handle_event(binding.event_name, dx_event.into_any(), element);
                if !propagation_probe.propagates() {
                    dom.stop_propagation();
                }

                self.drain_ready_work(ctx)?;
                ctx.flush()?;
                Ok(())
            }
            Event::InvokeResult(res) => {
                if let Some(slot) = self.pending_invokes.remove(&res.tag) {
                    let outcome = match res.result {
                        Ok(payload) => Ok(payload.bytes.to_vec()),
                        Err(err) => Err(err.to_string()),
                    };
                    InvokeSlot::complete(&slot, outcome);
                    self.drain_ready_work(ctx)?;
                    ctx.flush()?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

/// Mountable static Dioxus application bundling a root component and [`MountOptions`].
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug)]
pub struct DioxusApp {
    root_component: fn() -> Element,
    options: MountOptions,
}

#[cfg(not(target_arch = "wasm32"))]
impl DioxusApp {
    pub fn new(root_component: fn() -> Element) -> Self {
        Self {
            root_component,
            options: MountOptions::default(),
        }
    }

    pub fn with_options(mut self, options: MountOptions) -> Self {
        self.options = options;
        self
    }

    pub fn with_css(mut self, css: impl Into<String>) -> Self {
        self.options = self.options.with_css(css);
        self
    }

    pub fn with_compiled_css(mut self, fragment: impl Into<Vec<u8>>) -> Self {
        self.options = self.options.with_compiled_css(fragment);
        self
    }

    pub fn with_context<T: Clone + Send + Sync + 'static>(mut self, value: T) -> Self {
        self.options = self.options.with_context(value);
        self
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Mountable for DioxusApp {
    type Handler = DioxusHandler;

    fn mount(self, api: &RendererApi, host: HostId) -> Result<Renderer<Self::Handler>, Error> {
        mount_with_options(api, host, self.root_component, self.options)
    }

    fn try_clone(&self) -> Option<Self> {
        Some(self.clone())
    }
}

/// Mounts a Dioxus root component onto any Lynx [`HostId`] via [`RendererApi`].
///
/// Callable from **any thread**. The returned [`Renderer<DioxusHandler>`] is
/// `Send + Sync`, while Dioxus's `!Send` `VirtualDom` lives and drops strictly on the host's
/// TASM thread.
#[cfg(not(target_arch = "wasm32"))]
pub fn mount(
    api: &RendererApi,
    host: HostId,
    root_component: fn() -> Element,
) -> Result<Renderer<DioxusHandler>, Error> {
    mount_with_options(api, host, root_component, MountOptions::default())
}

/// Mounts a Dioxus root component with additional [`MountOptions`] (e.g. compiled stylesheets).
#[cfg(not(target_arch = "wasm32"))]
pub fn mount_with_options(
    api: &RendererApi,
    host: HostId,
    root_component: fn() -> Element,
    options: MountOptions,
) -> Result<Renderer<DioxusHandler>, Error> {
    api.create_renderer(host, move |ctx, dispatcher| {
        DioxusHandler::mount_inner(ctx, dispatcher, root_component, options)
    })
}

#[doc(hidden)]
pub fn mount_handler(
    ctx: &mut Context,
    dispatcher: Dispatcher<DioxusHandler>,
    root_component: fn() -> Element,
    options: MountOptions,
) -> Result<DioxusHandler, Error> {
    DioxusHandler::mount_inner(ctx, dispatcher, root_component, options)
}
