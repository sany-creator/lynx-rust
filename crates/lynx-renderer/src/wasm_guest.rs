//! `wasm32` guest backend for `lynx-renderer`.
//!
//! Maps [`Context`], [`Dispatcher`], and [`ElementQuery`] 1:1 onto flat Wasm host imports
//! under module `"lynx_renderer"` with zero shadow DOM and zero intermediate batch encoding.

use std::alloc::{Layout, alloc, dealloc};
use std::cell::RefCell;
use std::collections::HashMap;
use std::marker::PhantomData;
use std::num::NonZeroU64;
use std::rc::Rc;

use lynx_renderer_sys as sys;

use crate::types::{
    Capabilities, DomEvent, Error, Event, EventPhase, InvokeResult, ListenerFlags, ListenerId,
    NodeRelation, Payload, SignId, Status, StyleSheetId, Value,
};
use crate::wasm_abi;

#[link(wasm_import_module = "lynx_renderer")]
unsafe extern "C" {
    #[link_name = "capabilities"]
    fn host_capabilities() -> u64;
    #[link_name = "create_element"]
    fn host_create_element(tag_ptr: u32, tag_len: u32, out_sign: *mut i32) -> u32;
    #[link_name = "create_raw_text"]
    fn host_create_raw_text(text_ptr: u32, text_len: u32, out_sign: *mut i32) -> u32;
    #[link_name = "set_raw_text"]
    fn host_set_raw_text(sign: i32, text_ptr: u32, text_len: u32) -> u32;
    #[link_name = "append_child"]
    fn host_append_child(parent: i32, child: i32) -> u32;
    #[link_name = "insert_before"]
    fn host_insert_before(anchor: i32, child: i32) -> u32;
    #[link_name = "remove_node"]
    fn host_remove_node(sign: i32) -> u32;
    #[link_name = "destroy_node"]
    fn host_destroy_node(sign: i32) -> u32;
    #[link_name = "get_related_node"]
    fn host_get_related_node(sign: i32, relation: u32, out_sign: *mut i32) -> u32;
    #[link_name = "set_attribute"]
    fn host_set_attribute(
        sign: i32,
        name_ptr: u32,
        name_len: u32,
        val_tag: u32,
        val_i64: i64,
        val_f64: f64,
        val_ptr: u32,
        val_len: u32,
    ) -> u32;
    #[link_name = "set_style"]
    fn host_set_style(
        sign: i32,
        prop_ptr: u32,
        prop_len: u32,
        val_tag: u32,
        val_i64: i64,
        val_f64: f64,
        val_ptr: u32,
        val_len: u32,
    ) -> u32;
    #[link_name = "add_style_sheet"]
    fn host_add_style_sheet(
        ct_ptr: u32,
        ct_len: u32,
        data_ptr: u32,
        data_len: u32,
        out_id: *mut u32,
    ) -> u32;
    #[link_name = "remove_style_sheet"]
    fn host_remove_style_sheet(sheet: u32) -> u32;
    #[link_name = "add_event_listener"]
    fn host_add_event_listener(
        sign: i32,
        name_ptr: u32,
        name_len: u32,
        flags: u32,
        tag: u64,
        out_id: *mut u32,
    ) -> u32;
    #[link_name = "remove_event_listener"]
    fn host_remove_event_listener(listener: u32) -> u32;
    #[link_name = "invoke"]
    fn host_invoke(
        sign: i32,
        method_ptr: u32,
        method_len: u32,
        val_tag: u32,
        val_i64: i64,
        val_f64: f64,
        val_ptr: u32,
        val_len: u32,
        tag: u64,
    ) -> u32;
    #[link_name = "flush"]
    fn host_flush() -> u32;
    #[link_name = "post"]
    fn host_post(task_id: u64) -> u32;
    #[link_name = "has_element_query"]
    fn host_has_element_query() -> u32;
    #[link_name = "query_position_info"]
    fn host_query_position_info(sign: i32, out_ptr: *mut f32) -> u32;
}

fn check_status(status: sys::LynxStatus, operation: &'static str) -> Result<(), Error> {
    if status == sys::LYNX_STATUS_OK {
        Ok(())
    } else {
        Err(Error::from_status(status, operation))
    }
}

