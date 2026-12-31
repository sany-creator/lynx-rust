//! Raw C ABI bindings for Clay's `lynx_native_view_*` and `lynx_value_*` embedder functions.

use std::ffi::{c_char, c_int, c_void};

#[repr(C)]
pub(crate) struct LynxNativeViewOpaque {
    _private: [u8; 0],
}

#[repr(C)]
pub(crate) struct LynxSurfaceHandleOpaque {
    _private: [u8; 0],
}

pub(crate) type LynxApiEnv = *mut c_void;
pub(crate) type LynxValueRef = *mut c_void;
pub(crate) type LynxApiStatus = c_int;
pub(crate) type LynxValueType = u8;

pub(crate) const LYNX_API_OK: LynxApiStatus = 0;

pub(crate) const LYNX_VALUE_NULL: LynxValueType = 0;
pub(crate) const LYNX_VALUE_UNDEFINED: LynxValueType = 1;
pub(crate) const LYNX_VALUE_BOOL: LynxValueType = 2;
pub(crate) const LYNX_VALUE_DOUBLE: LynxValueType = 3;
pub(crate) const LYNX_VALUE_INT32: LynxValueType = 4;
pub(crate) const LYNX_VALUE_UINT32: LynxValueType = 5;
pub(crate) const LYNX_VALUE_INT64: LynxValueType = 6;
pub(crate) const LYNX_VALUE_UINT64: LynxValueType = 7;
pub(crate) const LYNX_VALUE_NAN: LynxValueType = 8;
pub(crate) const LYNX_VALUE_STRING: LynxValueType = 9;
pub(crate) const LYNX_VALUE_ARRAY: LynxValueType = 10;
pub(crate) const LYNX_VALUE_MAP: LynxValueType = 11;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) union LynxValueStorage {
    pub(crate) val_bool: bool,
    pub(crate) val_double: f64,
    pub(crate) val_int32: i32,
    pub(crate) val_uint32: u32,
    pub(crate) val_int64: i64,
    pub(crate) val_uint64: u64,
    pub(crate) val_ptr: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct LynxValue {
    pub(crate) storage: LynxValueStorage,
    pub(crate) r#type: LynxValueType,
    pub(crate) _pad0: u8,
    pub(crate) _pad1: u8,
    pub(crate) _pad2: u8,
    pub(crate) tag: i32,
}

const _: () = assert!(std::mem::size_of::<LynxValue>() == 16);

impl LynxValue {
    pub(crate) const fn null() -> Self {
        Self {
            storage: LynxValueStorage { val_uint64: 0 },
            r#type: LYNX_VALUE_NULL,
            _pad0: 0,
            _pad1: 0,
            _pad2: 0,
            tag: 0,
        }
    }

    pub(crate) const fn undefined() -> Self {
        Self {
            storage: LynxValueStorage { val_uint64: 0 },
            r#type: LYNX_VALUE_UNDEFINED,
            _pad0: 0,
            _pad1: 0,
            _pad2: 0,
            tag: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct NativeViewMotionEventRaw {
    pub(crate) timestamp: u64,
    pub(crate) event_type: c_int,
    pub(crate) device: c_int,
    pub(crate) signal_kind: c_int,
    pub(crate) pointer_id: c_int,
    pub(crate) device_id: c_int,
    pub(crate) buttons: u32,
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) page_x: f32,
    pub(crate) page_y: f32,
    pub(crate) delta_x: f32,
    pub(crate) delta_y: f32,
    pub(crate) scale: f64,
    pub(crate) alt_key: u8,
    pub(crate) ctrl_key: u8,
    pub(crate) shift_key: u8,
    pub(crate) meta_key: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct LynxNativeViewCallbackInfo {
    pub(crate) impl_ptr: *mut c_void,
    pub(crate) callback_id: i64,
}

pub(crate) type LynxNativeViewCreator =
    unsafe extern "C" fn(opaque: *mut c_void) -> *mut LynxNativeViewOpaque;
pub(crate) type LynxNativeViewCallback =
    unsafe extern "C" fn(info: LynxNativeViewCallbackInfo, code: c_int, data: LynxValue);
pub(crate) type LynxValueIteratorCallback = unsafe extern "C" fn(
    env: LynxApiEnv,
    key: LynxValue,
    val: LynxValue,
    pfunc: *mut c_void,
    raw_data: *mut c_void,
);

pub(crate) type ViewBuilderRegisterNativeViewFn = unsafe extern "C" fn(
    builder: *mut c_void,
    name: *const c_char,
    creator: LynxNativeViewCreator,
    opaque: *mut c_void,
);

pub(crate) type NativeViewCreateFn =
    unsafe extern "C" fn(user_data: *mut c_void) -> *mut LynxNativeViewOpaque;
pub(crate) type NativeViewRetainFn =
    unsafe extern "C" fn(view: *mut LynxNativeViewOpaque) -> *mut LynxNativeViewOpaque;
pub(crate) type NativeViewReleaseFn = unsafe extern "C" fn(view: *mut LynxNativeViewOpaque);
pub(crate) type NativeViewBindOnCreateFn = unsafe extern "C" fn(
    view: *mut LynxNativeViewOpaque,
    cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void) -> bool,
);
pub(crate) type NativeViewBindLifecycleFn = unsafe extern "C" fn(
    view: *mut LynxNativeViewOpaque,
    cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void),
);
pub(crate) type NativeViewBindOnLayoutChangedFn = unsafe extern "C" fn(
    view: *mut LynxNativeViewOpaque,
    cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void, f32, f32, f32, f32, f32),
);
pub(crate) type NativeViewBindOnPropertiesChangedFn = unsafe extern "C" fn(
    view: *mut LynxNativeViewOpaque,
    cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void, LynxValue, LynxValue),
);
pub(crate) type NativeViewBindOnMotionEventFn = unsafe extern "C" fn(
    view: *mut LynxNativeViewOpaque,
    cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void, *mut NativeViewMotionEventRaw),
);
pub(crate) type NativeViewBindOnFocusChangedFn = unsafe extern "C" fn(
    view: *mut LynxNativeViewOpaque,
    cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void, bool, bool),
);
pub(crate) type NativeViewBindOnMethodInvokedFn = unsafe extern "C" fn(
    view: *mut LynxNativeViewOpaque,
    cb: unsafe extern "C" fn(
        *mut LynxNativeViewOpaque,
        *mut c_void,
        *const c_char,
        LynxValue,
        LynxNativeViewCallback,
        LynxNativeViewCallbackInfo,
    ),
);
pub(crate) type NativeViewBindBoolQueryFn = unsafe extern "C" fn(
    view: *mut LynxNativeViewOpaque,
    cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void) -> bool,
);
pub(crate) type NativeViewBindSurfaceBufferModeFn = unsafe extern "C" fn(
    view: *mut LynxNativeViewOpaque,
    cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void) -> c_int,
);
pub(crate) type NativeViewPresentSurfaceFn = unsafe extern "C" fn(
    view: *mut LynxNativeViewOpaque,
    width: c_int,
    height: c_int,
    transform: *const f32,
    handle: *mut LynxSurfaceHandleOpaque,
) -> bool;
pub(crate) type NativeViewAcquireSurfaceFn = unsafe extern "C" fn(
    view: *mut LynxNativeViewOpaque,
    width: c_int,
    height: c_int,
) -> *mut LynxSurfaceHandleOpaque;
pub(crate) type NativeViewAcquireSurfaceWithTransformFn =
    unsafe extern "C" fn(
        view: *mut LynxNativeViewOpaque,
        width: c_int,
        height: c_int,
        transform: *const f32,
    ) -> *mut LynxSurfaceHandleOpaque;
