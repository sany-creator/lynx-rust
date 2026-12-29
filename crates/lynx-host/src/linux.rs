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
use wayland_client::Proxy;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalSize};
use winit::event::{
    ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, Touch, TouchPhase, WindowEvent,
};
use winit::event_loop::{
    ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy, OwnedDisplayHandle,
};
use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
use winit::platform::wayland::WindowAttributesExtWayland;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{CursorIcon, Window, WindowAttributes, WindowId, WindowLevel};

mod vsync;

use crate::{
    BoxedMountable, Host, HostApp, HostCapabilities, PlatformApp, WindowConfig, WindowPresentation,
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
const K_RENDERER_TYPE_GL_DIRECT: c_int = 2;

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
// produced by the Linux host today (stylus/trackpad have no winit source on Wayland/X11).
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

/// Logical pixels per discrete mouse wheel detent (aligned with Chromium / Clay desktop defaults).
const SCROLL_LINE_PIXELS: f64 = 100.0;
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
type WindowlessRequestRedrawFn = unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque) -> bool;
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

#[derive(Debug, PartialEq)]
pub(crate) enum Input {
    Window(crate::WindowInput),
    Delete,
    Left,
    Right,
    Home,
    End,
}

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
type OnSetCursorPositionFn = unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, c_int);
type OnSetEditableTransformFn = unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, *const f32);
type WindowlessBindShowTextInputFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, OnShowTextInputFn);
type WindowlessBindUpdateCaretPositionFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, OnUpdateCaretPositionFn);
type WindowlessBindSetCursorPositionFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, OnSetCursorPositionFn);
type WindowlessBindSetEditableTransformFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, OnSetEditableTransformFn);

type OnGlMakeCurrentFn = unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque) -> bool;
type OnGlClearCurrentFn = unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque) -> bool;
type OnGlPresentFn = unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque) -> bool;
type OnGlCreateFboFn = unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, c_int, c_int) -> u32;
type OnGlProcResolverFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, *const c_char) -> *mut c_void;
type WindowlessBindOnGlMakeCurrentFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, OnGlMakeCurrentFn);
type WindowlessBindOnGlClearCurrentFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, OnGlClearCurrentFn);
type WindowlessBindOnGlPresentFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, OnGlPresentFn);
type WindowlessBindOnGlCreateFboFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, OnGlCreateFboFn);
type WindowlessBindOnGlProcResolverFn =
    unsafe extern "C" fn(*mut LynxWindowlessRendererOpaque, OnGlProcResolverFn);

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
        pub fn lynx_windowless_renderer_request_redraw(
            renderer: *mut LynxWindowlessRendererOpaque,
        ) -> bool;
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
        pub fn lynx_windowless_renderer_bind_on_gl_make_current(
            renderer: *mut LynxWindowlessRendererOpaque,
            callback: OnGlMakeCurrentFn,
        );
        pub fn lynx_windowless_renderer_bind_on_gl_clear_current(
            renderer: *mut LynxWindowlessRendererOpaque,
            callback: OnGlClearCurrentFn,
        );
        pub fn lynx_windowless_renderer_bind_on_gl_present(
            renderer: *mut LynxWindowlessRendererOpaque,
            callback: OnGlPresentFn,
        );
        pub fn lynx_windowless_renderer_bind_on_gl_create_fbo(
            renderer: *mut LynxWindowlessRendererOpaque,
            callback: OnGlCreateFboFn,
        );
        pub fn lynx_windowless_renderer_bind_on_gl_proc_resolver(
            renderer: *mut LynxWindowlessRendererOpaque,
            callback: OnGlProcResolverFn,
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

fn monotonic_now_nanos() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let rc = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    if rc != 0 || ts.tv_sec < 0 || ts.tv_nsec < 0 {
        return 0;
    }
    (ts.tv_sec as u64)
        .saturating_mul(1_000_000_000)
        .saturating_add(ts.tv_nsec as u64)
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
    windowless_renderer_request_redraw: Option<WindowlessRequestRedrawFn>,
    windowless_renderer_get_user_data: WindowlessRendererGetUserDataFn,
    windowless_renderer_bind_on_software_present: WindowlessBindSoftwarePresentFn,
    windowless_renderer_bind_on_software_present_v2: Option<WindowlessBindSoftwarePresentV2Fn>,
    windowless_renderer_bind_on_gl_make_current: Option<WindowlessBindOnGlMakeCurrentFn>,
    windowless_renderer_bind_on_gl_clear_current: Option<WindowlessBindOnGlClearCurrentFn>,
    windowless_renderer_bind_on_gl_present: Option<WindowlessBindOnGlPresentFn>,
    windowless_renderer_bind_on_gl_create_fbo: Option<WindowlessBindOnGlCreateFboFn>,
    windowless_renderer_bind_on_gl_proc_resolver: Option<WindowlessBindOnGlProcResolverFn>,
    windowless_renderer_bind_on_post_task: WindowlessBindPostTaskFn,
    windowless_renderer_bind_activate_system_cursor: Option<WindowlessBindActivateCursorFn>,
    windowless_renderer_bind_get_clipboard_data: Option<WindowlessBindGetClipboardDataFn>,
    windowless_renderer_bind_set_clipboard_data: Option<WindowlessBindSetClipboardDataFn>,
    windowless_renderer_bind_show_text_input: Option<WindowlessBindShowTextInputFn>,
    windowless_renderer_bind_update_caret_position: Option<WindowlessBindUpdateCaretPositionFn>,
    windowless_renderer_bind_set_cursor_position: Option<WindowlessBindSetCursorPositionFn>,
    windowless_renderer_bind_set_editable_transform: Option<WindowlessBindSetEditableTransformFn>,
    windowless_renderer_run_task: WindowlessRunTaskFn,
    windowless_renderer_send_pointer_event: WindowlessSendPointerEventFn,
    windowless_renderer_send_key_event: WindowlessSendKeyEventFn,
    resource_fetcher: Option<crate::resource_fetcher::ResourceFetcherApi>,
}

// SAFETY: `LynxDylib` stores only process-lifetime `dlopen` handles and static function pointers.
unsafe impl Send for LynxDylib {}
unsafe impl Sync for LynxDylib {}

