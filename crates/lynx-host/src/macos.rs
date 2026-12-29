use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::Duration;

use block2::RcBlock;
use lynx_renderer::sys::LynxRendererGetApiFn;
use lynx_renderer::{Error, HostId, RendererApi, Status};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate,
    NSApplicationTerminateReply, NSBackingStoreType, NSColor, NSMenu, NSMenuItem, NSModalResponse,
    NSPanel, NSScreen, NSView, NSWindow, NSWindowCollectionBehavior, NSWindowDelegate,
    NSWindowStyleMask,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{MainThreadMarker, NSNotification, NSObject, NSObjectProtocol, NSString};

use crate::{
    BoxedMountable, HeadlessFrame, Host, HostApp, HostCapabilities, OverlayAnchor, PlatformApp,
    SnapshotCallback, WindowConfig, WindowPresentation,
};

const RTLD_NOW: c_int = 0x2;
const RTLD_GLOBAL: c_int = 0x8;

unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
    // macOS libSystem GCD main-queue dispatch
    static _dispatch_main_q: c_void;
    fn dispatch_async_f(
        queue: *const c_void,
        context: *mut c_void,
        work: extern "C" fn(*mut c_void),
    );
}

#[repr(C)]
struct LynxViewBuilderOpaque {
    _private: [u8; 0],
}

#[repr(C)]
struct LynxViewOpaque {
    _private: [u8; 0],
}

#[repr(C)]
struct LynxViewClientOpaque {
    _private: [u8; 0],
}

type OnFrameTimingFn = unsafe extern "C" fn(*mut LynxViewClientOpaque, i64, i64);
type ViewClientCreateFn = unsafe extern "C" fn(*mut c_void) -> *mut LynxViewClientOpaque;
type ViewClientGetUserDataFn = unsafe extern "C" fn(*mut LynxViewClientOpaque) -> *mut c_void;
type ViewClientBindOnFrameTimingFn =
    unsafe extern "C" fn(*mut LynxViewClientOpaque, OnFrameTimingFn);
type ViewClientReleaseFn = unsafe extern "C" fn(*mut LynxViewClientOpaque);
type ViewAddClientFn = unsafe extern "C" fn(*mut LynxViewOpaque, *mut LynxViewClientOpaque);
type ViewRemoveClientFn = unsafe extern "C" fn(*mut LynxViewOpaque, *mut LynxViewClientOpaque);

#[cfg(feature = "static-link")]
mod static_api {
    use super::*;

    unsafe extern "C" {
        pub fn lynx_log_init(callback: LogCallbackFn);
        pub fn lynx_log_set_minimum_level(level: c_int);
        pub fn lynx_renderer_get_api() -> *const lynx_renderer::sys::LynxRendererApi;
        pub fn lynx_view_builder_create() -> *mut LynxViewBuilderOpaque;
        pub fn lynx_view_builder_release(builder: *mut LynxViewBuilderOpaque);
        pub fn lynx_view_builder_set_screen_size(
            builder: *mut LynxViewBuilderOpaque,
            width: *const f32,
            height: *const f32,
            scale: *const f32,
        );
        pub fn lynx_view_builder_set_frame(
            builder: *mut LynxViewBuilderOpaque,
            x: *const f32,
            y: *const f32,
            width: *const f32,
            height: *const f32,
        );
        pub fn lynx_view_builder_set_parent(
            builder: *mut LynxViewBuilderOpaque,
            parent: *mut c_void,
        );
        pub fn lynx_view_builder_set_enable_js_runtime(
            builder: *mut LynxViewBuilderOpaque,
            enable: bool,
        );
        pub fn lynx_view_builder_set_icu_data_path(
            builder: *mut LynxViewBuilderOpaque,
            icu_data_path: *const c_char,
        );
        pub fn lynx_view_builder_set_windowless_renderer(
            builder: *mut LynxViewBuilderOpaque,
            renderer: *mut LynxWindowlessRendererOpaque,
        );
        pub fn lynx_view_create(
            builder: *mut LynxViewBuilderOpaque,
            parent: *mut c_void,
        ) -> *mut LynxViewOpaque;
        pub fn lynx_view_release(view: *mut LynxViewOpaque);
        pub fn lynx_view_set_frame(
            view: *mut LynxViewOpaque,
            x: *const f32,
            y: *const f32,
            width: *const f32,
            height: *const f32,
        );
        pub fn lynx_view_update_screen_metrics_v2(
            view: *mut LynxViewOpaque,
            width: f32,
            height: f32,
            scale: f32,
        );
        pub fn lynx_view_register_native_renderer_host(view: *mut LynxViewOpaque) -> u64;
        pub fn lynx_view_unregister_native_renderer_host(
            view: *mut LynxViewOpaque,
            host_token: u64,
        ) -> bool;
        pub fn lynx_view_client_create(user_data: *mut c_void) -> *mut LynxViewClientOpaque;
        pub fn lynx_view_client_get_user_data(client: *mut LynxViewClientOpaque) -> *mut c_void;
        pub fn lynx_view_client_bind_on_frame_timing(
            client: *mut LynxViewClientOpaque,
            callback: OnFrameTimingFn,
        );
        pub fn lynx_view_client_release(client: *mut LynxViewClientOpaque);
        pub fn lynx_view_add_client(view: *mut LynxViewOpaque, client: *mut LynxViewClientOpaque);
        pub fn lynx_view_remove_client(
            view: *mut LynxViewOpaque,
            client: *mut LynxViewClientOpaque,
        );
        pub fn lynx_view_take_snapshot(
            view: *mut LynxViewOpaque,
            max_width: usize,
            max_height: usize,
            quality: c_int,
            format: c_int,
            callback: ViewSnapshotCallbackFn,
            user_data: *mut c_void,
        ) -> bool;
        pub fn lynx_windowless_renderer_create_with_finalizer(
            renderer_type: c_int,
            user_data: *mut c_void,
            finalizer: Option<WindowlessFinalizerFn>,
        ) -> *mut LynxWindowlessRendererOpaque;
        pub fn lynx_windowless_renderer_get_user_data(
            renderer: *mut LynxWindowlessRendererOpaque,
        ) -> *mut c_void;
        pub fn lynx_windowless_renderer_bind_on_software_present_v2(
            renderer: *mut LynxWindowlessRendererOpaque,
            callback: WindowlessSoftwarePresentV2Fn,
        );
        pub fn lynx_windowless_renderer_bind_on_post_task(
            renderer: *mut LynxWindowlessRendererOpaque,
            callback: WindowlessPostTaskCbFn,
        );
        pub fn lynx_windowless_renderer_run_task(
            renderer: *mut LynxWindowlessRendererOpaque,
            task: LynxTask,
        );
        pub fn lynx_windowless_renderer_release(renderer: *mut LynxWindowlessRendererOpaque);
    }
}

type ViewBuilderCreateFn = unsafe extern "C" fn() -> *mut LynxViewBuilderOpaque;
type ViewBuilderReleaseFn = unsafe extern "C" fn(*mut LynxViewBuilderOpaque);
type ViewBuilderSetScreenSizeFn =
    unsafe extern "C" fn(*mut LynxViewBuilderOpaque, *const f32, *const f32, *const f32);
type ViewBuilderSetFrameFn = unsafe extern "C" fn(
    *mut LynxViewBuilderOpaque,
    *const f32,
    *const f32,
    *const f32,
    *const f32,
);
type ViewBuilderSetParentFn = unsafe extern "C" fn(*mut LynxViewBuilderOpaque, *mut c_void);
type ViewBuilderSetEnableJsRuntimeFn = unsafe extern "C" fn(*mut LynxViewBuilderOpaque, bool);
type ViewBuilderSetIcuDataPathFn = unsafe extern "C" fn(*mut LynxViewBuilderOpaque, *const c_char);
type ViewCreateFn =
    unsafe extern "C" fn(*mut LynxViewBuilderOpaque, *mut c_void) -> *mut LynxViewOpaque;
