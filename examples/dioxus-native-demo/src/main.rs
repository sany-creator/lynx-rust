#![forbid(unsafe_code)]
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod app;

use lynx_dioxus::DioxusApp;
use lynx_host::WindowConfig;

fn main() {
    lynx_host::run_window(
        WindowConfig::default()
            .with_title("Dioxus 0.7 × Lynx")
            .with_size(480.0, 800.0)
            .with_min_size(360.0, 540.0),
        DioxusApp::new(app::App)
            .with_compiled_css(include_bytes!(concat!(env!("OUT_DIR"), "/app.lynx.css"))),
    );
}
