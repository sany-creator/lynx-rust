use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::marker::PhantomData;
use std::mem;
use std::num::NonZeroU64;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, ThreadId};

use lynx_renderer_sys as sys;

use crate::query::ElementQuery;
use crate::types::{
    Capabilities, DomEvent, Error, Event, EventPhase, Extension, HostId, InvokeResult,
    ListenerFlags, ListenerId, NodeRelation, Payload, SignId, Status, StyleSheetId, Value,
    bytes_to_raw, str_to_raw,
};

#[derive(Clone, Copy)]
struct ValidatedApi {
    capabilities: Capabilities,
    create_renderer: sys::LynxCreateRendererFn,
    destroy_renderer: sys::LynxDestroyRendererFn,
    get_extension: sys::LynxGetExtensionFn,
    create_element: sys::LynxCreateElementFn,
    create_raw_text: sys::LynxCreateRawTextFn,
    set_raw_text: sys::LynxSetRawTextFn,
    append_child: sys::LynxAppendChildFn,
    insert_before: sys::LynxInsertBeforeFn,
    remove_node: sys::LynxRemoveNodeFn,
    destroy_node: sys::LynxDestroyNodeFn,
    get_related_node: sys::LynxGetRelatedNodeFn,
    set_attribute: sys::LynxSetAttributeFn,
    set_style: sys::LynxSetStyleFn,
    add_style_sheet: sys::LynxAddStyleSheetFn,
    remove_style_sheet: sys::LynxRemoveStyleSheetFn,
    add_event_listener: sys::LynxAddEventListenerFn,
    remove_event_listener: sys::LynxRemoveEventListenerFn,
    invoke: sys::LynxInvokeFn,
    flush: sys::LynxFlushFn,
    post: sys::LynxPostFn,
}

/// Validated, immutable C API function table (`Clone + Send + Sync`).
#[derive(Clone, Copy)]
pub struct RendererApi {
    vtable: ValidatedApi,
}

// SAFETY: Function pointers and capability bits have static lifetime and are immutable.
unsafe impl Send for RendererApi {}
unsafe impl Sync for RendererApi {}

impl RendererApi {
    /// Resolves and validates the `LynxRendererApi` function table from a `lynx_renderer_get_api` symbol.
    ///
    /// ABI version and struct size are verified transparently to catch mismatched binaries.
    ///
    /// # Safety
    ///
    /// `get_api` must obey the `include/lynx_renderer.h` contract and return a pointer to a
    /// static-lifetime, properly aligned `LynxRendererApi` table (or null if unavailable).
    pub unsafe fn from_get_api(get_api: sys::LynxRendererGetApiFn) -> Result<Self, Error> {
        // SAFETY: Forwarded caller obligation.
        let raw_ptr = unsafe { get_api() };
        if raw_ptr.is_null() {
            return Err(Error::new(
                Status::Unsupported,
                "native renderer API is unavailable",
            ));
        }

        // SAFETY: Contract guarantees a readable, aligned header at `raw_ptr`.
        let header = unsafe { ptr::read(raw_ptr.cast::<sys::LynxRendererApiHeader>()) };
        if header.abi_version != sys::LYNX_RENDERER_ABI_VERSION {
            return Err(Error::new(
                Status::Unsupported,
                format!(
                    "native renderer ABI mismatch: host={}, guest={}",
                    header.abi_version,
                    sys::LYNX_RENDERER_ABI_VERSION
                ),
            ));
        }
        if header.reserved != 0 {
            return Err(Error::new(
                Status::Unsupported,
                format!("nonzero API header reserved field {}", header.reserved),
            ));
        }
        if header.struct_size < mem::size_of::<sys::LynxRendererApi>() {
            return Err(Error::new(
                Status::Unsupported,
                format!(
                    "native renderer API table too small: {} bytes (need >= {})",
                    header.struct_size,
                    mem::size_of::<sys::LynxRendererApi>()
                ),
            ));
        }

        // SAFETY: `struct_size` covers the full `LynxRendererApi` table.
        let raw = unsafe { ptr::read(raw_ptr) };
        let req = |name: &'static str| {
            Error::new(
                Status::Unsupported,
                format!("native renderer API function `{name}` is null"),
            )
        };

        let vtable = ValidatedApi {
            capabilities: Capabilities::from_bits(raw.capabilities),
            create_renderer: raw.create_renderer.ok_or_else(|| req("create_renderer"))?,
            destroy_renderer: raw
                .destroy_renderer
                .ok_or_else(|| req("destroy_renderer"))?,
            get_extension: raw.get_extension.ok_or_else(|| req("get_extension"))?,
            create_element: raw.create_element.ok_or_else(|| req("create_element"))?,
            create_raw_text: raw.create_raw_text.ok_or_else(|| req("create_raw_text"))?,
            set_raw_text: raw.set_raw_text.ok_or_else(|| req("set_raw_text"))?,
            append_child: raw.append_child.ok_or_else(|| req("append_child"))?,
            insert_before: raw.insert_before.ok_or_else(|| req("insert_before"))?,
            remove_node: raw.remove_node.ok_or_else(|| req("remove_node"))?,
            destroy_node: raw.destroy_node.ok_or_else(|| req("destroy_node"))?,
            get_related_node: raw
                .get_related_node
                .ok_or_else(|| req("get_related_node"))?,
            set_attribute: raw.set_attribute.ok_or_else(|| req("set_attribute"))?,
            set_style: raw.set_style.ok_or_else(|| req("set_style"))?,
            add_style_sheet: raw.add_style_sheet.ok_or_else(|| req("add_style_sheet"))?,
            remove_style_sheet: raw
                .remove_style_sheet
                .ok_or_else(|| req("remove_style_sheet"))?,
            add_event_listener: raw
                .add_event_listener
                .ok_or_else(|| req("add_event_listener"))?,
            remove_event_listener: raw
                .remove_event_listener
                .ok_or_else(|| req("remove_event_listener"))?,
            invoke: raw.invoke.ok_or_else(|| req("invoke"))?,
            flush: raw.flush.ok_or_else(|| req("flush"))?,
            post: raw.post.ok_or_else(|| req("post"))?,
        };

