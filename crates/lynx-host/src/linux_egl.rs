//! Linux GPU acceleration via raw EGL / OpenGL ES 2 loaded through `dlopen`.
//!
//! Instead of adding a hard dependency on a windowing/GL crate, we bind directly to the system
//! `libEGL.so.1`, `libwayland-egl.so.1`, and `libGLESv2.so.2` at runtime. This lets a single
//! host binary render with GPU acceleration when a Wayland or X11 EGL stack is available, and
//! silently fall back to `softbuffer` otherwise.

use std::ffi::{CStr, CString, c_char, c_int, c_ulong, c_void};
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, Ordering};

use winit::raw_window_handle::{
    HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle,
};
use winit::window::Window;

// EGL 1.x constants (subset used by this module).
const EGL_TRUE: c_int = 1;
const EGL_OPENGL_ES_API: u32 = 0x30A0;
const EGL_SURFACE_TYPE: c_int = 0x3033;
const EGL_WINDOW_BIT: c_int = 0x0004;
const EGL_RENDERABLE_TYPE: c_int = 0x3040;
const EGL_OPENGL_ES2_BIT: c_int = 0x0004;
const EGL_RED_SIZE: c_int = 0x3024;
const EGL_GREEN_SIZE: c_int = 0x3023;
const EGL_BLUE_SIZE: c_int = 0x3022;
const EGL_ALPHA_SIZE: c_int = 0x3021;
const EGL_STENCIL_SIZE: c_int = 0x3026;
const EGL_DEPTH_SIZE: c_int = 0x3025;
const EGL_NONE: c_int = 0x3038;
const EGL_CONTEXT_CLIENT_VERSION: c_int = 0x3098;
const EGL_PLATFORM_WAYLAND_KHR: u32 = 0x31D8;
const EGL_PLATFORM_X11_KHR: u32 = 0x31D5;

type EglGetDisplayFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type EglInitializeFn = unsafe extern "C" fn(*mut c_void, *mut c_int, *mut c_int) -> c_int;
type EglBindApiFn = unsafe extern "C" fn(u32) -> c_int;
type EglChooseConfigFn =
    unsafe extern "C" fn(*mut c_void, *const c_int, *mut *mut c_void, c_int, *mut c_int) -> c_int;
type EglCreateWindowSurfaceFn =
    unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *const c_void) -> *mut c_void;
type EglCreateContextFn =
    unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *const c_int) -> *mut c_void;
type EglMakeCurrentFn =
    unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *mut c_void) -> c_int;
type EglSwapBuffersFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int;
type EglSwapIntervalFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type EglGetProcAddressFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type EglDestroySurfaceFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int;
type EglDestroyContextFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int;
type EglGetErrorFn = unsafe extern "C" fn() -> c_int;

type EglGetPlatformDisplayFn = unsafe extern "C" fn(u32, *mut c_void, *const c_void) -> *mut c_void;
type EglCreatePlatformWindowSurfaceFn =
    unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *const c_void) -> *mut c_void;

type WlEglWindowCreateFn = unsafe extern "C" fn(*mut c_void, c_int, c_int) -> *mut c_void;
type WlEglWindowResizeFn = unsafe extern "C" fn(*mut c_void, c_int, c_int, c_int, c_int);
type WlEglWindowDestroyFn = unsafe extern "C" fn(*mut c_void);

/// Process-wide, lazily-loaded EGL symbol table. Loaded once and never torn down.
static EGL_DYLIB: OnceLock<Result<EglDylib, String>> = OnceLock::new();

struct EglDylib {
    // Kept alive for the lifetime of the process; never `dlclose`d.
    _egl_handle: *mut c_void,
    _wl_egl_handle: *mut c_void,
    // Used by `EglWindow::resolve_proc` as the fallback when `eglGetProcAddress` misses.
    glesv2_handle: *mut c_void,
    egl_get_display: EglGetDisplayFn,
    egl_initialize: EglInitializeFn,
    egl_bind_api: EglBindApiFn,
    egl_choose_config: EglChooseConfigFn,
    egl_create_window_surface: EglCreateWindowSurfaceFn,
    egl_create_context: EglCreateContextFn,
    egl_make_current: EglMakeCurrentFn,
    egl_swap_buffers: EglSwapBuffersFn,
    egl_swap_interval: EglSwapIntervalFn,
    egl_get_proc_address: EglGetProcAddressFn,
    egl_destroy_surface: EglDestroySurfaceFn,
    egl_destroy_context: EglDestroyContextFn,
    egl_get_error: EglGetErrorFn,
    egl_get_platform_display: Option<EglGetPlatformDisplayFn>,
    egl_create_platform_window_surface: Option<EglCreatePlatformWindowSurfaceFn>,
    wl_egl_window_create: Option<WlEglWindowCreateFn>,
    wl_egl_window_resize: Option<WlEglWindowResizeFn>,
    wl_egl_window_destroy: Option<WlEglWindowDestroyFn>,
}

