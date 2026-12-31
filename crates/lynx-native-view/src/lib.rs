//! Safe desktop Clay custom native view registration for `lynx-host`.
//!
//! Extends [`lynx_host::LynxViewBuilder`] with [`NativeViewBuilderExt::register_native_view`]
//! so desktop applications can register host-rendered components (terminals, custom GPU surfaces,
//! media players, etc.) without modifying `lynx-renderer` or page runtimes.
//!
//! Pages using the registered tag can be either static Rust pages (`lynx-dioxus`, `lynx-leptos`,
//! raw `lynx-renderer`) or dynamically loaded `wasm32` pages (`lynx-wasm`).

#![deny(unsafe_op_in_unsafe_fn)]

mod ffi;
mod types;
mod value;
mod view;

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
use std::ffi::{CStr, CString, c_char, c_int, c_void};
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
use std::panic::{AssertUnwindSafe, catch_unwind};
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
use std::ptr::{self, NonNull};

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
use lynx_host::LynxViewBuilder;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
use lynx_renderer::{Error, Status};

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
use crate::ffi::{
    LynxNativeViewCallback, LynxNativeViewCallbackInfo, LynxNativeViewOpaque, LynxValue,
    NativeViewApi, NativeViewMotionEventRaw,
};
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
use crate::value::{decode_lynx_map, decode_lynx_string_list};

pub use crate::types::{
    KeyModifiers, MethodReply, MethodStatus, MotionEvent, MotionEventType, MouseButtons,
    NativeValue, NativeValueMap, NativeViewLayout, PointerDeviceType, ScrollSignalKind,
    SurfaceBufferMode, SurfaceColorSpace, SurfaceHandle,
};
pub use crate::view::{NativeView, NativeViewContext, NativeViewHandle};

