#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
use lynx_dioxus_examples::pages::lifting_state::App;

fn main() {
    lynx_dioxus_examples::run_with_size(App, "Dioxus · Lifting State", 460.0, 520.0);
}