        Ok(Self { vtable })
    }

    pub const fn capabilities(&self) -> Capabilities {
        self.vtable.capabilities
    }

    /// Queries a host-global (renderer-independent) optional extension.
    pub fn extension<E: Extension>(&self) -> Option<E> {
        let ptr = unsafe { (self.vtable.get_extension)(0, str_to_raw(E::NAME), E::MIN_VERSION) };
        if ptr.is_null() {
            return None;
        }
        // SAFETY: `get_extension` returned a non-null pointer for `(E::NAME, E::MIN_VERSION)`.
        unsafe { E::from_raw(ptr) }
    }

    /// Creates a renderer on `host` from **any thread** (UI thread, TASM thread, etc.).
    ///
    /// Dispatches `init` onto the host's TASM thread (FIFO before any subsequent `post()`).
    /// `init` must be `Send + 'static`, while the constructed handler `H` may be `!Send + !Sync`:
    /// `H` is created, mutated (`on_event` / `post`), and dropped strictly on the TASM thread.
    pub fn create_renderer<H, F>(&self, host: HostId, init: F) -> Result<Renderer<H>, Error>
    where
        H: Handler,
        F: FnOnce(&mut Context, Dispatcher<H>) -> Result<H, Error> + Send + 'static,
    {
        let alive = Arc::new(AtomicBool::new(true));
        let sync_mount_error: Arc<std::sync::Mutex<Option<Error>>> =
            Arc::new(std::sync::Mutex::new(None));
        let mount_box = Box::new(MountBox {
            vtable: self.vtable,
            alive: Arc::clone(&alive),
            sync_mount_error: Arc::clone(&sync_mount_error),
            init,
            _handler: PhantomData,
        });
        let raw_init = Box::into_raw(mount_box).cast::<c_void>();

        let config = sys::LynxRendererConfig {
            struct_size: mem::size_of::<sys::LynxRendererConfig>() as u32,
            flags: 0,
            init_userdata: raw_init,
            on_mount: Some(on_mount_trampoline::<H, F>),
            on_event: Some(on_event_trampoline::<H>),
            on_unmount: Some(on_unmount_trampoline::<H>),
        };
        let mut renderer: sys::LynxRenderer = 0;

        // SAFETY: `raw_init` obeys the exactly-once ownership contract; `config` and `renderer`
        // are valid for the duration of the call.
        let status = unsafe {
            (self.vtable.create_renderer)(
                host.get(),
                ptr::addr_of!(config),
                ptr::addr_of_mut!(renderer),
            )
        };
        if status != sys::LYNX_STATUS_OK {
            // SAFETY: Non-OK return guarantees `on_mount_trampoline` will NOT be invoked.
            unsafe { drop(Box::from_raw(raw_init.cast::<MountBox<H, F>>())) };
            return Err(Error::from_status(status, "create_renderer"));
        }
        if let Some(err) = sync_mount_error
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            return Err(err);
        }
        if renderer == 0 {
            alive.store(false, Ordering::Release);
            return Err(Error::new(
                Status::HostError,
                "native create_renderer returned a zero renderer handle",
            ));
        }

        Ok(Renderer {
            vtable: self.vtable,
            renderer,
            alive,
            destroyed: false,
            _handler: PhantomData,
        })
    }
}

/// Receives host events (`Event::Dom` and `Event::InvokeResult`) strictly on the TASM thread.
pub trait Handler: 'static {
    fn on_event(&mut self, ctx: &mut Context, event: Event<'_>) -> Result<(), Error>;
}

impl<F> Handler for F
where
    F: FnMut(&mut Context, Event<'_>) -> Result<(), Error> + 'static,
{
    fn on_event(&mut self, ctx: &mut Context, event: Event<'_>) -> Result<(), Error> {
        self(ctx, event)
    }
}

/// Anything that can be mounted onto a Lynx [`HostId`] via [`RendererApi`] to produce a live
/// [`Renderer`]. Implemented by static adapters (e.g. `DioxusApp`), dynamic runtimes (e.g.
/// `WasmApp`), and raw mount closures.
pub trait Mountable: Send + 'static {
    type Handler: Handler;

    fn mount(self, api: &RendererApi, host: HostId) -> Result<Renderer<Self::Handler>, Error>;

    /// Produces an independent copy of this page for transactional rollback when replacing an
    /// already-mounted page fails.
    ///
    /// The default returns `None`, meaning the host cannot restore the previous page after a
    /// failed replacement. Cloneable static/dynamic apps should override this.
    fn try_clone(&self) -> Option<Self>
    where
        Self: Sized,
    {
        None
    }
}

impl<H, F> Mountable for F
where
    H: Handler,
    F: FnOnce(&RendererApi, HostId) -> Result<Renderer<H>, Error> + Send + 'static,
{
    type Handler = H;

    fn mount(self, api: &RendererApi, host: HostId) -> Result<Renderer<Self::Handler>, Error> {
        self(api, host)
    }
}

struct MountBox<H, F>
where
    H: Handler,
    F: FnOnce(&mut Context, Dispatcher<H>) -> Result<H, Error> + Send + 'static,
{
    vtable: ValidatedApi,
    alive: Arc<AtomicBool>,
    sync_mount_error: Arc<std::sync::Mutex<Option<Error>>>,
    init: F,
    _handler: PhantomData<fn() -> H>,
}

