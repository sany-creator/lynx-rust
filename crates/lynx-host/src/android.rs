//! Android host backend for `lynx-host`.
//!
//! Maps [`HostApp::open`], [`WindowHandle::replace`], and [`WindowHandle::close`] onto
//! Android `Activity` + `LynxView` via `com.lynx.host.LynxHostRuntime` and `LynxHostActivity`.

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr;
use std::sync::{Arc, Mutex, OnceLock};

use lynx_renderer::{Error, HostId, RendererApi, Status, sys};

use crate::{
    BoxedMountable, Host, HostApp, HostCapabilities, PlatformApp, WindowConfig, WindowPresentation,
};

const RTLD_LAZY: c_int = 0x0001;
const RTLD_NOLOAD: c_int = 0x0004;
const ANDROID_LOG_ERROR: c_int = 6;
const JNI_VERSION_1_6: c_int = 0x0001_0006;
const JNI_OK: c_int = 0;

unsafe extern "C" {
    fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
}

#[link(name = "log")]
unsafe extern "C" {
    fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
}

fn log_error(message: &str) {
    if let Ok(text) = CString::new(message) {
        unsafe {
            __android_log_write(ANDROID_LOG_ERROR, c"LynxHost".as_ptr(), text.as_ptr());
        }
    }
}

static CACHED_API: OnceLock<Result<RendererApi, Error>> = OnceLock::new();

/// Resolves and caches [`RendererApi`] from `liblynx.so`'s `lynx_renderer_get_api` symbol.
pub fn renderer_api() -> Result<RendererApi, Error> {
    CACHED_API
        .get_or_init(|| {
            let mut handle = unsafe { dlopen(c"liblynx.so".as_ptr(), RTLD_NOLOAD | RTLD_LAZY) };
            if handle.is_null() {
                handle = unsafe { dlopen(c"liblynx.so".as_ptr(), RTLD_LAZY) };
            }
            if handle.is_null() {
                let err = unsafe { dlerror() };
                let detail = if err.is_null() {
                    "unknown dlopen error".to_owned()
                } else {
                    unsafe { CStr::from_ptr(err) }
                        .to_string_lossy()
                        .into_owned()
                };
                return Err(Error::new(
                    Status::HostError,
                    format!("failed to open liblynx.so: {detail}"),
                ));
            }

            let sym = unsafe { dlsym(handle, c"lynx_renderer_get_api".as_ptr()) };
            if sym.is_null() {
                return Err(Error::new(
                    Status::Unsupported,
                    "symbol `lynx_renderer_get_api` not found in liblynx.so",
                ));
            }
            let get_api: sys::LynxRendererGetApiFn = unsafe { std::mem::transmute(sym) };
            unsafe { RendererApi::from_get_api(get_api) }
        })
        .clone()
}

/// Attaches a [`Host`] to an existing Android `LynxView` host token.
pub(crate) fn attach(host_token: u64) -> Result<Host, Error> {
    let host_id = HostId::new(host_token).ok_or_else(|| {
        Error::new(
            Status::InvalidArgument,
            "Android LynxView host_token must be non-zero",
        )
    })?;
    let api = renderer_api()?;
    Ok(Host::from_api(api, host_id))
}

// ---- Minimal Raw JNI Helpers (verified against NDK jni.h) ----

#[repr(C)]
#[derive(Clone, Copy)]
union JValue {
    z: u8,
    i: i32,
    j: i64,
    l: *mut c_void,
}

unsafe fn jni_vtable(env: *mut c_void) -> Option<*const *const c_void> {
    if env.is_null() {
        return None;
    }
    let table = unsafe { *(env.cast::<*const *const c_void>()) };
    if table.is_null() { None } else { Some(table) }
}

