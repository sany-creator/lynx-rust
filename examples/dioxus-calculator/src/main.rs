#![forbid(unsafe_code)]

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    use lynx_desktop::WindowConfig;

    lynx_desktop::run(
        WindowConfig::default()
            .with_title("Calculator (Dioxus 0.7 × Lynx)")
            .with_size(320.0, 525.0),
        |api, host| {
            lynx_dioxus::mount_with_options(
                api,
                host,
                lynx_dioxus_calculator::app,
                lynx_dioxus_calculator::mount_options(),
            )
        },
    );
}

#[cfg(target_arch = "wasm32")]
fn main() {}
