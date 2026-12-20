#![forbid(unsafe_code)]
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
#[cfg(not(target_arch = "wasm32"))]
fn main() {
    use lynx_dioxus::DioxusApp;
    use lynx_host::WindowConfig;

    lynx_host::run_window(
        WindowConfig::default()
            .with_title("Calculator (Dioxus 0.7 × Lynx)")
            .with_size(320.0, 525.0)
            .with_resizable(false),
        DioxusApp::new(lynx_dioxus_calculator::app)
            .with_options(lynx_dioxus_calculator::mount_options()),
    );
}

#[cfg(target_arch = "wasm32")]
fn main() {}
