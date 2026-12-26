//! Pure-Rust [`wasmi`] host implementing [`lynx_renderer::Handler`] for dynamic Wasm pages.
//!
//! Exposes the minimal primitive API mirroring `lynx_dioxus::mount`:
//! - [`mount(&api, host, wasm_bytes)`]
//! - [`mount_with_options(&api, host, wasm_bytes, options)`]
//!
//! Wasm guests interact directly with the host's [`lynx_renderer::Context`] on the TASM thread
//! via 20 flat host imports under module `"lynx_renderer"` (zero shadow DOM, zero FlatBuffers).

#![deny(unsafe_op_in_unsafe_fn)]

use std::marker::PhantomData;
use std::num::NonZeroU64;
use std::ptr::NonNull;
use std::rc::Rc;

use lynx_renderer::{
    Context, Dispatcher, Error, Event, Handler, HostId, ListenerFlags, ListenerId, Mountable,
    NodeRelation, Renderer, RendererApi, SignId, Status, StyleSheetId, Value, sys, wasm_abi,
};
use wasmi::{
    Caller, Config, Engine, ExternType, Func, Linker, Memory, Module, Store, TypedFunc, Val,
    ValType,
};

/// Runtime sizing options for a Wasm guest instance.
///
/// Kept as advisory hints for API compatibility; the pure-Rust `wasmi` backend uses its own
/// managed stack and linear memory growth.
#[derive(Clone, Copy, Debug)]
pub struct WasmOptions {
    /// Advisory Wasm operand stack size hint in bytes (default: 256 KiB).
    pub stack_size: u32,
    /// Advisory auxiliary heap size hint in bytes (default: 1 MiB).
    pub heap_size: u32,
}

impl Default for WasmOptions {
    fn default() -> Self {
        Self {
            stack_size: 256 * 1024,
            heap_size: 1024 * 1024,
        }
    }
}

/// Mountable dynamic Wasm application bundling `.wasm` bytecode and [`WasmOptions`].
#[derive(Clone, Debug)]
pub struct WasmApp {
    wasm_bytes: Vec<u8>,
    options: WasmOptions,
}

impl WasmApp {
    pub fn new(wasm_bytes: impl Into<Vec<u8>>) -> Self {
        Self {
            wasm_bytes: wasm_bytes.into(),
            options: WasmOptions::default(),
        }
    }

    pub fn with_options(mut self, options: WasmOptions) -> Self {
        self.options = options;
        self
    }

    pub fn with_stack_size(mut self, stack_size: u32) -> Self {
        self.options.stack_size = stack_size;
        self
    }

    pub fn with_heap_size(mut self, heap_size: u32) -> Self {
        self.options.heap_size = heap_size;
        self
    }
}

impl Mountable for WasmApp {
    type Handler = WasmHandler;

    fn mount(self, api: &RendererApi, host: HostId) -> Result<Renderer<Self::Handler>, Error> {
        mount_with_options(api, host, self.wasm_bytes, self.options)
    }

    fn try_clone(&self) -> Option<Self> {
        Some(self.clone())
    }
}

/// Mounts a Wasm guest module (`.wasm` bytecode) onto any Lynx [`HostId`] via [`RendererApi`].
///
/// Callable from **any thread**. The returned [`Renderer<WasmHandler>`] is `Send + Sync`, while
/// the `wasmi` store and instance live strictly on the host's TASM thread.
pub fn mount(
    api: &RendererApi,
    host: HostId,
    wasm_bytes: impl Into<Vec<u8>>,
) -> Result<Renderer<WasmHandler>, Error> {
    mount_with_options(api, host, wasm_bytes, WasmOptions::default())
}

/// Mounts a Wasm guest module with custom [`WasmOptions`].
pub fn mount_with_options(
    api: &RendererApi,
    host: HostId,
    wasm_bytes: impl Into<Vec<u8>>,
    options: WasmOptions,
) -> Result<Renderer<WasmHandler>, Error> {
    let bytes = wasm_bytes.into();
    api.create_renderer(host, move |ctx, dispatcher| {
        WasmHandler::mount_inner(ctx, dispatcher, bytes, options)
    })
}

struct HostState {
    dispatcher: Dispatcher<WasmHandler>,
    memory: Option<Memory>,
    active_ctx: Option<NonNull<Context>>,
}

impl HostState {
    fn with_ctx<R>(
        &mut self,
        f: impl FnOnce(&mut Context, &Dispatcher<WasmHandler>) -> R,
    ) -> Option<R> {
        let mut ctx_ptr = self.active_ctx?;
        // SAFETY: `active_ctx` is only set for the synchronous duration of a guest call on the
        // TASM thread where `Context` is exclusively borrowed, and is cleared on drop.
        let ctx = unsafe { ctx_ptr.as_mut() };
        Some(f(ctx, &self.dispatcher))
    }
}

/// TASM-thread-exclusive `wasmi` host implementing [`lynx_renderer::Handler`].
pub struct WasmHandler {
    store: Store<HostState>,
    memory: Option<Memory>,
    mounted: bool,
    fn_alloc: TypedFunc<u32, u32>,
    fn_dealloc: TypedFunc<(u32, u32), ()>,
    fn_on_dom_event: Func,
    fn_on_invoke_result: TypedFunc<(u64, u32, u32, u32, u32, u32), u32>,
    fn_run_task: TypedFunc<u64, u32>,
    fn_unmount: TypedFunc<(), ()>,
    _not_send_sync: PhantomData<Rc<()>>,
}