type ViewReleaseFn = unsafe extern "C" fn(*mut LynxViewOpaque);
type ViewSetFrameFn =
    unsafe extern "C" fn(*mut LynxViewOpaque, *const f32, *const f32, *const f32, *const f32);
type ViewUpdateScreenMetricsV2Fn = unsafe extern "C" fn(*mut LynxViewOpaque, f32, f32, f32);
#[repr(C)]
struct LynxWindowlessRendererOpaque {
    _private: [u8; 0],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct LynxTask {
    runner: *mut c_void,
    task: u64,
}
// SAFETY: `LynxTask` is an opaque handle passed from `on_post_task` back to
// `lynx_windowless_renderer_run_task` on the renderer's platform thread.
unsafe impl Send for LynxTask {}

type ViewBuilderSetWindowlessRendererFn =
    unsafe extern "C" fn(*mut LynxViewBuilderOpaque, *mut LynxWindowlessRendererOpaque);
type WindowlessFinalizerFn = unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, *mut c_void);
type WindowlessCreateFn = unsafe extern "C" fn(
    c_int,
    *mut c_void,
    Option<WindowlessFinalizerFn>,
) -> *mut LynxWindowlessRendererOpaque;
type WindowlessGetUserDataFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque) -> *mut c_void;
type WindowlessSoftwarePresentV2Fn = unsafe extern "C" fn(
    *mut LynxWindowlessRendererOpaque,
    *const c_void,
    usize,
    usize,
    c_int,
) -> bool;
type WindowlessBindSoftwarePresentV2Fn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, WindowlessSoftwarePresentV2Fn);
type WindowlessPostTaskCbFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, LynxTask, u64);
type WindowlessBindPostTaskFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, WindowlessPostTaskCbFn);
type WindowlessRunTaskFn = unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, LynxTask);
type WindowlessReleaseFn = unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque);

type ViewRegisterHostFn = unsafe extern "C" fn(*mut LynxViewOpaque) -> u64;
type ViewUnregisterHostFn = unsafe extern "C" fn(*mut LynxViewOpaque, u64) -> bool;
type ViewSnapshotCallbackFn = unsafe extern "C" fn(*mut c_void, *const c_char, usize);
type ViewTakeSnapshotFn = unsafe extern "C" fn(
    *mut LynxViewOpaque,
    usize,
    usize,
    c_int,
    c_int,
    ViewSnapshotCallbackFn,
    *mut c_void,
) -> bool;
const LYNX_VIEW_SNAPSHOT_FORMAT_PNG: c_int = 0;
type LogCallbackFn = unsafe extern "C" fn(c_int, *const c_char, *const c_char);
type LogInitFn = unsafe extern "C" fn(LogCallbackFn);
type LogSetMinimumLevelFn = unsafe extern "C" fn(c_int);

const LYNX_LOG_VERBOSE: c_int = 0;
const LYNX_LOG_DEBUG: c_int = 1;
const LYNX_LOG_INFO: c_int = 2;
const LYNX_LOG_WARNING: c_int = 3;
const LYNX_LOG_ERROR: c_int = 4;
const LYNX_LOG_FATAL: c_int = 5;

static MIN_LOG_LEVEL: AtomicI32 = AtomicI32::new(LYNX_LOG_WARNING);

fn configured_min_log_level() -> c_int {
    match std::env::var("LYNX_LOG_LEVEL")
        .ok()
        .as_deref()
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("verbose" | "trace" | "0") => LYNX_LOG_VERBOSE,
        Some("debug" | "1") => LYNX_LOG_DEBUG,
        Some("info" | "2") => LYNX_LOG_INFO,
        Some("warn" | "warning" | "3") => LYNX_LOG_WARNING,
        Some("error" | "4") => LYNX_LOG_ERROR,
        Some("fatal" | "off" | "5") => LYNX_LOG_FATAL,
        _ => LYNX_LOG_WARNING,
    }
}

unsafe extern "C" fn lynx_log_callback(level: c_int, tag: *const c_char, msg: *const c_char) {
    if level < MIN_LOG_LEVEL.load(Ordering::Relaxed) {
        return;
    }
    let level_name = match level {
        LYNX_LOG_VERBOSE => "VERBOSE",
        LYNX_LOG_DEBUG => "DEBUG",
        LYNX_LOG_INFO => "INFO",
        LYNX_LOG_WARNING => "WARN",
        LYNX_LOG_ERROR => "ERROR",
        LYNX_LOG_FATAL => "FATAL",
        _ => "LOG",
    };
    let tag_str = if tag.is_null() {
        "lynx"
    } else {
        unsafe { CStr::from_ptr(tag) }.to_str().unwrap_or("lynx")
    };
    let msg_str = if msg.is_null() {
        ""
    } else {
        unsafe { CStr::from_ptr(msg) }
            .to_str()
            .unwrap_or("")
            .trim_end()
    };
    eprintln!("[{tag_str}/{level_name}] {msg_str}");
}

#[derive(Clone, Copy)]
struct LynxDylib {
    _handle: *mut c_void,
    renderer_get_api: LynxRendererGetApiFn,
    view_builder_create: ViewBuilderCreateFn,
    view_builder_release: ViewBuilderReleaseFn,
    view_builder_set_screen_size: ViewBuilderSetScreenSizeFn,
    view_builder_set_frame: ViewBuilderSetFrameFn,
    view_builder_set_parent: ViewBuilderSetParentFn,
    view_builder_set_enable_js_runtime: ViewBuilderSetEnableJsRuntimeFn,
    view_builder_set_icu_data_path: Option<ViewBuilderSetIcuDataPathFn>,
    view_create: ViewCreateFn,
    view_release: ViewReleaseFn,
    view_set_frame: ViewSetFrameFn,
    view_update_screen_metrics_v2: ViewUpdateScreenMetricsV2Fn,
    view_register_native_renderer_host: ViewRegisterHostFn,
    view_unregister_native_renderer_host: ViewUnregisterHostFn,
    view_client_create: Option<ViewClientCreateFn>,
    view_client_get_user_data: Option<ViewClientGetUserDataFn>,
    view_client_bind_on_frame_timing: Option<ViewClientBindOnFrameTimingFn>,
    view_client_release: Option<ViewClientReleaseFn>,
    view_add_client: Option<ViewAddClientFn>,
    view_remove_client: Option<ViewRemoveClientFn>,
    resource_fetcher: Option<crate::resource_fetcher::ResourceFetcherApi>,
    view_take_snapshot: Option<ViewTakeSnapshotFn>,
    view_builder_set_windowless_renderer: Option<ViewBuilderSetWindowlessRendererFn>,
    windowless_create: Option<WindowlessCreateFn>,
    windowless_get_user_data: Option<WindowlessGetUserDataFn>,
    windowless_bind_software_present_v2: Option<WindowlessBindSoftwarePresentV2Fn>,
    windowless_bind_post_task: Option<WindowlessBindPostTaskFn>,
    windowless_run_task: Option<WindowlessRunTaskFn>,
    windowless_release: Option<WindowlessReleaseFn>,
}