fn str_parts(s: &str) -> (u32, u32) {
    if s.is_empty() {
        (0, 0)
    } else {
        (s.as_ptr() as u32, s.len() as u32)
    }
}

fn bytes_parts(b: &[u8]) -> (u32, u32) {
    if b.is_empty() {
        (0, 0)
    } else {
        (b.as_ptr() as u32, b.len() as u32)
    }
}

fn encode_value(value: Value<'_>) -> (u32, i64, f64, u32, u32) {
    match value {
        Value::Null => (sys::LYNX_VALUE_NULL, 0, 0.0, 0, 0),
        Value::Bool(b) => (sys::LYNX_VALUE_BOOL, i64::from(b), 0.0, 0, 0),
        Value::I64(v) => (sys::LYNX_VALUE_I64, v, 0.0, 0, 0),
        Value::F64(v) => (sys::LYNX_VALUE_F64, 0, v, 0, 0),
        Value::Str(s) => {
            let (p, l) = str_parts(s);
            (sys::LYNX_VALUE_STR, 0, 0.0, p, l)
        }
        Value::Bytes(b) => {
            let (p, l) = bytes_parts(b);
            (sys::LYNX_VALUE_BYTES, 0, 0.0, p, l)
        }
        Value::Json(j) => {
            let (p, l) = str_parts(j);
            (sys::LYNX_VALUE_JSON, 0, 0.0, p, l)
        }
    }
}

/// Receives host events (`Event::Dom` and `Event::InvokeResult`) on the TASM thread.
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

/// Layout box metrics returned by [`ElementQuery::position_info`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ElementPositionInfo {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub padding_left: f32,
    pub padding_top: f32,
    pub padding_right: f32,
    pub padding_bottom: f32,
    pub margin_left: f32,
    pub margin_top: f32,
    pub margin_right: f32,
    pub margin_bottom: f32,
    pub border_left_width: f32,
    pub border_top_width: f32,
    pub border_right_width: f32,
    pub border_bottom_width: f32,
}

/// Read-only element query handle backed by the host's `ElementQuery` extension.
#[derive(Clone, Copy)]
pub struct ElementQuery;

impl ElementQuery {
    pub fn position_info(
        &self,
        _ctx: &Context,
        sign: SignId,
    ) -> Result<ElementPositionInfo, Error> {
        let mut buf = [0.0f32; 16];
        // SAFETY: `buf` has 16 `f32` slots in Wasm linear memory.
        let status = unsafe { host_query_position_info(sign.get(), buf.as_mut_ptr()) };
        check_status(status, "element_query.position_info")?;
        Ok(ElementPositionInfo {
            left: buf[0],
            top: buf[1],
            width: buf[2],
            height: buf[3],
            padding_left: buf[4],
            padding_top: buf[5],
            padding_right: buf[6],
            padding_bottom: buf[7],
            margin_left: buf[8],
            margin_top: buf[9],
            margin_right: buf[10],
            margin_bottom: buf[11],
            border_left_width: buf[12],
            border_top_width: buf[13],
            border_right_width: buf[14],
            border_bottom_width: buf[15],
        })
    }
}

/// Guest-side handle to the host renderer context on the TASM thread.
pub struct Context {
    root: SignId,
    capabilities: Capabilities,
    _not_send_sync: PhantomData<Rc<()>>,
}

impl Context {
    pub const fn root(&self) -> SignId {
        self.root
    }

    pub const fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    pub fn element_query(&self) -> Option<ElementQuery> {
        // SAFETY: Pure host capability query.
        if unsafe { host_has_element_query() } != 0 {
            Some(ElementQuery)
        } else {
            None
        }
    }

    pub fn create_element(&mut self, tag: &str) -> Result<SignId, Error> {
        let (ptr, len) = str_parts(tag);
        let mut raw = sys::LYNX_INVALID_SIGN;
        let status = unsafe { host_create_element(ptr, len, &mut raw) };
        check_status(status, "create_element")?;
        SignId::new(raw).ok_or_else(|| {
            Error::new(
                Status::HostError,
                "host create_element returned an invalid sign",
            )
        })
    }

