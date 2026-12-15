#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
use lynx_dioxus_examples::pages::scroll_to_offset::App;

fn main() {
    lynx_dioxus_examples::run_with_size(App, "Dioxus · Scroll To Offset", 520.0, 800.0);
}
