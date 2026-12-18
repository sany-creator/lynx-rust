use std::path::PathBuf;
use std::process::Command;

use lynx_renderer::mock::{MockHost, NodeSnapshot};
use lynx_renderer::{OwnedValue, Renderer, SignId};
use lynx_wasm::{WasmHandler, mount};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn renderer_wasm_handler_is_send_sync() {
    assert_send_sync::<Renderer<WasmHandler>>();
}

#[test]
fn missing_abi_version_reports_how_to_rebuild() {
    let host = MockHost::new();
    let err = mount(&MockHost::api(), host.id(), b"\0asm\x01\0\0\0".to_vec())
        .err()
        .expect("a module without exports cannot mount");
    assert!(err.message.contains("lynx_wasm_abi_version"));
    assert!(err.message.contains("rebuild"));
}

#[test]
fn rejects_empty_and_invalid_wasm_bytes() {
    let host = MockHost::new();
    let api = MockHost::api();
    assert!(mount(&api, host.id(), Vec::new()).is_err());
    assert!(mount(&api, host.id(), b"not-a-wasm-module".to_vec()).is_err());
}

fn find_by_class<'a>(node: &'a NodeSnapshot, class_fragment: &str) -> Option<&'a NodeSnapshot> {
    if let Some(OwnedValue::Str(cls)) = node.attributes.get("class")
        && cls.split_whitespace().any(|c| c == class_fragment)
    {
        return Some(node);
    }
    for child in &node.children {
        if let Some(found) = find_by_class(child, class_fragment) {
            return Some(found);
        }
    }
    None
}

fn collect_text(node: &NodeSnapshot, out: &mut String) {
    if let Some(t) = &node.raw_text {
        out.push_str(t);
    }
    for child in &node.children {
        collect_text(child, out);
    }
}

fn find_button_by_text(node: &NodeSnapshot, label: &str) -> Option<SignId> {
    if node.tag.as_deref() == Some("view")
        && let Some(OwnedValue::Str(cls)) = node.attributes.get("class")
        && cls.contains("calculator-key")
    {
        let mut text = String::new();
        collect_text(node, &mut text);
        if text == label {
            return Some(node.sign);
        }
    }
    for child in &node.children {
        if let Some(sign) = find_button_by_text(child, label) {
            return Some(sign);
        }
    }
    None
}

fn calculator_wasm_bytes() -> Vec<u8> {
    use std::sync::Once;
    static BUILD: Once = Once::new();

    let workspace_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root");
    let wasm_path =
        workspace_root.join("target/wasm32-unknown-unknown/release/lynx_dioxus_calculator.wasm");
    BUILD.call_once(|| {
        // Always invoke cargo so an existing guest artifact cannot mask ABI changes.
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
        let status = Command::new(cargo)
            .current_dir(&workspace_root)
            .args([
                "build",
                "-p",
                "lynx-dioxus-calculator",
                "--lib",
                "--target",
                "wasm32-unknown-unknown",
                "--release",
            ])
            .status()
            .expect("failed to build calculator wasm guest");
        assert!(status.success(), "building calculator wasm guest failed");
    });
    std::fs::read(&wasm_path).expect("read calculator wasm bytes")
}

#[test]
fn mounts_dioxus_calculator_wasm_and_handles_click_events() {
    let wasm_bytes = calculator_wasm_bytes();
    let host = MockHost::new();
    let api = MockHost::api();
    let renderer = mount(&api, host.id(), wasm_bytes).expect("mount calculator wasm");

    // Verify compiled CSS fragment was installed by the Wasm guest
    let sheets = host.style_sheets();
    assert_eq!(sheets.len(), 1);
    assert_eq!(
        sheets[0].content_type,
        "application/vnd.lynx.css-fragment+v1"
    );
    assert!(!sheets[0].data.is_empty());

    let display_text = || {
        let snap = host.snapshot().expect("snapshot");
        let display = find_by_class(&snap, "calculator-display").expect("calculator-display node");
        let mut text = String::new();
        collect_text(display, &mut text);
        text
    };

    assert_eq!(display_text(), "0");

    let snap = host.snapshot().expect("snapshot");
    let key_7 = find_button_by_text(&snap, "7").expect("button 7");
    let key_plus = find_button_by_text(&snap, "+").expect("button +");
    let key_5 = find_button_by_text(&snap, "5").expect("button 5");
    let key_eq = find_button_by_text(&snap, "=").expect("button =");

    host.dispatch_dom_event(key_7, "tap", 1, "application/json", b"{}");
    assert_eq!(display_text(), "7");

    host.dispatch_dom_event(key_plus, "tap", 2, "application/json", b"{}");
    assert_eq!(display_text(), "7+");

    host.dispatch_dom_event(key_5, "tap", 3, "application/json", b"{}");
    assert_eq!(display_text(), "7+5");

    host.dispatch_dom_event(key_eq, "tap", 4, "application/json", b"{}");
    assert_eq!(display_text(), "12");

    renderer.destroy().expect("destroy wasm renderer");
}

#[test]
fn repeated_mount_and_destroy_cycles_are_stable() {
    let wasm_bytes = calculator_wasm_bytes();
    let first_host = MockHost::new();
    let second_host = MockHost::new();
    let api = MockHost::api();

    for cycle in 0..4 {
        // Alternate hosts to exercise WAMR thread environment reuse and teardown.
        let host = if cycle % 2 == 0 {
            &first_host
        } else {
            &second_host
        };
        let renderer = mount(&api, host.id(), wasm_bytes.clone())
            .unwrap_or_else(|err| panic!("mount cycle {cycle} failed: {err}"));
        let snap = host.snapshot().expect("snapshot");
        let display = find_by_class(&snap, "calculator-display").expect("display node");
        let mut text = String::new();
        collect_text(display, &mut text);
        assert_eq!(text, "0", "cycle {cycle}");
        renderer
            .destroy()
            .unwrap_or_else(|err| panic!("destroy cycle {cycle} failed: {err}"));
    }
}
