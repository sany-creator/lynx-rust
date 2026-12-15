#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
use lynx_dioxus_examples::pages::nested_listeners::App;

fn main() {
    lynx_dioxus_examples::run_with_size(App, "Dioxus · Nested Listeners", 460.0, 520.0);
}