/// Desktop Clay extension trait for registering custom host-rendered native views on a
/// [`LynxViewBuilder`].
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub trait NativeViewBuilderExt {
    /// Registers a custom native view factory for `tag` on the `LynxView` being constructed.
    ///
    /// The factory is retained for the full lifetime of the `LynxView` and released automatically
    /// after `lynx_view_release` completes (or immediately if view creation fails).
    fn register_native_view<V, F>(&mut self, tag: &str, factory: F) -> Result<(), Error>
    where
        V: NativeView + 'static,
        F: Fn() -> V + Send + Sync + 'static;
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
struct RegisteredFactory {
    api: NativeViewApi,
    make_view: Box<dyn Fn() -> Box<dyn NativeView> + Send + Sync>,
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
struct NativeViewState {
    api: NativeViewApi,
    view: Box<dyn NativeView>,
    poisoned: bool,
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
fn register_native_view_with_api<V, F>(
    builder: &mut LynxViewBuilder<'_>,
    tag: &str,
    api: NativeViewApi,
    factory: F,
) -> Result<(), Error>
where
    V: NativeView + 'static,
    F: Fn() -> V + Send + Sync + 'static,
{
    if tag.is_empty() {
        return Err(Error::new(
            Status::InvalidArgument,
            "native view tag name must not be empty",
        ));
    }
    let ctag = CString::new(tag).map_err(|_| {
        Error::new(
            Status::InvalidArgument,
            "native view tag name must not contain interior NUL bytes",
        )
    })?;

    let raw_builder = builder.as_raw();
    if raw_builder.is_null() {
        return Err(Error::new(
            Status::InvalidArgument,
            "LynxViewBuilder raw pointer is null",
        ));
    }

    let registered = Box::new(RegisteredFactory {
        api,
        make_view: Box::new(move || Box::new(factory())),
    });
    let opaque = (&*registered as *const RegisteredFactory) as *mut c_void;

    // Retain the factory box for the full lifetime of the `LynxView` before handing its
    // stable heap address to `lynx_view_builder_register_native_view`.
    builder.retain_until_view_destroyed(registered);
    unsafe {
        (api.view_builder_register_native_view)(
            raw_builder,
            ctag.as_ptr(),
            native_view_creator_trampoline,
            opaque,
        );
    }
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
impl NativeViewBuilderExt for LynxViewBuilder<'_> {
    fn register_native_view<V, F>(&mut self, tag: &str, factory: F) -> Result<(), Error>
    where
        V: NativeView + 'static,
        F: Fn() -> V + Send + Sync + 'static,
    {
        register_native_view_with_api(self, tag, NativeViewApi::static_linked(), factory)
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
unsafe extern "C" fn native_view_creator_trampoline(
    opaque: *mut c_void,
) -> *mut LynxNativeViewOpaque {
    if opaque.is_null() {
        return ptr::null_mut();
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        let factory = unsafe { &*opaque.cast::<RegisteredFactory>() };
        let api = factory.api;
        let user_view = (factory.make_view)();
        let state = Box::new(NativeViewState {
            api,
            view: user_view,
            poisoned: false,
        });
        let state_ptr = Box::into_raw(state);
        let raw_view = unsafe { (api.create)(state_ptr.cast()) };
        if raw_view.is_null() {
            unsafe { drop(Box::from_raw(state_ptr)) };
            return ptr::null_mut();
        }
        unsafe {
            (api.bind_on_create)(raw_view, on_create_trampoline);
            (api.bind_on_attach)(raw_view, on_attach_trampoline);
            (api.bind_on_detach)(raw_view, on_detach_trampoline);
            (api.bind_on_destroy)(raw_view, on_destroy_trampoline);
            (api.bind_release)(raw_view, on_release_trampoline);
            (api.bind_on_layout_changed)(raw_view, on_layout_changed_trampoline);
            (api.bind_on_properties_changed)(raw_view, on_properties_changed_trampoline);
            (api.bind_on_motion_event)(raw_view, on_motion_event_trampoline);
            (api.bind_on_focus_changed)(raw_view, on_focus_changed_trampoline);
            (api.bind_on_method_invoked)(raw_view, on_method_invoked_trampoline);
            (api.bind_is_scroll_enabled)(raw_view, is_scroll_enabled_trampoline);
            (api.bind_is_surface_enabled)(raw_view, is_surface_enabled_trampoline);
            (api.bind_surface_buffer_mode)(raw_view, surface_buffer_mode_trampoline);
        }
        raw_view
    }));
    result.unwrap_or_else(|_| {
        eprintln!("[lynx-native-view] panic in native view factory; returning null");
        ptr::null_mut()
    })
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
fn with_state<R>(
    raw_view: *mut LynxNativeViewOpaque,
    user_data: *mut c_void,
    default: R,
    f: impl FnOnce(&mut dyn NativeView, &NativeViewContext) -> R,
) -> R {
    let Some(raw_nn) = NonNull::new(raw_view) else {
        return default;
    };
    if user_data.is_null() {
        return default;
    }
    let state = unsafe { &mut *user_data.cast::<NativeViewState>() };
    if state.poisoned {
        return default;
    }
    let ctx = NativeViewContext::from_raw(raw_nn, state.api);
    match catch_unwind(AssertUnwindSafe(|| f(state.view.as_mut(), &ctx))) {
        Ok(value) => value,
        Err(_) => {
            state.poisoned = true;
            eprintln!("[lynx-native-view] panic in NativeView callback; poisoning instance");
            default
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
unsafe extern "C" fn on_create_trampoline(
    raw_view: *mut LynxNativeViewOpaque,
    user_data: *mut c_void,
) -> bool {
    with_state(raw_view, user_data, false, |view, ctx| view.on_create(ctx))
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
unsafe extern "C" fn on_attach_trampoline(
    raw_view: *mut LynxNativeViewOpaque,
    user_data: *mut c_void,
) {
    with_state(raw_view, user_data, (), |view, ctx| view.on_attach(ctx));
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
unsafe extern "C" fn on_detach_trampoline(
    raw_view: *mut LynxNativeViewOpaque,
    user_data: *mut c_void,
) {
    with_state(raw_view, user_data, (), |view, ctx| view.on_detach(ctx));
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
unsafe extern "C" fn on_destroy_trampoline(
    raw_view: *mut LynxNativeViewOpaque,
    user_data: *mut c_void,
) {
    with_state(raw_view, user_data, (), |view, ctx| view.on_destroy(ctx));
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
unsafe extern "C" fn on_release_trampoline(
    _raw_view: *mut LynxNativeViewOpaque,
    user_data: *mut c_void,
) {
    if user_data.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
        drop(Box::from_raw(user_data.cast::<NativeViewState>()));
    }));
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
unsafe extern "C" fn on_layout_changed_trampoline(
    raw_view: *mut LynxNativeViewOpaque,
    user_data: *mut c_void,
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    pixel_ratio: f32,
) {
    let layout = NativeViewLayout {
        left,
        top,
        width,
        height,
        pixel_ratio,
    };
    with_state(raw_view, user_data, (), |view, ctx| {
        view.on_layout_changed(ctx, layout);
    });
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
unsafe extern "C" fn on_properties_changed_trampoline(
    raw_view: *mut LynxNativeViewOpaque,
    user_data: *mut c_void,
    attrs: LynxValue,
    events: LynxValue,
) {
    if user_data.is_null() {
        return;
    }
    let api = unsafe { (*user_data.cast::<NativeViewState>()).api };
    with_state(raw_view, user_data, (), |view, ctx| {
        let decoded_attrs = decode_lynx_map(&api, attrs);
        let decoded_events = decode_lynx_string_list(&api, events);
        view.on_properties_changed(ctx, &decoded_attrs, &decoded_events);
    });
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
unsafe extern "C" fn on_motion_event_trampoline(
    raw_view: *mut LynxNativeViewOpaque,
    user_data: *mut c_void,
    raw_event: *mut NativeViewMotionEventRaw,
) {
    if raw_event.is_null() {
        return;
    }
    let event = MotionEvent::from_raw(unsafe { &*raw_event });
    with_state(raw_view, user_data, (), |view, ctx| {
        view.on_motion_event(ctx, &event);
    });
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
unsafe extern "C" fn on_focus_changed_trampoline(
    raw_view: *mut LynxNativeViewOpaque,
    user_data: *mut c_void,
    focused: bool,
    is_leaf: bool,
) {
    with_state(raw_view, user_data, (), |view, ctx| {
        view.on_focus_changed(ctx, focused, is_leaf);
    });
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
unsafe extern "C" fn on_method_invoked_trampoline(
    raw_view: *mut LynxNativeViewOpaque,
    user_data: *mut c_void,
    method: *const c_char,
    attrs: LynxValue,
    callback: LynxNativeViewCallback,
    info: LynxNativeViewCallbackInfo,
) {
    if user_data.is_null() {
        unsafe {
            callback(
                info,
                MethodStatus::OperationError as c_int,
                LynxValue::null(),
            )
        };
        return;
    }
    let api = unsafe { (*user_data.cast::<NativeViewState>()).api };
    let method_name = if method.is_null() {
        ""
    } else {
        unsafe { CStr::from_ptr(method) }.to_str().unwrap_or("")
    };
    let reply = MethodReply::new(api, callback, info);
    // If `with_state` skips (poisoned) or catches a panic, `reply`'s `Drop` sends OperationError.
    with_state(raw_view, user_data, (), |view, ctx| {
        let params = decode_lynx_map(&api, attrs);
        view.on_method_invoked(ctx, method_name, &params, reply);
    });
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
unsafe extern "C" fn is_scroll_enabled_trampoline(
    raw_view: *mut LynxNativeViewOpaque,
    user_data: *mut c_void,
) -> bool {
    with_state(raw_view, user_data, false, |view, _| {
        view.is_scroll_enabled()
    })
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
unsafe extern "C" fn is_surface_enabled_trampoline(
    raw_view: *mut LynxNativeViewOpaque,
    user_data: *mut c_void,
) -> bool {
    with_state(raw_view, user_data, false, |view, _| {
        view.is_surface_enabled()
    })
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
unsafe extern "C" fn surface_buffer_mode_trampoline(
    raw_view: *mut LynxNativeViewOpaque,
    user_data: *mut c_void,
) -> c_int {
    with_state(
        raw_view,
        user_data,
        SurfaceBufferMode::Double as c_int,
        |view, _| view.surface_buffer_mode() as c_int,
    )
}

#[cfg(all(
    test,
    any(target_os = "macos", target_os = "linux", target_os = "windows")
))]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::ffi::{CStr, c_char, c_int, c_void};
    use std::ptr;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use lynx_host::LynxViewBuilder;
    use lynx_renderer::Status;

    use super::*;
    use crate::ffi::{
        LYNX_API_OK, LYNX_VALUE_ARRAY, LYNX_VALUE_BOOL, LYNX_VALUE_DOUBLE, LYNX_VALUE_INT32,
        LYNX_VALUE_INT64, LYNX_VALUE_MAP, LYNX_VALUE_NULL, LYNX_VALUE_STRING, LYNX_VALUE_UINT32,
        LYNX_VALUE_UINT64, LYNX_VALUE_UNDEFINED, LynxApiEnv, LynxApiStatus, LynxNativeViewCallback,
        LynxNativeViewCallbackInfo, LynxNativeViewCreator, LynxNativeViewOpaque,
        LynxSurfaceHandleOpaque, LynxValue, LynxValueIteratorCallback, LynxValueRef,
        LynxValueStorage, LynxValueType, NativeViewMotionEventRaw,
    };

    #[derive(Clone, Debug)]
    enum FakeVal {
        Null,
        Undefined,
        Bool(bool),
        Int32(i32),
        Uint32(u32),
        Int64(i64),
        Uint64(u64),
        Double(f64),
        Str(String),
        Array(Vec<FakeVal>),
        Map(BTreeMap<String, FakeVal>),
    }

    struct FakeHeapVal {
        refs: AtomicUsize,
        val: Mutex<FakeVal>,
    }

    fn alloc_fake(val: FakeVal) -> LynxValue {
        let ty = match &val {
            FakeVal::Null => LYNX_VALUE_NULL,
            FakeVal::Undefined => LYNX_VALUE_UNDEFINED,
            FakeVal::Bool(b) => {
                return LynxValue {
                    storage: LynxValueStorage { val_bool: *b },
                    r#type: LYNX_VALUE_BOOL,
                    _pad0: 0,
                    _pad1: 0,
                    _pad2: 0,
                    tag: 0,
                };
            }
            FakeVal::Int32(v) => {
                return LynxValue {
                    storage: LynxValueStorage { val_int32: *v },
                    r#type: LYNX_VALUE_INT32,
                    _pad0: 0,
                    _pad1: 0,
                    _pad2: 0,
                    tag: 0,
                };
            }
            FakeVal::Uint32(v) => {
                return LynxValue {
                    storage: LynxValueStorage { val_uint32: *v },
                    r#type: LYNX_VALUE_UINT32,
                    _pad0: 0,
                    _pad1: 0,
                    _pad2: 0,
                    tag: 0,
                };
            }
            FakeVal::Int64(v) => {
                return LynxValue {
                    storage: LynxValueStorage { val_int64: *v },
                    r#type: LYNX_VALUE_INT64,
                    _pad0: 0,
                    _pad1: 0,
                    _pad2: 0,
                    tag: 0,
                };
            }
            FakeVal::Uint64(v) => {
                return LynxValue {
                    storage: LynxValueStorage { val_uint64: *v },
                    r#type: LYNX_VALUE_UINT64,
                    _pad0: 0,
                    _pad1: 0,
                    _pad2: 0,
                    tag: 0,
                };
            }
            FakeVal::Double(v) => {
                return LynxValue {
                    storage: LynxValueStorage { val_double: *v },
                    r#type: LYNX_VALUE_DOUBLE,
                    _pad0: 0,
                    _pad1: 0,
                    _pad2: 0,
                    tag: 0,
                };
            }
            FakeVal::Str(_) => LYNX_VALUE_STRING,
            FakeVal::Array(_) => LYNX_VALUE_ARRAY,
            FakeVal::Map(_) => LYNX_VALUE_MAP,
        };
        if matches!(ty, LYNX_VALUE_NULL | LYNX_VALUE_UNDEFINED) {
            return LynxValue {
                storage: LynxValueStorage { val_uint64: 0 },
                r#type: ty,
                _pad0: 0,
                _pad1: 0,
                _pad2: 0,
                tag: 0,
            };
        }
        let boxed = Box::new(FakeHeapVal {
            refs: AtomicUsize::new(1),
            val: Mutex::new(val),
        });
        LynxValue {
            storage: LynxValueStorage {
                val_ptr: Box::into_raw(boxed).cast(),
            },
            r#type: ty,
            _pad0: 0,
            _pad1: 0,
            _pad2: 0,
            tag: 0,
        }
    }

    fn read_fake(raw: LynxValue) -> FakeVal {
        unsafe {
            match raw.r#type {
                LYNX_VALUE_NULL => FakeVal::Null,
                LYNX_VALUE_UNDEFINED => FakeVal::Undefined,
                LYNX_VALUE_BOOL => FakeVal::Bool(raw.storage.val_bool),
                LYNX_VALUE_INT32 => FakeVal::Int32(raw.storage.val_int32),
                LYNX_VALUE_UINT32 => FakeVal::Uint32(raw.storage.val_uint32),
                LYNX_VALUE_INT64 => FakeVal::Int64(raw.storage.val_int64),
                LYNX_VALUE_UINT64 => FakeVal::Uint64(raw.storage.val_uint64),
                LYNX_VALUE_DOUBLE => FakeVal::Double(raw.storage.val_double),
                LYNX_VALUE_STRING | LYNX_VALUE_ARRAY | LYNX_VALUE_MAP => {
                    let heap = &*raw.storage.val_ptr.cast::<FakeHeapVal>();
                    heap.val.lock().unwrap().clone()
                }
                _ => FakeVal::Undefined,
            }
        }
    }

    struct FakeNativeView {
        refs: AtomicUsize,
        user_data: *mut c_void,
        on_create: Option<unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void) -> bool>,
        on_attach: Option<unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void)>,
        on_detach: Option<unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void)>,
        on_destroy: Option<unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void)>,
        release_fn: Option<unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void)>,
        on_layout: Option<
            unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void, f32, f32, f32, f32, f32),
        >,
        on_props: Option<
            unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void, LynxValue, LynxValue),
        >,
        on_motion: Option<
            unsafe extern "C" fn(
                *mut LynxNativeViewOpaque,
                *mut c_void,
                *mut NativeViewMotionEventRaw,
            ),
        >,
        on_focus: Option<unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void, bool, bool)>,
        on_method: Option<
            unsafe extern "C" fn(
                *mut LynxNativeViewOpaque,
                *mut c_void,
                *const c_char,
                LynxValue,
                LynxNativeViewCallback,
                LynxNativeViewCallbackInfo,
            ),
        >,
        is_scroll: Option<unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void) -> bool>,
        is_surface: Option<unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void) -> bool>,
        buffer_mode: Option<unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void) -> c_int>,
        color_space: c_int,
        dirty_count: usize,
        focus_requests: usize,
        swap_count: usize,
        triggered_events: Vec<(String, FakeVal)>,
        dummy_surface: u8,
    }

    struct FakeBuilder {
        registered: Vec<(String, LynxNativeViewCreator, *mut c_void)>,
    }

    unsafe extern "C" fn fake_register_native_view(
        builder: *mut c_void,
        name: *const c_char,
        creator: LynxNativeViewCreator,
        opaque: *mut c_void,
    ) {
        let b = unsafe { &mut *builder.cast::<FakeBuilder>() };
        let tag = unsafe { CStr::from_ptr(name) }
            .to_string_lossy()
            .into_owned();
        b.registered.push((tag, creator, opaque));
    }

    unsafe extern "C" fn fake_nv_create(user_data: *mut c_void) -> *mut LynxNativeViewOpaque {
        let nv = Box::new(FakeNativeView {
            refs: AtomicUsize::new(1),
            user_data,
            on_create: None,
            on_attach: None,
            on_detach: None,
            on_destroy: None,
            release_fn: None,
            on_layout: None,
            on_props: None,
            on_motion: None,
            on_focus: None,
            on_method: None,
            is_scroll: None,
            is_surface: None,
            buffer_mode: None,
            color_space: 0,
            dirty_count: 0,
            focus_requests: 0,
            swap_count: 0,
            triggered_events: Vec::new(),
            dummy_surface: 42,
        });
        Box::into_raw(nv).cast()
    }

    unsafe extern "C" fn fake_nv_retain(
        view: *mut LynxNativeViewOpaque,
    ) -> *mut LynxNativeViewOpaque {
        let nv = unsafe { &*view.cast::<FakeNativeView>() };
        nv.refs.fetch_add(1, Ordering::Relaxed);
        view
    }

    unsafe extern "C" fn fake_nv_release(view: *mut LynxNativeViewOpaque) {
        let nv = unsafe { &*view.cast::<FakeNativeView>() };
        if nv.refs.fetch_sub(1, Ordering::AcqRel) == 1 {
            let mut boxed = unsafe { Box::from_raw(view.cast::<FakeNativeView>()) };
            if let Some(rel) = boxed.release_fn.take() {
                unsafe { rel(view, boxed.user_data) };
            }
        }
    }

    unsafe extern "C" fn fake_bind_on_create(
        view: *mut LynxNativeViewOpaque,
        cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void) -> bool,
    ) {
        unsafe { (*view.cast::<FakeNativeView>()).on_create = Some(cb) };
    }
    unsafe extern "C" fn fake_bind_on_attach(
        view: *mut LynxNativeViewOpaque,
        cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void),
    ) {
        unsafe { (*view.cast::<FakeNativeView>()).on_attach = Some(cb) };
    }
    unsafe extern "C" fn fake_bind_on_detach(
        view: *mut LynxNativeViewOpaque,
        cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void),
    ) {
        unsafe { (*view.cast::<FakeNativeView>()).on_detach = Some(cb) };
    }
    unsafe extern "C" fn fake_bind_on_destroy(
        view: *mut LynxNativeViewOpaque,
        cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void),
    ) {
        unsafe { (*view.cast::<FakeNativeView>()).on_destroy = Some(cb) };
    }
    unsafe extern "C" fn fake_bind_release(
        view: *mut LynxNativeViewOpaque,
        cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void),
    ) {
        unsafe { (*view.cast::<FakeNativeView>()).release_fn = Some(cb) };
    }
    unsafe extern "C" fn fake_bind_on_layout(
        view: *mut LynxNativeViewOpaque,
        cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void, f32, f32, f32, f32, f32),
    ) {
        unsafe { (*view.cast::<FakeNativeView>()).on_layout = Some(cb) };
    }
    unsafe extern "C" fn fake_bind_on_props(
        view: *mut LynxNativeViewOpaque,
        cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void, LynxValue, LynxValue),
    ) {
        unsafe { (*view.cast::<FakeNativeView>()).on_props = Some(cb) };
    }
    unsafe extern "C" fn fake_bind_on_motion(
        view: *mut LynxNativeViewOpaque,
        cb: unsafe extern "C" fn(
            *mut LynxNativeViewOpaque,
            *mut c_void,
            *mut NativeViewMotionEventRaw,
        ),
    ) {
        unsafe { (*view.cast::<FakeNativeView>()).on_motion = Some(cb) };
    }
    unsafe extern "C" fn fake_bind_on_focus(
        view: *mut LynxNativeViewOpaque,
        cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void, bool, bool),
    ) {
        unsafe { (*view.cast::<FakeNativeView>()).on_focus = Some(cb) };
    }
    unsafe extern "C" fn fake_bind_on_method(
        view: *mut LynxNativeViewOpaque,
        cb: unsafe extern "C" fn(
            *mut LynxNativeViewOpaque,
            *mut c_void,
            *const c_char,
            LynxValue,
            LynxNativeViewCallback,
            LynxNativeViewCallbackInfo,
        ),
    ) {
        unsafe { (*view.cast::<FakeNativeView>()).on_method = Some(cb) };
    }
    unsafe extern "C" fn fake_bind_is_scroll(
        view: *mut LynxNativeViewOpaque,
        cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void) -> bool,
    ) {
        unsafe { (*view.cast::<FakeNativeView>()).is_scroll = Some(cb) };
    }
    unsafe extern "C" fn fake_bind_is_surface(
        view: *mut LynxNativeViewOpaque,
        cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void) -> bool,
    ) {
        unsafe { (*view.cast::<FakeNativeView>()).is_surface = Some(cb) };
    }
    unsafe extern "C" fn fake_bind_buffer_mode(
        view: *mut LynxNativeViewOpaque,
        cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void) -> c_int,
    ) {
        unsafe { (*view.cast::<FakeNativeView>()).buffer_mode = Some(cb) };
    }
    unsafe extern "C" fn fake_present_surface(
        _view: *mut LynxNativeViewOpaque,
        width: c_int,
        height: c_int,
        _transform: *const f32,
        handle: *mut LynxSurfaceHandleOpaque,
    ) -> bool {
        width > 0 && height > 0 && !handle.is_null()
    }
    unsafe extern "C" fn fake_acquire_surface(
        view: *mut LynxNativeViewOpaque,
        width: c_int,
        height: c_int,
    ) -> *mut LynxSurfaceHandleOpaque {
        if width <= 0 || height <= 0 {
            return ptr::null_mut();
        }
        let nv = unsafe { &mut *view.cast::<FakeNativeView>() };
        (&mut nv.dummy_surface as *mut u8).cast()
    }
    unsafe extern "C" fn fake_swap_back(view: *mut LynxNativeViewOpaque) -> bool {
        let nv = unsafe { &mut *view.cast::<FakeNativeView>() };
        nv.swap_count += 1;
        true
    }
    unsafe extern "C" fn fake_trigger_event(
        view: *mut LynxNativeViewOpaque,
        name: *const c_char,
        params: LynxValue,
    ) {
        let nv = unsafe { &mut *view.cast::<FakeNativeView>() };
        let event_name = unsafe { CStr::from_ptr(name) }
            .to_string_lossy()
            .into_owned();
        let val = read_fake(params);
        unsafe { fake_val_remove_ref(ptr::null_mut(), params, ptr::null_mut()) };
        nv.triggered_events.push((event_name, val));
    }
    unsafe extern "C" fn fake_request_focus(view: *mut LynxNativeViewOpaque) {
        unsafe { (*view.cast::<FakeNativeView>()).focus_requests += 1 };
    }
    unsafe extern "C" fn fake_mark_dirty(view: *mut LynxNativeViewOpaque) {
        unsafe { (*view.cast::<FakeNativeView>()).dirty_count += 1 };
    }
    unsafe extern "C" fn fake_set_color_space(view: *mut LynxNativeViewOpaque, cs: c_int) -> bool {
        unsafe { (*view.cast::<FakeNativeView>()).color_space = cs };
        true
    }
    unsafe extern "C" fn fake_get_color_space(view: *mut LynxNativeViewOpaque) -> c_int {
        unsafe { (*view.cast::<FakeNativeView>()).color_space }
    }

    unsafe extern "C" fn fake_val_typeof(
        _env: LynxApiEnv,
        val: LynxValue,
        out: *mut LynxValueType,
    ) -> LynxApiStatus {
        unsafe { *out = val.r#type };
        LYNX_API_OK
    }
    unsafe extern "C" fn fake_val_create_null(
        _env: LynxApiEnv,
        out: *mut LynxValue,
    ) -> LynxApiStatus {
        unsafe { *out = alloc_fake(FakeVal::Null) };
        LYNX_API_OK
    }
    unsafe extern "C" fn fake_val_create_bool(
        _env: LynxApiEnv,
        v: bool,
        out: *mut LynxValue,
    ) -> LynxApiStatus {
        unsafe { *out = alloc_fake(FakeVal::Bool(v)) };
        LYNX_API_OK
    }
    unsafe extern "C" fn fake_val_create_double(
        _env: LynxApiEnv,
        v: f64,
        out: *mut LynxValue,
    ) -> LynxApiStatus {
        unsafe { *out = alloc_fake(FakeVal::Double(v)) };
        LYNX_API_OK
    }
    unsafe extern "C" fn fake_val_create_i64(
        _env: LynxApiEnv,
        v: i64,
        out: *mut LynxValue,
    ) -> LynxApiStatus {
        unsafe { *out = alloc_fake(FakeVal::Int64(v)) };
        LYNX_API_OK
    }
    unsafe extern "C" fn fake_val_create_u64(
        _env: LynxApiEnv,
        v: u64,
        out: *mut LynxValue,
    ) -> LynxApiStatus {
        unsafe { *out = alloc_fake(FakeVal::Uint64(v)) };
        LYNX_API_OK
    }
    unsafe extern "C" fn fake_val_create_str(
        _env: LynxApiEnv,
        s: *const c_char,
        len: usize,
        out: *mut LynxValue,
    ) -> LynxApiStatus {
        assert!(!s.is_null(), "string pointer must not be null");
        // Mirror upstream `lynx_value_create_string_utf8`, which ignores `len` and reads a
        // NUL-terminated C string.
        assert_eq!(
            unsafe { *s.add(len) },
            0,
            "lynx_value_create_string_utf8 requires NUL-terminated string input"
        );
        let text = unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned();
        assert_eq!(text.len(), len);
        unsafe { *out = alloc_fake(FakeVal::Str(text)) };
        LYNX_API_OK
    }
    unsafe extern "C" fn fake_val_create_map(
        _env: LynxApiEnv,
        out: *mut LynxValue,
    ) -> LynxApiStatus {
        unsafe { *out = alloc_fake(FakeVal::Map(BTreeMap::new())) };
        LYNX_API_OK
    }
    unsafe extern "C" fn fake_val_create_array(
        _env: LynxApiEnv,
        out: *mut LynxValue,
    ) -> LynxApiStatus {
        unsafe { *out = alloc_fake(FakeVal::Array(Vec::new())) };
        LYNX_API_OK
    }
    unsafe extern "C" fn fake_val_get_bool(
        _env: LynxApiEnv,
        val: LynxValue,
        out: *mut bool,
    ) -> LynxApiStatus {
        unsafe { *out = val.storage.val_bool };
        LYNX_API_OK
    }
    unsafe extern "C" fn fake_val_get_double(
        _env: LynxApiEnv,
        val: LynxValue,
        out: *mut f64,
    ) -> LynxApiStatus {
        unsafe { *out = val.storage.val_double };
        LYNX_API_OK
    }
    unsafe extern "C" fn fake_val_get_i32(
        _env: LynxApiEnv,
        val: LynxValue,
        out: *mut i32,
    ) -> LynxApiStatus {
        unsafe { *out = val.storage.val_int32 };
        LYNX_API_OK
    }
    unsafe extern "C" fn fake_val_get_u32(
        _env: LynxApiEnv,
        val: LynxValue,
        out: *mut u32,
    ) -> LynxApiStatus {
        unsafe { *out = val.storage.val_uint32 };
        LYNX_API_OK
    }
    unsafe extern "C" fn fake_val_get_i64(
        _env: LynxApiEnv,
        val: LynxValue,
        out: *mut i64,
    ) -> LynxApiStatus {
        unsafe { *out = val.storage.val_int64 };
        LYNX_API_OK
    }
    unsafe extern "C" fn fake_val_get_u64(
        _env: LynxApiEnv,
        val: LynxValue,
        out: *mut u64,
    ) -> LynxApiStatus {
        unsafe { *out = val.storage.val_uint64 };
        LYNX_API_OK
    }
    unsafe extern "C" fn fake_val_get_str(
        _env: LynxApiEnv,
        val: LynxValue,
        buf: *mut c_char,
        bufsize: usize,
        result: *mut usize,
    ) -> LynxApiStatus {
        let FakeVal::Str(s) = read_fake(val) else {
            return 1;
        };
        let bytes = s.as_bytes();
        if buf.is_null() {
            unsafe { *result = bytes.len() };
            return LYNX_API_OK;
        }
        let copy_len = bytes.len().min(bufsize.saturating_sub(1));
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), buf.cast::<u8>(), copy_len);
            *buf.add(copy_len) = 0;
            *result = copy_len;
        }
        LYNX_API_OK
    }
    unsafe extern "C" fn fake_val_array_len(
        _env: LynxApiEnv,
        val: LynxValue,
        out: *mut u32,
    ) -> LynxApiStatus {
        let FakeVal::Array(items) = read_fake(val) else {
            return 1;
        };
        unsafe { *out = items.len() as u32 };
        LYNX_API_OK
    }
    unsafe extern "C" fn fake_val_set_elem(
        _env: LynxApiEnv,
        obj: LynxValue,
        index: u32,
        val: LynxValue,
    ) -> LynxApiStatus {
        let heap = unsafe { &*obj.storage.val_ptr.cast::<FakeHeapVal>() };
        let mut guard = heap.val.lock().unwrap();
        let FakeVal::Array(items) = &mut *guard else {
            return 1;
        };
        let idx = index as usize;
        if idx >= items.len() {
            items.resize(idx + 1, FakeVal::Null);
        }
        items[idx] = read_fake(val);
        LYNX_API_OK
    }
    unsafe extern "C" fn fake_val_get_elem(
        _env: LynxApiEnv,
        obj: LynxValue,
        index: u32,
        out: *mut LynxValue,
    ) -> LynxApiStatus {
        let FakeVal::Array(items) = read_fake(obj) else {
            return 1;
        };
        let Some(item) = items.get(index as usize) else {
            return 1;
        };
        unsafe { *out = alloc_fake(item.clone()) };
        LYNX_API_OK
    }
    unsafe extern "C" fn fake_val_set_prop(
        _env: LynxApiEnv,
        obj: LynxValue,
        name: *const c_char,
        val: LynxValue,
    ) -> LynxApiStatus {
        let key = unsafe { CStr::from_ptr(name) }
            .to_string_lossy()
            .into_owned();
        let heap = unsafe { &*obj.storage.val_ptr.cast::<FakeHeapVal>() };
        let mut guard = heap.val.lock().unwrap();
        let FakeVal::Map(map) = &mut *guard else {
            return 1;
        };
        map.insert(key, read_fake(val));
        LYNX_API_OK
    }
    unsafe extern "C" fn fake_val_iterate(
        env: LynxApiEnv,
        obj: LynxValue,
        cb: LynxValueIteratorCallback,
        pfunc: *mut c_void,
        raw_data: *mut c_void,
    ) -> LynxApiStatus {
        let FakeVal::Map(map) = read_fake(obj) else {
            return 1;
        };
        for (k, v) in map {
            let rk = alloc_fake(FakeVal::Str(k));
            let rv = alloc_fake(v);
            unsafe { cb(env, rk, rv, pfunc, raw_data) };
            unsafe {
                fake_val_remove_ref(env, rk, ptr::null_mut());
                fake_val_remove_ref(env, rv, ptr::null_mut());
            }
        }
        LYNX_API_OK
    }
    unsafe extern "C" fn fake_val_remove_ref(
        _env: LynxApiEnv,
        val: LynxValue,
        _ref: LynxValueRef,
    ) -> LynxApiStatus {
        if matches!(
            val.r#type,
            LYNX_VALUE_STRING | LYNX_VALUE_ARRAY | LYNX_VALUE_MAP
        ) {
            let ptr = unsafe { val.storage.val_ptr }.cast::<FakeHeapVal>();
            if !ptr.is_null() {
                let heap = unsafe { &*ptr };
                if heap.refs.fetch_sub(1, Ordering::AcqRel) == 1 {
                    unsafe { drop(Box::from_raw(ptr)) };
                }
            }
        }
        LYNX_API_OK
    }

    fn fake_native_view_api() -> NativeViewApi {
        NativeViewApi {
            view_builder_register_native_view: fake_register_native_view,
            create: fake_nv_create,
            retain: fake_nv_retain,
            release: fake_nv_release,
            bind_on_create: fake_bind_on_create,
            bind_on_attach: fake_bind_on_attach,
            bind_on_detach: fake_bind_on_detach,
            bind_on_destroy: fake_bind_on_destroy,
            bind_release: fake_bind_release,
            bind_on_layout_changed: fake_bind_on_layout,
            bind_on_properties_changed: fake_bind_on_props,
            bind_on_motion_event: fake_bind_on_motion,
            bind_on_focus_changed: fake_bind_on_focus,
            bind_on_method_invoked: fake_bind_on_method,
            bind_is_scroll_enabled: fake_bind_is_scroll,
            bind_is_surface_enabled: fake_bind_is_surface,
            bind_surface_buffer_mode: fake_bind_buffer_mode,
            present_surface: fake_present_surface,
            acquire_surface: fake_acquire_surface,
            acquire_surface_for_sync_draw: None,
            acquire_surface_with_transform: None,
            swap_back: fake_swap_back,
            trigger_event: fake_trigger_event,
            request_focus: fake_request_focus,
            mark_dirty: fake_mark_dirty,
            set_surface_color_space: Some(fake_set_color_space),
            get_surface_color_space: Some(fake_get_color_space),
            value_typeof: fake_val_typeof,
            value_create_null: fake_val_create_null,
            value_create_bool: fake_val_create_bool,
            value_create_double: fake_val_create_double,
            value_create_int64: fake_val_create_i64,
            value_create_uint64: fake_val_create_u64,
            value_create_string_utf8: fake_val_create_str,
            value_create_map: fake_val_create_map,
            value_create_array: fake_val_create_array,
            value_get_bool: fake_val_get_bool,
            value_get_double: fake_val_get_double,
            value_get_int32: fake_val_get_i32,
            value_get_uint32: fake_val_get_u32,
            value_get_int64: fake_val_get_i64,
            value_get_uint64: fake_val_get_u64,
            value_get_string_utf8: fake_val_get_str,
            value_get_array_length: fake_val_array_len,
            value_set_element: fake_val_set_elem,
            value_get_element: fake_val_get_elem,
            value_set_named_property: fake_val_set_prop,
            value_iterate: fake_val_iterate,
            value_remove_reference: fake_val_remove_ref,
        }
    }

    struct RecordingView {
        log: Arc<Mutex<Vec<String>>>,
        dropped: Arc<AtomicBool>,
        held_handle: Option<NativeViewHandle>,
    }

    impl Drop for RecordingView {
        fn drop(&mut self) {
            self.dropped.store(true, Ordering::SeqCst);
        }
    }

    impl NativeView for RecordingView {
        fn is_scroll_enabled(&self) -> bool {
            true
        }
        fn is_surface_enabled(&self) -> bool {
            true
        }
        fn surface_buffer_mode(&self) -> SurfaceBufferMode {
            SurfaceBufferMode::Triple
        }
        fn on_create(&mut self, ctx: &NativeViewContext) -> bool {
            self.log.lock().unwrap().push("create".to_owned());
            let _ = ctx.set_surface_color_space(SurfaceColorSpace::DisplayP3);
            assert_eq!(ctx.surface_color_space(), SurfaceColorSpace::DisplayP3);
            true
        }
        fn on_attach(&mut self, ctx: &NativeViewContext) {
            self.log.lock().unwrap().push("attach".to_owned());
            self.held_handle = Some(ctx.handle());
        }
        fn on_detach(&mut self, _ctx: &NativeViewContext) {
            self.log.lock().unwrap().push("detach".to_owned());
            self.held_handle = None;
        }
        fn on_destroy(&mut self, _ctx: &NativeViewContext) {
            self.log.lock().unwrap().push("destroy".to_owned());
        }
        fn on_layout_changed(&mut self, ctx: &NativeViewContext, layout: NativeViewLayout) {
            self.log.lock().unwrap().push(format!(
                "layout:{}x{}@{}",
                layout.width, layout.height, layout.pixel_ratio
            ));
            let surface = ctx
                .acquire_surface(
                    layout.physical_width() as i32,
                    layout.physical_height() as i32,
                )
                .expect("acquire surface");
            assert!(unsafe { ctx.present_surface(10, 10, None, surface) });
            assert!(ctx.swap_back());
            ctx.mark_dirty();
        }
        fn on_properties_changed(
            &mut self,
            _ctx: &NativeViewContext,
            attrs: &NativeValueMap,
            events: &[String],
        ) {
            let color = attrs
                .get("color")
                .and_then(NativeValue::as_str)
                .unwrap_or("none");
            self.log
                .lock()
                .unwrap()
                .push(format!("props:{color}:events={}", events.join(",")));
        }
        fn on_motion_event(&mut self, ctx: &NativeViewContext, event: &MotionEvent) {
            self.log.lock().unwrap().push(format!(
                "motion:{:?}@{},{}",
                event.event_type, event.x, event.y
            ));
            ctx.request_focus();
            let mut payload = NativeValueMap::new();
            payload.insert("x".to_owned(), NativeValue::Float(f64::from(event.x)));
            ctx.trigger_event("press", payload).expect("trigger event");
        }
        fn on_focus_changed(&mut self, _ctx: &NativeViewContext, focused: bool, is_leaf: bool) {
            self.log
                .lock()
                .unwrap()
                .push(format!("focus:{focused}:{is_leaf}"));
        }
        fn on_method_invoked(
            &mut self,
            _ctx: &NativeViewContext,
            method: &str,
            params: &NativeValueMap,
            reply: MethodReply,
        ) {
            let step = params
                .get("step")
                .and_then(NativeValue::as_i64)
                .unwrap_or(0);
            self.log
                .lock()
                .unwrap()
                .push(format!("method:{method}:step={step}"));
            let mut res = NativeValueMap::new();
            res.insert("echo".to_owned(), NativeValue::Int(step * 2));
            reply.ok(NativeValue::Map(res));
        }
    }

    thread_local! {
        static LAST_REPLY: RefCell<Option<(c_int, FakeVal)>> = const { RefCell::new(None) };
    }

    unsafe extern "C" fn capture_method_reply(
        _info: LynxNativeViewCallbackInfo,
        code: c_int,
        data: LynxValue,
    ) {
        let val = read_fake(data);
        unsafe { fake_val_remove_ref(ptr::null_mut(), data, ptr::null_mut()) };
        LAST_REPLY.with(|slot| *slot.borrow_mut() = Some((code, val)));
    }

    #[test]
    fn registers_and_drives_full_native_view_lifecycle() {
        let log = Arc::new(Mutex::new(Vec::<String>::new()));
        let dropped = Arc::new(AtomicBool::new(false));
        let mut fake_builder = FakeBuilder {
            registered: Vec::new(),
        };
        let mut retained = Vec::new();
        {
            let mut builder = unsafe {
                LynxViewBuilder::from_raw_parts(
                    (&mut fake_builder as *mut FakeBuilder).cast(),
                    &mut retained,
                )
            };
            let log_clone = Arc::clone(&log);
            let dropped_clone = Arc::clone(&dropped);
            register_native_view_with_api(
                &mut builder,
                "x-demo",
                fake_native_view_api(),
                move || RecordingView {
                    log: Arc::clone(&log_clone),
                    dropped: Arc::clone(&dropped_clone),
                    held_handle: None,
                },
            )
            .expect("register native view");
        }

        assert_eq!(fake_builder.registered.len(), 1);
        let (tag, creator, opaque) = &fake_builder.registered[0];
        assert_eq!(tag, "x-demo");

        let raw_view = unsafe { creator(*opaque) };
        assert!(!raw_view.is_null());
        let nv = unsafe { &mut *raw_view.cast::<FakeNativeView>() };

        assert!(unsafe { (nv.is_scroll.unwrap())(raw_view, nv.user_data) });
        assert!(unsafe { (nv.is_surface.unwrap())(raw_view, nv.user_data) });
        assert_eq!(
            unsafe { (nv.buffer_mode.unwrap())(raw_view, nv.user_data) },
            SurfaceBufferMode::Triple as c_int
        );
        assert!(unsafe { (nv.on_create.unwrap())(raw_view, nv.user_data) });
        unsafe { (nv.on_attach.unwrap())(raw_view, nv.user_data) };
        // `on_attach` retained an extra handle, so refcount is 2.
        assert_eq!(nv.refs.load(Ordering::Relaxed), 2);

        unsafe { (nv.on_layout.unwrap())(raw_view, nv.user_data, 0.0, 0.0, 120.0, 60.0, 2.0) };

        let mut raw_attrs_map = BTreeMap::new();
        raw_attrs_map.insert("color".to_owned(), FakeVal::Str("#ff00aa".to_owned()));
        let raw_attrs = alloc_fake(FakeVal::Map(raw_attrs_map));
        let raw_events = alloc_fake(FakeVal::Array(vec![FakeVal::Str("press".to_owned())]));
        unsafe { (nv.on_props.unwrap())(raw_view, nv.user_data, raw_attrs, raw_events) };
        unsafe {
            fake_val_remove_ref(ptr::null_mut(), raw_attrs, ptr::null_mut());
            fake_val_remove_ref(ptr::null_mut(), raw_events, ptr::null_mut());
        }

        let mut motion = NativeViewMotionEventRaw {
            timestamp: 100,
            event_type: 1,
            device: 1,
            signal_kind: 0,
            pointer_id: 1,
            device_id: 0,
            buttons: MouseButtons::PRIMARY.bits(),
            x: 12.5,
            y: 24.0,
            page_x: 12.5,
            page_y: 24.0,
            delta_x: 0.0,
            delta_y: 0.0,
            scale: 1.0,
            alt_key: 0,
            ctrl_key: 0,
            shift_key: 0,
            meta_key: 0,
        };
        unsafe { (nv.on_motion.unwrap())(raw_view, nv.user_data, &mut motion) };
        unsafe { (nv.on_focus.unwrap())(raw_view, nv.user_data, true, true) };

        let mut method_params_map = BTreeMap::new();
        method_params_map.insert("step".to_owned(), FakeVal::Int32(21));
        let raw_params = alloc_fake(FakeVal::Map(method_params_map));
        unsafe {
            (nv.on_method.unwrap())(
                raw_view,
                nv.user_data,
                c"double".as_ptr(),
                raw_params,
                capture_method_reply,
                LynxNativeViewCallbackInfo {
                    impl_ptr: ptr::null_mut(),
                    callback_id: 7,
                },
            );
            fake_val_remove_ref(ptr::null_mut(), raw_params, ptr::null_mut());
        }

        LAST_REPLY.with(|slot| {
            let (code, val) = slot.borrow_mut().take().expect("method reply");
            assert_eq!(code, MethodStatus::Success as c_int);
            let FakeVal::Map(map) = val else {
                panic!("expected map reply");
            };
            assert!(matches!(map.get("echo"), Some(FakeVal::Int64(42))));
        });

        assert_eq!(nv.dirty_count, 1);
        assert_eq!(nv.focus_requests, 1);
        assert_eq!(nv.swap_count, 1);
        assert_eq!(nv.triggered_events.len(), 1);
        assert_eq!(nv.triggered_events[0].0, "press");

        unsafe { (nv.on_detach.unwrap())(raw_view, nv.user_data) };
        assert_eq!(nv.refs.load(Ordering::Relaxed), 1);
        unsafe { (nv.on_destroy.unwrap())(raw_view, nv.user_data) };
        assert!(!dropped.load(Ordering::SeqCst));

        // Final release invokes `bind_release` and drops the Rust `NativeView`.
        unsafe { fake_nv_release(raw_view) };
        assert!(dropped.load(Ordering::SeqCst));

        assert_eq!(
            *log.lock().unwrap(),
            vec![
                "create",
                "attach",
                "layout:120x60@2",
                "props:#ff00aa:events=press",
                "motion:Down@12.5,24",
                "focus:true:true",
                "method:double:step=21",
                "detach",
                "destroy",
            ]
        );
        drop(retained);
    }

    #[test]
    fn rejects_invalid_tags_and_null_builder() {
        let mut fake_builder = FakeBuilder {
            registered: Vec::new(),
        };
        let mut retained = Vec::new();
        let mut builder = unsafe {
            LynxViewBuilder::from_raw_parts(
                (&mut fake_builder as *mut FakeBuilder).cast(),
                &mut retained,
            )
        };
        struct Dummy;
        impl NativeView for Dummy {}

        let err = register_native_view_with_api(&mut builder, "", fake_native_view_api(), || Dummy)
            .expect_err("empty tag should fail");
        assert_eq!(err.status, Status::InvalidArgument);

        let err =
            register_native_view_with_api(&mut builder, "bad\0tag", fake_native_view_api(), || {
                Dummy
            })
            .expect_err("interior nul should fail");
        assert_eq!(err.status, Status::InvalidArgument);

        let mut null_retained = Vec::new();
        let mut null_builder =
            unsafe { LynxViewBuilder::from_raw_parts(ptr::null_mut(), &mut null_retained) };
        let err = register_native_view_with_api(
            &mut null_builder,
            "x-demo",
            fake_native_view_api(),
            || Dummy,
        )
        .expect_err("null builder should fail");
        assert_eq!(err.status, Status::InvalidArgument);
    }

    #[test]
    fn contains_panics_and_completes_abandoned_method_replies() {
        struct PanickingView;
        impl NativeView for PanickingView {
            fn on_method_invoked(
                &mut self,
                _ctx: &NativeViewContext,
                _method: &str,
                _params: &NativeValueMap,
                _reply: MethodReply,
            ) {
                panic!("boom inside native view");
            }
        }

        let mut fake_builder = FakeBuilder {
            registered: Vec::new(),
        };
        let mut retained = Vec::new();
        {
            let mut builder = unsafe {
                LynxViewBuilder::from_raw_parts(
                    (&mut fake_builder as *mut FakeBuilder).cast(),
                    &mut retained,
                )
            };
            register_native_view_with_api(&mut builder, "x-panic", fake_native_view_api(), || {
                PanickingView
            })
            .expect("register");
        }
        let (_, creator, opaque) = fake_builder.registered[0];
        let raw_view = unsafe { creator(opaque) };
        let nv = unsafe { &mut *raw_view.cast::<FakeNativeView>() };

        let raw_params = alloc_fake(FakeVal::Map(BTreeMap::new()));
        unsafe {
            (nv.on_method.unwrap())(
                raw_view,
                nv.user_data,
                c"explode".as_ptr(),
                raw_params,
                capture_method_reply,
                LynxNativeViewCallbackInfo {
                    impl_ptr: ptr::null_mut(),
                    callback_id: 99,
                },
            );
            fake_val_remove_ref(ptr::null_mut(), raw_params, ptr::null_mut());
        }

        LAST_REPLY.with(|slot| {
            let (code, _) = slot.borrow_mut().take().expect("drop guard should reply");
            assert_eq!(code, MethodStatus::OperationError as c_int);
        });

        unsafe { fake_nv_release(raw_view) };
    }
}