impl WasmHandler {
    fn mount_inner(
        ctx: &mut Context,
        dispatcher: Dispatcher<Self>,
        wasm_bytes: Vec<u8>,
        options: WasmOptions,
    ) -> Result<Self, Error> {
        if wasm_bytes.is_empty() {
            return Err(Error::new(
                Status::InvalidArgument,
                "wasm module buffer is empty",
            ));
        }
        if u32::try_from(wasm_bytes.len()).is_err() {
            return Err(Error::new(
                Status::InvalidArgument,
                "wasm module exceeds 4 GiB",
            ));
        }

        let _ = options;
        let mut config = Config::default();
        config.wasm_simd(true);

        let engine = Engine::new(&config);
        let module = Module::new(&engine, &wasm_bytes)
            .map_err(|err| Error::new(Status::HostError, format!("wasmi load failed: {err}")))?;

        let mut linker = Linker::<HostState>::new(&engine);
        register_host_imports(&mut linker)?;

        let mut store = Store::new(
            &engine,
            HostState {
                dispatcher,
                memory: None,
                active_ctx: None,
            },
        );

        // Stub out unused non-lynx_renderer imports (e.g. transitive `__wbindgen_placeholder__`
        // symbols emitted by wasm-bindgen) so instantiation succeeds while calling them traps.
        for import in module.imports() {
            let import_mod = import.module();
            let import_name = import.name();
            if import_mod == wasm_abi::IMPORT_MODULE
                || linker.get(&store, import_mod, import_name).is_some()
            {
                continue;
            }
            if let ExternType::Func(func_ty) = import.ty() {
                let mod_owned = import_mod.to_owned();
                let name_owned = import_name.to_owned();
                let stub = Func::new(&mut store, func_ty.clone(), move |_, _, _| {
                    Err(wasmi::Error::new(format!(
                        "unimplemented guest import `{mod_owned}::{name_owned}`"
                    )))
                });
                linker
                    .define(import_mod, import_name, stub)
                    .map_err(|err| {
                        Error::new(
                            Status::HostError,
                            format!(
                                "failed to stub guest import `{import_mod}::{import_name}`: {err}"
                            ),
                        )
                    })?;
            }
        }

        let instance = linker
            .instantiate_and_start(&mut store, &module)
            .map_err(|err| {
                Error::new(
                    Status::HostError,
                    format!("wasmi instantiate failed: {err}"),
                )
            })?;

        let memory = instance.get_memory(&store, "memory");
        store.data_mut().memory = memory;

        // ABI handshake: the guest must export its ABI revision and match the host's revision
        // before any other guest entry point is invoked.
        let abi_fn = instance
            .get_typed_func::<(), u32>(&store, wasm_abi::EXPORT_ABI_VERSION)
            .map_err(|_| {
                Error::new(
                    Status::Unsupported,
                    format!(
                        "wasm guest is missing required export `{}`; rebuild the guest with the current lynx-rust version",
                        wasm_abi::EXPORT_ABI_VERSION
                    ),
                )
            })?;
        let guest_abi_version = abi_fn.call(&mut store, ()).map_err(|err| {
            Error::new(
                Status::HostError,
                format!(
                    "wasm guest `{}` trapped: {err}",
                    wasm_abi::EXPORT_ABI_VERSION
                ),
            )
        })?;
        ensure_guest_abi_version(guest_abi_version)?;

        let fn_alloc = instance
            .get_typed_func::<u32, u32>(&store, wasm_abi::EXPORT_ALLOC)
            .map_err(|_| missing_export(wasm_abi::EXPORT_ALLOC))?;
        let fn_dealloc = instance
            .get_typed_func::<(u32, u32), ()>(&store, wasm_abi::EXPORT_DEALLOC)
            .map_err(|_| missing_export(wasm_abi::EXPORT_DEALLOC))?;
        let fn_mount = instance
            .get_typed_func::<i32, u32>(&store, wasm_abi::EXPORT_MOUNT)
            .map_err(|_| missing_export(wasm_abi::EXPORT_MOUNT))?;
        let fn_on_dom_event = instance
            .get_func(&store, wasm_abi::EXPORT_ON_DOM_EVENT)
            .ok_or_else(|| missing_export(wasm_abi::EXPORT_ON_DOM_EVENT))?;
        const EXPECTED_DOM_EVENT_PARAMS: &[ValType] = &[
            ValType::I32,
            ValType::I32,
            ValType::I32,
            ValType::I32,
            ValType::I64,
            ValType::I64,
            ValType::I32,
            ValType::I32,
            ValType::I32,
            ValType::I32,
            ValType::I32,
            ValType::I32,
            ValType::I32,
        ];
        let dom_event_ty = fn_on_dom_event.ty(&store);
        if dom_event_ty.params() != EXPECTED_DOM_EVENT_PARAMS
            || dom_event_ty.results() != [ValType::I32]
        {
            return Err(Error::new(
                Status::Unsupported,
                format!(
                    "wasm guest export `{}` has an incompatible signature",
                    wasm_abi::EXPORT_ON_DOM_EVENT
                ),
            ));
        }
        let fn_on_invoke_result = instance
            .get_typed_func::<(u64, u32, u32, u32, u32, u32), u32>(
                &store,
                wasm_abi::EXPORT_ON_INVOKE_RESULT,
            )
            .map_err(|_| missing_export(wasm_abi::EXPORT_ON_INVOKE_RESULT))?;
        let fn_run_task = instance
            .get_typed_func::<u64, u32>(&store, wasm_abi::EXPORT_RUN_TASK)
            .map_err(|_| missing_export(wasm_abi::EXPORT_RUN_TASK))?;
        let fn_unmount = instance
            .get_typed_func::<(), ()>(&store, wasm_abi::EXPORT_UNMOUNT)
            .map_err(|_| missing_export(wasm_abi::EXPORT_UNMOUNT))?;

        let mut handler = Self {
            store,
            memory,
            mounted: false,
            fn_alloc,
            fn_dealloc,
            fn_on_dom_event,
            fn_on_invoke_result,
            fn_run_task,
            fn_unmount,
            _not_send_sync: PhantomData,
        };

        let root_sign = ctx.root().get();
        let status = handler.with_active_ctx(ctx, |store| {
            fn_mount.call(store, root_sign).map_err(|err| {
                Error::new(
                    Status::HostError,
                    format!("wasmi `{}` trapped: {err}", wasm_abi::EXPORT_MOUNT),
                )
            })
        })?;
        if status != sys::LYNX_STATUS_OK {
            return Err(Error::new(
                Status::from_raw(status),
                format!("wasm guest mount failed with status {status}"),
            ));
        }
        handler.mounted = true;

        Ok(handler)
    }