unsafe fn get_jni_env(vm: *mut c_void) -> Option<*mut c_void> {
    if vm.is_null() {
        return None;
    }
    let table = unsafe { *(vm.cast::<*const *const c_void>()) };
    if table.is_null() {
        return None;
    }
    type GetEnvFn = unsafe extern "C" fn(*mut c_void, *mut *mut c_void, c_int) -> c_int;
    type AttachFn = unsafe extern "C" fn(*mut c_void, *mut *mut c_void, *mut c_void) -> c_int;

    let get_env: GetEnvFn = unsafe { std::mem::transmute(*table.add(6)) };
    let mut env: *mut c_void = ptr::null_mut();
    if unsafe { get_env(vm, &mut env, JNI_VERSION_1_6) } == JNI_OK && !env.is_null() {
        return Some(env);
    }
    let attach: AttachFn = unsafe { std::mem::transmute(*table.add(4)) };
    if unsafe { attach(vm, &mut env, ptr::null_mut()) } == JNI_OK && !env.is_null() {
        return Some(env);
    }
    None
}

unsafe fn clear_exception_if_any(env: *mut c_void) -> bool {
    let Some(table) = (unsafe { jni_vtable(env) }) else {
        return false;
    };
    type ExceptionCheckFn = unsafe extern "C" fn(*mut c_void) -> u8;
    type ExceptionClearFn = unsafe extern "C" fn(*mut c_void);
    let check: ExceptionCheckFn = unsafe { std::mem::transmute(*table.add(228)) };
    if unsafe { check(env) } != 0 {
        let clear: ExceptionClearFn = unsafe { std::mem::transmute(*table.add(17)) };
        unsafe { clear(env) };
        true
    } else {
        false
    }
}

/// Copies a JNI `jbyteArray` into an owned `Vec<u8>`.
///
/// # Safety
///
/// `env` must be a valid `JNIEnv*` for the current thread and `array` must be a valid
/// `jbyteArray` (or null, in which case an empty `Vec` is returned).
pub unsafe fn read_jbyte_array(env: *mut c_void, array: *mut c_void) -> Vec<u8> {
    let Some(table) = (unsafe { jni_vtable(env) }) else {
        return Vec::new();
    };
    if array.is_null() {
        return Vec::new();
    }
    type GetArrayLengthFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> i32;
    type GetByteArrayRegionFn = unsafe extern "C" fn(*mut c_void, *mut c_void, i32, i32, *mut i8);

    let get_len: GetArrayLengthFn = unsafe { std::mem::transmute(*table.add(171)) };
    let get_region: GetByteArrayRegionFn = unsafe { std::mem::transmute(*table.add(200)) };

    let len = unsafe { get_len(env, array) };
    if len <= 0 {
        return Vec::new();
    }
    let mut buf = vec![0u8; len as usize];
    unsafe { get_region(env, array, 0, len, buf.as_mut_ptr().cast::<i8>()) };
    buf
}

// ---- Android PlatformApp Implementation ----

struct WindowEntry {
    slot: WindowSlot,
    on_close: Option<Arc<dyn Fn() + Send + Sync>>,
}

enum WindowSlot {
    Pending(BoxedMountable),
    Live(Host),
}

struct AndroidRuntimeBridge {
    vm: *mut c_void,
    runtime_global: *mut c_void,
    open_window_mid: *mut c_void,
    close_window_mid: *mut c_void,
    windows: Mutex<HashMap<u64, WindowEntry>>,
}

// SAFETY: `vm`, `runtime_global` (GlobalRef), and `jmethodID`s are process-wide and thread-safe
// under JNI rules; `windows` is guarded by `Mutex`.
unsafe impl Send for AndroidRuntimeBridge {}
unsafe impl Sync for AndroidRuntimeBridge {}

static ANDROID_BRIDGE: OnceLock<Arc<AndroidRuntimeBridge>> = OnceLock::new();
static ANDROID_APP: OnceLock<HostApp> = OnceLock::new();

/// Returns the active Android [`HostApp`] once `LynxHostRuntime.init()` has run.
pub fn app() -> Option<HostApp> {
    ANDROID_APP.get().cloned()
}

impl PlatformApp for AndroidRuntimeBridge {
    fn capabilities(&self) -> HostCapabilities {
        HostCapabilities::WINDOW
            .union(HostCapabilities::DIALOG)
            .union(HostCapabilities::SHEET)
            .union(HostCapabilities::MULTI_WINDOW)
    }