impl LynxDylib {
    unsafe fn load_symbol<T>(handle: *mut c_void, name: &str) -> Result<T, String> {
        let cname = CString::new(name).map_err(|e| e.to_string())?;
        let sym = unsafe { dlsym(handle, cname.as_ptr()) };
        if sym.is_null() {
            return Err(format!("missing symbol `{name}` in libLynx.dylib"));
        }
        Ok(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&sym) })
    }

    unsafe fn try_load_symbol<T>(handle: *mut c_void, name: &str) -> Option<T> {
        let cname = CString::new(name).ok()?;
        let sym = unsafe { dlsym(handle, cname.as_ptr()) };
        if sym.is_null() {
            return None;
        }
        Some(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&sym) })
    }

    fn load(explicit_path: Option<&Path>) -> Result<Self, String> {
        #[cfg(feature = "static-link")]
        {
            let _ = explicit_path;
            return Self::load_static();
        }

        #[cfg(not(feature = "static-link"))]
        Self::load_dynamic(explicit_path)
    }

    #[cfg(feature = "static-link")]
    fn load_static() -> Result<Self, String> {
        unsafe {
            let min_level = configured_min_log_level();
            MIN_LOG_LEVEL.store(min_level, Ordering::Relaxed);
            static_api::lynx_log_init(lynx_log_callback);
            static_api::lynx_log_set_minimum_level(min_level);

            Ok(Self {
                _handle: std::ptr::null_mut(),
                renderer_get_api: static_api::lynx_renderer_get_api,
                view_builder_create: static_api::lynx_view_builder_create,
                view_builder_release: static_api::lynx_view_builder_release,
                view_builder_set_screen_size: static_api::lynx_view_builder_set_screen_size,
                view_builder_set_frame: static_api::lynx_view_builder_set_frame,
                view_builder_set_parent: static_api::lynx_view_builder_set_parent,
                view_builder_set_enable_js_runtime:
                    static_api::lynx_view_builder_set_enable_js_runtime,
                view_builder_set_icu_data_path: Some(
                    static_api::lynx_view_builder_set_icu_data_path,
                ),
                view_create: static_api::lynx_view_create,
                view_release: static_api::lynx_view_release,
                view_set_frame: static_api::lynx_view_set_frame,
                view_update_screen_metrics_v2: static_api::lynx_view_update_screen_metrics_v2,
                view_register_native_renderer_host:
                    static_api::lynx_view_register_native_renderer_host,
                view_unregister_native_renderer_host:
                    static_api::lynx_view_unregister_native_renderer_host,
                view_client_create: Some(static_api::lynx_view_client_create),
                view_client_get_user_data: Some(static_api::lynx_view_client_get_user_data),
                view_client_bind_on_frame_timing: Some(
                    static_api::lynx_view_client_bind_on_frame_timing,
                ),
                view_client_release: Some(static_api::lynx_view_client_release),
                view_add_client: Some(static_api::lynx_view_add_client),
                view_remove_client: Some(static_api::lynx_view_remove_client),
                resource_fetcher: Some(crate::resource_fetcher::ResourceFetcherApi::from_static()),
                view_take_snapshot: Some(static_api::lynx_view_take_snapshot),
                view_builder_set_windowless_renderer: Some(
                    static_api::lynx_view_builder_set_windowless_renderer,
                ),
                windowless_create: Some(static_api::lynx_windowless_renderer_create_with_finalizer),
                windowless_get_user_data: Some(static_api::lynx_windowless_renderer_get_user_data),
                windowless_bind_software_present_v2: Some(
                    static_api::lynx_windowless_renderer_bind_on_software_present_v2,
                ),
                windowless_bind_post_task: Some(
                    static_api::lynx_windowless_renderer_bind_on_post_task,
                ),
                windowless_run_task: Some(static_api::lynx_windowless_renderer_run_task),
                windowless_release: Some(static_api::lynx_windowless_renderer_release),
            })
        }
    }

    #[cfg(not(feature = "static-link"))]
    fn load_dynamic(explicit_path: Option<&Path>) -> Result<Self, String> {
        let candidates = dylib_candidates(explicit_path);
        let mut last_err = String::from("no libLynx.dylib candidate found");

        let mut loaded_handle = std::ptr::null_mut();
        for path in &candidates {
            let Some(path_str) = path.to_str() else {
                continue;
            };
            let Ok(cpath) = CString::new(path_str) else {
                continue;
            };
            let handle = unsafe { dlopen(cpath.as_ptr(), RTLD_NOW | RTLD_GLOBAL) };
            if !handle.is_null() {
                loaded_handle = handle;
                break;
            }
            let err_ptr = unsafe { dlerror() };
            if !err_ptr.is_null() {
                last_err = unsafe { CStr::from_ptr(err_ptr) }
                    .to_string_lossy()
                    .into_owned();
            }
        }

        if loaded_handle.is_null() {
            return Err(format!(
                "failed to load libLynx.dylib (tried {:?}): {last_err}",
                candidates
            ));
        }

        unsafe {
            let min_level = configured_min_log_level();
            MIN_LOG_LEVEL.store(min_level, Ordering::Relaxed);
            if let Some(log_init) =
                Self::try_load_symbol::<LogInitFn>(loaded_handle, "lynx_log_init")
            {
                log_init(lynx_log_callback);
            }
            if let Some(set_min_log_level) = Self::try_load_symbol::<LogSetMinimumLevelFn>(
                loaded_handle,
                "lynx_log_set_minimum_level",
            ) {
                set_min_log_level(min_level);
            }

            Ok(Self {
                _handle: loaded_handle,
                renderer_get_api: Self::load_symbol(loaded_handle, "lynx_renderer_get_api")?,
                view_builder_create: Self::load_symbol(loaded_handle, "lynx_view_builder_create")?,
                view_builder_release: Self::load_symbol(
                    loaded_handle,
                    "lynx_view_builder_release",
                )?,
                view_builder_set_screen_size: Self::load_symbol(
                    loaded_handle,
                    "lynx_view_builder_set_screen_size",
                )?,
                view_builder_set_frame: Self::load_symbol(
                    loaded_handle,
                    "lynx_view_builder_set_frame",
                )?,
                view_builder_set_parent: Self::load_symbol(
                    loaded_handle,
                    "lynx_view_builder_set_parent",
                )?,
                view_builder_set_enable_js_runtime: Self::load_symbol(
                    loaded_handle,
                    "lynx_view_builder_set_enable_js_runtime",
                )?,
                view_builder_set_icu_data_path: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_view_builder_set_icu_data_path",
                ),
                view_create: Self::load_symbol(loaded_handle, "lynx_view_create")?,
                view_release: Self::load_symbol(loaded_handle, "lynx_view_release")?,
                view_set_frame: Self::load_symbol(loaded_handle, "lynx_view_set_frame")?,
                view_update_screen_metrics_v2: Self::load_symbol(
                    loaded_handle,
                    "lynx_view_update_screen_metrics_v2",
                )?,
                view_register_native_renderer_host: Self::load_symbol(
                    loaded_handle,
                    "lynx_view_register_native_renderer_host",
                )?,
                view_unregister_native_renderer_host: Self::load_symbol(
                    loaded_handle,
                    "lynx_view_unregister_native_renderer_host",
                )?,
                view_client_create: Self::try_load_symbol(loaded_handle, "lynx_view_client_create"),
                view_client_get_user_data: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_view_client_get_user_data",
                ),
                view_client_bind_on_frame_timing: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_view_client_bind_on_frame_timing",
                ),
                view_client_release: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_view_client_release",
                ),
                view_add_client: Self::try_load_symbol(loaded_handle, "lynx_view_add_client"),
                view_remove_client: Self::try_load_symbol(loaded_handle, "lynx_view_remove_client"),
                resource_fetcher: crate::resource_fetcher::ResourceFetcherApi::try_load(
                    loaded_handle,
                ),
                view_take_snapshot: Self::try_load_symbol(loaded_handle, "lynx_view_take_snapshot"),
                view_builder_set_windowless_renderer: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_view_builder_set_windowless_renderer",
                ),
                windowless_create: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_create_with_finalizer",
                ),
                windowless_get_user_data: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_get_user_data",
                ),
                windowless_bind_software_present_v2: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_bind_on_software_present_v2",
                ),
                windowless_bind_post_task: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_bind_on_post_task",
                ),
                windowless_run_task: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_run_task",
                ),
                windowless_release: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_release",
                ),
            })
        }
    }
}

fn find_upwards(start: &Path, relative: &str) -> Option<PathBuf> {
    let mut dir = Some(start);
    while let Some(cur) = dir {
        let candidate = cur.join(relative);
        if candidate.is_file() {
            return Some(candidate);
        }
        dir = cur.parent();
    }
    None
}

