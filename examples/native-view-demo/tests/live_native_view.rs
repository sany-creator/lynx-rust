//! Cross-platform headless E2E tests verifying `lynx-native-view` against the statically linked
//! LynxEngine archive on macOS, Linux, and Windows for both static Rust pages and dynamic
//! `wasm32` guests (`lynx-wasm`):
//! - lifecycle (`on_create`, `on_attach`, `on_layout_changed`, `on_properties_changed`,
//!   `on_destroy`, Rust `Drop`)
//! - backing surface acquisition & presentation (`IOSurface` pixel verification on macOS)
//! - real Clay pointer hit-testing forwarding to `NativeView::on_motion_event`
//! - custom DOM event dispatch (`press`) back into static and Wasm pages
//! - UI method invocation (`ping`) and structured reply round-trip from both static and Wasm pages
//!
//! Run directly with:
//! ```bash
//! cargo test -p lynx-native-view-demo --test live_native_view -- --nocapture
//! ```

#![cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]

use std::ffi::{CString, c_char, c_int, c_void};
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use std::sync::OnceLock;
use std::sync::{Arc, Condvar, Mutex, Once};
use std::time::{Duration, Instant};

use lynx_host::LynxViewBuilder;
use lynx_native_view::{
    MethodReply, MotionEvent, NativeValueMap, NativeView, NativeViewBuilderExt, NativeViewContext,
    NativeViewLayout, SurfaceBufferMode,
};
use lynx_native_view_demo::pad::{GradientPadView, PadTelemetry};
use lynx_renderer::{
    Context, Dispatcher, Error, Event, Handler, HostId, InvokeResult, ListenerFlags, Mountable,
    Renderer, RendererApi, Value,
};
use lynx_wasm::WasmApp;

#[cfg(target_os = "macos")]
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopDefaultMode: *const c_void;
    fn CFRunLoopRunInMode(
        mode: *const c_void,
        seconds: f64,
        return_after_source_handled: u8,
    ) -> i32;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct LynxTask {
    runner: *mut c_void,
    task: u64,
}
// SAFETY: `LynxTask` is an opaque handle passed from LynxEngine's post-task callbacks back to
// `lynx_windowless_*_run_*task` on the test's UI/platform thread.
unsafe impl Send for LynxTask {}

#[cfg(any(target_os = "linux", target_os = "windows"))]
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

const K_RENDERER_TYPE_SOFTWARE: c_int = 0;
const K_POINTER_PHASE_UP: c_int = 1;
const K_POINTER_PHASE_DOWN: c_int = 2;
const K_POINTER_PHASE_ADD: c_int = 4;
const K_POINTER_DEVICE_KIND_MOUSE: c_int = 1;

unsafe extern "C" {
    fn lynx_renderer_get_api() -> *const lynx_renderer::sys::LynxRendererApi;
    fn lynx_view_builder_create() -> *mut c_void;
    fn lynx_view_builder_release(builder: *mut c_void);
    fn lynx_view_builder_set_screen_size(
        builder: *mut c_void,
        width: *const f32,
        height: *const f32,
        scale: *const f32,
    );
    fn lynx_view_builder_set_frame(
        builder: *mut c_void,
        x: *const f32,
        y: *const f32,
        width: *const f32,
        height: *const f32,
    );
    fn lynx_view_builder_set_enable_js_runtime(builder: *mut c_void, enable: bool);
    fn lynx_view_builder_set_icu_data_path(builder: *mut c_void, icu_data_path: *const c_char);
    fn lynx_view_builder_set_windowless_renderer(builder: *mut c_void, renderer: *mut c_void);
    fn lynx_view_create(builder: *mut c_void, parent: *mut c_void) -> *mut c_void;
    fn lynx_view_release(view: *mut c_void);
    fn lynx_view_register_native_renderer_host(view: *mut c_void) -> u64;
    fn lynx_view_unregister_native_renderer_host(view: *mut c_void, host_token: u64) -> c_int;

    fn lynx_windowless_renderer_create_with_finalizer(
        renderer_type: c_int,
        user_data: *mut c_void,
        finalizer: Option<unsafe extern "C" fn(*mut c_void, *mut c_void)>,
    ) -> *mut c_void;
    fn lynx_windowless_renderer_get_user_data(renderer: *mut c_void) -> *mut c_void;
    fn lynx_windowless_renderer_bind_on_software_present_v2(
        renderer: *mut c_void,
        callback: unsafe extern "C" fn(*mut c_void, *const c_void, usize, usize, c_int) -> bool,
    );
    fn lynx_windowless_renderer_bind_on_post_task(
        renderer: *mut c_void,
        callback: unsafe extern "C" fn(*mut c_void, LynxTask, u64),
    );
    fn lynx_windowless_renderer_run_task(renderer: *mut c_void, task: LynxTask);
    fn lynx_windowless_renderer_send_pointer_event(
        renderer: *mut c_void,
        event: *const LynxPointerEvent,
    );
    fn lynx_windowless_renderer_release(renderer: *mut c_void);

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn lynx_windowless_set_global_ui_task_runner(
        config: *const LynxWindowlessUiTaskRunnerConfig,
    ) -> bool;
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn lynx_windowless_run_ui_task(task: LynxTask) -> bool;
}

