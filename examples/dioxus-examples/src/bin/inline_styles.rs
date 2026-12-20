#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
use lynx_dioxus_examples::pages::inline_styles::App;

fn main() {
    lynx_dioxus_examples::run_with_size(App, "Dioxus · Inline Styles", 480.0, 600.0);
}
