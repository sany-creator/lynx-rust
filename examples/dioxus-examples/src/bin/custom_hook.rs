#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
use lynx_dioxus_examples::pages::custom_hook::App;

fn main() {
    lynx_dioxus_examples::run_with_size(App, "Dioxus · Custom Hook", 460.0, 620.0);
}