pub(crate) type NativeViewSwapBackFn =
    unsafe extern "C" fn(view: *mut LynxNativeViewOpaque) -> bool;
pub(crate) type NativeViewTriggerEventFn =
    unsafe extern "C" fn(view: *mut LynxNativeViewOpaque, name: *const c_char, params: LynxValue);
pub(crate) type NativeViewVoidFn = unsafe extern "C" fn(view: *mut LynxNativeViewOpaque);
pub(crate) type NativeViewSetColorSpaceFn =
    unsafe extern "C" fn(view: *mut LynxNativeViewOpaque, color_space: c_int) -> bool;
pub(crate) type NativeViewGetColorSpaceFn =
    unsafe extern "C" fn(view: *mut LynxNativeViewOpaque) -> c_int;

pub(crate) type ValueTypeofFn =
    unsafe extern "C" fn(LynxApiEnv, LynxValue, *mut LynxValueType) -> LynxApiStatus;
pub(crate) type ValueCreateNullFn =
    unsafe extern "C" fn(LynxApiEnv, *mut LynxValue) -> LynxApiStatus;
pub(crate) type ValueCreateBoolFn =
    unsafe extern "C" fn(LynxApiEnv, bool, *mut LynxValue) -> LynxApiStatus;
pub(crate) type ValueCreateDoubleFn =
    unsafe extern "C" fn(LynxApiEnv, f64, *mut LynxValue) -> LynxApiStatus;
