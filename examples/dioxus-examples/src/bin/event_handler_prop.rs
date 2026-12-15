#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
use lynx_dioxus_examples::pages::event_handler_prop::App;

fn main() {
    lynx_dioxus_examples::run_with_size(App, "Dioxus · Event Handler Prop", 460.0, 560.0);
}
