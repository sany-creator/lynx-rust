//! WAMR (Fast-Interp) host implementing [`lynx_renderer::Handler`] for dynamic Wasm pages.
//!
//! Exposes the minimal primitive API mirroring `lynx_dioxus::mount`:
//! - [`mount(&api, host, wasm_bytes)`]
//! - [`mount_with_options(&api, host, wasm_bytes, options)`]
//!
//! Wasm guests interact directly with the host's [`lynx_renderer::Context`] on the TASM thread
//! via 20 flat host imports under module `"lynx_renderer"` (zero shadow DOM, zero FlatBuffers).

#![deny(unsafe_op_in_unsafe_fn)]

mod wamr;

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::marker::PhantomData;
use std::num::NonZeroU64;
use std::ptr;
use std::rc::Rc;
use std::sync::OnceLock;

use lynx_renderer::{
    Context, Dispatcher, Error, Event, Handler, HostId, ListenerFlags, ListenerId, Mountable,
    NodeRelation, Renderer, RendererApi, SignId, Status, StyleSheetId, Value, sys, wasm_abi,
};

use crate::wamr::{
    NativeSymbol, wasm_exec_env_t, wasm_function_inst_t, wasm_module_inst_t, wasm_module_t,
    wasm_val_t,
};

/// Runtime sizing options for a Wasm guest instance.
#[derive(Clone, Copy, Debug)]
pub struct WasmOptions {
    /// Wasm operand stack size in bytes (default: 256 KiB).
    pub stack_size: u32,
    /// WAMR auxiliary heap size in bytes (default: 1 MiB).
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
/// the WAMR module instance and execution environment live strictly on the host's TASM thread.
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

/// TASM-thread-exclusive WAMR host implementing [`lynx_renderer::Handler`].
pub struct WasmHandler {
    dispatcher: Dispatcher<Self>,
    module: wasm_module_t,
    module_inst: wasm_module_inst_t,
    exec_env: wasm_exec_env_t,
    fn_alloc: wasm_function_inst_t,
    fn_dealloc: wasm_function_inst_t,
    fn_on_dom_event: wasm_function_inst_t,
    fn_on_invoke_result: wasm_function_inst_t,
    fn_run_task: wasm_function_inst_t,
    fn_unmount: wasm_function_inst_t,
    // Keep bytecode buffer pinned in memory for the lifetime of `module`.
    _wasm_bytes: Box<[u8]>,
    _not_send_sync: PhantomData<Rc<()>>,
}

struct ActiveCall<'a> {
    ctx: &'a mut Context,
    dispatcher: &'a Dispatcher<WasmHandler>,
}

struct ActiveCallGuard {
    exec_env: wasm_exec_env_t,
    prev: *mut c_void,
}

impl ActiveCallGuard {
    unsafe fn enter(exec_env: wasm_exec_env_t, active: &mut ActiveCall<'_>) -> Self {
        let prev = unsafe { wamr::wasm_runtime_get_user_data(exec_env) };
        unsafe {
            wamr::wasm_runtime_set_user_data(exec_env, ptr::from_mut(active).cast::<c_void>());
        }
        Self { exec_env, prev }
    }
}

impl Drop for ActiveCallGuard {
    fn drop(&mut self) {
        unsafe {
            wamr::wasm_runtime_set_user_data(self.exec_env, self.prev);
        }
    }
}