pub(crate) type ValueCreateInt64Fn =
    unsafe extern "C" fn(LynxApiEnv, i64, *mut LynxValue) -> LynxApiStatus;
pub(crate) type ValueCreateUint64Fn =
    unsafe extern "C" fn(LynxApiEnv, u64, *mut LynxValue) -> LynxApiStatus;
pub(crate) type ValueCreateStringUtf8Fn =
    unsafe extern "C" fn(LynxApiEnv, *const c_char, usize, *mut LynxValue) -> LynxApiStatus;
pub(crate) type ValueCreateMapFn =
    unsafe extern "C" fn(LynxApiEnv, *mut LynxValue) -> LynxApiStatus;
pub(crate) type ValueCreateArrayFn =
    unsafe extern "C" fn(LynxApiEnv, *mut LynxValue) -> LynxApiStatus;
pub(crate) type ValueGetBoolFn =
    unsafe extern "C" fn(LynxApiEnv, LynxValue, *mut bool) -> LynxApiStatus;
pub(crate) type ValueGetDoubleFn =
    unsafe extern "C" fn(LynxApiEnv, LynxValue, *mut f64) -> LynxApiStatus;
pub(crate) type ValueGetInt32Fn =
    unsafe extern "C" fn(LynxApiEnv, LynxValue, *mut i32) -> LynxApiStatus;
pub(crate) type ValueGetUint32Fn =
    unsafe extern "C" fn(LynxApiEnv, LynxValue, *mut u32) -> LynxApiStatus;
pub(crate) type ValueGetInt64Fn =
    unsafe extern "C" fn(LynxApiEnv, LynxValue, *mut i64) -> LynxApiStatus;
pub(crate) type ValueGetUint64Fn =
    unsafe extern "C" fn(LynxApiEnv, LynxValue, *mut u64) -> LynxApiStatus;
pub(crate) type ValueGetStringUtf8Fn =
    unsafe extern "C" fn(LynxApiEnv, LynxValue, *mut c_char, usize, *mut usize) -> LynxApiStatus;
pub(crate) type ValueGetArrayLengthFn =
    unsafe extern "C" fn(LynxApiEnv, LynxValue, *mut u32) -> LynxApiStatus;
pub(crate) type ValueSetElementFn =
    unsafe extern "C" fn(LynxApiEnv, LynxValue, u32, LynxValue) -> LynxApiStatus;
pub(crate) type ValueGetElementFn =
    unsafe extern "C" fn(LynxApiEnv, LynxValue, u32, *mut LynxValue) -> LynxApiStatus;
pub(crate) type ValueSetNamedPropertyFn =
    unsafe extern "C" fn(LynxApiEnv, LynxValue, *const c_char, LynxValue) -> LynxApiStatus;
pub(crate) type ValueIterateFn = unsafe extern "C" fn(
    LynxApiEnv,
    LynxValue,
    LynxValueIteratorCallback,
    *mut c_void,
    *mut c_void,
) -> LynxApiStatus;
pub(crate) type ValueRemoveReferenceFn =
    unsafe extern "C" fn(LynxApiEnv, LynxValue, LynxValueRef) -> LynxApiStatus;

