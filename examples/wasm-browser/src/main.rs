#![forbid(unsafe_code)]

use lynx_host::WindowConfig;

fn main() {
    let initial_url = std::env::args().nth(1);

    lynx_host::run(move |app| {
        app.open(
            WindowConfig::default()
                .with_title("Lynx Wasm Browser")
                .with_size(640.0, 560.0)
                .with_min_size(480.0, 420.0)
                .with_background_color(0xFF0F_1117),
            lynx_wasm_browser::browser_app(app, initial_url),
        )
        .expect("open Lynx Wasm Browser");
    });
}
