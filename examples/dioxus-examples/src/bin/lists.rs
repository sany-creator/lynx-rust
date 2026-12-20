#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
use lynx_dioxus_examples::pages::lists::App;

fn main() {
    lynx_dioxus_examples::run(App, "Dioxus · Lists");
}