impl LynxDylib {
    unsafe fn load_symbol<T>(handle: *mut c_void, name: &str) -> Result<T, String> {
        let cname = CString::new(name).map_err(|e| e.to_string())?;
        let sym = unsafe { libc::dlsym(handle, cname.as_ptr()) };
        if sym.is_null() {
            return Err(format!("missing symbol `{name}` in liblynx.so"));
        }
        Ok(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&sym) })
    }

    unsafe fn try_load_symbol<T>(handle: *mut c_void, name: &str) -> Option<T> {
        let cname = CString::new(name).ok()?;
        let sym = unsafe { libc::dlsym(handle, cname.as_ptr()) };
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
                windowless_renderer_request_redraw: Some(
                    static_api::lynx_windowless_renderer_request_redraw,
                ),
                windowless_renderer_get_user_data:
                    static_api::lynx_windowless_renderer_get_user_data,
                windowless_renderer_bind_on_software_present:
                    static_api::lynx_windowless_renderer_bind_on_software_present,
                windowless_renderer_bind_on_software_present_v2: Some(
                    static_api::lynx_windowless_renderer_bind_on_software_present_v2,
                ),
                windowless_renderer_bind_on_gl_make_current: Some(
                    static_api::lynx_windowless_renderer_bind_on_gl_make_current,
                ),
                windowless_renderer_bind_on_gl_clear_current: Some(
                    static_api::lynx_windowless_renderer_bind_on_gl_clear_current,
                ),
                windowless_renderer_bind_on_gl_present: Some(
                    static_api::lynx_windowless_renderer_bind_on_gl_present,
                ),
                windowless_renderer_bind_on_gl_create_fbo: Some(
                    static_api::lynx_windowless_renderer_bind_on_gl_create_fbo,
                ),
                windowless_renderer_bind_on_gl_proc_resolver: Some(
                    static_api::lynx_windowless_renderer_bind_on_gl_proc_resolver,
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
            vsync::load_static();
            Ok(dylib)
        }
    }

    #[cfg(not(feature = "static-link"))]
    fn load_dynamic(explicit_path: Option<&Path>) -> Result<Self, String> {
        let candidates = dylib_candidates(explicit_path);
        let mut last_err = String::from("no liblynx.so candidate found");

        let mut loaded_handle = std::ptr::null_mut();
        for path in &candidates {
            let Some(path_str) = path.to_str() else {
                continue;
            };
            let Ok(cpath) = CString::new(path_str) else {
                continue;
            };
            let handle =
                unsafe { libc::dlopen(cpath.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL) };
            if !handle.is_null() {
                loaded_handle = handle;
                break;
            }
            let err_ptr = unsafe { libc::dlerror() };
            if !err_ptr.is_null() {
                last_err = unsafe { CStr::from_ptr(err_ptr) }
                    .to_string_lossy()
                    .into_owned();
            }
        }

        if loaded_handle.is_null() {
            return Err(format!(
                "failed to load liblynx.so (tried {:?}): {last_err}",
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
                windowless_renderer_request_redraw: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_request_redraw",
                ),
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
                windowless_renderer_bind_on_gl_make_current: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_bind_on_gl_make_current",
                ),
                windowless_renderer_bind_on_gl_clear_current: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_bind_on_gl_clear_current",
                ),
                windowless_renderer_bind_on_gl_present: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_bind_on_gl_present",
                ),
                windowless_renderer_bind_on_gl_create_fbo: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_bind_on_gl_create_fbo",
                ),
                windowless_renderer_bind_on_gl_proc_resolver: Self::try_load_symbol(
                    loaded_handle,
                    "lynx_windowless_renderer_bind_on_gl_proc_resolver",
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
            vsync::load(loaded_handle);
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
        let local = exe_dir.join("liblynx.so");
        if local.is_file() {
            out.push(local);
        }
        let lib = exe_dir.join("../lib/liblynx.so");
        if lib.is_file() {
            out.push(lib);
        }
        if let Some(found) = find_upwards(exe_dir, ".deps/lynx-sdk/current/linux/liblynx.so") {
            out.push(found);
        }
        if let Some(found) = find_upwards(exe_dir, "third_party/lynx/out/clay_linux/liblynx.so") {
            out.push(found);
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for rel in [
            ".deps/lynx-sdk/current/linux/liblynx.so",
            "third_party/lynx/out/clay_linux/liblynx.so",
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
    out.push(PathBuf::from("liblynx.so"));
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
        let data = exe_dir.join("../share/lynx/icudtl.dat");
        if data.is_file() {
            return Some(data);
        }
        if let Some(found) = find_upwards(exe_dir, ".deps/lynx-sdk/current/linux/icudtl.dat") {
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
            ".deps/lynx-sdk/current/linux/icudtl.dat",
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
pub(crate) enum LinuxEvent {
    Wake,
    Vsync(u64, vsync::Request),
    Redraw(u64),
    SetCursor(u64, CursorIcon),
    SetImeAllowed(u64, bool),
    SetImeCursorArea(u64, f32, f32, f32, f32),
    LayerShellDispatch,
}

enum HostCommand {
    Open {
        id: u64,
        config: Box<WindowConfig>,
        page: BoxedMountable,
    },
    Replace {
        id: u64,
        page: BoxedMountable,
    },
    Close {
        id: u64,
    },
    SetVisible {
        id: u64,
        visible: bool,
    },
    Resize {
        id: u64,
        width: f64,
        height: f64,
    },
}

struct GlobalUiTaskContext {
    main_thread_id: ThreadId,
    tasks: TaskQueue,
    proxy: EventLoopProxy<LinuxEvent>,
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
    let _ = ctx.proxy.send_event(LinuxEvent::Wake);
}

#[derive(Default)]
struct FrameBuffer {
    preserve_alpha: bool,
    width: usize,
    height: usize,
    pixels: Vec<u32>,
}

struct WindowShared {
    wayland_gl_window: Option<std::sync::Weak<Window>>,
    host_id: u64,
    closed: AtomicBool,
    tasks: TaskQueue,
    proxy: EventLoopProxy<LinuxEvent>,
    frame: Mutex<FrameBuffer>,
    clipboard_buf: Mutex<CString>,
    clipboard: Mutex<Option<arboard::Clipboard>>,
    egl: Option<Arc<crate::linux_egl::EglWindow>>,
    first_gl_frame_presented: AtomicBool,
    /// Serializes `eglSwapBuffers` against `wl_surface` unmap/reconfigure on `layer-shell`
    /// windows so Clay's raster thread cannot commit a buffer onto an unmapped layer surface.
    gl_present_allowed: Mutex<bool>,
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
    let _ = shared.proxy.send_event(LinuxEvent::Wake);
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
        if fb.preserve_alpha && !is_rgba && cfg!(target_endian = "little") {
            bytemuck::cast_slice_mut(dst_row).copy_from_slice(src_row);
            continue;
        }
        for (dst, px) in dst_row.iter_mut().zip(src_row.chunks_exact(4)) {
            let (r, b) = if is_rgba {
                (px[0], px[2])
            } else {
                (px[2], px[0])
            };
            let a = if fb.preserve_alpha { px[3] } else { 0 };
            *dst = u32::from_be_bytes([a, r, px[1], b]);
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
    let _ = shared.proxy.send_event(LinuxEvent::Redraw(shared.host_id));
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
    // Skia on Linux defaults to BGRA_8888 in the legacy callback.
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

// NOTE: the GL callbacks below must keep working even after `shared.closed` is set to true, because
// `lynx_view_release` -> `lynx_windowless_renderer_release` tears down `~GPUSurfaceGLSkia` (which
// calls `on_gl_make_current` / `on_gl_clear_current`) after the host has already marked the window
// closed. They gate only on the EGL window's presence and destroyed state.

unsafe extern "C" fn on_gl_make_current(renderer: *mut LynxWindowlessRendererOpaque) -> bool {
    let Some(shared) = shared_from_renderer(renderer) else {
        return false;
    };
    let Some(egl) = shared.egl.as_deref() else {
        return false;
    };
    egl.make_current()
}

unsafe extern "C" fn on_gl_clear_current(renderer: *mut LynxWindowlessRendererOpaque) -> bool {
    let Some(shared) = shared_from_renderer(renderer) else {
        return false;
    };
    let Some(egl) = shared.egl.as_deref() else {
        return false;
    };
    egl.clear_current()
}

unsafe extern "C" fn on_gl_present(renderer: *mut LynxWindowlessRendererOpaque) -> bool {
    let Some(shared) = shared_from_renderer(renderer) else {
        return false;
    };
    // Once the window is closed, stop presenting but report success so the engine keeps flowing.
    if shared.closed.load(Ordering::Acquire) {
        return true;
    }
    let Some(egl) = shared.egl.as_deref() else {
        return false;
    };
    let Ok(allowed) = shared.gl_present_allowed.lock() else {
        return true;
    };
    if !*allowed {
        return true;
    }
    // GL bypasses winit's normal redraw path. Arm wl_surface.frame before the
    // swap commits the surface, then ask winit to forward the callback.
    let window = shared
        .wayland_gl_window
        .as_ref()
        .and_then(std::sync::Weak::upgrade);
    if let Some(window) = &window {
        window.pre_present_notify();
    }
    let presented = egl.present();
    if presented && let Some(window) = window {
        window.request_redraw();
    }
    if presented && !shared.first_gl_frame_presented.swap(true, Ordering::AcqRel) {
        let _ = shared.proxy.send_event(LinuxEvent::Redraw(shared.host_id));
    }
    presented
}

unsafe extern "C" fn on_gl_create_fbo(
    renderer: *mut LynxWindowlessRendererOpaque,
    w: c_int,
    h: c_int,
) -> u32 {
    let Some(shared) = shared_from_renderer(renderer) else {
        return 0;
    };
    let Some(egl) = shared.egl.as_deref() else {
        return 0;
    };
    egl.create_fbo(w, h)
}

unsafe extern "C" fn on_gl_proc_resolver(
    renderer: *mut LynxWindowlessRendererOpaque,
    name: *const c_char,
) -> *mut c_void {
    let Some(shared) = shared_from_renderer(renderer) else {
        return std::ptr::null_mut();
    };
    let Some(egl) = shared.egl.as_deref() else {
        return std::ptr::null_mut();
    };
    egl.resolve_proc(name)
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
        .send_event(LinuxEvent::SetCursor(shared.host_id, icon));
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
        .send_event(LinuxEvent::SetImeAllowed(shared.host_id, show));
}

unsafe extern "C" fn on_update_caret_position(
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
    if ![x, y, width, height].into_iter().all(f32::is_finite) || x < 0.0 || y < 0.0 {
        return;
    }
    let _ = shared.proxy.send_event(LinuxEvent::SetImeCursorArea(
        shared.host_id,
        x,
        y,
        width,
        height,
    ));
}

unsafe extern "C" fn on_set_cursor_position(
    _renderer: *mut LynxWindowlessRendererOpaque,
    _position: c_int,
) {
    // Cursor position is not tracked on the Linux/Wayland host; keep the engine call well-defined.
}

unsafe extern "C" fn on_set_editable_transform(
    _renderer: *mut LynxWindowlessRendererOpaque,
    _transform: *const f32,
) {
    // Editable transform is not tracked on the Linux/Wayland host; keep the engine call well-defined.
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

struct MountedLynxView {
    shared: Arc<WindowShared>,
    windowless_renderer: *mut LynxWindowlessRendererOpaque,
    lynx_view: *mut LynxViewOpaque,
    host_token: u64,
    host: Host,
    clock: vsync::FrameClock,
    on_close: Option<Arc<dyn Fn() + Send + Sync>>,
    on_input: Option<Arc<dyn Fn(crate::WindowInput) + Send + Sync>>,
    text_requested: bool,
    handled_keys: std::collections::HashSet<PhysicalKey>,
    focused: bool,
    modifiers: winit::keyboard::ModifiersState,
    scale: f64,
    pointer_added: bool,
    cursor_pos: (f64, f64),
    pressed_buttons: i64,
    revealed: bool,
    desired_visible: bool,
    background_rgb: u32,
}

#[allow(clippy::too_many_arguments)]
fn create_windowless_host(
    dylib: &LynxDylib,
    window: Option<&Arc<Window>>,
    tasks: &TaskQueue,
    proxy: &EventLoopProxy<LinuxEvent>,
    id: u64,
    config: &WindowConfig,
    egl: Option<Arc<crate::linux_egl::EglWindow>>,
    logical_w: f64,
    logical_h: f64,
    scale: f64,
    page: BoxedMountable,
) -> Result<MountedLynxView, Error> {
    let api = unsafe { RendererApi::from_get_api(dylib.renderer_get_api) }?;
    let gl = egl.is_some();
    let shared = Arc::new(WindowShared {
        wayland_gl_window: window
            .filter(|w| {
                gl && w
                    .window_handle()
                    .is_ok_and(|h| matches!(h.as_raw(), RawWindowHandle::Wayland(_)))
            })
            .map(Arc::downgrade),
        host_id: id,
        closed: AtomicBool::new(false),
        tasks: Arc::clone(tasks),
        proxy: proxy.clone(),
        frame: Mutex::new(FrameBuffer {
            preserve_alpha: window.is_none(),
            ..Default::default()
        }),
        clipboard_buf: Mutex::new(CString::default()),
        clipboard: Mutex::new(None),
        egl,
        first_gl_frame_presented: AtomicBool::new(false),
        gl_present_allowed: Mutex::new(true),
    });

    let user_data = Arc::into_raw(Arc::clone(&shared)) as *mut c_void;
    let windowless_renderer = unsafe {
        (dylib.windowless_renderer_create_with_finalizer)(
            if gl {
                K_RENDERER_TYPE_GL_DIRECT
            } else {
                K_RENDERER_TYPE_SOFTWARE
            },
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
        if gl {
            // SAFETY (logical): `gl` is only true when `egl` was created, which requires all
            // five `bind_on_gl_*` symbols to be present, so these `expect`s never fire.
            (dylib
                .windowless_renderer_bind_on_gl_make_current
                .expect("bind_on_gl_make_current present"))(
                windowless_renderer,
                on_gl_make_current,
            );
            (dylib
                .windowless_renderer_bind_on_gl_clear_current
                .expect("bind_on_gl_clear_current present"))(
                windowless_renderer,
                on_gl_clear_current,
            );
            (dylib
                .windowless_renderer_bind_on_gl_present
                .expect("bind_on_gl_present present"))(
                windowless_renderer, on_gl_present
            );
            (dylib
                .windowless_renderer_bind_on_gl_create_fbo
                .expect("bind_on_gl_create_fbo present"))(
                windowless_renderer, on_gl_create_fbo
            );
            (dylib
                .windowless_renderer_bind_on_gl_proc_resolver
                .expect("bind_on_gl_proc_resolver present"))(
                windowless_renderer,
                on_gl_proc_resolver,
            );
        } else if let Some(bind_v2) = dylib.windowless_renderer_bind_on_software_present_v2 {
            bind_v2(windowless_renderer, on_software_present_v2);
        } else {
            (dylib.windowless_renderer_bind_on_software_present)(
                windowless_renderer,
                on_software_present,
            );
        }
        (dylib.windowless_renderer_bind_on_post_task)(windowless_renderer, on_renderer_post_task);
        if let Some(bind_cursor) = dylib.windowless_renderer_bind_activate_system_cursor {
            bind_cursor(windowless_renderer, on_activate_system_cursor);
        }
        if let Some(bind_get_clipboard) = dylib.windowless_renderer_bind_get_clipboard_data {
            bind_get_clipboard(windowless_renderer, on_get_clipboard_data);
        }
        if let Some(bind_set_clipboard) = dylib.windowless_renderer_bind_set_clipboard_data {
            bind_set_clipboard(windowless_renderer, on_set_clipboard_data);
        }
        if let Some(bind_show_text_input) = dylib.windowless_renderer_bind_show_text_input {
            bind_show_text_input(windowless_renderer, on_show_text_input);
        }
        if let Some(bind_update_caret) = dylib.windowless_renderer_bind_update_caret_position {
            bind_update_caret(windowless_renderer, on_update_caret_position);
        }
        if let Some(bind_cursor_pos) = dylib.windowless_renderer_bind_set_cursor_position {
            bind_cursor_pos(windowless_renderer, on_set_cursor_position);
        }
        if let Some(bind_editable_transform) = dylib.windowless_renderer_bind_set_editable_transform
        {
            bind_editable_transform(windowless_renderer, on_set_editable_transform);
        }
    }

    let builder = unsafe { (dylib.view_builder_create)() };
    if builder.is_null() {
        unsafe { (dylib.windowless_renderer_release)(windowless_renderer) };
        return Err(Error::new(
            Status::HostError,
            "lynx_view_builder_create failed",
        ));
    }

    if let Some(set_icu) = dylib.view_builder_set_icu_data_path
        && let Some(icu_path) = resolve_icu_data_path(config.icu_data_path.as_deref())
        && let Some(icu_str) = icu_path.to_str()
        && let Ok(c_icu) = CString::new(icu_str)
    {
        unsafe { set_icu(builder, c_icu.as_ptr()) };
    }

    let effective_bg = resolved_background_color(config.background_color, config.transparent);
    if let Some(bg) = effective_bg
        && let Some(set_bg) = dylib.view_builder_set_default_background_color
    {
        unsafe { set_bg(builder, bg) };
    }

    let x: f32 = 0.0;
    let y: f32 = 0.0;
    let w = logical_w as f32;
    let h = logical_h as f32;
    let s = scale as f32;
    unsafe {
        (dylib.view_builder_set_screen_size)(builder, &w, &h, &s);
        (dylib.view_builder_set_frame)(builder, &x, &y, &w, &h);
        (dylib.view_builder_set_windowless_renderer)(builder, windowless_renderer);
        (dylib.view_builder_set_enable_js_runtime)(builder, false);
    }

    vsync::attach(builder, id, proxy);
    let lynx_view = {
        // Attach the generic resource fetcher (http(s)://, file://, data:) for the lifetime
        // of `lynx_view_create`; the guard releases the host's initial refcount right after.
        let _attached_fetcher = dylib
            .resource_fetcher
            .and_then(|rf| rf.attach_to_builder(builder.cast()));
        unsafe { (dylib.view_create)(builder, std::ptr::null_mut()) }
    };
    unsafe { (dylib.view_builder_release)(builder) };
    if lynx_view.is_null() {
        unsafe { (dylib.windowless_renderer_release)(windowless_renderer) };
        return Err(Error::new(Status::HostError, "lynx_view_create failed"));
    }

    let host_token = unsafe { (dylib.view_register_native_renderer_host)(lynx_view) };
    let Some(host_id_token) = HostId::new(host_token) else {
        unsafe {
            (dylib.view_release)(lynx_view);
            (dylib.windowless_renderer_release)(windowless_renderer);
        }
        return Err(Error::new(
            Status::HostError,
            "lynx_view_register_native_renderer_host failed",
        ));
    };

    let mut host = Host::from_api(api, host_id_token);
    if let Err(err) = host.mount_erased(page) {
        drop(host);
        unsafe {
            let _ = (dylib.view_unregister_native_renderer_host)(lynx_view, host_token);
            (dylib.view_release)(lynx_view);
            (dylib.windowless_renderer_release)(windowless_renderer);
        }
        return Err(err);
    }

    Ok(MountedLynxView {
        shared,
        windowless_renderer,
        lynx_view,
        host_token,
        host,
        clock: vsync::FrameClock::new(config.target_fps),
        on_close: config.on_close.clone(),
        on_input: config.on_input.clone(),
        text_requested: false,
        handled_keys: Default::default(),
        focused: false,
        modifiers: Default::default(),
        scale,
        pointer_added: false,
        cursor_pos: (0.0, 0.0),
        pressed_buttons: 0,
        revealed: false,
        desired_visible: true,
        background_rgb: effective_bg.unwrap_or(0xFFFF_FFFF) & 0x00FF_FFFF,
    })
}

struct LinuxWindow {
    view: MountedLynxView,
    backend: WindowBackend,
}

/// Native window resources and the initial metrics supplied to LynxEngine.
struct PreparedWindow {
    egl: Option<Arc<crate::linux_egl::EglWindow>>,
    backend: WindowBackend,
    logical_size: LogicalSize<f64>,
    scale: f64,
}

enum WindowBackend {
    Winit(WinitWindow),
    LayerShell(Box<LayerShellWindow>),
}

impl LinuxWindow {
    fn winit(&self) -> Option<&WinitWindow> {
        match &self.backend {
            WindowBackend::Winit(window) => Some(window),
            WindowBackend::LayerShell(_) => None,
        }
    }

    fn teardown(
        self,
        dylib: &LynxDylib,
        mut session: Option<&mut crate::linux_layer_shell::LayerShellSession>,
    ) {
        let view = self.view;
        view.shared.closed.store(true, Ordering::Release);
        // Clear the root while Clay's ShadowNodeOwner and the native surface are alive.
        drop(view.host);
        unsafe {
            let _ = (dylib.view_unregister_native_renderer_host)(view.lynx_view, view.host_token);
            (dylib.view_release)(view.lynx_view);
            (dylib.windowless_renderer_release)(view.windowless_renderer);
        }
        if let Some(egl) = view.shared.egl.as_deref() {
            egl.destroy();
        }
        match self.backend {
            WindowBackend::Winit(win) => {
                drop(win.surface);
                drop(win.window);
            }
            WindowBackend::LayerShell(layer) => {
                if let Some(session) = session.as_deref_mut() {
                    session
                        .remove_surface_state(view.shared.host_id, &layer.surface.wl_surface.id());
                }
                layer.surface.destroy();
                for (_, old) in layer.retired_surfaces {
                    old.destroy();
                }
                if let Some(session) = session {
                    session.flush();
                }
            }
        }
        if let Some(on_close) = view.on_close {
            on_close();
        }
    }
}

fn update_mouse_buttons(buttons: &mut i64, mask: i64, pressed: bool) -> c_int {
    let previous = *buttons;
    if pressed {
        *buttons |= mask;
    } else {
        *buttons &= !mask;
    }
    // Clay models a multi-button drag as one down/up pair.
    match (previous, *buttons) {
        (_, 0) => K_POINTER_PHASE_UP,
        (0, _) => K_POINTER_PHASE_DOWN,
        _ => K_POINTER_PHASE_MOVE,
    }
}

impl MountedLynxView {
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
        self.send_pointer(dylib, ev);
    }

    fn send_pointer(&self, dylib: &LynxDylib, mut ev: LynxPointerEvent) {
        if self.windowless_renderer.is_null() {
            return;
        }
        unsafe {
            (dylib.windowless_renderer_send_pointer_event)(self.windowless_renderer, &mut ev)
        };
    }

    fn update_metrics(&self, dylib: &LynxDylib, logical_w: f64, logical_h: f64) {
        if self.lynx_view.is_null() || logical_w <= 0.0 || logical_h <= 0.0 {
            return;
        }
        let s = self.scale;
        let phys_w = (logical_w * s).round().max(1.0) as u32;
        let phys_h = (logical_h * s).round().max(1.0) as u32;
        if let Some(egl) = self.shared.egl.as_deref() {
            egl.set_pending_size(phys_w, phys_h);
        }
        let x: f32 = 0.0;
        let y: f32 = 0.0;
        let lw = logical_w as f32;
        let lh = logical_h as f32;
        let sf = s as f32;
        unsafe {
            (dylib.view_update_screen_metrics_v2)(self.lynx_view, lw, lh, sf);
            (dylib.view_set_frame)(self.lynx_view, &x, &y, &lw, &lh);
        }
    }

    fn frame_ready(&self) -> bool {
        if self.shared.egl.is_some() {
            return self.shared.first_gl_frame_presented.load(Ordering::Acquire);
        }
        self.shared.frame.lock().is_ok_and(|fb| {
            fb.width > 0 && fb.height > 0 && fb.pixels.len() >= fb.width * fb.height
        })
    }

    fn pointer_left(&mut self, dylib: &LynxDylib) {
        if self.pointer_added && self.pressed_buttons == 0 {
            self.pointer_added = false;
            self.send_pointer(dylib, self.make_pointer_event(K_POINTER_PHASE_REMOVE));
        }
    }

    fn pointer_moved(&mut self, dylib: &LynxDylib, x: f64, y: f64) {
        self.cursor_pos = (x, y);
        self.ensure_pointer_added(dylib);
        self.send_pointer(dylib, self.make_pointer_event(self.motion_phase()));
    }

    fn motion_phase(&self) -> c_int {
        if self.pressed_buttons == 0 {
            K_POINTER_PHASE_HOVER
        } else {
            K_POINTER_PHASE_MOVE
        }
    }

    fn pointer_button(&mut self, dylib: &LynxDylib, mask: i64, pressed: bool) {
        if mask == 0 {
            return;
        }
        self.ensure_pointer_added(dylib);
        let phase = update_mouse_buttons(&mut self.pressed_buttons, mask, pressed);
        self.send_pointer(dylib, self.make_pointer_event(phase));
    }

    /// Dispatches a Clay scroll pointer event using Clay's positive-down/right convention.
    fn scroll(&mut self, dylib: &LynxDylib, dx: f64, dy: f64, precise: bool) {
        self.ensure_pointer_added(dylib);
        let mut ev = self.make_pointer_event(self.motion_phase());
        ev.signal_kind = K_POINTER_SIGNAL_KIND_SCROLL;
        ev.scroll_delta_x = dx;
        ev.scroll_delta_y = dy;
        ev.is_precise_scroll = usize::from(precise);
        self.send_pointer(dylib, ev);
    }

    fn layer_key(&self, dylib: &LynxDylib, input: Input) {
        use crate::WindowInput;
        if self.text_requested {
            let renderer = self.windowless_renderer;
            match &input {
                Input::Window(WindowInput::Text(text)) => {
                    dispatch_synthesized_text(dylib, renderer, text)
                }
                Input::Window(WindowInput::Ctrl('v')) => {
                    let text = read_clipboard_text(&self.shared);
                    if !text.is_empty() {
                        dispatch_synthesized_text(dylib, renderer, &text);
                    }
                }
                _ => {
                    if let Some((physical, logical)) = input.editing_key() {
                        let (mut down, mut up) = make_synthesized_key_events(std::ptr::null());
                        for key in [&mut down, &mut up] {
                            key.physical = map_physical_key(PhysicalKey::Code(physical));
                            key.logical = map_logical_key(&Key::Named(logical));
                            unsafe { (dylib.windowless_renderer_send_key_event)(renderer, key) };
                        }
                    }
                }
            }
        }
        if let Input::Window(event) = input
            && let Some(callback) = &self.on_input
        {
            callback(event);
        }
    }

    fn handle_layer_input(
        &mut self,
        dylib: &LynxDylib,
        input: crate::linux_layer_shell::LayerShellInput,
    ) {
        use crate::linux_layer_shell::LayerShellInput;
        match input {
            LayerShellInput::Keyboard { event, .. } => {
                self.layer_key(dylib, event);
            }
            LayerShellInput::Enter { x, y, .. } => {
                self.cursor_pos = (x * self.scale, y * self.scale);
                self.ensure_pointer_added(dylib);
            }
            LayerShellInput::Leave { .. } => self.pointer_left(dylib),
            LayerShellInput::Motion { x, y, .. } => {
                self.pointer_moved(dylib, x * self.scale, y * self.scale)
            }
            LayerShellInput::Button {
                button_mask,
                pressed,
                ..
            } => self.pointer_button(dylib, button_mask, pressed),
            LayerShellInput::Scroll {
                dx, dy, precise, ..
            } => {
                if dy != 0.0
                    && let Some(callback) = &self.on_input
                {
                    callback(crate::WindowInput::Scroll(dy));
                }
                let clay_scale = if precise {
                    self.scale
                } else {
                    self.scale
                        * (SCROLL_LINE_PIXELS
                            / crate::linux_layer_shell::WAYLAND_WHEEL_DETENT_UNITS)
                };
                self.scroll(dylib, dx * clay_scale, dy * clay_scale, precise)
            }
        }
    }
}

struct LayerShellWindow {
    surface: crate::linux_layer_shell::LayerSurfaceHandle,
    mapped: bool,
    needs_reconfigure: bool,
    namespace: String,
    anchor: crate::OverlayAnchor,
    focusable: bool,
    surface_detached: bool,
    retired_surfaces: Vec<(u64, wayland_client::protocol::wl_surface::WlSurface)>,
}

impl LayerShellWindow {
    fn redraw(
        &mut self,
        view: &mut MountedLynxView,
        session: Option<&mut crate::linux_layer_shell::LayerShellSession>,
    ) {
        if self.surface_detached || !view.frame_ready() {
            return;
        }
        if view.shared.egl.is_none() {
            if view.desired_visible
                && !self.needs_reconfigure
                && let Some(session) = session
                && let Ok(frame) = view.shared.frame.lock()
            {
                match session.present_software(
                    view.shared.host_id,
                    &self.surface,
                    &frame.pixels,
                    frame.width,
                    frame.height,
                ) {
                    Ok(true) => {
                        view.revealed = true;
                        self.mapped = true;
                    }
                    Ok(false) => {}
                    Err(err) => eprintln!("[lynx-host] overlay SHM present failed: {err}"),
                }
            }
            return;
        }
        if view.revealed {
            return;
        }
        view.revealed = true;
        if view.desired_visible {
            // In GL mode the first `eglSwapBuffers` already committed the initial frame.
            self.mapped = true;
        } else {
            if let Ok(mut allowed) = view.shared.gl_present_allowed.lock() {
                *allowed = false;
                self.surface.unmap();
                self.needs_reconfigure = true;
                self.mapped = false;
            }
            if let Some(session) = session {
                session.flush();
            }
        }
    }

    fn gc_retired_surfaces(&mut self, view: &MountedLynxView) {
        let Some(completed) = view
            .shared
            .egl
            .as_deref()
            .map(crate::linux_egl::EglWindow::rebind_completed_gen)
        else {
            return;
        };
        self.retired_surfaces.retain(|(rebind_gen, old)| {
            if *rebind_gen <= completed {
                old.destroy();
                false
            } else {
                true
            }
        });
    }

    fn recreate_surface_and_rebind(
        &mut self,
        view: &mut MountedLynxView,
        session: &mut crate::linux_layer_shell::LayerShellSession,
    ) -> Result<(), String> {
        if !session.has_outputs() {
            return Err("no active Wayland output".to_owned());
        }
        let host_id = view.shared.host_id;
        session.remove_surface_state(host_id, &self.surface.wl_surface.id());
        self.surface.layer_surface.destroy();

        let new_surface = session.create_surface(
            host_id,
            self.namespace.clone(),
            (self.surface.logical_width, self.surface.logical_height),
            self.anchor,
            self.focusable,
            view.text_requested,
        )?;
        let old_surface = std::mem::replace(&mut self.surface, new_surface);

        let scale = self.surface.scale.max(1) as f64;
        view.scale = scale;
        let phys_w = (self.surface.logical_width * scale).round().max(1.0) as u32;
        let phys_h = (self.surface.logical_height * scale).round().max(1.0) as u32;
        if let Some(egl) = view.shared.egl.as_deref() {
            let rebind_gen =
                egl.schedule_wayland_rebind(self.surface.wl_surface_ptr, phys_w, phys_h);
            self.retired_surfaces
                .push((rebind_gen, old_surface.wl_surface));
            self.gc_retired_surfaces(view);
        } else {
            old_surface.wl_surface.destroy();
        }
        self.surface_detached = false;
        self.needs_reconfigure = false;
        session.flush();
        Ok(())
    }

    fn resume_presentation(&mut self, view: &mut MountedLynxView, dylib: &LynxDylib) {
        if view.shared.egl.is_none() {
            view.update_metrics(
                dylib,
                self.surface.logical_width,
                self.surface.logical_height,
            );
            let _ = view
                .shared
                .proxy
                .send_event(LinuxEvent::Redraw(view.shared.host_id));
            return;
        }
        if let Ok(mut allowed) = view.shared.gl_present_allowed.lock() {
            *allowed = true;
        }
        view.revealed = true;
        self.mapped = true;
        view.update_metrics(
            dylib,
            self.surface.logical_width,
            self.surface.logical_height,
        );
        // A new wl_surface needs a buffer even if Clay skips unchanged metrics.
        if let Some(redraw) = dylib.windowless_renderer_request_redraw {
            // SAFETY: the mounted view owns the renderer on this platform thread.
            if !unsafe { redraw(view.windowless_renderer) } {
                eprintln!("[lynx-host] overlay redraw request rejected");
            }
        }
    }

    fn set_visible(
        &mut self,
        view: &mut MountedLynxView,
        dylib: &LynxDylib,
        session: Option<&mut crate::linux_layer_shell::LayerShellSession>,
        visible: bool,
    ) {
        view.desired_visible = visible;
        if self.surface_detached {
            // Output is temporarily absent; keep the window/process alive and honor
            // `desired_visible` as soon as a compositor output reappears.
            return;
        }
        if visible {
            if self.mapped {
                return;
            }
            if let Some(session) = session {
                // Recreate `zwlr_layer_surface_v1` with `output = None` on show so compositors
                // place the overlay on whichever monitor currently has input focus (instead of
                // staying pinned to the startup monitor).
                if let Err(err) = self.recreate_surface_and_rebind(view, session) {
                    eprintln!("[lynx-host] failed to recreate overlay surface on show: {err}");
                    return;
                }
            }
            self.resume_presentation(view, dylib);
        } else {
            let mut unmapped = false;
            if let Ok(mut allowed) = view.shared.gl_present_allowed.lock() {
                *allowed = false;
                if self.mapped
                    || (!self.needs_reconfigure
                        && view.shared.first_gl_frame_presented.load(Ordering::Acquire))
                {
                    self.surface.unmap();
                    self.needs_reconfigure = true;
                    self.mapped = false;
                    unmapped = true;
                }
            }
            view.revealed = true;
            if unmapped && let Some(session) = session {
                session.flush();
            }
        }
    }

    fn request_resize(
        &mut self,
        view: &mut MountedLynxView,
        dylib: &LynxDylib,
        width: f64,
        height: f64,
    ) {
        if self.surface_detached {
            self.surface.logical_width = width;
            self.surface.logical_height = height;
            return;
        }
        self.surface.set_size_and_commit(width, height);
        view.update_metrics(dylib, width, height);
    }

    fn apply_configure(
        &mut self,
        view: &mut MountedLynxView,
        dylib: &LynxDylib,
        width: u32,
        height: u32,
    ) {
        if width == 0 || height == 0 {
            return;
        }
        let lw = width as f64;
        let lh = height as f64;
        if (lw - self.surface.logical_width).abs() < f64::EPSILON
            && (lh - self.surface.logical_height).abs() < f64::EPSILON
        {
            return;
        }
        self.surface.logical_width = lw;
        self.surface.logical_height = lh;
        view.update_metrics(dylib, lw, lh);
    }

    fn apply_scale(&mut self, view: &mut MountedLynxView, dylib: &LynxDylib, factor: i32) {
        let next = factor.max(1);
        if next == self.surface.scale {
            return;
        }
        self.surface.set_buffer_scale(next);
        view.scale = next as f64;
        view.update_metrics(
            dylib,
            self.surface.logical_width,
            self.surface.logical_height,
        );
    }
}

struct WinitWindow {
    window: Arc<Window>,
    surface: Option<softbuffer::Surface<OwnedDisplayHandle, Arc<Window>>>,
}

fn gl_symbols_present(dylib: &LynxDylib) -> bool {
    dylib.windowless_renderer_bind_on_gl_make_current.is_some()
        && dylib.windowless_renderer_bind_on_gl_clear_current.is_some()
        && dylib.windowless_renderer_bind_on_gl_present.is_some()
        && dylib.windowless_renderer_bind_on_gl_create_fbo.is_some()
        && dylib.windowless_renderer_bind_on_gl_proc_resolver.is_some()
}

fn linux_capabilities(transparent_supported: bool, overlay_supported: bool) -> HostCapabilities {
    let mut caps = HostCapabilities::WINDOW
        .union(HostCapabilities::DIALOG)
        .union(HostCapabilities::SHEET)
        .union(HostCapabilities::MULTI_WINDOW);
    if transparent_supported {
        caps = caps.union(HostCapabilities::TRANSPARENT);
    }
    if overlay_supported {
        caps = caps
            .union(HostCapabilities::OVERLAY)
            .union(HostCapabilities::NON_ACTIVATING);
    }
    caps
}

fn resolved_background_color(background_color: Option<u32>, transparent: bool) -> Option<u32> {
    background_color.or(transparent.then_some(0x0000_0000))
}

fn should_reveal_first_frame(revealed: bool, desired_visible: bool, frame_ready: bool) -> bool {
    !revealed && desired_visible && frame_ready
}

impl WinitWindow {
    fn handle_resize(
        &self,
        view: &mut MountedLynxView,
        dylib: &LynxDylib,
        size: PhysicalSize<u32>,
        scale: f64,
    ) {
        if size.width == 0 || size.height == 0 {
            return;
        }
        view.scale = if scale > 0.0 { scale } else { 1.0 };
        let size = size.to_logical::<f64>(view.scale);
        view.update_metrics(dylib, size.width, size.height);
        self.window.request_redraw();
    }

    fn reveal_first_frame(&mut self, view: &mut MountedLynxView) {
        if !should_reveal_first_frame(view.revealed, view.desired_visible, view.frame_ready()) {
            return;
        }
        if self.surface.is_some() {
            // Present into the still-hidden window first so its backing surface already holds
            // the rendered frame when it is mapped, then map and present once more for
            // compositors that ignore presents to hidden surfaces.
            self.present_frame(view);
            self.window.set_visible(true);
            view.revealed = true;
            self.present_frame(view);
            self.window.request_redraw();
        } else {
            // GL mode: the first `eglSwapBuffers` has already submitted the frame.
            self.window.set_visible(true);
            view.revealed = true;
        }
    }

    fn set_visible(&mut self, view: &mut MountedLynxView, visible: bool) {
        view.desired_visible = visible;
        if visible {
            if view.revealed {
                if self.surface.is_some() {
                    self.present_frame(view);
                }
                self.window.set_visible(true);
                self.window.request_redraw();
            } else {
                // If the first frame is already ready, reveal immediately without flashing blank.
                self.reveal_first_frame(view);
            }
        } else {
            self.window.set_visible(false);
        }
    }

    fn present_frame(&mut self, view: &MountedLynxView) {
        // GL mode: Clay presents directly via `on_gl_present`, not through softbuffer.
        let Some(surface) = self.surface.as_mut() else {
            return;
        };
        let size = self.window.inner_size();
        let Some(surf_w) = NonZeroU32::new(size.width) else {
            return;
        };
        let Some(surf_h) = NonZeroU32::new(size.height) else {
            return;
        };
        if let Err(err) = surface.resize(surf_w, surf_h) {
            eprintln!("[lynx-host] softbuffer resize failed: {err}");
            return;
        }
        let Ok(mut buffer) = surface.buffer_mut() else {
            return;
        };
        let dst_w = size.width as usize;
        let dst_h = size.height as usize;

        if let Ok(fb) = view.shared.frame.lock() {
            if fb.width > 0 && fb.height > 0 && fb.pixels.len() >= fb.width * fb.height {
                if fb.width == dst_w && fb.height == dst_h {
                    buffer[..dst_w * dst_h].copy_from_slice(&fb.pixels[..dst_w * dst_h]);
                } else {
                    buffer.fill(view.background_rgb);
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
                buffer.fill(view.background_rgb);
            }
        }
        self.window.pre_present_notify();
        if let Err(err) = buffer.present() {
            eprintln!("[lynx-host] softbuffer present failed: {err}");
        }
    }
}

struct LinuxPlatformApp {
    proxy: EventLoopProxy<LinuxEvent>,
    commands: Arc<Mutex<VecDeque<HostCommand>>>,
    transparent_supported: bool,
    overlay_supported: bool,
}

impl PlatformApp for LinuxPlatformApp {
    fn capabilities(&self) -> HostCapabilities {
        linux_capabilities(self.transparent_supported, self.overlay_supported)
    }

    fn open(&self, id: u64, config: WindowConfig, page: BoxedMountable) -> Result<(), Error> {
        if let Ok(mut queue) = self.commands.lock() {
            queue.push_back(HostCommand::Open {
                id,
                config: Box::new(config),
                page,
            });
        }
        let _ = self.proxy.send_event(LinuxEvent::Wake);
        Ok(())
    }

    fn replace(&self, id: u64, page: BoxedMountable) -> Result<(), Error> {
        if let Ok(mut queue) = self.commands.lock() {
            queue.push_back(HostCommand::Replace { id, page });
        }
        let _ = self.proxy.send_event(LinuxEvent::Wake);
        Ok(())
    }

    fn close(&self, id: u64) {
        if let Ok(mut queue) = self.commands.lock() {
            queue.push_back(HostCommand::Close { id });
        }
        let _ = self.proxy.send_event(LinuxEvent::Wake);
    }

    fn set_visible(&self, id: u64, visible: bool) -> Result<(), Error> {
        if let Ok(mut queue) = self.commands.lock() {
            queue.push_back(HostCommand::SetVisible { id, visible });
        }
        let _ = self.proxy.send_event(LinuxEvent::Wake);
        Ok(())
    }

    fn resize(&self, id: u64, width: f64, height: f64) -> Result<(), Error> {
        if let Ok(mut queue) = self.commands.lock() {
            queue.push_back(HostCommand::Resize { id, width, height });
        }
        let _ = self.proxy.send_event(LinuxEvent::Wake);
        Ok(())
    }
}

type StartupFn = Box<dyn FnOnce(&HostApp)>;

struct LinuxDesktopApp {
    dylib: LynxDylib,
    host_app: HostApp,
    startup: Option<StartupFn>,
    startup_completed: bool,
    proxy: EventLoopProxy<LinuxEvent>,
    commands: Arc<Mutex<VecDeque<HostCommand>>>,
    tasks: TaskQueue,
    softbuffer_ctx: Option<softbuffer::Context<OwnedDisplayHandle>>,
    windows: HashMap<u64, LinuxWindow>,
    layer_shell: Option<crate::linux_layer_shell::LayerShellSession>,
    winit_to_host: HashMap<WindowId, u64>,
    last_focused_host_id: Option<u64>,
    new_windows: Vec<Arc<Window>>,
    exit_code: i32,
}

fn select_egl(
    dylib: &LynxDylib,
    create: impl FnOnce() -> Result<crate::linux_egl::EglWindow, String>,
) -> Option<Arc<crate::linux_egl::EglWindow>> {
    use crate::linux_egl::{RendererMode, configured_renderer_mode};
    let mode = configured_renderer_mode();
    if mode == RendererMode::ForceSoftware || !gl_symbols_present(dylib) {
        return None;
    }
    match create() {
        Ok(egl) => Some(Arc::new(egl)),
        Err(err) => {
            if mode == RendererMode::PreferGl {
                eprintln!("[lynx-host] EGL init failed, falling back to software: {err}");
            }
            None
        }
    }
}

impl LinuxDesktopApp {
    fn prepare_layer_shell(
        &mut self,
        id: u64,
        config: &WindowConfig,
        anchor: crate::OverlayAnchor,
    ) -> Result<PreparedWindow, Error> {
        if self.layer_shell.is_none() {
            let session = crate::linux_layer_shell::LayerShellSession::connect(self.proxy.clone())
                .map_err(|err| Error::new(Status::HostError, err))?;
            self.layer_shell = Some(session);
        }
        let session = self.layer_shell.as_mut().expect("layer shell initialized");
        let namespace = wayland_app_id();
        let surface = session
            .create_surface(
                id,
                namespace.clone(),
                (config.width, config.height),
                anchor,
                config.focusable,
                false,
            )
            .map_err(|err| Error::new(Status::HostError, err))?;

        let scale = surface.scale.max(1) as f64;
        let phys_w = (surface.logical_width * scale).round().max(1.0) as u32;
        let phys_h = (surface.logical_height * scale).round().max(1.0) as u32;

        let egl = select_egl(&self.dylib, || {
            crate::linux_egl::EglWindow::from_wayland_handles(
                surface.wl_display_ptr,
                surface.wl_surface_ptr,
                phys_w,
                phys_h,
            )
        });
        if egl.is_none() && !session.has_shm() {
            session.remove_surface_state(id, &surface.wl_surface.id());
            surface.destroy();
            session.flush();
            return Err(Error::new(Status::HostError, "overlay needs EGL or wl_shm"));
        }
        let logical_size = LogicalSize::new(surface.logical_width, surface.logical_height);
        let layer = LayerShellWindow {
            surface,
            mapped: false,
            needs_reconfigure: false,
            namespace,
            anchor,
            focusable: config.focusable,
            surface_detached: false,
            retired_surfaces: Vec::new(),
        };
        Ok(PreparedWindow {
            egl,
            backend: WindowBackend::LayerShell(Box::new(layer)),
            logical_size,
            scale,
        })
    }

    fn open_window(
        &mut self,
        event_loop: &ActiveEventLoop,
        id: u64,
        config: WindowConfig,
        page: BoxedMountable,
    ) -> Result<(), Error> {
        let PreparedWindow {
            backend,
            egl,
            logical_size,
            scale,
        } = match config.presentation {
            WindowPresentation::Overlay(overlay) => {
                self.prepare_layer_shell(id, &config, overlay.anchor)?
            }
            _ => self.prepare_winit(event_loop, &config)?,
        };
        let window = match &backend {
            WindowBackend::Winit(win) => Some(&win.window),
            WindowBackend::LayerShell(_) => None,
        };
        let view = create_windowless_host(
            &self.dylib,
            window,
            &self.tasks,
            &self.proxy,
            id,
            &config,
            egl,
            logical_size.width,
            logical_size.height,
            scale,
            page,
        )
        .inspect_err(|_| {
            if let WindowBackend::LayerShell(layer) = &backend
                && let Some(session) = self.layer_shell.as_mut()
            {
                session.remove_surface_state(id, &layer.surface.wl_surface.id());
                layer.surface.destroy();
                session.flush();
            }
        })?;
        if let Some(window) = window {
            self.winit_to_host.insert(window.id(), id);
            if config.focusable {
                self.last_focused_host_id = Some(id);
            }
        }
        self.windows.insert(id, LinuxWindow { view, backend });
        Ok(())
    }

    fn prepare_winit(
        &mut self,
        event_loop: &ActiveEventLoop,
        config: &WindowConfig,
    ) -> Result<PreparedWindow, Error> {
        let mut attrs = WindowAttributes::default()
            .with_title(config.title.clone())
            .with_inner_size(LogicalSize::new(config.width, config.height))
            .with_visible(false)
            .with_decorations(config.decorations)
            .with_transparent(config.transparent)
            .with_active(config.focusable)
            .with_name(wayland_app_id(), "");

        match config.presentation {
            WindowPresentation::Overlay(_) => unreachable!("overlays use layer-shell"),
            WindowPresentation::Window => {
                attrs = attrs.with_resizable(config.resizable);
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
                format!("failed to create Linux window: {err}"),
            )
        })?);
        // Wayland may already have queued a scale/resize event during create_window.
        // Keep the window alive through winit's close pass even if mounting fails.
        self.new_windows.push(Arc::clone(&window));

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

        let egl = select_egl(&self.dylib, || {
            crate::linux_egl::EglWindow::new(
                &window,
                inner_size.width.max(1),
                inner_size.height.max(1),
            )
        });

        let surface = if egl.is_some() {
            None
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
            Some(
                softbuffer::Surface::new(ctx, Arc::clone(&window)).map_err(|err| {
                    Error::new(
                        Status::HostError,
                        format!("failed to create softbuffer surface: {err}"),
                    )
                })?,
            )
        };

        Ok(PreparedWindow {
            egl,
            backend: WindowBackend::Winit(WinitWindow { window, surface }),
            logical_size: LogicalSize::new(logical_w, logical_h),
            scale,
        })
    }

    fn sheet_position(&self, sheet_width: f64) -> Option<LogicalPosition<f64>> {
        let parent = self
            .last_focused_host_id
            .and_then(|id| self.windows.get(&id))
            .and_then(LinuxWindow::winit)
            .or_else(|| self.windows.values().find_map(LinuxWindow::winit))?;
        let scale = parent.window.scale_factor().max(1.0);
        let pos = parent.window.outer_position().ok()?;
        let size = parent.window.inner_size();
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
        if let Some(native) = win.winit() {
            self.winit_to_host.remove(&native.window.id());
            if self.last_focused_host_id == Some(id) {
                self.last_focused_host_id = self.winit_to_host.values().copied().max();
            }
        }
        win.teardown(&self.dylib, self.layer_shell.as_mut());
        if self.startup_completed && self.windows.is_empty() {
            event_loop.exit();
        }
    }

    fn teardown_all_windows(&mut self) {
        // Release overlays before their parent windows, newest first within each group.
        let mut windows: Vec<_> = self.windows.drain().collect();
        windows.sort_by_key(|(id, win)| (win.winit().is_some(), Reverse(*id)));
        self.winit_to_host.clear();
        for (_, win) in windows {
            win.teardown(&self.dylib, self.layer_shell.as_mut());
        }
        self.layer_shell.take();
    }

    fn dispatch_layer_shell(&mut self) {
        let Some(outcome) = self.layer_shell.as_mut().map(|s| s.dispatch()) else {
            return;
        };
        let dylib = self.dylib;
        for host_id in outcome.frames {
            if let Some(win) = self.windows.get_mut(&host_id) {
                win.view.clock.tick(true);
            }
        }

        for (id, factor) in outcome.scale_changes {
            if let Some(LinuxWindow {
                view,
                backend: WindowBackend::LayerShell(layer),
            }) = self.windows.get_mut(&id)
            {
                layer.apply_scale(view, &dylib, factor);
            }
        }
        for cfg in outcome.configures {
            if let Some(LinuxWindow {
                view,
                backend: WindowBackend::LayerShell(layer),
            }) = self.windows.get_mut(&cfg.host_id)
            {
                layer.apply_configure(view, &dylib, cfg.width, cfg.height);
            }
        }
        for input in outcome.inputs {
            let host_id = match input {
                crate::linux_layer_shell::LayerShellInput::Keyboard { host_id, .. }
                | crate::linux_layer_shell::LayerShellInput::Enter { host_id, .. }
                | crate::linux_layer_shell::LayerShellInput::Leave { host_id }
                | crate::linux_layer_shell::LayerShellInput::Motion { host_id, .. }
                | crate::linux_layer_shell::LayerShellInput::Button { host_id, .. }
                | crate::linux_layer_shell::LayerShellInput::Scroll { host_id, .. } => host_id,
            };
            if let Some(win) = self.windows.get_mut(&host_id) {
                win.view.handle_layer_input(&dylib, input);
            }
        }
        for host_id in outcome.closed {
            self.handle_layer_surface_closed(host_id);
        }
        if outcome.outputs_changed {
            let detached_ids: Vec<u64> = self
                .windows
                .iter()
                .filter_map(|(&id, w)| match &w.backend {
                    WindowBackend::LayerShell(layer) if layer.surface_detached => Some(id),
                    _ => None,
                })
                .collect();
            for host_id in detached_ids {
                self.try_reattach_layer_window(host_id);
            }
        }
    }

    fn handle_layer_surface_closed(&mut self, host_id: u64) {
        if let Some(LinuxWindow {
            view,
            backend: WindowBackend::LayerShell(win),
        }) = self.windows.get_mut(&host_id)
        {
            // Stop EGL swaps before tearing down the compositor-closed layer role, and keep the
            // process + view state alive so the overlay reattaches when an output returns.
            if let Ok(mut allowed) = view.shared.gl_present_allowed.lock() {
                *allowed = false;
            }
            win.surface_detached = true;
            win.mapped = false;
            win.needs_reconfigure = false;
        }
        self.try_reattach_layer_window(host_id);
    }

    fn try_reattach_layer_window(&mut self, host_id: u64) {
        let Some(session) = self.layer_shell.as_mut() else {
            return;
        };
        if !session.has_outputs() {
            return;
        }

        let Some(LinuxWindow {
            view,
            backend: WindowBackend::LayerShell(win),
        }) = self.windows.get_mut(&host_id)
        else {
            return;
        };
        if !win.surface_detached {
            return;
        }

        if let Err(err) = win.recreate_surface_and_rebind(view, session) {
            eprintln!("[lynx-host] deferred overlay reattach failed: {err}");
            return;
        }
        if view.desired_visible {
            win.resume_presentation(view, &self.dylib);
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
                HostCommand::Open { id, config, page } => {
                    if let Err(err) = self.open_window(event_loop, id, *config, page) {
                        eprintln!("[lynx-host] failed to open Linux window {id}: {err}");
                        if self.startup_completed && self.windows.is_empty() {
                            self.exit_code = 1;
                            event_loop.exit();
                        }
                    }
                }
                HostCommand::Replace { id, page } => {
                    if let Some(win) = self.windows.get_mut(&id)
                        && let Err(err) = win.view.host.mount_erased(page)
                    {
                        eprintln!("[lynx-host] failed to replace page in window {id}: {err}");
                    }
                }
                HostCommand::Close { id } => {
                    self.close_window(event_loop, id);
                }
                HostCommand::SetVisible { id, visible } => {
                    if let Some(LinuxWindow { view, backend }) = self.windows.get_mut(&id) {
                        match backend {
                            WindowBackend::Winit(win) => win.set_visible(view, visible),
                            WindowBackend::LayerShell(layer) => layer.set_visible(
                                view,
                                &self.dylib,
                                self.layer_shell.as_mut(),
                                visible,
                            ),
                        }
                    }
                }
                HostCommand::Resize { id, width, height } => {
                    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
                        continue;
                    }
                    if let Some(LinuxWindow { view, backend }) = self.windows.get_mut(&id) {
                        match backend {
                            WindowBackend::Winit(win) => {
                                let _ = win
                                    .window
                                    .request_inner_size(LogicalSize::new(width, height));
                            }
                            WindowBackend::LayerShell(layer) => {
                                layer.request_resize(view, &self.dylib, width, height);
                                if let Some(session) = self.layer_shell.as_ref() {
                                    session.flush();
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn pump_due_tasks(&mut self, event_loop: &ActiveEventLoop) {
        for win in self.windows.values_mut() {
            win.view.clock.tick(false);
        }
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
                    if let Some(win) = self.windows.get(&host_id) {
                        unsafe {
                            (self.dylib.windowless_renderer_run_task)(
                                win.view.windowless_renderer,
                                task,
                            )
                        };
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
            .and_then(|q| q.peek().map(|Reverse(t)| t.deadline))
            .into_iter()
            .chain(self.layer_shell.as_ref().and_then(|s| s.repeat_deadline()))
            .chain(
                self.windows
                    .values()
                    .filter_map(|w| w.view.clock.deadline()),
            )
            .min();
        match next_deadline {
            Some(deadline) => event_loop.set_control_flow(ControlFlow::WaitUntil(deadline)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }
}

impl ApplicationHandler<LinuxEvent> for LinuxDesktopApp {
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

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: LinuxEvent) {
        match event {
            LinuxEvent::Vsync(id, request) => {
                if let Some(LinuxWindow { view, backend }) = self.windows.get_mut(&id) {
                    let rate = match backend {
                        WindowBackend::Winit(win) => win
                            .window
                            .current_monitor()
                            .and_then(|m| m.refresh_rate_millihertz()),
                        WindowBackend::LayerShell(layer) => {
                            self.layer_shell.as_mut().and_then(|session| {
                                if view.desired_visible && !layer.surface_detached {
                                    session.request_frame(id, &layer.surface);
                                }
                                session.refresh_rate_millihertz(id)
                            })
                        }
                    };
                    view.clock.request(request, rate);
                }
            }
            LinuxEvent::Wake => {
                self.drain_commands(event_loop);
                self.pump_due_tasks(event_loop);
            }
            LinuxEvent::Redraw(host_id) => {
                if let Some(LinuxWindow { view, backend }) = self.windows.get_mut(&host_id) {
                    match backend {
                        WindowBackend::Winit(win) => {
                            if !view.revealed {
                                win.reveal_first_frame(view);
                            } else if view.desired_visible {
                                win.window.request_redraw();
                            }
                        }
                        WindowBackend::LayerShell(layer) => {
                            layer.redraw(view, self.layer_shell.as_mut());
                            self.dispatch_layer_shell();
                        }
                    }
                }
            }
            LinuxEvent::LayerShellDispatch => {
                self.dispatch_layer_shell();
                self.drain_commands(event_loop);
                self.pump_due_tasks(event_loop);
            }
            LinuxEvent::SetCursor(host_id, icon) => {
                if let Some(win) = self.windows.get(&host_id).and_then(LinuxWindow::winit) {
                    win.window.set_cursor(icon);
                }
            }
            LinuxEvent::SetImeAllowed(host_id, allowed) => {
                if let Some(win) = self.windows.get_mut(&host_id) {
                    win.view.text_requested = allowed;
                }
                if let Some(win) = self.windows.get(&host_id).and_then(LinuxWindow::winit) {
                    win.window.set_ime_allowed(allowed);
                } else if let Some(session) = self.layer_shell.as_mut()
                    && let Some((old_host, clear)) = session.request_text(host_id, allowed)
                    && let Some(callback) = self
                        .windows
                        .get(&old_host)
                        .and_then(|win| win.view.on_input.as_ref())
                {
                    callback(clear);
                }
            }
            LinuxEvent::SetImeCursorArea(host_id, x, y, width, height) => {
                let Some(window) = self.windows.get(&host_id) else {
                    return;
                };
                let logical = |v: f32| (v as f64 / window.view.scale).round() as i32;
                let rect = (
                    logical(x),
                    logical(y),
                    logical(width).max(1),
                    logical(height).max(1),
                );
                if let Some(win) = self.windows.get(&host_id).and_then(LinuxWindow::winit) {
                    win.window.set_ime_cursor_area(
                        LogicalPosition::new(rect.0, rect.1),
                        LogicalSize::new(rect.2, rect.3),
                    );
                } else if let Some(session) = self.layer_shell.as_mut() {
                    session.set_caret(host_id, rect);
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

        let Some(LinuxWindow {
            view,
            backend: WindowBackend::Winit(win),
        }) = self.windows.get_mut(&host_id)
        else {
            return;
        };
        let mut edited = false;
        if let Some(input) = window_input(&event, view.focused, view.modifiers) {
            if let crate::WindowInput::Text(text) = &input
                && (view.text_requested || matches!(event, WindowEvent::Ime(Ime::Commit(_))))
            {
                dispatch_synthesized_text(&dylib, view.windowless_renderer, text);
                edited = true;
            }
            if let Some(callback) = &view.on_input {
                callback(input);
            }
        }
        match event {
            WindowEvent::CloseRequested => {
                self.close_window(event_loop, host_id);
                return;
            }
            WindowEvent::Focused(true) => {
                view.focused = true;
                self.last_focused_host_id = Some(host_id);
            }
            WindowEvent::Focused(false) => {
                view.focused = false;
                view.handled_keys.clear();
                view.modifiers = Default::default();
            }
            WindowEvent::ModifiersChanged(modifiers) => view.modifiers = modifiers.state(),

            WindowEvent::Resized(size) => {
                win.handle_resize(view, &dylib, size, win.window.scale_factor())
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                win.handle_resize(view, &dylib, win.window.inner_size(), scale_factor)
            }
            WindowEvent::RedrawRequested if view.revealed => {
                view.clock.tick(true);
                win.present_frame(view);
            }
            WindowEvent::CursorEntered { .. } => view.ensure_pointer_added(&dylib),
            WindowEvent::CursorLeft { .. } => view.pointer_left(&dylib),
            WindowEvent::CursorMoved { position, .. } => {
                view.pointer_moved(&dylib, position.x, position.y)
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

                view.pointer_button(&dylib, mask, state == ElementState::Pressed);
            }
            WindowEvent::MouseWheel { delta, .. } => match delta {
                MouseScrollDelta::LineDelta(x, y) => view.scroll(
                    &dylib,
                    -(x as f64) * SCROLL_LINE_PIXELS * view.scale,
                    -(y as f64) * SCROLL_LINE_PIXELS * view.scale,
                    false,
                ),
                MouseScrollDelta::PixelDelta(pos) => view.scroll(&dylib, -pos.x, -pos.y, true),
            },
            WindowEvent::KeyboardInput { event, .. } => {
                let consumed = consume_editor_key(
                    &mut view.handled_keys,
                    event.physical_key,
                    event.state,
                    event.repeat,
                    edited,
                );
                if !consumed {
                    dispatch_key_event(&dylib, view.windowless_renderer, &event)
                }
            }
            WindowEvent::Touch(touch) => {
                view.send_pointer(&dylib, make_touch_pointer_event(&touch))
            }
            _ => {}
        }

        self.drain_commands(event_loop);
        self.pump_due_tasks(event_loop);
        self.update_control_flow(event_loop);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(session) = self.layer_shell.as_mut()
            && let Some((id, input)) = session.repeat_key(Instant::now())
            && let Some(win) = self.windows.get_mut(&id)
        {
            win.view.layer_key(&self.dylib, input);
        }
        self.new_windows.clear();
        self.drain_commands(event_loop);
        self.pump_due_tasks(event_loop);
        self.update_control_flow(event_loop);
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.new_windows.clear();
        self.teardown_all_windows();
    }
}

// Pair each release with the recipient of the original press, even when
// the active editor or the modifier state changes during repeat.
fn consume_editor_key(
    keys: &mut std::collections::HashSet<PhysicalKey>,
    key: PhysicalKey,
    state: ElementState,
    repeat: bool,
    edited: bool,
) -> bool {
    match state {
        ElementState::Released => keys.remove(&key),
        ElementState::Pressed if repeat => edited || keys.contains(&key),
        ElementState::Pressed => {
            if edited {
                keys.insert(key);
            } else {
                keys.remove(&key);
            }
            edited
        }
    }
}

impl Input {
    fn editing_key(&self) -> Option<(KeyCode, NamedKey)> {
        match self {
            Self::Window(crate::WindowInput::Backspace) => {
                Some((KeyCode::Backspace, NamedKey::Backspace))
            }
            Self::Delete => Some((KeyCode::Delete, NamedKey::Delete)),
            Self::Left => Some((KeyCode::ArrowLeft, NamedKey::ArrowLeft)),
            Self::Right => Some((KeyCode::ArrowRight, NamedKey::ArrowRight)),
            Self::Home => Some((KeyCode::Home, NamedKey::Home)),
            Self::End => Some((KeyCode::End, NamedKey::End)),
            _ => None,
        }
    }
}

fn window_input(
    event: &WindowEvent,
    focused: bool,
    modifiers: winit::keyboard::ModifiersState,
) -> Option<crate::WindowInput> {
    use crate::WindowInput::*;
    match event {
        WindowEvent::Focused(false) if focused => Some(FocusLost),
        WindowEvent::MouseWheel { delta, .. } => {
            let y = match delta {
                MouseScrollDelta::LineDelta(_, y) => f64::from(*y) * 10.0,
                MouseScrollDelta::PixelDelta(pos) => pos.y,
            };
            (y != 0.0).then_some(Scroll(-y))
        }
        WindowEvent::Ime(Ime::Commit(s)) if !s.is_empty() => Some(Text(s.clone())),
        WindowEvent::Ime(Ime::Preedit(s, _)) => Some(Preedit(s.clone())),
        WindowEvent::Ime(Ime::Disabled) => Some(Preedit(String::new())),
        WindowEvent::KeyboardInput {
            event,
            is_synthetic: false,
            ..
        } if event.state == ElementState::Pressed => match event.logical_key {
            Key::Character(ref s) if modifiers.control_key() => {
                if modifiers.alt_key() || modifiers.super_key() || modifiers.shift_key() {
                    return None;
                }
                s.chars()
                    .next()
                    .filter(char::is_ascii_alphabetic)
                    .map(|c| Ctrl(c.to_ascii_lowercase()))
            }
            Key::Named(NamedKey::Enter) if !event.repeat => Some(Enter),
            Key::Named(NamedKey::Escape) => Some(Escape),
            Key::Named(NamedKey::ArrowDown) => Some(Down),
            Key::Named(NamedKey::ArrowUp) => Some(Up),
            Key::Named(NamedKey::Backspace) => Some(Backspace),
            _ => event
                .text
                .as_ref()
                .filter(|s| !s.is_empty() && !s.contains(char::is_control))
                .map(|s| Text(s.to_string())),
        },
        _ => None,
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
    let Ok(c_text) = CString::new(text) else {
        return;
    };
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

fn app_id_from_exe_path(exe: Option<&Path>) -> String {
    exe.and_then(Path::file_stem)
        .map(|stem| stem.to_string_lossy().into_owned())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| "lynx-host".to_owned())
}

fn wayland_app_id() -> String {
    app_id_from_exe_path(std::env::current_exe().ok().as_deref())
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
    if let Some(preload) = unsafe {
        LynxDylib::try_load_symbol::<unsafe extern "C" fn()>(
            dylib._handle,
            "lynx_windowless_preload_fonts",
        )
    } {
        // The SDK is loaded for the process lifetime. First use in the view
        // waits for the same thread-safe static if initialization is in flight.
        let _ = std::thread::Builder::new()
            .name("lynx-fonts".into())
            .spawn(move || unsafe { preload() });
    }

    let event_loop = EventLoop::<LinuxEvent>::with_user_event()
        .build()
        .unwrap_or_else(|err| panic!("[lynx-host] failed to create Linux event loop: {err}"));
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

    let transparent_supported = gl_symbols_present(&dylib) && crate::linux_egl::is_available();
    let overlay_supported = crate::linux_layer_shell::probe_available(transparent_supported);
    let host_app = HostApp::new(Arc::new(LinuxPlatformApp {
        proxy: proxy.clone(),
        commands: Arc::clone(&commands),
        transparent_supported,
        overlay_supported,
    }));

    let mut app = LinuxDesktopApp {
        dylib,
        host_app,
        startup: Some(startup),
        startup_completed: false,
        proxy,
        commands,
        tasks,
        softbuffer_ctx: None,
        windows: HashMap::new(),
        layer_shell: None,
        winit_to_host: HashMap::new(),
        last_focused_host_id: None,
        new_windows: Vec::new(),
        exit_code: 0,
    };

    if let Err(err) = event_loop.run_app(&mut app) {
        panic!("[lynx-host] Linux event loop failed: {err}");
    }
    std::process::exit(app.exit_code);
}

#[cfg(test)]
mod tests {
    use super::*;

    use winit::dpi::PhysicalPosition;
    use winit::event::DeviceId;

    #[test]
    fn overlay_editing_keys_have_native_codes_and_preedit_is_observation_only() {
        use crate::WindowInput;
        for input in [
            Input::Window(WindowInput::Backspace),
            Input::Delete,
            Input::Left,
            Input::Right,
            Input::Home,
            Input::End,
        ] {
            let (physical, logical) = input.editing_key().unwrap();
            assert_ne!(map_physical_key(PhysicalKey::Code(physical)), 0);
            assert_ne!(
                map_logical_key(&Key::Named(logical)),
                K_LOGICAL_UNIDENTIFIED
            );
        }
        assert!(
            Input::Window(WindowInput::Preedit("ni".into()))
                .editing_key()
                .is_none()
        );
    }

    #[test]
    fn editor_consumes_only_matching_key_releases() {
        use ElementState::*;
        let mut keys = Default::default();
        let a = PhysicalKey::Code(KeyCode::KeyA);
        let b = PhysicalKey::Code(KeyCode::KeyB);
        assert!(consume_editor_key(&mut keys, a, Pressed, false, true));
        assert!(!consume_editor_key(&mut keys, b, Pressed, false, false));
        assert!(consume_editor_key(&mut keys, a, Pressed, true, false));
        assert!(!consume_editor_key(&mut keys, b, Released, false, false));
        assert!(consume_editor_key(&mut keys, a, Released, false, false));
        assert!(!consume_editor_key(&mut keys, a, Released, false, false));
    }

    #[test]
    fn multi_button_drag_ends_only_after_last_release() {
        let mut buttons = 0;
        let left = K_MOUSE_BUTTON_PRIMARY;
        let right = K_MOUSE_BUTTON_SECONDARY;
        assert_eq!(
            update_mouse_buttons(&mut buttons, left, true),
            K_POINTER_PHASE_DOWN
        );
        assert_eq!(
            update_mouse_buttons(&mut buttons, right, true),
            K_POINTER_PHASE_MOVE
        );
        assert_eq!(buttons, left | right);
        assert_eq!(
            update_mouse_buttons(&mut buttons, left, false),
            K_POINTER_PHASE_MOVE
        );
        assert_eq!(buttons, right);
        assert_eq!(
            update_mouse_buttons(&mut buttons, right, false),
            K_POINTER_PHASE_UP
        );
        assert_eq!(buttons, 0);
    }

    #[test]
    fn layer_shell_keeps_premultiplied_alpha_in_both_software_formats() {
        let mut fb = FrameBuffer {
            preserve_alpha: true,
            ..Default::default()
        };
        assert!(convert_software_frame(
            &mut fb,
            &[0, 0, 0, 0, 0x30, 0x20, 0x10, 0x80],
            4,
            2,
            K_COLOR_TYPE_BGRA_8888
        ));
        assert_eq!(fb.pixels, [0, 0x80102030]);
        assert!(convert_software_frame(
            &mut fb,
            &[0x10, 0x20, 0x30, 0x80],
            4,
            1,
            K_COLOR_TYPE_RGBA_8888
        ));
        assert_eq!(fb.pixels, [0x80102030]);
    }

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

    #[test]
    fn derives_wayland_app_id_from_exe_stem() {
        assert_eq!(
            app_id_from_exe_path(Some(Path::new("/usr/bin/lynx-demo"))),
            "lynx-demo"
        );
        assert_eq!(
            app_id_from_exe_path(Some(Path::new("lynx-host"))),
            "lynx-host"
        );
        assert_eq!(app_id_from_exe_path(Some(Path::new("."))), "lynx-host");
        assert_eq!(app_id_from_exe_path(None), "lynx-host");
    }

    #[test]
    fn linux_capabilities_reflect_egl_and_layer_shell() {
        let with_overlay = linux_capabilities(true, true);
        assert!(with_overlay.contains(HostCapabilities::WINDOW));
        assert!(with_overlay.contains(HostCapabilities::TRANSPARENT));
        assert!(with_overlay.contains(HostCapabilities::OVERLAY));
        assert!(with_overlay.contains(HostCapabilities::NON_ACTIVATING));

        let with_egl_only = linux_capabilities(true, false);
        assert!(with_egl_only.contains(HostCapabilities::WINDOW));
        assert!(with_egl_only.contains(HostCapabilities::TRANSPARENT));
        assert!(!with_egl_only.contains(HostCapabilities::OVERLAY));
        assert!(!with_egl_only.contains(HostCapabilities::NON_ACTIVATING));

        let software_only = linux_capabilities(false, false);
        assert!(software_only.contains(HostCapabilities::WINDOW));
        assert!(!software_only.contains(HostCapabilities::TRANSPARENT));
        assert!(!software_only.contains(HostCapabilities::OVERLAY));
        assert!(!software_only.contains(HostCapabilities::NON_ACTIVATING));

        let no_egl_with_layer_shell = linux_capabilities(false, true);
        assert!(no_egl_with_layer_shell.contains(HostCapabilities::OVERLAY));
        assert!(no_egl_with_layer_shell.contains(HostCapabilities::NON_ACTIVATING));
        assert!(!no_egl_with_layer_shell.contains(HostCapabilities::TRANSPARENT));
    }

    #[test]
    fn resolved_background_color_preserves_alpha_and_transparent_default() {
        assert_eq!(resolved_background_color(None, false), None);
        assert_eq!(resolved_background_color(None, true), Some(0x0000_0000));
        assert_eq!(
            resolved_background_color(Some(0x0000_0000), true),
            Some(0x0000_0000)
        );
        assert_eq!(
            resolved_background_color(Some(0x8011_2233), true),
            Some(0x8011_2233)
        );
        assert_eq!(
            resolved_background_color(Some(0xFF1C_191C), false),
            Some(0xFF1C_191C)
        );
    }

    #[test]
    fn first_frame_reveal_respects_desired_visibility_and_readiness() {
        assert!(!should_reveal_first_frame(false, true, false));
        assert!(!should_reveal_first_frame(false, false, true));
        assert!(should_reveal_first_frame(false, true, true));
        assert!(!should_reveal_first_frame(true, true, true));
    }
}
