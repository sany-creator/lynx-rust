//! Windows desktop host backend built on `winit` + `softbuffer`, driving LynxEngine's
//! windowless software renderer through the `lynx.dll` C API.
//!
//! The event loop, task scheduling, input routing, IME, clipboard, cursor and rendering
//! pipeline mirror the Linux backend, while the dynamic library loader, monotonic clock and
//! window creation use Win32-specific implementations.

mod layered;
mod presentation;

use presentation::Plan;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, VecDeque};
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use lynx_renderer::sys::LynxRendererGetApiFn;
use lynx_renderer::{Error, HostId, RendererApi, Status};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalSize};
use winit::event::{
    ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, Touch, TouchPhase, WindowEvent,
};
use winit::event_loop::{
    ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy, OwnedDisplayHandle,
};
use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
use winit::platform::windows::WindowAttributesExtWindows;
use winit::window::{CursorIcon, Window, WindowAttributes, WindowId, WindowLevel};

use crate::{
    BoxedMountable, HeadlessFrame, Host, HostApp, HostCapabilities, PlatformApp, WindowConfig,
    WindowPresentation,
};

#[repr(C)]
struct LynxViewBuilderOpaque {
    _private: [u8; 0],
}

#[repr(C)]
struct LynxViewOpaque {
    _private: [u8; 0],
}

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

// SAFETY: `LynxTask` is an opaque handle passed across threads by LynxEngine's task runner CAPI
// and executed exclusively on the host main thread via `lynx_windowless_run_*task`.
unsafe impl Send for LynxTask {}

#[repr(C)]
struct LynxWindowlessUiTaskRunnerConfig {
    struct_size: usize,
    user_data: *mut c_void,
    runs_on_current_thread_callback: unsafe extern "C" fn(*mut c_void) -> bool,
    post_task_callback: unsafe extern "C" fn(LynxTask, u64, *mut c_void),
}

#[repr(C)]
struct LynxPointerEvent {
    struct_size: usize,
    phase: c_int,
    timestamp: usize,
    x: f64,
    y: f64,
    device: i32,
    signal_kind: c_int,
    scroll_delta_x: f64,
    scroll_delta_y: f64,
    device_kind: c_int,
    buttons: i64,
    pan_x: f64,
    pan_y: f64,
    scale: f64,
    rotation: f64,
    is_precise_scroll: usize,
}

#[repr(C)]
struct LynxKeyEvent {
    struct_size: usize,
    timestamp: f64,
    event_type: c_int,
    physical: u64,
    logical: u64,
    character: *const c_char,
    synthesized: bool,
}

const K_RENDERER_TYPE_SOFTWARE: c_int = 0;

const K_COLOR_TYPE_RGBA_8888: c_int = 0;
const K_COLOR_TYPE_BGRA_8888: c_int = 1;

const K_POINTER_PHASE_CANCEL: c_int = 0;
const K_POINTER_PHASE_UP: c_int = 1;
const K_POINTER_PHASE_DOWN: c_int = 2;
const K_POINTER_PHASE_MOVE: c_int = 3;
const K_POINTER_PHASE_ADD: c_int = 4;
const K_POINTER_PHASE_REMOVE: c_int = 5;
const K_POINTER_PHASE_HOVER: c_int = 6;

const K_POINTER_SIGNAL_KIND_NONE: c_int = 0;
const K_POINTER_SIGNAL_KIND_SCROLL: c_int = 1;

const K_POINTER_DEVICE_KIND_MOUSE: c_int = 1;
const K_POINTER_DEVICE_KIND_TOUCH: c_int = 2;
// Complete the upstream `kPointerDeviceKind*` enum for parity with LynxEngine. Only `TOUCH` is
// produced by the Windows host today (stylus/trackpad have no winit source).
#[allow(dead_code)]
const K_POINTER_DEVICE_KIND_STYLUS: c_int = 3;
#[allow(dead_code)]
const K_POINTER_DEVICE_KIND_TRACKPAD: c_int = 4;

const K_MOUSE_BUTTON_PRIMARY: i64 = 1 << 0;
const K_MOUSE_BUTTON_SECONDARY: i64 = 1 << 1;
const K_MOUSE_BUTTON_MIDDLE: i64 = 1 << 2;
const K_MOUSE_BUTTON_BACK: i64 = 1 << 3;
const K_MOUSE_BUTTON_FORWARD: i64 = 1 << 4;

const K_KEY_EVENT_TYPE_UP: c_int = 1;
const K_KEY_EVENT_TYPE_DOWN: c_int = 2;
const K_KEY_EVENT_TYPE_REPEAT: c_int = 3;

const K_PHYSICAL_KEY_A: u64 = 0x0007_0004;
const K_LOGICAL_UNIDENTIFIED: u64 = 0x0010_0000_0001;

const LYNX_LOG_VERBOSE: c_int = 0;
const LYNX_LOG_DEBUG: c_int = 1;
const LYNX_LOG_INFO: c_int = 2;
const LYNX_LOG_WARNING: c_int = 3;
const LYNX_LOG_ERROR: c_int = 4;
const LYNX_LOG_FATAL: c_int = 5;

const SCROLL_LINE_PIXELS: f64 = 40.0;
const MAX_TASKS_PER_TICK: usize = 1024;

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
type ViewBuilderSetWindowlessRendererFn =
    unsafe extern "C" fn(*mut LynxViewBuilderOpaque, *mut LynxWindowlessRendererOpaque);
type ViewBuilderSetEnableJsRuntimeFn = unsafe extern "C" fn(*mut LynxViewBuilderOpaque, bool);
type ViewBuilderSetIcuDataPathFn = unsafe extern "C" fn(*mut LynxViewBuilderOpaque, *const c_char);
type ViewBuilderSetDefaultBackgroundColorFn = unsafe extern "C" fn(*mut LynxViewBuilderOpaque, u32);
type ViewCreateFn =
    unsafe extern "C" fn(*mut LynxViewBuilderOpaque, *mut c_void) -> *mut LynxViewOpaque;
type ViewReleaseFn = unsafe extern "C" fn(*mut LynxViewOpaque);
type ViewSetFrameFn =
    unsafe extern "C" fn(*mut LynxViewOpaque, *const f32, *const f32, *const f32, *const f32);
type ViewUpdateScreenMetricsV2Fn = unsafe extern "C" fn(*mut LynxViewOpaque, f32, f32, f32);
type ViewRegisterHostFn = unsafe extern "C" fn(*mut LynxViewOpaque) -> u64;
type ViewUnregisterHostFn = unsafe extern "C" fn(*mut LynxViewOpaque, u64) -> c_int;

type WindowlessSetGlobalUiTaskRunnerFn =
    unsafe extern "C" fn(*const LynxWindowlessUiTaskRunnerConfig) -> bool;
type WindowlessRunUiTaskFn = unsafe extern "C" fn(LynxTask) -> bool;
type WindowlessFinalizerFn = unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, *mut c_void);
type WindowlessRendererCreateFn = unsafe extern "C" fn(
    c_int,
    *mut c_void,
    Option<WindowlessFinalizerFn>,
) -> *mut LynxWindowlessRendererOpaque;
type WindowlessRendererReleaseFn = unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque);
type WindowlessRendererGetUserDataFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque) -> *mut c_void;
type OnSoftwarePresentFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, *const c_void, usize, usize) -> bool;
type OnSoftwarePresentV2Fn = unsafe extern "C" fn(
    *mut LynxWindowlessRendererOpaque,
    *const c_void,
    usize,
    usize,
    c_int,
) -> bool;
type OnPostTaskFn = unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, LynxTask, u64);
type OnActivateSystemCursorFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, c_int, *const c_char);
type WindowlessBindSoftwarePresentFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, OnSoftwarePresentFn);
type WindowlessBindSoftwarePresentV2Fn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, OnSoftwarePresentV2Fn);
type WindowlessBindPostTaskFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, OnPostTaskFn);
type WindowlessBindActivateCursorFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, OnActivateSystemCursorFn);
type WindowlessRunTaskFn = unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, LynxTask);
type WindowlessSendPointerEventFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, *mut LynxPointerEvent);
type WindowlessSendKeyEventFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, *mut LynxKeyEvent);
type OnGetClipboardDataFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque) -> *const c_char;
type OnSetClipboardDataFn = unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, *const c_char);
type WindowlessBindGetClipboardDataFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, OnGetClipboardDataFn);
type WindowlessBindSetClipboardDataFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, OnSetClipboardDataFn);
type OnShowTextInputFn = unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, bool);
type OnUpdateCaretPositionFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, f32, f32, f32, f32);
type OnSetMarkedTextRectFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, f32, f32, f32, f32);
type OnSetCursorPositionFn = unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, c_int);
type OnSetEditableTransformFn = unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, *const f32);
type WindowlessBindShowTextInputFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, OnShowTextInputFn);
type WindowlessBindUpdateCaretPositionFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, OnUpdateCaretPositionFn);
type WindowlessBindSetMarkedTextRectFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, OnSetMarkedTextRectFn);
type WindowlessBindSetCursorPositionFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, OnSetCursorPositionFn);
type WindowlessBindSetEditableTransformFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, OnSetEditableTransformFn);

type LogCallbackFn = unsafe extern "C" fn(c_int, *const c_char, *const c_char);
type LogInitFn = unsafe extern "C" fn(LogCallbackFn);
type LogSetMinimumLevelFn = unsafe extern "C" fn(c_int);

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
        pub fn lynx_view_builder_set_windowless_renderer(
            builder: *mut LynxViewBuilderOpaque,
            renderer: *mut LynxWindowlessRendererOpaque,
        );
        pub fn lynx_view_builder_set_enable_js_runtime(
            builder: *mut LynxViewBuilderOpaque,
            enable: bool,
        );
        pub fn lynx_view_builder_set_icu_data_path(
            builder: *mut LynxViewBuilderOpaque,
            icu_data_path: *const c_char,
        );
        pub fn lynx_view_builder_set_default_background_color(
            builder: *mut LynxViewBuilderOpaque,
            color: u32,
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
        ) -> c_int;
        pub fn lynx_windowless_set_global_ui_task_runner(
            config: *const LynxWindowlessUiTaskRunnerConfig,
        ) -> bool;
        pub fn lynx_windowless_run_ui_task(task: LynxTask) -> bool;
        pub fn lynx_windowless_renderer_create_with_finalizer(
            renderer_type: c_int,
            user_data: *mut c_void,
            finalizer: Option<WindowlessFinalizerFn>,
        ) -> *mut LynxWindowlessRendererOpaque;
        pub fn lynx_windowless_renderer_release(renderer: *mut LynxWindowlessRendererOpaque);
        pub fn lynx_windowless_renderer_get_user_data(
            renderer: *mut LynxWindowlessRendererOpaque,
        ) -> *mut c_void;
        pub fn lynx_windowless_renderer_bind_on_software_present(
            renderer: *mut LynxWindowlessRendererOpaque,
            callback: OnSoftwarePresentFn,
        );
        pub fn lynx_windowless_renderer_bind_on_software_present_v2(
            renderer: *mut LynxWindowlessRendererOpaque,
            callback: OnSoftwarePresentV2Fn,
        );
        pub fn lynx_windowless_renderer_bind_on_post_task(
            renderer: *mut LynxWindowlessRendererOpaque,
            callback: OnPostTaskFn,
        );
        pub fn lynx_windowless_renderer_bind_activate_system_cursor(
            renderer: *mut LynxWindowlessRendererOpaque,
            callback: OnActivateSystemCursorFn,
        );
        pub fn lynx_windowless_renderer_bind_get_clipboard_data(
            renderer: *mut LynxWindowlessRendererOpaque,
            callback: OnGetClipboardDataFn,
        );
        pub fn lynx_windowless_renderer_bind_set_clipboard_data(
            renderer: *mut LynxWindowlessRendererOpaque,
            callback: OnSetClipboardDataFn,
        );
        pub fn lynx_windowless_renderer_bind_show_text_input(
            renderer: *mut LynxWindowlessRendererOpaque,
            callback: OnShowTextInputFn,
        );
        pub fn lynx_windowless_renderer_bind_update_caret_position(
            renderer: *mut LynxWindowlessRendererOpaque,
            callback: OnUpdateCaretPositionFn,
        );
        pub fn lynx_windowless_renderer_bind_set_marked_text_rect(
            renderer: *mut LynxWindowlessRendererOpaque,
            callback: OnSetMarkedTextRectFn,
        );
        pub fn lynx_windowless_renderer_bind_set_cursor_position(
            renderer: *mut LynxWindowlessRendererOpaque,
            callback: OnSetCursorPositionFn,
        );
        pub fn lynx_windowless_renderer_bind_set_editable_transform(
            renderer: *mut LynxWindowlessRendererOpaque,
            callback: OnSetEditableTransformFn,
        );
        pub fn lynx_windowless_renderer_run_task(
            renderer: *mut LynxWindowlessRendererOpaque,
            task: LynxTask,
        );
        pub fn lynx_windowless_renderer_send_pointer_event(
            renderer: *mut LynxWindowlessRendererOpaque,
            event: *mut LynxPointerEvent,
        );
        pub fn lynx_windowless_renderer_send_key_event(
            renderer: *mut LynxWindowlessRendererOpaque,
            event: *mut LynxKeyEvent,
        );
    }
}

