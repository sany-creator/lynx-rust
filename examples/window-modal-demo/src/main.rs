#![forbid(unsafe_code)]

use lynx_host::WindowConfig;

fn main() {
    lynx_host::run(|app| {
        app.open(
            WindowConfig::default()
                .with_title("Window & Modal Demo")
                .with_size(420.0, 680.0),
            lynx_window_modal_demo::root_app(app),
        )
        .expect("open Window & Modal demo");
    });
}
