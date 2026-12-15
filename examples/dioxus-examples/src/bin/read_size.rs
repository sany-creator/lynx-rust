#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
use lynx_dioxus_examples::pages::read_size::App;

fn main() {
    lynx_dioxus_examples::run_with_size(App, "Dioxus · Read Size", 520.0, 560.0);
}
