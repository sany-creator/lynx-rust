//! Raw `#[repr(C)]` FFI bindings mirroring `include/lynx_renderer.h` 1:1.

#![allow(non_camel_case_types)]

use core::ffi::{c_char, c_void};

pub const LYNX_RENDERER_ABI_VERSION: u32 = 1;

// ---- 1. Status Codes ----

pub type LynxStatus = u32;

pub const LYNX_STATUS_OK: LynxStatus = 0;
pub const LYNX_STATUS_INVALID_ARGUMENT: LynxStatus = 1;
pub const LYNX_STATUS_INVALID_SESSION: LynxStatus = 2;
pub const LYNX_STATUS_INVALID_HANDLE: LynxStatus = 3;
pub const LYNX_STATUS_INVALID_OPERATION: LynxStatus = 4;
pub const LYNX_STATUS_WRONG_THREAD: LynxStatus = 5;
pub const LYNX_STATUS_REENTRANT: LynxStatus = 6;
pub const LYNX_STATUS_UNSUPPORTED: LynxStatus = 7;
pub const LYNX_STATUS_RESOURCE_EXHAUSTED: LynxStatus = 8;
pub const LYNX_STATUS_HOST_ERROR: LynxStatus = 9;
pub const LYNX_STATUS_PANIC: LynxStatus = 10;
pub const LYNX_STATUS_INTERNAL_ERROR: LynxStatus = 11;

// ---- 2. Identifiers & Handles ----

pub type LynxHost = u64;
pub type LynxRenderer = u64;
pub type LynxSign = i32;
pub type LynxListener = u32;
pub type LynxStyleSheet = u32;

pub const LYNX_INVALID_SIGN: LynxSign = -1;

