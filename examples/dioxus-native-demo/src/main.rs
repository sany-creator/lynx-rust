#![forbid(unsafe_code)]

mod app;

fn main() {
    lynx_dioxus::launch(app::App);
}