    fn open(&self, id: u64, config: WindowConfig, page: BoxedMountable) -> Result<(), Error> {
        let presentation_code: i32 = match config.presentation {
            WindowPresentation::Window => 0,
            WindowPresentation::Dialog => 1,
            WindowPresentation::Sheet => 2,
            WindowPresentation::Overlay(_) => {
                return Err(Error::new(
                    Status::Unsupported,
                    "Android does not support overlays",
                ));
            }
        };
        {
            let mut map = self.windows.lock().unwrap_or_else(|e| e.into_inner());
            map.insert(
                id,
                WindowEntry {
                    slot: WindowSlot::Pending(page),
                    on_close: config.on_close.clone(),
                },
            );
        }
        let Some(env) = (unsafe { get_jni_env(self.vm) }) else {
            self.windows
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            return Err(Error::new(Status::HostError, "failed to attach JNIEnv"));
        };
        let Some(table) = (unsafe { jni_vtable(env) }) else {
            return Err(Error::new(Status::HostError, "invalid JNIEnv vtable"));
        };
        type NewStringUtfFn = unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void;
        type CallVoidMethodAFn =
            unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *const JValue);
        type DeleteLocalRefFn = unsafe extern "C" fn(*mut c_void, *mut c_void);

        let new_str: NewStringUtfFn = unsafe { std::mem::transmute(*table.add(167)) };
        let call_void: CallVoidMethodAFn = unsafe { std::mem::transmute(*table.add(63)) };
        let del_local: DeleteLocalRefFn = unsafe { std::mem::transmute(*table.add(23)) };

        let c_title = CString::new(config.title).unwrap_or_else(|_| CString::new("Lynx").unwrap());
        let j_title = unsafe { new_str(env, c_title.as_ptr()) };
        let (has_bg, bg_argb) = match config.background_color {
            Some(c) => (1u8, c as i32),
            None => (0u8, 0i32),
        };
        let args = [
            JValue { j: id as i64 },
            JValue { l: j_title },
            JValue {
                i: presentation_code,
            },
            JValue { z: has_bg },
            JValue { i: bg_argb },
        ];
        unsafe {
            call_void(
                env,
                self.runtime_global,
                self.open_window_mid,
                args.as_ptr(),
            );
            if !j_title.is_null() {
                del_local(env, j_title);
            }
        }
        if unsafe { clear_exception_if_any(env) } {
            self.windows
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            return Err(Error::new(
                Status::HostError,
                "Java exception thrown in LynxHostRuntime.openWindow",
            ));
        }
        Ok(())
    }

    fn replace(&self, id: u64, page: BoxedMountable) -> Result<(), Error> {
        let mut map = self.windows.lock().unwrap_or_else(|e| e.into_inner());
        match map.get_mut(&id).map(|e| &mut e.slot) {
            Some(WindowSlot::Pending(slot)) => {
                *slot = page;
                Ok(())
            }
            Some(WindowSlot::Live(host)) => host.mount_erased(page),
            None => Err(Error::new(
                Status::InvalidHandle,
                format!("Android window {id} does not exist"),
            )),
        }
    }

    fn close(&self, id: u64) {
        let Some(env) = (unsafe { get_jni_env(self.vm) }) else {
            return;
        };
        let Some(table) = (unsafe { jni_vtable(env) }) else {
            return;
        };
        type CallVoidMethodAFn =
            unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *const JValue);
        let call_void: CallVoidMethodAFn = unsafe { std::mem::transmute(*table.add(63)) };
        let args = [JValue { j: id as i64 }];
        unsafe {
            call_void(
                env,
                self.runtime_global,
                self.close_window_mid,
                args.as_ptr(),
            );
            let _ = clear_exception_if_any(env);
        }
    }
}

#[doc(hidden)]
pub mod __jni_runtime {
    use super::*;