/// Owned copy of a native event that arrived while a renderer callback was still executing.
///
/// Programmatic operations such as `scrollTo` can synchronously emit DOM events (for example
/// `scroll`) from inside a posted task's `invoke`. Those events must not be dropped by the
/// reentrancy guard; they are queued here and delivered as soon as the outer callback returns.
enum OwnedEvent {
    Dom {
        target: Option<SignId>,
        current_target: SignId,
        listener: ListenerId,
        phase: EventPhase,
        timestamp_ms: i64,
        tag: u64,
        name: String,
        content_type: String,
        bytes: Vec<u8>,
    },
    InvokeResult {
        tag: NonZeroU64,
        result: Result<(String, Vec<u8>), Error>,
    },
}

fn own_event(event: Event<'_>) -> Option<OwnedEvent> {
    match event {
        Event::Dom(dom) => Some(OwnedEvent::Dom {
            target: dom.target,
            current_target: dom.current_target,
            listener: dom.listener,
            phase: dom.phase,
            timestamp_ms: dom.timestamp_ms,
            tag: dom.tag,
            name: dom.name.to_owned(),
            content_type: dom.payload.content_type.to_owned(),
            bytes: dom.payload.bytes.to_vec(),
        }),
        Event::InvokeResult(invoke) => Some(OwnedEvent::InvokeResult {
            tag: invoke.tag,
            result: match invoke.result {
                Ok(payload) => Ok((payload.content_type.to_owned(), payload.bytes.to_vec())),
                Err(err) => Err(err),
            },
        }),
        Event::Unknown(_) => None,
    }
}

/// TASM-thread-exclusive state created in `on_mount_trampoline` and dropped in
/// `on_unmount_trampoline` strictly on the TASM thread.
struct AppState<H: Handler> {
    in_callback: AtomicBool,
    poisoned: AtomicBool,
    owner: ThreadId,
    pending_events: RefCell<VecDeque<OwnedEvent>>,
    ctx: Context,
    handler: H,
}

struct ReentryGuard<'a>(&'a AtomicBool);

impl Drop for ReentryGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Non-owning, cloneable, thread-safe handle for posting closures onto the TASM thread.
///
/// `Dispatcher<H>` is `Clone + Send + Sync` even when `H` is `!Send + !Sync`, because posted
/// closures execute exclusively on the host's TASM thread.
pub struct Dispatcher<H: Handler> {
    post: sys::LynxPostFn,
    renderer: sys::LynxRenderer,
    alive: Arc<AtomicBool>,
    _handler: PhantomData<fn(&mut H)>,
}

impl<H: Handler> Clone for Dispatcher<H> {
    fn clone(&self) -> Self {
        Self {
            post: self.post,
            renderer: self.renderer,
            alive: Arc::clone(&self.alive),
            _handler: PhantomData,
        }
    }
}

// SAFETY: `post` is thread-safe, `renderer` is an opaque handle, `alive` is `Arc<AtomicBool>`,
// and `H` is only ever touched on the host's TASM thread.
unsafe impl<H: Handler> Send for Dispatcher<H> {}
unsafe impl<H: Handler> Sync for Dispatcher<H> {}

impl<H: Handler> Dispatcher<H> {
    /// Schedules `task` to run on the host's TASM thread (FIFO after `init`) with direct mutable
    /// access to `(&mut Context, &mut H)`.
    ///
    /// If the renderer is destroyed (or `init` failed) before `task` runs, `task` is cleanly
    /// dropped without running.
    pub fn post<F>(&self, task: F) -> Result<(), Error>
    where
        F: FnOnce(&mut Context, &mut H) -> Result<(), Error> + Send + 'static,
    {
        post_raw::<H, F>(self.post, self.renderer, &self.alive, task)
    }
}

fn post_raw<H, F>(
    post_fn: sys::LynxPostFn,
    renderer: sys::LynxRenderer,
    alive: &AtomicBool,
    task: F,
) -> Result<(), Error>
where
    H: Handler,
    F: FnOnce(&mut Context, &mut H) -> Result<(), Error> + Send + 'static,
{
    if !alive.load(Ordering::Acquire) {
        return Err(Error::new(
            Status::InvalidRenderer,
            "renderer is already destroyed",
        ));
    }

    let raw_task = Box::into_raw(Box::new(task)).cast::<c_void>();
    // SAFETY: `post` is thread-safe and obeys the exactly-once ownership contract.
    let status = unsafe { post_fn(renderer, Some(task_trampoline::<H, F>), raw_task) };
    if status != sys::LYNX_STATUS_OK {
        // SAFETY: Non-OK return guarantees `task_trampoline` will NOT be invoked.
        unsafe { drop(Box::from_raw(raw_task.cast::<F>())) };
        return Err(Error::from_status(status, "post"));
    }
    Ok(())
}

/// Exclusive owning handle to a live renderer (`Send + Sync`, non-`Clone`).
///
/// May be held, used to `post()`, and dropped on **any thread** (e.g. an Android/iOS UI thread),
/// while `H` (which may be `!Send + !Sync`) lives and is dropped strictly on the host's TASM thread.
pub struct Renderer<H: Handler> {
    vtable: ValidatedApi,
    renderer: sys::LynxRenderer,
    alive: Arc<AtomicBool>,
    destroyed: bool,
    _handler: PhantomData<fn(&mut H)>,
}

// SAFETY: `Renderer<H>` only exposes thread-safe control calls (`post`, `destroy_renderer`,
// `dispatcher`); `H` itself never leaves the host's TASM thread.
unsafe impl<H: Handler> Send for Renderer<H> {}
unsafe impl<H: Handler> Sync for Renderer<H> {}

impl<H: Handler> Renderer<H> {
    pub const fn capabilities(&self) -> Capabilities {
        self.vtable.capabilities
    }

