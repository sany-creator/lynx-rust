//! Native resource loading via LynxEngine's upstream `lynx_generic_resource_fetcher` CAPI.
//!
//! Wires the SDK's generic resource fetcher (the mechanism behind `<image src="...">`,
//! `@font-face`, template/lazy-bundle loading, etc.) into the desktop host. The host spawns a
//! detached thread per request so the engine's calling thread is never blocked, fetches the bytes
//! over HTTP(S) (`curl`), `file://`/local paths, or `data:` URIs, and reports the result back
//! through the SDK-owned `lynx_resource_request_t` / `lynx_resource_response_t` handles.
//!
//! Ownership model (mirrors the `WindowShared` finalizer in `linux.rs`):
//! * `attach_to_builder` leaks an `Arc<FetcherState>` as the fetcher's `user_data`; the SDK holds
//!   one refcount for it.
//! * The host's `AttachedFetcher` guard drops that initial refcount right after `lynx_view_create`
//!   returns, leaving the view's `LynxResourceFetcherHolder`s to keep the fetcher alive.
//! * When the view is released, the SDK's refcount reaches zero, `fetcher_finalizer` runs, flags
//!   shutdown, cancels in-flight requests, and reclaims the leaked `Arc`.

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// Maximum size (in bytes) accepted for a single fetched resource: 32 MiB.
const MAX_RESOURCE_BYTES: usize = 32 * 1024 * 1024;

// ---------------------------------------------------------------------------------------------
// Opaque C types. These are `#[repr(C)]` zero-sized placeholders; we only ever carry raw
// pointers to the SDK-owned objects across the FFI boundary.
// ---------------------------------------------------------------------------------------------

#[repr(C)]
struct LynxGenericResourceFetcherOpaque {
    _private: [u8; 0],
}

#[repr(C)]
struct LynxResourceRequestOpaque {
    _private: [u8; 0],
}

#[repr(C)]
struct LynxResourceResponseOpaque {
    _private: [u8; 0],
}

// ---------------------------------------------------------------------------------------------
// Function pointer types matching `lynx_generic_resource_fetcher_capi.h`,
// `lynx_resource_request_capi.h`, `lynx_resource_response_capi.h` and
// `lynx_view_builder_capi.h` 1:1.
// ---------------------------------------------------------------------------------------------

type FetcherFinalizerFn = unsafe extern "C" fn(*mut LynxGenericResourceFetcherOpaque, *mut c_void);
type FetcherCreateWithFinalizerFn = unsafe extern "C" fn(
    *mut c_void,
    Option<FetcherFinalizerFn>,
) -> *mut LynxGenericResourceFetcherOpaque;
type FetcherGetUserDataFn =
    unsafe extern "C" fn(*mut LynxGenericResourceFetcherOpaque) -> *mut c_void;
type OnFetchResourceFn = unsafe extern "C" fn(
    *mut LynxGenericResourceFetcherOpaque,
    *mut LynxResourceRequestOpaque,
    *mut LynxResourceResponseOpaque,
);
type OnCancelFetchFn = unsafe extern "C" fn(*mut LynxGenericResourceFetcherOpaque, u64);
type FetcherBindFetchResourceFn =
    unsafe extern "C" fn(*mut LynxGenericResourceFetcherOpaque, OnFetchResourceFn);
type FetcherBindCancelFetchFn =
    unsafe extern "C" fn(*mut LynxGenericResourceFetcherOpaque, OnCancelFetchFn);
type FetcherReleaseFn = unsafe extern "C" fn(*mut LynxGenericResourceFetcherOpaque);
type RequestGetIdFn = unsafe extern "C" fn(*mut LynxResourceRequestOpaque) -> u64;
type RequestGetUrlFn = unsafe extern "C" fn(*mut LynxResourceRequestOpaque) -> *const c_char;
type RequestReleaseFn = unsafe extern "C" fn(*mut LynxResourceRequestOpaque);
type ResponseSetCodeFn = unsafe extern "C" fn(*mut LynxResourceResponseOpaque, c_int);
type ResponseSetErrorMessageFn =
    unsafe extern "C" fn(*mut LynxResourceResponseOpaque, *const c_char);