static MIN_LOG_LEVEL: AtomicI32 = AtomicI32::new(LYNX_LOG_WARNING);
static RENDERER_GET_USER_DATA: OnceLock<WindowlessRendererGetUserDataFn> = OnceLock::new();
static TASK_SEQ: AtomicU64 = AtomicU64::new(1);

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

#[link(name = "kernel32")]
unsafe extern "system" {
    fn QueryPerformanceCounter(lp_performance_count: *mut i64) -> i32;
    fn QueryPerformanceFrequency(lp_frequency: *mut i64) -> i32;
    fn LoadLibraryW(lp_lib_file_name: *const u16) -> *mut c_void;
    fn LoadLibraryExW(
        lp_lib_file_name: *const u16,
        h_file: *mut c_void,
        dw_flags: u32,
    ) -> *mut c_void;
    fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const c_char) -> *mut c_void;
    fn GetLastError() -> u32;
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: *mut c_void,
        dw_attribute: u32,
        pv_attribute: *const c_void,
        cb_attribute: u32,
    ) -> i32;
}

const DWMWA_CLOAK: u32 = 13;

fn window_hwnd(window: &Window) -> *mut c_void {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match window.window_handle().map(|handle| handle.as_raw()) {
        Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get() as *mut c_void,
        _ => std::ptr::null_mut(),
    }
}

fn set_dwm_cloak(hwnd: *mut c_void, cloak: bool) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let value: u32 = u32::from(cloak);
    // SAFETY: `hwnd` is a live top-level window handle owned by the current thread and `value`
    // points to a 4-byte DWORD matching the documented `DWMWA_CLOAK` payload.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_CLOAK,
            (&value as *const u32).cast::<c_void>(),
            4,
        ) == 0
    }
}

fn wide_path(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn monotonic_now_nanos() -> u64 {
    // Mirrors Chromium's `base::TimeTicks::Now()` on Windows (QPC since boot), so absolute
    // `target_time_nanos` values posted by LynxEngine compare directly against this clock.
    static FREQUENCY: OnceLock<i64> = OnceLock::new();
    let freq = *FREQUENCY.get_or_init(|| {
        let mut f = 0i64;
        if unsafe { QueryPerformanceFrequency(&mut f) } == 0 || f <= 0 {
            1
        } else {
            f
        }
    });
    let mut counter = 0i64;
    if unsafe { QueryPerformanceCounter(&mut counter) } == 0 || counter < 0 {
        return 0;
    }
    ((counter as u128 * 1_000_000_000u128) / freq as u128) as u64
}

fn monotonic_now_micros() -> usize {
    (monotonic_now_nanos() / 1_000) as usize
}

#[derive(Clone, Copy)]
struct LynxDylib {
    _handle: *mut c_void,
    renderer_get_api: LynxRendererGetApiFn,
    view_builder_create: ViewBuilderCreateFn,
    view_builder_release: ViewBuilderReleaseFn,
    view_builder_set_screen_size: ViewBuilderSetScreenSizeFn,
    view_builder_set_frame: ViewBuilderSetFrameFn,
    view_builder_set_windowless_renderer: ViewBuilderSetWindowlessRendererFn,
    view_builder_set_enable_js_runtime: ViewBuilderSetEnableJsRuntimeFn,
    view_builder_set_icu_data_path: Option<ViewBuilderSetIcuDataPathFn>,
    view_builder_set_default_background_color: Option<ViewBuilderSetDefaultBackgroundColorFn>,
    view_create: ViewCreateFn,
    view_release: ViewReleaseFn,
    view_set_frame: ViewSetFrameFn,
    view_update_screen_metrics_v2: ViewUpdateScreenMetricsV2Fn,
    view_register_native_renderer_host: ViewRegisterHostFn,
    view_unregister_native_renderer_host: ViewUnregisterHostFn,
    windowless_set_global_ui_task_runner: Option<WindowlessSetGlobalUiTaskRunnerFn>,
    windowless_run_ui_task: Option<WindowlessRunUiTaskFn>,
    windowless_renderer_create_with_finalizer: WindowlessRendererCreateFn,
    windowless_renderer_release: WindowlessRendererReleaseFn,
    windowless_renderer_get_user_data: WindowlessRendererGetUserDataFn,
    windowless_renderer_bind_on_software_present: WindowlessBindSoftwarePresentFn,
    windowless_renderer_bind_on_software_present_v2: Option<WindowlessBindSoftwarePresentV2Fn>,
    windowless_renderer_bind_on_post_task: WindowlessBindPostTaskFn,
    windowless_renderer_bind_activate_system_cursor: Option<WindowlessBindActivateCursorFn>,
    windowless_renderer_bind_get_clipboard_data: Option<WindowlessBindGetClipboardDataFn>,
    windowless_renderer_bind_set_clipboard_data: Option<WindowlessBindSetClipboardDataFn>,
    windowless_renderer_bind_show_text_input: Option<WindowlessBindShowTextInputFn>,
    windowless_renderer_bind_update_caret_position: Option<WindowlessBindUpdateCaretPositionFn>,
    windowless_renderer_bind_set_marked_text_rect: Option<WindowlessBindSetMarkedTextRectFn>,
    windowless_renderer_bind_set_cursor_position: Option<WindowlessBindSetCursorPositionFn>,
    windowless_renderer_bind_set_editable_transform: Option<WindowlessBindSetEditableTransformFn>,
    windowless_renderer_run_task: WindowlessRunTaskFn,
    windowless_renderer_send_pointer_event: WindowlessSendPointerEventFn,
    windowless_renderer_send_key_event: WindowlessSendKeyEventFn,
    resource_fetcher: Option<crate::resource_fetcher::ResourceFetcherApi>,
}

// SAFETY: `LynxDylib` stores only process-lifetime `LoadLibrary` handles and static function pointers.
unsafe impl Send for LynxDylib {}
unsafe impl Sync for LynxDylib {}

impl LynxDylib {
    unsafe fn load_symbol<T>(handle: *mut c_void, name: &str) -> Result<T, String> {
        let cname = CString::new(name).map_err(|e| e.to_string())?;
        let sym = unsafe { GetProcAddress(handle, cname.as_ptr()) };
        if sym.is_null() {
            return Err(format!("missing symbol `{name}` in lynx.dll"));
        }
        Ok(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&sym) })
    }

    unsafe fn try_load_symbol<T>(handle: *mut c_void, name: &str) -> Option<T> {
        let cname = CString::new(name).ok()?;
        let sym = unsafe { GetProcAddress(handle, cname.as_ptr()) };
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

            let dylib = Self {
                _handle: std::ptr::null_mut(),
                renderer_get_api: static_api::lynx_renderer_get_api,
                view_builder_create: static_api::lynx_view_builder_create,
                view_builder_release: static_api::lynx_view_builder_release,
                view_builder_set_screen_size: static_api::lynx_view_builder_set_screen_size,
                view_builder_set_frame: static_api::lynx_view_builder_set_frame,
                view_builder_set_windowless_renderer:
                    static_api::lynx_view_builder_set_windowless_renderer,
                view_builder_set_enable_js_runtime:
                    static_api::lynx_view_builder_set_enable_js_runtime,
                view_builder_set_icu_data_path: Some(
                    static_api::lynx_view_builder_set_icu_data_path,
                ),
                view_builder_set_default_background_color: Some(
                    static_api::lynx_view_builder_set_default_background_color,
                ),
                view_create: static_api::lynx_view_create,
                view_release: static_api::lynx_view_release,
                view_set_frame: static_api::lynx_view_set_frame,
                view_update_screen_metrics_v2: static_api::lynx_view_update_screen_metrics_v2,
                view_register_native_renderer_host:
                    static_api::lynx_view_register_native_renderer_host,
                view_unregister_native_renderer_host:
                    static_api::lynx_view_unregister_native_renderer_host,
                windowless_set_global_ui_task_runner: Some(
                    static_api::lynx_windowless_set_global_ui_task_runner,
                ),
                windowless_run_ui_task: Some(static_api::lynx_windowless_run_ui_task),
                windowless_renderer_create_with_finalizer:
                    static_api::lynx_windowless_renderer_create_with_finalizer,
                windowless_renderer_release: static_api::lynx_windowless_renderer_release,
                windowless_renderer_get_user_data:
                    static_api::lynx_windowless_renderer_get_user_data,
                windowless_renderer_bind_on_software_present:
                    static_api::lynx_windowless_renderer_bind_on_software_present,
                windowless_renderer_bind_on_software_present_v2: Some(
                    static_api::lynx_windowless_renderer_bind_on_software_present_v2,
                ),
                windowless_renderer_bind_on_post_task:
                    static_api::lynx_windowless_renderer_bind_on_post_task,
                windowless_renderer_bind_activate_system_cursor: Some(
                    static_api::lynx_windowless_renderer_bind_activate_system_cursor,
                ),
                windowless_renderer_bind_get_clipboard_data: Some(
                    static_api::lynx_windowless_renderer_bind_get_clipboard_data,
                ),
                windowless_renderer_bind_set_clipboard_data: Some(
                    static_api::lynx_windowless_renderer_bind_set_clipboard_data,
                ),
                windowless_renderer_bind_show_text_input: Some(
                    static_api::lynx_windowless_renderer_bind_show_text_input,
                ),
                windowless_renderer_bind_update_caret_position: Some(
                    static_api::lynx_windowless_renderer_bind_update_caret_position,
                ),
                windowless_renderer_bind_set_marked_text_rect: Some(
                    static_api::lynx_windowless_renderer_bind_set_marked_text_rect,
                ),
                windowless_renderer_bind_set_cursor_position: Some(
                    static_api::lynx_windowless_renderer_bind_set_cursor_position,
                ),
                windowless_renderer_bind_set_editable_transform: Some(
                    static_api::lynx_windowless_renderer_bind_set_editable_transform,
                ),
                windowless_renderer_run_task: static_api::lynx_windowless_renderer_run_task,
                windowless_renderer_send_pointer_event:
                    static_api::lynx_windowless_renderer_send_pointer_event,
                windowless_renderer_send_key_event:
                    static_api::lynx_windowless_renderer_send_key_event,
                resource_fetcher: Some(crate::resource_fetcher::ResourceFetcherApi::from_static()),
            };
            let _ = RENDERER_GET_USER_DATA.set(dylib.windowless_renderer_get_user_data);
            Ok(dylib)
        }
    }

    #[cfg(not(feature = "static-link"))]
    fn load_dynamic(explicit_path: Option<&Path>) -> Result<Self, String> {
        let candidates = dylib_candidates(explicit_path);
        let mut last_err = String::from("no lynx.dll candidate found");

        // Include the DLL's own directory in the dependency search so runtime DLLs shipped next
        // to `lynx.dll` (e.g. CRT/weak-node-api) resolve without modifying the global PATH.
        const LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR: u32 = 0x0000_0100;
        const LOAD_LIBRARY_SEARCH_DEFAULT_DIRS: u32 = 0x0000_1000;
        const ERROR_INVALID_PARAMETER: u32 = 87;

        let mut loaded_handle = std::ptr::null_mut();
        for path in &candidates {
            let wide = wide_path(path);
            let mut handle = unsafe {
                LoadLibraryExW(
                    wide.as_ptr(),
                    std::ptr::null_mut(),
                    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
                )
            };
            let mut code = if handle.is_null() {
                unsafe { GetLastError() }
            } else {
                0
            };
            if handle.is_null() && code == ERROR_INVALID_PARAMETER {
                // Older Windows versions without the extended loader flags: retry plain load.
                handle = unsafe { LoadLibraryW(wide.as_ptr()) };
                code = if handle.is_null() {
                    unsafe { GetLastError() }
                } else {
                    0
                };
            }
            if !handle.is_null() {
                loaded_handle = handle;
                break;
            }
            last_err = format!(
                "{}: {}",
                path.display(),
                std::io::Error::from_raw_os_error(code as i32)
            );
        }

        if loaded_handle.is_null() {
            return Err(format!(
                "failed to load lynx.dll (tried {:?}): {last_err}",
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

            let dylib = Self {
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
                view_builder_set_windowless_renderer: Self::load_symbol(
                    loaded_handle,
                    "lynx_view_builder_set_windowless_renderer",
                )?,
                view_builder_set_enable_js_runtime: Self::load_symbol(
                    loaded_handle,
                    "lynx_view_builder_set_enable_js_runtime",
                )?,
                view_builder_set_icu_data_path: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_view_builder_set_icu_data_path",
                ),
                view_builder_set_default_background_color: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_view_builder_set_default_background_color",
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
                windowless_set_global_ui_task_runner: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_windowless_set_global_ui_task_runner",
                ),
                windowless_run_ui_task: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_windowless_run_ui_task",
                ),
                windowless_renderer_create_with_finalizer: Self::load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_create_with_finalizer",
                )?,
                windowless_renderer_release: Self::load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_release",
                )?,
                windowless_renderer_get_user_data: Self::load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_get_user_data",
                )?,
                windowless_renderer_bind_on_software_present: Self::load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_bind_on_software_present",
                )?,
                windowless_renderer_bind_on_software_present_v2: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_bind_on_software_present_v2",
                ),
                windowless_renderer_bind_on_post_task: Self::load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_bind_on_post_task",
                )?,
                windowless_renderer_bind_activate_system_cursor: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_bind_activate_system_cursor",
                ),
                windowless_renderer_bind_get_clipboard_data: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_bind_get_clipboard_data",
                ),
                windowless_renderer_bind_set_clipboard_data: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_bind_set_clipboard_data",
                ),
                windowless_renderer_bind_show_text_input: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_bind_show_text_input",
                ),
                windowless_renderer_bind_update_caret_position: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_bind_update_caret_position",
                ),
                windowless_renderer_bind_set_marked_text_rect: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_bind_set_marked_text_rect",
                ),
                windowless_renderer_bind_set_cursor_position: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_bind_set_cursor_position",
                ),
                windowless_renderer_bind_set_editable_transform: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_bind_set_editable_transform",
                ),
                windowless_renderer_run_task: Self::load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_run_task",
                )?,
                windowless_renderer_send_pointer_event: Self::load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_send_pointer_event",
                )?,
                windowless_renderer_send_key_event: Self::load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_send_key_event",
                )?,
                resource_fetcher: crate::resource_fetcher::ResourceFetcherApi::try_load(
                    loaded_handle,
                ),
            };
            let _ = RENDERER_GET_USER_DATA.set(dylib.windowless_renderer_get_user_data);
            Ok(dylib)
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
        let local = exe_dir.join("lynx.dll");
        if local.is_file() {
            out.push(local);
        }
        if let Some(found) = find_upwards(exe_dir, ".deps/lynx-sdk/current/windows/lynx.dll") {
            out.push(found);
        }
        if let Some(found) = find_upwards(exe_dir, "third_party/lynx/out/clay_windows/lynx.dll") {
            out.push(found);
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for rel in [
            ".deps/lynx-sdk/current/windows/lynx.dll",
            "third_party/lynx/out/clay_windows/lynx.dll",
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
    out.push(PathBuf::from("lynx.dll"));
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
        let local = exe_dir.join("icudtl.dat");
        if local.is_file() {
            return Some(local);
        }
        if let Some(found) = find_upwards(exe_dir, ".deps/lynx-sdk/current/windows/icudtl.dat") {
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
            ".deps/lynx-sdk/current/windows/icudtl.dat",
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

enum TaskKind {
    GlobalUi(LynxTask),
    Renderer { host_id: u64, task: LynxTask },
}

struct ScheduledTask {
    deadline: Instant,
    seq: u64,
    kind: TaskKind,
}

impl PartialEq for ScheduledTask {
    fn eq(&self, other: &Self) -> bool {
        self.deadline == other.deadline && self.seq == other.seq
    }
}

impl Eq for ScheduledTask {}

impl PartialOrd for ScheduledTask {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ScheduledTask {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.deadline
            .cmp(&other.deadline)
            .then_with(|| self.seq.cmp(&other.seq))
    }
}

type TaskQueue = Arc<Mutex<BinaryHeap<Reverse<ScheduledTask>>>>;

#[derive(Debug)]
enum WindowsEvent {
    Wake,
    Redraw(u64),
    SetCursor(u64, CursorIcon),
    SetImeAllowed(u64, bool),
    SetImeCursorArea(u64, f32, f32, f32, f32),
}

enum HostCommand {
    Visible(u64, bool),
    Open {
        id: u64,
        config: Box<WindowConfig>,
        plan: Plan,
        page: BoxedMountable,
    },
    Replace {
        id: u64,
        page: BoxedMountable,
    },
    Close {
        id: u64,
    },
}

struct GlobalUiTaskContext {
    main_thread_id: ThreadId,
    tasks: TaskQueue,
    proxy: EventLoopProxy<WindowsEvent>,
}

unsafe extern "C" fn global_ui_runs_on_current_thread(user_data: *mut c_void) -> bool {
    if user_data.is_null() {
        return false;
    }
    let ctx = unsafe { &*(user_data.cast::<GlobalUiTaskContext>()) };
    std::thread::current().id() == ctx.main_thread_id
}

unsafe extern "C" fn global_ui_post_task(
    task: LynxTask,
    target_time_nanos: u64,
    user_data: *mut c_void,
) {
    if user_data.is_null() {
        return;
    }
    let ctx = unsafe { &*(user_data.cast::<GlobalUiTaskContext>()) };
    let now_ns = monotonic_now_nanos();
    let delay_ns = target_time_nanos.saturating_sub(now_ns);
    let deadline = Instant::now() + Duration::from_nanos(delay_ns);
    let seq = TASK_SEQ.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut queue) = ctx.tasks.lock() {
        queue.push(Reverse(ScheduledTask {
            deadline,
            seq,
            kind: TaskKind::GlobalUi(task),
        }));
    }
    let _ = ctx.proxy.send_event(WindowsEvent::Wake);
}

#[derive(Default)]
struct FrameBuffer {
    alpha: bool,
    width: usize,
    height: usize,
    pixels: Vec<u32>,
}

struct WindowShared {
    host_id: u64,
    closed: AtomicBool,
    tasks: TaskQueue,
    proxy: EventLoopProxy<WindowsEvent>,
    frame: Mutex<FrameBuffer>,
    clipboard_buf: Mutex<CString>,
    clipboard: Mutex<Option<arboard::Clipboard>>,
}

fn shared_from_renderer(
    renderer: *mut LynxWindowlessRendererOpaque,
) -> Option<&'static WindowShared> {
    let get_ud = RENDERER_GET_USER_DATA.get()?;
    let ud = unsafe { get_ud(renderer) };
    if ud.is_null() {
        return None;
    }
    Some(unsafe { &*(ud.cast::<WindowShared>()) })
}

unsafe extern "C" fn renderer_finalizer(
    _renderer: *mut LynxWindowlessRendererOpaque,
    user_data: *mut c_void,
) {
    if !user_data.is_null() {
        let _ = unsafe { Arc::from_raw(user_data.cast::<WindowShared>()) };
    }
}

unsafe extern "C" fn on_renderer_post_task(
    renderer: *mut LynxWindowlessRendererOpaque,
    task: LynxTask,
    interval_nanoseconds: u64,
) {
    let Some(shared) = shared_from_renderer(renderer) else {
        return;
    };
    if shared.closed.load(Ordering::Acquire) {
        return;
    }
    let deadline = Instant::now() + Duration::from_nanos(interval_nanoseconds);
    let seq = TASK_SEQ.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut queue) = shared.tasks.lock() {
        queue.push(Reverse(ScheduledTask {
            deadline,
            seq,
            kind: TaskKind::Renderer {
                host_id: shared.host_id,
                task,
            },
        }));
    }
    let _ = shared.proxy.send_event(WindowsEvent::Wake);
}