    /// Returns a `Clone + Send + Sync` non-owning [`Dispatcher<H>`] for posting from background
    /// threads or storing inside `H`.
    pub fn dispatcher(&self) -> Dispatcher<H> {
        Dispatcher {
            post: self.vtable.post,
            renderer: self.renderer,
            alive: Arc::clone(&self.alive),
            _handler: PhantomData,
        }
    }

    /// Schedules `task` to run on the host's TASM thread with `(&mut Context, &mut H)`.
    pub fn post<F>(&self, task: F) -> Result<(), Error>
    where
        F: FnOnce(&mut Context, &mut H) -> Result<(), Error> + Send + 'static,
    {
        post_raw::<H, F>(self.vtable.post, self.renderer, &self.alive, task)
    }

    /// Consumes the renderer and destroys the native renderer (cancelling pending tasks and
    /// dropping `H` on the host's TASM thread).
    pub fn destroy(mut self) -> Result<(), Error> {
        self.destroy_inner()
    }

    fn destroy_inner(&mut self) -> Result<(), Error> {
        if self.destroyed {
            return Ok(());
        }
        self.destroyed = true;
        self.alive.store(false, Ordering::Release);
        // SAFETY: `destroy_renderer` is thread-safe and triggers `on_unmount` on the TASM thread.
        let status = unsafe { (self.vtable.destroy_renderer)(self.renderer) };
        check_status(status, "destroy_renderer")
    }
}

impl<H: Handler> Drop for Renderer<H> {
    fn drop(&mut self) {
        if !self.destroyed {
            let _ = self.destroy_inner();
        }
    }
}

/// TASM-thread-only rendering context (`!Send`, `!Sync`).
///
/// Only borrowed as `&mut Context` inside `init`, `Handler::on_event`, and `post` callbacks.
/// Wraps the validated C function table directly with zero shadow DOM and zero allocations.
pub struct Context {
    vtable: ValidatedApi,
    renderer: sys::LynxRenderer,
    root: SignId,
    alive: Arc<AtomicBool>,
    _not_send_sync: PhantomData<Rc<()>>,
}

impl Context {
    pub const fn root(&self) -> SignId {
        self.root
    }

    pub const fn capabilities(&self) -> Capabilities {
        self.vtable.capabilities
    }

    /// Raw renderer renderer handle for invoking validated [`Extension`] C tables.
    pub const fn raw_renderer(&self) -> sys::LynxRenderer {
        self.renderer
    }

    /// Queries an optional named, versioned extension scoped to this renderer renderer.
    pub fn extension<E: Extension>(&self) -> Option<E> {
        let ptr = unsafe {
            (self.vtable.get_extension)(self.renderer, str_to_raw(E::NAME), E::MIN_VERSION)
        };
        if ptr.is_null() {
            return None;
        }
        // SAFETY: `get_extension` returned a non-null pointer for `(E::NAME, E::MIN_VERSION)`.
        unsafe { E::from_raw(ptr) }
    }

    /// Convenience shortcut for querying the standard `"lynx.element_query"` v1 extension.
    pub fn element_query(&self) -> Option<ElementQuery> {
        self.extension::<ElementQuery>()
    }

    // ---- Tree & Topology (C++ SSOT) ----

    pub fn create_element(&mut self, tag: &str) -> Result<SignId, Error> {
        let mut raw = sys::LYNX_INVALID_SIGN;
        let status = unsafe {
            (self.vtable.create_element)(self.renderer, str_to_raw(tag), ptr::addr_of_mut!(raw))
        };
        check_status(status, "create_element")?;
        SignId::new(raw).ok_or_else(|| {
            Error::new(
                Status::HostError,
                "native create_element returned an invalid sign",
            )
        })
    }

    pub fn create_raw_text(&mut self, text: &str) -> Result<SignId, Error> {
        let mut raw = sys::LYNX_INVALID_SIGN;
        let status = unsafe {
            (self.vtable.create_raw_text)(self.renderer, str_to_raw(text), ptr::addr_of_mut!(raw))
        };
        check_status(status, "create_raw_text")?;
        SignId::new(raw).ok_or_else(|| {
            Error::new(
                Status::HostError,
                "native create_raw_text returned an invalid sign",
            )
        })
    }

    pub fn set_raw_text(&mut self, sign: SignId, text: &str) -> Result<(), Error> {
        let status =
            unsafe { (self.vtable.set_raw_text)(self.renderer, sign.get(), str_to_raw(text)) };
        check_status(status, "set_raw_text")
    }

    pub fn append_child(&mut self, parent: SignId, child: SignId) -> Result<(), Error> {
        let status =
            unsafe { (self.vtable.append_child)(self.renderer, parent.get(), child.get()) };
        check_status(status, "append_child")
    }

    pub fn insert_before(&mut self, anchor: SignId, child: SignId) -> Result<(), Error> {
        let status =
            unsafe { (self.vtable.insert_before)(self.renderer, anchor.get(), child.get()) };
        check_status(status, "insert_before")
    }

    /// Inserts `child` immediately after `anchor` using C++ topology (`next_sibling` / `parent`).
    pub fn insert_after(&mut self, anchor: SignId, child: SignId) -> Result<(), Error> {
        if let Some(next) = self.next_sibling(anchor)? {
            self.insert_before(next, child)
        } else {
            let parent = self.parent(anchor)?.ok_or_else(|| {
                Error::new(
                    Status::InvalidOperation,
                    "cannot insert_after a detached anchor node",
                )
            })?;
            self.append_child(parent, child)
        }
    }

    pub fn remove_node(&mut self, sign: SignId) -> Result<(), Error> {
        let status = unsafe { (self.vtable.remove_node)(self.renderer, sign.get()) };
        check_status(status, "remove_node")
    }

