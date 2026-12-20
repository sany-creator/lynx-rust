#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
use lynx_dioxus_examples::pages::read_signal::App;

fn main() {
    lynx_dioxus_examples::run_with_size(App, "Dioxus · ReadSignal", 460.0, 460.0);
}