    fn with_active_ctx<R>(
        &mut self,
        ctx: &mut Context,
        f: impl FnOnce(&mut Store<HostState>) -> R,
    ) -> R {
        struct ResetCtx<'a> {
            store: &'a mut Store<HostState>,
            prev: Option<NonNull<Context>>,
        }
        impl Drop for ResetCtx<'_> {
            fn drop(&mut self) {
                self.store.data_mut().active_ctx = self.prev;
            }
        }
        let prev = self.store.data_mut().active_ctx.replace(NonNull::from(ctx));
        let guard = ResetCtx {
            store: &mut self.store,
            prev,
        };
        f(guard.store)
    }

    fn run_task(&mut self, ctx: &mut Context, task_id: u64) -> Result<(), Error> {
        let fn_run_task = self.fn_run_task;
        let status = self.with_active_ctx(ctx, |store| {
            fn_run_task.call(store, task_id).map_err(|err| {
                Error::new(
                    Status::HostError,
                    format!("wasmi `{}` trapped: {err}", wasm_abi::EXPORT_RUN_TASK),
                )
            })
        })?;
        if status != sys::LYNX_STATUS_OK {
            return Err(Error::new(
                Status::from_raw(status),
                format!("wasm guest run_task failed with status {status}"),
            ));
        }
        Ok(())
    }

    fn guest_alloc(&mut self, size: u32) -> Result<u32, Error> {
        if size == 0 {
            return Ok(0);
        }
        let ptr = self.fn_alloc.call(&mut self.store, size).map_err(|err| {
            Error::new(
                Status::HostError,
                format!("wasmi `{}` trapped: {err}", wasm_abi::EXPORT_ALLOC),
            )
        })?;
        if ptr == 0 {
            return Err(Error::new(
                Status::ResourceExhausted,
                format!("wasm guest failed to allocate {size} bytes"),
            ));
        }
        Ok(ptr)
    }

    fn guest_dealloc(&mut self, ptr: u32, size: u32) {
        if ptr == 0 || size == 0 {
            return;
        }
        let _ = self.fn_dealloc.call(&mut self.store, (ptr, size));
    }

    fn copy_to_guest(&mut self, bytes: &[u8]) -> Result<(u32, u32), Error> {
        let len = u32::try_from(bytes.len())
            .map_err(|_| Error::new(Status::InvalidArgument, "event payload exceeds 4 GiB"))?;
        if len == 0 {
            return Ok((0, 0));
        }
        let Some(memory) = self.memory else {
            return Err(Error::new(
                Status::HostError,
                "wasm guest does not export linear memory",
            ));
        };
        let ptr = self.guest_alloc(len)?;
        if memory.write(&mut self.store, ptr as usize, bytes).is_err() {
            self.guest_dealloc(ptr, len);
            return Err(Error::new(
                Status::HostError,
                "wasm guest alloc returned invalid linear memory range",
            ));
        }
        Ok((ptr, len))
    }

    fn dealloc_all(&mut self, allocs: &[(u32, u32)]) {
        for &(ptr, len) in allocs.iter().rev() {
            self.guest_dealloc(ptr, len);
        }
    }
}