    pub fn destroy_node(&mut self, sign: SignId) -> Result<(), Error> {
        let status = unsafe { (self.vtable.destroy_node)(self.renderer, sign.get()) };
        check_status(status, "destroy_node")
    }

    pub fn related_node(
        &self,
        sign: SignId,
        relation: NodeRelation,
    ) -> Result<Option<SignId>, Error> {
        let mut raw = sys::LYNX_INVALID_SIGN;
        let status = unsafe {
            (self.vtable.get_related_node)(
                self.renderer,
                sign.get(),
                relation.to_raw(),
                ptr::addr_of_mut!(raw),
            )
        };
        check_status(status, "get_related_node")?;
        Ok(SignId::new(raw))
    }

    pub fn parent(&self, sign: SignId) -> Result<Option<SignId>, Error> {
        self.related_node(sign, NodeRelation::Parent)
    }

    pub fn first_child(&self, sign: SignId) -> Result<Option<SignId>, Error> {
        self.related_node(sign, NodeRelation::FirstChild)
    }

    pub fn last_child(&self, sign: SignId) -> Result<Option<SignId>, Error> {
        self.related_node(sign, NodeRelation::LastChild)
    }

    pub fn prev_sibling(&self, sign: SignId) -> Result<Option<SignId>, Error> {
        self.related_node(sign, NodeRelation::PrevSibling)
    }

    pub fn next_sibling(&self, sign: SignId) -> Result<Option<SignId>, Error> {
        self.related_node(sign, NodeRelation::NextSibling)
    }

    /// Walks `first_child` + `next_sibling` to locate the `index`-th child directly in C++.
    pub fn child_at(&self, parent: SignId, index: usize) -> Result<Option<SignId>, Error> {
        let mut current = self.first_child(parent)?;
        for _ in 0..index {
            match current {
                Some(node) => current = self.next_sibling(node)?,
                None => return Ok(None),
            }
        }
        Ok(current)
    }

    // ---- Attributes & Inline Styles ----

    pub fn set_attr<'a>(
        &mut self,
        sign: SignId,
        name: &str,
        value: impl Into<Value<'a>>,
    ) -> Result<(), Error> {
        let raw_val = value.into().to_raw();
        let status = unsafe {
            (self.vtable.set_attribute)(
                self.renderer,
                sign.get(),
                str_to_raw(name),
                ptr::addr_of!(raw_val),
            )
        };
        check_status(status, "set_attribute")
    }

    pub fn remove_attr(&mut self, sign: SignId, name: &str) -> Result<(), Error> {
        let status = unsafe {
            (self.vtable.set_attribute)(self.renderer, sign.get(), str_to_raw(name), ptr::null())
        };
        check_status(status, "set_attribute")
    }

    pub fn set_style<'a>(
        &mut self,
        sign: SignId,
        property: &str,
        value: impl Into<Value<'a>>,
    ) -> Result<(), Error> {
        let raw_val = value.into().to_raw();
        let status = unsafe {
            (self.vtable.set_style)(
                self.renderer,
                sign.get(),
                str_to_raw(property),
                ptr::addr_of!(raw_val),
            )
        };
        check_status(status, "set_style")
    }

    pub fn reset_style(&mut self, sign: SignId, property: &str) -> Result<(), Error> {
        let status = unsafe {
            (self.vtable.set_style)(self.renderer, sign.get(), str_to_raw(property), ptr::null())
        };
        check_status(status, "set_style")
    }

    // ---- StyleSheets ----

    pub fn add_style_sheet(
        &mut self,
        content_type: &str,
        data: &[u8],
    ) -> Result<StyleSheetId, Error> {
        let mut raw = 0;
        let status = unsafe {
            (self.vtable.add_style_sheet)(
                self.renderer,
                str_to_raw(content_type),
                bytes_to_raw(data),
                ptr::addr_of_mut!(raw),
            )
        };
        check_status(status, "add_style_sheet")?;
        StyleSheetId::new(raw).ok_or_else(|| {
            Error::new(
                Status::HostError,
                "native add_style_sheet returned a zero stylesheet handle",
            )
        })
    }

    pub fn remove_style_sheet(&mut self, sheet: StyleSheetId) -> Result<(), Error> {
        let status = unsafe { (self.vtable.remove_style_sheet)(self.renderer, sheet.get()) };
        check_status(status, "remove_style_sheet")
    }

    // ---- Events ----

    pub fn add_event_listener(
        &mut self,
        sign: SignId,
        name: &str,
        flags: ListenerFlags,
        tag: u64,
    ) -> Result<ListenerId, Error> {
        let mut raw = 0;
        let status = unsafe {
            (self.vtable.add_event_listener)(
                self.renderer,
                sign.get(),
                str_to_raw(name),
                flags.bits(),
                tag,
                ptr::addr_of_mut!(raw),
            )
        };
        check_status(status, "add_event_listener")?;
        ListenerId::new(raw).ok_or_else(|| {
            Error::new(
                Status::HostError,
                "native add_event_listener returned a zero listener handle",
            )
        })
    }

    pub fn remove_event_listener(&mut self, listener: ListenerId) -> Result<(), Error> {
        let status = unsafe { (self.vtable.remove_event_listener)(self.renderer, listener.get()) };
        check_status(status, "remove_event_listener")
    }

    // ---- Native UI Methods & Commit ----

    pub fn invoke<'a>(
        &mut self,
        sign: SignId,
        method: &str,
        params: impl Into<Value<'a>>,
        tag: Option<NonZeroU64>,
    ) -> Result<(), Error> {
        let val = params.into();
        let raw_val = val.to_raw();
        let params_ptr = if matches!(val, Value::Null) {
            ptr::null()
        } else {
            ptr::addr_of!(raw_val)
        };
        let status = unsafe {
            (self.vtable.invoke)(
                self.renderer,
                sign.get(),
                str_to_raw(method),
                params_ptr,
                tag.map_or(0, NonZeroU64::get),
            )
        };
        check_status(status, "invoke")
    }

    pub fn flush(&mut self) -> Result<(), Error> {
        let status = unsafe { (self.vtable.flush)(self.renderer) };
        check_status(status, "flush")
    }
}