// ---- 3. Borrowed Spans & Typed Values ----

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct LynxStr {
    pub data: *const c_char,
    pub len: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct LynxBytes {
    pub data: *const u8,
    pub len: usize,
}

pub type LynxValueTag = u32;

pub const LYNX_VALUE_NULL: LynxValueTag = 0;
pub const LYNX_VALUE_BOOL: LynxValueTag = 1;
pub const LYNX_VALUE_I64: LynxValueTag = 2;
pub const LYNX_VALUE_F64: LynxValueTag = 3;
pub const LYNX_VALUE_STR: LynxValueTag = 4;
pub const LYNX_VALUE_BYTES: LynxValueTag = 5;
pub const LYNX_VALUE_JSON: LynxValueTag = 6;

#[repr(C)]
#[derive(Clone, Copy)]
pub union LynxValueData {
    pub boolean: u8,
    pub i64: i64,
    pub f64: f64,
    pub str: LynxStr,
    pub bytes: LynxBytes,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LynxValue {
    pub tag: LynxValueTag,
    pub reserved: u32,
    pub data: LynxValueData,
}

// ---- 4. Relations, Flags, and Capabilities ----

pub type LynxNodeRelation = u32;

pub const LYNX_NODE_PARENT: LynxNodeRelation = 1;
pub const LYNX_NODE_FIRST_CHILD: LynxNodeRelation = 2;
pub const LYNX_NODE_LAST_CHILD: LynxNodeRelation = 3;
pub const LYNX_NODE_PREV_SIBLING: LynxNodeRelation = 4;
pub const LYNX_NODE_NEXT_SIBLING: LynxNodeRelation = 5;

pub type LynxEventPhase = u32;

pub const LYNX_EVENT_PHASE_NONE: LynxEventPhase = 0;
pub const LYNX_EVENT_PHASE_CAPTURING: LynxEventPhase = 1;
pub const LYNX_EVENT_PHASE_AT_TARGET: LynxEventPhase = 2;
pub const LYNX_EVENT_PHASE_BUBBLING: LynxEventPhase = 3;

pub const LYNX_LISTENER_BUBBLE: u32 = 0;
pub const LYNX_LISTENER_STOP_PROPAGATION: u32 = 1 << 0;
pub const LYNX_LISTENER_CAPTURE: u32 = 1 << 1;

pub const LYNX_EVENT_ACTION_STOP_PROPAGATION: u32 = 1 << 0;
pub const LYNX_EVENT_ACTION_STOP_IMMEDIATE_PROPAGATION: u32 = 1 << 1;

pub const LYNX_CAP_POST: u64 = 1 << 0;
pub const LYNX_CAP_INLINE_STYLE: u64 = 1 << 1;
pub const LYNX_CAP_INVOKE: u64 = 1 << 2;
pub const LYNX_CAP_COMPILED_CSS: u64 = 1 << 3;
pub const LYNX_CAP_TEXT_CSS: u64 = 1 << 4;

// ---- 5. Events & Callbacks ----

pub type LynxEventKind = u32;

pub const LYNX_EVENT_DOM: LynxEventKind = 1;
pub const LYNX_EVENT_INVOKE_RESULT: LynxEventKind = 2;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct LynxDomEvent {
    pub target: LynxSign,
    pub current_target: LynxSign,
    pub listener: LynxListener,
    pub phase: LynxEventPhase,
    pub timestamp_ms: i64,
    pub tag: u64,
    pub name: LynxStr,
    pub content_type: LynxStr,
    pub payload: LynxBytes,
    pub out_actions: *mut u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct LynxInvokeResultEvent {
    pub tag: u64,
    pub call_status: LynxStatus,
    pub reserved: u32,
    pub content_type: LynxStr,
    pub payload: LynxBytes,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union LynxEventData {
    pub dom: LynxDomEvent,
    pub invoke_result: LynxInvokeResultEvent,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LynxEvent {
    pub kind: LynxEventKind,
    pub struct_size: u32,
    pub data: LynxEventData,
}

pub type LynxOnMountFn = unsafe extern "C" fn(
    init_userdata: *mut c_void,
    renderer: LynxRenderer,
    root: LynxSign,
    status: LynxStatus,
    out_app_state: *mut *mut c_void,
) -> LynxStatus;

pub type LynxOnEventFn = unsafe extern "C" fn(
    app_state: *mut c_void,
    renderer: LynxRenderer,
    event: *const LynxEvent,
) -> LynxStatus;

pub type LynxOnUnmountFn = unsafe extern "C" fn(app_state: *mut c_void);

pub type LynxTaskFn = unsafe extern "C" fn(
    app_state: *mut c_void,
    renderer: LynxRenderer,
    task_userdata: *mut c_void,
    status: LynxStatus,
);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LynxRendererConfig {
    pub struct_size: u32,
    pub flags: u32,
    pub init_userdata: *mut c_void,
    pub on_mount: Option<LynxOnMountFn>,
    pub on_event: Option<LynxOnEventFn>,
    pub on_unmount: Option<LynxOnUnmountFn>,
}

// ---- 6. Core Function Table (20 primitives) ----

pub type LynxCreateRendererFn = unsafe extern "C" fn(
    host: LynxHost,
    config: *const LynxRendererConfig,
    out_renderer: *mut LynxRenderer,
) -> LynxStatus;

pub type LynxDestroyRendererFn = unsafe extern "C" fn(renderer: LynxRenderer) -> LynxStatus;

pub type LynxGetExtensionFn =
    unsafe extern "C" fn(renderer: LynxRenderer, name: LynxStr, min_version: u32) -> *const c_void;

pub type LynxCreateElementFn = unsafe extern "C" fn(
    renderer: LynxRenderer,
    tag: LynxStr,
    out_sign: *mut LynxSign,
) -> LynxStatus;

pub type LynxCreateRawTextFn = unsafe extern "C" fn(
    renderer: LynxRenderer,
    text: LynxStr,
    out_sign: *mut LynxSign,
) -> LynxStatus;

pub type LynxSetRawTextFn =
    unsafe extern "C" fn(renderer: LynxRenderer, sign: LynxSign, text: LynxStr) -> LynxStatus;

pub type LynxAppendChildFn =
    unsafe extern "C" fn(renderer: LynxRenderer, parent: LynxSign, child: LynxSign) -> LynxStatus;

pub type LynxInsertBeforeFn =
    unsafe extern "C" fn(renderer: LynxRenderer, anchor: LynxSign, child: LynxSign) -> LynxStatus;

pub type LynxRemoveNodeFn =
    unsafe extern "C" fn(renderer: LynxRenderer, sign: LynxSign) -> LynxStatus;

pub type LynxDestroyNodeFn =
    unsafe extern "C" fn(renderer: LynxRenderer, sign: LynxSign) -> LynxStatus;

pub type LynxGetRelatedNodeFn = unsafe extern "C" fn(
    renderer: LynxRenderer,
    sign: LynxSign,
    relation: LynxNodeRelation,
    out_sign: *mut LynxSign,
) -> LynxStatus;

pub type LynxSetAttributeFn = unsafe extern "C" fn(
    renderer: LynxRenderer,
    sign: LynxSign,
    name: LynxStr,
    value: *const LynxValue,
) -> LynxStatus;

pub type LynxSetStyleFn = unsafe extern "C" fn(
    renderer: LynxRenderer,
    sign: LynxSign,
    property: LynxStr,
    value: *const LynxValue,
) -> LynxStatus;

pub type LynxAddStyleSheetFn = unsafe extern "C" fn(
    renderer: LynxRenderer,
    content_type: LynxStr,
    data: LynxBytes,
    out_sheet: *mut LynxStyleSheet,
) -> LynxStatus;

pub type LynxRemoveStyleSheetFn =
    unsafe extern "C" fn(renderer: LynxRenderer, sheet: LynxStyleSheet) -> LynxStatus;

pub type LynxAddEventListenerFn = unsafe extern "C" fn(
    renderer: LynxRenderer,
    sign: LynxSign,
    name: LynxStr,
    flags: u32,
    tag: u64,
    out_listener: *mut LynxListener,
) -> LynxStatus;

pub type LynxRemoveEventListenerFn =
    unsafe extern "C" fn(renderer: LynxRenderer, listener: LynxListener) -> LynxStatus;

pub type LynxInvokeFn = unsafe extern "C" fn(
    renderer: LynxRenderer,
    sign: LynxSign,
    method: LynxStr,
    params: *const LynxValue,
    tag: u64,
) -> LynxStatus;

pub type LynxFlushFn = unsafe extern "C" fn(renderer: LynxRenderer) -> LynxStatus;

pub type LynxPostFn = unsafe extern "C" fn(
    renderer: LynxRenderer,
    task_fn: Option<LynxTaskFn>,
    task_userdata: *mut c_void,
) -> LynxStatus;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LynxRendererApiHeader {
    pub abi_version: u32,
    pub reserved: u32,
    pub struct_size: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LynxRendererApi {
    pub abi_version: u32,
    pub reserved: u32,
    pub struct_size: usize,
    pub capabilities: u64,

    // 1. Lifecycle & Extensions (3)
    pub create_renderer: Option<LynxCreateRendererFn>,
    pub destroy_renderer: Option<LynxDestroyRendererFn>,
    pub get_extension: Option<LynxGetExtensionFn>,

    // 2. Tree & Topology (8)
    pub create_element: Option<LynxCreateElementFn>,
    pub create_raw_text: Option<LynxCreateRawTextFn>,
    pub set_raw_text: Option<LynxSetRawTextFn>,
    pub append_child: Option<LynxAppendChildFn>,
    pub insert_before: Option<LynxInsertBeforeFn>,
    pub remove_node: Option<LynxRemoveNodeFn>,
    pub destroy_node: Option<LynxDestroyNodeFn>,
    pub get_related_node: Option<LynxGetRelatedNodeFn>,

    // 3. Attributes & Inline Styles (2)
    pub set_attribute: Option<LynxSetAttributeFn>,
    pub set_style: Option<LynxSetStyleFn>,

    // 4. StyleSheets (2)
    pub add_style_sheet: Option<LynxAddStyleSheetFn>,
    pub remove_style_sheet: Option<LynxRemoveStyleSheetFn>,

    // 5. Events (2)
    pub add_event_listener: Option<LynxAddEventListenerFn>,
    pub remove_event_listener: Option<LynxRemoveEventListenerFn>,

    // 6. Native UI Methods (1)
    pub invoke: Option<LynxInvokeFn>,

    // 7. Commit & Cross-Thread Dispatch (2)
    pub flush: Option<LynxFlushFn>,
    pub post: Option<LynxPostFn>,
}

// ---- 7. Standard Extension: "lynx.element_query" v1 ----

pub const LYNX_EXT_ELEMENT_QUERY_NAME: &str = "lynx.element_query";
pub const LYNX_EXT_ELEMENT_QUERY_VERSION: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LynxElementPositionInfo {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub padding_left: f32,
    pub padding_top: f32,
    pub padding_right: f32,
    pub padding_bottom: f32,
    pub margin_left: f32,
    pub margin_top: f32,
    pub margin_right: f32,
    pub margin_bottom: f32,
    pub border_left_width: f32,
    pub border_top_width: f32,
    pub border_right_width: f32,
    pub border_bottom_width: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct LynxElementIdentity {
    pub sign: LynxSign,
    pub reserved: u32,
    pub tag: LynxStr,
    pub id: LynxStr,
}

pub type LynxIdentityVisitor =
    unsafe extern "C" fn(userdata: *mut c_void, identity: *const LynxElementIdentity);

pub type LynxSignListVisitor =
    unsafe extern "C" fn(userdata: *mut c_void, signs: *const LynxSign, count: usize);

pub type LynxValueVisitor = unsafe extern "C" fn(userdata: *mut c_void, value: *const LynxValue);

pub type LynxStrVisitor = unsafe extern "C" fn(userdata: *mut c_void, text: LynxStr);

pub type LynxQueryIsAliveFn =
    unsafe extern "C" fn(renderer: LynxRenderer, sign: LynxSign, out_alive: *mut u8) -> LynxStatus;

pub type LynxQueryGetIdentityFn = unsafe extern "C" fn(
    renderer: LynxRenderer,
    sign: LynxSign,
    visitor: Option<LynxIdentityVisitor>,
    userdata: *mut c_void,
) -> LynxStatus;

pub type LynxQueryGetChildrenFn = unsafe extern "C" fn(
    renderer: LynxRenderer,
    sign: LynxSign,
    visitor: Option<LynxSignListVisitor>,
    userdata: *mut c_void,
) -> LynxStatus;

pub type LynxQueryFindByIdFn = unsafe extern "C" fn(
    renderer: LynxRenderer,
    root_sign: LynxSign,
    id: LynxStr,
    out_sign: *mut LynxSign,
) -> LynxStatus;

pub type LynxQueryGetPositionInfoFn = unsafe extern "C" fn(
    renderer: LynxRenderer,
    sign: LynxSign,
    out_info: *mut LynxElementPositionInfo,
) -> LynxStatus;

pub type LynxQueryGetAttributeFn = unsafe extern "C" fn(
    renderer: LynxRenderer,
    sign: LynxSign,
    name: LynxStr,
    visitor: Option<LynxValueVisitor>,
    userdata: *mut c_void,
) -> LynxStatus;

pub type LynxQueryGetJsonFn = unsafe extern "C" fn(
    renderer: LynxRenderer,
    sign: LynxSign,
    visitor: Option<LynxStrVisitor>,
    userdata: *mut c_void,
) -> LynxStatus;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LynxElementQueryExtHeader {
    pub version: u32,
    pub reserved: u32,
    pub struct_size: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LynxElementQueryExtV1 {
    pub version: u32,
    pub reserved: u32,
    pub struct_size: usize,

    pub is_alive: Option<LynxQueryIsAliveFn>,
    pub get_identity: Option<LynxQueryGetIdentityFn>,
    pub get_children: Option<LynxQueryGetChildrenFn>,
    pub find_by_id: Option<LynxQueryFindByIdFn>,
    pub get_position_info: Option<LynxQueryGetPositionInfoFn>,
    pub get_attribute: Option<LynxQueryGetAttributeFn>,
    pub get_attributes_json: Option<LynxQueryGetJsonFn>,
    pub get_dataset_json: Option<LynxQueryGetJsonFn>,
    pub to_json: Option<LynxQueryGetJsonFn>,
}

pub type LynxRendererGetApiFn = unsafe extern "C" fn(abi_version: u32) -> *const c_void;

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::{align_of, offset_of, size_of};

    #[test]
    fn api_header_matches_table_prefix() {
        assert_eq!(offset_of!(LynxRendererApi, abi_version), 0);
        assert_eq!(
            offset_of!(LynxRendererApi, abi_version),
            offset_of!(LynxRendererApiHeader, abi_version)
        );
        assert_eq!(
            offset_of!(LynxRendererApi, reserved),
            offset_of!(LynxRendererApiHeader, reserved)
        );
        assert_eq!(
            offset_of!(LynxRendererApi, struct_size),
            offset_of!(LynxRendererApiHeader, struct_size)
        );
        assert_eq!(align_of::<LynxValue>(), align_of::<usize>());
        assert_eq!(align_of::<LynxRendererConfig>(), align_of::<usize>());
    }

    #[test]
    fn element_query_ext_header_matches_table_prefix() {
        assert_eq!(offset_of!(LynxElementQueryExtV1, version), 0);
        assert_eq!(
            offset_of!(LynxElementQueryExtV1, version),
            offset_of!(LynxElementQueryExtHeader, version)
        );
        assert_eq!(
            offset_of!(LynxElementQueryExtV1, reserved),
            offset_of!(LynxElementQueryExtHeader, reserved)
        );
        assert_eq!(
            offset_of!(LynxElementQueryExtV1, struct_size),
            offset_of!(LynxElementQueryExtHeader, struct_size)
        );
        assert_eq!(size_of::<LynxElementPositionInfo>(), 16 * size_of::<f32>());
    }
}