impl Handler for WasmHandler {
    fn on_event(&mut self, ctx: &mut Context, event: Event<'_>) -> Result<(), Error> {
        match event {
            Event::Dom(mut dom) => {
                let mut allocs = Vec::with_capacity(4);
                let name_buf = self.copy_to_guest(dom.name.as_bytes())?;
                allocs.push(name_buf);
                let ct_buf = match self.copy_to_guest(dom.payload.content_type.as_bytes()) {
                    Ok(buf) => {
                        allocs.push(buf);
                        buf
                    }
                    Err(err) => {
                        self.dealloc_all(&allocs);
                        return Err(err);
                    }
                };
                let payload_buf = match self.copy_to_guest(dom.payload.bytes) {
                    Ok(buf) => {
                        allocs.push(buf);
                        buf
                    }
                    Err(err) => {
                        self.dealloc_all(&allocs);
                        return Err(err);
                    }
                };
                let actions_buf = match self.copy_to_guest(&0u32.to_le_bytes()) {
                    Ok(buf) => {
                        allocs.push(buf);
                        buf
                    }
                    Err(err) => {
                        self.dealloc_all(&allocs);
                        return Err(err);
                    }
                };

                let args = [
                    Val::I32(dom.target.map_or(sys::LYNX_INVALID_SIGN, SignId::get)),
                    Val::I32(dom.current_target.get()),
                    Val::I32(dom.listener.get() as i32),
                    Val::I32(dom.phase.to_raw() as i32),
                    Val::I64(dom.timestamp_ms),
                    Val::I64(dom.tag as i64),
                    Val::I32(name_buf.0 as i32),
                    Val::I32(name_buf.1 as i32),
                    Val::I32(ct_buf.0 as i32),
                    Val::I32(ct_buf.1 as i32),
                    Val::I32(payload_buf.0 as i32),
                    Val::I32(payload_buf.1 as i32),
                    Val::I32(actions_buf.0 as i32),
                ];
                let mut results = [Val::I32(0)];
                let fn_on_dom_event = self.fn_on_dom_event;
                let call_res = self.with_active_ctx(ctx, |store| {
                    fn_on_dom_event
                        .call(store, &args, &mut results)
                        .map_err(|err| {
                            Error::new(
                                Status::HostError,
                                format!("wasmi `{}` trapped: {err}", wasm_abi::EXPORT_ON_DOM_EVENT),
                            )
                        })
                });

                if call_res.is_ok()
                    && actions_buf.0 != 0
                    && let Some(memory) = self.memory
                {
                    let mut raw = [0u8; 4];
                    if memory
                        .read(&self.store, actions_buf.0 as usize, &mut raw)
                        .is_ok()
                    {
                        let actions = u32::from_le_bytes(raw);
                        if (actions & sys::LYNX_EVENT_ACTION_STOP_PROPAGATION) != 0 {
                            dom.stop_propagation();
                        }
                        if (actions & sys::LYNX_EVENT_ACTION_STOP_IMMEDIATE_PROPAGATION) != 0 {
                            dom.stop_immediate_propagation();
                        }
                    }
                }

                self.dealloc_all(&allocs);
                call_res?;

                let status = results[0].i32().unwrap_or(0) as u32;
                if status != sys::LYNX_STATUS_OK {
                    return Err(Error::new(
                        Status::from_raw(status),
                        format!("wasm guest on_dom_event failed with status {status}"),
                    ));
                }
                Ok(())
            }
            Event::InvokeResult(res) => {
                let (call_status, ct_bytes, payload_bytes): (u32, &[u8], &[u8]) = match &res.result
                {
                    Ok(payload) => (
                        sys::LYNX_STATUS_OK,
                        payload.content_type.as_bytes(),
                        payload.bytes,
                    ),
                    Err(err) => (err.status.to_raw(), &[], &[]),
                };
                let mut allocs = Vec::with_capacity(2);
                let ct_buf = self.copy_to_guest(ct_bytes)?;
                allocs.push(ct_buf);
                let payload_buf = match self.copy_to_guest(payload_bytes) {
                    Ok(buf) => {
                        allocs.push(buf);
                        buf
                    }
                    Err(err) => {
                        self.dealloc_all(&allocs);
                        return Err(err);
                    }
                };

                let fn_on_invoke_result = self.fn_on_invoke_result;
                let call_res = self.with_active_ctx(ctx, |store| {
                    fn_on_invoke_result
                        .call(
                            store,
                            (
                                res.tag.get(),
                                call_status,
                                ct_buf.0,
                                ct_buf.1,
                                payload_buf.0,
                                payload_buf.1,
                            ),
                        )
                        .map_err(|err| {
                            Error::new(
                                Status::HostError,
                                format!(
                                    "wasmi `{}` trapped: {err}",
                                    wasm_abi::EXPORT_ON_INVOKE_RESULT
                                ),
                            )
                        })
                });

                self.dealloc_all(&allocs);
                let status = call_res?;
                if status != sys::LYNX_STATUS_OK {
                    return Err(Error::new(
                        Status::from_raw(status),
                        format!("wasm guest on_invoke_result failed with status {status}"),
                    ));
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

impl Drop for WasmHandler {
    fn drop(&mut self) {
        if self.mounted {
            let _ = self.fn_unmount.call(&mut self.store, ());
        }
    }
}

fn missing_export(name: &str) -> Error {
    Error::new(
        Status::Unsupported,
        format!("wasm guest is missing required export `{name}`"),
    )
}

fn ensure_guest_abi_version(guest_version: u32) -> Result<(), Error> {
    let guest_major = wasm_abi::abi_version_major(guest_version);
    let guest_minor = wasm_abi::abi_version_minor(guest_version);
    let host_major = wasm_abi::abi_version_major(wasm_abi::ABI_VERSION);
    let host_minor = wasm_abi::abi_version_minor(wasm_abi::ABI_VERSION);
    if guest_major == host_major {
        // Same major: minor versions are backward compatible in both directions.
        Ok(())
    } else {
        Err(Error::new(
            Status::Unsupported,
            format!(
                "wasm guest ABI version {guest_major}.{guest_minor} is incompatible with host ABI version {host_major}.{host_minor}: major versions must match"
            ),
        ))
    }
}

// ---- Guest Memory Access Helpers ----

fn read_bytes(mem: &[u8], ptr: u32, len: u32) -> Result<&[u8], u32> {
    if len == 0 {
        return Ok(&[]);
    }
    let start = ptr as usize;
    let end = start
        .checked_add(len as usize)
        .ok_or(sys::LYNX_STATUS_INVALID_ARGUMENT)?;
    mem.get(start..end).ok_or(sys::LYNX_STATUS_INVALID_ARGUMENT)
}

fn read_str(mem: &[u8], ptr: u32, len: u32) -> Result<&str, u32> {
    let bytes = read_bytes(mem, ptr, len)?;
    std::str::from_utf8(bytes).map_err(|_| sys::LYNX_STATUS_INVALID_ARGUMENT)
}

fn check_out_range(mem: &[u8], ptr: u32, len: usize) -> Result<(), u32> {
    if ptr == 0 {
        return Err(sys::LYNX_STATUS_INVALID_ARGUMENT);
    }
    let start = ptr as usize;
    let end = start
        .checked_add(len)
        .ok_or(sys::LYNX_STATUS_INVALID_ARGUMENT)?;
    if end > mem.len() {
        return Err(sys::LYNX_STATUS_INVALID_ARGUMENT);
    }
    Ok(())
}

fn write_bytes(mem: &mut [u8], ptr: u32, bytes: &[u8]) -> Result<(), u32> {
    if ptr == 0 {
        return Err(sys::LYNX_STATUS_INVALID_ARGUMENT);
    }
    let start = ptr as usize;
    let end = start
        .checked_add(bytes.len())
        .ok_or(sys::LYNX_STATUS_INVALID_ARGUMENT)?;
    let dst = mem
        .get_mut(start..end)
        .ok_or(sys::LYNX_STATUS_INVALID_ARGUMENT)?;
    dst.copy_from_slice(bytes);
    Ok(())
}

fn decode_value<'a>(
    mem: &'a [u8],
    val_tag: u32,
    val_i64: i64,
    val_f64: f64,
    val_ptr: u32,
    val_len: u32,
) -> Result<Option<Value<'a>>, u32> {
    match val_tag {
        wasm_abi::VALUE_TAG_REMOVE => Ok(None),
        sys::LYNX_VALUE_NULL => Ok(Some(Value::Null)),
        sys::LYNX_VALUE_BOOL => Ok(Some(Value::Bool(val_i64 != 0))),
        sys::LYNX_VALUE_I64 => Ok(Some(Value::I64(val_i64))),
        sys::LYNX_VALUE_F64 => Ok(Some(Value::F64(val_f64))),
        sys::LYNX_VALUE_STR => Ok(Some(Value::Str(read_str(mem, val_ptr, val_len)?))),
        sys::LYNX_VALUE_BYTES => Ok(Some(Value::Bytes(read_bytes(mem, val_ptr, val_len)?))),
        sys::LYNX_VALUE_JSON => Ok(Some(Value::Json(read_str(mem, val_ptr, val_len)?))),
        _ => Err(sys::LYNX_STATUS_INVALID_ARGUMENT),
    }
}

fn result_to_status(res: Result<(), Error>) -> u32 {
    match res {
        Ok(()) => sys::LYNX_STATUS_OK,
        Err(err) => err.status.to_raw(),
    }
}

fn relation_from_raw(raw: u32) -> Option<NodeRelation> {
    match raw {
        sys::LYNX_NODE_PARENT => Some(NodeRelation::Parent),
        sys::LYNX_NODE_FIRST_CHILD => Some(NodeRelation::FirstChild),
        sys::LYNX_NODE_LAST_CHILD => Some(NodeRelation::LastChild),
        sys::LYNX_NODE_PREV_SIBLING => Some(NodeRelation::PrevSibling),
        sys::LYNX_NODE_NEXT_SIBLING => Some(NodeRelation::NextSibling),
        _ => None,
    }
}

// ---- 20 Flat Host Import Registrations ----

fn register_host_imports(linker: &mut Linker<HostState>) -> Result<(), Error> {
    let m = wasm_abi::IMPORT_MODULE;
    let map_err = |err: wasmi::errors::LinkerError| {
        Error::new(
            Status::HostError,
            format!("failed to register wasmi host import: {err}"),
        )
    };

    linker
        .func_wrap(
            m,
            "capabilities",
            |mut caller: Caller<'_, HostState>| -> u64 {
                caller
                    .data_mut()
                    .with_ctx(|ctx, _| ctx.capabilities().bits())
                    .unwrap_or(0)
            },
        )
        .map_err(map_err)?;

    linker
        .func_wrap(
            m,
            "create_element",
            |mut caller: Caller<'_, HostState>, tag_ptr: u32, tag_len: u32, out_sign: u32| -> u32 {
                let Some(memory) = caller.data().memory else {
                    return sys::LYNX_STATUS_INVALID_ARGUMENT;
                };
                let (mem, host) = memory.data_and_store_mut(&mut caller);
                if let Err(code) = check_out_range(mem, out_sign, 4) {
                    return code;
                }
                let tag = match read_str(mem, tag_ptr, tag_len) {
                    Ok(s) => s,
                    Err(code) => return code,
                };
                let Some(res) = host.with_ctx(|ctx, _| ctx.create_element(tag)) else {
                    return sys::LYNX_STATUS_INVALID_RENDERER;
                };
                match res {
                    Ok(sign) => match write_bytes(mem, out_sign, &sign.get().to_le_bytes()) {
                        Ok(()) => sys::LYNX_STATUS_OK,
                        Err(code) => code,
                    },
                    Err(err) => err.status.to_raw(),
                }
            },
        )
        .map_err(map_err)?;

    linker
        .func_wrap(
            m,
            "create_raw_text",
            |mut caller: Caller<'_, HostState>,
             text_ptr: u32,
             text_len: u32,
             out_sign: u32|
             -> u32 {
                let Some(memory) = caller.data().memory else {
                    return sys::LYNX_STATUS_INVALID_ARGUMENT;
                };
                let (mem, host) = memory.data_and_store_mut(&mut caller);
                if let Err(code) = check_out_range(mem, out_sign, 4) {
                    return code;
                }
                let text = match read_str(mem, text_ptr, text_len) {
                    Ok(s) => s,
                    Err(code) => return code,
                };
                let Some(res) = host.with_ctx(|ctx, _| ctx.create_raw_text(text)) else {
                    return sys::LYNX_STATUS_INVALID_RENDERER;
                };
                match res {
                    Ok(sign) => match write_bytes(mem, out_sign, &sign.get().to_le_bytes()) {
                        Ok(()) => sys::LYNX_STATUS_OK,
                        Err(code) => code,
                    },
                    Err(err) => err.status.to_raw(),
                }
            },
        )
        .map_err(map_err)?;

    linker
        .func_wrap(
            m,
            "set_raw_text",
            |mut caller: Caller<'_, HostState>, sign: i32, text_ptr: u32, text_len: u32| -> u32 {
                let Some(sign) = SignId::new(sign) else {
                    return sys::LYNX_STATUS_INVALID_HANDLE;
                };
                let Some(memory) = caller.data().memory else {
                    return sys::LYNX_STATUS_INVALID_ARGUMENT;
                };
                let (mem, host) = memory.data_and_store_mut(&mut caller);
                let text = match read_str(mem, text_ptr, text_len) {
                    Ok(s) => s,
                    Err(code) => return code,
                };
                host.with_ctx(|ctx, _| result_to_status(ctx.set_raw_text(sign, text)))
                    .unwrap_or(sys::LYNX_STATUS_INVALID_RENDERER)
            },
        )
        .map_err(map_err)?;