    /// Called from `Java_com_lynx_host_LynxHostRuntime_nativeInit`.
    pub unsafe fn init<F>(env: *mut c_void, runtime_obj: *mut c_void, start: F)
    where
        F: FnOnce(&HostApp),
    {
        if let Some(existing) = ANDROID_APP.get() {
            start(existing);
            return;
        }
        let Some(table) = (unsafe { jni_vtable(env) }) else {
            log_error("nativeInit: invalid JNIEnv");
            return;
        };
        type GetJavaVmFn = unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> c_int;
        type NewGlobalRefFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
        type GetObjectClassFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
        type GetMethodIdFn = unsafe extern "C" fn(
            *mut c_void,
            *mut c_void,
            *const c_char,
            *const c_char,
        ) -> *mut c_void;
        type DeleteLocalRefFn = unsafe extern "C" fn(*mut c_void, *mut c_void);

        let get_vm: GetJavaVmFn = unsafe { std::mem::transmute(*table.add(219)) };
        let new_global: NewGlobalRefFn = unsafe { std::mem::transmute(*table.add(21)) };
        let get_class: GetObjectClassFn = unsafe { std::mem::transmute(*table.add(31)) };
        let get_mid: GetMethodIdFn = unsafe { std::mem::transmute(*table.add(33)) };
        let del_local: DeleteLocalRefFn = unsafe { std::mem::transmute(*table.add(23)) };

        let mut vm: *mut c_void = ptr::null_mut();
        if unsafe { get_vm(env, &mut vm) } != JNI_OK || vm.is_null() {
            log_error("nativeInit: GetJavaVM failed");
            return;
        }
        let global_ref = unsafe { new_global(env, runtime_obj) };
        let cls = unsafe { get_class(env, runtime_obj) };
        if global_ref.is_null() || cls.is_null() {
            log_error("nativeInit: failed to acquire LynxHostRuntime class/GlobalRef");
            return;
        }
        let open_mid = unsafe {
            get_mid(
                env,
                cls,
                c"openWindow".as_ptr(),
                c"(JLjava/lang/String;IZI)V".as_ptr(),
            )
        };
        let close_mid = unsafe { get_mid(env, cls, c"closeWindow".as_ptr(), c"(J)V".as_ptr()) };
        unsafe { del_local(env, cls) };
        if open_mid.is_null() || close_mid.is_null() {
            let _ = unsafe { clear_exception_if_any(env) };
            log_error("nativeInit: missing openWindow/closeWindow methods on LynxHostRuntime");
            return;
        }

        let bridge = Arc::new(AndroidRuntimeBridge {
            vm,
            runtime_global: global_ref,
            open_window_mid: open_mid,
            close_window_mid: close_mid,
            windows: Mutex::new(HashMap::new()),
        });
        let _ = ANDROID_BRIDGE.set(Arc::clone(&bridge));
        let host_app = HostApp::new(bridge);
        let _ = ANDROID_APP.set(host_app.clone());
        start(&host_app);
    }

    /// Called from `Java_com_lynx_host_LynxHostRuntime_nativeAttachWindow`.
    pub fn attach_window(window_id: i64, host_token: i64) -> u8 {
        let Some(bridge) = ANDROID_BRIDGE.get() else {
            log_error("attach_window: LynxHostRuntime not initialized");
            return 0;
        };
        let id = window_id as u64;
        let (pending, on_close) = {
            let mut map = bridge.windows.lock().unwrap_or_else(|e| e.into_inner());
            match map.remove(&id) {
                Some(WindowEntry {
                    slot: WindowSlot::Pending(page),
                    on_close,
                }) => (page, on_close),
                other => {
                    if let Some(entry) = other {
                        map.insert(id, entry);
                    }
                    log_error(&format!("attach_window: no pending page for window {id}"));
                    return 0;
                }
            }
        };

        let mut host = match attach(host_token as u64) {
            Ok(h) => h,
            Err(err) => {
                log_error(&format!("attach_window({id}): {err}"));
                return 0;
            }
        };
        if let Err(err) = host.mount_erased(pending) {
            log_error(&format!("attach_window({id}) mount failed: {err}"));
            return 0;
        }
        bridge
            .windows
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                id,
                WindowEntry {
                    slot: WindowSlot::Live(host),
                    on_close,
                },
            );
        1
    }

    /// Called from `Java_com_lynx_host_LynxHostRuntime_nativeDetachWindow`.
    pub fn detach_window(window_id: i64) {
        let Some(bridge) = ANDROID_BRIDGE.get() else {
            return;
        };
        let removed = bridge
            .windows
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&(window_id as u64));
        if let Some(entry) = removed {
            let on_close = entry.on_close;
            drop(entry.slot);
            if let Some(cb) = on_close {
                cb();
            }
        }
    }
}