impl WasmHandler {
    fn mount_inner(
        ctx: &mut Context,
        dispatcher: Dispatcher<Self>,
        wasm_bytes: Vec<u8>,
        options: WasmOptions,
    ) -> Result<Self, Error> {
        ensure_wamr_initialized()?;
        ensure_thread_env()?;

        let mut boxed_bytes = wasm_bytes.into_boxed_slice();
        let len = u32::try_from(boxed_bytes.len())
            .map_err(|_| Error::new(Status::InvalidArgument, "wasm module exceeds 4 GiB"))?;
        if len == 0 {
            return Err(Error::new(
                Status::InvalidArgument,
                "wasm module buffer is empty",
            ));
        }

        let mut err_buf = [0u8; 256];
        let module = unsafe {
            wamr::wasm_runtime_load(
                boxed_bytes.as_mut_ptr(),
                len,
                err_buf.as_mut_ptr().cast::<c_char>(),
                err_buf.len() as u32,
            )
        };
        if module.is_null() {
            return Err(Error::new(
                Status::HostError,
                format!("WAMR load failed: {}", c_err_string(&err_buf)),
            ));
        }

        let module_inst = unsafe {
            wamr::wasm_runtime_instantiate(
                module,
                options.stack_size,
                options.heap_size,
                err_buf.as_mut_ptr().cast::<c_char>(),
                err_buf.len() as u32,
            )
        };
        if module_inst.is_null() {
            unsafe { wamr::wasm_runtime_unload(module) };
            return Err(Error::new(
                Status::HostError,
                format!("WAMR instantiate failed: {}", c_err_string(&err_buf)),
            ));
        }

        let exec_env =
            unsafe { wamr::wasm_runtime_create_exec_env(module_inst, options.stack_size) };
        if exec_env.is_null() {
            unsafe {
                wamr::wasm_runtime_deinstantiate(module_inst);
                wamr::wasm_runtime_unload(module);
            }
            return Err(Error::new(
                Status::ResourceExhausted,
                "WAMR failed to create execution environment",
            ));
        }

        let lookup = |name: &str| -> Result<wasm_function_inst_t, Error> {
            let cname = CString::new(name).expect("valid export name");
            let func = unsafe { wamr::wasm_runtime_lookup_function(module_inst, cname.as_ptr()) };
            if func.is_null() {
                Err(Error::new(
                    Status::Unsupported,
                    format!("wasm guest is missing required export `{name}`"),
                ))
            } else {
                Ok(func)
            }
        };

        // ABI handshake: the guest must export its ABI revision and match the host's revision
        // before any other guest entry point is invoked.
        let abi_fn = match lookup(wasm_abi::EXPORT_ABI_VERSION) {
            Ok(func) => func,
            Err(mut err) => {
                unsafe { destroy_wasm_instances(exec_env, module_inst, module) };
                err.message
                    .push_str("; rebuild the guest with the current lynx-rust version");
                return Err(err);
            }
        };
        let mut abi_results = [wasm_val_t::u32(0)];
        let abi_ok = unsafe {
            wamr::wasm_runtime_call_wasm_a(
                exec_env,
                abi_fn,
                1,
                abi_results.as_mut_ptr(),
                0,
                ptr::null_mut(),
            )
        };
        if !abi_ok {
            unsafe { destroy_wasm_instances(exec_env, module_inst, module) };
            return Err(Error::new(
                Status::HostError,
                format!("wasm guest `{}` trapped", wasm_abi::EXPORT_ABI_VERSION),
            ));
        }
        let guest_abi_version = unsafe { abi_results[0].of.i32 as u32 };
        if let Err(err) = ensure_guest_abi_version(guest_abi_version) {
            unsafe { destroy_wasm_instances(exec_env, module_inst, module) };
            return Err(err);
        }

        let exports = (|| {
            Ok((
                lookup(wasm_abi::EXPORT_ALLOC)?,
                lookup(wasm_abi::EXPORT_DEALLOC)?,
                lookup(wasm_abi::EXPORT_MOUNT)?,
                lookup(wasm_abi::EXPORT_ON_DOM_EVENT)?,
                lookup(wasm_abi::EXPORT_ON_INVOKE_RESULT)?,
                lookup(wasm_abi::EXPORT_RUN_TASK)?,
                lookup(wasm_abi::EXPORT_UNMOUNT)?,
            ))
        })();

        let (
            fn_alloc,
            fn_dealloc,
            fn_mount,
            fn_on_dom_event,
            fn_on_invoke_result,
            fn_run_task,
            fn_unmount,
        ) = match exports {
            Ok(tuple) => tuple,
            Err(err) => {
                unsafe {
                    wamr::wasm_runtime_destroy_exec_env(exec_env);
                    wamr::wasm_runtime_deinstantiate(module_inst);
                    wamr::wasm_runtime_unload(module);
                }
                return Err(err);
            }
        };

        let handler = Self {
            dispatcher,
            module,
            module_inst,
            exec_env,
            fn_alloc,
            fn_dealloc,
            fn_on_dom_event,
            fn_on_invoke_result,
            fn_run_task,
            fn_unmount,
            _wasm_bytes: boxed_bytes,
            _not_send_sync: PhantomData,
        };

        let mut args = [wasm_val_t::i32(ctx.root().get())];
        let mut results = [wasm_val_t::u32(0)];
        {
            let mut active = ActiveCall {
                ctx,
                dispatcher: &handler.dispatcher,
            };
            let _guard = unsafe { ActiveCallGuard::enter(handler.exec_env, &mut active) };
            handler.call_wasm(fn_mount, &mut results, &mut args, wasm_abi::EXPORT_MOUNT)?;
        }

        let status = unsafe { results[0].of.i32 as u32 };
        if status != sys::LYNX_STATUS_OK {
            return Err(Error::new(
                Status::from_raw(status),
                format!("wasm guest mount failed with status {status}"),
            ));
        }

        Ok(handler)
    }

    fn run_task(&mut self, ctx: &mut Context, task_id: u64) -> Result<(), Error> {
        let mut args = [wasm_val_t::u64(task_id)];
        let mut results = [wasm_val_t::u32(0)];
        {
            let mut active = ActiveCall {
                ctx,
                dispatcher: &self.dispatcher,
            };
            let _guard = unsafe { ActiveCallGuard::enter(self.exec_env, &mut active) };
            self.call_wasm(
                self.fn_run_task,
                &mut results,
                &mut args,
                wasm_abi::EXPORT_RUN_TASK,
            )?;
        }
        let status = unsafe { results[0].of.i32 as u32 };
        if status != sys::LYNX_STATUS_OK {
            return Err(Error::new(
                Status::from_raw(status),
                format!("wasm guest run_task failed with status {status}"),
            ));
        }
        Ok(())
    }