pub(crate) fn check_status(status: sys::LynxStatus, operation: &'static str) -> Result<(), Error> {
    if status == sys::LYNX_STATUS_OK {
        Ok(())
    } else {
        Err(Error::from_status(status, operation))
    }
}

pub(crate) unsafe fn borrow_bytes<'a>(span: sys::LynxBytes) -> Result<&'a [u8], Error> {
    if span.len == 0 {
        return Ok(&[]);
    }
    if span.data.is_null() || span.len > isize::MAX as usize {
        return Err(Error::new(
            Status::InvalidArgument,
            "native callback bytes span is malformed",
        ));
    }
    // SAFETY: Caller guarantees borrowed readability for `'a`.
    Ok(unsafe { std::slice::from_raw_parts(span.data, span.len) })
}

pub(crate) unsafe fn borrow_str<'a>(span: sys::LynxStr) -> Result<&'a str, Error> {
    if span.len == 0 {
        return Ok("");
    }
    if span.data.is_null() || span.len > isize::MAX as usize {
        return Err(Error::new(
            Status::InvalidArgument,
            "native callback UTF-8 span is malformed",
        ));
    }
    // SAFETY: Caller guarantees borrowed readability for `'a`.
    let bytes = unsafe { std::slice::from_raw_parts(span.data.cast::<u8>(), span.len) };
    std::str::from_utf8(bytes).map_err(|_| {
        Error::new(
            Status::InvalidArgument,
            "native callback string is not UTF-8",
        )
    })
}

unsafe fn decode_event<'a>(raw: *const sys::LynxEvent) -> Result<Event<'a>, Error> {
    if raw.is_null() {
        return Err(Error::new(
            Status::InvalidArgument,
            "native event pointer is null",
        ));
    }
    // SAFETY: Non-null event pointer borrowed for the callback duration.
    let event = unsafe { &*raw };
    match event.kind {
        sys::LYNX_EVENT_DOM => {
            if (event.struct_size as usize) < mem::size_of::<sys::LynxEvent>() {
                return Err(Error::new(
                    Status::InvalidArgument,
                    "native DOM event struct_size is too small",
                ));
            }
            // SAFETY: Tag verified as `LYNX_EVENT_DOM`.
            let dom = unsafe { event.data.dom };
            let current_target = SignId::new(dom.current_target).ok_or_else(|| {
                Error::new(
                    Status::InvalidHandle,
                    "DOM event has invalid current_target sign",
                )
            })?;
            let listener = ListenerId::new(dom.listener)
                .ok_or_else(|| Error::new(Status::InvalidHandle, "DOM event has zero listener"))?;
            // SAFETY: Spans are borrowed for the callback lifetime `'a`.
            let name = unsafe { borrow_str(dom.name) }?;
            let content_type = unsafe { borrow_str(dom.content_type) }?;
            let bytes = unsafe { borrow_bytes(dom.payload) }?;
            let out_actions = if dom.out_actions.is_null() {
                None
            } else {
                // SAFETY: Non-null writable pointer provided by host for this callback.
                Some(unsafe { &mut *dom.out_actions })
            };
            Ok(Event::Dom(DomEvent {
                target: SignId::new(dom.target),
                current_target,
                listener,
                phase: EventPhase::from_raw(dom.phase),
                timestamp_ms: dom.timestamp_ms,
                tag: dom.tag,
                name,
                payload: Payload {
                    content_type,
                    bytes,
                },
                out_actions,
            }))
        }
        sys::LYNX_EVENT_INVOKE_RESULT => {
            if (event.struct_size as usize) < mem::size_of::<sys::LynxEvent>() {
                return Err(Error::new(
                    Status::InvalidArgument,
                    "native invoke result event struct_size is too small",
                ));
            }
            // SAFETY: Tag verified as `LYNX_EVENT_INVOKE_RESULT`.
            let inv = unsafe { event.data.invoke_result };
            let tag = NonZeroU64::new(inv.tag).ok_or_else(|| {
                Error::new(Status::InvalidArgument, "invoke result event has zero tag")
            })?;
            // SAFETY: Spans are borrowed for the callback lifetime `'a`.
            let content_type = unsafe { borrow_str(inv.content_type) }?;
            let bytes = unsafe { borrow_bytes(inv.payload) }?;
            let result = if inv.call_status == sys::LYNX_STATUS_OK {
                Ok(Payload {
                    content_type,
                    bytes,
                })
            } else {
                Err(Error::from_status(inv.call_status, "invoke"))
            };
            Ok(Event::InvokeResult(InvokeResult { tag, result }))
        }
        other => Ok(Event::Unknown(other)),
    }
}