    pub fn create_raw_text(&mut self, text: &str) -> Result<SignId, Error> {
        let (ptr, len) = str_parts(text);
        let mut raw = sys::LYNX_INVALID_SIGN;
        let status = unsafe { host_create_raw_text(ptr, len, &mut raw) };
        check_status(status, "create_raw_text")?;
        SignId::new(raw).ok_or_else(|| {
            Error::new(
                Status::HostError,
                "host create_raw_text returned an invalid sign",
            )
        })
    }

    pub fn set_raw_text(&mut self, sign: SignId, text: &str) -> Result<(), Error> {
        let (ptr, len) = str_parts(text);
        let status = unsafe { host_set_raw_text(sign.get(), ptr, len) };
        check_status(status, "set_raw_text")
    }

    pub fn append_child(&mut self, parent: SignId, child: SignId) -> Result<(), Error> {
        let status = unsafe { host_append_child(parent.get(), child.get()) };
        check_status(status, "append_child")
    }

    pub fn insert_before(&mut self, anchor: SignId, child: SignId) -> Result<(), Error> {
        let status = unsafe { host_insert_before(anchor.get(), child.get()) };
        check_status(status, "insert_before")
    }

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
        let status = unsafe { host_remove_node(sign.get()) };
        check_status(status, "remove_node")
    }

    pub fn destroy_node(&mut self, sign: SignId) -> Result<(), Error> {
        let status = unsafe { host_destroy_node(sign.get()) };
        check_status(status, "destroy_node")
    }

    pub fn related_node(
        &self,
        sign: SignId,
        relation: NodeRelation,
    ) -> Result<Option<SignId>, Error> {
        let mut raw = sys::LYNX_INVALID_SIGN;
        let status = unsafe { host_get_related_node(sign.get(), relation.to_raw(), &mut raw) };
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

    pub fn set_attr<'a>(
        &mut self,
        sign: SignId,
        name: &str,
        value: impl Into<Value<'a>>,
    ) -> Result<(), Error> {
        let (np, nl) = str_parts(name);
        let (vt, vi, vf, vp, vl) = encode_value(value.into());
        let status = unsafe { host_set_attribute(sign.get(), np, nl, vt, vi, vf, vp, vl) };
        check_status(status, "set_attribute")
    }

    pub fn remove_attr(&mut self, sign: SignId, name: &str) -> Result<(), Error> {
        let (np, nl) = str_parts(name);
        let status = unsafe {
            host_set_attribute(
                sign.get(),
                np,
                nl,
                wasm_abi::VALUE_TAG_REMOVE,
                0,
                0.0,
                0,
                0,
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
        let (pp, pl) = str_parts(property);
        let (vt, vi, vf, vp, vl) = encode_value(value.into());
        let status = unsafe { host_set_style(sign.get(), pp, pl, vt, vi, vf, vp, vl) };
        check_status(status, "set_style")
    }

    pub fn reset_style(&mut self, sign: SignId, property: &str) -> Result<(), Error> {
        let (pp, pl) = str_parts(property);
        let status = unsafe {
            host_set_style(
                sign.get(),
                pp,
                pl,
                wasm_abi::VALUE_TAG_REMOVE,
                0,
                0.0,
                0,
                0,
            )
        };
        check_status(status, "set_style")
    }

    pub fn add_style_sheet(
        &mut self,
        content_type: &str,
        data: &[u8],
    ) -> Result<StyleSheetId, Error> {
        let (cp, cl) = str_parts(content_type);
        let (dp, dl) = bytes_parts(data);
        let mut raw = 0u32;
        let status = unsafe { host_add_style_sheet(cp, cl, dp, dl, &mut raw) };
        check_status(status, "add_style_sheet")?;
        StyleSheetId::new(raw).ok_or_else(|| {
            Error::new(
                Status::HostError,
                "host add_style_sheet returned a zero stylesheet handle",
            )
        })
    }

    pub fn remove_style_sheet(&mut self, sheet: StyleSheetId) -> Result<(), Error> {
        let status = unsafe { host_remove_style_sheet(sheet.get()) };
        check_status(status, "remove_style_sheet")
    }

    pub fn add_event_listener(
        &mut self,
        sign: SignId,
        name: &str,
        flags: ListenerFlags,
        tag: u64,
    ) -> Result<ListenerId, Error> {
        let (np, nl) = str_parts(name);
        let mut raw = 0u32;
        let status =
            unsafe { host_add_event_listener(sign.get(), np, nl, flags.bits(), tag, &mut raw) };
        check_status(status, "add_event_listener")?;
        ListenerId::new(raw).ok_or_else(|| {
            Error::new(
                Status::HostError,
                "host add_event_listener returned a zero listener handle",
            )
        })
    }

    pub fn remove_event_listener(&mut self, listener: ListenerId) -> Result<(), Error> {
        let status = unsafe { host_remove_event_listener(listener.get()) };
        check_status(status, "remove_event_listener")
    }

    pub fn invoke<'a>(
        &mut self,
        sign: SignId,
        method: &str,
        params: impl Into<Value<'a>>,
        tag: Option<NonZeroU64>,
    ) -> Result<(), Error> {
        let (mp, ml) = str_parts(method);
        let (vt, vi, vf, vp, vl) = encode_value(params.into());
        let raw_tag = tag.map_or(0, NonZeroU64::get);
        let status = unsafe { host_invoke(sign.get(), mp, ml, vt, vi, vf, vp, vl, raw_tag) };
        check_status(status, "invoke")
    }

    pub fn flush(&mut self) -> Result<(), Error> {
        let status = unsafe { host_flush() };
        check_status(status, "flush")
    }
}

