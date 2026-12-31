//! Safe conversion between Clay's `lynx_value` C ABI and [`NativeValue`].

use std::collections::BTreeMap;
use std::ffi::{CString, c_void};
use std::ptr;

use crate::ffi::{
    LYNX_API_OK, LYNX_VALUE_ARRAY, LYNX_VALUE_BOOL, LYNX_VALUE_DOUBLE, LYNX_VALUE_INT32,
    LYNX_VALUE_INT64, LYNX_VALUE_MAP, LYNX_VALUE_NAN, LYNX_VALUE_NULL, LYNX_VALUE_STRING,
    LYNX_VALUE_UINT32, LYNX_VALUE_UINT64, LYNX_VALUE_UNDEFINED, LynxApiEnv, LynxValue,
    NativeViewApi,
};
use crate::types::{NativeValue, NativeValueMap};

const MAX_VALUE_DEPTH: usize = 64;

pub(crate) fn decode_lynx_value(api: &NativeViewApi, raw: LynxValue) -> NativeValue {
    decode_lynx_value_inner(api, raw, 0)
}

pub(crate) fn decode_lynx_map(api: &NativeViewApi, raw: LynxValue) -> NativeValueMap {
    match decode_lynx_value(api, raw) {
        NativeValue::Map(map) => map,
        _ => BTreeMap::new(),
    }
}