// SAFETY: `EglDylib` holds only process-lifetime `dlopen` handles (never closed) and static
// function pointers, so it may be shared freely across threads.
unsafe impl Send for EglDylib {}
unsafe impl Sync for EglDylib {}

unsafe fn dlopen_required(name: &str) -> Result<*mut c_void, String> {
    let cname = CString::new(name).map_err(|e| e.to_string())?;
    let handle = unsafe { libc::dlopen(cname.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    if handle.is_null() {
        let err = unsafe { libc::dlerror() };
        let detail = if err.is_null() {
            String::new()
        } else {
            unsafe { CStr::from_ptr(err) }
                .to_string_lossy()
                .into_owned()
        };
        return Err(format!("dlopen(`{name}`) failed: {detail}"));
    }
    Ok(handle)
}

unsafe fn dlopen_optional(name: &str) -> *mut c_void {
    let Ok(cname) = CString::new(name) else {
        return std::ptr::null_mut();
    };
    unsafe { libc::dlopen(cname.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) }
}

unsafe fn dlsym_required<T>(handle: *mut c_void, name: &str) -> Result<T, String> {
    let cname = CString::new(name).map_err(|e| e.to_string())?;
    let sym = unsafe { libc::dlsym(handle, cname.as_ptr()) };
    if sym.is_null() {
        return Err(format!("missing symbol `{name}` in libEGL.so.1"));
    }
    Ok(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&sym) })
}

unsafe fn dlsym_optional<T>(handle: *mut c_void, name: &str) -> Option<T> {
    if handle.is_null() {
        return None;
    }
    let cname = CString::new(name).ok()?;
    let sym = unsafe { libc::dlsym(handle, cname.as_ptr()) };
    if sym.is_null() {
        return None;
    }
    Some(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&sym) })
}

fn resolve_proc<T>(get_proc_address: EglGetProcAddressFn, name: &str) -> Option<T> {
    let cname = CString::new(name).ok()?;
    let sym = unsafe { get_proc_address(cname.as_ptr()) };
    if sym.is_null() {
        return None;
    }
    Some(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&sym) })
}

