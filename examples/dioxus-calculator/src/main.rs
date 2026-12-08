#![forbid(unsafe_code)]

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    use lynx_dioxus::prelude::*;

    launch_with_config(
        lynx_dioxus_calculator::app,
        WindowConfig::default()
            .with_title("Calculator (Dioxus 0.7 × Lynx)")
            .with_size(320.0, 525.0),
        lynx_dioxus_calculator::mount_options(),
    );
}

#[cfg(target_arch = "wasm32")]
fn main() {}