type ResponseDataDtorFn = unsafe extern "C" fn(*mut u8, usize, *mut c_void);
type ResponseSetDataFn = unsafe extern "C" fn(
    *mut LynxResourceResponseOpaque,
    *mut u8,
    usize,
    Option<ResponseDataDtorFn>,
    *mut c_void,
);
type ResponseCallbackFn = unsafe extern "C" fn(*mut LynxResourceResponseOpaque);
type ResponseReleaseFn = unsafe extern "C" fn(*mut LynxResourceResponseOpaque);
type ViewBuilderSetGenericResourceFetcherFn =
    unsafe extern "C" fn(*mut c_void, *mut LynxGenericResourceFetcherOpaque);

/// The subset of the resource-fetcher CAPI the host needs, resolved once from the already-open
/// `liblynx.so` / `libLynx.dylib` handle.
#[derive(Clone, Copy)]
pub(crate) struct ResourceFetcherApi {
    create_with_finalizer: FetcherCreateWithFinalizerFn,
    get_user_data: FetcherGetUserDataFn,
    bind_fetch_resource: FetcherBindFetchResourceFn,
    bind_cancel_fetch: FetcherBindCancelFetchFn,
    release: FetcherReleaseFn,
    request_get_id: RequestGetIdFn,
    request_get_url: RequestGetUrlFn,
    request_release: RequestReleaseFn,
    response_set_code: ResponseSetCodeFn,
    response_set_error_message: ResponseSetErrorMessageFn,
    response_set_data: ResponseSetDataFn,
    response_callback: ResponseCallbackFn,
    response_release: ResponseReleaseFn,
    view_builder_set_generic_resource_fetcher: ViewBuilderSetGenericResourceFetcherFn,
}

// ---------------------------------------------------------------------------------------------
// `dlsym` / `GetProcAddress` resolution for each desktop platform without extra dependencies.
// ---------------------------------------------------------------------------------------------

#[cfg(all(target_os = "linux", not(feature = "static-link")))]
unsafe fn resolve_symbol(handle: *mut c_void, name: *const c_char) -> *mut c_void {
    unsafe { libc::dlsym(handle, name) }
}

#[cfg(all(target_os = "macos", not(feature = "static-link")))]
unsafe fn resolve_symbol(handle: *mut c_void, name: *const c_char) -> *mut c_void {
    // `dlsym` lives in libSystem on macOS; declare it locally (mirrors `macos.rs`) rather than
    // pulling `libc` in as a new macOS dependency.
    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }
    unsafe { dlsym(handle, name) }
}

#[cfg(all(target_os = "windows", not(feature = "static-link")))]
unsafe fn resolve_symbol(handle: *mut c_void, name: *const c_char) -> *mut c_void {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const c_char) -> *mut c_void;
    }
    unsafe { GetProcAddress(handle, name) }
}

// SAFETY: `handle` must be a valid `dlopen` handle; `name` a NUL-terminated symbol name. Returns
// `None` when the symbol is absent so `ResourceFetcherApi::try_load` can degrade cleanly.
#[cfg(not(feature = "static-link"))]
unsafe fn try_load_symbol<T>(handle: *mut c_void, name: &str) -> Option<T> {
    let cname = CString::new(name).ok()?;
    let sym = unsafe { resolve_symbol(handle, cname.as_ptr()) };
    if sym.is_null() {
        return None;
    }
    Some(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&sym) })
}

