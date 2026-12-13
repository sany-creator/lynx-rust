//! Minimal raw FFI declarations for WAMR (`third_party/wasm-micro-runtime/core/iwasm/include/wasm_export.h`).

#![allow(non_camel_case_types)]

use std::ffi::{c_char, c_int, c_void};

pub type wasm_module_t = *mut c_void;
pub type wasm_module_inst_t = *mut c_void;
pub type wasm_function_inst_t = *mut c_void;
pub type wasm_exec_env_t = *mut c_void;

pub const WASM_I32: u8 = 0;
pub const WASM_I64: u8 = 1;

pub const WASM_LOG_LEVEL_FATAL: c_int = 0;
pub const WASM_LOG_LEVEL_ERROR: c_int = 1;
pub const WASM_LOG_LEVEL_WARNING: c_int = 2;
pub const WASM_LOG_LEVEL_DEBUG: c_int = 3;
pub const WASM_LOG_LEVEL_VERBOSE: c_int = 4;

#[repr(C)]
#[derive(Clone, Copy)]
pub union WasmValUnion {
    pub i32: i32,
    pub i64: i64,
    pub f32: f32,
    pub f64: f64,
    pub foreign: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct wasm_val_t {
    pub kind: u8,
    pub _paddings: [u8; 7],
    pub of: WasmValUnion,
}

impl wasm_val_t {
    pub const fn i32(v: i32) -> Self {
        Self {
            kind: WASM_I32,
            _paddings: [0; 7],
            of: WasmValUnion { i32: v },
        }
    }

    pub const fn u32(v: u32) -> Self {
        Self::i32(v as i32)
    }

    pub const fn i64(v: i64) -> Self {
        Self {
            kind: WASM_I64,
            _paddings: [0; 7],
            of: WasmValUnion { i64: v },
        }
    }

    pub const fn u64(v: u64) -> Self {
        Self::i64(v as i64)
    }
}

#[repr(C)]
pub struct NativeSymbol {
    pub symbol: *const c_char,
    pub func_ptr: *mut c_void,
    pub signature: *const c_char,
    pub attachment: *mut c_void,
}

// SAFETY: `NativeSymbol` tables only contain static C strings and function pointers.
unsafe impl Sync for NativeSymbol {}

unsafe extern "C" {
    pub fn wasm_runtime_init() -> bool;
    pub fn wasm_runtime_set_log_level(level: c_int);
    pub fn wasm_runtime_thread_env_inited() -> bool;
    pub fn wasm_runtime_init_thread_env() -> bool;
    pub fn wasm_runtime_destroy_thread_env();
    pub fn wasm_runtime_register_natives(
        module_name: *const c_char,
        native_symbols: *mut NativeSymbol,
        n_native_symbols: u32,
    ) -> bool;
    pub fn wasm_runtime_load(
        buf: *mut u8,
        size: u32,
        error_buf: *mut c_char,
        error_buf_size: u32,
    ) -> wasm_module_t;
    pub fn wasm_runtime_unload(module: wasm_module_t);
    pub fn wasm_runtime_instantiate(
        module: wasm_module_t,
        stack_size: u32,
        heap_size: u32,
        error_buf: *mut c_char,
        error_buf_size: u32,
    ) -> wasm_module_inst_t;
    pub fn wasm_runtime_deinstantiate(module_inst: wasm_module_inst_t);
    pub fn wasm_runtime_lookup_function(
        module_inst: wasm_module_inst_t,
        name: *const c_char,
    ) -> wasm_function_inst_t;
    pub fn wasm_runtime_create_exec_env(
        module_inst: wasm_module_inst_t,
        stack_size: u32,
    ) -> wasm_exec_env_t;
    pub fn wasm_runtime_destroy_exec_env(exec_env: wasm_exec_env_t);
    pub fn wasm_runtime_get_module_inst(exec_env: wasm_exec_env_t) -> wasm_module_inst_t;
    pub fn wasm_runtime_call_wasm_a(
        exec_env: wasm_exec_env_t,
        function: wasm_function_inst_t,
        num_results: u32,
        results: *mut wasm_val_t,
        num_args: u32,
        args: *mut wasm_val_t,
    ) -> bool;
    pub fn wasm_runtime_get_exception(module_inst: wasm_module_inst_t) -> *const c_char;
    pub fn wasm_runtime_clear_exception(module_inst: wasm_module_inst_t);
    pub fn wasm_runtime_validate_app_addr(
        module_inst: wasm_module_inst_t,
        app_offset: u64,
        size: u64,
    ) -> bool;
    pub fn wasm_runtime_addr_app_to_native(
        module_inst: wasm_module_inst_t,
        app_offset: u64,
    ) -> *mut c_void;
    pub fn wasm_runtime_set_user_data(exec_env: wasm_exec_env_t, user_data: *mut c_void);
    pub fn wasm_runtime_get_user_data(exec_env: wasm_exec_env_t) -> *mut c_void;
}