pub(crate) fn decode_lynx_string_list(api: &NativeViewApi, raw: LynxValue) -> Vec<String> {
    match decode_lynx_value(api, raw) {
        NativeValue::Array(items) => items
            .into_iter()
            .filter_map(|item| match item {
                NativeValue::String(s) => Some(s),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn decode_lynx_string(api: &NativeViewApi, raw: LynxValue) -> Option<String> {
    let mut len: usize = 0;
    let status =
        unsafe { (api.value_get_string_utf8)(ptr::null_mut(), raw, ptr::null_mut(), 0, &mut len) };
    if status != LYNX_API_OK {
        return None;
    }
    if len == 0 {
        return Some(String::new());
    }
    let mut buf = vec![0u8; len + 1];
    let mut written: usize = 0;
    let status = unsafe {
        (api.value_get_string_utf8)(
            ptr::null_mut(),
            raw,
            buf.as_mut_ptr().cast(),
            buf.len(),
            &mut written,
        )
    };
    if status != LYNX_API_OK {
        return None;
    }
    buf.truncate(written.min(len));
    Some(String::from_utf8_lossy(&buf).into_owned())
}

struct MapIterState<'a> {
    api: &'a NativeViewApi,
    map: NativeValueMap,
    depth: usize,
}

unsafe extern "C" fn map_iter_trampoline(
    _env: LynxApiEnv,
    key: LynxValue,
    val: LynxValue,
    _pfunc: *mut c_void,
    raw_data: *mut c_void,
) {
    if raw_data.is_null() {
        return;
    }
    let state = unsafe { &mut *raw_data.cast::<MapIterState<'_>>() };
    if let Some(key_str) = decode_lynx_string(state.api, key) {
        let decoded = decode_lynx_value_inner(state.api, val, state.depth + 1);
        state.map.insert(key_str, decoded);
    }
}

fn decode_lynx_value_inner(api: &NativeViewApi, raw: LynxValue, depth: usize) -> NativeValue {
    if depth >= MAX_VALUE_DEPTH {
        return NativeValue::Undefined;
    }
    let mut ty = raw.r#type;
    let _ = unsafe { (api.value_typeof)(ptr::null_mut(), raw, &mut ty) };

    match ty {
        LYNX_VALUE_NULL => NativeValue::Null,
        LYNX_VALUE_UNDEFINED => NativeValue::Undefined,
        LYNX_VALUE_BOOL => {
            let mut out = false;
            if unsafe { (api.value_get_bool)(ptr::null_mut(), raw, &mut out) } == LYNX_API_OK {
                NativeValue::Bool(out)
            } else {
                NativeValue::Undefined
            }
        }
        LYNX_VALUE_DOUBLE => {
            let mut out = 0.0_f64;
            if unsafe { (api.value_get_double)(ptr::null_mut(), raw, &mut out) } == LYNX_API_OK {
                NativeValue::Float(out)
            } else {
                NativeValue::Undefined
            }
        }
        LYNX_VALUE_INT32 => {
            let mut out = 0_i32;
            if unsafe { (api.value_get_int32)(ptr::null_mut(), raw, &mut out) } == LYNX_API_OK {
                NativeValue::Int(i64::from(out))
            } else {
                NativeValue::Undefined
            }
        }
        LYNX_VALUE_UINT32 => {
            let mut out = 0_u32;
            if unsafe { (api.value_get_uint32)(ptr::null_mut(), raw, &mut out) } == LYNX_API_OK {
                NativeValue::Uint(u64::from(out))
            } else {
                NativeValue::Undefined
            }
        }
        LYNX_VALUE_INT64 => {
            let mut out = 0_i64;
            if unsafe { (api.value_get_int64)(ptr::null_mut(), raw, &mut out) } == LYNX_API_OK {
                NativeValue::Int(out)
            } else {
                NativeValue::Undefined
            }
        }
        LYNX_VALUE_UINT64 => {
            let mut out = 0_u64;
            if unsafe { (api.value_get_uint64)(ptr::null_mut(), raw, &mut out) } == LYNX_API_OK {
                NativeValue::Uint(out)
            } else {
                NativeValue::Undefined
            }
        }
        LYNX_VALUE_NAN => NativeValue::Float(f64::NAN),
        LYNX_VALUE_STRING => decode_lynx_string(api, raw)
            .map(NativeValue::String)
            .unwrap_or(NativeValue::Undefined),
        LYNX_VALUE_ARRAY => {
            let mut len = 0_u32;
            if unsafe { (api.value_get_array_length)(ptr::null_mut(), raw, &mut len) }
                != LYNX_API_OK
            {
                return NativeValue::Array(Vec::new());
            }
            let mut items = Vec::with_capacity(len as usize);
            for index in 0..len {
                let mut elem = LynxValue::null();
                if unsafe { (api.value_get_element)(ptr::null_mut(), raw, index, &mut elem) }
                    == LYNX_API_OK
                {
                    items.push(decode_lynx_value_inner(api, elem, depth + 1));
                    // `lynx_value_get_element` increments the element's reference count.
                    unsafe {
                        let _ =
                            (api.value_remove_reference)(ptr::null_mut(), elem, ptr::null_mut());
                    }
                }
            }
            NativeValue::Array(items)
        }
        LYNX_VALUE_MAP => {
            let mut state = MapIterState {
                api,
                map: BTreeMap::new(),
                depth,
            };
            unsafe {
                let _ = (api.value_iterate)(
                    ptr::null_mut(),
                    raw,
                    map_iter_trampoline,
                    ptr::null_mut(),
                    (&mut state as *mut MapIterState<'_>).cast(),
                );
            }
            NativeValue::Map(state.map)
        }
        _ => NativeValue::Undefined,
    }
}

/// Encodes a [`NativeValue`] into an owned `lynx_value`.
///
/// The caller owns the returned `lynx_value` and must either pass it to a consuming C API
/// (such as `lynx_native_view_trigger_event` or a method reply callback) or release it with
/// `lynx_value_remove_reference`.
pub(crate) fn encode_lynx_value(api: &NativeViewApi, value: &NativeValue) -> LynxValue {
    encode_lynx_value_inner(api, value, 0)
}

fn encode_lynx_value_inner(api: &NativeViewApi, value: &NativeValue, depth: usize) -> LynxValue {
    if depth >= MAX_VALUE_DEPTH {
        return LynxValue::null();
    }
    let mut out = LynxValue::null();
    match value {
        NativeValue::Null => {
            let _ = unsafe { (api.value_create_null)(ptr::null_mut(), &mut out) };
            out
        }
        NativeValue::Undefined => LynxValue::undefined(),
        NativeValue::Bool(v) => {
            let _ = unsafe { (api.value_create_bool)(ptr::null_mut(), *v, &mut out) };
            out
        }
        NativeValue::Int(v) => {
            let _ = unsafe { (api.value_create_int64)(ptr::null_mut(), *v, &mut out) };
            out
        }
        NativeValue::Uint(v) => {
            let _ = unsafe { (api.value_create_uint64)(ptr::null_mut(), *v, &mut out) };
            out
        }
        NativeValue::Float(v) => {
            let _ = unsafe { (api.value_create_double)(ptr::null_mut(), *v, &mut out) };
            out
        }
        NativeValue::String(s) => {
            // Upstream `lynx_value_create_string_utf8` ignores `length` and constructs a string
            // from `str` as a NUL-terminated C string (`RefCountedStringImpl::Unsafe::RawCreate`).
            // Always pass a NUL-terminated buffer (truncating at any interior NUL).
            let prefix = s.split('\0').next().unwrap_or("");
            let mut bytes = Vec::with_capacity(prefix.len() + 1);
            bytes.extend_from_slice(prefix.as_bytes());
            bytes.push(0);
            let status = unsafe {
                (api.value_create_string_utf8)(
                    ptr::null_mut(),
                    bytes.as_ptr().cast(),
                    prefix.len(),
                    &mut out,
                )
            };
            if status == LYNX_API_OK {
                out
            } else {
                LynxValue::null()
            }
        }
        NativeValue::Array(items) => {
            if unsafe { (api.value_create_array)(ptr::null_mut(), &mut out) } != LYNX_API_OK {
                return LynxValue::null();
            }
            for (index, item) in items.iter().enumerate() {
                let Ok(idx) = u32::try_from(index) else {
                    break;
                };
                let child = encode_lynx_value_inner(api, item, depth + 1);
                unsafe {
                    let _ = (api.value_set_element)(ptr::null_mut(), out, idx, child);
                    // `lynx_value_set_element` copies/retains `child`; drop our temporary reference.
                    let _ = (api.value_remove_reference)(ptr::null_mut(), child, ptr::null_mut());
                }
            }
            out
        }
        NativeValue::Map(entries) => {
            if unsafe { (api.value_create_map)(ptr::null_mut(), &mut out) } != LYNX_API_OK {
                return LynxValue::null();
            }
            for (key, val) in entries {
                let Ok(ckey) = CString::new(key.as_str()) else {
                    continue;
                };
                let child = encode_lynx_value_inner(api, val, depth + 1);
                unsafe {
                    let _ =
                        (api.value_set_named_property)(ptr::null_mut(), out, ckey.as_ptr(), child);
                    // `lynx_value_set_named_property` retains `child`; drop our temporary reference.
                    let _ = (api.value_remove_reference)(ptr::null_mut(), child, ptr::null_mut());
                }
            }
            out
        }
    }
}