fn dylib_candidates(explicit: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(p) = explicit {
        out.push(p.to_path_buf());
    }
    if let Ok(env_path) = std::env::var("LYNX_DYLIB_PATH")
        && !env_path.is_empty()
    {
        out.push(PathBuf::from(env_path));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        let fw = exe_dir.join("../Frameworks/libLynx.dylib");
        if fw.is_file() {
            out.push(fw);
        }
        let local = exe_dir.join("libLynx.dylib");
        if local.is_file() {
            out.push(local);
        }
        if let Some(found) = find_upwards(exe_dir, ".deps/lynx-sdk/current/macos/libLynx.dylib") {
            out.push(found);
        }
        if let Some(found) = find_upwards(exe_dir, "third_party/lynx/out/clay_macos/libLynx.dylib")
        {
            out.push(found);
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for rel in [
            ".deps/lynx-sdk/current/macos/libLynx.dylib",
            "third_party/lynx/out/clay_macos/libLynx.dylib",
        ] {
            if let Some(found) = find_upwards(&cwd, rel)
                && !out.contains(&found)
            {
                out.push(found);
            }
        }
    }
    if let Some(out_dylib) = option_env!("LYNX_HOST_OUT_DYLIB") {
        let p = PathBuf::from(out_dylib);
        if p.is_file() && !out.contains(&p) {
            out.push(p);
        }
    }
    out.push(PathBuf::from("libLynx.dylib"));
    out
}

fn resolve_icu_data_path(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = explicit
        && p.is_file()
    {
        return Some(p.to_path_buf());
    }
    if let Ok(env_path) = std::env::var("LYNX_ICU_DATA_PATH") {
        let p = PathBuf::from(env_path);
        if p.is_file() {
            return Some(p);
        }
    }
    #[cfg(feature = "static-link")]
    if let Some(path) = embedded_icu_data_path() {
        return Some(path);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        let res = exe_dir.join("../Resources/icudtl.dat");
        if res.is_file() {
            return Some(res);
        }
        if let Some(found) = find_upwards(exe_dir, ".deps/lynx-sdk/current/macos/icudtl.dat") {
            return Some(found);
        }
        if let Some(found) = find_upwards(
            exe_dir,
            "third_party/lynx/third_party/icu/flutter/icudtl.dat",
        ) {
            return Some(found);
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for rel in [
            ".deps/lynx-sdk/current/macos/icudtl.dat",
            "third_party/lynx/third_party/icu/flutter/icudtl.dat",
        ] {
            if let Some(found) = find_upwards(&cwd, rel) {
                return Some(found);
            }
        }
    }
    if let Some(out_icu) = option_env!("LYNX_HOST_OUT_ICU") {
        let p = PathBuf::from(out_icu);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

#[cfg(feature = "static-link")]
fn embedded_icu_data_path() -> Option<PathBuf> {
    static PATH: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        const BYTES: &[u8] = include_bytes!(env!("LYNX_HOST_OUT_ICU"));
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for &byte in BYTES {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        let path = std::env::temp_dir().join(format!("lynx-icudtl-{hash:016x}.dat"));
        if std::fs::metadata(&path).is_ok_and(|meta| meta.len() == BYTES.len() as u64) {
            return Some(path);
        }
        std::fs::write(&path, BYTES).ok()?;
        Some(path)
    })
    .clone()
}

// SAFETY: `LynxDylib` only stores process-lifetime `dlopen` handles and static function pointers.
unsafe impl Send for LynxDylib {}
unsafe impl Sync for LynxDylib {}

static CLIENT_GET_USER_DATA: std::sync::OnceLock<ViewClientGetUserDataFn> =
    std::sync::OnceLock::new();

thread_local! {
    static MAC_WINDOWS: RefCell<HashMap<u64, Retained<LynxWindowController>>> =
        RefCell::new(HashMap::new());
}

struct FirstFrameGate {
    revealed: AtomicBool,
    closed: AtomicBool,
    window_id: u64,
}

impl FirstFrameGate {
    fn trigger_reveal(self: &Arc<Self>) {
        if self.revealed.swap(true, Ordering::AcqRel) {
            return;
        }
        let raw = Arc::into_raw(Arc::clone(self)) as *mut c_void;
        unsafe {
            dispatch_async_f(&_dispatch_main_q, raw, reveal_window_on_main);
        }
    }
}

unsafe extern "C" fn on_first_frame_timing(
    client: *mut LynxViewClientOpaque,
    _frame_start_ns: i64,
    _frame_finish_ns: i64,
) {
    let Some(&get_ud) = CLIENT_GET_USER_DATA.get() else {
        return;
    };
    let ud = unsafe { get_ud(client) };
    if ud.is_null() {
        return;
    }
    unsafe {
        Arc::increment_strong_count(ud.cast::<FirstFrameGate>());
        let gate = Arc::from_raw(ud.cast::<FirstFrameGate>());
        gate.trigger_reveal();
    }
}

extern "C" fn reveal_window_on_main(ctx: *mut c_void) {
    if ctx.is_null() {
        return;
    }
    let gate = unsafe { Arc::from_raw(ctx.cast::<FirstFrameGate>()) };
    if gate.closed.load(Ordering::Acquire) {
        return;
    }
    let controller = MAC_WINDOWS.with(|map| map.borrow().get(&gate.window_id).cloned());
    if let Some(controller) = controller {
        controller.reveal_window();
    }
}

// AppKit uses a bottom-left screen origin in logical points. Resolve the
// top-left offset within the visible frame before translating to AppKit.
fn place_window(window: &NSWindow, anchor: OverlayAnchor, screen: &NSScreen) {
    let work = screen.visibleFrame();
    let size = window.frame().size;
    let (x, y) = anchor.resolve_top_left(
        0.0,
        0.0,
        work.size.width,
        work.size.height,
        size.width,
        size.height,
    );
    window.setFrameTopLeftPoint(CGPoint::new(
        work.origin.x + x,
        work.origin.y + work.size.height - y,
    ));
}

fn show_window(window: &NSWindow, focusable: bool) {
    if focusable {
        window.makeKeyAndOrderFront(None);
    } else {
        window.orderFrontRegardless();
    }
}

struct WindowInner {
    window_id: u64,
    dylib: LynxDylib,
    window: Option<Retained<NSWindow>>,
    sheet_parent: Option<Retained<NSWindow>>,
    presentation: WindowPresentation,
    focusable: bool,
    lynx_view: *mut LynxViewOpaque,
    lynx_client: *mut LynxViewClientOpaque,
    first_frame_gate: Option<Arc<FirstFrameGate>>,
    host_token: u64,
    host: Option<Host>,
    on_close: Option<Arc<dyn Fn() + Send + Sync>>,
    scale: f64,
    closing: bool,
}

struct WindowIvars {
    inner: RefCell<WindowInner>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = WindowIvars]
    struct LynxWindowController;

    unsafe impl NSObjectProtocol for LynxWindowController {}

    unsafe impl NSWindowDelegate for LynxWindowController {
        #[unsafe(method(windowDidResize:))]
        fn window_did_resize(&self, _notification: &NSNotification) {
            self.handle_resize();
        }

        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _notification: &NSNotification) {
            self.handle_close();
        }
    }
);

impl LynxWindowController {
    fn open(
        mtm: MainThreadMarker,
        window_id: u64,
        config: WindowConfig,
        dylib: LynxDylib,
        page: BoxedMountable,
    ) -> Result<Retained<Self>, Error> {
        let this = mtm.alloc::<Self>().set_ivars(WindowIvars {
            inner: RefCell::new(WindowInner {
                window_id,
                dylib,
                window: None,
                sheet_parent: None,
                presentation: config.presentation,
                focusable: config.focusable,
                lynx_view: std::ptr::null_mut(),
                lynx_client: std::ptr::null_mut(),
                first_frame_gate: None,
                host_token: 0,
                host: None,
                on_close: config.on_close.clone(),
                scale: 2.0,
                closing: false,
            }),
        });
        let controller: Retained<Self> = unsafe { msg_send![super(this), init] };
        controller.setup(mtm, config, page)?;
        Ok(controller)
    }

    fn setup(
        &self,
        mtm: MainThreadMarker,
        config: WindowConfig,
        page: BoxedMountable,
    ) -> Result<(), Error> {
        let app = NSApplication::sharedApplication(mtm);
        let frame = CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(config.width, config.height),
        );
        let mut style_mask = match config.presentation {
            WindowPresentation::Window | WindowPresentation::Overlay(_) => {
                let mut mask = if config.decorations {
                    NSWindowStyleMask::Titled | NSWindowStyleMask::Closable
                } else {
                    NSWindowStyleMask::Borderless
                };
                if config.decorations && config.presentation == WindowPresentation::Window {
                    mask |= NSWindowStyleMask::Miniaturizable;
                }
                if config.resizable {
                    mask |= NSWindowStyleMask::Resizable;
                }
                mask
            }
            WindowPresentation::Dialog | WindowPresentation::Sheet => {
                NSWindowStyleMask::Titled | NSWindowStyleMask::Closable
            }
        };

        let window = if let WindowPresentation::Overlay(_) = config.presentation {
            if !config.focusable {
                style_mask |= NSWindowStyleMask::NonactivatingPanel;
            }
            let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
                mtm.alloc(),
                frame,
                style_mask,
                NSBackingStoreType::Buffered,
                false,
            );
            panel.setFloatingPanel(true);
            panel.setBecomesKeyOnlyIfNeeded(!config.focusable);
            panel.setHidesOnDeactivate(false);
            panel.setExcludedFromWindowsMenu(true);
            panel.setLevel(objc2_app_kit::NSFloatingWindowLevel);
            panel.setCollectionBehavior(
                NSWindowCollectionBehavior::CanJoinAllSpaces
                    | NSWindowCollectionBehavior::FullScreenAuxiliary,
            );
            panel.into_super()
        } else {
            unsafe {
                NSWindow::initWithContentRect_styleMask_backing_defer(
                    mtm.alloc(),
                    frame,
                    style_mask,
                    NSBackingStoreType::Buffered,
                    false,
                )
            }
        };
        // Required whenever `NSWindow` is owned by `Retained<NSWindow>`; otherwise AppKit
        // over-releases on close and crashes during `_NSWindowTransformAnimation dealloc`.
        unsafe { window.setReleasedWhenClosed(false) };
        if let Some((min_w, min_h)) = config.min_size {
            window.setContentMinSize(CGSize::new(min_w, min_h));
        }
        if let Some((max_w, max_h)) = config.max_size {
            window.setContentMaxSize(CGSize::new(max_w, max_h));
        }
        window.setTitle(&NSString::from_str(&config.title));
        window.setDelegate(Some(ProtocolObject::from_ref(self)));
        if config.transparent {
            window.setOpaque(false);
            window.setBackgroundColor(Some(&NSColor::clearColor()));
        }
        if let WindowPresentation::Overlay(overlay) = config.presentation
            && let Some(screen) = NSScreen::mainScreen(mtm)
        {
            place_window(&window, overlay.anchor, &screen);
        } else {
            window.center();
        }

        let content_view = NSView::initWithFrame(mtm.alloc(), frame);
        window.setContentView(Some(&content_view));

        let backing_scale = window.backingScaleFactor();
        let scale = if backing_scale > 0.0 {
            backing_scale
        } else {
            NSScreen::mainScreen(mtm)
                .map(|s| s.backingScaleFactor())
                .unwrap_or(2.0)
        };

        let mut inner = self.ivars().inner.borrow_mut();
        inner.scale = scale;

        let builder = unsafe { (inner.dylib.view_builder_create)() };
        if builder.is_null() {
            return Err(Error::new(
                Status::HostError,
                "lynx_view_builder_create failed",
            ));
        }

        if let Some(set_icu) = inner.dylib.view_builder_set_icu_data_path
            && let Some(icu_path) = resolve_icu_data_path(config.icu_data_path.as_deref())
            && let Some(icu_str) = icu_path.to_str()
            && let Ok(c_icu) = CString::new(icu_str)
        {
            unsafe { set_icu(builder, c_icu.as_ptr()) };
        }

        let x: f32 = 0.0;
        let y: f32 = 0.0;
        let w = config.width as f32;
        let h = config.height as f32;
        let s = scale as f32;
        unsafe {
            (inner.dylib.view_builder_set_screen_size)(builder, &w, &h, &s);
            (inner.dylib.view_builder_set_frame)(builder, &x, &y, &w, &h);
            (inner.dylib.view_builder_set_parent)(
                builder,
                Retained::as_ptr(&content_view) as *mut c_void,
            );
            (inner.dylib.view_builder_set_enable_js_runtime)(builder, false);
        }

        let view = {
            // Attach the generic resource fetcher (http(s)://, file://, data:) for the lifetime
            // of `lynx_view_create`; the guard releases the host's initial refcount right after.
            let _attached_fetcher = inner
                .dylib
                .resource_fetcher
                .and_then(|rf| rf.attach_to_builder(builder.cast()));
            unsafe { (inner.dylib.view_create)(builder, std::ptr::null_mut()) }
        };
        unsafe { (inner.dylib.view_builder_release)(builder) };
        if view.is_null() {
            return Err(Error::new(Status::HostError, "lynx_view_create failed"));
        }
        inner.lynx_view = view;

        let host_token = unsafe { (inner.dylib.view_register_native_renderer_host)(view) };
        let Some(host_id) = HostId::new(host_token) else {
            return Err(Error::new(
                Status::HostError,
                "lynx_view_register_native_renderer_host failed",
            ));
        };
        inner.host_token = host_token;

        let api = unsafe { RendererApi::from_get_api(inner.dylib.renderer_get_api) }?;
        let mut host = Host::from_api(api, host_id);
        host.mount_erased(page)?;
        inner.host = Some(host);

        let sheet_parent = if config.presentation == WindowPresentation::Sheet {
            // Floating panels may be key but must not own an attached sheet.
            app.keyWindow()
                .filter(|w| w.canBecomeMainWindow())
                .or_else(|| app.mainWindow())
                .or_else(|| {
                    MAC_WINDOWS.with(|map| {
                        map.borrow().values().find_map(|ctrl| {
                            let window = ctrl.ivars().inner.try_borrow().ok()?.window.clone()?;
                            window.canBecomeMainWindow().then_some(window)
                        })
                    })
                })
        } else {
            None
        };

        let mut defer_reveal = false;
        if sheet_parent.is_none()
            && let (Some(client_create), Some(get_ud), Some(bind_frame_timing), Some(add_client)) = (
                inner.dylib.view_client_create,
                inner.dylib.view_client_get_user_data,
                inner.dylib.view_client_bind_on_frame_timing,
                inner.dylib.view_add_client,
            )
        {
            let _ = CLIENT_GET_USER_DATA.set(get_ud);
            let gate = Arc::new(FirstFrameGate {
                revealed: AtomicBool::new(false),
                closed: AtomicBool::new(false),
                window_id: inner.window_id,
            });
            let gate_ptr = Arc::as_ptr(&gate) as *mut c_void;
            let client = unsafe { client_create(gate_ptr) };
            if !client.is_null() {
                unsafe {
                    bind_frame_timing(client, on_first_frame_timing);
                    add_client(view, client);
                }
                inner.lynx_client = client;
                inner.first_frame_gate = Some(gate);
                defer_reveal = true;
            }
        }

        if let Some(parent) = sheet_parent {
            let window_id = inner.window_id;
            inner.sheet_parent = Some(parent.clone());
            inner.window = Some(window.clone());
            drop(inner);

            // Attach as a native macOS sheet sliding down from the parent window's titlebar.
            // Defer LynxView/host teardown until dismissal completes so AppKit does not dispatch
            // `mouseExited:` into a torn-down ClayViewProvider during the slide-up animation.
            let completion = RcBlock::new(move |_response: NSModalResponse| {
                let controller = MAC_WINDOWS.with(|map| map.borrow().get(&window_id).cloned());
                if let Some(controller) = controller {
                    controller.handle_close();
                }
            });
            parent.beginSheet_completionHandler(&window, Some(&completion));
        } else {
            if defer_reveal {
                // Keep the window transparent until the first rasterized frame is committed to
                // its layer, so the window's first visible frame is actual page content instead
                // of an empty flash. Do not use a fixed timeout here: first-frame rendering can
                // legitimately exceed any small deadline on cold starts or debug builds.
                window.setAlphaValue(0.0);
            }
            if config.presentation == WindowPresentation::Dialog {
                // Float dialog above standard app windows.
                window.setLevel(objc2_app_kit::NSFloatingWindowLevel);
            }
            inner.window = Some(window.clone());
            drop(inner);

            show_window(&window, config.focusable);
            if config.focusable {
                #[allow(deprecated)]
                app.activateIgnoringOtherApps(true);
            }
        }
        Ok(())
    }

    fn replace_page(&self, page: BoxedMountable) -> Result<(), Error> {
        let mut inner = self.ivars().inner.borrow_mut();
        let Some(host) = inner.host.as_mut() else {
            return Err(Error::new(
                Status::InvalidRenderer,
                "window host is already closed",
            ));
        };
        host.mount_erased(page)
    }

    fn close_window(&self) {
        let (window, sheet_parent) = {
            let Ok(mut inner) = self.ivars().inner.try_borrow_mut() else {
                return;
            };
            if inner.closing {
                return;
            }
            inner.closing = true;
            (inner.window.clone(), inner.sheet_parent.clone())
        };
        if let Some(window) = window {
            if let Some(parent) = sheet_parent {
                parent.endSheet(&window);
            } else {
                window.close();
            }
        }
    }

    fn reveal_window(&self) {
        let Ok(inner) = self.ivars().inner.try_borrow() else {
            return;
        };
        if let Some(window) = inner.window.as_ref() {
            window.setAlphaValue(1.0);
        }
    }

    fn handle_resize(&self) {
        let Ok(mut inner) = self.ivars().inner.try_borrow_mut() else {
            return;
        };
        if inner.lynx_view.is_null() {
            return;
        }
        let Some(window) = inner.window.as_ref() else {
            return;
        };
        let Some(content_view) = window.contentView() else {
            return;
        };
        if let WindowPresentation::Overlay(overlay) = inner.presentation
            && let Some(screen) = window.screen()
        {
            place_window(window, overlay.anchor, &screen);
        }
        let size = content_view.bounds().size;
        let backing = window.backingScaleFactor();
        if backing > 0.0 {
            inner.scale = backing;
        }
        let x: f32 = 0.0;
        let y: f32 = 0.0;
        let w = size.width as f32;
        let h = size.height as f32;
        let s = inner.scale as f32;
        let view = inner.lynx_view;
        let update_metrics = inner.dylib.view_update_screen_metrics_v2;
        let set_frame = inner.dylib.view_set_frame;
        drop(inner);

        unsafe {
            update_metrics(view, w, h, s);
            set_frame(view, &x, &y, &w, &h);
        }
    }

    fn handle_close(&self) {
        let Ok(mut inner) = self.ivars().inner.try_borrow_mut() else {
            return;
        };
        let window_id = inner.window_id;
        let host = inner.host.take();
        let view = inner.lynx_view;
        inner.lynx_view = std::ptr::null_mut();
        let client = inner.lynx_client;
        inner.lynx_client = std::ptr::null_mut();
        let first_frame_gate = inner.first_frame_gate.take();
        if let Some(ref gate) = first_frame_gate {
            gate.closed.store(true, Ordering::Release);
            gate.revealed.store(true, Ordering::Release);
        }
        let token = inner.host_token;
        inner.host_token = 0;
        let unregister = inner.dylib.view_unregister_native_renderer_host;
        let remove_client = inner.dylib.view_remove_client;
        let release_client = inner.dylib.view_client_release;
        let release = inner.dylib.view_release;
        let window = inner.window.take();
        let sheet_parent = inner.sheet_parent.take();
        let on_close = inner.on_close.take();
        drop(inner);

        if let Some(ref win) = window {
            win.setDelegate(None);
        }
        drop(sheet_parent);
        // Unmount the Rust/Dioxus host BEFORE detaching `contentView` so `NativeRenderer::ClearRootState`
        // still sees a live Clay `ShadowNodeOwner` during layout flush.
        drop(host);
        if !view.is_null()
            && !client.is_null()
            && let Some(remove) = remove_client
        {
            unsafe { remove(view, client) };
        }
        if !client.is_null()
            && let Some(rel) = release_client
        {
            unsafe { rel(client) };
        }
        drop(first_frame_gate);
        if !view.is_null() && token != 0 {
            unsafe {
                let _ = unregister(view, token);
            }
        }
        // Detach ClayViewProvider before releasing LynxView so AppKit unregisters its
        // NSTrackingAreas and cannot deliver late `mouseExited:` events into freed views.
        if let Some(ref win) = window {
            win.setContentView(None);
        }
        if !view.is_null() {
            unsafe { release(view) };
        }
        drop(window);

        MAC_WINDOWS.with(|map| {
            map.borrow_mut().remove(&window_id);
        });
        if let Some(on_close) = on_close {
            on_close();
        }
    }
}