    linker
        .func_wrap(
            m,
            "append_child",
            |mut caller: Caller<'_, HostState>, parent: i32, child: i32| -> u32 {
                let (Some(parent), Some(child)) = (SignId::new(parent), SignId::new(child)) else {
                    return sys::LYNX_STATUS_INVALID_HANDLE;
                };
                caller
                    .data_mut()
                    .with_ctx(|ctx, _| result_to_status(ctx.append_child(parent, child)))
                    .unwrap_or(sys::LYNX_STATUS_INVALID_RENDERER)
            },
        )
        .map_err(map_err)?;

    linker
        .func_wrap(
            m,
            "insert_before",
            |mut caller: Caller<'_, HostState>, anchor: i32, child: i32| -> u32 {
                let (Some(anchor), Some(child)) = (SignId::new(anchor), SignId::new(child)) else {
                    return sys::LYNX_STATUS_INVALID_HANDLE;
                };
                caller
                    .data_mut()
                    .with_ctx(|ctx, _| result_to_status(ctx.insert_before(anchor, child)))
                    .unwrap_or(sys::LYNX_STATUS_INVALID_RENDERER)
            },
        )
        .map_err(map_err)?;

    linker
        .func_wrap(
            m,
            "remove_node",
            |mut caller: Caller<'_, HostState>, sign: i32| -> u32 {
                let Some(sign) = SignId::new(sign) else {
                    return sys::LYNX_STATUS_INVALID_HANDLE;
                };
                caller
                    .data_mut()
                    .with_ctx(|ctx, _| result_to_status(ctx.remove_node(sign)))
                    .unwrap_or(sys::LYNX_STATUS_INVALID_RENDERER)
            },
        )
        .map_err(map_err)?;

    linker
        .func_wrap(
            m,
            "destroy_node",
            |mut caller: Caller<'_, HostState>, sign: i32| -> u32 {
                let Some(sign) = SignId::new(sign) else {
                    return sys::LYNX_STATUS_INVALID_HANDLE;
                };
                caller
                    .data_mut()
                    .with_ctx(|ctx, _| result_to_status(ctx.destroy_node(sign)))
                    .unwrap_or(sys::LYNX_STATUS_INVALID_RENDERER)
            },
        )
        .map_err(map_err)?;

    linker
        .func_wrap(
            m,
            "get_related_node",
            |mut caller: Caller<'_, HostState>, sign: i32, relation: u32, out_sign: u32| -> u32 {
                let Some(sign) = SignId::new(sign) else {
                    return sys::LYNX_STATUS_INVALID_HANDLE;
                };
                let Some(relation) = relation_from_raw(relation) else {
                    return sys::LYNX_STATUS_INVALID_ARGUMENT;
                };
                let Some(memory) = caller.data().memory else {
                    return sys::LYNX_STATUS_INVALID_ARGUMENT;
                };
                let (mem, host) = memory.data_and_store_mut(&mut caller);
                let Some(res) = host.with_ctx(|ctx, _| ctx.related_node(sign, relation)) else {
                    return sys::LYNX_STATUS_INVALID_RENDERER;
                };
                match res {
                    Ok(found) => {
                        let raw = found.map_or(sys::LYNX_INVALID_SIGN, SignId::get);
                        match write_bytes(mem, out_sign, &raw.to_le_bytes()) {
                            Ok(()) => sys::LYNX_STATUS_OK,
                            Err(code) => code,
                        }
                    }
                    Err(err) => err.status.to_raw(),
                }
            },
        )
        .map_err(map_err)?;

    linker
        .func_wrap(
            m,
            "set_attribute",
            |mut caller: Caller<'_, HostState>,
             sign: i32,
             name_ptr: u32,
             name_len: u32,
             val_tag: u32,
             val_i64: i64,
             val_f64: f64,
             val_ptr: u32,
             val_len: u32|
             -> u32 {
                let Some(sign) = SignId::new(sign) else {
                    return sys::LYNX_STATUS_INVALID_HANDLE;
                };
                let Some(memory) = caller.data().memory else {
                    return sys::LYNX_STATUS_INVALID_ARGUMENT;
                };
                let (mem, host) = memory.data_and_store_mut(&mut caller);
                let name = match read_str(mem, name_ptr, name_len) {
                    Ok(s) => s,
                    Err(code) => return code,
                };
                let value = match decode_value(mem, val_tag, val_i64, val_f64, val_ptr, val_len) {
                    Ok(v) => v,
                    Err(code) => return code,
                };
                host.with_ctx(|ctx, _| match value {
                    Some(v) => result_to_status(ctx.set_attr(sign, name, v)),
                    None => result_to_status(ctx.remove_attr(sign, name)),
                })
                .unwrap_or(sys::LYNX_STATUS_INVALID_RENDERER)
            },
        )
        .map_err(map_err)?;

    linker
        .func_wrap(
            m,
            "set_style",
            |mut caller: Caller<'_, HostState>,
             sign: i32,
             prop_ptr: u32,
             prop_len: u32,
             val_tag: u32,
             val_i64: i64,
             val_f64: f64,
             val_ptr: u32,
             val_len: u32|
             -> u32 {
                let Some(sign) = SignId::new(sign) else {
                    return sys::LYNX_STATUS_INVALID_HANDLE;
                };
                let Some(memory) = caller.data().memory else {
                    return sys::LYNX_STATUS_INVALID_ARGUMENT;
                };
                let (mem, host) = memory.data_and_store_mut(&mut caller);
                let prop = match read_str(mem, prop_ptr, prop_len) {
                    Ok(s) => s,
                    Err(code) => return code,
                };
                let value = match decode_value(mem, val_tag, val_i64, val_f64, val_ptr, val_len) {
                    Ok(v) => v,
                    Err(code) => return code,
                };
                host.with_ctx(|ctx, _| match value {
                    Some(v) => result_to_status(ctx.set_style(sign, prop, v)),
                    None => result_to_status(ctx.reset_style(sign, prop)),
                })
                .unwrap_or(sys::LYNX_STATUS_INVALID_RENDERER)
            },
        )
        .map_err(map_err)?;

    linker
        .func_wrap(
            m,
            "add_style_sheet",
            |mut caller: Caller<'_, HostState>,
             ct_ptr: u32,
             ct_len: u32,
             data_ptr: u32,
             data_len: u32,
             out_id: u32|
             -> u32 {
                let Some(memory) = caller.data().memory else {
                    return sys::LYNX_STATUS_INVALID_ARGUMENT;
                };
                let (mem, host) = memory.data_and_store_mut(&mut caller);
                if let Err(code) = check_out_range(mem, out_id, 4) {
                    return code;
                }
                let ct = match read_str(mem, ct_ptr, ct_len) {
                    Ok(s) => s,
                    Err(code) => return code,
                };
                let data = match read_bytes(mem, data_ptr, data_len) {
                    Ok(b) => b,
                    Err(code) => return code,
                };
                let Some(res) = host.with_ctx(|ctx, _| ctx.add_style_sheet(ct, data)) else {
                    return sys::LYNX_STATUS_INVALID_RENDERER;
                };
                match res {
                    Ok(id) => match write_bytes(mem, out_id, &id.get().to_le_bytes()) {
                        Ok(()) => sys::LYNX_STATUS_OK,
                        Err(code) => code,
                    },
                    Err(err) => err.status.to_raw(),
                }
            },
        )
        .map_err(map_err)?;

    linker
        .func_wrap(
            m,
            "remove_style_sheet",
            |mut caller: Caller<'_, HostState>, sheet: u32| -> u32 {
                let Some(sheet) = StyleSheetId::new(sheet) else {
                    return sys::LYNX_STATUS_INVALID_HANDLE;
                };
                caller
                    .data_mut()
                    .with_ctx(|ctx, _| result_to_status(ctx.remove_style_sheet(sheet)))
                    .unwrap_or(sys::LYNX_STATUS_INVALID_RENDERER)
            },
        )
        .map_err(map_err)?;

    linker
        .func_wrap(
            m,
            "add_event_listener",
            |mut caller: Caller<'_, HostState>,
             sign: i32,
             name_ptr: u32,
             name_len: u32,
             flags: u32,
             tag: u64,
             out_id: u32|
             -> u32 {
                let Some(sign) = SignId::new(sign) else {
                    return sys::LYNX_STATUS_INVALID_HANDLE;
                };
                let Some(memory) = caller.data().memory else {
                    return sys::LYNX_STATUS_INVALID_ARGUMENT;
                };
                let (mem, host) = memory.data_and_store_mut(&mut caller);
                if let Err(code) = check_out_range(mem, out_id, 4) {
                    return code;
                }
                let name = match read_str(mem, name_ptr, name_len) {
                    Ok(s) => s,
                    Err(code) => return code,
                };
                let mut listener_flags = ListenerFlags::BUBBLE;
                if (flags & sys::LYNX_LISTENER_STOP_PROPAGATION) != 0 {
                    listener_flags = listener_flags.union(ListenerFlags::STOP_PROPAGATION);
                }
                if (flags & sys::LYNX_LISTENER_CAPTURE) != 0 {
                    listener_flags = listener_flags.union(ListenerFlags::CAPTURE);
                }
                let Some(res) =
                    host.with_ctx(|ctx, _| ctx.add_event_listener(sign, name, listener_flags, tag))
                else {
                    return sys::LYNX_STATUS_INVALID_RENDERER;
                };
                match res {
                    Ok(id) => match write_bytes(mem, out_id, &id.get().to_le_bytes()) {
                        Ok(()) => sys::LYNX_STATUS_OK,
                        Err(code) => code,
                    },
                    Err(err) => err.status.to_raw(),
                }
            },
        )
        .map_err(map_err)?;

    linker
        .func_wrap(
            m,
            "remove_event_listener",
            |mut caller: Caller<'_, HostState>, listener: u32| -> u32 {
                let Some(listener) = ListenerId::new(listener) else {
                    return sys::LYNX_STATUS_INVALID_HANDLE;
                };
                caller
                    .data_mut()
                    .with_ctx(|ctx, _| result_to_status(ctx.remove_event_listener(listener)))
                    .unwrap_or(sys::LYNX_STATUS_INVALID_RENDERER)
            },
        )
        .map_err(map_err)?;

    linker
        .func_wrap(
            m,
            "invoke",
            |mut caller: Caller<'_, HostState>,
             sign: i32,
             method_ptr: u32,
             method_len: u32,
             val_tag: u32,
             val_i64: i64,
             val_f64: f64,
             val_ptr: u32,
             val_len: u32,
             tag: u64|
             -> u32 {
                let Some(sign) = SignId::new(sign) else {
                    return sys::LYNX_STATUS_INVALID_HANDLE;
                };
                let Some(memory) = caller.data().memory else {
                    return sys::LYNX_STATUS_INVALID_ARGUMENT;
                };
                let (mem, host) = memory.data_and_store_mut(&mut caller);
                let method = match read_str(mem, method_ptr, method_len) {
                    Ok(s) => s,
                    Err(code) => return code,
                };
                let value = match decode_value(mem, val_tag, val_i64, val_f64, val_ptr, val_len) {
                    Ok(Some(v)) => v,
                    Ok(None) => Value::Null,
                    Err(code) => return code,
                };
                host.with_ctx(|ctx, _| {
                    result_to_status(ctx.invoke(sign, method, value, NonZeroU64::new(tag)))
                })
                .unwrap_or(sys::LYNX_STATUS_INVALID_RENDERER)
            },
        )
        .map_err(map_err)?;

    linker
        .func_wrap(m, "flush", |mut caller: Caller<'_, HostState>| -> u32 {
            caller
                .data_mut()
                .with_ctx(|ctx, _| result_to_status(ctx.flush()))
                .unwrap_or(sys::LYNX_STATUS_INVALID_RENDERER)
        })
        .map_err(map_err)?;

    linker
        .func_wrap(
            m,
            "post",
            |mut caller: Caller<'_, HostState>, task_id: u64| -> u32 {
                caller
                    .data_mut()
                    .with_ctx(|_, dispatcher| {
                        result_to_status(
                            dispatcher.post(move |ctx, handler| handler.run_task(ctx, task_id)),
                        )
                    })
                    .unwrap_or(sys::LYNX_STATUS_INVALID_RENDERER)
            },
        )
        .map_err(map_err)?;

    linker
        .func_wrap(
            m,
            "has_element_query",
            |mut caller: Caller<'_, HostState>| -> u32 {
                caller
                    .data_mut()
                    .with_ctx(|ctx, _| u32::from(ctx.element_query().is_some()))
                    .unwrap_or(0)
            },
        )
        .map_err(map_err)?;

    linker
        .func_wrap(
            m,
            "query_position_info",
            |mut caller: Caller<'_, HostState>, sign: i32, out_ptr: u32| -> u32 {
                let Some(sign) = SignId::new(sign) else {
                    return sys::LYNX_STATUS_INVALID_HANDLE;
                };
                let Some(memory) = caller.data().memory else {
                    return sys::LYNX_STATUS_INVALID_ARGUMENT;
                };
                let (mem, host) = memory.data_and_store_mut(&mut caller);
                let Some(res) = host.with_ctx(|ctx, _| match ctx.element_query() {
                    Some(q) => q.position_info(ctx, sign),
                    None => Err(Error::new(
                        Status::Unsupported,
                        "host does not support ElementQuery",
                    )),
                }) else {
                    return sys::LYNX_STATUS_INVALID_RENDERER;
                };
                match res {
                    Ok(info) => {
                        let values: [f32; 16] = [
                            info.left,
                            info.top,
                            info.width,
                            info.height,
                            info.padding_left,
                            info.padding_top,
                            info.padding_right,
                            info.padding_bottom,
                            info.margin_left,
                            info.margin_top,
                            info.margin_right,
                            info.margin_bottom,
                            info.border_left_width,
                            info.border_top_width,
                            info.border_right_width,
                            info.border_bottom_width,
                        ];
                        let mut raw = [0u8; 64];
                        for (idx, val) in values.iter().enumerate() {
                            raw[idx * 4..(idx + 1) * 4].copy_from_slice(&val.to_le_bytes());
                        }
                        match write_bytes(mem, out_ptr, &raw) {
                            Ok(()) => sys::LYNX_STATUS_OK,
                            Err(code) => code,
                        }
                    }
                    Err(err) => err.status.to_raw(),
                }
            },
        )
        .map_err(map_err)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn val_type_code(ty: ValType) -> char {
        match ty {
            ValType::I32 => 'i',
            ValType::I64 => 'I',
            ValType::F32 => 'f',
            ValType::F64 => 'F',
            _ => '?',
        }
    }

    #[test]
    fn host_import_table_matches_shared_contract() {
        let host = lynx_renderer::mock::MockHost::new();
        let api = lynx_renderer::mock::MockHost::api();
        let renderer =
            api.create_renderer(host.id(), |_ctx, dispatcher: Dispatcher<WasmHandler>| {
                let engine = Engine::default();
                let mut linker = Linker::<HostState>::new(&engine);
                register_host_imports(&mut linker)?;
                let store = Store::new(
                    &engine,
                    HostState {
                        dispatcher,
                        memory: None,
                        active_ctx: None,
                    },
                );
                for (name, expected_sig) in wasm_abi::HOST_IMPORTS {
                    let ext = linker
                        .get(&store, wasm_abi::IMPORT_MODULE, name)
                        .unwrap_or_else(|| panic!("missing host import `{name}`"));
                    let func = ext
                        .into_func()
                        .unwrap_or_else(|| panic!("host import `{name}` is not a function"));
                    let ty = func.ty(&store);
                    let mut actual_sig = String::from("(");
                    for p in ty.params() {
                        actual_sig.push(val_type_code(*p));
                    }
                    actual_sig.push(')');
                    for r in ty.results() {
                        actual_sig.push(val_type_code(*r));
                    }
                    assert_eq!(actual_sig, *expected_sig, "signature drift for `{name}`");
                }
                Err::<WasmHandler, Error>(Error::new(Status::Unsupported, "test complete"))
            });
        assert!(renderer.is_err());
    }

    #[test]
    fn guest_abi_version_must_match_host() {
        let major = wasm_abi::ABI_VERSION_MAJOR;
        let minor = wasm_abi::ABI_VERSION_MINOR;

        assert!(ensure_guest_abi_version(wasm_abi::encode_abi_version(major, minor)).is_ok());
        // Same major, different minor versions are compatible in both directions.
        assert!(ensure_guest_abi_version(wasm_abi::encode_abi_version(major, minor + 1)).is_ok());
        assert!(ensure_guest_abi_version(wasm_abi::encode_abi_version(major, 0)).is_ok());
        assert!(
            ensure_guest_abi_version(wasm_abi::encode_abi_version(major, u32::from(u16::MAX)))
                .is_ok()
        );

        // Cross-major versions must be rejected.
        for guest_major in [0, major + 1, major + 2] {
            let err = ensure_guest_abi_version(wasm_abi::encode_abi_version(guest_major, minor))
                .expect_err("mismatched major ABI version must be rejected");
            assert_eq!(err.status, Status::Unsupported);
            assert!(
                err.message.contains("major versions must match"),
                "unexpected error message: {}",
                err.message
            );
        }
    }
}