#[cfg(target_os = "linux")]
fn monotonic_now_nanos() -> u64 {
    #[repr(C)]
    struct Timespec {
        tv_sec: i64,
        tv_nsec: i64,
    }
    const CLOCK_MONOTONIC: c_int = 1;
    unsafe extern "C" {
        fn clock_gettime(clk_id: c_int, tp: *mut Timespec) -> c_int;
    }
    let mut ts = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let rc = unsafe { clock_gettime(CLOCK_MONOTONIC, &mut ts) };
    if rc != 0 || ts.tv_sec < 0 || ts.tv_nsec < 0 {
        return 0;
    }
    (ts.tv_sec as u64)
        .saturating_mul(1_000_000_000)
        .saturating_add(ts.tv_nsec as u64)
}

#[cfg(target_os = "windows")]
fn monotonic_now_nanos() -> u64 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn QueryPerformanceCounter(lp_performance_count: *mut i64) -> i32;
        fn QueryPerformanceFrequency(lp_frequency: *mut i64) -> i32;
    }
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

#[cfg(any(target_os = "linux", target_os = "windows"))]
struct GlobalUiState {
    main_thread_id: std::thread::ThreadId,
    tasks: Mutex<Vec<(Instant, LynxTask)>>,
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
static GLOBAL_UI_STATE: OnceLock<&'static GlobalUiState> = OnceLock::new();

#[cfg(any(target_os = "linux", target_os = "windows"))]
unsafe extern "C" fn global_ui_runs_on_current_thread(user_data: *mut c_void) -> bool {
    if user_data.is_null() {
        return false;
    }
    let state = unsafe { &*user_data.cast::<GlobalUiState>() };
    std::thread::current().id() == state.main_thread_id
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
unsafe extern "C" fn global_ui_post_task(
    task: LynxTask,
    target_time_nanos: u64,
    user_data: *mut c_void,
) {
    if user_data.is_null() {
        return;
    }
    let state = unsafe { &*user_data.cast::<GlobalUiState>() };
    let now_ns = monotonic_now_nanos();
    let delay_ns = target_time_nanos.saturating_sub(now_ns);
    let due = Instant::now() + Duration::from_nanos(delay_ns);
    if let Ok(mut queue) = state.tasks.lock() {
        queue.push((due, task));
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn ensure_global_ui_task_runner() -> &'static GlobalUiState {
    GLOBAL_UI_STATE.get_or_init(|| {
        let state: &'static GlobalUiState = Box::leak(Box::new(GlobalUiState {
            main_thread_id: std::thread::current().id(),
            tasks: Mutex::new(Vec::new()),
        }));
        let cfg = LynxWindowlessUiTaskRunnerConfig {
            struct_size: std::mem::size_of::<LynxWindowlessUiTaskRunnerConfig>(),
            user_data: (state as *const GlobalUiState as *mut GlobalUiState).cast(),
            runs_on_current_thread_callback: global_ui_runs_on_current_thread,
            post_task_callback: global_ui_post_task,
        };
        let ok = unsafe { lynx_windowless_set_global_ui_task_runner(&cfg) };
        assert!(ok, "lynx_windowless_set_global_ui_task_runner failed");
        state
    })
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn drain_due_global_ui_tasks(state: &GlobalUiState) -> usize {
    let due: Vec<LynxTask> = {
        let mut queue = state.tasks.lock().unwrap();
        let now = Instant::now();
        let mut ready = Vec::new();
        let mut i = 0;
        while i < queue.len() {
            if queue[i].0 <= now {
                ready.push(queue.remove(i).1);
            } else {
                i += 1;
            }
        }
        ready
    };
    let count = due.len();
    for task in due {
        unsafe {
            let _ = lynx_windowless_run_ui_task(task);
        }
    }
    count
}

struct HeadlessState {
    frames: Mutex<usize>,
    tasks: Mutex<Vec<(Instant, LynxTask)>>,
    cv: Condvar,
}

unsafe extern "C" fn on_sw_present(
    wl: *mut c_void,
    pixels: *const c_void,
    width: usize,
    height: usize,
    _format: c_int,
) -> bool {
    let ud = unsafe { lynx_windowless_renderer_get_user_data(wl) };
    if ud.is_null() || pixels.is_null() || width == 0 || height == 0 {
        return false;
    }
    let state = unsafe { &*ud.cast::<HeadlessState>() };
    *state.frames.lock().unwrap() += 1;
    state.cv.notify_all();
    true
}

unsafe extern "C" fn on_post_task(wl: *mut c_void, task: LynxTask, delay_ns: u64) {
    let ud = unsafe { lynx_windowless_renderer_get_user_data(wl) };
    if ud.is_null() {
        return;
    }
    let state = unsafe { &*ud.cast::<HeadlessState>() };
    let due = Instant::now() + Duration::from_nanos(delay_ns);
    state.tasks.lock().unwrap().push((due, task));
    state.cv.notify_all();
}

unsafe extern "C" fn wl_finalizer(_wl: *mut c_void, ud: *mut c_void) {
    if !ud.is_null() {
        let _ = unsafe { Arc::from_raw(ud.cast::<HeadlessState>()) };
    }
}

fn static_sdk_slot() -> &'static str {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "macos-static"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "macos-x86_64-static"
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "linux-static"
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        "linux-arm64-static"
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "windows-static"
    }
}