fn load_egl_dylib() -> Result<EglDylib, String> {
    unsafe {
        let egl_handle = dlopen_required("libEGL.so.1")?;

        let egl_get_display = dlsym_required::<EglGetDisplayFn>(egl_handle, "eglGetDisplay")?;
        let egl_initialize = dlsym_required::<EglInitializeFn>(egl_handle, "eglInitialize")?;
        let egl_bind_api = dlsym_required::<EglBindApiFn>(egl_handle, "eglBindAPI")?;
        let egl_choose_config = dlsym_required::<EglChooseConfigFn>(egl_handle, "eglChooseConfig")?;
        let egl_create_window_surface =
            dlsym_required::<EglCreateWindowSurfaceFn>(egl_handle, "eglCreateWindowSurface")?;
        let egl_create_context =
            dlsym_required::<EglCreateContextFn>(egl_handle, "eglCreateContext")?;
        let egl_make_current = dlsym_required::<EglMakeCurrentFn>(egl_handle, "eglMakeCurrent")?;
        let egl_swap_buffers = dlsym_required::<EglSwapBuffersFn>(egl_handle, "eglSwapBuffers")?;
        let egl_swap_interval = dlsym_required::<EglSwapIntervalFn>(egl_handle, "eglSwapInterval")?;
        let egl_get_proc_address =
            dlsym_required::<EglGetProcAddressFn>(egl_handle, "eglGetProcAddress")?;
        let egl_destroy_surface =
            dlsym_required::<EglDestroySurfaceFn>(egl_handle, "eglDestroySurface")?;
        let egl_destroy_context =
            dlsym_required::<EglDestroyContextFn>(egl_handle, "eglDestroyContext")?;
        let egl_get_error = dlsym_required::<EglGetErrorFn>(egl_handle, "eglGetError")?;

        let egl_get_platform_display =
            resolve_proc::<EglGetPlatformDisplayFn>(egl_get_proc_address, "eglGetPlatformDisplay")
                .or_else(|| resolve_proc(egl_get_proc_address, "eglGetPlatformDisplayEXT"));
        let egl_create_platform_window_surface = resolve_proc::<EglCreatePlatformWindowSurfaceFn>(
            egl_get_proc_address,
            "eglCreatePlatformWindowSurface",
        )
        .or_else(|| resolve_proc(egl_get_proc_address, "eglCreatePlatformWindowSurfaceEXT"));

        let glesv2_handle = dlopen_optional("libGLESv2.so.2");
        let wl_egl_handle = dlopen_optional("libwayland-egl.so.1");

        Ok(EglDylib {
            _egl_handle: egl_handle,
            _wl_egl_handle: wl_egl_handle,
            glesv2_handle,
            egl_get_display,
            egl_initialize,
            egl_bind_api,
            egl_choose_config,
            egl_create_window_surface,
            egl_create_context,
            egl_make_current,
            egl_swap_buffers,
            egl_swap_interval,
            egl_get_proc_address,
            egl_destroy_surface,
            egl_destroy_context,
            egl_get_error,
            egl_get_platform_display,
            egl_create_platform_window_surface,
            wl_egl_window_create: dlsym_optional(wl_egl_handle, "wl_egl_window_create"),
            wl_egl_window_resize: dlsym_optional(wl_egl_handle, "wl_egl_window_resize"),
            wl_egl_window_destroy: dlsym_optional(wl_egl_handle, "wl_egl_window_destroy"),
        })
    }
}

fn egl_dylib() -> Result<&'static EglDylib, String> {
    EGL_DYLIB
        .get_or_init(load_egl_dylib)
        .as_ref()
        .map_err(|e| e.clone())
}

/// Which renderer the host should attempt on this machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RendererMode {
    /// Force CPU rendering via `softbuffer`.
    ForceSoftware,
    /// Prefer GL; warn to stderr (then fall back to software) if EGL init fails.
    PreferGl,
    /// Try GL first, silently fall back to software if EGL is unavailable.
    Auto,
}

fn renderer_mode_from_str(value: Option<&str>) -> RendererMode {
    let normalized = value.map(str::trim).map(str::to_ascii_lowercase);
    match normalized.as_deref() {
        Some("software" | "cpu") => RendererMode::ForceSoftware,
        Some("gl" | "gpu") => RendererMode::PreferGl,
        _ => RendererMode::Auto,
    }
}

pub(crate) fn configured_renderer_mode() -> RendererMode {
    renderer_mode_from_str(std::env::var("LYNX_LINUX_RENDERER").ok().as_deref())
}

/// Returns whether EGL can be loaded and is not disabled via `LYNX_LINUX_RENDERER=software`.
pub(crate) fn is_available() -> bool {
    configured_renderer_mode() != RendererMode::ForceSoftware && egl_dylib().is_ok()
}

/// Builds the EGL config attribute list for the given stencil size.
fn config_attribs(stencil: c_int) -> [c_int; 17] {
    [
        EGL_SURFACE_TYPE,
        EGL_WINDOW_BIT,
        EGL_RENDERABLE_TYPE,
        EGL_OPENGL_ES2_BIT,
        EGL_RED_SIZE,
        8,
        EGL_GREEN_SIZE,
        8,
        EGL_BLUE_SIZE,
        8,
        EGL_ALPHA_SIZE,
        8,
        EGL_STENCIL_SIZE,
        stencil,
        EGL_DEPTH_SIZE,
        0,
        EGL_NONE,
    ]
}