unsafe extern "C" fn on_mount_trampoline<H, F>(
    init_userdata: *mut c_void,
    renderer: sys::LynxRenderer,
    root: sys::LynxSign,
    status: sys::LynxStatus,
    out_app_state: *mut *mut c_void,
) -> sys::LynxStatus
where
    H: Handler,
    F: FnOnce(&mut Context, Dispatcher<H>) -> Result<H, Error> + Send + 'static,
{
    if init_userdata.is_null() {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    }
    // Always reclaim `MountBox` first so cancellation / failure never leaks `init`.
    // SAFETY: `init_userdata` came from `Box::into_raw(Box::new(MountBox))` in `create_renderer`.
    let MountBox {
        vtable,
        alive,
        sync_mount_error,
        init,
        ..
    } = unsafe { *Box::from_raw(init_userdata.cast::<MountBox<H, F>>()) };

    if status != sys::LYNX_STATUS_OK || renderer == 0 || out_app_state.is_null() {
        alive.store(false, Ordering::Release);
        return if status == sys::LYNX_STATUS_OK {
            sys::LYNX_STATUS_INVALID_ARGUMENT
        } else {
            status
        };
    }

    let Some(root_sign) = SignId::new(root) else {
        alive.store(false, Ordering::Release);
        return sys::LYNX_STATUS_HOST_ERROR;
    };

    let mut ctx = Context {
        vtable,
        renderer,
        root: root_sign,
        alive: Arc::clone(&alive),
        _not_send_sync: PhantomData,
    };
    let dispatcher = Dispatcher {
        post: vtable.post,
        renderer,
        alive: Arc::clone(&alive),
        _handler: PhantomData,
    };

    let outcome = catch_unwind(AssertUnwindSafe(|| init(&mut ctx, dispatcher)));
    match outcome {
        Ok(Ok(handler)) => {
            let state = Box::new(AppState {
                in_callback: AtomicBool::new(false),
                poisoned: AtomicBool::new(false),
                owner: thread::current().id(),
                pending_events: RefCell::new(VecDeque::new()),
                ctx,
                handler,
            });
            unsafe { *out_app_state = Box::into_raw(state).cast::<c_void>() };
            sys::LYNX_STATUS_OK
        }
        Ok(Err(err)) => {
            let code = err.status.to_raw();
            alive.store(false, Ordering::Release);
            *sync_mount_error.lock().unwrap_or_else(|p| p.into_inner()) = Some(err);
            code
        }
        Err(_) => {
            alive.store(false, Ordering::Release);
            *sync_mount_error.lock().unwrap_or_else(|p| p.into_inner()) =
                Some(Error::new(Status::Panic, "panic inside on_mount"));
            sys::LYNX_STATUS_PANIC
        }
    }
}

/// Delivers events that arrived reentrantly while an outer renderer callback held the
/// callback guard. Runs on the TASM thread with exclusive access to `ctx` / `handler`.
unsafe fn drain_pending_events<H: Handler>(ptr: *mut AppState<H>) -> Result<(), Error> {
    loop {
        let next = unsafe { (&*ptr).pending_events.borrow_mut().pop_front() };
        let Some(event) = next else {
            return Ok(());
        };
        // SAFETY: only called on the owner thread while `in_callback` is held.
        let ctx = unsafe { &mut *ptr::addr_of_mut!((*ptr).ctx) };
        let handler = unsafe { &mut *ptr::addr_of_mut!((*ptr).handler) };
        match event {
            OwnedEvent::Dom {
                target,
                current_target,
                listener,
                phase,
                timestamp_ms,
                tag,
                name,
                content_type,
                bytes,
            } => {
                let event = Event::Dom(DomEvent {
                    target,
                    current_target,
                    listener,
                    phase,
                    timestamp_ms,
                    tag,
                    name: &name,
                    payload: Payload {
                        content_type: &content_type,
                        bytes: &bytes,
                    },
                    // The native dispatch already completed before deferred delivery, so
                    // propagation actions cannot affect it; deferred events are delivered
                    // as observation-only callbacks.
                    out_actions: None,
                });
                handler.on_event(ctx, event)?;
            }
            OwnedEvent::InvokeResult { tag, result } => {
                let event = match &result {
                    Ok((content_type, bytes)) => Event::InvokeResult(InvokeResult {
                        tag,
                        result: Ok(Payload {
                            content_type,
                            bytes,
                        }),
                    }),
                    Err(err) => Event::InvokeResult(InvokeResult {
                        tag,
                        result: Err(err.clone()),
                    }),
                };
                handler.on_event(ctx, event)?;
            }
        }
    }
}

unsafe extern "C" fn on_event_trampoline<H: Handler>(
    app_state: *mut c_void,
    renderer: sys::LynxRenderer,
    raw_event: *const sys::LynxEvent,
) -> sys::LynxStatus {
    if app_state.is_null() || renderer == 0 {
        return sys::LYNX_STATUS_INVALID_RENDERER;
    }
    let ptr = app_state.cast::<AppState<H>>();

    // SAFETY: `app_state` points to a live `AppState<H>` on the TASM thread until `on_unmount`.
    unsafe {
        if *ptr::addr_of!((*ptr).owner) != thread::current().id() {
            return sys::LYNX_STATUS_WRONG_THREAD;
        }
        let in_callback = &*ptr::addr_of!((*ptr).in_callback);
        if in_callback
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            // Native operations such as `invoke("scrollTo")` can synchronously emit DOM
            // events while this thread is already inside a renderer callback. Copy and
            // queue the event; the outer callback drains it once it regains exclusive
            // access to `ctx` / `handler`.
            let event = match decode_event(raw_event) {
                Ok(event) => event,
                Err(err) => return err.status.to_raw(),
            };
            if let Some(event) = own_event(event) {
                (*ptr).pending_events.borrow_mut().push_back(event);
            }
            return sys::LYNX_STATUS_OK;
        }
        let _guard = ReentryGuard(in_callback);

        if (*ptr::addr_of!((*ptr).poisoned)).load(Ordering::Acquire) {
            return sys::LYNX_STATUS_HOST_ERROR;
        }

        let ctx = &mut *ptr::addr_of_mut!((*ptr).ctx);
        if ctx.renderer != renderer {
            return sys::LYNX_STATUS_INVALID_RENDERER;
        }

        let event = match decode_event(raw_event) {
            Ok(event) => event,
            Err(err) => return err.status.to_raw(),
        };
        if matches!(event, Event::Unknown(_)) {
            return sys::LYNX_STATUS_OK;
        }

        let handler = &mut *ptr::addr_of_mut!((*ptr).handler);
        let outcome = catch_unwind(AssertUnwindSafe(|| handler.on_event(ctx, event)));

        match outcome {
            Ok(Ok(())) => match catch_unwind(AssertUnwindSafe(|| drain_pending_events(ptr))) {
                Ok(Ok(())) => sys::LYNX_STATUS_OK,
                Ok(Err(err)) => err.status.to_raw(),
                Err(_) => {
                    (*ptr::addr_of!((*ptr).poisoned)).store(true, Ordering::Release);
                    sys::LYNX_STATUS_PANIC
                }
            },
            Ok(Err(err)) => err.status.to_raw(),
            Err(_) => {
                (*ptr::addr_of!((*ptr).poisoned)).store(true, Ordering::Release);
                sys::LYNX_STATUS_PANIC
            }
        }
    }
}