struct MacPlatformApp {
    dylib: LynxDylib,
}

fn dispatch_on_main(work: Box<dyn FnOnce(MainThreadMarker) + Send + 'static>) {
    if let Some(mtm) = MainThreadMarker::new() {
        work(mtm);
        return;
    }
    extern "C" fn trampoline(ctx: *mut c_void) {
        let work = unsafe { Box::from_raw(ctx.cast::<Box<dyn FnOnce(MainThreadMarker) + Send>>()) };
        if let Some(mtm) = MainThreadMarker::new() {
            work(mtm);
        }
    }
    let raw = Box::into_raw(Box::new(work)).cast::<c_void>();
    unsafe { dispatch_async_f(&_dispatch_main_q, raw, trampoline) };
}

impl PlatformApp for MacPlatformApp {
    fn capabilities(&self) -> HostCapabilities {
        let mut caps = HostCapabilities::WINDOW
            .union(HostCapabilities::DIALOG)
            .union(HostCapabilities::SHEET)
            .union(HostCapabilities::HEADLESS)
            .union(HostCapabilities::OVERLAY)
            .union(HostCapabilities::NON_ACTIVATING)
            .union(HostCapabilities::MULTI_WINDOW);
        if self.dylib.view_take_snapshot.is_some() {
            caps = caps.union(HostCapabilities::SNAPSHOT);
        }
        caps
    }