fn convert_software_frame(
    fb: &mut FrameBuffer,
    src: &[u8],
    row_bytes: usize,
    height: usize,
    color_type: c_int,
) -> bool {
    if row_bytes < 4 || height == 0 {
        return false;
    }
    let width = row_bytes / 4;
    let Some(total_bytes) = row_bytes.checked_mul(height) else {
        return false;
    };
    if src.len() < total_bytes {
        return false;
    }

    fb.width = width;
    fb.height = height;
    fb.pixels.resize(width * height, 0);

    let is_rgba = color_type == K_COLOR_TYPE_RGBA_8888;
    for y in 0..height {
        let src_row = &src[y * row_bytes..y * row_bytes + width * 4];
        let dst_row = &mut fb.pixels[y * width..(y + 1) * width];
        if is_rgba {
            for (dst, px) in dst_row.iter_mut().zip(src_row.chunks_exact(4)) {
                *dst = u32::from_le_bytes([px[2], px[1], px[0], if fb.alpha { px[3] } else { 0 }]);
            }
        } else {
            // BGRA_8888: memory [B, G, R, A] -> softbuffer 0x00RRGGBB.
            for (dst, px) in dst_row.iter_mut().zip(src_row.chunks_exact(4)) {
                *dst = u32::from_le_bytes([px[0], px[1], px[2], if fb.alpha { px[3] } else { 0 }]);
            }
        }
    }
    true
}

fn store_software_frame(
    shared: &WindowShared,
    allocation: *const c_void,
    row_bytes: usize,
    height: usize,
    color_type: c_int,
) -> bool {
    if shared.closed.load(Ordering::Acquire) || allocation.is_null() || row_bytes < 4 || height == 0
    {
        return false;
    }
    let Some(total_bytes) = row_bytes.checked_mul(height) else {
        return false;
    };
    let src = unsafe { std::slice::from_raw_parts(allocation.cast::<u8>(), total_bytes) };
    let Ok(mut fb) = shared.frame.lock() else {
        return false;
    };
    if !convert_software_frame(&mut fb, src, row_bytes, height, color_type) {
        return false;
    }
    drop(fb);
    let _ = shared
        .proxy
        .send_event(WindowsEvent::Redraw(shared.host_id));
    true
}

unsafe extern "C" fn on_software_present(
    renderer: *mut LynxWindowlessRendererOpaque,
    allocation: *const c_void,
    row_bytes: usize,
    height: usize,
) -> bool {
    let Some(shared) = shared_from_renderer(renderer) else {
        return false;
    };
    // The legacy callback does not report its color type; assume BGRA_8888.
    store_software_frame(
        shared,
        allocation,
        row_bytes,
        height,
        K_COLOR_TYPE_BGRA_8888,
    )
}

unsafe extern "C" fn on_software_present_v2(
    renderer: *mut LynxWindowlessRendererOpaque,
    allocation: *const c_void,
    row_bytes: usize,
    height: usize,
    color_type: c_int,
) -> bool {
    let Some(shared) = shared_from_renderer(renderer) else {
        return false;
    };
    store_software_frame(shared, allocation, row_bytes, height, color_type)
}

unsafe extern "C" fn on_activate_system_cursor(
    renderer: *mut LynxWindowlessRendererOpaque,
    cursor_type: c_int,
    _path: *const c_char,
) {
    let Some(shared) = shared_from_renderer(renderer) else {
        return;
    };
    if shared.closed.load(Ordering::Acquire) {
        return;
    }
    let icon = map_cursor_icon(cursor_type);
    let _ = shared
        .proxy
        .send_event(WindowsEvent::SetCursor(shared.host_id, icon));
}

fn clipboard_mut(
    shared: &WindowShared,
) -> Option<std::sync::MutexGuard<'_, Option<arboard::Clipboard>>> {
    let mut guard = shared.clipboard.lock().ok()?;
    if guard.is_none() {
        *guard = arboard::Clipboard::new().ok();
    }
    Some(guard)
}

fn read_clipboard_text(shared: &WindowShared) -> String {
    let mut guard = clipboard_mut(shared);
    let Some(clipboard) = guard.as_mut().and_then(|g| g.as_mut()) else {
        return String::new();
    };
    clipboard.get_text().unwrap_or_default()
}

fn write_clipboard_text(shared: &WindowShared, text: &str) {
    let mut guard = clipboard_mut(shared);
    let Some(clipboard) = guard.as_mut().and_then(|g| g.as_mut()) else {
        return;
    };
    let _ = clipboard.set_text(text);
}

unsafe extern "C" fn on_get_clipboard_data(
    renderer: *mut LynxWindowlessRendererOpaque,
) -> *const c_char {
    let Some(shared) = shared_from_renderer(renderer) else {
        return c"".as_ptr();
    };
    if shared.closed.load(Ordering::Acquire) {
        return c"".as_ptr();
    }
    let text = read_clipboard_text(shared).replace('\0', "");
    let cstr = CString::new(text).unwrap_or_default();
    let Ok(mut buf) = shared.clipboard_buf.lock() else {
        return c"".as_ptr();
    };
    *buf = cstr;
    buf.as_ptr()
}

