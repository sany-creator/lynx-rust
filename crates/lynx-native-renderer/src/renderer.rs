use std::ffi::c_void;
use std::fmt;
use std::marker::PhantomData;
use std::mem;
use std::num::NonZeroU64;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{self, NonNull};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, ThreadId};

use lynx_native_renderer_sys as sys;

use crate::query::ElementQuery;
use crate::types::{
    Capabilities, DomEvent, Error, Event, EventPhase, Extension, HostId, InvokeResult,
    ListenerFlags, ListenerId, NodeRelation, Payload, SignId, Status, StyleSheetId, Value,
    bytes_to_raw, str_to_raw,
};

#[derive(Clone, Copy)]
struct ValidatedApi {
    capabilities: Capabilities,
    acquire: sys::LynxAcquireFn,
    release: sys::LynxReleaseFn,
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
    /// Resolves and validates the V1 `LynxRendererApi` function table from a `lynx_renderer_get_api` symbol.
    ///
    /// # Safety
    ///
    /// `get_api` must obey the `include/lynx_renderer.h` contract and return a pointer to a
    /// static-lifetime, properly aligned `LynxRendererApi` table (or null if unsupported).
    pub unsafe fn from_get_api(get_api: sys::LynxRendererGetApiFn) -> Result<Self, Error> {
        // SAFETY: Forwarded caller obligation.
        let raw_ptr = unsafe { get_api(sys::LYNX_RENDERER_ABI_VERSION) };
        if raw_ptr.is_null() {
            return Err(Error::new(
                Status::Unsupported,
                "native renderer ABI v1 is unavailable",
            ));
        }

        // SAFETY: Contract guarantees a readable, aligned header at `raw_ptr`.
        let header = unsafe { ptr::read(raw_ptr.cast::<sys::LynxRendererApiHeader>()) };
        if header.abi_version != sys::LYNX_RENDERER_ABI_VERSION {
            return Err(Error::new(
                Status::Unsupported,
                format!(
                    "unsupported native renderer ABI version {}",
                    header.abi_version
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
        let raw = unsafe { ptr::read(raw_ptr.cast::<sys::LynxRendererApi>()) };
        let req = |name: &'static str| {
            Error::new(
                Status::Unsupported,
                format!("native renderer API function `{name}` is null"),
            )
        };

        let vtable = ValidatedApi {
            capabilities: Capabilities::from_bits(raw.capabilities),
            acquire: raw.acquire.ok_or_else(|| req("acquire"))?,
            release: raw.release.ok_or_else(|| req("release"))?,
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

    /// Queries a host-global (session-independent) optional extension.
    pub fn extension<E: Extension>(&self) -> Option<E> {
        let ptr = unsafe { (self.vtable.get_extension)(0, str_to_raw(E::NAME), E::MIN_VERSION) };
        if ptr.is_null() {
            return None;
        }
        // SAFETY: `get_extension` returned a non-null pointer for `(E::NAME, E::MIN_VERSION)`.
        unsafe { E::from_raw(ptr) }
    }

    /// Acquires an exclusive renderer session bound to the current (owner) thread.
    pub fn acquire<H: Handler>(&self, host: HostId, handler: H) -> Result<Renderer<H>, Error> {
        let placeholder_root = SignId::new(0).expect("non-negative constant");
        let alive = Arc::new(AtomicBool::new(false));
        let boxed = Box::new(SessionInner {
            in_callback: AtomicBool::new(false),
            poisoned: AtomicBool::new(false),
            owner: thread::current().id(),
            core: SessionCore {
                vtable: self.vtable,
                renderer: 0,
                root: placeholder_root,
                alive: Arc::clone(&alive),
            },
            handler,
        });
        let raw_inner = Box::into_raw(boxed);

        let config = sys::LynxSessionConfig {
            struct_size: mem::size_of::<sys::LynxSessionConfig>() as u32,
            flags: 0,
            userdata: raw_inner.cast::<c_void>(),
            on_event: Some(on_event_trampoline::<H>),
        };
        let mut session = sys::LynxSession::default();

        // SAFETY: `raw_inner` is heap-pinned and valid; `config` and `session` are valid for the call.
        let status = unsafe {
            (self.vtable.acquire)(
                host.get(),
                ptr::addr_of!(config),
                ptr::addr_of_mut!(session),
            )
        };
        if status != sys::LYNX_STATUS_OK {
            // SAFETY: Acquisition failed, host did not retain `raw_inner`.
            unsafe { drop(Box::from_raw(raw_inner)) };
            return Err(Error::from_status(status, "acquire"));
        }

        let Some(root) = SignId::new(session.root) else {
            // SAFETY: Host returned a nonzero renderer with invalid root; clean up renderer then box.
            if session.renderer != 0 {
                let _ = unsafe { (self.vtable.release)(session.renderer) };
            }
            unsafe { drop(Box::from_raw(raw_inner)) };
            return Err(Error::new(
                Status::HostError,
                "native acquire returned an invalid root sign",
            ));
        };
        if session.renderer == 0 {
            // SAFETY: Host returned invalid zero renderer handle; free our allocation.
            unsafe { drop(Box::from_raw(raw_inner)) };
            return Err(Error::new(
                Status::HostError,
                "native acquire returned a zero renderer handle",
            ));
        }

        // SAFETY: No callbacks can run synchronously during acquire; fill session fields before marking live.
        unsafe {
            let core_ptr = ptr::addr_of_mut!((*raw_inner).core);
            (*core_ptr).renderer = session.renderer;
            (*core_ptr).root = root;
        }
        alive.store(true, Ordering::Release);

        Ok(Renderer {
            inner: Some(NonNull::new(raw_inner).expect("Box::into_raw is non-null")),
            _not_send_sync: PhantomData,
        })
    }
}

/// Receives host events (`Event::Dom` and `Event::InvokeResult`) on the owner thread.
pub trait Handler: 'static {
    fn on_event(&mut self, ctx: &mut Context<'_>, event: Event<'_>) -> Result<(), Error>;
}

impl<F> Handler for F
where
    F: FnMut(&mut Context<'_>, Event<'_>) -> Result<(), Error> + 'static,
{
    fn on_event(&mut self, ctx: &mut Context<'_>, event: Event<'_>) -> Result<(), Error> {
        self(ctx, event)
    }
}

struct SessionCore {
    vtable: ValidatedApi,
    renderer: sys::LynxRenderer,
    root: SignId,
    alive: Arc<AtomicBool>,
}

struct SessionInner<H: Handler> {
    in_callback: AtomicBool,
    poisoned: AtomicBool,
    owner: ThreadId,
    core: SessionCore,
    handler: H,
}

struct ReentryGuard<'a>(&'a AtomicBool);

impl Drop for ReentryGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Thread-safe handle cloned from [`Renderer<H>`] to post closures onto the owner thread.
///
/// `Dispatcher<H>` is `Send + Sync` even when `H` is `!Send + !Sync`, because posted closures
/// are executed exclusively on the renderer's owner thread.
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

// SAFETY: `post` is the single thread-safe C ABI function, `renderer` is an opaque handle,
// `alive` is an Arc<AtomicBool>, and `H` is only ever touched on the owner thread.
unsafe impl<H: Handler> Send for Dispatcher<H> {}
unsafe impl<H: Handler> Sync for Dispatcher<H> {}

impl<H: Handler> Dispatcher<H> {
    /// Schedules `task` to run on the renderer's owner thread with direct mutable access to
    /// `(&mut Context<'_>, &mut H)`.
    ///
    /// If the renderer is released before `task` runs, `task` is cleanly dropped without running.
    pub fn post<F>(&self, task: F) -> Result<(), Error>
    where
        F: FnOnce(&mut Context<'_>, &mut H) -> Result<(), Error> + Send + 'static,
    {
        if !self.alive.load(Ordering::Acquire) {
            return Err(Error::new(
                Status::InvalidSession,
                "renderer session is already released",
            ));
        }

        let raw_task = Box::into_raw(Box::new(task)).cast::<c_void>();
        // SAFETY: `post` is thread-safe and obeys the exactly-once ownership contract.
        let status = unsafe { (self.post)(self.renderer, Some(task_trampoline::<H, F>), raw_task) };
        if status != sys::LYNX_STATUS_OK {
            // SAFETY: Non-OK return guarantees `task_trampoline` will NOT be invoked.
            unsafe { drop(Box::from_raw(raw_task.cast::<F>())) };
            return Err(Error::from_status(status, "post"));
        }
        Ok(())
    }
}

/// Owner-thread rendering context (`!Send`, `!Sync`).
///
/// Wraps the validated C function table directly with zero shadow DOM and zero allocations.
pub struct Context<'a> {
    core: &'a mut SessionCore,
    _not_send_sync: PhantomData<Rc<()>>,
}

impl Context<'_> {
    pub const fn root(&self) -> SignId {
        self.core.root
    }

    pub const fn capabilities(&self) -> Capabilities {
        self.core.vtable.capabilities
    }

    /// Raw session renderer handle for invoking validated [`Extension`] C tables.
    pub const fn raw_renderer(&self) -> sys::LynxRenderer {
        self.core.renderer
    }

    /// Queries an optional named, versioned extension scoped to this renderer session.
    pub fn extension<E: Extension>(&self) -> Option<E> {
        let ptr = unsafe {
            (self.core.vtable.get_extension)(
                self.core.renderer,
                str_to_raw(E::NAME),
                E::MIN_VERSION,
            )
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
            (self.core.vtable.create_element)(
                self.core.renderer,
                str_to_raw(tag),
                ptr::addr_of_mut!(raw),
            )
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
            (self.core.vtable.create_raw_text)(
                self.core.renderer,
                str_to_raw(text),
                ptr::addr_of_mut!(raw),
            )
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
        let status = unsafe {
            (self.core.vtable.set_raw_text)(self.core.renderer, sign.get(), str_to_raw(text))
        };
        check_status(status, "set_raw_text")
    }

    pub fn append_child(&mut self, parent: SignId, child: SignId) -> Result<(), Error> {
        let status = unsafe {
            (self.core.vtable.append_child)(self.core.renderer, parent.get(), child.get())
        };
        check_status(status, "append_child")
    }

    pub fn insert_before(&mut self, anchor: SignId, child: SignId) -> Result<(), Error> {
        let status = unsafe {
            (self.core.vtable.insert_before)(self.core.renderer, anchor.get(), child.get())
        };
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
        let status = unsafe { (self.core.vtable.remove_node)(self.core.renderer, sign.get()) };
        check_status(status, "remove_node")
    }

    pub fn destroy_node(&mut self, sign: SignId) -> Result<(), Error> {
        let status = unsafe { (self.core.vtable.destroy_node)(self.core.renderer, sign.get()) };
        check_status(status, "destroy_node")
    }

    pub fn related_node(
        &self,
        sign: SignId,
        relation: NodeRelation,
    ) -> Result<Option<SignId>, Error> {
        let mut raw = sys::LYNX_INVALID_SIGN;
        let status = unsafe {
            (self.core.vtable.get_related_node)(
                self.core.renderer,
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
            (self.core.vtable.set_attribute)(
                self.core.renderer,
                sign.get(),
                str_to_raw(name),
                ptr::addr_of!(raw_val),
            )
        };
        check_status(status, "set_attribute")
    }

    pub fn remove_attr(&mut self, sign: SignId, name: &str) -> Result<(), Error> {
        let status = unsafe {
            (self.core.vtable.set_attribute)(
                self.core.renderer,
                sign.get(),
                str_to_raw(name),
                ptr::null(),
            )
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
            (self.core.vtable.set_style)(
                self.core.renderer,
                sign.get(),
                str_to_raw(property),
                ptr::addr_of!(raw_val),
            )
        };
        check_status(status, "set_style")
    }

    pub fn reset_style(&mut self, sign: SignId, property: &str) -> Result<(), Error> {
        let status = unsafe {
            (self.core.vtable.set_style)(
                self.core.renderer,
                sign.get(),
                str_to_raw(property),
                ptr::null(),
            )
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
            (self.core.vtable.add_style_sheet)(
                self.core.renderer,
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
        let status =
            unsafe { (self.core.vtable.remove_style_sheet)(self.core.renderer, sheet.get()) };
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
            (self.core.vtable.add_event_listener)(
                self.core.renderer,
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
        let status =
            unsafe { (self.core.vtable.remove_event_listener)(self.core.renderer, listener.get()) };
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
            (self.core.vtable.invoke)(
                self.core.renderer,
                sign.get(),
                str_to_raw(method),
                params_ptr,
                tag.map_or(0, NonZeroU64::get),
            )
        };
        check_status(status, "invoke")
    }

    pub fn flush(&mut self) -> Result<(), Error> {
        let status = unsafe { (self.core.vtable.flush)(self.core.renderer) };
        check_status(status, "flush")
    }
}

/// Error returned by [`Renderer::release`], preserving the owned handler `H` while implementing
/// `Debug`/`Display`/`Error` even when `H` is not `Debug` (e.g. closures).
pub struct ReleaseError<H> {
    pub error: Error,
    pub handler: H,
}

impl<H> fmt::Debug for ReleaseError<H> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReleaseError")
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

impl<H> fmt::Display for ReleaseError<H> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.error.fmt(f)
    }
}

impl<H> std::error::Error for ReleaseError<H> {}

impl<H> From<ReleaseError<H>> for Error {
    fn from(value: ReleaseError<H>) -> Self {
        value.error
    }
}

/// Owning renderer session (`!Send`, `!Sync`).
///
/// Heap-pins its internal state so moving `Renderer<H>` never invalidates the C `userdata` pointer.
/// Dropping `Renderer<H>` marks [`Dispatcher<H>`] inactive, calls `release()`, and then drops `H`.
pub struct Renderer<H: Handler> {
    inner: Option<NonNull<SessionInner<H>>>,
    _not_send_sync: PhantomData<Rc<()>>,
}

impl<H: Handler> Renderer<H> {
    fn inner_ptr(&self) -> *mut SessionInner<H> {
        self.inner
            .expect("Renderer inner is live until release/drop")
            .as_ptr()
    }

    pub fn root(&self) -> SignId {
        let ptr = self.inner_ptr();
        // SAFETY: `root` is immutable after acquire and we are on the owner thread (`!Send`).
        unsafe { (*ptr::addr_of!((*ptr).core)).root }
    }

    pub fn capabilities(&self) -> Capabilities {
        let ptr = self.inner_ptr();
        // SAFETY: `vtable` is immutable after acquire.
        unsafe { (*ptr::addr_of!((*ptr).core)).vtable.capabilities }
    }

    /// Returns a `Clone + Send + Sync` [`Dispatcher<H>`] for posting tasks from background threads.
    pub fn dispatcher(&self) -> Dispatcher<H> {
        let ptr = self.inner_ptr();
        // SAFETY: `core.vtable.post`, `core.renderer`, and `core.alive` are immutable/atomic.
        unsafe {
            let core = &*ptr::addr_of!((*ptr).core);
            Dispatcher {
                post: core.vtable.post,
                renderer: core.renderer,
                alive: Arc::clone(&core.alive),
                _handler: PhantomData,
            }
        }
    }

    /// Runs `f` synchronously on the owner thread with disjoint access to `(&mut Context<'_>, &mut H)`.
    pub fn with<R>(&mut self, f: impl FnOnce(&mut Context<'_>, &mut H) -> R) -> Result<R, Error> {
        let ptr = self.inner_ptr();
        // SAFETY: `owner`, `in_callback`, and `poisoned` are accessed via raw projections before any `&mut`.
        unsafe {
            if *ptr::addr_of!((*ptr).owner) != thread::current().id() {
                return Err(Error::new(
                    Status::WrongThread,
                    "renderer called off owner thread",
                ));
            }
            let in_callback = &*ptr::addr_of!((*ptr).in_callback);
            if in_callback
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                return Err(Error::new(
                    Status::Reentrant,
                    "renderer is already executing a callback",
                ));
            }
            let _guard = ReentryGuard(in_callback);
            if (*ptr::addr_of!((*ptr).poisoned)).load(Ordering::Acquire) {
                return Err(Error::new(
                    Status::HostError,
                    "renderer session is poisoned after a prior panic",
                ));
            }
            let core = &mut *ptr::addr_of_mut!((*ptr).core);
            let handler = &mut *ptr::addr_of_mut!((*ptr).handler);
            let mut ctx = Context {
                core,
                _not_send_sync: PhantomData,
            };
            Ok(f(&mut ctx, handler))
        }
    }

    /// Consumes the renderer, releases the native session, and returns the owned handler `H`.
    pub fn release(mut self) -> Result<H, ReleaseError<H>> {
        let (result, handler) = self.release_inner();
        match result {
            Ok(()) => Ok(handler),
            Err(error) => Err(ReleaseError { error, handler }),
        }
    }

    fn release_inner(&mut self) -> (Result<(), Error>, H) {
        let ptr = self
            .inner
            .take()
            .expect("Renderer inner is taken at most once")
            .as_ptr();

        let (release_fn, renderer) = unsafe {
            let core = &*ptr::addr_of!((*ptr).core);
            core.alive.store(false, Ordering::Release);
            (core.vtable.release, core.renderer)
        };

        // SAFETY: Marking `alive = false` and calling `release` ensures no callbacks touch `ptr` afterwards.
        let status = unsafe { release_fn(renderer) };
        let result = check_status(status, "release");

        // SAFETY: `release` has returned; no host callbacks can access `ptr` again.
        let boxed = unsafe { Box::from_raw(ptr) };
        (result, boxed.handler)
    }
}

impl<H: Handler> Drop for Renderer<H> {
    fn drop(&mut self) {
        if self.inner.is_some() {
            let _ = self.release_inner();
        }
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

unsafe extern "C" fn on_event_trampoline<H: Handler>(
    userdata: *mut c_void,
    renderer: sys::LynxRenderer,
    raw_event: *const sys::LynxEvent,
) -> sys::LynxStatus {
    if userdata.is_null() || renderer == 0 {
        return sys::LYNX_STATUS_INVALID_SESSION;
    }
    let ptr = userdata.cast::<SessionInner<H>>();

    // SAFETY: `userdata` points to a live heap-pinned `SessionInner<H>` until `release()` returns.
    unsafe {
        if *ptr::addr_of!((*ptr).owner) != thread::current().id() {
            return sys::LYNX_STATUS_WRONG_THREAD;
        }
        let in_callback = &*ptr::addr_of!((*ptr).in_callback);
        if in_callback
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return sys::LYNX_STATUS_REENTRANT;
        }
        let _guard = ReentryGuard(in_callback);

        if (*ptr::addr_of!((*ptr).poisoned)).load(Ordering::Acquire) {
            return sys::LYNX_STATUS_HOST_ERROR;
        }

        let core = &mut *ptr::addr_of_mut!((*ptr).core);
        if core.renderer != renderer {
            return sys::LYNX_STATUS_INVALID_SESSION;
        }

        let event = match decode_event(raw_event) {
            Ok(event) => event,
            Err(err) => return err.status.to_raw(),
        };
        if matches!(event, Event::Unknown(_)) {
            return sys::LYNX_STATUS_OK;
        }

        let handler = &mut *ptr::addr_of_mut!((*ptr).handler);
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let mut ctx = Context {
                core,
                _not_send_sync: PhantomData,
            };
            handler.on_event(&mut ctx, event)
        }));

        match outcome {
            Ok(Ok(())) => sys::LYNX_STATUS_OK,
            Ok(Err(err)) => err.status.to_raw(),
            Err(_) => {
                (*ptr::addr_of!((*ptr).poisoned)).store(true, Ordering::Release);
                sys::LYNX_STATUS_PANIC
            }
        }
    }
}

unsafe extern "C" fn task_trampoline<H, F>(
    session_userdata: *mut c_void,
    renderer: sys::LynxRenderer,
    task_userdata: *mut c_void,
    status: sys::LynxStatus,
) where
    H: Handler,
    F: FnOnce(&mut Context<'_>, &mut H) -> Result<(), Error> + Send + 'static,
{
    if task_userdata.is_null() {
        return;
    }
    // Always reclaim `task` first so cancellation / early-exit never leaks.
    // SAFETY: `task_userdata` came from `Box::into_raw(Box::new(task))` in `Dispatcher::post`.
    let task = unsafe { Box::from_raw(task_userdata.cast::<F>()) };

    if status != sys::LYNX_STATUS_OK || session_userdata.is_null() || renderer == 0 {
        drop(task);
        return;
    }

    let ptr = session_userdata.cast::<SessionInner<H>>();
    // SAFETY: Live callback on owner thread with `status == OK`.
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

        let core = &mut *ptr::addr_of_mut!((*ptr).core);
        if core.renderer != renderer {
            drop(task);
            return;
        }

        let handler = &mut *ptr::addr_of_mut!((*ptr).handler);
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let mut ctx = Context {
                core,
                _not_send_sync: PhantomData,
            };
            task(&mut ctx, handler)
        }));
        if outcome.is_err() {
            (*ptr::addr_of!((*ptr).poisoned)).store(true, Ordering::Release);
        }
    }
}