impl ResourceFetcherApi {
    #[cfg(feature = "static-link")]
    pub(crate) unsafe fn from_static() -> Self {
        unsafe extern "C" {
            fn lynx_generic_resource_fetcher_create_with_finalizer(
                user_data: *mut c_void,
                finalizer: Option<FetcherFinalizerFn>,
            ) -> *mut LynxGenericResourceFetcherOpaque;
            fn lynx_generic_resource_fetcher_get_user_data(
                fetcher: *mut LynxGenericResourceFetcherOpaque,
            ) -> *mut c_void;
            fn lynx_generic_resource_fetcher_bind_fetch_resource(
                fetcher: *mut LynxGenericResourceFetcherOpaque,
                callback: OnFetchResourceFn,
            );
            fn lynx_generic_resource_fetcher_bind_cancel_fetch(
                fetcher: *mut LynxGenericResourceFetcherOpaque,
                callback: OnCancelFetchFn,
            );
            fn lynx_generic_resource_fetcher_release(
                fetcher: *mut LynxGenericResourceFetcherOpaque,
            );
            fn lynx_resource_request_get_id(request: *mut LynxResourceRequestOpaque) -> u64;
            fn lynx_resource_request_get_url(
                request: *mut LynxResourceRequestOpaque,
            ) -> *const c_char;
            fn lynx_resource_request_release(request: *mut LynxResourceRequestOpaque);
            fn lynx_resource_response_set_code(
                response: *mut LynxResourceResponseOpaque,
                code: c_int,
            );
            fn lynx_resource_response_set_error_message(
                response: *mut LynxResourceResponseOpaque,
                error_message: *const c_char,
            );
            fn lynx_resource_response_set_data(
                response: *mut LynxResourceResponseOpaque,
                data: *mut u8,
                length: usize,
                destructor: Option<ResponseDataDtorFn>,
                user_data: *mut c_void,
            );
            fn lynx_resource_response_callback(response: *mut LynxResourceResponseOpaque);
            fn lynx_resource_response_release(response: *mut LynxResourceResponseOpaque);
            fn lynx_view_builder_set_generic_resource_fetcher(
                builder: *mut c_void,
                fetcher: *mut LynxGenericResourceFetcherOpaque,
            );
        }

        Self {
            create_with_finalizer: lynx_generic_resource_fetcher_create_with_finalizer,
            get_user_data: lynx_generic_resource_fetcher_get_user_data,
            bind_fetch_resource: lynx_generic_resource_fetcher_bind_fetch_resource,
            bind_cancel_fetch: lynx_generic_resource_fetcher_bind_cancel_fetch,
            release: lynx_generic_resource_fetcher_release,
            request_get_id: lynx_resource_request_get_id,
            request_get_url: lynx_resource_request_get_url,
            request_release: lynx_resource_request_release,
            response_set_code: lynx_resource_response_set_code,
            response_set_error_message: lynx_resource_response_set_error_message,
            response_set_data: lynx_resource_response_set_data,
            response_callback: lynx_resource_response_callback,
            response_release: lynx_resource_response_release,
            view_builder_set_generic_resource_fetcher:
                lynx_view_builder_set_generic_resource_fetcher,
        }
    }