// ---- Guest-side Dispatcher & Runtime Slot ----

type ErasedTask = Box<dyn FnOnce(&mut Context, &mut dyn ErasedHandler) -> Result<(), Error>>;

trait ErasedHandler {
    fn on_event(&mut self, ctx: &mut Context, event: Event<'_>) -> Result<(), Error>;
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any;
}

impl<H: Handler> ErasedHandler for H {
    fn on_event(&mut self, ctx: &mut Context, event: Event<'_>) -> Result<(), Error> {
        Handler::on_event(self, ctx, event)
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

struct GuestSlot {
    ctx: Context,
    handler: Box<dyn ErasedHandler>,
}

thread_local! {
    static GUEST_SLOT: RefCell<Option<GuestSlot>> = const { RefCell::new(None) };
    static TASK_QUEUE: RefCell<HashMap<u64, ErasedTask>> = RefCell::new(HashMap::new());
    static NEXT_TASK_ID: RefCell<u64> = const { RefCell::new(1) };
}

/// Schedules closures onto the host's TASM thread via `lynx_renderer::post`.
pub struct Dispatcher<H: Handler> {
    _handler: PhantomData<fn(&mut H)>,
}

impl<H: Handler> Clone for Dispatcher<H> {
    fn clone(&self) -> Self {
        Self {
            _handler: PhantomData,
        }
    }
}

// SAFETY: Wasm32 guest is single-threaded; `Dispatcher` holds no mutable state.
unsafe impl<H: Handler> Send for Dispatcher<H> {}
unsafe impl<H: Handler> Sync for Dispatcher<H> {}

impl<H: Handler> Dispatcher<H> {
    pub fn post<F>(&self, task: F) -> Result<(), Error>
    where
        F: FnOnce(&mut Context, &mut H) -> Result<(), Error> + Send + 'static,
    {
        let task_id = NEXT_TASK_ID.with(|cell| {
            let mut id = cell.borrow_mut();
            let current = *id;
            *id = current.wrapping_add(1).max(1);
            current
        });
        let erased: ErasedTask = Box::new(move |ctx, handler| {
            let concrete = handler.as_any_mut().downcast_mut::<H>().ok_or_else(|| {
                Error::new(Status::InternalError, "wasm guest handler type mismatch")
            })?;
            task(ctx, concrete)
        });
        TASK_QUEUE.with(|q| {
            q.borrow_mut().insert(task_id, erased);
        });
        let status = unsafe { host_post(task_id) };
        if status != sys::LYNX_STATUS_OK {
            TASK_QUEUE.with(|q| {
                q.borrow_mut().remove(&task_id);
            });
            return Err(Error::from_status(status, "post"));
        }
        Ok(())
    }
}

// ---- Guest Export Runtime Helpers ----

#[doc(hidden)]
pub mod __wasm_runtime {
    use super::*;

    pub fn alloc_bytes(size: u32) -> u32 {
        if size == 0 {
            return 0;
        }
        let Ok(layout) = Layout::from_size_align(size as usize, 8) else {
            return 0;
        };
        // SAFETY: `size > 0` and alignment is a valid power of two.
        unsafe { alloc(layout) as u32 }
    }

    pub fn dealloc_bytes(ptr: u32, size: u32) {
        if ptr == 0 || size == 0 {
            return;
        }
        let Ok(layout) = Layout::from_size_align(size as usize, 8) else {
            return;
        };
        // SAFETY: `ptr` and `size` match a prior `alloc_bytes` call.
        unsafe { dealloc(ptr as *mut u8, layout) };
    }

    pub fn mount<H, F>(root_sign: i32, init: F) -> u32
    where
        H: Handler,
        F: FnOnce(&mut Context, Dispatcher<H>) -> Result<H, Error>,
    {
        let Some(root) = SignId::new(root_sign) else {
            return sys::LYNX_STATUS_INVALID_ARGUMENT;
        };
        let capabilities = Capabilities::from_bits(unsafe { host_capabilities() });
        let mut ctx = Context {
            root,
            capabilities,
            _not_send_sync: PhantomData,
        };
        let dispatcher = Dispatcher::<H> {
            _handler: PhantomData,
        };
        match init(&mut ctx, dispatcher) {
            Ok(handler) => {
                GUEST_SLOT.with(|slot| {
                    *slot.borrow_mut() = Some(GuestSlot {
                        ctx,
                        handler: Box::new(handler),
                    });
                });
                sys::LYNX_STATUS_OK
            }
            Err(err) => err.status.to_raw(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub unsafe fn on_dom_event(
        target: i32,
        current_target: i32,
        listener: u32,
        phase: u32,
        timestamp_ms: i64,
        tag: u64,
        name_ptr: u32,
        name_len: u32,
        ct_ptr: u32,
        ct_len: u32,
        payload_ptr: u32,
        payload_len: u32,
        out_actions_ptr: u32,
    ) -> u32 {
        let Some(current_target) = SignId::new(current_target) else {
            return sys::LYNX_STATUS_INVALID_HANDLE;
        };
        let Some(listener) = ListenerId::new(listener) else {
            return sys::LYNX_STATUS_INVALID_HANDLE;
        };
        let name = match unsafe { slice_str(name_ptr, name_len) } {
            Ok(s) => s,
            Err(code) => return code,
        };
        let content_type = match unsafe { slice_str(ct_ptr, ct_len) } {
            Ok(s) => s,
            Err(code) => return code,
        };
        let bytes = unsafe { slice_bytes(payload_ptr, payload_len) };
        let mut actions = 0u32;
        let event = Event::Dom(DomEvent {
            target: SignId::new(target),
            current_target,
            listener,
            phase: EventPhase::from_raw(phase),
            timestamp_ms,
            tag,
            name,
            payload: Payload {
                content_type,
                bytes,
            },
            out_actions: if out_actions_ptr != 0 {
                Some(&mut actions)
            } else {
                None
            },
        });

        let status = dispatch_event(event);
        if out_actions_ptr != 0 {
            // SAFETY: Host passed a valid writable `u32` address in guest memory.
            unsafe { *(out_actions_ptr as *mut u32) = actions };
        }
        status
    }

    pub unsafe fn on_invoke_result(
        tag: u64,
        call_status: u32,
        ct_ptr: u32,
        ct_len: u32,
        payload_ptr: u32,
        payload_len: u32,
    ) -> u32 {
        let Some(tag) = NonZeroU64::new(tag) else {
            return sys::LYNX_STATUS_INVALID_ARGUMENT;
        };
        let content_type = match unsafe { slice_str(ct_ptr, ct_len) } {
            Ok(s) => s,
            Err(code) => return code,
        };
        let bytes = unsafe { slice_bytes(payload_ptr, payload_len) };
        let result = if call_status == sys::LYNX_STATUS_OK {
            Ok(Payload {
                content_type,
                bytes,
            })
        } else {
            Err(Error::from_status(call_status, "invoke"))
        };
        dispatch_event(Event::InvokeResult(InvokeResult { tag, result }))
    }

    pub fn run_task(task_id: u64) -> u32 {
        let Some(task) = TASK_QUEUE.with(|q| q.borrow_mut().remove(&task_id)) else {
            return sys::LYNX_STATUS_OK;
        };
        GUEST_SLOT.with(|slot| {
            let Ok(mut guard) = slot.try_borrow_mut() else {
                return sys::LYNX_STATUS_REENTRANT;
            };
            let Some(state) = guard.as_mut() else {
                return sys::LYNX_STATUS_INVALID_RENDERER;
            };
            match task(&mut state.ctx, &mut *state.handler) {
                Ok(()) => sys::LYNX_STATUS_OK,
                Err(err) => err.status.to_raw(),
            }
        })
    }

    pub fn unmount() {
        TASK_QUEUE.with(|q| q.borrow_mut().clear());
        GUEST_SLOT.with(|slot| {
            let _ = slot.borrow_mut().take();
        });
    }

    fn dispatch_event(event: Event<'_>) -> u32 {
        GUEST_SLOT.with(|slot| {
            let Ok(mut guard) = slot.try_borrow_mut() else {
                return sys::LYNX_STATUS_REENTRANT;
            };
            let Some(state) = guard.as_mut() else {
                return sys::LYNX_STATUS_INVALID_RENDERER;
            };
            match state.handler.on_event(&mut state.ctx, event) {
                Ok(()) => sys::LYNX_STATUS_OK,
                Err(err) => err.status.to_raw(),
            }
        })
    }

    unsafe fn slice_bytes<'a>(ptr: u32, len: u32) -> &'a [u8] {
        if len == 0 || ptr == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(ptr as *const u8, len as usize) }
        }
    }

    unsafe fn slice_str<'a>(ptr: u32, len: u32) -> Result<&'a str, u32> {
        let bytes = unsafe { slice_bytes(ptr, len) };
        std::str::from_utf8(bytes).map_err(|_| sys::LYNX_STATUS_INVALID_ARGUMENT)
    }
}

/// Exports the 7 standard Wasm guest entry points (`lynx_wasm_*`) for a `lynx_renderer::Handler`.
#[macro_export]
macro_rules! export_wasm_guest {
    ($init:expr) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn lynx_wasm_alloc(size: u32) -> u32 {
            $crate::__wasm_runtime::alloc_bytes(size)
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn lynx_wasm_dealloc(ptr: u32, size: u32) {
            $crate::__wasm_runtime::dealloc_bytes(ptr, size)
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn lynx_wasm_mount(root_sign: i32) -> u32 {
            $crate::__wasm_runtime::mount(root_sign, $init)
        }

        #[allow(clippy::too_many_arguments)]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn lynx_wasm_on_dom_event(
            target: i32,
            current_target: i32,
            listener: u32,
            phase: u32,
            timestamp_ms: i64,
            tag: u64,
            name_ptr: u32,
            name_len: u32,
            ct_ptr: u32,
            ct_len: u32,
            payload_ptr: u32,
            payload_len: u32,
            out_actions_ptr: u32,
        ) -> u32 {
            unsafe {
                $crate::__wasm_runtime::on_dom_event(
                    target,
                    current_target,
                    listener,
                    phase,
                    timestamp_ms,
                    tag,
                    name_ptr,
                    name_len,
                    ct_ptr,
                    ct_len,
                    payload_ptr,
                    payload_len,
                    out_actions_ptr,
                )
            }
        }

        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn lynx_wasm_on_invoke_result(
            tag: u64,
            call_status: u32,
            ct_ptr: u32,
            ct_len: u32,
            payload_ptr: u32,
            payload_len: u32,
        ) -> u32 {
            unsafe {
                $crate::__wasm_runtime::on_invoke_result(
                    tag,
                    call_status,
                    ct_ptr,
                    ct_len,
                    payload_ptr,
                    payload_len,
                )
            }
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn lynx_wasm_run_task(task_id: u64) -> u32 {
            $crate::__wasm_runtime::run_task(task_id)
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn lynx_wasm_unmount() {
            $crate::__wasm_runtime::unmount()
        }
    };
}