fn find_icu_data_path() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("LYNX_ICU_DATA_PATH") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    if let Ok(static_lib) = std::env::var("LYNX_STATIC_LIB") {
        let p = PathBuf::from(static_lib);
        let candidate = if p.is_dir() {
            p.join("icudtl.dat")
        } else {
            p.parent()
                .map_or_else(PathBuf::new, |d| d.join("icudtl.dat"))
        };
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir.parent().and_then(Path::parent)?;
    let deps = repo_root.join(".deps/lynx-sdk");
    let slot = static_sdk_slot();
    if let Ok(tag) = std::env::var("LYNX_SDK_TAG") {
        let candidate = deps.join(tag).join(slot).join("icudtl.dat");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Ok(entries) = std::fs::read_dir(&deps) {
        for entry in entries.flatten() {
            let candidate = entry.path().join(slot).join("icudtl.dat");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

struct HeadlessInput<'a> {
    wl: *mut c_void,
    _marker: std::marker::PhantomData<&'a ()>,
}

impl HeadlessInput<'_> {
    fn click_physical(&self, x_px: f64, y_px: f64) {
        let make = |phase: c_int, buttons: i64, ts: usize| LynxPointerEvent {
            struct_size: std::mem::size_of::<LynxPointerEvent>(),
            phase,
            timestamp: ts,
            x: x_px,
            y: y_px,
            device: 1,
            signal_kind: 0,
            scroll_delta_x: 0.0,
            scroll_delta_y: 0.0,
            device_kind: K_POINTER_DEVICE_KIND_MOUSE,
            buttons,
            pan_x: 0.0,
            pan_y: 0.0,
            scale: 1.0,
            rotation: 0.0,
            is_precise_scroll: 0,
        };
        let add = make(K_POINTER_PHASE_ADD, 0, 1_000);
        let down = make(K_POINTER_PHASE_DOWN, 1, 2_000);
        let up = make(K_POINTER_PHASE_UP, 0, 3_000);
        unsafe {
            lynx_windowless_renderer_send_pointer_event(self.wl, &add);
            lynx_windowless_renderer_send_pointer_event(self.wl, &down);
            lynx_windowless_renderer_send_pointer_event(self.wl, &up);
        }
    }
}

fn run_headless_session<M, F>(
    configure: F,
    page: M,
    max_duration: Duration,
    mut on_tick: impl FnMut(usize, &HeadlessInput<'_>) -> bool,
) where
    M: Mountable,
    F: FnOnce(&mut LynxViewBuilder<'_>),
{
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    let global_ui = ensure_global_ui_task_runner();

    let state = Arc::new(HeadlessState {
        frames: Mutex::new(0),
        tasks: Mutex::new(Vec::new()),
        cv: Condvar::new(),
    });
    let wl = unsafe {
        lynx_windowless_renderer_create_with_finalizer(
            K_RENDERER_TYPE_SOFTWARE,
            Arc::into_raw(Arc::clone(&state)).cast_mut().cast(),
            Some(wl_finalizer),
        )
    };
    assert!(!wl.is_null(), "windowless renderer creation failed");
    unsafe {
        lynx_windowless_renderer_bind_on_software_present_v2(wl, on_sw_present);
        lynx_windowless_renderer_bind_on_post_task(wl, on_post_task);
    }

    let builder = unsafe { lynx_view_builder_create() };
    assert!(!builder.is_null(), "lynx_view_builder_create failed");
    let (x, y, w, h, s) = (0.0_f32, 0.0_f32, 480.0_f32, 400.0_f32, 2.0_f32);
    unsafe {
        lynx_view_builder_set_screen_size(builder, &w, &h, &s);
        lynx_view_builder_set_frame(builder, &x, &y, &w, &h);
        lynx_view_builder_set_enable_js_runtime(builder, false);
        if let Some(icu_path) = find_icu_data_path()
            && let Some(icu_str) = icu_path.to_str()
            && let Ok(c_icu) = CString::new(icu_str)
        {
            lynx_view_builder_set_icu_data_path(builder, c_icu.as_ptr());
        }
        lynx_view_builder_set_windowless_renderer(builder, wl);
    }

    let mut retained = Vec::new();
    {
        let mut handle = unsafe { LynxViewBuilder::from_raw_parts(builder, &mut retained) };
        configure(&mut handle);
    }

    let view = unsafe { lynx_view_create(builder, std::ptr::null_mut()) };
    unsafe { lynx_view_builder_release(builder) };
    assert!(!view.is_null(), "lynx_view_create failed");

    let token = unsafe { lynx_view_register_native_renderer_host(view) };
    let host_id = HostId::new(token).expect("valid host token");
    let api =
        unsafe { RendererApi::from_get_api(lynx_renderer_get_api) }.expect("valid renderer api");
    let renderer = page.mount(&api, host_id).expect("mount page");

    let input = HeadlessInput {
        wl,
        _marker: std::marker::PhantomData,
    };

    let deadline = Instant::now() + max_duration;
    let mut tick = 0usize;
    while Instant::now() < deadline {
        let mut ran = 0usize;

        #[cfg(any(target_os = "linux", target_os = "windows"))]
        {
            ran += drain_due_global_ui_tasks(global_ui);
        }

        let ready: Vec<LynxTask> = {
            let mut tasks = state.tasks.lock().unwrap();
            let now = Instant::now();
            let mut due = Vec::new();
            let mut i = 0;
            while i < tasks.len() {
                if tasks[i].0 <= now {
                    due.push(tasks.remove(i).1);
                } else {
                    i += 1;
                }
            }
            due
        };
        for task in ready {
            unsafe { lynx_windowless_renderer_run_task(wl, task) };
            ran += 1;
        }

        #[cfg(target_os = "macos")]
        unsafe {
            let wait_secs = if ran == 0 { 0.005 } else { 0.0 };
            CFRunLoopRunInMode(kCFRunLoopDefaultMode, wait_secs, 1);
        }

        if ran == 0 {
            let guard = state.tasks.lock().unwrap();
            let _ = state.cv.wait_timeout(guard, Duration::from_millis(5));
        }

        tick += 1;
        if on_tick(tick, &input) {
            break;
        }
    }

    eprintln!("[live_native_view] pump loop done ({tick} ticks); destroying renderer");
    renderer.destroy().expect("destroy renderer");
    eprintln!("[live_native_view] unregistering host and releasing view");
    unsafe {
        let _ = lynx_view_unregister_native_renderer_host(view, token);
        lynx_view_release(view);
        lynx_windowless_renderer_release(wl);
    }
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        let _ = drain_due_global_ui_tasks(global_ui);
    }
    drop(retained);
    eprintln!("[live_native_view] session teardown complete");
}

fn demo_wasm_bytes() -> Vec<u8> {
    static BUILD: Once = Once::new();

    let workspace_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root");
    let wasm_path =
        workspace_root.join("target/wasm32-unknown-unknown/release/lynx_native_view_demo.wasm");
    BUILD.call_once(|| {
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
        let status = Command::new(cargo)
            .current_dir(&workspace_root)
            .args([
                "build",
                "-p",
                "lynx-native-view-demo",
                "--lib",
                "--target",
                "wasm32-unknown-unknown",
                "--release",
            ])
            .status()
            .expect("failed to build native-view-demo wasm guest");
        assert!(
            status.success(),
            "building lynx-native-view-demo wasm guest failed"
        );
    });
    std::fs::read(&wasm_path).expect("read native-view-demo wasm bytes")
}

#[test]
fn static_and_wasm_pages_drive_custom_native_view_end_to_end() {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(30));
        eprintln!("[live_native_view] timed out after 30s");
        std::process::exit(1);
    });
    // Run both static and Wasm verification on one thread because Clay's UI/TASM runner
    // binds to the thread that creates the first windowless LynxView.
    verify_static_native_page();
    verify_wasm_guest_page();
}