unsafe extern "C" fn on_set_clipboard_data(
    renderer: *mut LynxWindowlessRendererOpaque,
    data: *const c_char,
) {
    if data.is_null() {
        return;
    }
    let Some(shared) = shared_from_renderer(renderer) else {
        return;
    };
    if shared.closed.load(Ordering::Acquire) {
        return;
    }
    let text = unsafe { CStr::from_ptr(data) }.to_string_lossy();
    write_clipboard_text(shared, &text);
}

unsafe extern "C" fn on_show_text_input(renderer: *mut LynxWindowlessRendererOpaque, show: bool) {
    let Some(shared) = shared_from_renderer(renderer) else {
        return;
    };
    if shared.closed.load(Ordering::Acquire) {
        return;
    }
    let _ = shared
        .proxy
        .send_event(WindowsEvent::SetImeAllowed(shared.host_id, show));
}

fn post_ime_cursor_area(
    renderer: *mut LynxWindowlessRendererOpaque,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
) {
    let Some(shared) = shared_from_renderer(renderer) else {
        return;
    };
    if shared.closed.load(Ordering::Acquire) {
        return;
    }
    if !x.is_finite() || !y.is_finite() || x < 0.0 || y < 0.0 {
        return;
    }
    let _ = shared.proxy.send_event(WindowsEvent::SetImeCursorArea(
        shared.host_id,
        x,
        y,
        width,
        height,
    ));
}

unsafe extern "C" fn on_update_caret_position(
    renderer: *mut LynxWindowlessRendererOpaque,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
) {
    post_ime_cursor_area(renderer, x, y, width, height);
}

unsafe extern "C" fn on_set_marked_text_rect(
    renderer: *mut LynxWindowlessRendererOpaque,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
) {
    post_ime_cursor_area(renderer, x, y, width, height);
}

unsafe extern "C" fn on_set_cursor_position(
    _renderer: *mut LynxWindowlessRendererOpaque,
    _position: c_int,
) {
    // Cursor position is not tracked on the Windows host; keep the engine call well-defined.
}

unsafe extern "C" fn on_set_editable_transform(
    _renderer: *mut LynxWindowlessRendererOpaque,
    _transform: *const f32,
) {
    // Editable transform is not tracked on the Windows host; keep the engine call well-defined.
}

fn map_cursor_icon(cursor_type: c_int) -> CursorIcon {
    // Matches `lynx_cursor_type_e` in `platform/embedder/public/capi/lynx_types.h`.
    match cursor_type {
        7 => CursorIcon::Pointer,       // kLynxCursorTypeClick
        8 => CursorIcon::NotAllowed,    // kLynxCursorTypeForbidden
        9 => CursorIcon::Wait,          // kLynxCursorTypeWait
        10 => CursorIcon::Progress,     // kLynxCursorTypeProgress
        11 => CursorIcon::ContextMenu,  // kLynxCursorTypeContextmenu
        12 => CursorIcon::Help,         // kLynxCursorTypeHelp
        13 => CursorIcon::Text,         // kLynxCursorTypeText
        14 => CursorIcon::VerticalText, // kLynxCursorTypeVerticalText
        15 => CursorIcon::Cell,         // kLynxCursorTypeCell
        16 => CursorIcon::Crosshair,    // kLynxCursorTypePrecise
        17 => CursorIcon::Move,         // kLynxCursorTypeMove
        18 => CursorIcon::Grab,         // kLynxCursorTypeGrab
        19 => CursorIcon::Grabbing,     // kLynxCursorTypeGrabbing
        20 => CursorIcon::NoDrop,       // kLynxCursorTypeNoDrop
        21 => CursorIcon::Alias,        // kLynxCursorTypeAlias
        22 => CursorIcon::Copy,         // kLynxCursorTypeSystemMouseCursor
        24 => CursorIcon::AllScroll,    // kLynxCursorTypeAllScroll
        25 => CursorIcon::EwResize,     // kLynxCursorTypeResizeLeftRight
        26 => CursorIcon::NsResize,     // kLynxCursorTypeResizeUpDown
        27 => CursorIcon::NwseResize,   // kLynxCursorTypeResizeUpLeftDownRight
        28 => CursorIcon::NeswResize,   // kLynxCursorTypeResizeUpRightDownLeft
        29 => CursorIcon::NResize,      // kLynxCursorTypeResizeUp
        30 => CursorIcon::SResize,      // kLynxCursorTypeResizeDown
        31 => CursorIcon::WResize,      // kLynxCursorTypeResizeLeft
        32 => CursorIcon::EResize,      // kLynxCursorTypeResizeRight
        33 => CursorIcon::NwResize,     // kLynxCursorTypeResizeUpLeft
        34 => CursorIcon::NeResize,     // kLynxCursorTypeResizeUpRight
        35 => CursorIcon::SwResize,     // kLynxCursorTypeResizeDownLeft
        36 => CursorIcon::SeResize,     // kLynxCursorTypeResizeDownRight
        37 => CursorIcon::ColResize,    // kLynxCursorTypeResizeColumn
        38 => CursorIcon::RowResize,    // kLynxCursorTypeResizeRow
        39 => CursorIcon::ZoomIn,       // kLynxCursorTypeZoomIn
        40 => CursorIcon::ZoomOut,      // kLynxCursorTypeZoomOut
        _ => CursorIcon::Default,
    }
}

enum Surface {
    Opaque(softbuffer::Surface<OwnedDisplayHandle, Arc<Window>>),
    Alpha(layered::LayeredSurface),
}

#[derive(Default)]
struct Visibility {
    requested: bool,
    shown: bool,
}

impl Visibility {
    fn needs_reveal(&self, frame_ready: bool) -> bool {
        self.requested && !self.shown && frame_ready
    }
}

struct WindowsWindow {
    window: Arc<Window>,
    surface: Surface,
    shared: Arc<WindowShared>,
    windowless_renderer: *mut LynxWindowlessRendererOpaque,
    lynx_view: *mut LynxViewOpaque,
    host_token: u64,
    host: Option<Host>,
    on_close: Option<Arc<dyn Fn() + Send + Sync>>,
    background_rgb: u32,
    scale: f64,
    pointer_added: bool,
    cursor_pos: (f64, f64),
    pressed_buttons: i64,
    plan: Plan,
    visibility: Visibility,
}

impl WindowsWindow {
    fn make_pointer_event(&self, phase: c_int) -> LynxPointerEvent {
        LynxPointerEvent {
            struct_size: std::mem::size_of::<LynxPointerEvent>(),
            phase,
            timestamp: monotonic_now_micros(),
            x: self.cursor_pos.0,
            y: self.cursor_pos.1,
            device: 0,
            signal_kind: K_POINTER_SIGNAL_KIND_NONE,
            scroll_delta_x: 0.0,
            scroll_delta_y: 0.0,
            device_kind: K_POINTER_DEVICE_KIND_MOUSE,
            buttons: self.pressed_buttons,
            pan_x: 0.0,
            pan_y: 0.0,
            scale: 1.0,
            rotation: 0.0,
            is_precise_scroll: 0,
        }
    }

    fn ensure_pointer_added(&mut self, dylib: &LynxDylib) {
        if self.pointer_added || self.windowless_renderer.is_null() {
            return;
        }
        self.pointer_added = true;
        let mut ev = self.make_pointer_event(K_POINTER_PHASE_ADD);
        ev.buttons = 0;
        unsafe {
            (dylib.windowless_renderer_send_pointer_event)(self.windowless_renderer, &mut ev)
        };
    }

    fn send_pointer(&self, dylib: &LynxDylib, mut ev: LynxPointerEvent) {
        if self.windowless_renderer.is_null() {
            return;
        }
        unsafe {
            (dylib.windowless_renderer_send_pointer_event)(self.windowless_renderer, &mut ev)
        };
    }

    fn handle_resize(&mut self, dylib: &LynxDylib, size: PhysicalSize<u32>, scale: f64) {
        if size.width == 0 || size.height == 0 || self.lynx_view.is_null() {
            return;
        }
        self.scale = if scale > 0.0 { scale } else { 1.0 };
        let logical_w = (size.width as f64 / self.scale) as f32;
        let logical_h = (size.height as f64 / self.scale) as f32;
        let x: f32 = 0.0;
        let y: f32 = 0.0;
        let s = self.scale as f32;
        unsafe {
            (dylib.view_update_screen_metrics_v2)(self.lynx_view, logical_w, logical_h, s);
            (dylib.view_set_frame)(self.lynx_view, &x, &y, &logical_w, &logical_h);
        }
        if self.visibility.requested
            && let Err(err) = self.place(false)
        {
            eprintln!("[lynx-host] failed to reposition window: {err}");
        }
        self.window.request_redraw();
    }

    fn has_software_frame(&self) -> bool {
        self.shared.frame.lock().is_ok_and(|fb| {
            fb.width > 0 && fb.height > 0 && fb.pixels.len() >= fb.width * fb.height
        })
    }

    fn place(&self, showing: bool) -> std::io::Result<()> {
        if let Some(overlay) = self.plan.overlay {
            presentation::place(&self.window, overlay.anchor, showing)?;
        }
        Ok(())
    }

    fn set_visible(&mut self, visible: bool) -> std::io::Result<()> {
        if !visible {
            if self.visibility.shown {
                self.plan.set_visible(&self.window, false)?;
            }
            self.visibility = Visibility::default();
            return Ok(());
        }
        if self.visibility.shown {
            return Ok(());
        }
        if !self.visibility.requested {
            self.place(true)?;
            self.visibility.requested = true;
        }
        self.redraw()
    }

    fn redraw(&mut self) -> std::io::Result<()> {
        if !self.visibility.requested || !self.has_software_frame() {
            return Ok(());
        }
        let ready = self.present_frame()?;
        if !self.visibility.needs_reveal(ready) {
            return Ok(());
        }
        // Opaque windows may need another paint once mapped. A layered window
        // already has a complete composited image before it is shown.
        let hwnd = window_hwnd(&self.window);
        let cloaked = !self.plan.alpha && set_dwm_cloak(hwnd, true);
        let result = self.plan.set_visible(&self.window, true);
        if result.is_ok() {
            self.visibility.shown = true;
            if !self.plan.alpha {
                if let Err(err) = self.present_frame() {
                    eprintln!("[lynx-host] failed to paint mapped window: {err}");
                }
                self.window.request_redraw();
            }
        }
        if cloaked {
            set_dwm_cloak(hwnd, false);
        }
        result
    }

    fn present_frame(&mut self) -> std::io::Result<bool> {
        let surface = match &mut self.surface {
            Surface::Alpha(surface) => {
                let size = self.window.inner_size();
                return surface.present(
                    window_hwnd(&self.window),
                    &self.shared.frame,
                    size.width,
                    size.height,
                );
            }
            Surface::Opaque(surface) => surface,
        };
        let size = self.window.inner_size();
        let Some(surf_w) = NonZeroU32::new(size.width) else {
            return Ok(false);
        };
        let Some(surf_h) = NonZeroU32::new(size.height) else {
            return Ok(false);
        };
        surface
            .resize(surf_w, surf_h)
            .map_err(|err| std::io::Error::other(err.to_string()))?;
        let mut buffer = surface
            .buffer_mut()
            .map_err(|err| std::io::Error::other(err.to_string()))?;
        let dst_w = size.width as usize;
        let dst_h = size.height as usize;

        if let Ok(fb) = self.shared.frame.lock() {
            if fb.width > 0 && fb.height > 0 && fb.pixels.len() >= fb.width * fb.height {
                if fb.width == dst_w && fb.height == dst_h {
                    buffer[..dst_w * dst_h].copy_from_slice(&fb.pixels[..dst_w * dst_h]);
                } else {
                    buffer.fill(self.background_rgb);
                    let copy_w = fb.width.min(dst_w);
                    let copy_h = fb.height.min(dst_h);
                    for row in 0..copy_h {
                        let src_start = row * fb.width;
                        let dst_start = row * dst_w;
                        buffer[dst_start..dst_start + copy_w]
                            .copy_from_slice(&fb.pixels[src_start..src_start + copy_w]);
                    }
                }
            } else {
                buffer.fill(self.background_rgb);
            }
        }
        buffer
            .present()
            .map_err(|err| std::io::Error::other(err.to_string()))?;
        Ok(true)
    }

