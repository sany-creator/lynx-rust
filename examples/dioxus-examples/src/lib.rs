//! Collection of small Dioxus 0.7 examples migrated to `lynx-dioxus`.
//!
//! Each example lives in [`pages`] as a normal `#[component]` function and has a
//! corresponding `src/bin/<name>.rs` launcher, so examples can be run individually:
//!
//! ```bash
//! cargo run -p lynx-dioxus-examples --bin lists
//! cargo run -p lynx-dioxus-examples --bin scroll_to_offset
//! ```

#![forbid(unsafe_code)]

pub mod pages;

use lynx_dioxus::prelude::*;

/// Shared page container styling (Lynx has no browser UA layout, so migrated pages provide
/// a minimal flex-column root instead of relying on HTML defaults).
pub const ROOT_STYLE: &str = "padding: 24px; display: flex; flex-direction: column; gap: 10px; width: 100%; height: 100%; background-color: #f5f5f7;";

/// Launches `app` in a default-sized window with the given title.
pub fn run(app: fn() -> Element, title: &str) -> ! {
    run_with_size(app, title, 460.0, 620.0)
}

/// Launches `app` in a window of the given logical size.
pub fn run_with_size(app: fn() -> Element, title: &str, width: f64, height: f64) -> ! {
    lynx_dioxus::launch_with_config(
        WindowConfig::default()
            .with_title(title)
            .with_size(width, height)
            .with_min_size(320.0, 360.0),
        DioxusApp::new(app),
    );
}