    fn call_wasm(
        &self,
        func: wasm_function_inst_t,
        results: &mut [wasm_val_t],
        args: &mut [wasm_val_t],
        op: &str,
    ) -> Result<(), Error> {
        let ok = unsafe {
            wamr::wasm_runtime_call_wasm_a(
                self.exec_env,
                func,
                results.len() as u32,
                if results.is_empty() {
                    ptr::null_mut()
                } else {
                    results.as_mut_ptr()
                },
                args.len() as u32,
                if args.is_empty() {
                    ptr::null_mut()
                } else {
                    args.as_mut_ptr()
                },
            )
        };
        if ok {
            return Ok(());
        }
        let exc = unsafe { wamr::wasm_runtime_get_exception(self.module_inst) };
        let msg = if exc.is_null() {
            format!("WAMR `{op}` trapped")
        } else {
            let text = unsafe { CStr::from_ptr(exc) }
                .to_string_lossy()
                .into_owned();
            unsafe { wamr::wasm_runtime_clear_exception(self.module_inst) };
            format!("WAMR `{op}` trapped: {text}")
        };
        Err(Error::new(Status::HostError, msg))
    }

    fn guest_alloc(&self, size: u32) -> Result<u32, Error> {
        if size == 0 {
            return Ok(0);
        }
        let mut args = [wasm_val_t::u32(size)];
        let mut results = [wasm_val_t::u32(0)];
        self.call_wasm(
            self.fn_alloc,
            &mut results,
            &mut args,
            wasm_abi::EXPORT_ALLOC,
        )?;
        let ptr = unsafe { results[0].of.i32 as u32 };
        if ptr == 0 {
            return Err(Error::new(
                Status::ResourceExhausted,
                format!("wasm guest failed to allocate {size} bytes"),
            ));
        }
        Ok(ptr)
    }

    fn guest_dealloc(&self, ptr: u32, size: u32) {
        if ptr == 0 || size == 0 {
            return;
        }
        let mut args = [wasm_val_t::u32(ptr), wasm_val_t::u32(size)];
        let _ = self.call_wasm(
            self.fn_dealloc,
            &mut [],
            &mut args,
            wasm_abi::EXPORT_DEALLOC,
        );
    }

    fn copy_to_guest(&self, bytes: &[u8]) -> Result<GuestBuf<'_>, Error> {
        let len = u32::try_from(bytes.len())
            .map_err(|_| Error::new(Status::InvalidArgument, "event payload exceeds 4 GiB"))?;
        if len == 0 {
            return Ok(GuestBuf {
                host: self,
                ptr: 0,
                len: 0,
            });
        }
        let ptr = self.guest_alloc(len)?;
        if !unsafe {
            wamr::wasm_runtime_validate_app_addr(self.module_inst, u64::from(ptr), u64::from(len))
        } {
            self.guest_dealloc(ptr, len);
            return Err(Error::new(
                Status::HostError,
                "wasm guest alloc returned invalid linear memory range",
            ));
        }
        let native =
            unsafe { wamr::wasm_runtime_addr_app_to_native(self.module_inst, u64::from(ptr)) };
        if native.is_null() {
            self.guest_dealloc(ptr, len);
            return Err(Error::new(
                Status::HostError,
                "WAMR failed to map guest allocation to native address",
            ));
        }
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), native.cast::<u8>(), bytes.len());
        }
        Ok(GuestBuf {
            host: self,
            ptr,
            len,
        })
    }
}

struct GuestBuf<'a> {
    host: &'a WasmHandler,
    ptr: u32,
    len: u32,
}

impl Drop for GuestBuf<'_> {
    fn drop(&mut self) {
        self.host.guest_dealloc(self.ptr, self.len);
    }
}