/// Process-lifetime function pointers from the statically linked LynxEngine archive.
#[derive(Clone, Copy)]
pub(crate) struct NativeViewApi {
    pub(crate) view_builder_register_native_view: ViewBuilderRegisterNativeViewFn,
    pub(crate) create: NativeViewCreateFn,
    pub(crate) retain: NativeViewRetainFn,
    pub(crate) release: NativeViewReleaseFn,
    pub(crate) bind_on_create: NativeViewBindOnCreateFn,
    pub(crate) bind_on_attach: NativeViewBindLifecycleFn,
    pub(crate) bind_on_detach: NativeViewBindLifecycleFn,
    pub(crate) bind_on_destroy: NativeViewBindLifecycleFn,
    pub(crate) bind_release: NativeViewBindLifecycleFn,
    pub(crate) bind_on_layout_changed: NativeViewBindOnLayoutChangedFn,
    pub(crate) bind_on_properties_changed: NativeViewBindOnPropertiesChangedFn,
    pub(crate) bind_on_motion_event: NativeViewBindOnMotionEventFn,
    pub(crate) bind_on_focus_changed: NativeViewBindOnFocusChangedFn,
    pub(crate) bind_on_method_invoked: NativeViewBindOnMethodInvokedFn,
    pub(crate) bind_is_scroll_enabled: NativeViewBindBoolQueryFn,
    pub(crate) bind_is_surface_enabled: NativeViewBindBoolQueryFn,
    pub(crate) bind_surface_buffer_mode: NativeViewBindSurfaceBufferModeFn,
    pub(crate) present_surface: NativeViewPresentSurfaceFn,
    pub(crate) acquire_surface: NativeViewAcquireSurfaceFn,
    pub(crate) acquire_surface_for_sync_draw: Option<NativeViewAcquireSurfaceFn>,
    pub(crate) acquire_surface_with_transform: Option<NativeViewAcquireSurfaceWithTransformFn>,
    pub(crate) swap_back: NativeViewSwapBackFn,
    pub(crate) trigger_event: NativeViewTriggerEventFn,
    pub(crate) request_focus: NativeViewVoidFn,
    pub(crate) mark_dirty: NativeViewVoidFn,
    pub(crate) set_surface_color_space: Option<NativeViewSetColorSpaceFn>,
    pub(crate) get_surface_color_space: Option<NativeViewGetColorSpaceFn>,

    pub(crate) value_typeof: ValueTypeofFn,
    pub(crate) value_create_null: ValueCreateNullFn,
    pub(crate) value_create_bool: ValueCreateBoolFn,
    pub(crate) value_create_double: ValueCreateDoubleFn,
    pub(crate) value_create_int64: ValueCreateInt64Fn,
    pub(crate) value_create_uint64: ValueCreateUint64Fn,
    pub(crate) value_create_string_utf8: ValueCreateStringUtf8Fn,
    pub(crate) value_create_map: ValueCreateMapFn,
    pub(crate) value_create_array: ValueCreateArrayFn,
    pub(crate) value_get_bool: ValueGetBoolFn,
    pub(crate) value_get_double: ValueGetDoubleFn,
    pub(crate) value_get_int32: ValueGetInt32Fn,
    pub(crate) value_get_uint32: ValueGetUint32Fn,
    pub(crate) value_get_int64: ValueGetInt64Fn,
    pub(crate) value_get_uint64: ValueGetUint64Fn,
    pub(crate) value_get_string_utf8: ValueGetStringUtf8Fn,
    pub(crate) value_get_array_length: ValueGetArrayLengthFn,
    pub(crate) value_set_element: ValueSetElementFn,
    pub(crate) value_get_element: ValueGetElementFn,
    pub(crate) value_set_named_property: ValueSetNamedPropertyFn,
    pub(crate) value_iterate: ValueIterateFn,
    pub(crate) value_remove_reference: ValueRemoveReferenceFn,
}

// SAFETY: `NativeViewApi` holds only static C function pointers from the linked LynxEngine archive.
unsafe impl Send for NativeViewApi {}
unsafe impl Sync for NativeViewApi {}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
mod static_api {
    use super::*;