struct TrackingPad {
    inner: GradientPadView,
    layout_slot: Arc<Mutex<Option<NativeViewLayout>>>,
}

impl NativeView for TrackingPad {
    fn is_surface_enabled(&self) -> bool {
        self.inner.is_surface_enabled()
    }
    fn surface_buffer_mode(&self) -> SurfaceBufferMode {
        self.inner.surface_buffer_mode()
    }
    fn on_create(&mut self, ctx: &NativeViewContext) -> bool {
        self.inner.on_create(ctx)
    }
    fn on_attach(&mut self, ctx: &NativeViewContext) {
        self.inner.on_attach(ctx);
    }
    fn on_detach(&mut self, ctx: &NativeViewContext) {
        self.inner.on_detach(ctx);
    }
    fn on_destroy(&mut self, ctx: &NativeViewContext) {
        self.inner.on_destroy(ctx);
    }
    fn on_layout_changed(&mut self, ctx: &NativeViewContext, layout: NativeViewLayout) {
        *self.layout_slot.lock().unwrap() = Some(layout);
        self.inner.on_layout_changed(ctx, layout);
    }
    fn on_properties_changed(
        &mut self,
        ctx: &NativeViewContext,
        attrs: &NativeValueMap,
        events: &[String],
    ) {
        self.inner.on_properties_changed(ctx, attrs, events);
    }
    fn on_motion_event(&mut self, ctx: &NativeViewContext, event: &MotionEvent) {
        self.inner.on_motion_event(ctx, event);
    }
    fn on_method_invoked(
        &mut self,
        ctx: &NativeViewContext,
        method: &str,
        params: &NativeValueMap,
        reply: MethodReply,
    ) {
        self.inner.on_method_invoked(ctx, method, params, reply);
    }
}