/// Resolves the target Wayland-EGL buffer size: the pending size posted by the main thread wins
/// when non-zero, otherwise the framebuffer size requested by the renderer.
fn resize_target(pending_w: u32, pending_h: u32, requested_w: u32, requested_h: u32) -> (u32, u32) {
    if pending_w != 0 && pending_h != 0 {
        (pending_w, pending_h)
    } else {
        (requested_w, requested_h)
    }
}

fn initialize(dylib: &EglDylib, display: *mut c_void) -> Result<(), String> {
    let mut major = 0;
    let mut minor = 0;
    if unsafe { (dylib.egl_initialize)(display, &mut major, &mut minor) } == EGL_TRUE {
        return Ok(());
    }
    let err = unsafe { (dylib.egl_get_error)() };
    Err(format!("eglInitialize failed (eglGetError: {err:#x})"))
}

fn choose_config(dylib: &EglDylib, display: *mut c_void) -> Result<*mut c_void, String> {
    // Prefer an 8-bit stencil; retry without stencil if no config matches.
    for stencil in [8, 0] {
        let attrs = config_attribs(stencil);
        let mut config = std::ptr::null_mut();
        let mut num = 0;
        if unsafe { (dylib.egl_choose_config)(display, attrs.as_ptr(), &mut config, 1, &mut num) }
            == EGL_TRUE
            && num > 0
        {
            return Ok(config);
        }
    }
    let err = unsafe { (dylib.egl_get_error)() };
    Err(format!(
        "eglChooseConfig found no matching config (eglGetError: {err:#x})"
    ))
}

fn create_context(
    dylib: &EglDylib,
    display: *mut c_void,
    config: *mut c_void,
) -> Result<*mut c_void, String> {
    // Prefer an ES 3 context; fall back to ES 2 for maximum driver compatibility.
    for version in [3, 2] {
        let attrs = [EGL_CONTEXT_CLIENT_VERSION, version, EGL_NONE];
        let context = unsafe {
            (dylib.egl_create_context)(display, config, std::ptr::null_mut(), attrs.as_ptr())
        };
        if !context.is_null() {
            return Ok(context);
        }
    }
    let err = unsafe { (dylib.egl_get_error)() };
    Err(format!("eglCreateContext failed (eglGetError: {err:#x})"))
}

/// An EGL window surface backed by a Wayland `wl_egl_window` or an X11 `Window`.
pub(crate) struct EglWindow {
    // Shared per-connection `EGLDisplay`. Never `eglTerminate`d here: closing one window must not
    // tear down the display for the other open windows in a multi-window app.
    display: *mut c_void,
    config: *mut c_void,
    surface: AtomicPtr<c_void>,
    context: *mut c_void,
    // Non-null on Wayland, null on X11.
    wl_egl_window: AtomicPtr<c_void>,
    // Pending Wayland surface rebind `(gen, wl_surface_ptr, width, height)` applied on the raster
    // thread inside `make_current()` when a `zwlr_layer_surface_v1` is recreated.
    pending_rebind: Mutex<Option<(u64, usize, u32, u32)>>,
    rebind_scheduled_gen: AtomicU64,
    rebind_completed_gen: AtomicU64,
    pending_width: AtomicU32,
    pending_height: AtomicU32,
    applied_width: AtomicU32,
    applied_height: AtomicU32,
    swap_interval_set: AtomicBool,
    destroyed: AtomicBool,
}

// SAFETY: The raw EGL handles (`display`, `surface`, `context`, `wl_egl_window`) are created on
// the main thread WITHOUT `eglMakeCurrent`, so they carry no thread-local GL binding. They are
// used exclusively on Clay's raster thread during active rendering, and `destroy()` runs on the
// main thread only after `lynx_view_release` + `lynx_windowless_renderer_release` have joined the
// raster thread, so no handle is ever touched from two threads concurrently. The `AtomicBool` /
// `AtomicU32` fields coordinate the main and raster threads via acquire/release ordering.
unsafe impl Send for EglWindow {}
unsafe impl Sync for EglWindow {}

impl EglWindow {
    pub(crate) fn from_wayland_handles(
        wl_display: *mut c_void,
        wl_surface: *mut c_void,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        if wl_display.is_null() || wl_surface.is_null() {
            return Err("Wayland display or surface pointer is null".to_owned());
        }
        let dylib = egl_dylib()?;
        Self::new_wayland(dylib, wl_display, wl_surface, width.max(1), height.max(1))
    }