    fn open(&self, id: u64, config: WindowConfig, page: BoxedMountable) -> Result<(), Error> {
        let dylib = self.dylib;
        if let Some(mtm) = MainThreadMarker::new() {
            let controller = LynxWindowController::open(mtm, id, config, dylib, page)?;
            MAC_WINDOWS.with(|map| {
                map.borrow_mut().insert(id, controller);
            });
            return Ok(());
        }
        dispatch_on_main(Box::new(move |mtm| {
            match LynxWindowController::open(mtm, id, config, dylib, page) {
                Ok(controller) => {
                    MAC_WINDOWS.with(|map| {
                        map.borrow_mut().insert(id, controller);
                    });
                }
                Err(err) => eprintln!("[lynx-host] failed to open macOS window {id}: {err}"),
            }
        }));
        Ok(())
    }

    fn replace(&self, id: u64, page: BoxedMountable) -> Result<(), Error> {
        if MainThreadMarker::new().is_some() {
            let controller = MAC_WINDOWS.with(|map| map.borrow().get(&id).cloned());
            let Some(controller) = controller else {
                return Err(Error::new(
                    Status::InvalidHandle,
                    format!("window {id} does not exist"),
                ));
            };
            return controller.replace_page(page);
        }
        dispatch_on_main(Box::new(move |_mtm| {
            let controller = MAC_WINDOWS.with(|map| map.borrow().get(&id).cloned());
            if let Some(controller) = controller
                && let Err(err) = controller.replace_page(page)
            {
                eprintln!("[lynx-host] failed to replace page in window {id}: {err}");
            }
        }));
        Ok(())
    }