fn verify_static_native_page() {
    type ProbeSlot = Arc<Mutex<Option<(Dispatcher<ProbeHandler>, lynx_renderer::SignId)>>>;

    let telemetry = Arc::new(Mutex::new(PadTelemetry::default()));
    let last_layout = Arc::new(Mutex::new(None::<NativeViewLayout>));
    let press_received = Arc::new(Mutex::new(None::<String>));
    let ping_reply = Arc::new(Mutex::new(None::<String>));
    let dispatcher_slot: ProbeSlot = Arc::new(Mutex::new(None));

    struct ProbeHandler {
        press_received: Arc<Mutex<Option<String>>>,
        ping_reply: Arc<Mutex<Option<String>>>,
    }

    impl Handler for ProbeHandler {
        fn on_event(&mut self, _ctx: &mut Context, event: Event<'_>) -> Result<(), Error> {
            match event {
                Event::Dom(dom) if dom.tag == 1 => {
                    *self.press_received.lock().unwrap() =
                        Some(String::from_utf8_lossy(dom.payload.bytes).into_owned());
                }
                Event::InvokeResult(InvokeResult { tag, result }) if tag.get() == 2 => {
                    *self.ping_reply.lock().unwrap() = Some(match result {
                        Ok(payload) => String::from_utf8_lossy(payload.bytes).into_owned(),
                        Err(err) => format!("ERR:{err}"),
                    });
                }
                _ => {}
            }
            Ok(())
        }
    }

    struct ProbePage {
        press_received: Arc<Mutex<Option<String>>>,
        ping_reply: Arc<Mutex<Option<String>>>,
        dispatcher_slot: ProbeSlot,
    }

    impl Mountable for ProbePage {
        type Handler = ProbeHandler;

        fn mount(self, api: &RendererApi, host: HostId) -> Result<Renderer<Self::Handler>, Error> {
            let press_received = self.press_received;
            let ping_reply = self.ping_reply;
            let dispatcher_slot = self.dispatcher_slot;
            api.create_renderer(
                host,
                move |ctx: &mut Context, dispatcher: Dispatcher<ProbeHandler>| {
                    let root = ctx.root();
                    ctx.set_style(root, "width", "100%")?;
                    ctx.set_style(root, "height", "100%")?;
                    let pad = ctx.create_element("x-gradient-pad")?;
                    ctx.set_style(pad, "width", "200px")?;
                    ctx.set_style(pad, "height", "120px")?;
                    ctx.set_attr(pad, "color", "#0D9488")?;
                    ctx.add_event_listener(pad, "press", ListenerFlags::BUBBLE, 1)?;
                    ctx.append_child(root, pad)?;
                    ctx.flush()?;
                    *dispatcher_slot.lock().unwrap() = Some((dispatcher, pad));
                    Ok(ProbeHandler {
                        press_received,
                        ping_reply,
                    })
                },
            )
        }
    }

    let telemetry_reg = Arc::clone(&telemetry);
    let layout_reg = Arc::clone(&last_layout);
    let mut ping_sent = false;
    let mut clicked = false;
    let mut done_since: Option<Instant> = None;
    run_headless_session(
        move |builder| {
            builder
                .register_native_view("x-gradient-pad", move || TrackingPad {
                    inner: GradientPadView::with_telemetry(Some(Arc::clone(&telemetry_reg))),
                    layout_slot: Arc::clone(&layout_reg),
                })
                .expect("register x-gradient-pad");
        },
        ProbePage {
            press_received: Arc::clone(&press_received),
            ping_reply: Arc::clone(&ping_reply),
            dispatcher_slot: Arc::clone(&dispatcher_slot),
        },
        Duration::from_secs(5),
        |_tick, input| {
            let current_layout = *last_layout.lock().unwrap();
            if !clicked
                && let Some(layout) = current_layout
                && layout.width > 0.0
                && layout.height > 0.0
            {
                let dpr = f64::from(layout.pixel_ratio.max(1.0));
                let cx = (f64::from(layout.left) + f64::from(layout.width) * 0.5) * dpr;
                let cy = (f64::from(layout.top) + f64::from(layout.height) * 0.5) * dpr;
                input.click_physical(cx, cy);
                clicked = true;
            }
            let attached = telemetry.lock().unwrap().attached;
            let disp = dispatcher_slot.lock().unwrap().clone();
            if !ping_sent
                && attached >= 1
                && let Some((dispatcher, pad)) = disp
            {
                dispatcher
                    .post(move |ctx, _handler| {
                        ctx.invoke(pad, "ping", Value::Json(r#"{"seq":7}"#), NonZeroU64::new(2))?;
                        ctx.flush()
                    })
                    .expect("post invoke");
                ping_sent = true;
            }
            let ready = clicked
                && ping_sent
                && press_received.lock().unwrap().is_some()
                && ping_reply.lock().unwrap().is_some();
            if ready {
                let start = *done_since.get_or_insert_with(Instant::now);
                return start.elapsed() >= Duration::from_millis(50);
            }
            false
        },
    );

    let snap = telemetry.lock().unwrap().clone();
    eprintln!("[live_native_view] static telemetry: {snap:?}");
    assert_eq!(snap.created, 1, "expected on_create once: {snap:?}");
    assert_eq!(snap.attached, 1, "expected on_attach once: {snap:?}");
    assert!(
        snap.layout_updates >= 1,
        "expected layout callback: {snap:?}"
    );
    assert!(
        snap.prop_updates >= 1,
        "expected properties callback: {snap:?}"
    );
    assert!(
        snap.motion_events >= 1,
        "expected real Clay pointer hit-test to reach on_motion_event: {snap:?}"
    );
    assert_eq!(snap.last_color.as_deref(), Some("#0D9488"));
    assert_eq!(snap.last_method.as_deref(), Some("ping"));
    #[cfg(target_os = "macos")]
    assert!(snap.surface_draws >= 1, "expected IOSurface draw: {snap:?}");
    assert_eq!(snap.destroyed, 1, "expected on_destroy once: {snap:?}");
    assert_eq!(snap.dropped, 1, "expected Rust Drop once: {snap:?}");

    let reply = ping_reply.lock().unwrap().clone().expect("ping reply");
    assert!(reply.contains("\"pong\""), "unexpected ping reply: {reply}");
    assert!(
        reply.contains("\"#0D9488\""),
        "unexpected ping reply: {reply}"
    );

    let press = press_received
        .lock()
        .unwrap()
        .clone()
        .expect("custom press event from real pointer hit-test");
    assert!(
        press.contains("\"e2e-roundtrip\""),
        "unexpected press payload: {press}"
    );
}

fn verify_wasm_guest_page() {
    let wasm_bytes = demo_wasm_bytes();
    let telemetry = Arc::new(Mutex::new(PadTelemetry::default()));
    let last_layout = Arc::new(Mutex::new(None::<NativeViewLayout>));

    let telemetry_reg = Arc::clone(&telemetry);
    let layout_reg = Arc::clone(&last_layout);
    let mut clicked = false;
    let mut done_since: Option<Instant> = None;

    run_headless_session(
        move |builder| {
            builder
                .register_native_view("x-gradient-pad", move || TrackingPad {
                    inner: GradientPadView::with_telemetry(Some(Arc::clone(&telemetry_reg))),
                    layout_slot: Arc::clone(&layout_reg),
                })
                .expect("register x-gradient-pad");
        },
        WasmApp::new(wasm_bytes),
        Duration::from_secs(5),
        |_tick, input| {
            let current_layout = *last_layout.lock().unwrap();
            if !clicked
                && let Some(layout) = current_layout
                && layout.width > 0.0
                && layout.height > 0.0
            {
                let dpr = f64::from(layout.pixel_ratio.max(1.0));
                let cx = (f64::from(layout.left) + f64::from(layout.width) * 0.5) * dpr;
                let cy = (f64::from(layout.top) + f64::from(layout.height) * 0.5) * dpr;
                input.click_physical(cx, cy);
                clicked = true;
            }
            let ready = {
                let t = telemetry.lock().unwrap();
                clicked
                    && t.last_color.as_deref() == Some("#10B981")
                    && t.last_press_echo.is_some()
                    && t.last_ping_echo.is_some()
            };
            if ready {
                let start = *done_since.get_or_insert_with(Instant::now);
                return start.elapsed() >= Duration::from_millis(50);
            }
            false
        },
    );

    let snap = telemetry.lock().unwrap().clone();
    eprintln!("[live_native_view] wasm telemetry: {snap:?}");
    assert_eq!(
        snap.created, 1,
        "wasm guest should create native view: {snap:?}"
    );
    assert_eq!(
        snap.attached, 1,
        "wasm guest should attach native view: {snap:?}"
    );
    assert!(
        snap.layout_updates >= 1,
        "wasm guest should lay out native view: {snap:?}"
    );
    assert!(
        snap.motion_events >= 1,
        "wasm guest should receive real pointer hit-test on native view: {snap:?}"
    );
    assert!(
        snap.last_press_echo
            .as_deref()
            .is_some_and(|s| s.contains("\"e2e-roundtrip\"")),
        "wasm guest should receive `press` event and echo attribute back: {snap:?}"
    );
    assert_eq!(
        snap.last_method.as_deref(),
        Some("ping"),
        "wasm guest should invoke `ping` UI method: {snap:?}"
    );
    assert!(
        snap.last_ping_echo
            .as_deref()
            .is_some_and(|s| s.contains("\"pong\"")),
        "wasm guest should receive `pong` reply and echo attribute back: {snap:?}"
    );
    assert_eq!(
        snap.last_color.as_deref(),
        Some("#10B981"),
        "wasm guest should update `color` to #10B981 after receiving pong: {snap:?}"
    );
    #[cfg(target_os = "macos")]
    assert!(
        snap.surface_draws >= 2,
        "expected initial + updated IOSurface draws: {snap:?}"
    );
    assert_eq!(
        snap.destroyed, 1,
        "wasm guest should destroy native view: {snap:?}"
    );
    assert_eq!(
        snap.dropped, 1,
        "wasm guest should drop native view: {snap:?}"
    );
}