impl Handler for WasmHandler {
    fn on_event(&mut self, ctx: &mut Context, event: Event<'_>) -> Result<(), Error> {
        match event {
            Event::Dom(mut dom) => {
                let name_buf = self.copy_to_guest(dom.name.as_bytes())?;
                let ct_buf = self.copy_to_guest(dom.payload.content_type.as_bytes())?;
                let payload_buf = self.copy_to_guest(dom.payload.bytes)?;
                let actions_buf = self.copy_to_guest(&0u32.to_le_bytes())?;

                let mut args = [
                    wasm_val_t::i32(dom.target.map_or(sys::LYNX_INVALID_SIGN, SignId::get)),
                    wasm_val_t::i32(dom.current_target.get()),
                    wasm_val_t::u32(dom.listener.get()),
                    wasm_val_t::u32(dom.phase.to_raw()),
                    wasm_val_t::i64(dom.timestamp_ms),
                    wasm_val_t::u64(dom.tag),
                    wasm_val_t::u32(name_buf.ptr),
                    wasm_val_t::u32(name_buf.len),
                    wasm_val_t::u32(ct_buf.ptr),
                    wasm_val_t::u32(ct_buf.len),
                    wasm_val_t::u32(payload_buf.ptr),
                    wasm_val_t::u32(payload_buf.len),
                    wasm_val_t::u32(actions_buf.ptr),
                ];
                let mut results = [wasm_val_t::u32(0)];
                {
                    let mut active = ActiveCall {
                        ctx,
                        dispatcher: &self.dispatcher,
                    };
                    let _guard = unsafe { ActiveCallGuard::enter(self.exec_env, &mut active) };
                    self.call_wasm(
                        self.fn_on_dom_event,
                        &mut results,
                        &mut args,
                        wasm_abi::EXPORT_ON_DOM_EVENT,
                    )?;
                }

                if actions_buf.ptr != 0
                    && unsafe {
                        wamr::wasm_runtime_validate_app_addr(
                            self.module_inst,
                            u64::from(actions_buf.ptr),
                            4,
                        )
                    }
                {
                    let native = unsafe {
                        wamr::wasm_runtime_addr_app_to_native(
                            self.module_inst,
                            u64::from(actions_buf.ptr),
                        )
                    };
                    if !native.is_null() {
                        let actions = unsafe { ptr::read_unaligned(native.cast::<u32>()) };
                        if (actions & sys::LYNX_EVENT_ACTION_STOP_PROPAGATION) != 0 {
                            dom.stop_propagation();
                        }
                        if (actions & sys::LYNX_EVENT_ACTION_STOP_IMMEDIATE_PROPAGATION) != 0 {
                            dom.stop_immediate_propagation();
                        }
                    }
                }

                let status = unsafe { results[0].of.i32 as u32 };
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
                let ct_buf = self.copy_to_guest(ct_bytes)?;
                let payload_buf = self.copy_to_guest(payload_bytes)?;

                let mut args = [
                    wasm_val_t::u64(res.tag.get()),
                    wasm_val_t::u32(call_status),
                    wasm_val_t::u32(ct_buf.ptr),
                    wasm_val_t::u32(ct_buf.len),
                    wasm_val_t::u32(payload_buf.ptr),
                    wasm_val_t::u32(payload_buf.len),
                ];
                let mut results = [wasm_val_t::u32(0)];
                {
                    let mut active = ActiveCall {
                        ctx,
                        dispatcher: &self.dispatcher,
                    };
                    let _guard = unsafe { ActiveCallGuard::enter(self.exec_env, &mut active) };
                    self.call_wasm(
                        self.fn_on_invoke_result,
                        &mut results,
                        &mut args,
                        wasm_abi::EXPORT_ON_INVOKE_RESULT,
                    )?;
                }

                let status = unsafe { results[0].of.i32 as u32 };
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
        let _ = self.call_wasm(self.fn_unmount, &mut [], &mut [], wasm_abi::EXPORT_UNMOUNT);
        unsafe {
            wamr::wasm_runtime_destroy_exec_env(self.exec_env);
            wamr::wasm_runtime_deinstantiate(self.module_inst);
            wamr::wasm_runtime_unload(self.module);
        }
    }
}

// ---- WAMR Runtime Initialization & Registered Native Imports ----

static WAMR_INIT: OnceLock<Result<(), String>> = OnceLock::new();

struct WamrThreadGuard {
    owned: bool,
}

impl Drop for WamrThreadGuard {
    fn drop(&mut self) {
        if self.owned {
            unsafe { wamr::wasm_runtime_destroy_thread_env() };
        }
    }
}

thread_local! {
    #[allow(clippy::missing_const_for_thread_local)]
    static WAMR_THREAD_ENV: std::cell::RefCell<Option<WamrThreadGuard>> =
        const { std::cell::RefCell::new(None) };
}

fn ensure_thread_env() -> Result<(), Error> {
    WAMR_THREAD_ENV.with(|cell| {
        let mut guard = cell.borrow_mut();
        if guard.is_some() {
            return Ok(());
        }
        if unsafe { wamr::wasm_runtime_thread_env_inited() } {
            *guard = Some(WamrThreadGuard { owned: false });
            return Ok(());
        }
        if unsafe { wamr::wasm_runtime_init_thread_env() } {
            *guard = Some(WamrThreadGuard { owned: true });
            Ok(())
        } else {
            Err(Error::new(
                Status::HostError,
                "wasm_runtime_init_thread_env failed",
            ))
        }
    })
}

fn configured_wamr_log_level() -> c_int {
    match std::env::var("LYNX_WASM_LOG_LEVEL")
        .ok()
        .as_deref()
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("fatal" | "off" | "0") => wamr::WASM_LOG_LEVEL_FATAL,
        Some("error" | "1") => wamr::WASM_LOG_LEVEL_ERROR,
        Some("warn" | "warning" | "2") => wamr::WASM_LOG_LEVEL_WARNING,
        Some("debug" | "3") => wamr::WASM_LOG_LEVEL_DEBUG,
        Some("verbose" | "trace" | "4") => wamr::WASM_LOG_LEVEL_VERBOSE,
        _ => wamr::WASM_LOG_LEVEL_ERROR,
    }
}

fn ensure_wamr_initialized() -> Result<(), Error> {
    let result = WAMR_INIT.get_or_init(|| {
        if !unsafe { wamr::wasm_runtime_init() } {
            return Err("wasm_runtime_init failed".to_owned());
        }
        unsafe { wamr::wasm_runtime_set_log_level(configured_wamr_log_level()) };
        let symbols: &'static mut [NativeSymbol] =
            Box::leak(host_native_symbols().into_boxed_slice());
        let module_name = CString::new(wasm_abi::IMPORT_MODULE).expect("valid module name");
        let ok = unsafe {
            wamr::wasm_runtime_register_natives(
                module_name.as_ptr(),
                symbols.as_mut_ptr(),
                symbols.len() as u32,
            )
        };
        // Keep `module_name` alive since WAMR stores the pointer directly.
        std::mem::forget(module_name);
        if !ok {
            return Err("wasm_runtime_register_natives failed".to_owned());
        }
        Ok(())
    });
    result
        .as_ref()
        .map(|_| ())
        .map_err(|msg| Error::new(Status::HostError, msg.clone()))
}

fn host_native_symbols() -> Vec<NativeSymbol> {
    vec![
        sym(c"capabilities", host_capabilities as *mut c_void, c"()I"),
        sym(
            c"create_element",
            host_create_element as *mut c_void,
            c"(iii)i",
        ),
        sym(
            c"create_raw_text",
            host_create_raw_text as *mut c_void,
            c"(iii)i",
        ),
        sym(c"set_raw_text", host_set_raw_text as *mut c_void, c"(iii)i"),
        sym(c"append_child", host_append_child as *mut c_void, c"(ii)i"),
        sym(
            c"insert_before",
            host_insert_before as *mut c_void,
            c"(ii)i",
        ),
        sym(c"remove_node", host_remove_node as *mut c_void, c"(i)i"),
        sym(c"destroy_node", host_destroy_node as *mut c_void, c"(i)i"),
        sym(
            c"get_related_node",
            host_get_related_node as *mut c_void,
            c"(iii)i",
        ),
        sym(
            c"set_attribute",
            host_set_attribute as *mut c_void,
            c"(iiiiIFii)i",
        ),
        sym(c"set_style", host_set_style as *mut c_void, c"(iiiiIFii)i"),
        sym(
            c"add_style_sheet",
            host_add_style_sheet as *mut c_void,
            c"(iiiii)i",
        ),
        sym(
            c"remove_style_sheet",
            host_remove_style_sheet as *mut c_void,
            c"(i)i",
        ),
        sym(
            c"add_event_listener",
            host_add_event_listener as *mut c_void,
            c"(iiiiIi)i",
        ),
        sym(
            c"remove_event_listener",
            host_remove_event_listener as *mut c_void,
            c"(i)i",
        ),
        sym(c"invoke", host_invoke as *mut c_void, c"(iiiiIFiiI)i"),
        sym(c"flush", host_flush as *mut c_void, c"()i"),
        sym(c"post", host_post as *mut c_void, c"(I)i"),
        sym(
            c"has_element_query",
            host_has_element_query as *mut c_void,
            c"()i",
        ),
        sym(
            c"query_position_info",
            host_query_position_info as *mut c_void,
            c"(ii)i",
        ),
    ]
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

unsafe fn destroy_wasm_instances(
    exec_env: wasm_exec_env_t,
    module_inst: wasm_module_inst_t,
    module: wasm_module_t,
) {
    unsafe {
        wamr::wasm_runtime_destroy_exec_env(exec_env);
        wamr::wasm_runtime_deinstantiate(module_inst);
        wamr::wasm_runtime_unload(module);
    }
}

const fn sym(name: &'static CStr, func_ptr: *mut c_void, signature: &'static CStr) -> NativeSymbol {
    NativeSymbol {
        symbol: name.as_ptr(),
        func_ptr,
        signature: signature.as_ptr(),
        attachment: ptr::null_mut(),
    }
}

fn c_err_string(buf: &[u8]) -> String {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

// ---- Guest Memory Access Helpers ----

unsafe fn with_active<R>(
    exec_env: wasm_exec_env_t,
    f: impl FnOnce(&mut ActiveCall<'_>) -> R,
) -> Option<R> {
    let ud = unsafe { wamr::wasm_runtime_get_user_data(exec_env) };
    if ud.is_null() {
        return None;
    }
    let active = unsafe { &mut *ud.cast::<ActiveCall<'_>>() };
    Some(f(active))
}

unsafe fn read_guest_bytes<'a>(
    exec_env: wasm_exec_env_t,
    ptr: u32,
    len: u32,
) -> Result<&'a [u8], u32> {
    if len == 0 {
        return Ok(&[]);
    }
    let inst = unsafe { wamr::wasm_runtime_get_module_inst(exec_env) };
    if inst.is_null()
        || !unsafe { wamr::wasm_runtime_validate_app_addr(inst, u64::from(ptr), u64::from(len)) }
    {
        return Err(sys::LYNX_STATUS_INVALID_ARGUMENT);
    }
    let native = unsafe { wamr::wasm_runtime_addr_app_to_native(inst, u64::from(ptr)) };
    if native.is_null() {
        return Err(sys::LYNX_STATUS_INVALID_ARGUMENT);
    }
    Ok(unsafe { std::slice::from_raw_parts(native.cast::<u8>(), len as usize) })
}

unsafe fn read_guest_str<'a>(
    exec_env: wasm_exec_env_t,
    ptr: u32,
    len: u32,
) -> Result<&'a str, u32> {
    let bytes = unsafe { read_guest_bytes(exec_env, ptr, len) }?;
    std::str::from_utf8(bytes).map_err(|_| sys::LYNX_STATUS_INVALID_ARGUMENT)
}

unsafe fn write_guest_value<T: Copy>(
    exec_env: wasm_exec_env_t,
    ptr: u32,
    value: T,
) -> Result<(), u32> {
    let inst = unsafe { wamr::wasm_runtime_get_module_inst(exec_env) };
    let size = std::mem::size_of::<T>() as u64;
    if inst.is_null()
        || ptr == 0
        || !unsafe { wamr::wasm_runtime_validate_app_addr(inst, u64::from(ptr), size) }
    {
        return Err(sys::LYNX_STATUS_INVALID_ARGUMENT);
    }
    let native = unsafe { wamr::wasm_runtime_addr_app_to_native(inst, u64::from(ptr)) };
    if native.is_null() {
        return Err(sys::LYNX_STATUS_INVALID_ARGUMENT);
    }
    unsafe { ptr::write_unaligned(native.cast::<T>(), value) };
    Ok(())
}

unsafe fn decode_guest_value<'a>(
    exec_env: wasm_exec_env_t,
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
        sys::LYNX_VALUE_STR => Ok(Some(Value::Str(unsafe {
            read_guest_str(exec_env, val_ptr, val_len)
        }?))),
        sys::LYNX_VALUE_BYTES => Ok(Some(Value::Bytes(unsafe {
            read_guest_bytes(exec_env, val_ptr, val_len)
        }?))),
        sys::LYNX_VALUE_JSON => Ok(Some(Value::Json(unsafe {
            read_guest_str(exec_env, val_ptr, val_len)
        }?))),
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

// ---- 20 Flat Host Import Callbacks ----

unsafe extern "C" fn host_capabilities(exec_env: wasm_exec_env_t) -> u64 {
    unsafe { with_active(exec_env, |a| a.ctx.capabilities().bits()) }.unwrap_or(0)
}

unsafe extern "C" fn host_create_element(
    exec_env: wasm_exec_env_t,
    tag_ptr: u32,
    tag_len: u32,
    out_sign: u32,
) -> u32 {
    let tag = match unsafe { read_guest_str(exec_env, tag_ptr, tag_len) } {
        Ok(s) => s,
        Err(code) => return code,
    };
    let Some(res) = (unsafe { with_active(exec_env, |a| a.ctx.create_element(tag)) }) else {
        return sys::LYNX_STATUS_INVALID_RENDERER;
    };
    match res {
        Ok(sign) => match unsafe { write_guest_value(exec_env, out_sign, sign.get()) } {
            Ok(()) => sys::LYNX_STATUS_OK,
            Err(code) => code,
        },
        Err(err) => err.status.to_raw(),
    }
}

unsafe extern "C" fn host_create_raw_text(
    exec_env: wasm_exec_env_t,
    text_ptr: u32,
    text_len: u32,
    out_sign: u32,
) -> u32 {
    let text = match unsafe { read_guest_str(exec_env, text_ptr, text_len) } {
        Ok(s) => s,
        Err(code) => return code,
    };
    let Some(res) = (unsafe { with_active(exec_env, |a| a.ctx.create_raw_text(text)) }) else {
        return sys::LYNX_STATUS_INVALID_RENDERER;
    };
    match res {
        Ok(sign) => match unsafe { write_guest_value(exec_env, out_sign, sign.get()) } {
            Ok(()) => sys::LYNX_STATUS_OK,
            Err(code) => code,
        },
        Err(err) => err.status.to_raw(),
    }
}

unsafe extern "C" fn host_set_raw_text(
    exec_env: wasm_exec_env_t,
    sign: i32,
    text_ptr: u32,
    text_len: u32,
) -> u32 {
    let Some(sign) = SignId::new(sign) else {
        return sys::LYNX_STATUS_INVALID_HANDLE;
    };
    let text = match unsafe { read_guest_str(exec_env, text_ptr, text_len) } {
        Ok(s) => s,
        Err(code) => return code,
    };
    unsafe {
        with_active(exec_env, |a| {
            result_to_status(a.ctx.set_raw_text(sign, text))
        })
    }
    .unwrap_or(sys::LYNX_STATUS_INVALID_RENDERER)
}

unsafe extern "C" fn host_append_child(exec_env: wasm_exec_env_t, parent: i32, child: i32) -> u32 {
    let (Some(parent), Some(child)) = (SignId::new(parent), SignId::new(child)) else {
        return sys::LYNX_STATUS_INVALID_HANDLE;
    };
    unsafe {
        with_active(exec_env, |a| {
            result_to_status(a.ctx.append_child(parent, child))
        })
    }
    .unwrap_or(sys::LYNX_STATUS_INVALID_RENDERER)
}

unsafe extern "C" fn host_insert_before(exec_env: wasm_exec_env_t, anchor: i32, child: i32) -> u32 {
    let (Some(anchor), Some(child)) = (SignId::new(anchor), SignId::new(child)) else {
        return sys::LYNX_STATUS_INVALID_HANDLE;
    };
    unsafe {
        with_active(exec_env, |a| {
            result_to_status(a.ctx.insert_before(anchor, child))
        })
    }
    .unwrap_or(sys::LYNX_STATUS_INVALID_RENDERER)
}

unsafe extern "C" fn host_remove_node(exec_env: wasm_exec_env_t, sign: i32) -> u32 {
    let Some(sign) = SignId::new(sign) else {
        return sys::LYNX_STATUS_INVALID_HANDLE;
    };
    unsafe { with_active(exec_env, |a| result_to_status(a.ctx.remove_node(sign))) }
        .unwrap_or(sys::LYNX_STATUS_INVALID_RENDERER)
}

unsafe extern "C" fn host_destroy_node(exec_env: wasm_exec_env_t, sign: i32) -> u32 {
    let Some(sign) = SignId::new(sign) else {
        return sys::LYNX_STATUS_INVALID_HANDLE;
    };
    unsafe { with_active(exec_env, |a| result_to_status(a.ctx.destroy_node(sign))) }
        .unwrap_or(sys::LYNX_STATUS_INVALID_RENDERER)
}

unsafe extern "C" fn host_get_related_node(
    exec_env: wasm_exec_env_t,
    sign: i32,
    relation: u32,
    out_sign: u32,
) -> u32 {
    let Some(sign) = SignId::new(sign) else {
        return sys::LYNX_STATUS_INVALID_HANDLE;
    };
    let Some(relation) = relation_from_raw(relation) else {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    };
    let Some(res) = (unsafe { with_active(exec_env, |a| a.ctx.related_node(sign, relation)) })
    else {
        return sys::LYNX_STATUS_INVALID_RENDERER;
    };
    match res {
        Ok(found) => {
            let raw = found.map_or(sys::LYNX_INVALID_SIGN, SignId::get);
            match unsafe { write_guest_value(exec_env, out_sign, raw) } {
                Ok(()) => sys::LYNX_STATUS_OK,
                Err(code) => code,
            }
        }
        Err(err) => err.status.to_raw(),
    }
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn host_set_attribute(
    exec_env: wasm_exec_env_t,
    sign: i32,
    name_ptr: u32,
    name_len: u32,
    val_tag: u32,
    val_i64: i64,
    val_f64: f64,
    val_ptr: u32,
    val_len: u32,
) -> u32 {
    let Some(sign) = SignId::new(sign) else {
        return sys::LYNX_STATUS_INVALID_HANDLE;
    };
    let name = match unsafe { read_guest_str(exec_env, name_ptr, name_len) } {
        Ok(s) => s,
        Err(code) => return code,
    };
    let value = match unsafe {
        decode_guest_value(exec_env, val_tag, val_i64, val_f64, val_ptr, val_len)
    } {
        Ok(v) => v,
        Err(code) => return code,
    };
    unsafe {
        with_active(exec_env, |a| match value {
            Some(v) => result_to_status(a.ctx.set_attr(sign, name, v)),
            None => result_to_status(a.ctx.remove_attr(sign, name)),
        })
    }
    .unwrap_or(sys::LYNX_STATUS_INVALID_RENDERER)
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn host_set_style(
    exec_env: wasm_exec_env_t,
    sign: i32,
    prop_ptr: u32,
    prop_len: u32,
    val_tag: u32,
    val_i64: i64,
    val_f64: f64,
    val_ptr: u32,
    val_len: u32,
) -> u32 {
    let Some(sign) = SignId::new(sign) else {
        return sys::LYNX_STATUS_INVALID_HANDLE;
    };
    let prop = match unsafe { read_guest_str(exec_env, prop_ptr, prop_len) } {
        Ok(s) => s,
        Err(code) => return code,
    };
    let value = match unsafe {
        decode_guest_value(exec_env, val_tag, val_i64, val_f64, val_ptr, val_len)
    } {
        Ok(v) => v,
        Err(code) => return code,
    };
    unsafe {
        with_active(exec_env, |a| match value {
            Some(v) => result_to_status(a.ctx.set_style(sign, prop, v)),
            None => result_to_status(a.ctx.reset_style(sign, prop)),
        })
    }
    .unwrap_or(sys::LYNX_STATUS_INVALID_RENDERER)
}

unsafe extern "C" fn host_add_style_sheet(
    exec_env: wasm_exec_env_t,
    ct_ptr: u32,
    ct_len: u32,
    data_ptr: u32,
    data_len: u32,
    out_id: u32,
) -> u32 {
    let ct = match unsafe { read_guest_str(exec_env, ct_ptr, ct_len) } {
        Ok(s) => s,
        Err(code) => return code,
    };
    let data = match unsafe { read_guest_bytes(exec_env, data_ptr, data_len) } {
        Ok(b) => b,
        Err(code) => return code,
    };
    let Some(res) = (unsafe { with_active(exec_env, |a| a.ctx.add_style_sheet(ct, data)) }) else {
        return sys::LYNX_STATUS_INVALID_RENDERER;
    };
    match res {
        Ok(id) => match unsafe { write_guest_value(exec_env, out_id, id.get()) } {
            Ok(()) => sys::LYNX_STATUS_OK,
            Err(code) => code,
        },
        Err(err) => err.status.to_raw(),
    }
}

unsafe extern "C" fn host_remove_style_sheet(exec_env: wasm_exec_env_t, sheet: u32) -> u32 {
    let Some(sheet) = StyleSheetId::new(sheet) else {
        return sys::LYNX_STATUS_INVALID_HANDLE;
    };
    unsafe {
        with_active(exec_env, |a| {
            result_to_status(a.ctx.remove_style_sheet(sheet))
        })
    }
    .unwrap_or(sys::LYNX_STATUS_INVALID_RENDERER)
}

unsafe extern "C" fn host_add_event_listener(
    exec_env: wasm_exec_env_t,
    sign: i32,
    name_ptr: u32,
    name_len: u32,
    flags: u32,
    tag: u64,
    out_id: u32,
) -> u32 {
    let Some(sign) = SignId::new(sign) else {
        return sys::LYNX_STATUS_INVALID_HANDLE;
    };
    let name = match unsafe { read_guest_str(exec_env, name_ptr, name_len) } {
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
    let Some(res) = (unsafe {
        with_active(exec_env, |a| {
            a.ctx.add_event_listener(sign, name, listener_flags, tag)
        })
    }) else {
        return sys::LYNX_STATUS_INVALID_RENDERER;
    };
    match res {
        Ok(id) => match unsafe { write_guest_value(exec_env, out_id, id.get()) } {
            Ok(()) => sys::LYNX_STATUS_OK,
            Err(code) => code,
        },
        Err(err) => err.status.to_raw(),
    }
}

unsafe extern "C" fn host_remove_event_listener(exec_env: wasm_exec_env_t, listener: u32) -> u32 {
    let Some(listener) = ListenerId::new(listener) else {
        return sys::LYNX_STATUS_INVALID_HANDLE;
    };
    unsafe {
        with_active(exec_env, |a| {
            result_to_status(a.ctx.remove_event_listener(listener))
        })
    }
    .unwrap_or(sys::LYNX_STATUS_INVALID_RENDERER)
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn host_invoke(
    exec_env: wasm_exec_env_t,
    sign: i32,
    method_ptr: u32,
    method_len: u32,
    val_tag: u32,
    val_i64: i64,
    val_f64: f64,
    val_ptr: u32,
    val_len: u32,
    tag: u64,
) -> u32 {
    let Some(sign) = SignId::new(sign) else {
        return sys::LYNX_STATUS_INVALID_HANDLE;
    };
    let method = match unsafe { read_guest_str(exec_env, method_ptr, method_len) } {
        Ok(s) => s,
        Err(code) => return code,
    };
    let value = match unsafe {
        decode_guest_value(exec_env, val_tag, val_i64, val_f64, val_ptr, val_len)
    } {
        Ok(Some(v)) => v,
        Ok(None) => Value::Null,
        Err(code) => return code,
    };
    unsafe {
        with_active(exec_env, |a| {
            result_to_status(a.ctx.invoke(sign, method, value, NonZeroU64::new(tag)))
        })
    }
    .unwrap_or(sys::LYNX_STATUS_INVALID_RENDERER)
}

unsafe extern "C" fn host_flush(exec_env: wasm_exec_env_t) -> u32 {
    unsafe { with_active(exec_env, |a| result_to_status(a.ctx.flush())) }
        .unwrap_or(sys::LYNX_STATUS_INVALID_RENDERER)
}

unsafe extern "C" fn host_post(exec_env: wasm_exec_env_t, task_id: u64) -> u32 {
    unsafe {
        with_active(exec_env, |a| {
            result_to_status(
                a.dispatcher
                    .post(move |ctx, handler| handler.run_task(ctx, task_id)),
            )
        })
    }
    .unwrap_or(sys::LYNX_STATUS_INVALID_RENDERER)
}

unsafe extern "C" fn host_has_element_query(exec_env: wasm_exec_env_t) -> u32 {
    unsafe { with_active(exec_env, |a| u32::from(a.ctx.element_query().is_some())) }.unwrap_or(0)
}

unsafe extern "C" fn host_query_position_info(
    exec_env: wasm_exec_env_t,
    sign: i32,
    out_ptr: u32,
) -> u32 {
    let Some(sign) = SignId::new(sign) else {
        return sys::LYNX_STATUS_INVALID_HANDLE;
    };
    let Some(res) = (unsafe {
        with_active(exec_env, |a| match a.ctx.element_query() {
            Some(q) => q.position_info(a.ctx, sign),
            None => Err(Error::new(
                Status::Unsupported,
                "host does not support ElementQuery",
            )),
        })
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
            match unsafe { write_guest_value(exec_env, out_ptr, values) } {
                Ok(()) => sys::LYNX_STATUS_OK,
                Err(code) => code,
            }
        }
        Err(err) => err.status.to_raw(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_import_table_matches_shared_contract() {
        let symbols = host_native_symbols();
        assert_eq!(symbols.len(), wasm_abi::HOST_IMPORTS.len());
        for (symbol, (name, signature)) in symbols.iter().zip(wasm_abi::HOST_IMPORTS) {
            // SAFETY: `sym()` receives 'static CStr names/signatures stored in the binary.
            let actual_name = unsafe { CStr::from_ptr(symbol.symbol) }
                .to_str()
                .expect("ASCII import name");
            let actual_signature = unsafe { CStr::from_ptr(symbol.signature) }
                .to_str()
                .expect("ASCII import signature");
            assert_eq!(actual_name, *name, "import name contract drift");
            assert_eq!(actual_signature, *signature, "signature drift for `{name}`");
        }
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