    fn teardown(mut self, dylib: &LynxDylib) {
        self.shared.closed.store(true, Ordering::Release);
        // Unmount the Rust/Dioxus host BEFORE tearing down LynxView so `ClearRootState`
        // still sees a live Clay `ShadowNodeOwner`.
        drop(self.host.take());
        if !self.lynx_view.is_null() && self.host_token != 0 {
            unsafe {
                let _ =
                    (dylib.view_unregister_native_renderer_host)(self.lynx_view, self.host_token);
            }
            self.host_token = 0;
        }
        if !self.lynx_view.is_null() {
            unsafe { (dylib.view_release)(self.lynx_view) };
            self.lynx_view = std::ptr::null_mut();
        }
        if !self.windowless_renderer.is_null() {
            unsafe { (dylib.windowless_renderer_release)(self.windowless_renderer) };
            self.windowless_renderer = std::ptr::null_mut();
        }
        drop(self.surface);
        drop(self.window);
        if let Some(on_close) = self.on_close.take() {
            on_close();
        }
    }
}

struct WindowsPlatformApp {
    proxy: EventLoopProxy<WindowsEvent>,
    commands: Arc<Mutex<VecDeque<HostCommand>>>,
}

impl WindowsPlatformApp {
    fn enqueue(&self, command: HostCommand) -> Result<(), Error> {
        let mut commands = self
            .commands
            .lock()
            .map_err(|_| Error::new(Status::HostError, "Windows command queue unavailable"))?;
        commands.push_back(command);
        drop(commands);
        self.proxy
            .send_event(WindowsEvent::Wake)
            .map_err(|_| Error::new(Status::HostError, "Windows event loop closed"))
    }
}

impl PlatformApp for WindowsPlatformApp {
    fn set_visible(&self, id: u64, visible: bool) -> Result<(), Error> {
        self.enqueue(HostCommand::Visible(id, visible))
    }

    fn capabilities(&self) -> HostCapabilities {
        presentation::capabilities()
    }

    fn open(&self, id: u64, config: WindowConfig, page: BoxedMountable) -> Result<(), Error> {
        let plan = Plan::resolve(&config)?;
        self.enqueue(HostCommand::Open {
            id,
            config: Box::new(config),
            plan,
            page,
        })
    }

    fn replace(&self, id: u64, page: BoxedMountable) -> Result<(), Error> {
        self.enqueue(HostCommand::Replace { id, page })
    }

    fn close(&self, id: u64) {
        if let Err(err) = self.enqueue(HostCommand::Close { id }) {
            eprintln!("[lynx-host] failed to close Windows window {id}: {err}");
        }
    }
}

type StartupFn = Box<dyn FnOnce(&HostApp)>;

struct WindowsDesktopApp {
    dylib: LynxDylib,
    host_app: HostApp,
    startup: Option<StartupFn>,
    startup_completed: bool,
    exit_code: i32,
    proxy: EventLoopProxy<WindowsEvent>,
    commands: Arc<Mutex<VecDeque<HostCommand>>>,
    tasks: TaskQueue,
    softbuffer_ctx: Option<softbuffer::Context<OwnedDisplayHandle>>,
    windows: HashMap<u64, WindowsWindow>,
    winit_to_host: HashMap<WindowId, u64>,
    last_focused_host_id: Option<u64>,
}

impl WindowsDesktopApp {
    fn open_window(
        &mut self,
        event_loop: &ActiveEventLoop,
        id: u64,
        config: WindowConfig,
        plan: Plan,
        page: BoxedMountable,
    ) -> Result<(), Error> {
        let mut attrs = WindowAttributes::default()
            .with_decorations(config.decorations)
            .with_active(config.focusable)
            .with_title(config.title.clone())
            .with_inner_size(LogicalSize::new(config.width, config.height))
            .with_visible(false);

        match config.presentation {
            WindowPresentation::Window => {
                attrs = attrs.with_resizable(config.resizable);
            }
            WindowPresentation::Overlay(_) => {
                attrs = attrs
                    .with_resizable(config.resizable)
                    .with_window_level(WindowLevel::AlwaysOnTop)
                    .with_skip_taskbar(true);
            }
            WindowPresentation::Dialog => {
                attrs = attrs
                    .with_resizable(false)
                    .with_window_level(WindowLevel::AlwaysOnTop);
            }
            WindowPresentation::Sheet => {
                attrs = attrs
                    .with_resizable(false)
                    .with_window_level(WindowLevel::AlwaysOnTop);
                // Position sheet near the top-center of its parent window when known.
                if let Some(parent_pos) = self.sheet_position(config.width) {
                    attrs = attrs.with_position(parent_pos);
                }
            }
        }
        if let Some((min_w, min_h)) = config.min_size {
            attrs = attrs.with_min_inner_size(LogicalSize::new(min_w, min_h));
        }
        if let Some((max_w, max_h)) = config.max_size {
            attrs = attrs.with_max_inner_size(LogicalSize::new(max_w, max_h));
        }

        let window = Arc::new(event_loop.create_window(attrs).map_err(|err| {
            Error::new(
                Status::HostError,
                format!("failed to create Windows window: {err}"),
            )
        })?);

        plan.prepare(&window)
            .map_err(|err| Error::new(Status::HostError, format!("window style: {err}")))?;
        if let Some(overlay) = plan.overlay {
            presentation::place(&window, overlay.anchor, true)
                .map_err(|err| Error::new(Status::HostError, format!("window placement: {err}")))?;
        }
        let scale = window.scale_factor().max(1.0);
        let inner_size = window.inner_size();
        let logical_w = if inner_size.width > 0 {
            inner_size.width as f64 / scale
        } else {
            config.width
        };
        let logical_h = if inner_size.height > 0 {
            inner_size.height as f64 / scale
        } else {
            config.height
        };

        let surface = if plan.alpha {
            Surface::Alpha(layered::LayeredSurface::default())
        } else {
            let ctx = match self.softbuffer_ctx.as_ref() {
                Some(ctx) => ctx,
                None => {
                    let created = softbuffer::Context::new(event_loop.owned_display_handle())
                        .map_err(|err| {
                            Error::new(
                                Status::HostError,
                                format!("failed to create softbuffer context: {err}"),
                            )
                        })?;
                    self.softbuffer_ctx.insert(created)
                }
            };
            Surface::Opaque(
                softbuffer::Surface::new(ctx, Arc::clone(&window)).map_err(|err| {
                    Error::new(
                        Status::HostError,
                        format!("failed to create softbuffer surface: {err}"),
                    )
                })?,
            )
        };

        let shared = Arc::new(WindowShared {
            host_id: id,
            closed: AtomicBool::new(false),
            tasks: Arc::clone(&self.tasks),
            proxy: self.proxy.clone(),
            frame: Mutex::new(FrameBuffer {
                alpha: plan.alpha,
                ..Default::default()
            }),
            clipboard_buf: Mutex::new(CString::default()),
            clipboard: Mutex::new(None),
        });

        let user_data = Arc::into_raw(Arc::clone(&shared)) as *mut c_void;
        let windowless_renderer = unsafe {
            (self.dylib.windowless_renderer_create_with_finalizer)(
                K_RENDERER_TYPE_SOFTWARE,
                user_data,
                Some(renderer_finalizer),
            )
        };
        if windowless_renderer.is_null() {
            let _ = unsafe { Arc::from_raw(user_data.cast::<WindowShared>()) };
            return Err(Error::new(
                Status::HostError,
                "lynx_windowless_renderer_create_with_finalizer failed",
            ));
        }

        unsafe {
            if let Some(bind_v2) = self.dylib.windowless_renderer_bind_on_software_present_v2 {
                bind_v2(windowless_renderer, on_software_present_v2);
            } else {
                (self.dylib.windowless_renderer_bind_on_software_present)(
                    windowless_renderer,
                    on_software_present,
                );
            }
            (self.dylib.windowless_renderer_bind_on_post_task)(
                windowless_renderer,
                on_renderer_post_task,
            );
            if let Some(bind_cursor) = self.dylib.windowless_renderer_bind_activate_system_cursor {
                bind_cursor(windowless_renderer, on_activate_system_cursor);
            }
            if let Some(bind_get_clipboard) = self.dylib.windowless_renderer_bind_get_clipboard_data
            {
                bind_get_clipboard(windowless_renderer, on_get_clipboard_data);
            }
            if let Some(bind_set_clipboard) = self.dylib.windowless_renderer_bind_set_clipboard_data
            {
                bind_set_clipboard(windowless_renderer, on_set_clipboard_data);
            }
            if let Some(bind_show_text_input) = self.dylib.windowless_renderer_bind_show_text_input
            {
                bind_show_text_input(windowless_renderer, on_show_text_input);
            }
            if let Some(bind_update_caret) =
                self.dylib.windowless_renderer_bind_update_caret_position
            {
                bind_update_caret(windowless_renderer, on_update_caret_position);
            }
            if let Some(bind_marked_text_rect) =
                self.dylib.windowless_renderer_bind_set_marked_text_rect
            {
                bind_marked_text_rect(windowless_renderer, on_set_marked_text_rect);
            }
            if let Some(bind_cursor_pos) = self.dylib.windowless_renderer_bind_set_cursor_position {
                bind_cursor_pos(windowless_renderer, on_set_cursor_position);
            }
            if let Some(bind_editable_transform) =
                self.dylib.windowless_renderer_bind_set_editable_transform
            {
                bind_editable_transform(windowless_renderer, on_set_editable_transform);
            }
        }

        let builder = unsafe { (self.dylib.view_builder_create)() };
        if builder.is_null() {
            unsafe { (self.dylib.windowless_renderer_release)(windowless_renderer) };
            return Err(Error::new(
                Status::HostError,
                "lynx_view_builder_create failed",
            ));
        }

        if let Some(set_icu) = self.dylib.view_builder_set_icu_data_path
            && let Some(icu_path) = resolve_icu_data_path(config.icu_data_path.as_deref())
            && let Some(icu_str) = icu_path.to_str()
            && let Ok(c_icu) = CString::new(icu_str)
        {
            unsafe { set_icu(builder, c_icu.as_ptr()) };
        }

        if let Some(bg) = config.background_color.or(plan.alpha.then_some(0))
            && let Some(set_bg) = self.dylib.view_builder_set_default_background_color
        {
            unsafe { set_bg(builder, bg) };
        }

        let x: f32 = 0.0;
        let y: f32 = 0.0;
        let w = logical_w as f32;
        let h = logical_h as f32;
        let s = scale as f32;
        unsafe {
            (self.dylib.view_builder_set_screen_size)(builder, &w, &h, &s);
            (self.dylib.view_builder_set_frame)(builder, &x, &y, &w, &h);
            (self.dylib.view_builder_set_windowless_renderer)(builder, windowless_renderer);
            (self.dylib.view_builder_set_enable_js_runtime)(builder, false);
        }

        let lynx_view = {
            // Attach the generic resource fetcher (http(s)://, file://, data:) for the lifetime
            // of `lynx_view_create`; the guard releases the host's initial refcount right after.
            let _attached_fetcher = self
                .dylib
                .resource_fetcher
                .and_then(|rf| rf.attach_to_builder(builder.cast()));
            unsafe { (self.dylib.view_create)(builder, std::ptr::null_mut()) }
        };
        unsafe { (self.dylib.view_builder_release)(builder) };
        if lynx_view.is_null() {
            unsafe { (self.dylib.windowless_renderer_release)(windowless_renderer) };
            return Err(Error::new(Status::HostError, "lynx_view_create failed"));
        }

        let host_token = unsafe { (self.dylib.view_register_native_renderer_host)(lynx_view) };
        let Some(host_id_token) = HostId::new(host_token) else {
            unsafe {
                (self.dylib.view_release)(lynx_view);
                (self.dylib.windowless_renderer_release)(windowless_renderer);
            }
            return Err(Error::new(
                Status::HostError,
                "lynx_view_register_native_renderer_host failed",
            ));
        };

        let api = unsafe { RendererApi::from_get_api(self.dylib.renderer_get_api) }?;
        let mut host = Host::from_api(api, host_id_token);
        if let Err(err) = host.mount_erased(page) {
            drop(host);
            unsafe {
                let _ = (self.dylib.view_unregister_native_renderer_host)(lynx_view, host_token);
                (self.dylib.view_release)(lynx_view);
                (self.dylib.windowless_renderer_release)(windowless_renderer);
            }
            return Err(err);
        }

        let winit_id = window.id();
        let background_rgb = config.background_color.unwrap_or(0xFFFF_FFFF) & 0x00FF_FFFF;
        window.request_redraw();

        self.windows.insert(
            id,
            WindowsWindow {
                window,
                surface,
                shared,
                windowless_renderer,
                lynx_view,
                host_token,
                host: Some(host),
                on_close: config.on_close,
                background_rgb,
                scale,
                pointer_added: false,
                cursor_pos: (0.0, 0.0),
                pressed_buttons: 0,
                plan,
                visibility: Visibility {
                    requested: true,
                    shown: false,
                },
            },
        );
        self.winit_to_host.insert(winit_id, id);
        if plan.can_parent_sheet() {
            self.last_focused_host_id = Some(id);
        }
        Ok(())
    }