    // SAFETY: `handle` must be a valid `dlopen` handle to `liblynx.so` / `libLynx.dylib`. Every
    // required symbol is resolved with `try_load_symbol`; if any is missing this returns `None`
    // and the host simply runs without a resource fetcher.
    #[cfg(not(feature = "static-link"))]
    pub(crate) unsafe fn try_load(handle: *mut c_void) -> Option<Self> {
        Some(Self {
            create_with_finalizer: unsafe {
                try_load_symbol(
                    handle,
                    "lynx_generic_resource_fetcher_create_with_finalizer",
                )?
            },
            get_user_data: unsafe {
                try_load_symbol(handle, "lynx_generic_resource_fetcher_get_user_data")?
            },
            bind_fetch_resource: unsafe {
                try_load_symbol(handle, "lynx_generic_resource_fetcher_bind_fetch_resource")?
            },
            bind_cancel_fetch: unsafe {
                try_load_symbol(handle, "lynx_generic_resource_fetcher_bind_cancel_fetch")?
            },
            release: unsafe { try_load_symbol(handle, "lynx_generic_resource_fetcher_release")? },
            request_get_id: unsafe { try_load_symbol(handle, "lynx_resource_request_get_id")? },
            request_get_url: unsafe { try_load_symbol(handle, "lynx_resource_request_get_url")? },
            request_release: unsafe { try_load_symbol(handle, "lynx_resource_request_release")? },
            response_set_code: unsafe {
                try_load_symbol(handle, "lynx_resource_response_set_code")?
            },
            response_set_error_message: unsafe {
                try_load_symbol(handle, "lynx_resource_response_set_error_message")?
            },
            response_set_data: unsafe {
                try_load_symbol(handle, "lynx_resource_response_set_data")?
            },
            response_callback: unsafe {
                try_load_symbol(handle, "lynx_resource_response_callback")?
            },
            response_release: unsafe { try_load_symbol(handle, "lynx_resource_response_release")? },
            view_builder_set_generic_resource_fetcher: unsafe {
                try_load_symbol(handle, "lynx_view_builder_set_generic_resource_fetcher")?
            },
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Shared state & callbacks.
// ---------------------------------------------------------------------------------------------

/// Per-fetcher state shared between the SDK callbacks (engine thread) and the worker threads.
struct FetcherState {
    api: ResourceFetcherApi,
    /// Cancellation flags keyed by `lynx_resource_request_id`.
    cancel_flags: Mutex<HashMap<u64, Arc<AtomicBool>>>,
    shutdown: AtomicBool,
}

/// The `get_user_data` accessor, published before `create_with_finalizer` so `on_fetch_resource`
/// and `on_cancel_fetch` can recover `&FetcherState` from the raw fetcher pointer.
static FETCHER_GET_USER_DATA: OnceLock<FetcherGetUserDataFn> = OnceLock::new();

// SAFETY: the SDK invokes the fetch/cancel callbacks while it holds a reference to the fetcher,
// so the `user_data` pointer (the leaked `Arc<FetcherState>`) is still alive here. We bump the
// strong count and take a temporary owned reference without consuming the SDK's reference.
unsafe fn fetcher_state(
    fetcher: *mut LynxGenericResourceFetcherOpaque,
) -> Option<Arc<FetcherState>> {
    let get_ud = FETCHER_GET_USER_DATA.get()?;
    let ud = unsafe { get_ud(fetcher) };
    if ud.is_null() {
        return None;
    }
    unsafe {
        Arc::increment_strong_count(ud.cast::<FetcherState>());
        Some(Arc::from_raw(ud.cast::<FetcherState>()))
    }
}

unsafe extern "C" fn fetcher_finalizer(
    _fetcher: *mut LynxGenericResourceFetcherOpaque,
    user_data: *mut c_void,
) {
    if user_data.is_null() {
        return;
    }
    // SAFETY: the SDK calls the finalizer exactly once, when the fetcher's refcount reaches
    // zero, transferring ownership of `user_data` back to us.
    let state = unsafe { Arc::from_raw(user_data.cast::<FetcherState>()) };
    state.shutdown.store(true, Ordering::Release);
    let flags: Vec<Arc<AtomicBool>> = {
        let mut map = state.cancel_flags.lock().unwrap_or_else(|p| p.into_inner());
        map.drain().map(|(_, flag)| flag).collect()
    };
    for flag in flags {
        flag.store(true, Ordering::Release);
    }
    // `state` drops here; any in-flight worker thread keeps its own `Arc` clone alive.
}

// SAFETY: the SDK transfers exclusive ownership of `request` to the host for the duration of one
// fetch. We move the raw pointer into a single worker thread that releases it exactly once, so
// the exclusivity is preserved across the thread boundary.
struct RawRequest(*mut LynxResourceRequestOpaque);
unsafe impl Send for RawRequest {}

// SAFETY: the SDK transfers exclusive ownership of `response` to the host for the duration of one
// fetch. We move the raw pointer into a single worker thread that completes and releases it
// exactly once, so the exclusivity is preserved across the thread boundary.
struct RawResponse(*mut LynxResourceResponseOpaque);
unsafe impl Send for RawResponse {}

unsafe extern "C" fn on_fetch_resource(
    fetcher: *mut LynxGenericResourceFetcherOpaque,
    request: *mut LynxResourceRequestOpaque,
    response: *mut LynxResourceResponseOpaque,
) {
    let Some(state) = (unsafe { fetcher_state(fetcher) }) else {
        // Without the API we cannot release the SDK-owned handles; this is unreachable in
        // practice because `FETCHER_GET_USER_DATA` is set before the fetcher is created.
        return;
    };
    let api = state.api;

    let request_id = if request.is_null() {
        0
    } else {
        unsafe { (api.request_get_id)(request) }
    };
    let url = if request.is_null() {
        String::new()
    } else {
        let url_ptr = unsafe { (api.request_get_url)(request) };
        if url_ptr.is_null() {
            String::new()
        } else {
            unsafe { CStr::from_ptr(url_ptr) }
                .to_string_lossy()
                .into_owned()
        }
    };

    let cancel_flag = Arc::new(AtomicBool::new(false));
    if request_id != 0
        && let Ok(mut map) = state.cancel_flags.lock()
    {
        map.insert(request_id, Arc::clone(&cancel_flag));
    }

    let raw_request = RawRequest(request);
    let raw_response = RawResponse(response);
    std::thread::spawn(move || {
        fetch_and_complete(
            state,
            request_id,
            cancel_flag,
            url,
            raw_request,
            raw_response,
        );
    });
}

unsafe extern "C" fn on_cancel_fetch(
    fetcher: *mut LynxGenericResourceFetcherOpaque,
    request_id: u64,
) {
    if request_id == 0 {
        return;
    }
    let Some(state) = (unsafe { fetcher_state(fetcher) }) else {
        return;
    };
    if let Ok(map) = state.cancel_flags.lock()
        && let Some(flag) = map.get(&request_id)
    {
        flag.store(true, Ordering::Release);
    }
}

/// Runs on the worker thread: fetch the bytes, then complete the response and release the SDK
/// handles on every path (success, error, cancel, shutdown).
fn fetch_and_complete(
    state: Arc<FetcherState>,
    request_id: u64,
    cancel_flag: Arc<AtomicBool>,
    url: String,
    request: RawRequest,
    response: RawResponse,
) {
    let api = state.api;
    let req = request.0;
    let resp = response.0;

    let cancelled_before =
        state.shutdown.load(Ordering::Acquire) || cancel_flag.load(Ordering::Acquire);
    let fetched = if cancelled_before {
        Err("cancelled".to_owned())
    } else {
        fetch_url_bytes(&url, MAX_RESOURCE_BYTES)
    };
    let still_active =
        !state.shutdown.load(Ordering::Acquire) && !cancel_flag.load(Ordering::Acquire);

    let (code, data, error_msg): (c_int, Option<Vec<u8>>, Option<String>) = match fetched {
        Ok(bytes) if still_active && !bytes.is_empty() => (0, Some(bytes), None),
        Ok(_) if still_active => (-1, None, Some("empty resource".to_owned())),
        Ok(_) => (-1, None, Some("cancelled".to_owned())),
        Err(err) => (-1, None, Some(err)),
    };

    unsafe {
        if !resp.is_null() {
            (api.response_set_code)(resp, code);
            match (data, error_msg) {
                (Some(mut bytes), _) => {
                    // SAFETY: with a null `dtor` the SDK copies the buffer synchronously, so the
                    // `Vec<u8>` stays owned by Rust and is freed cleanly right after this call.
                    (api.response_set_data)(
                        resp,
                        bytes.as_mut_ptr(),
                        bytes.len(),
                        None,
                        std::ptr::null_mut(),
                    );
                }
                (_, Some(msg)) => {
                    let c_msg = CString::new(msg).unwrap_or_default();
                    (api.response_set_error_message)(resp, c_msg.as_ptr());
                }
                _ => {}
            }
            (api.response_callback)(resp);
            (api.response_release)(resp);
        }
        if !req.is_null() {
            (api.request_release)(req);
        }
    }

    if request_id != 0
        && let Ok(mut map) = state.cancel_flags.lock()
    {
        map.remove(&request_id);
    }
}

// ---------------------------------------------------------------------------------------------
// Attaching to a view builder.
// ---------------------------------------------------------------------------------------------

/// RAII guard for the host's initial reference to a generic resource fetcher. Dropping it calls
/// `lynx_generic_resource_fetcher_release`, leaving the view's own holders to keep it alive.
pub(crate) struct AttachedFetcher {
    api: ResourceFetcherApi,
    raw: *mut LynxGenericResourceFetcherOpaque,
}

impl Drop for AttachedFetcher {
    fn drop(&mut self) {
        unsafe { (self.api.release)(self.raw) };
    }
}

impl ResourceFetcherApi {
    /// Creates a fetcher bound to this view builder, wiring `on_fetch_resource` / `on_cancel_fetch`
    /// and registering it via `lynx_view_builder_set_generic_resource_fetcher`.
    ///
    /// The caller must keep the returned guard alive until `lynx_view_create` returns; dropping it
    /// (before or after) only releases the host's initial refcount.
    pub(crate) fn attach_to_builder(self, builder: *mut c_void) -> Option<AttachedFetcher> {
        let state = Arc::new(FetcherState {
            api: self,
            cancel_flags: Mutex::new(HashMap::new()),
            shutdown: AtomicBool::new(false),
        });

        // Publish the accessor before creating the fetcher so the callbacks can recover `state`.
        let _ = FETCHER_GET_USER_DATA.set(self.get_user_data);

        let user_data = Arc::into_raw(state) as *mut c_void;
        let fetcher = unsafe { (self.create_with_finalizer)(user_data, Some(fetcher_finalizer)) };
        if fetcher.is_null() {
            // SAFETY: `user_data` is the `Arc` we just leaked; reclaim it on failure.
            let _ = unsafe { Arc::from_raw(user_data.cast::<FetcherState>()) };
            return None;
        }

        unsafe {
            (self.bind_fetch_resource)(fetcher, on_fetch_resource);
            (self.bind_cancel_fetch)(fetcher, on_cancel_fetch);
            (self.view_builder_set_generic_resource_fetcher)(builder, fetcher);
        }

        Some(AttachedFetcher {
            api: self,
            raw: fetcher,
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Pure byte-fetching helpers (unit-testable, no FFI).
// ---------------------------------------------------------------------------------------------

/// Fetches the bytes for `url` up to `max_bytes`, without touching the SDK.
fn fetch_url_bytes(url: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    if url.starts_with("data:") {
        let bytes = decode_data_uri(url)?;
        if bytes.len() > max_bytes {
            return Err(format!("data: URI exceeds {max_bytes} bytes"));
        }
        return Ok(bytes);
    }

    if url.starts_with("http://") || url.starts_with("https://") {
        let output = std::process::Command::new("curl")
            .args([
                "--fail",
                "--location",
                "--silent",
                "--show-error",
                "--max-time",
                "20",
                "--max-filesize",
                "33554432",
            ])
            .arg(url)
            .output()
            .map_err(|e| format!("failed to spawn curl: {e}"))?;
        if !output.status.success() {
            return Err(format!(
                "curl exited with {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        return Ok(output.stdout);
    }

    let path = local_path_from_url(url)?;
    let metadata = std::fs::metadata(&path)
        .map_err(|e| format!("failed to stat `{}`: {e}", path.display()))?;
    if metadata.len() > max_bytes as u64 {
        return Err(format!(
            "file `{}` exceeds {max_bytes} bytes",
            path.display()
        ));
    }
    std::fs::read(&path).map_err(|e| format!("failed to read `{}`: {e}", path.display()))
}

/// Maps a plain local path or a `file://` URL to a filesystem path. Supports the empty
/// (`file:///...`) and `localhost` authorities, plus Windows drive-letter forms such as
/// `file:///C:/path` and `file://C:/path`.
fn local_path_from_url(url: &str) -> Result<PathBuf, String> {
    let Some(rest) = url.strip_prefix("file://") else {
        return Ok(PathBuf::from(url));
    };
    let path = if let Some(host_path) = rest.strip_prefix("localhost") {
        if host_path.is_empty() || host_path.starts_with('/') {
            host_path.to_owned()
        } else {
            return Err(format!("unsupported `file://` URL host in `{url}`"));
        }
    } else if rest.starts_with('/') || is_windows_drive_path(rest) {
        rest.to_owned()
    } else {
        return Err(format!("unsupported `file://` URL host in `{url}`"));
    };
    // `/C:/dir/file` is the canonical URL path form of `C:/dir/file` on Windows.
    let path = match path.strip_prefix('/') {
        Some(stripped) if cfg!(windows) && is_windows_drive_path(stripped) => stripped.to_owned(),
        _ => path,
    };
    Ok(PathBuf::from(path))
}

fn is_windows_drive_path(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'/' || bytes[2] == b'\\')
}

/// Decodes a `data:` URI into raw bytes. Only base64 payloads (`;base64`) are supported;
/// percent/plain-text data URIs are rejected.
fn decode_data_uri(uri: &str) -> Result<Vec<u8>, String> {
    let rest = uri
        .strip_prefix("data:")
        .ok_or_else(|| "not a `data:` URI".to_owned())?;
    let (meta, payload) = rest
        .split_once(',')
        .ok_or_else(|| "`data:` URI is missing a `,` separator".to_owned())?;
    if !meta.to_ascii_lowercase().contains(";base64") {
        return Err("non-base64 `data:` URIs are not supported".to_owned());
    }
    base64_decode(payload)
}

/// Minimal pure-Rust base64 decoder (standard alphabet + `=` padding, whitespace tolerated).
fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
    fn value(byte: u8) -> Option<u8> {
        Some(match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        })
    }

    let bytes: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if bytes.is_empty() {
        return Ok(Vec::new());
    }

    let padding = bytes.iter().rev().take_while(|&&b| b == b'=').count();
    if padding > 2 {
        return Err("invalid base64 padding".to_owned());
    }
    let unpadded_len = bytes.len() - padding;
    if unpadded_len % 4 == 1 {
        return Err("invalid base64 length".to_owned());
    }
    let core = &bytes[..unpadded_len];

    let mut out = Vec::with_capacity(unpadded_len / 4 * 3 + 2);
    let mut chunk = [0u8; 4];
    for (i, &byte) in core.iter().enumerate() {
        let v = value(byte).ok_or_else(|| "invalid base64 character".to_owned())?;
        chunk[i % 4] = v;
        if i % 4 == 3 {
            out.push((chunk[0] << 2) | (chunk[1] >> 4));
            out.push((chunk[1] << 4) | (chunk[2] >> 2));
            out.push((chunk[2] << 6) | chunk[3]);
        }
    }

    let rem = core.len() % 4;
    if rem == 2 {
        out.push((chunk[0] << 2) | (chunk[1] >> 4));
    } else if rem == 3 {
        out.push((chunk[0] << 2) | (chunk[1] >> 4));
        out.push((chunk[1] << 4) | (chunk[2] >> 2));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unique temp directory under the system temp dir, removed on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "lynx-host-resource-fetcher-{tag}-{}",
                std::process::id()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn file(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn fetch_url_bytes_reads_local_file_and_file_url() {
        let dir = TempDir::new("local");
        let file = dir.file("asset.txt");
        let content = b"hello, lynx resource fetcher!".to_vec();
        std::fs::write(&file, &content).unwrap();

        // Plain local path.
        assert_eq!(
            fetch_url_bytes(file.to_str().unwrap(), MAX_RESOURCE_BYTES).unwrap(),
            content
        );
        // `file://` URL with an empty authority. Windows paths need `file:///C:/...` form.
        let file_url_path = if cfg!(windows) {
            format!("/{}", file.to_string_lossy().replace('\\', "/"))
        } else {
            file.to_string_lossy().into_owned()
        };
        let url = format!("file://{file_url_path}");
        assert_eq!(fetch_url_bytes(&url, MAX_RESOURCE_BYTES).unwrap(), content);
        // `file://localhost` authority.
        let localhost_url = format!("file://localhost{file_url_path}");
        assert_eq!(
            fetch_url_bytes(&localhost_url, MAX_RESOURCE_BYTES).unwrap(),
            content
        );
        if cfg!(windows) {
            // Alternate Windows drive-letter form without the leading slash.
            let drive_url = format!("file://{}", file.to_string_lossy().replace('\\', "/"));
            assert_eq!(
                fetch_url_bytes(&drive_url, MAX_RESOURCE_BYTES).unwrap(),
                content
            );
        }
    }

    #[test]
    fn fetch_url_bytes_rejects_missing_and_oversized_files() {
        let dir = TempDir::new("missing");

        // Missing file.
        let missing = dir.file("nope.bin");
        assert!(fetch_url_bytes(missing.to_str().unwrap(), MAX_RESOURCE_BYTES).is_err());

        // Oversized file (limit of 4 bytes).
        let file = dir.file("sized.bin");
        std::fs::write(&file, [1u8, 2, 3, 4, 5]).unwrap();
        assert!(fetch_url_bytes(file.to_str().unwrap(), 4).is_err());

        // Exactly at the limit is fine.
        std::fs::write(&file, [1u8, 2, 3, 4]).unwrap();
        assert_eq!(
            fetch_url_bytes(file.to_str().unwrap(), 4).unwrap(),
            vec![1, 2, 3, 4]
        );
    }

    #[test]
    fn decode_data_uri_decodes_base64_png() {
        // 8-byte PNG magic encoded in base64.
        let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        let uri = "data:image/png;base64,iVBORw0KGgo=";
        assert_eq!(decode_data_uri(uri).unwrap(), png);
    }

    #[test]
    fn decode_data_uri_rejects_invalid_base64() {
        assert!(decode_data_uri("data:image/png;base64,not valid base64!").is_err());
        assert!(decode_data_uri("data:image/png;base64,$$$").is_err());
    }

    #[test]
    fn decode_data_uri_rejects_non_base64() {
        assert!(decode_data_uri("data:text/plain,hello").is_err());
        assert!(decode_data_uri("not a data uri").is_err());
    }
}
