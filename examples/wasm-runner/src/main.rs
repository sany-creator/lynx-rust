//! Minimal desktop runner that dynamically loads any `.wasm` guest page into Lynx Clay via WAMR.
//!
//! Usage:
//!   cargo build -p lynx-dioxus-calculator --lib --target wasm32-unknown-unknown --release
//!   cargo run -p lynx-wasm-runner -- target/wasm32-unknown-unknown/release/lynx_dioxus_calculator.wasm

#![forbid(unsafe_code)]

use std::path::PathBuf;

use lynx_host::WindowConfig;
use lynx_wasm::WasmApp;

fn main() {
    let path = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            eprintln!("Usage: lynx-wasm-runner <path/to/app.wasm>");
            std::process::exit(2);
        });

    let wasm_bytes = std::fs::read(&path).unwrap_or_else(|err| {
        eprintln!("Failed to read {}: {err}", path.display());
        std::process::exit(1);
    });

    let title = format!(
        "Wasm × Lynx ({})",
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("guest.wasm")
    );

    lynx_host::run_window(
        WindowConfig::default()
            .with_title(title)
            .with_size(320.0, 525.0)
            .with_min_size(320.0, 480.0),
        WasmApp::new(wasm_bytes),
    );
}