    fn sheet_position(&self, sheet_width: f64) -> Option<LogicalPosition<f64>> {
        let parent = self
            .last_focused_host_id
            .and_then(|id| self.windows.get(&id))
            .filter(|win| win.plan.can_parent_sheet())
            .or_else(|| {
                self.windows
                    .values()
                    .find(|win| win.plan.can_parent_sheet())
            })?;
        let pos = parent.window.outer_position().ok()?;
        let size = parent.window.inner_size();
        let scale = parent.scale.max(1.0);
        let parent_x = pos.x as f64 / scale;
        let parent_y = pos.y as f64 / scale;
        let parent_w = size.width as f64 / scale;
        let x = parent_x + ((parent_w - sheet_width) * 0.5).max(0.0);
        Some(LogicalPosition::new(x, parent_y + 36.0))
    }

    fn close_window(&mut self, event_loop: &ActiveEventLoop, id: u64) {
        let Some(win) = self.windows.remove(&id) else {
            return;
        };
        let winit_id = win.window.id();
        self.winit_to_host.remove(&winit_id);
        if self.last_focused_host_id == Some(id) {
            self.last_focused_host_id = self
                .windows
                .iter()
                .filter(|(_, w)| w.plan.can_parent_sheet())
                .map(|(id, _)| *id)
                .max();
        }
        win.teardown(&self.dylib);
        if self.startup_completed && self.windows.is_empty() {
            event_loop.exit();
        }
    }

    fn teardown_all_windows(&mut self) {
        let mut ids: Vec<u64> = self.windows.keys().copied().collect();
        ids.sort_by_key(|&id| Reverse(id));
        for id in ids {
            if let Some(win) = self.windows.remove(&id) {
                self.winit_to_host.remove(&win.window.id());
                win.teardown(&self.dylib);
            }
        }
    }

    fn drain_commands(&mut self, event_loop: &ActiveEventLoop) {
        loop {
            let cmd = {
                let Ok(mut queue) = self.commands.lock() else {
                    break;
                };
                queue.pop_front()
            };
            let Some(cmd) = cmd else {
                break;
            };
            match cmd {
                HostCommand::Visible(id, visible) => {
                    if let Some(win) = self.windows.get_mut(&id)
                        && let Err(err) = win.set_visible(visible)
                    {
                        eprintln!("[lynx-host] visibility change failed for {id}: {err}");
                    }
                }
                HostCommand::Open {
                    id,
                    config,
                    plan,
                    page,
                } => {
                    if let Err(err) = self.open_window(event_loop, id, *config, plan, page) {
                        eprintln!("[lynx-host] failed to open Windows window {id}: {err}");
                        if self.startup_completed && self.windows.is_empty() {
                            self.exit_code = 1;
                            event_loop.exit();
                        }
                    }
                }
                HostCommand::Replace { id, page } => {
                    if let Some(win) = self.windows.get_mut(&id)
                        && let Some(host) = win.host.as_mut()
                        && let Err(err) = host.mount_erased(page)
                    {
                        eprintln!("[lynx-host] failed to replace page in window {id}: {err}");
                    }
                }
                HostCommand::Close { id } => {
                    self.close_window(event_loop, id);
                }
            }
        }
    }

    fn pump_due_tasks(&mut self, event_loop: &ActiveEventLoop) {
        for _ in 0..MAX_TASKS_PER_TICK {
            let now = Instant::now();
            let next_task = {
                let Ok(mut queue) = self.tasks.lock() else {
                    break;
                };
                match queue.peek() {
                    Some(Reverse(top)) if top.deadline <= now => queue.pop().map(|Reverse(t)| t),
                    _ => None,
                }
            };
            let Some(scheduled) = next_task else {
                break;
            };
            match scheduled.kind {
                TaskKind::GlobalUi(task) => {
                    if let Some(run_ui) = self.dylib.windowless_run_ui_task {
                        unsafe {
                            let _ = run_ui(task);
                        }
                    }
                }
                TaskKind::Renderer { host_id, task } => {
                    let renderer = self
                        .windows
                        .get(&host_id)
                        .map(|w| w.windowless_renderer)
                        .unwrap_or(std::ptr::null_mut());
                    if !renderer.is_null() {
                        unsafe { (self.dylib.windowless_renderer_run_task)(renderer, task) };
                    }
                }
            }
            // Drain any window open/replace/close triggered by the task immediately.
            self.drain_commands(event_loop);
        }
    }

