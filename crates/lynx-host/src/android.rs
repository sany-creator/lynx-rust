//! Android host support for `lynx-renderer`.
//!
//! Resolves `lynx_renderer_get_api` from the already-loaded `liblynx.so` and mounts any
//! `lynx_renderer::Handler` (static Dioxus or dynamic Wasm) onto an Android `LynxView`'s
//! registered `host_token`.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::sync::OnceLock;

use lynx_renderer::{Error, Handler, HostId, Renderer, RendererApi, Status, sys};

use crate::MountedHost;

const RTLD_LAZY: c_int = 0x0001;
const RTLD_NOLOAD: c_int = 0x0004;
const ANDROID_LOG_ERROR: c_int = 6;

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

/// Mounts a renderer onto an Android `LynxView`'s `host_token` (obtained via
/// `LynxView.registerNativeRendererHost()`).
pub fn mount<H, F>(host_token: i64, mount_fn: F) -> Result<MountedHost, Error>
where
    H: Handler,
    F: FnOnce(&RendererApi, HostId) -> Result<Renderer<H>, Error>,
{
    let host = HostId::new(host_token as u64).ok_or_else(|| {
        Error::new(
            Status::InvalidArgument,
            "Android LynxView host_token must be non-zero",
        )
    })?;
    let api = renderer_api()?;
    let renderer = mount_fn(&api, host)?;
    Ok(MountedHost::new(renderer))
}

/// JNI convenience wrapper around [`mount`]: returns a non-zero opaque handle on success, or `0`
/// on failure (logging the error to Android logcat under tag `LynxHost`).
pub fn mount_raw<H, F>(host_token: i64, mount_fn: F) -> i64
where
    H: Handler,
    F: FnOnce(&RendererApi, HostId) -> Result<Renderer<H>, Error>,
{
    match mount(host_token, mount_fn) {
        Ok(mounted) => mounted.into_raw(),
        Err(err) => {
            log_error(&format!("mount_raw failed: {err}"));
            0
        }
    }
}

/// JNI convenience wrapper that destroys a handle previously returned by [`mount_raw`].
///
/// # Safety
///
/// `handle` must be `0` or a live handle returned by [`mount_raw`] that has not yet been
/// destroyed.
pub unsafe fn destroy_raw(handle: i64) {
    if let Some(mounted) = unsafe { MountedHost::from_raw(handle) } {
        if let Err(err) = mounted.destroy() {
            log_error(&format!("destroy_raw failed: {err}"));
        }
    }
}

/// Copies a JNI `jbyteArray` into an owned `Vec<u8>` using the standard JNI vtable
/// (`GetArrayLength` = slot 171, `GetByteArrayRegion` = slot 200).
///
/// # Safety
///
/// `env` must be a valid `JNIEnv*` for the current thread and `array` must be a valid
/// `jbyteArray` (or null, in which case an empty `Vec` is returned).
pub unsafe fn read_jbyte_array(env: *mut c_void, array: *mut c_void) -> Vec<u8> {
    if env.is_null() || array.is_null() {
        return Vec::new();
    }
    type GetArrayLengthFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> i32;
    type GetByteArrayRegionFn =
        unsafe extern "C" fn(*mut c_void, *mut c_void, i32, i32, *mut i8);

    // SAFETY: `JNIEnv` is a pointer to a pointer to the `JNINativeInterface` function table.
    let vtable = unsafe { *(env.cast::<*const *const c_void>()) };
    if vtable.is_null() {
        return Vec::new();
    }
    let get_len: GetArrayLengthFn = unsafe { std::mem::transmute(*vtable.add(171)) };
    let get_region: GetByteArrayRegionFn = unsafe { std::mem::transmute(*vtable.add(200)) };

    let len = unsafe { get_len(env, array) };
    if len <= 0 {
        return Vec::new();
    }
    let mut buf = vec![0u8; len as usize];
    unsafe { get_region(env, array, 0, len, buf.as_mut_ptr().cast::<i8>()) };
    buf
}