    pub(crate) fn new(window: &Window, width: u32, height: u32) -> Result<Self, String> {
        let w = width.max(1);
        let h = height.max(1);

        let display_handle = window
            .display_handle()
            .map_err(|e| format!("failed to get display handle: {e}"))?;
        let window_handle = window
            .window_handle()
            .map_err(|e| format!("failed to get window handle: {e}"))?;

        match (display_handle.as_raw(), window_handle.as_raw()) {
            (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(window)) => {
                Self::from_wayland_handles(display.display.as_ptr(), window.surface.as_ptr(), w, h)
            }
            (RawDisplayHandle::Xlib(display), RawWindowHandle::Xlib(window)) => {
                let dylib = egl_dylib()?;
                let native = display
                    .display
                    .map(|d| d.as_ptr())
                    .unwrap_or(std::ptr::null_mut());
                Self::new_x11(dylib, native, window.window, w, h)
            }
            _ => Err(
                "unsupported display/window handle for EGL (expected Wayland or X11)".to_owned(),
            ),
        }
    }

    fn new_wayland(
        dylib: &'static EglDylib,
        wl_display: *mut c_void,
        wl_surface: *mut c_void,
        w: u32,
        h: u32,
    ) -> Result<Self, String> {
        let display = if let Some(get_platform_display) = dylib.egl_get_platform_display {
            unsafe { get_platform_display(EGL_PLATFORM_WAYLAND_KHR, wl_display, std::ptr::null()) }
        } else {
            unsafe { (dylib.egl_get_display)(wl_display) }
        };
        if display.is_null() {
            return Err("eglGetPlatformDisplay returned EGL_NO_DISPLAY".to_owned());
        }
        initialize(dylib, display)?;
        if unsafe { (dylib.egl_bind_api)(EGL_OPENGL_ES_API) } != EGL_TRUE {
            return Err("eglBindAPI(EGL_OPENGL_ES_API) failed".to_owned());
        }
        let config = choose_config(dylib, display)?;
        let context = create_context(dylib, display, config)?;

        let (wl_egl_window, surface) = Self::create_wayland_surface(
            dylib, display, config, wl_surface, w, h,
        )
        .inspect_err(|_| {
            unsafe { (dylib.egl_destroy_context)(display, context) };
        })?;

        Ok(Self {
            display,
            config,
            surface: AtomicPtr::new(surface),
            context,
            wl_egl_window: AtomicPtr::new(wl_egl_window),
            pending_rebind: Mutex::new(None),
            rebind_scheduled_gen: AtomicU64::new(0),
            rebind_completed_gen: AtomicU64::new(0),
            pending_width: AtomicU32::new(0),
            pending_height: AtomicU32::new(0),
            applied_width: AtomicU32::new(w),
            applied_height: AtomicU32::new(h),
            swap_interval_set: AtomicBool::new(false),
            destroyed: AtomicBool::new(false),
        })
    }

    fn create_wayland_surface(
        dylib: &'static EglDylib,
        display: *mut c_void,
        config: *mut c_void,
        wl_surface: *mut c_void,
        w: u32,
        h: u32,
    ) -> Result<(*mut c_void, *mut c_void), String> {
        let Some(create) = dylib.wl_egl_window_create else {
            return Err("libwayland-egl.so.1 is missing wl_egl_window_create".to_owned());
        };
        let wl_egl_window = unsafe { create(wl_surface, w as c_int, h as c_int) };
        if wl_egl_window.is_null() {
            return Err("wl_egl_window_create returned null".to_owned());
        }

        let surface = if let Some(create_surface) = dylib.egl_create_platform_window_surface {
            unsafe { create_surface(display, config, wl_egl_window, std::ptr::null()) }
        } else {
            unsafe {
                (dylib.egl_create_window_surface)(display, config, wl_egl_window, std::ptr::null())
            }
        };
        if surface.is_null() {
            unsafe {
                if let Some(destroy) = dylib.wl_egl_window_destroy {
                    destroy(wl_egl_window);
                }
            }
            return Err("eglCreateWindowSurface returned EGL_NO_SURFACE".to_owned());
        }
        Ok((wl_egl_window, surface))
    }