    fn update_control_flow(&self, event_loop: &ActiveEventLoop) {
        let next_deadline = self
            .tasks
            .lock()
            .ok()
            .and_then(|q| q.peek().map(|Reverse(t)| t.deadline));
        match next_deadline {
            Some(deadline) => event_loop.set_control_flow(ControlFlow::WaitUntil(deadline)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }
}

impl ApplicationHandler<WindowsEvent> for WindowsDesktopApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(startup) = self.startup.take() {
            startup(&self.host_app);
            self.startup_completed = true;
            self.drain_commands(event_loop);
            self.pump_due_tasks(event_loop);
            if self.windows.is_empty() {
                event_loop.exit();
                return;
            }
            self.update_control_flow(event_loop);
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: WindowsEvent) {
        match event {
            WindowsEvent::Wake => {
                self.drain_commands(event_loop);
                self.pump_due_tasks(event_loop);
            }
            WindowsEvent::Redraw(host_id) => {
                if let Some(win) = self.windows.get_mut(&host_id) {
                    // Hidden windows may not receive WM_PAINT.
                    if let Err(err) = win.redraw() {
                        eprintln!("[lynx-host] present failed for {host_id}: {err}");
                    }
                }
            }
            WindowsEvent::SetCursor(host_id, icon) => {
                if let Some(win) = self.windows.get(&host_id) {
                    win.window.set_cursor(icon);
                }
            }
            WindowsEvent::SetImeAllowed(host_id, allowed) => {
                if let Some(win) = self.windows.get(&host_id) {
                    win.window.set_ime_allowed(allowed);
                }
            }
            WindowsEvent::SetImeCursorArea(host_id, x, y, width, height) => {
                if let Some(win) = self.windows.get(&host_id) {
                    win.window.set_ime_cursor_area(
                        LogicalPosition::new(x as f64, y as f64),
                        LogicalSize::new((width as f64).max(1.0), (height as f64).max(1.0)),
                    );
                }
            }
        }
        self.update_control_flow(event_loop);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(&host_id) = self.winit_to_host.get(&window_id) else {
            return;
        };
        let dylib = self.dylib;

        match event {
            WindowEvent::CloseRequested => {
                self.close_window(event_loop, host_id);
                return;
            }
            WindowEvent::Focused(true) => {
                if self
                    .windows
                    .get(&host_id)
                    .is_some_and(|w| w.plan.can_parent_sheet())
                {
                    self.last_focused_host_id = Some(host_id);
                }
            }
            WindowEvent::Resized(size) => {
                if let Some(win) = self.windows.get_mut(&host_id) {
                    let scale = win.window.scale_factor();
                    win.handle_resize(&dylib, size, scale);
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if let Some(win) = self.windows.get_mut(&host_id) {
                    let size = win.window.inner_size();
                    win.handle_resize(&dylib, size, scale_factor);
                }
            }
            WindowEvent::RedrawRequested => {
                if let Some(win) = self.windows.get_mut(&host_id)
                    && let Err(err) = win.redraw()
                {
                    eprintln!("[lynx-host] present failed for {host_id}: {err}");
                }
            }
            WindowEvent::CursorEntered { .. } => {
                if let Some(win) = self.windows.get_mut(&host_id) {
                    win.ensure_pointer_added(&dylib);
                }
            }
            WindowEvent::CursorLeft { .. } => {
                if let Some(win) = self.windows.get_mut(&host_id)
                    && win.pointer_added
                    && win.pressed_buttons == 0
                {
                    win.pointer_added = false;
                    let mut ev = win.make_pointer_event(K_POINTER_PHASE_REMOVE);
                    ev.buttons = 0;
                    win.send_pointer(&dylib, ev);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(win) = self.windows.get_mut(&host_id) {
                    win.cursor_pos = (position.x, position.y);
                    win.ensure_pointer_added(&dylib);
                    let phase = if win.pressed_buttons != 0 {
                        K_POINTER_PHASE_MOVE
                    } else {
                        K_POINTER_PHASE_HOVER
                    };
                    let ev = win.make_pointer_event(phase);
                    win.send_pointer(&dylib, ev);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let mask = match button {
                    MouseButton::Left => K_MOUSE_BUTTON_PRIMARY,
                    MouseButton::Right => K_MOUSE_BUTTON_SECONDARY,
                    MouseButton::Middle => K_MOUSE_BUTTON_MIDDLE,
                    MouseButton::Back => K_MOUSE_BUTTON_BACK,
                    MouseButton::Forward => K_MOUSE_BUTTON_FORWARD,
                    MouseButton::Other(n) if n < 60 => 1i64 << (n as u32),
                    MouseButton::Other(_) => 0,
                };
                if mask != 0
                    && let Some(win) = self.windows.get_mut(&host_id)
                {
                    win.ensure_pointer_added(&dylib);
                    let phase = match state {
                        ElementState::Pressed => {
                            let was_empty = win.pressed_buttons == 0;
                            win.pressed_buttons |= mask;
                            if was_empty {
                                K_POINTER_PHASE_DOWN
                            } else {
                                K_POINTER_PHASE_MOVE
                            }
                        }
                        ElementState::Released => {
                            win.pressed_buttons &= !mask;
                            if win.pressed_buttons == 0 {
                                K_POINTER_PHASE_UP
                            } else {
                                K_POINTER_PHASE_MOVE
                            }
                        }
                    };
                    let ev = win.make_pointer_event(phase);
                    win.send_pointer(&dylib, ev);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if let Some(win) = self.windows.get_mut(&host_id) {
                    win.ensure_pointer_added(&dylib);
                    let (dx, dy, precise) = match delta {
                        MouseScrollDelta::LineDelta(x, y) => (
                            -(x as f64) * SCROLL_LINE_PIXELS * win.scale,
                            -(y as f64) * SCROLL_LINE_PIXELS * win.scale,
                            0usize,
                        ),
                        MouseScrollDelta::PixelDelta(pos) => (-pos.x, -pos.y, 1usize),
                    };
                    let phase = if win.pressed_buttons != 0 {
                        K_POINTER_PHASE_MOVE
                    } else {
                        K_POINTER_PHASE_HOVER
                    };
                    let mut ev = win.make_pointer_event(phase);
                    ev.signal_kind = K_POINTER_SIGNAL_KIND_SCROLL;
                    ev.scroll_delta_x = dx;
                    ev.scroll_delta_y = dy;
                    ev.is_precise_scroll = precise;
                    win.send_pointer(&dylib, ev);
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let Some(win) = self.windows.get(&host_id)
                    && !win.windowless_renderer.is_null()
                {
                    dispatch_key_event(&dylib, win.windowless_renderer, &event);
                }
            }
            WindowEvent::Ime(Ime::Commit(text)) if !text.is_empty() => {
                if let Some(win) = self.windows.get(&host_id) {
                    dispatch_synthesized_text(&dylib, win.windowless_renderer, &text);
                }
            }
            WindowEvent::Touch(touch) => {
                if let Some(win) = self.windows.get(&host_id) {
                    let ev = make_touch_pointer_event(&touch);
                    win.send_pointer(&dylib, ev);
                }
            }
            _ => {}
        }

        self.drain_commands(event_loop);
        self.pump_due_tasks(event_loop);
        self.update_control_flow(event_loop);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.drain_commands(event_loop);
        self.pump_due_tasks(event_loop);
        self.update_control_flow(event_loop);
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.teardown_all_windows();
    }
}

fn dispatch_key_event(
    dylib: &LynxDylib,
    renderer: *mut LynxWindowlessRendererOpaque,
    event: &KeyEvent,
) {
    let event_type = match event.state {
        ElementState::Released => K_KEY_EVENT_TYPE_UP,
        ElementState::Pressed if event.repeat => K_KEY_EVENT_TYPE_REPEAT,
        ElementState::Pressed => K_KEY_EVENT_TYPE_DOWN,
    };
    let physical = map_physical_key(event.physical_key);
    let logical = map_logical_key(&event.logical_key);
    let char_cstr = if event.state == ElementState::Pressed {
        event
            .text
            .as_deref()
            .filter(|s| !s.is_empty())
            .and_then(|s| CString::new(s).ok())
    } else {
        None
    };

    let mut key_ev = LynxKeyEvent {
        struct_size: std::mem::size_of::<LynxKeyEvent>(),
        timestamp: monotonic_now_micros() as f64,
        event_type,
        physical,
        logical,
        character: char_cstr.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
        synthesized: false,
    };
    unsafe { (dylib.windowless_renderer_send_key_event)(renderer, &mut key_ev) };
}

fn map_physical_key(key: PhysicalKey) -> u64 {
    // Matches `clay::keycodes::kPhysical*` (USB HID usage page 0x07).
    let PhysicalKey::Code(code) = key else {
        return 0;
    };
    match code {
        KeyCode::KeyA => 0x0007_0004,
        KeyCode::KeyB => 0x0007_0005,
        KeyCode::KeyC => 0x0007_0006,
        KeyCode::KeyD => 0x0007_0007,
        KeyCode::KeyE => 0x0007_0008,
        KeyCode::KeyF => 0x0007_0009,
        KeyCode::KeyG => 0x0007_000a,
        KeyCode::KeyH => 0x0007_000b,
        KeyCode::KeyI => 0x0007_000c,
        KeyCode::KeyJ => 0x0007_000d,
        KeyCode::KeyK => 0x0007_000e,
        KeyCode::KeyL => 0x0007_000f,
        KeyCode::KeyM => 0x0007_0010,
        KeyCode::KeyN => 0x0007_0011,
        KeyCode::KeyO => 0x0007_0012,
        KeyCode::KeyP => 0x0007_0013,
        KeyCode::KeyQ => 0x0007_0014,
        KeyCode::KeyR => 0x0007_0015,
        KeyCode::KeyS => 0x0007_0016,
        KeyCode::KeyT => 0x0007_0017,
        KeyCode::KeyU => 0x0007_0018,
        KeyCode::KeyV => 0x0007_0019,
        KeyCode::KeyW => 0x0007_001a,
        KeyCode::KeyX => 0x0007_001b,
        KeyCode::KeyY => 0x0007_001c,
        KeyCode::KeyZ => 0x0007_001d,
        KeyCode::Digit1 => 0x0007_001e,
        KeyCode::Digit2 => 0x0007_001f,
        KeyCode::Digit3 => 0x0007_0020,
        KeyCode::Digit4 => 0x0007_0021,
        KeyCode::Digit5 => 0x0007_0022,
        KeyCode::Digit6 => 0x0007_0023,
        KeyCode::Digit7 => 0x0007_0024,
        KeyCode::Digit8 => 0x0007_0025,
        KeyCode::Digit9 => 0x0007_0026,
        KeyCode::Digit0 => 0x0007_0027,
        KeyCode::Enter => 0x0007_0028,
        KeyCode::Escape => 0x0007_0029,
        KeyCode::Backspace => 0x0007_002a,
        KeyCode::Tab => 0x0007_002b,
        KeyCode::Space => 0x0007_002c,
        KeyCode::Minus => 0x0007_002d,
        KeyCode::Equal => 0x0007_002e,
        KeyCode::BracketLeft => 0x0007_002f,
        KeyCode::BracketRight => 0x0007_0030,
        KeyCode::Backslash => 0x0007_0031,
        KeyCode::Semicolon => 0x0007_0033,
        KeyCode::Quote => 0x0007_0034,
        KeyCode::Backquote => 0x0007_0035,
        KeyCode::Comma => 0x0007_0036,
        KeyCode::Period => 0x0007_0037,
        KeyCode::Slash => 0x0007_0038,
        KeyCode::CapsLock => 0x0007_0039,
        KeyCode::F1 => 0x0007_003a,
        KeyCode::F2 => 0x0007_003b,
        KeyCode::F3 => 0x0007_003c,
        KeyCode::F4 => 0x0007_003d,
        KeyCode::F5 => 0x0007_003e,
        KeyCode::F6 => 0x0007_003f,
        KeyCode::F7 => 0x0007_0040,
        KeyCode::F8 => 0x0007_0041,
        KeyCode::F9 => 0x0007_0042,
        KeyCode::F10 => 0x0007_0043,
        KeyCode::F11 => 0x0007_0044,
        KeyCode::F12 => 0x0007_0045,
        KeyCode::Insert => 0x0007_0049,
        KeyCode::Home => 0x0007_004a,
        KeyCode::PageUp => 0x0007_004b,
        KeyCode::Delete => 0x0007_004c,
        KeyCode::End => 0x0007_004d,
        KeyCode::PageDown => 0x0007_004e,
        KeyCode::ArrowRight => 0x0007_004f,
        KeyCode::ArrowLeft => 0x0007_0050,
        KeyCode::ArrowDown => 0x0007_0051,
        KeyCode::ArrowUp => 0x0007_0052,
        KeyCode::NumpadDivide => 0x0007_0054,
        KeyCode::NumpadMultiply => 0x0007_0055,
        KeyCode::NumpadSubtract => 0x0007_0056,
        KeyCode::NumpadAdd => 0x0007_0057,
        KeyCode::NumpadEnter => 0x0007_0058,
        KeyCode::Numpad1 => 0x0007_0059,
        KeyCode::Numpad2 => 0x0007_005a,
        KeyCode::Numpad3 => 0x0007_005b,
        KeyCode::Numpad4 => 0x0007_005c,
        KeyCode::Numpad5 => 0x0007_005d,
        KeyCode::Numpad6 => 0x0007_005e,
        KeyCode::Numpad7 => 0x0007_005f,
        KeyCode::Numpad8 => 0x0007_0060,
        KeyCode::Numpad9 => 0x0007_0061,
        KeyCode::Numpad0 => 0x0007_0062,
        KeyCode::NumpadDecimal => 0x0007_0063,
        KeyCode::ControlLeft => 0x0007_00e0,
        KeyCode::ShiftLeft => 0x0007_00e1,
        KeyCode::AltLeft => 0x0007_00e2,
        KeyCode::SuperLeft => 0x0007_00e3,
        KeyCode::ControlRight => 0x0007_00e4,
        KeyCode::ShiftRight => 0x0007_00e5,
        KeyCode::AltRight => 0x0007_00e6,
        KeyCode::SuperRight => 0x0007_00e7,
        _ => 0,
    }
}

fn map_logical_key(key: &Key) -> u64 {
    // Matches `clay::keycodes::kLogical*`.
    match key {
        Key::Character(s) => s
            .chars()
            .next()
            .map(|c| c as u64)
            .unwrap_or(0x0001_0000_0001),
        Key::Named(named) => match named {
            NamedKey::Space => 0x0000_0000_0020,
            NamedKey::Backspace => 0x0001_0000_0008,
            NamedKey::Tab => 0x0001_0000_0009,
            NamedKey::Enter => 0x0001_0000_000d,
            NamedKey::Escape => 0x0001_0000_001b,
            NamedKey::Delete => 0x0001_0000_007f,
            NamedKey::ArrowDown => 0x0001_0000_0301,
            NamedKey::ArrowLeft => 0x0001_0000_0302,
            NamedKey::ArrowRight => 0x0001_0000_0303,
            NamedKey::ArrowUp => 0x0001_0000_0304,
            NamedKey::End => 0x0001_0000_0305,
            NamedKey::Home => 0x0001_0000_0306,
            NamedKey::PageDown => 0x0001_0000_0307,
            NamedKey::PageUp => 0x0001_0000_0308,
            NamedKey::Insert => 0x0001_0000_0407,
            NamedKey::F1 => 0x0001_0000_0801,
            NamedKey::F2 => 0x0001_0000_0802,
            NamedKey::F3 => 0x0001_0000_0803,
            NamedKey::F4 => 0x0001_0000_0804,
            NamedKey::F5 => 0x0001_0000_0805,
            NamedKey::F6 => 0x0001_0000_0806,
            NamedKey::F7 => 0x0001_0000_0807,
            NamedKey::F8 => 0x0001_0000_0808,
            NamedKey::F9 => 0x0001_0000_0809,
            NamedKey::F10 => 0x0001_0000_080a,
            NamedKey::F11 => 0x0001_0000_080b,
            NamedKey::F12 => 0x0001_0000_080c,
            NamedKey::Control => 0x0002_0000_01f0,
            NamedKey::Shift => 0x0002_0000_01f2,
            NamedKey::Alt => 0x0002_0000_01f4,
            NamedKey::Super => 0x0002_0000_01f6,
            _ => 0x0001_0000_0001,
        },
        _ => 0x0001_0000_0001,
    }
}

fn make_synthesized_key_events(character: *const c_char) -> (LynxKeyEvent, LynxKeyEvent) {
    // Mirrors upstream `LynxUIRendererWindowless::InsertText`: a DOWN/UP pair with the text as the
    // DOWN character and an unidentified logical key (`kLogicalUnidentified` == 1 << 40 | 1).
    let down = LynxKeyEvent {
        struct_size: std::mem::size_of::<LynxKeyEvent>(),
        timestamp: monotonic_now_micros() as f64,
        event_type: K_KEY_EVENT_TYPE_DOWN,
        physical: K_PHYSICAL_KEY_A,
        logical: K_LOGICAL_UNIDENTIFIED,
        character,
        synthesized: true,
    };
    let up = LynxKeyEvent {
        struct_size: std::mem::size_of::<LynxKeyEvent>(),
        timestamp: monotonic_now_micros() as f64,
        event_type: K_KEY_EVENT_TYPE_UP,
        physical: K_PHYSICAL_KEY_A,
        logical: K_LOGICAL_UNIDENTIFIED,
        character: std::ptr::null(),
        synthesized: true,
    };
    (down, up)
}

fn dispatch_synthesized_text(
    dylib: &LynxDylib,
    renderer: *mut LynxWindowlessRendererOpaque,
    text: &str,
) {
    if renderer.is_null() {
        return;
    }
    let c_text = CString::new(text).unwrap_or_default();
    let (mut down, mut up) = make_synthesized_key_events(c_text.as_ptr());
    unsafe {
        (dylib.windowless_renderer_send_key_event)(renderer, &mut down);
        (dylib.windowless_renderer_send_key_event)(renderer, &mut up);
    }
}

fn make_touch_pointer_event(touch: &Touch) -> LynxPointerEvent {
    let phase = match touch.phase {
        TouchPhase::Started => K_POINTER_PHASE_DOWN,
        TouchPhase::Moved => K_POINTER_PHASE_MOVE,
        TouchPhase::Ended => K_POINTER_PHASE_UP,
        TouchPhase::Cancelled => K_POINTER_PHASE_CANCEL,
    };
    LynxPointerEvent {
        struct_size: std::mem::size_of::<LynxPointerEvent>(),
        phase,
        timestamp: monotonic_now_micros(),
        x: touch.location.x,
        y: touch.location.y,
        device: touch.id as i32,
        signal_kind: K_POINTER_SIGNAL_KIND_NONE,
        scroll_delta_x: 0.0,
        scroll_delta_y: 0.0,
        device_kind: K_POINTER_DEVICE_KIND_TOUCH,
        buttons: 0,
        pan_x: 0.0,
        pan_y: 0.0,
        scale: 1.0,
        rotation: 0.0,
        is_precise_scroll: 0,
    }
}

struct HeadlessState {
    frame: std::sync::Mutex<Option<HeadlessFrame>>,
    tasks: std::sync::Mutex<Vec<(Instant, LynxTask)>>,
    cv: std::sync::Condvar,
}

static HEADLESS_GET_UD: OnceLock<WindowlessRendererGetUserDataFn> = OnceLock::new();

fn headless_store_frame(
    renderer: *mut LynxWindowlessRendererOpaque,
    allocation: *const c_void,
    row_bytes: usize,
    height: usize,
    color_type: c_int,
) -> bool {
    if allocation.is_null() || row_bytes < 4 || height == 0 {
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
    let Some(total) = row_bytes.checked_mul(height) else {
        return false;
    };
    let src = unsafe { std::slice::from_raw_parts(allocation.cast::<u8>(), total) };
    let mut rgba = src.to_vec();
    if color_type == K_COLOR_TYPE_BGRA_8888 {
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

unsafe extern "C" fn headless_software_present(
    renderer: *mut LynxWindowlessRendererOpaque,
    allocation: *const c_void,
    row_bytes: usize,
    height: usize,
) -> bool {
    headless_store_frame(
        renderer,
        allocation,
        row_bytes,
        height,
        K_COLOR_TYPE_BGRA_8888,
    )
}

unsafe extern "C" fn headless_software_present_v2(
    renderer: *mut LynxWindowlessRendererOpaque,
    allocation: *const c_void,
    row_bytes: usize,
    height: usize,
    color_type: c_int,
) -> bool {
    headless_store_frame(renderer, allocation, row_bytes, height, color_type)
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
    let due = Instant::now() + Duration::from_nanos(interval_nanos);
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
    let _ = HEADLESS_GET_UD.set(dylib.windowless_renderer_get_user_data);
    let state = Arc::new(HeadlessState {
        frame: std::sync::Mutex::new(None),
        tasks: std::sync::Mutex::new(Vec::new()),
        cv: std::sync::Condvar::new(),
    });

    let wl_ud = Arc::into_raw(Arc::clone(&state)) as *mut c_void;
    let wl = unsafe {
        (dylib.windowless_renderer_create_with_finalizer)(
            K_RENDERER_TYPE_SOFTWARE,
            wl_ud,
            Some(headless_finalizer),
        )
    };
    if wl.is_null() {
        let _ = unsafe { Arc::from_raw(wl_ud.cast::<HeadlessState>()) };
        return Err(Error::new(
            Status::HostError,
            "lynx_windowless_renderer_create_with_finalizer returned null",
        ));
    }

    unsafe {
        if let Some(bind_v2) = dylib.windowless_renderer_bind_on_software_present_v2 {
            bind_v2(wl, headless_software_present_v2);
        } else {
            (dylib.windowless_renderer_bind_on_software_present)(wl, headless_software_present);
        }
        (dylib.windowless_renderer_bind_on_post_task)(wl, headless_post_task);
    }

    let builder = unsafe { (dylib.view_builder_create)() };
    if builder.is_null() {
        unsafe { (dylib.windowless_renderer_release)(wl) };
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
        (dylib.view_builder_set_windowless_renderer)(builder, wl);
    }

    let view = unsafe { (dylib.view_create)(builder, std::ptr::null_mut()) };
    unsafe { (dylib.view_builder_release)(builder) };
    if view.is_null() {
        unsafe { (dylib.windowless_renderer_release)(wl) };
        return Err(Error::new(
            Status::HostError,
            "lynx_view_create returned null in headless mode",
        ));
    }

    let token = unsafe { (dylib.view_register_native_renderer_host)(view) };
    if token == 0 {
        unsafe {
            (dylib.view_release)(view);
            (dylib.windowless_renderer_release)(wl);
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
    if let Err(err) = host.mount_erased(page) {
        drop(host);
        unsafe {
            let _ = (dylib.view_unregister_native_renderer_host)(view, token);
            (dylib.view_release)(view);
            (dylib.windowless_renderer_release)(wl);
        }
        return Err(err);
    }

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut first_frame_at: Option<Instant> = None;

    loop {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        if let Some(t0) = first_frame_at
            && now.duration_since(t0) >= Duration::from_millis(250)
        {
            break;
        }

        let due_tasks: Vec<LynxTask> = {
            let mut guard = state.tasks.lock().unwrap();
            let mut ready = Vec::new();
            let mut i = 0;
            while i < guard.len() {
                if guard[i].0 <= now {
                    ready.push(guard.swap_remove(i).1);
                } else {
                    i += 1;
                }
            }
            ready
        };
        for task in due_tasks {
            unsafe { (dylib.windowless_renderer_run_task)(wl, task) };
        }

        if first_frame_at.is_none() && state.frame.lock().unwrap().is_some() {
            first_frame_at = Some(Instant::now());
        }

        let guard = state.tasks.lock().unwrap();
        let _ = state.cv.wait_timeout(guard, Duration::from_millis(16));
    }

    drop(host);
    unsafe {
        let _ = (dylib.view_unregister_native_renderer_host)(view, token);
        (dylib.view_release)(view);
        (dylib.windowless_renderer_release)(wl);
    }

    let result = state.frame.lock().unwrap().take();
    result.ok_or_else(|| {
        Error::new(
            Status::HostError,
            "headless software renderer timed out before presenting a frame",
        )
    })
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
            }
        }),
    )
}

fn run_with_dylib(dylib_override: Option<&Path>, startup: StartupFn) -> ! {
    let dylib = LynxDylib::load(dylib_override).unwrap_or_else(|err| panic!("[lynx-host] {err}"));

    let event_loop = EventLoop::<WindowsEvent>::with_user_event()
        .build()
        .unwrap_or_else(|err| panic!("[lynx-host] failed to create Windows event loop: {err}"));
    let proxy = event_loop.create_proxy();

    let commands: Arc<Mutex<VecDeque<HostCommand>>> = Arc::new(Mutex::new(VecDeque::new()));
    let tasks: TaskQueue = Arc::new(Mutex::new(BinaryHeap::new()));

    let global_ui_ctx: &'static GlobalUiTaskContext = Box::leak(Box::new(GlobalUiTaskContext {
        main_thread_id: std::thread::current().id(),
        tasks: Arc::clone(&tasks),
        proxy: proxy.clone(),
    }));

    if let Some(set_global_runner) = dylib.windowless_set_global_ui_task_runner {
        let cfg = LynxWindowlessUiTaskRunnerConfig {
            struct_size: std::mem::size_of::<LynxWindowlessUiTaskRunnerConfig>(),
            user_data: (global_ui_ctx as *const GlobalUiTaskContext as *mut GlobalUiTaskContext)
                .cast::<c_void>(),
            runs_on_current_thread_callback: global_ui_runs_on_current_thread,
            post_task_callback: global_ui_post_task,
        };
        let ok = unsafe { set_global_runner(&cfg) };
        if !ok {
            eprintln!(
                "[lynx-host] warning: lynx_windowless_set_global_ui_task_runner returned false"
            );
        }
    }

    let host_app = HostApp::new(Arc::new(WindowsPlatformApp {
        proxy: proxy.clone(),
        commands: Arc::clone(&commands),
    }));

    let mut app = WindowsDesktopApp {
        dylib,
        host_app,
        startup: Some(startup),
        startup_completed: false,
        exit_code: 0,
        proxy,
        commands,
        tasks,
        softbuffer_ctx: None,
        windows: HashMap::new(),
        winit_to_host: HashMap::new(),
        last_focused_host_id: None,
    };

    if let Err(err) = event_loop.run_app(&mut app) {
        panic!("[lynx-host] Windows event loop failed: {err}");
    }
    std::process::exit(app.exit_code);
}

#[cfg(test)]
mod tests {
    use super::*;

    use winit::dpi::PhysicalPosition;
    use winit::event::DeviceId;

    #[test]
    fn converts_bgra_and_rgba_frames_to_softbuffer_rgb() {
        let mut fb = FrameBuffer::default();
        // Two pixels in BGRA: (R=0x12, G=0x34, B=0x56) and (R=0xAB, G=0xCD, B=0xEF)
        let bgra = [0x56, 0x34, 0x12, 0xFF, 0xEF, 0xCD, 0xAB, 0xFF];
        assert!(convert_software_frame(
            &mut fb,
            &bgra,
            8,
            1,
            K_COLOR_TYPE_BGRA_8888
        ));
        assert_eq!(fb.width, 2);
        assert_eq!(fb.height, 1);
        assert_eq!(fb.pixels, vec![0x0012_3456, 0x00AB_CDEF]);

        // Same pixels in RGBA
        let rgba = [0x12, 0x34, 0x56, 0xFF, 0xAB, 0xCD, 0xEF, 0xFF];
        assert!(convert_software_frame(
            &mut fb,
            &rgba,
            8,
            1,
            K_COLOR_TYPE_RGBA_8888
        ));
        assert_eq!(fb.pixels, vec![0x0012_3456, 0x00AB_CDEF]);
    }

    #[test]
    fn visibility_waits_for_a_presented_frame_and_honors_hide() {
        let mut state = Visibility::default();
        assert!(!state.needs_reveal(true));
        state.requested = true;
        assert!(!state.needs_reveal(false));
        assert!(state.needs_reveal(true));
        state.shown = true;
        assert!(!state.needs_reveal(true));
        state = Visibility::default();
        assert!(!state.needs_reveal(true));
    }

    #[test]
    fn overlay_keeps_alpha_and_preserves_channel_order() {
        let mut fb = FrameBuffer {
            alpha: true,
            ..Default::default()
        };
        for (format, bytes) in [
            (K_COLOR_TYPE_RGBA_8888, [0x11, 0x22, 0x33, 0x80, 0, 0, 0, 0]),
            (K_COLOR_TYPE_BGRA_8888, [0x33, 0x22, 0x11, 0x80, 0, 0, 0, 0]),
        ] {
            assert!(convert_software_frame(&mut fb, &bytes, 8, 1, format));
            assert_eq!(fb.pixels, vec![0x8011_2233, 0]);
        }
    }

    #[test]
    fn scheduled_tasks_order_by_deadline_then_fifo_seq() {
        let base = Instant::now();
        let dummy = LynxTask {
            runner: std::ptr::null_mut(),
            task: 0,
        };
        let mut heap = BinaryHeap::new();
        heap.push(Reverse(ScheduledTask {
            deadline: base + Duration::from_millis(20),
            seq: 1,
            kind: TaskKind::GlobalUi(dummy),
        }));
        heap.push(Reverse(ScheduledTask {
            deadline: base + Duration::from_millis(10),
            seq: 3,
            kind: TaskKind::GlobalUi(dummy),
        }));
        heap.push(Reverse(ScheduledTask {
            deadline: base + Duration::from_millis(10),
            seq: 2,
            kind: TaskKind::GlobalUi(dummy),
        }));

        let order: Vec<u64> = std::iter::from_fn(|| heap.pop().map(|Reverse(t)| t.seq)).collect();
        assert_eq!(order, vec![2, 3, 1]);
    }

    #[test]
    fn maps_common_keys_and_cursors() {
        assert_eq!(
            map_physical_key(PhysicalKey::Code(KeyCode::KeyA)),
            0x0007_0004
        );
        assert_eq!(
            map_physical_key(PhysicalKey::Code(KeyCode::Enter)),
            0x0007_0028
        );
        assert_eq!(
            map_logical_key(&Key::Named(NamedKey::Enter)),
            0x0001_0000_000d
        );
        assert_eq!(map_logical_key(&Key::Character("a".into())), 'a' as u64);
        assert_eq!(map_cursor_icon(7), CursorIcon::Pointer);
        assert_eq!(map_cursor_icon(13), CursorIcon::Text);
    }

    #[test]
    fn synthesized_key_events_mirror_insert_text() {
        let text = CString::new("héllo").unwrap();
        let (down, up) = make_synthesized_key_events(text.as_ptr());

        assert_eq!(down.event_type, K_KEY_EVENT_TYPE_DOWN);
        assert_eq!(up.event_type, K_KEY_EVENT_TYPE_UP);
        // `kLogicalUnidentified` is `1 << 40 | 1`, NOT the `1 << 32 | 1` value used by other
        // logical keys.
        assert_eq!(down.physical, 0x0007_0004);
        assert_eq!(up.physical, 0x0007_0004);
        assert_eq!(down.logical, 0x0010_0000_0001);
        assert_eq!(up.logical, 0x0010_0000_0001);
        assert!(down.synthesized);
        assert!(up.synthesized);
        assert_eq!(down.character, text.as_ptr());
        assert!(up.character.is_null());
    }

    #[test]
    fn touch_pointer_events_map_phases_and_device() {
        let touch = Touch {
            device_id: DeviceId::dummy(),
            phase: TouchPhase::Started,
            location: PhysicalPosition::new(12.5, 34.5),
            force: None,
            id: 42,
        };
        let ev = make_touch_pointer_event(&touch);
        assert_eq!(ev.device_kind, K_POINTER_DEVICE_KIND_TOUCH);
        assert_eq!(ev.device_kind, 2);
        assert_eq!(ev.device, 42);
        assert_eq!(ev.x, 12.5);
        assert_eq!(ev.y, 34.5);
        assert_eq!(ev.phase, K_POINTER_PHASE_DOWN);
        assert_eq!(ev.buttons, 0);
        assert_eq!(ev.signal_kind, K_POINTER_SIGNAL_KIND_NONE);

        let mut moved = touch;
        moved.phase = TouchPhase::Moved;
        assert_eq!(make_touch_pointer_event(&moved).phase, K_POINTER_PHASE_MOVE);

        moved.phase = TouchPhase::Ended;
        assert_eq!(make_touch_pointer_event(&moved).phase, K_POINTER_PHASE_UP);

        moved.phase = TouchPhase::Cancelled;
        assert_eq!(
            make_touch_pointer_event(&moved).phase,
            K_POINTER_PHASE_CANCEL
        );
        assert_eq!(make_touch_pointer_event(&moved).phase, 0);
    }
}
