#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
use lynx_dioxus_examples::pages::struct_signal::App;

fn main() {
    lynx_dioxus_examples::run_with_size(App, "Dioxus · Struct Signal", 460.0, 640.0);
}