    fn new_x11(
        dylib: &'static EglDylib,
        x11_display: *mut c_void,
        x11_window: c_ulong,
        w: u32,
        h: u32,
    ) -> Result<Self, String> {
        let display = if let Some(get_platform_display) = dylib.egl_get_platform_display {
            unsafe { get_platform_display(EGL_PLATFORM_X11_KHR, x11_display, std::ptr::null()) }
        } else {
            unsafe { (dylib.egl_get_display)(x11_display) }
        };
        if display.is_null() {
            return Err("eglGetPlatformDisplay returned EGL_NO_DISPLAY".to_owned());
        }
        initialize(dylib, display)?;
        if unsafe { (dylib.egl_bind_api)(EGL_OPENGL_ES_API) } != EGL_TRUE {
            return Err("eglBindAPI(EGL_OPENGL_ES_API) failed".to_owned());
        }
        let config = choose_config(dylib, display)?;
        let context = create_context(dylib, display, config)?;

        // `eglCreateWindowSurface` takes the X11 `Window` (an unsigned long) directly as its
        // `NativeWindowType`, avoiding any platform-pointer mismatch.
        let surface = unsafe {
            (dylib.egl_create_window_surface)(
                display,
                config,
                x11_window as usize as *mut c_void,
                std::ptr::null(),
            )
        };
        if surface.is_null() {
            unsafe { (dylib.egl_destroy_context)(display, context) };
            return Err("eglCreateWindowSurface returned EGL_NO_SURFACE".to_owned());
        }

        Ok(Self {
            display,
            config,
            surface: AtomicPtr::new(surface),
            context,
            wl_egl_window: AtomicPtr::new(std::ptr::null_mut()),
            pending_rebind: Mutex::new(None),
            rebind_scheduled_gen: AtomicU64::new(0),
            rebind_completed_gen: AtomicU64::new(0),
            pending_width: AtomicU32::new(0),
            pending_height: AtomicU32::new(0),
            applied_width: AtomicU32::new(w),
            applied_height: AtomicU32::new(h),
            swap_interval_set: AtomicBool::new(false),
            destroyed: AtomicBool::new(false),
        })
    }

    /// Schedules a Wayland EGL surface swap on the raster thread while keeping the existing
    /// `EGLContext` and `EGLDisplay` intact. Returns the generation token that callers can pass
    /// to [`Self::rebind_completed_gen`] to safely destroy retired `wl_surface` proxies.
    pub(crate) fn schedule_wayland_rebind(
        &self,
        wl_surface: *mut c_void,
        width: u32,
        height: u32,
    ) -> u64 {
        if wl_surface.is_null() {
            return self.rebind_completed_gen.load(Ordering::Acquire);
        }
        let rebind_gen = self.rebind_scheduled_gen.fetch_add(1, Ordering::AcqRel) + 1;
        let w = width.max(1);
        let h = height.max(1);
        if let Ok(mut pending) = self.pending_rebind.lock() {
            *pending = Some((rebind_gen, wl_surface as usize, w, h));
        }
        self.set_pending_size(w, h);
        rebind_gen
    }

    pub(crate) fn rebind_completed_gen(&self) -> u64 {
        self.rebind_completed_gen.load(Ordering::Acquire)
    }

