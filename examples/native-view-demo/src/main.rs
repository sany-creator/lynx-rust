#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use lynx_host::{WindowConfig, run_window};
use lynx_native_view::NativeViewBuilderExt;
use lynx_native_view_demo::NativeViewDemoPage;
use lynx_native_view_demo::pad::GradientPadView;
use lynx_wasm::WasmApp;

fn main() {
    let wasm_path = std::env::args().nth(1);
    let title = if wasm_path.is_some() {
        "Lynx Custom Native View Demo (Wasm Guest)"
    } else {
        "Lynx Custom Native View Demo (Native)"
    };

    let config = WindowConfig::default()
        .with_title(title)
        .with_size(520.0, 420.0)
        .with_lynx_view_configurator(|builder| {
            builder.register_native_view("x-gradient-pad", GradientPadView::new)
        });

    if let Some(path) = wasm_path {
        let wasm_bytes = std::fs::read(&path)
            .unwrap_or_else(|err| panic!("failed to read wasm guest `{path}`: {err}"));
        run_window(config, WasmApp::new(wasm_bytes));
    } else {
        run_window(config, NativeViewDemoPage);
    }
}
