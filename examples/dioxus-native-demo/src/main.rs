#![forbid(unsafe_code)]

mod app;

use lynx_desktop::WindowConfig;
use lynx_dioxus::MountOptions;

fn main() {
    lynx_desktop::run(
        WindowConfig::default()
            .with_title("Dioxus 0.7 × Lynx")
            .with_size(480.0, 800.0),
        |api, host| {
            lynx_dioxus::mount_with_options(
                api,
                host,
                app::App,
                MountOptions::default()
                    .with_compiled_css(include_bytes!(concat!(env!("OUT_DIR"), "/app.lynx.css"))),
            )
        },
    );
}