    fn apply_pending_rebind_if_needed(&self, dylib: &'static EglDylib) {
        let next = self.pending_rebind.lock().ok().and_then(|mut g| g.take());
        let Some((rebind_gen, wl_surface_addr, w, h)) = next else {
            return;
        };
        let wl_surface = wl_surface_addr as *mut c_void;
        let Ok((new_wl_egl, new_surface)) =
            Self::create_wayland_surface(dylib, self.display, self.config, wl_surface, w, h)
        else {
            eprintln!("[lynx-host] failed to rebind EGL surface onto recreated wl_surface");
            return;
        };
        unsafe {
            (dylib.egl_make_current)(
                self.display,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
        }
        let old_surface = self.surface.swap(new_surface, Ordering::AcqRel);
        let old_wl_egl = self.wl_egl_window.swap(new_wl_egl, Ordering::AcqRel);
        unsafe {
            if !old_surface.is_null() {
                (dylib.egl_destroy_surface)(self.display, old_surface);
            }
            if !old_wl_egl.is_null()
                && let Some(destroy) = dylib.wl_egl_window_destroy
            {
                destroy(old_wl_egl);
            }
        }
        self.applied_width.store(w, Ordering::Relaxed);
        self.applied_height.store(h, Ordering::Relaxed);
        self.swap_interval_set.store(false, Ordering::Release);
        self.rebind_completed_gen
            .store(rebind_gen, Ordering::Release);
    }

    /// Records a pending resize from the main thread without touching EGL.
    pub(crate) fn set_pending_size(&self, width: u32, height: u32) {
        self.pending_width.store(width.max(1), Ordering::Release);
        self.pending_height.store(height.max(1), Ordering::Release);
    }

    fn apply_pending_resize_if_needed(&self) {
        let pw = self.pending_width.load(Ordering::Acquire);
        let ph = self.pending_height.load(Ordering::Acquire);
        if pw != 0 && ph != 0 {
            self.apply_resize_if_needed(pw, ph);
        }
    }

    /// Resizes the underlying `wl_egl_window` on the raster thread when the buffer size changed.
    pub(crate) fn apply_resize_if_needed(&self, width: u32, height: u32) {
        let wl_egl_window = self.wl_egl_window.load(Ordering::Acquire);
        if wl_egl_window.is_null() {
            return;
        }
        let w = width.max(1);
        let h = height.max(1);
        if self.applied_width.load(Ordering::Relaxed) == w
            && self.applied_height.load(Ordering::Relaxed) == h
        {
            return;
        }
        let Ok(dylib) = egl_dylib() else {
            return;
        };
        let Some(resize) = dylib.wl_egl_window_resize else {
            return;
        };
        unsafe { resize(wl_egl_window, w as c_int, h as c_int, 0, 0) };
        self.applied_width.store(w, Ordering::Relaxed);
        self.applied_height.store(h, Ordering::Relaxed);
    }

    pub(crate) fn is_destroyed(&self) -> bool {
        self.destroyed.load(Ordering::Acquire)
    }

    pub(crate) fn make_current(&self) -> bool {
        if self.is_destroyed() {
            return false;
        }
        let Ok(dylib) = egl_dylib() else {
            return false;
        };
        self.apply_pending_rebind_if_needed(dylib);
        self.apply_pending_resize_if_needed();
        let surface = self.surface.load(Ordering::Acquire);
        if surface.is_null() {
            return false;
        }
        let ok = unsafe { (dylib.egl_make_current)(self.display, surface, surface, self.context) };
        // `eglSwapInterval` operates on the current draw surface; set it once, before the first
        // present, to avoid Wayland frame-callback deadlocks during resize/close.
        if ok == EGL_TRUE && !self.swap_interval_set.swap(true, Ordering::AcqRel) {
            unsafe { (dylib.egl_swap_interval)(self.display, 0) };
        }
        ok == EGL_TRUE
    }

    pub(crate) fn clear_current(&self) -> bool {
        if self.is_destroyed() {
            return true;
        }
        let Ok(dylib) = egl_dylib() else {
            return false;
        };
        let ok = unsafe {
            (dylib.egl_make_current)(
                self.display,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        ok == EGL_TRUE
    }

    pub(crate) fn present(&self) -> bool {
        if self.is_destroyed() {
            return true;
        }
        let Ok(dylib) = egl_dylib() else {
            return false;
        };
        let surface = self.surface.load(Ordering::Acquire);
        if surface.is_null() {
            return true;
        }
        unsafe { (dylib.egl_swap_buffers)(self.display, surface) == EGL_TRUE }
    }

    /// Returns `0`, the default window backbuffer FBO, after applying any pending resize.
    pub(crate) fn create_fbo(&self, w: c_int, h: c_int) -> u32 {
        if self.is_destroyed() || w <= 0 || h <= 0 {
            return 0;
        }
        let pw = self.pending_width.load(Ordering::Acquire);
        let ph = self.pending_height.load(Ordering::Acquire);
        let (tw, th) = resize_target(pw, ph, w as u32, h as u32);
        self.apply_resize_if_needed(tw, th);
        0
    }

    pub(crate) fn resolve_proc(&self, name: *const c_char) -> *mut c_void {
        if self.is_destroyed() {
            return std::ptr::null_mut();
        }
        let Ok(dylib) = egl_dylib() else {
            return std::ptr::null_mut();
        };
        let addr = unsafe { (dylib.egl_get_proc_address)(name) };
        if !addr.is_null() {
            return addr;
        }
        if !dylib.glesv2_handle.is_null() {
            return unsafe { libc::dlsym(dylib.glesv2_handle, name) };
        }
        std::ptr::null_mut()
    }

    /// Tears down this window's EGL resources. Idempotent and safe to call once on the main
    /// thread after the raster thread has been joined.
    pub(crate) fn destroy(&self) {
        if self.destroyed.swap(true, Ordering::AcqRel) {
            return;
        }
        let Ok(dylib) = egl_dylib() else {
            return;
        };
        unsafe {
            // Defensive: make sure no context is current on this thread before destroying.
            (dylib.egl_make_current)(
                self.display,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            let surface = self.surface.swap(std::ptr::null_mut(), Ordering::AcqRel);
            if !surface.is_null() {
                (dylib.egl_destroy_surface)(self.display, surface);
            }
            let wl_egl_window = self
                .wl_egl_window
                .swap(std::ptr::null_mut(), Ordering::AcqRel);
            if !wl_egl_window.is_null()
                && let Some(destroy) = dylib.wl_egl_window_destroy
            {
                destroy(wl_egl_window);
            }
            (dylib.egl_destroy_context)(self.display, self.context);
            // NOTE: never `eglTerminate(display)` — the display is shared per connection across
            // all windows in a multi-window app.
        }
    }
}

impl Drop for EglWindow {
    fn drop(&mut self) {
        // Release the per-window EGL surface / Wayland-EGL wrapper / context if `open_window` bails
        // out after `EglWindow::new` succeeded (Rust drops `WindowShared` — and therefore this
        // `EglWindow` — before the winit `Window`, so the surface is still valid here). On the
        // normal teardown path `teardown()` already called `destroy()`, making this a no-op.
        self.destroy();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_renderer_mode_from_env() {
        assert_eq!(renderer_mode_from_str(None), RendererMode::Auto);
        assert_eq!(renderer_mode_from_str(Some("auto")), RendererMode::Auto);
        assert_eq!(renderer_mode_from_str(Some("")), RendererMode::Auto);
        assert_eq!(renderer_mode_from_str(Some("bogus")), RendererMode::Auto);
        assert_eq!(
            renderer_mode_from_str(Some("software")),
            RendererMode::ForceSoftware
        );
        assert_eq!(
            renderer_mode_from_str(Some("cpu")),
            RendererMode::ForceSoftware
        );
        assert_eq!(
            renderer_mode_from_str(Some("  SOFTWARE  ")),
            RendererMode::ForceSoftware
        );
        assert_eq!(renderer_mode_from_str(Some("gl")), RendererMode::PreferGl);
        assert_eq!(renderer_mode_from_str(Some("GPU")), RendererMode::PreferGl);
    }

    #[test]
    fn config_attribs_requests_rgba8_es2_with_stencil() {
        let attrs = config_attribs(8);
        assert_eq!(attrs[0], EGL_SURFACE_TYPE);
        assert_eq!(attrs[1], EGL_WINDOW_BIT);
        assert_eq!(attrs[2], EGL_RENDERABLE_TYPE);
        assert_eq!(attrs[3], EGL_OPENGL_ES2_BIT);
        assert_eq!(attrs[4], EGL_RED_SIZE);
        assert_eq!(attrs[5], 8);
        assert_eq!(attrs[12], EGL_STENCIL_SIZE);
        assert_eq!(attrs[13], 8);
        assert_eq!(attrs[14], EGL_DEPTH_SIZE);
        assert_eq!(attrs[15], 0);
        assert_eq!(attrs[16], EGL_NONE);
        // The no-stencil retry only changes the stencil value.
        assert_eq!(config_attribs(0)[13], 0);
    }

    #[test]
    fn resize_target_prefers_pending_size_when_set() {
        assert_eq!(resize_target(0, 0, 100, 200), (100, 200));
        assert_eq!(resize_target(300, 400, 100, 200), (300, 400));
        // A partially-set pending size is ignored in favor of the renderer request.
        assert_eq!(resize_target(300, 0, 100, 200), (100, 200));
    }
}