    fn close(&self, id: u64) {
        dispatch_on_main(Box::new(move |_mtm| {
            let controller = MAC_WINDOWS.with(|map| map.borrow().get(&id).cloned());
            if let Some(controller) = controller {
                controller.close_window();
            }
        }));
    }

    fn set_visible(&self, id: u64, visible: bool) -> Result<(), Error> {
        dispatch_on_main(Box::new(move |mtm| {
            let controller = MAC_WINDOWS.with(|map| map.borrow().get(&id).cloned());
            let Some(controller) = controller else { return };
            let inner = controller.ivars().inner.borrow();
            let Some(window) = inner.window.clone() else {
                return;
            };
            let presentation = inner.presentation;
            let focusable = inner.focusable;
            drop(inner);
            if visible {
                if let WindowPresentation::Overlay(overlay) = presentation
                    && let Some(screen) = NSScreen::mainScreen(mtm)
                {
                    place_window(&window, overlay.anchor, &screen);
                }
                show_window(&window, focusable);
            } else {
                window.orderOut(None);
            }
        }));
        Ok(())
    }

    fn take_snapshot_png(
        &self,
        id: u64,
        max_width: usize,
        max_height: usize,
        callback: SnapshotCallback,
    ) {
        let Some(take_snapshot) = self.dylib.view_take_snapshot else {
            callback(Err(Error::new(
                Status::Unsupported,
                "lynx_view_take_snapshot is not exported by libLynx.dylib",
            )));
            return;
        };
        dispatch_on_main(Box::new(move |_mtm| {
            let controller = MAC_WINDOWS.with(|map| map.borrow().get(&id).cloned());
            let Some(controller) = controller else {
                callback(Err(Error::new(
                    Status::InvalidHandle,
                    format!("window {id} does not exist"),
                )));
                return;
            };
            let view = {
                let Ok(inner) = controller.ivars().inner.try_borrow() else {
                    callback(Err(Error::new(Status::HostError, "window is busy")));
                    return;
                };
                inner.lynx_view
            };
            if view.is_null() {
                callback(Err(Error::new(
                    Status::InvalidRenderer,
                    "window LynxView is already closed",
                )));
                return;
            }

            unsafe extern "C" fn on_snapshot(ctx: *mut c_void, data: *const c_char, size: usize) {
                if ctx.is_null() {
                    return;
                }
                let cb = unsafe { Box::from_raw(ctx.cast::<SnapshotCallback>()) };
                if data.is_null() || size == 0 {
                    cb(Err(Error::new(
                        Status::HostError,
                        "lynx_view_take_snapshot returned empty image",
                    )));
                    return;
                }
                let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size) };
                match std::str::from_utf8(bytes) {
                    Ok(b64) => cb(Ok(b64.to_owned())),
                    Err(err) => cb(Err(Error::new(
                        Status::HostError,
                        format!("invalid UTF-8 in snapshot base64: {err}"),
                    ))),
                }
            }

            let ctx = Box::into_raw(Box::new(callback)).cast::<c_void>();
            let ok = unsafe {
                take_snapshot(
                    view,
                    max_width,
                    max_height,
                    100,
                    LYNX_VIEW_SNAPSHOT_FORMAT_PNG,
                    on_snapshot,
                    ctx,
                )
            };
            if !ok {
                let cb = unsafe { Box::from_raw(ctx.cast::<SnapshotCallback>()) };
                cb(Err(Error::new(
                    Status::HostError,
                    "lynx_view_take_snapshot returned false",
                )));
            }
        }));
    }
}

type StartupFn = Box<dyn FnOnce(&HostApp)>;

struct AppDelegateIvars {
    host_app: HostApp,
    startup: RefCell<Option<StartupFn>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = AppDelegateIvars]
    struct LynxDesktopAppDelegate;

    unsafe impl NSObjectProtocol for LynxDesktopAppDelegate {}

    unsafe impl NSApplicationDelegate for LynxDesktopAppDelegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn application_did_finish_launching(&self, _notification: &NSNotification) {
            let mtm = MainThreadMarker::from(self);
            let app = NSApplication::sharedApplication(mtm);
            Self::install_menu(mtm, &app);
            if let Some(startup) = self.ivars().startup.borrow_mut().take() {
                startup(&self.ivars().host_app);
            }
        }

        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn application_should_terminate_after_last_window_closed(
            &self,
            _sender: &NSApplication,
        ) -> bool {
            true
        }

        #[unsafe(method(applicationShouldTerminate:))]
        fn application_should_terminate(
            &self,
            _sender: &NSApplication,
        ) -> NSApplicationTerminateReply {
            // Tear down all open windows in reverse creation order (sheets/children before
            // parents) BEFORE AppKit enters `-[NSApplication _deallocHardCore:]` and
            // `-[NSWindow _closeForTermination]`, where Clay's `ShadowNodeOwner` is already
            // torn down before `NSWindowWillCloseNotification` fires.
            let mut entries: Vec<(u64, Retained<LynxWindowController>)> = MAC_WINDOWS.with(|map| {
                map.borrow()
                    .iter()
                    .map(|(&id, c)| (id, c.clone()))
                    .collect()
            });
            entries.sort_by_key(|entry| std::cmp::Reverse(entry.0));
            for (_, controller) in entries {
                controller.handle_close();
            }
            NSApplicationTerminateReply::TerminateNow
        }
    }
);

impl LynxDesktopAppDelegate {
    fn new(mtm: MainThreadMarker, host_app: HostApp, startup: StartupFn) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(AppDelegateIvars {
            host_app,
            startup: RefCell::new(Some(startup)),
        });
        unsafe { msg_send![super(this), init] }
    }

    fn install_menu(mtm: MainThreadMarker, app: &NSApplication) {
        let main_menu = NSMenu::new(mtm);
        let app_menu_item = NSMenuItem::new(mtm);
        main_menu.addItem(&app_menu_item);

        let app_menu = NSMenu::new(mtm);
        let quit_title = NSString::from_str("Quit");
        let key_equiv = NSString::from_str("q");
        let quit_item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                mtm.alloc(),
                &quit_title,
                Some(sel!(terminate:)),
                &key_equiv,
            )
        };
        app_menu.addItem(&quit_item);
        app_menu_item.setSubmenu(Some(&app_menu));
        app.setMainMenu(Some(&main_menu));
    }
}

pub(crate) fn run<F>(start: F) -> !
where
    F: FnOnce(&HostApp) + 'static,
{
    run_with_dylib(None, Box::new(start))
}

pub(crate) fn run_window(config: WindowConfig, page: BoxedMountable) -> ! {
    let dylib_override = config.lynx_dylib_path.clone();
    run_with_dylib(
        dylib_override.as_deref(),
        Box::new(move |app| {
            if let Err(err) = app.open_erased(config, page) {
                eprintln!("[lynx-host] failed to open initial window: {err}");
                std::process::exit(1);
            }
        }),
    )
}

fn run_with_dylib(dylib_override: Option<&Path>, startup: StartupFn) -> ! {
    let mtm = MainThreadMarker::new().expect("lynx_host::run must be called on the main thread");
    let dylib = LynxDylib::load(dylib_override).unwrap_or_else(|err| panic!("[lynx-host] {err}"));

    let host_app = HostApp::new(Arc::new(MacPlatformApp { dylib }));
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);

    let delegate = LynxDesktopAppDelegate::new(mtm, host_app, startup);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    app.run();
    std::process::exit(0);
}