    unsafe extern "C" {
        pub(super) fn lynx_view_builder_register_native_view(
            builder: *mut c_void,
            name: *const c_char,
            creator: LynxNativeViewCreator,
            opaque: *mut c_void,
        );
        pub(super) fn lynx_native_view_create(user_data: *mut c_void) -> *mut LynxNativeViewOpaque;
        pub(super) fn lynx_native_view_retain(
            view: *mut LynxNativeViewOpaque,
        ) -> *mut LynxNativeViewOpaque;
        pub(super) fn lynx_native_view_release(view: *mut LynxNativeViewOpaque);
        pub(super) fn lynx_native_view_bind_on_create(
            view: *mut LynxNativeViewOpaque,
            cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void) -> bool,
        );
        pub(super) fn lynx_native_view_bind_on_attach(
            view: *mut LynxNativeViewOpaque,
            cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void),
        );
        pub(super) fn lynx_native_view_bind_on_detach(
            view: *mut LynxNativeViewOpaque,
            cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void),
        );
        pub(super) fn lynx_native_view_bind_on_destroy(
            view: *mut LynxNativeViewOpaque,
            cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void),
        );
        pub(super) fn lynx_native_view_bind_release(
            view: *mut LynxNativeViewOpaque,
            cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void),
        );
        pub(super) fn lynx_native_view_bind_on_layout_changed(
            view: *mut LynxNativeViewOpaque,
            cb: unsafe extern "C" fn(
                *mut LynxNativeViewOpaque,
                *mut c_void,
                f32,
                f32,
                f32,
                f32,
                f32,
            ),
        );
        pub(super) fn lynx_native_view_bind_on_properties_changed(
            view: *mut LynxNativeViewOpaque,
            cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void, LynxValue, LynxValue),
        );
        pub(super) fn lynx_native_view_bind_on_motion_event(
            view: *mut LynxNativeViewOpaque,
            cb: unsafe extern "C" fn(
                *mut LynxNativeViewOpaque,
                *mut c_void,
                *mut NativeViewMotionEventRaw,
            ),
        );
        pub(super) fn lynx_native_view_bind_on_focus_changed(
            view: *mut LynxNativeViewOpaque,
            cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void, bool, bool),
        );
        pub(super) fn lynx_native_view_bind_on_method_invoked(
            view: *mut LynxNativeViewOpaque,
            cb: unsafe extern "C" fn(
                *mut LynxNativeViewOpaque,
                *mut c_void,
                *const c_char,
                LynxValue,
                LynxNativeViewCallback,
                LynxNativeViewCallbackInfo,
            ),
        );
        pub(super) fn lynx_native_view_bind_is_scroll_enabled(
            view: *mut LynxNativeViewOpaque,
            cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void) -> bool,
        );
        pub(super) fn lynx_native_view_bind_is_surface_enabled(
            view: *mut LynxNativeViewOpaque,
            cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void) -> bool,
        );
        pub(super) fn lynx_native_view_bind_surface_buffer_mode(
            view: *mut LynxNativeViewOpaque,
            cb: unsafe extern "C" fn(*mut LynxNativeViewOpaque, *mut c_void) -> c_int,
        );
        pub(super) fn lynx_native_view_present_surface(
            view: *mut LynxNativeViewOpaque,
            width: c_int,
            height: c_int,
            transform: *const f32,
            handle: *mut LynxSurfaceHandleOpaque,
        ) -> bool;
        pub(super) fn lynx_native_view_acquire_surface(
            view: *mut LynxNativeViewOpaque,
            width: c_int,
            height: c_int,
        ) -> *mut LynxSurfaceHandleOpaque;
        pub(super) fn lynx_native_view_acquire_surface_for_sync_draw(
            view: *mut LynxNativeViewOpaque,
            width: c_int,
            height: c_int,
        ) -> *mut LynxSurfaceHandleOpaque;
        pub(super) fn lynx_native_view_acquire_surface_with_transform(
            view: *mut LynxNativeViewOpaque,
            width: c_int,
            height: c_int,
            transform: *const f32,
        ) -> *mut LynxSurfaceHandleOpaque;
        pub(super) fn lynx_native_view_swap_back(view: *mut LynxNativeViewOpaque) -> bool;
        pub(super) fn lynx_native_view_trigger_event(
            view: *mut LynxNativeViewOpaque,
            name: *const c_char,
            params: LynxValue,
        );
        pub(super) fn lynx_native_view_request_focus(view: *mut LynxNativeViewOpaque);
        pub(super) fn lynx_native_view_mark_dirty(view: *mut LynxNativeViewOpaque);
        pub(super) fn lynx_native_view_set_surface_color_space(
            view: *mut LynxNativeViewOpaque,
            color_space: c_int,
        ) -> bool;
        pub(super) fn lynx_native_view_get_surface_color_space(
            view: *mut LynxNativeViewOpaque,
        ) -> c_int;

        pub(super) fn lynx_value_typeof(
            env: LynxApiEnv,
            val: LynxValue,
            out: *mut LynxValueType,
        ) -> LynxApiStatus;
        pub(super) fn lynx_value_create_null(env: LynxApiEnv, out: *mut LynxValue)
        -> LynxApiStatus;
        pub(super) fn lynx_value_create_bool(
            env: LynxApiEnv,
            val: bool,
            out: *mut LynxValue,
        ) -> LynxApiStatus;
        pub(super) fn lynx_value_create_double(
            env: LynxApiEnv,
            val: f64,
            out: *mut LynxValue,
        ) -> LynxApiStatus;
        pub(super) fn lynx_value_create_int64(
            env: LynxApiEnv,
            val: i64,
            out: *mut LynxValue,
        ) -> LynxApiStatus;
        pub(super) fn lynx_value_create_uint64(
            env: LynxApiEnv,
            val: u64,
            out: *mut LynxValue,
        ) -> LynxApiStatus;
        pub(super) fn lynx_value_create_string_utf8(
            env: LynxApiEnv,
            s: *const c_char,
            len: usize,
            out: *mut LynxValue,
        ) -> LynxApiStatus;
        pub(super) fn lynx_value_create_map(env: LynxApiEnv, out: *mut LynxValue) -> LynxApiStatus;
        pub(super) fn lynx_value_create_array(
            env: LynxApiEnv,
            out: *mut LynxValue,
        ) -> LynxApiStatus;
        pub(super) fn lynx_value_get_bool(
            env: LynxApiEnv,
            val: LynxValue,
            out: *mut bool,
        ) -> LynxApiStatus;
        pub(super) fn lynx_value_get_double(
            env: LynxApiEnv,
            val: LynxValue,
            out: *mut f64,
        ) -> LynxApiStatus;
        pub(super) fn lynx_value_get_int32(
            env: LynxApiEnv,
            val: LynxValue,
            out: *mut i32,
        ) -> LynxApiStatus;
        pub(super) fn lynx_value_get_uint32(
            env: LynxApiEnv,
            val: LynxValue,
            out: *mut u32,
        ) -> LynxApiStatus;
        pub(super) fn lynx_value_get_int64(
            env: LynxApiEnv,
            val: LynxValue,
            out: *mut i64,
        ) -> LynxApiStatus;
        pub(super) fn lynx_value_get_uint64(
            env: LynxApiEnv,
            val: LynxValue,
            out: *mut u64,
        ) -> LynxApiStatus;
        pub(super) fn lynx_value_get_string_utf8(
            env: LynxApiEnv,
            val: LynxValue,
            buf: *mut c_char,
            buf_size: usize,
            out_len: *mut usize,
        ) -> LynxApiStatus;
        pub(super) fn lynx_value_get_array_length(
            env: LynxApiEnv,
            val: LynxValue,
            out: *mut u32,
        ) -> LynxApiStatus;
        pub(super) fn lynx_value_set_element(
            env: LynxApiEnv,
            arr: LynxValue,
            idx: u32,
            val: LynxValue,
        ) -> LynxApiStatus;
        pub(super) fn lynx_value_get_element(
            env: LynxApiEnv,
            arr: LynxValue,
            idx: u32,
            out: *mut LynxValue,
        ) -> LynxApiStatus;
        pub(super) fn lynx_value_set_named_property(
            env: LynxApiEnv,
            obj: LynxValue,
            key: *const c_char,
            val: LynxValue,
        ) -> LynxApiStatus;
        pub(super) fn lynx_value_iterate_value(
            env: LynxApiEnv,
            obj: LynxValue,
            cb: LynxValueIteratorCallback,
            pfunc: *mut c_void,
            raw_data: *mut c_void,
        ) -> LynxApiStatus;
        pub(super) fn lynx_value_remove_reference(
            env: LynxApiEnv,
            val: LynxValue,
            value_ref: LynxValueRef,
        ) -> LynxApiStatus;
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
impl NativeViewApi {
    pub(crate) const fn static_linked() -> Self {
        Self {
            view_builder_register_native_view: static_api::lynx_view_builder_register_native_view,
            create: static_api::lynx_native_view_create,
            retain: static_api::lynx_native_view_retain,
            release: static_api::lynx_native_view_release,
            bind_on_create: static_api::lynx_native_view_bind_on_create,
            bind_on_attach: static_api::lynx_native_view_bind_on_attach,
            bind_on_detach: static_api::lynx_native_view_bind_on_detach,
            bind_on_destroy: static_api::lynx_native_view_bind_on_destroy,
            bind_release: static_api::lynx_native_view_bind_release,
            bind_on_layout_changed: static_api::lynx_native_view_bind_on_layout_changed,
            bind_on_properties_changed: static_api::lynx_native_view_bind_on_properties_changed,
            bind_on_motion_event: static_api::lynx_native_view_bind_on_motion_event,
            bind_on_focus_changed: static_api::lynx_native_view_bind_on_focus_changed,
            bind_on_method_invoked: static_api::lynx_native_view_bind_on_method_invoked,
            bind_is_scroll_enabled: static_api::lynx_native_view_bind_is_scroll_enabled,
            bind_is_surface_enabled: static_api::lynx_native_view_bind_is_surface_enabled,
            bind_surface_buffer_mode: static_api::lynx_native_view_bind_surface_buffer_mode,
            present_surface: static_api::lynx_native_view_present_surface,
            acquire_surface: static_api::lynx_native_view_acquire_surface,
            acquire_surface_for_sync_draw: Some(
                static_api::lynx_native_view_acquire_surface_for_sync_draw,
            ),
            acquire_surface_with_transform: Some(
                static_api::lynx_native_view_acquire_surface_with_transform,
            ),
            swap_back: static_api::lynx_native_view_swap_back,
            trigger_event: static_api::lynx_native_view_trigger_event,
            request_focus: static_api::lynx_native_view_request_focus,
            mark_dirty: static_api::lynx_native_view_mark_dirty,
            set_surface_color_space: Some(static_api::lynx_native_view_set_surface_color_space),
            get_surface_color_space: Some(static_api::lynx_native_view_get_surface_color_space),

            value_typeof: static_api::lynx_value_typeof,
            value_create_null: static_api::lynx_value_create_null,
            value_create_bool: static_api::lynx_value_create_bool,
            value_create_double: static_api::lynx_value_create_double,
            value_create_int64: static_api::lynx_value_create_int64,
            value_create_uint64: static_api::lynx_value_create_uint64,
            value_create_string_utf8: static_api::lynx_value_create_string_utf8,
            value_create_map: static_api::lynx_value_create_map,
            value_create_array: static_api::lynx_value_create_array,
            value_get_bool: static_api::lynx_value_get_bool,
            value_get_double: static_api::lynx_value_get_double,
            value_get_int32: static_api::lynx_value_get_int32,
            value_get_uint32: static_api::lynx_value_get_uint32,
            value_get_int64: static_api::lynx_value_get_int64,
            value_get_uint64: static_api::lynx_value_get_uint64,
            value_get_string_utf8: static_api::lynx_value_get_string_utf8,
            value_get_array_length: static_api::lynx_value_get_array_length,
            value_set_element: static_api::lynx_value_set_element,
            value_get_element: static_api::lynx_value_get_element,
            value_set_named_property: static_api::lynx_value_set_named_property,
            value_iterate: static_api::lynx_value_iterate_value,
            value_remove_reference: static_api::lynx_value_remove_reference,
        }
    }
}
