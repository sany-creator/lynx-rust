#![forbid(unsafe_code)]
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
use lynx_host::WindowConfig;

fn main() {
    lynx_host::run(|app| {
        app.open(
            WindowConfig::default()
                .with_title("Window & Modal Demo")
                .with_size(420.0, 680.0)
                .with_min_size(360.0, 520.0),
            lynx_window_modal_demo::root_app(app),
        )
        .expect("open Window & Modal demo");
    });
}