struct HeadlessState {
    get_user_data: WindowlessGetUserDataFn,
    frame: std::sync::Mutex<Option<HeadlessFrame>>,
    tasks: std::sync::Mutex<Vec<(std::time::Instant, LynxTask)>>,
    cv: std::sync::Condvar,
}

static HEADLESS_GET_UD: std::sync::OnceLock<WindowlessGetUserDataFn> = std::sync::OnceLock::new();

unsafe extern "C" fn headless_software_present_v2(
    renderer: *mut LynxWindowlessRendererOpaque,
    allocation: *const c_void,
    row_bytes: usize,
    height: usize,
    color_type: c_int,
) -> bool {
    if allocation.is_null() || row_bytes == 0 || height == 0 {
        return false;
    }
    let Some(&get_ud) = HEADLESS_GET_UD.get() else {
        return false;
    };
    let ud = unsafe { get_ud(renderer) };
    if ud.is_null() {
        return false;
    }
    let state = unsafe { &*ud.cast::<HeadlessState>() };
    let width = row_bytes / 4;
    let total = row_bytes * height;
    let src = unsafe { std::slice::from_raw_parts(allocation.cast::<u8>(), total) };
    let mut rgba = src.to_vec();
    // kColorTypeBGRA8888 == 1 -> convert to RGBA
    if color_type == 1 {
        for px in rgba.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
    }
    if let Ok(mut slot) = state.frame.lock() {
        *slot = Some(HeadlessFrame {
            width: width as u32,
            height: height as u32,
            rgba,
        });
    }
    state.cv.notify_all();
    true
}

unsafe extern "C" fn headless_post_task(
    renderer: *mut LynxWindowlessRendererOpaque,
    task: LynxTask,
    interval_nanos: u64,
) {
    let Some(&get_ud) = HEADLESS_GET_UD.get() else {
        return;
    };
    let ud = unsafe { get_ud(renderer) };
    if ud.is_null() {
        return;
    }
    let state = unsafe { &*ud.cast::<HeadlessState>() };
    let due = std::time::Instant::now() + Duration::from_nanos(interval_nanos);
    if let Ok(mut queue) = state.tasks.lock() {
        queue.push((due, task));
    }
    state.cv.notify_all();
}

unsafe extern "C" fn headless_finalizer(
    _renderer: *mut LynxWindowlessRendererOpaque,
    user_data: *mut c_void,
) {
    if !user_data.is_null() {
        let _ = unsafe { Arc::from_raw(user_data.cast::<HeadlessState>()) };
    }
}

pub(crate) fn render_headless(
    width: u32,
    height: u32,
    scale: f32,
    page: BoxedMountable,
) -> Result<HeadlessFrame, Error> {
    let dylib = LynxDylib::load(None).map_err(|msg| Error::new(Status::HostError, msg))?;
    let (
        Some(set_windowless),
        Some(wl_create),
        Some(wl_get_ud),
        Some(wl_bind_sw),
        Some(wl_bind_post),
        Some(wl_run_task),
        Some(wl_release),
    ) = (
        dylib.view_builder_set_windowless_renderer,
        dylib.windowless_create,
        dylib.windowless_get_user_data,
        dylib.windowless_bind_software_present_v2,
        dylib.windowless_bind_post_task,
        dylib.windowless_run_task,
        dylib.windowless_release,
    )
    else {
        return Err(Error::new(
            Status::Unsupported,
            "libLynx.dylib does not export lynx_windowless_renderer APIs",
        ));
    };

    let _ = HEADLESS_GET_UD.set(wl_get_ud);
    let state = Arc::new(HeadlessState {
        get_user_data: wl_get_ud,
        frame: std::sync::Mutex::new(None),
        tasks: std::sync::Mutex::new(Vec::new()),
        cv: std::sync::Condvar::new(),
    });
    let _ = state.get_user_data;

    let wl_ud = Arc::into_raw(Arc::clone(&state)) as *mut c_void;
    // kRendererTypeSoftware == 0
    let wl = unsafe { wl_create(0, wl_ud, Some(headless_finalizer)) };
    if wl.is_null() {
        let _ = unsafe { Arc::from_raw(wl_ud.cast::<HeadlessState>()) };
        return Err(Error::new(
            Status::HostError,
            "lynx_windowless_renderer_create_with_finalizer returned null",
        ));
    }

    unsafe {
        wl_bind_sw(wl, headless_software_present_v2);
        wl_bind_post(wl, headless_post_task);
    }

    let builder = unsafe { (dylib.view_builder_create)() };
    if builder.is_null() {
        unsafe { wl_release(wl) };
        return Err(Error::new(
            Status::HostError,
            "lynx_view_builder_create returned null",
        ));
    }

    let x: f32 = 0.0;
    let y: f32 = 0.0;
    let w = width as f32;
    let h = height as f32;
    unsafe {
        (dylib.view_builder_set_screen_size)(builder, &w, &h, &scale);
        (dylib.view_builder_set_frame)(builder, &x, &y, &w, &h);
        (dylib.view_builder_set_enable_js_runtime)(builder, false);
        if let Some(set_icu) = dylib.view_builder_set_icu_data_path
            && let Some(icu_path) = resolve_icu_data_path(None)
            && let Some(s) = icu_path.to_str()
            && let Ok(c_icu) = CString::new(s)
        {
            set_icu(builder, c_icu.as_ptr());
        }
        set_windowless(builder, wl);
    }

    let view = unsafe { (dylib.view_create)(builder, std::ptr::null_mut()) };
    unsafe { (dylib.view_builder_release)(builder) };
    if view.is_null() {
        unsafe { wl_release(wl) };
        return Err(Error::new(
            Status::HostError,
            "lynx_view_create returned null in headless mode",
        ));
    }

    let token = unsafe { (dylib.view_register_native_renderer_host)(view) };
    if token == 0 {
        unsafe {
            (dylib.view_release)(view);
            wl_release(wl);
        }
        return Err(Error::new(
            Status::HostError,
            "lynx_view_register_native_renderer_host returned 0",
        ));
    }

    let api = unsafe { RendererApi::from_get_api(dylib.renderer_get_api) }?;
    let host_id =
        HostId::new(token).ok_or_else(|| Error::new(Status::HostError, "invalid host"))?;
    let mut host = Host::from_api(api, host_id);
    host.mount_erased(page)?;

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let mut first_frame_at: Option<std::time::Instant> = None;

    loop {
        let now = std::time::Instant::now();
        if now >= deadline {
            break;
        }
        if let Some(t0) = first_frame_at
            && now.duration_since(t0) >= Duration::from_millis(250)
        {
            break;
        }

        let due_tasks: Vec<LynxTask> = {
            let mut queue = state.tasks.lock().unwrap();
            let mut ready = Vec::new();
            let mut i = 0;
            while i < queue.len() {
                if queue[i].0 <= now {
                    ready.push(queue.swap_remove(i).1);
                } else {
                    i += 1;
                }
            }
            ready
        };

        for task in due_tasks {
            unsafe { wl_run_task(wl, task) };
        }

        if first_frame_at.is_none() && state.frame.lock().unwrap().is_some() {
            first_frame_at = Some(std::time::Instant::now());
        }

        let guard = state.tasks.lock().unwrap();
        let _ = state.cv.wait_timeout(guard, Duration::from_millis(16));
    }

    drop(host);
    unsafe {
        let _ = (dylib.view_unregister_native_renderer_host)(view, token);
        (dylib.view_release)(view);
        wl_release(wl);
    }

    let result = state.frame.lock().unwrap().take();
    result.ok_or_else(|| {
        Error::new(
            Status::HostError,
            "headless software renderer timed out before presenting a frame",
        )
    })
}