unsafe extern "C" fn on_unmount_trampoline<H: Handler>(app_state: *mut c_void) {
    if app_state.is_null() {
        return;
    }
    // SAFETY: Called once on the TASM thread for `app_state` returned by `on_mount_trampoline`.
    // Dropping `Box<AppState<H>>` here ensures `!Send` `H` is dropped strictly on the TASM thread.
    let state = unsafe { Box::from_raw(app_state.cast::<AppState<H>>()) };
    state.ctx.alive.store(false, Ordering::Release);
    let _ = catch_unwind(AssertUnwindSafe(move || drop(state)));
}

unsafe extern "C" fn task_trampoline<H, F>(
    app_state: *mut c_void,
    renderer: sys::LynxRenderer,
    task_userdata: *mut c_void,
    status: sys::LynxStatus,
) where
    H: Handler,
    F: FnOnce(&mut Context, &mut H) -> Result<(), Error> + Send + 'static,
{
    if task_userdata.is_null() {
        return;
    }
    // Always reclaim `task` first so cancellation / early-exit never leaks.
    // SAFETY: `task_userdata` came from `Box::into_raw(Box::new(task))` in `post_raw`.
    let task = unsafe { Box::from_raw(task_userdata.cast::<F>()) };

    if status != sys::LYNX_STATUS_OK || app_state.is_null() || renderer == 0 {
        drop(task);
        return;
    }

    let ptr = app_state.cast::<AppState<H>>();
    // SAFETY: Live callback on TASM thread with `status == OK`.
    unsafe {
        if *ptr::addr_of!((*ptr).owner) != thread::current().id() {
            drop(task);
            return;
        }
        let in_callback = &*ptr::addr_of!((*ptr).in_callback);
        if in_callback
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            drop(task);
            return;
        }
        let _guard = ReentryGuard(in_callback);

        if (*ptr::addr_of!((*ptr).poisoned)).load(Ordering::Acquire) {
            drop(task);
            return;
        }

        let ctx = &mut *ptr::addr_of_mut!((*ptr).ctx);
        if ctx.renderer != renderer {
            drop(task);
            return;
        }

        let handler = &mut *ptr::addr_of_mut!((*ptr).handler);
        let outcome = catch_unwind(AssertUnwindSafe(|| task(ctx, handler)));
        if outcome.is_err() {
            (*ptr::addr_of!((*ptr).poisoned)).store(true, Ordering::Release);
        } else {
            // Deliver events emitted synchronously by native operations inside the task
            // (e.g. `scroll` triggered by `invoke("scrollTo")`).
            let drained = catch_unwind(AssertUnwindSafe(|| drain_pending_events(ptr)));
            if !matches!(drained, Ok(Ok(()))) {
                (*ptr::addr_of!((*ptr).poisoned)).store(true, Ordering::Release);
            }
        }
    }
}

#[doc(hidden)]
pub mod __native_export {
    use std::ffi::c_void;
    use std::ptr;

    use crate::{Context, Dispatcher, Error, Handler, HostId, RendererApi, sys};

    struct BoxedRenderer {
        destroy: Box<dyn FnOnce()>,
    }

    /// Mounts a handler behind the opaque C ABI handle returned by [`crate::export_handler!`].
    ///
    /// # Safety
    ///
    /// `get_api` must satisfy the `include/lynx_renderer.h` contract required by
    /// [`RendererApi::from_get_api`].
    pub unsafe fn mount<H, F>(
        symbol: &str,
        host_token: u64,
        get_api: sys::LynxRendererGetApiFn,
        init: F,
    ) -> *mut c_void
    where
        H: Handler,
        F: FnOnce(&mut Context, Dispatcher<H>) -> Result<H, Error> + Send + 'static,
    {
        let Some(host) = HostId::new(host_token) else {
            return ptr::null_mut();
        };
        // SAFETY: Forwarded caller obligation.
        let Ok(api) = (unsafe { RendererApi::from_get_api(get_api) }) else {
            return ptr::null_mut();
        };
        match api.create_renderer(host, init) {
            Ok(renderer) => {
                let boxed = Box::new(BoxedRenderer {
                    destroy: Box::new(move || {
                        let _ = renderer.destroy();
                    }),
                });
                Box::into_raw(boxed).cast::<c_void>()
            }
            Err(err) => {
                eprintln!("[lynx-renderer] export `{symbol}` failed to mount: {err}");
                ptr::null_mut()
            }
        }
    }

    /// Destroys a handle previously returned by [`mount`]. Null is a safe no-op.
    ///
    /// # Safety
    ///
    /// `renderer_ptr` must be either null or a live handle returned by [`mount`] that has not
    /// already been destroyed.
    pub unsafe fn destroy(renderer_ptr: *mut c_void) {
        if renderer_ptr.is_null() {
            return;
        }
        // SAFETY: Forwarded caller obligation.
        let boxed = unsafe { Box::from_raw(renderer_ptr.cast::<BoxedRenderer>()) };
        (boxed.destroy)();
    }
}
