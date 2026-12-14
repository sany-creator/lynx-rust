//! Verifies that the hand-written `#[repr(C)]` Rust bindings in `lynx-renderer-sys` match
//! `include/lynx_renderer.h`, the single source of truth for the C ABI.
//!
//! The test compiles a tiny C probe against the real header, runs it, and compares every
//! constant, struct size, and field offset with the Rust definitions. It is skipped only when
//! no host C compiler is available.

use std::collections::HashMap;
use std::env;
use std::mem::{offset_of, size_of};
use std::path::PathBuf;
use std::process::Command;

use lynx_renderer_sys as sys;

fn main_compiler() -> Option<String> {
    if let Ok(cc) = env::var("CC") {
        if !cc.trim().is_empty() {
            return Some(cc);
        }
    }
    for candidate in ["cc", "clang", "gcc"] {
        if Command::new(candidate).arg("--version").output().is_ok() {
            return Some(candidate.to_owned());
        }
    }
    None
}

fn probe(header_dir: &PathBuf) -> HashMap<String, u64> {
    let cases: Vec<(&str, String, u64)> = vec![
        (
            "const:ABI_VERSION",
            "LYNX_RENDERER_ABI_VERSION".into(),
            sys::LYNX_RENDERER_ABI_VERSION as u64,
        ),
        (
            "const:STATUS_OK",
            "LYNX_STATUS_OK".into(),
            sys::LYNX_STATUS_OK as u64,
        ),
        (
            "const:STATUS_INVALID_ARGUMENT",
            "LYNX_STATUS_INVALID_ARGUMENT".into(),
            sys::LYNX_STATUS_INVALID_ARGUMENT as u64,
        ),
        (
            "const:STATUS_INVALID_RENDERER",
            "LYNX_STATUS_INVALID_RENDERER".into(),
            sys::LYNX_STATUS_INVALID_RENDERER as u64,
        ),
        (
            "const:STATUS_INVALID_HANDLE",
            "LYNX_STATUS_INVALID_HANDLE".into(),
            sys::LYNX_STATUS_INVALID_HANDLE as u64,
        ),
        (
            "const:STATUS_INVALID_OPERATION",
            "LYNX_STATUS_INVALID_OPERATION".into(),
            sys::LYNX_STATUS_INVALID_OPERATION as u64,
        ),
        (
            "const:STATUS_WRONG_THREAD",
            "LYNX_STATUS_WRONG_THREAD".into(),
            sys::LYNX_STATUS_WRONG_THREAD as u64,
        ),
        (
            "const:STATUS_REENTRANT",
            "LYNX_STATUS_REENTRANT".into(),
            sys::LYNX_STATUS_REENTRANT as u64,
        ),
        (
            "const:STATUS_UNSUPPORTED",
            "LYNX_STATUS_UNSUPPORTED".into(),
            sys::LYNX_STATUS_UNSUPPORTED as u64,
        ),
        (
            "const:STATUS_RESOURCE_EXHAUSTED",
            "LYNX_STATUS_RESOURCE_EXHAUSTED".into(),
            sys::LYNX_STATUS_RESOURCE_EXHAUSTED as u64,
        ),
        (
            "const:STATUS_HOST_ERROR",
            "LYNX_STATUS_HOST_ERROR".into(),
            sys::LYNX_STATUS_HOST_ERROR as u64,
        ),
        (
            "const:STATUS_PANIC",
            "LYNX_STATUS_PANIC".into(),
            sys::LYNX_STATUS_PANIC as u64,
        ),
        (
            "const:STATUS_INTERNAL_ERROR",
            "LYNX_STATUS_INTERNAL_ERROR".into(),
            sys::LYNX_STATUS_INTERNAL_ERROR as u64,
        ),
        (
            "const:INVALID_SIGN",
            "(uint32_t)LYNX_INVALID_SIGN".into(),
            sys::LYNX_INVALID_SIGN as u32 as u64,
        ),
        (
            "const:VALUE_NULL",
            "LYNX_VALUE_NULL".into(),
            sys::LYNX_VALUE_NULL as u64,
        ),
        (
            "const:VALUE_BOOL",
            "LYNX_VALUE_BOOL".into(),
            sys::LYNX_VALUE_BOOL as u64,
        ),
        (
            "const:VALUE_I64",
            "LYNX_VALUE_I64".into(),
            sys::LYNX_VALUE_I64 as u64,
        ),
        (
            "const:VALUE_F64",
            "LYNX_VALUE_F64".into(),
            sys::LYNX_VALUE_F64 as u64,
        ),
        (
            "const:VALUE_STR",
            "LYNX_VALUE_STR".into(),
            sys::LYNX_VALUE_STR as u64,
        ),
        (
            "const:VALUE_BYTES",
            "LYNX_VALUE_BYTES".into(),
            sys::LYNX_VALUE_BYTES as u64,
        ),
        (
            "const:VALUE_JSON",
            "LYNX_VALUE_JSON".into(),
            sys::LYNX_VALUE_JSON as u64,
        ),
        (
            "const:NODE_PARENT",
            "LYNX_NODE_PARENT".into(),
            sys::LYNX_NODE_PARENT as u64,
        ),
        (
            "const:NODE_FIRST_CHILD",
            "LYNX_NODE_FIRST_CHILD".into(),
            sys::LYNX_NODE_FIRST_CHILD as u64,
        ),
        (
            "const:NODE_LAST_CHILD",
            "LYNX_NODE_LAST_CHILD".into(),
            sys::LYNX_NODE_LAST_CHILD as u64,
        ),
        (
            "const:NODE_PREV_SIBLING",
            "LYNX_NODE_PREV_SIBLING".into(),
            sys::LYNX_NODE_PREV_SIBLING as u64,
        ),
        (
            "const:NODE_NEXT_SIBLING",
            "LYNX_NODE_NEXT_SIBLING".into(),
            sys::LYNX_NODE_NEXT_SIBLING as u64,
        ),
        (
            "const:EVENT_PHASE_NONE",
            "LYNX_EVENT_PHASE_NONE".into(),
            sys::LYNX_EVENT_PHASE_NONE as u64,
        ),
        (
            "const:EVENT_PHASE_CAPTURING",
            "LYNX_EVENT_PHASE_CAPTURING".into(),
            sys::LYNX_EVENT_PHASE_CAPTURING as u64,
        ),
        (
            "const:EVENT_PHASE_AT_TARGET",
            "LYNX_EVENT_PHASE_AT_TARGET".into(),
            sys::LYNX_EVENT_PHASE_AT_TARGET as u64,
        ),
        (
            "const:EVENT_PHASE_BUBBLING",
            "LYNX_EVENT_PHASE_BUBBLING".into(),
            sys::LYNX_EVENT_PHASE_BUBBLING as u64,
        ),
        (
            "const:LISTENER_BUBBLE",
            "LYNX_LISTENER_BUBBLE".into(),
            sys::LYNX_LISTENER_BUBBLE as u64,
        ),
        (
            "const:LISTENER_STOP_PROPAGATION",
            "LYNX_LISTENER_STOP_PROPAGATION".into(),
            sys::LYNX_LISTENER_STOP_PROPAGATION as u64,
        ),
        (
            "const:LISTENER_CAPTURE",
            "LYNX_LISTENER_CAPTURE".into(),
            sys::LYNX_LISTENER_CAPTURE as u64,
        ),
        (
            "const:EVENT_ACTION_STOP_PROPAGATION",
            "LYNX_EVENT_ACTION_STOP_PROPAGATION".into(),
            sys::LYNX_EVENT_ACTION_STOP_PROPAGATION as u64,
        ),
        (
            "const:EVENT_ACTION_STOP_IMMEDIATE_PROPAGATION",
            "LYNX_EVENT_ACTION_STOP_IMMEDIATE_PROPAGATION".into(),
            sys::LYNX_EVENT_ACTION_STOP_IMMEDIATE_PROPAGATION as u64,
        ),
        ("const:CAP_POST", "LYNX_CAP_POST".into(), sys::LYNX_CAP_POST),
        (
            "const:CAP_INLINE_STYLE",
            "LYNX_CAP_INLINE_STYLE".into(),
            sys::LYNX_CAP_INLINE_STYLE,
        ),
        (
            "const:CAP_INVOKE",
            "LYNX_CAP_INVOKE".into(),
            sys::LYNX_CAP_INVOKE,
        ),
        (
            "const:CAP_COMPILED_CSS",
            "LYNX_CAP_COMPILED_CSS".into(),
            sys::LYNX_CAP_COMPILED_CSS,
        ),
        (
            "const:CAP_TEXT_CSS",
            "LYNX_CAP_TEXT_CSS".into(),
            sys::LYNX_CAP_TEXT_CSS,
        ),
        (
            "const:EXT_ELEMENT_QUERY_VERSION",
            "LYNX_EXT_ELEMENT_QUERY_VERSION".into(),
            sys::LYNX_EXT_ELEMENT_QUERY_VERSION as u64,
        ),
        // Struct sizes.
        (
            "size:LynxStr",
            "sizeof(LynxStr)".into(),
            size_of::<sys::LynxStr>() as u64,
        ),
        (
            "size:LynxBytes",
            "sizeof(LynxBytes)".into(),
            size_of::<sys::LynxBytes>() as u64,
        ),
        (
            "size:LynxValue",
            "sizeof(LynxValue)".into(),
            size_of::<sys::LynxValue>() as u64,
        ),
        (
            "size:LynxDomEvent",
            "sizeof(LynxDomEvent)".into(),
            size_of::<sys::LynxDomEvent>() as u64,
        ),
        (
            "size:LynxInvokeResultEvent",
            "sizeof(LynxInvokeResultEvent)".into(),
            size_of::<sys::LynxInvokeResultEvent>() as u64,
        ),
        (
            "size:LynxEvent",
            "sizeof(LynxEvent)".into(),
            size_of::<sys::LynxEvent>() as u64,
        ),
        (
            "size:LynxRendererConfig",
            "sizeof(LynxRendererConfig)".into(),
            size_of::<sys::LynxRendererConfig>() as u64,
        ),
        (
            "size:LynxRendererApi",
            "sizeof(LynxRendererApi)".into(),
            size_of::<sys::LynxRendererApi>() as u64,
        ),
        (
            "size:LynxElementPositionInfo",
            "sizeof(LynxElementPositionInfo)".into(),
            size_of::<sys::LynxElementPositionInfo>() as u64,
        ),
        (
            "size:LynxElementIdentity",
            "sizeof(LynxElementIdentity)".into(),
            size_of::<sys::LynxElementIdentity>() as u64,
        ),
        (
            "size:LynxElementQueryExtV1",
            "sizeof(LynxElementQueryExtV1)".into(),
            size_of::<sys::LynxElementQueryExtV1>() as u64,
        ),
        // Key field offsets.
        (
            "off:LynxValue.tag",
            "offsetof(LynxValue, tag)".into(),
            offset_of!(sys::LynxValue, tag) as u64,
        ),
        (
            "off:LynxValue.reserved",
            "offsetof(LynxValue, reserved)".into(),
            offset_of!(sys::LynxValue, reserved) as u64,
        ),
        (
            "off:LynxValue.data",
            "offsetof(LynxValue, data)".into(),
            offset_of!(sys::LynxValue, data) as u64,
        ),
        (
            "off:LynxDomEvent.target",
            "offsetof(LynxDomEvent, target)".into(),
            offset_of!(sys::LynxDomEvent, target) as u64,
        ),
        (
            "off:LynxDomEvent.current_target",
            "offsetof(LynxDomEvent, current_target)".into(),
            offset_of!(sys::LynxDomEvent, current_target) as u64,
        ),
        (
            "off:LynxDomEvent.listener",
            "offsetof(LynxDomEvent, listener)".into(),
            offset_of!(sys::LynxDomEvent, listener) as u64,
        ),
        (
            "off:LynxDomEvent.phase",
            "offsetof(LynxDomEvent, phase)".into(),
            offset_of!(sys::LynxDomEvent, phase) as u64,
        ),
        (
            "off:LynxDomEvent.timestamp_ms",
            "offsetof(LynxDomEvent, timestamp_ms)".into(),
            offset_of!(sys::LynxDomEvent, timestamp_ms) as u64,
        ),
        (
            "off:LynxDomEvent.tag",
            "offsetof(LynxDomEvent, tag)".into(),
            offset_of!(sys::LynxDomEvent, tag) as u64,
        ),
        (
            "off:LynxDomEvent.name",
            "offsetof(LynxDomEvent, name)".into(),
            offset_of!(sys::LynxDomEvent, name) as u64,
        ),
        (
            "off:LynxDomEvent.content_type",
            "offsetof(LynxDomEvent, content_type)".into(),
            offset_of!(sys::LynxDomEvent, content_type) as u64,
        ),
        (
            "off:LynxDomEvent.payload",
            "offsetof(LynxDomEvent, payload)".into(),
            offset_of!(sys::LynxDomEvent, payload) as u64,
        ),
        (
            "off:LynxDomEvent.out_actions",
            "offsetof(LynxDomEvent, out_actions)".into(),
            offset_of!(sys::LynxDomEvent, out_actions) as u64,
        ),
        (
            "off:LynxInvokeResultEvent.tag",
            "offsetof(LynxInvokeResultEvent, tag)".into(),
            offset_of!(sys::LynxInvokeResultEvent, tag) as u64,
        ),
        (
            "off:LynxInvokeResultEvent.call_status",
            "offsetof(LynxInvokeResultEvent, call_status)".into(),
            offset_of!(sys::LynxInvokeResultEvent, call_status) as u64,
        ),
        (
            "off:LynxInvokeResultEvent.content_type",
            "offsetof(LynxInvokeResultEvent, content_type)".into(),
            offset_of!(sys::LynxInvokeResultEvent, content_type) as u64,
        ),
        (
            "off:LynxInvokeResultEvent.payload",
            "offsetof(LynxInvokeResultEvent, payload)".into(),
            offset_of!(sys::LynxInvokeResultEvent, payload) as u64,
        ),
        (
            "off:LynxEvent.kind",
            "offsetof(LynxEvent, kind)".into(),
            offset_of!(sys::LynxEvent, kind) as u64,
        ),
        (
            "off:LynxEvent.struct_size",
            "offsetof(LynxEvent, struct_size)".into(),
            offset_of!(sys::LynxEvent, struct_size) as u64,
        ),
        (
            "off:LynxEvent.data",
            "offsetof(LynxEvent, data)".into(),
            offset_of!(sys::LynxEvent, data) as u64,
        ),
        (
            "off:LynxRendererConfig.struct_size",
            "offsetof(LynxRendererConfig, struct_size)".into(),
            offset_of!(sys::LynxRendererConfig, struct_size) as u64,
        ),
        (
            "off:LynxRendererConfig.flags",
            "offsetof(LynxRendererConfig, flags)".into(),
            offset_of!(sys::LynxRendererConfig, flags) as u64,
        ),
        (
            "off:LynxRendererConfig.init_userdata",
            "offsetof(LynxRendererConfig, init_userdata)".into(),
            offset_of!(sys::LynxRendererConfig, init_userdata) as u64,
        ),
        (
            "off:LynxRendererConfig.on_mount",
            "offsetof(LynxRendererConfig, on_mount)".into(),
            offset_of!(sys::LynxRendererConfig, on_mount) as u64,
        ),
        (
            "off:LynxRendererConfig.on_event",
            "offsetof(LynxRendererConfig, on_event)".into(),
            offset_of!(sys::LynxRendererConfig, on_event) as u64,
        ),
        (
            "off:LynxRendererConfig.on_unmount",
            "offsetof(LynxRendererConfig, on_unmount)".into(),
            offset_of!(sys::LynxRendererConfig, on_unmount) as u64,
        ),
        (
            "off:LynxRendererApi.capabilities",
            "offsetof(LynxRendererApi, capabilities)".into(),
            offset_of!(sys::LynxRendererApi, capabilities) as u64,
        ),
        (
            "off:LynxRendererApi.create_renderer",
            "offsetof(LynxRendererApi, create_renderer)".into(),
            offset_of!(sys::LynxRendererApi, create_renderer) as u64,
        ),
        (
            "off:LynxRendererApi.destroy_renderer",
            "offsetof(LynxRendererApi, destroy_renderer)".into(),
            offset_of!(sys::LynxRendererApi, destroy_renderer) as u64,
        ),
        (
            "off:LynxRendererApi.get_extension",
            "offsetof(LynxRendererApi, get_extension)".into(),
            offset_of!(sys::LynxRendererApi, get_extension) as u64,
        ),
        (
            "off:LynxRendererApi.get_related_node",
            "offsetof(LynxRendererApi, get_related_node)".into(),
            offset_of!(sys::LynxRendererApi, get_related_node) as u64,
        ),
        (
            "off:LynxRendererApi.remove_event_listener",
            "offsetof(LynxRendererApi, remove_event_listener)".into(),
            offset_of!(sys::LynxRendererApi, remove_event_listener) as u64,
        ),
        (
            "off:LynxRendererApi.invoke",
            "offsetof(LynxRendererApi, invoke)".into(),
            offset_of!(sys::LynxRendererApi, invoke) as u64,
        ),
        (
            "off:LynxRendererApi.flush",
            "offsetof(LynxRendererApi, flush)".into(),
            offset_of!(sys::LynxRendererApi, flush) as u64,
        ),
        (
            "off:LynxRendererApi.post",
            "offsetof(LynxRendererApi, post)".into(),
            offset_of!(sys::LynxRendererApi, post) as u64,
        ),
        (
            "off:LynxElementPositionInfo.left",
            "offsetof(LynxElementPositionInfo, left)".into(),
            offset_of!(sys::LynxElementPositionInfo, left) as u64,
        ),
        (
            "off:LynxElementPositionInfo.border_bottom_width",
            "offsetof(LynxElementPositionInfo, border_bottom_width)".into(),
            offset_of!(sys::LynxElementPositionInfo, border_bottom_width) as u64,
        ),
        (
            "off:LynxElementIdentity.sign",
            "offsetof(LynxElementIdentity, sign)".into(),
            offset_of!(sys::LynxElementIdentity, sign) as u64,
        ),
        (
            "off:LynxElementIdentity.reserved",
            "offsetof(LynxElementIdentity, reserved)".into(),
            offset_of!(sys::LynxElementIdentity, reserved) as u64,
        ),
        (
            "off:LynxElementIdentity.tag",
            "offsetof(LynxElementIdentity, tag)".into(),
            offset_of!(sys::LynxElementIdentity, tag) as u64,
        ),
        (
            "off:LynxElementIdentity.id",
            "offsetof(LynxElementIdentity, id)".into(),
            offset_of!(sys::LynxElementIdentity, id) as u64,
        ),
        (
            "off:LynxElementQueryExtV1.version",
            "offsetof(LynxElementQueryExtV1, version)".into(),
            offset_of!(sys::LynxElementQueryExtV1, version) as u64,
        ),
        (
            "off:LynxElementQueryExtV1.reserved",
            "offsetof(LynxElementQueryExtV1, reserved)".into(),
            offset_of!(sys::LynxElementQueryExtV1, reserved) as u64,
        ),
        (
            "off:LynxElementQueryExtV1.struct_size",
            "offsetof(LynxElementQueryExtV1, struct_size)".into(),
            offset_of!(sys::LynxElementQueryExtV1, struct_size) as u64,
        ),
        (
            "off:LynxElementQueryExtV1.is_alive",
            "offsetof(LynxElementQueryExtV1, is_alive)".into(),
            offset_of!(sys::LynxElementQueryExtV1, is_alive) as u64,
        ),
        (
            "off:LynxElementQueryExtV1.find_by_id",
            "offsetof(LynxElementQueryExtV1, find_by_id)".into(),
            offset_of!(sys::LynxElementQueryExtV1, find_by_id) as u64,
        ),
        (
            "off:LynxElementQueryExtV1.to_json",
            "offsetof(LynxElementQueryExtV1, to_json)".into(),
            offset_of!(sys::LynxElementQueryExtV1, to_json) as u64,
        ),
    ];

    let Some(compiler) = main_compiler() else {
        eprintln!("skipping C header layout probe: no host C compiler found");
        return HashMap::new();
    };

    let temp = env::temp_dir().join(format!("lynx-renderer-sys-layout-{}", std::process::id()));
    std::fs::create_dir_all(&temp).expect("create temp probe dir");
    let src = temp.join("probe.c");
    let exe = temp.join("probe");

    let mut source = String::from(
        "#include <stddef.h>\n#include <stdio.h>\n#include \"lynx_renderer.h\"\nint main(void) {\n",
    );
    for (key, expr, _) in &cases {
        source.push_str(&format!(
            "  printf(\"{key}=%llu\\n\", (unsigned long long)({expr}));\n"
        ));
    }
    source.push_str("  return 0;\n}\n");
    std::fs::write(&src, source).expect("write C probe source");

    let compile = Command::new(&compiler)
        .arg("-std=c11")
        .arg("-I")
        .arg(header_dir)
        .arg(&src)
        .arg("-o")
        .arg(&exe)
        .output()
        .expect("invoke C compiler");
    assert!(
        compile.status.success(),
        "compiling header probe with {compiler} failed:\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );

    let run = Command::new(&exe).output().expect("run C header probe");
    assert!(
        run.status.success(),
        "header probe exited with {}",
        run.status
    );
    let stdout = String::from_utf8(run.stdout).expect("probe output is UTF-8");
    let mut observed = HashMap::new();
    for line in stdout.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value: u64 = value.trim().parse().expect("numeric probe value");
        observed.insert(key.to_owned(), value);
    }

    for (key, _, expected) in &cases {
        let actual = observed
            .get(*key)
            .unwrap_or_else(|| panic!("missing C probe value for {key}"));
        assert_eq!(
            actual, expected,
            "C header vs Rust FFI drift for `{key}`: header={actual}, rust={expected}"
        );
    }

    let _ = std::fs::remove_dir_all(&temp);
    observed
}

#[test]
fn ffi_layout_and_constants_match_c_header() {
    let header_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../include")
        .canonicalize()
        .expect("include directory");
    let observed = probe(&header_dir);
    if observed.is_empty() {
        return;
    }
    assert!(
        observed.contains_key("size:LynxRendererApi"),
        "probe did not emit expected layout data"
    );
}
