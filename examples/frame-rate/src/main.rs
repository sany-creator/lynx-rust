//! Native Linux frame-rate comparison. Only the window clock varies between the two views.
//! Run `cargo run -p frame-rate -- 60 144`.
#[cfg(target_os = "linux")]
use std::sync::OnceLock;
#[cfg(target_os = "linux")]
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
use lynx_dioxus::prelude::*;

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("Per-window frame rate selection requires the Linux host.");
}

#[cfg(target_os = "linux")]
fn main() {
    use std::num::NonZeroU16;
    let mut rates = Vec::new();
    for arg in std::env::args().skip(1) {
        let Ok(fps @ 1..=1000) = arg.parse::<u16>() else {
            eprintln!("Expected a frame rate from 1 to 1000, got {arg:?}");
            std::process::exit(2);
        };
        rates.push(fps);
    }
    if rates.is_empty() {
        rates.extend([60, 144]);
    }
    lynx_host::run(move |host| {
        for fps in rates {
            let mut config = lynx_host::WindowConfig::default()
                .with_title(format!("Frame rate · {fps} FPS"))
                .with_size(608.0, 260.0)
                .with_min_size(608.0, 220.0);
            config.target_fps = NonZeroU16::new(fps);
            host.open(config, DioxusApp::new(motion).with_context(fps))
                .expect("open frame rate window");
        }
    });
}

#[cfg(target_os = "linux")]
fn motion() -> Element {
    let fps = consume_context::<u16>();
    let mut right = use_signal_sync(|| false);
    let bridge = use_lynx_bridge();
    use_hook(move || {
        // Keep all windows on the same turnaround schedule.
        // Clay interpolates the transform; the worker only changes the endpoint.
        static START: OnceLock<Instant> = OnceLock::new();
        let start = *START.get_or_init(Instant::now);
        std::thread::spawn(move || {
            loop {
                let leg = start.elapsed().as_millis() as u64 / 1200 + 1;
                let next = start + Duration::from_millis(leg * 1200);
                std::thread::sleep(next.saturating_duration_since(Instant::now()));
                if let Ok(mut value) = right.try_write() {
                    *value = leg % 2 == 1;
                } else {
                    break;
                }
                if bridge.schedule_render().is_err() {
                    break;
                }
            }
        });
    });
    let transform = if right() {
        "translateX(576px)"
    } else {
        "translateX(0px)"
    };
    rsx! {
        div {
            width: "100%", height: "100%", background_color: "#000000",
            display: "flex", flex_direction: "column", align_items: "center",
            justify_content: "center",
            span { font_size: "22px", font_weight: "bold", color: "#FFFFFF", "Target: {fps} FPS" }
            div {
                width: "608px", margin_top: "28px", margin_bottom: "28px",
                display: "flex", flex_direction: "row", justify_content: "flex-start",
                div {
                    width: "32px", height: "32px", background_color: "#FFFFFF",
                    transition: "transform 1s linear", transform: "{transform}",
                }
            }
            span { font_size: "14px", color: "#94A3B8", "576 px/s   ·   1 s per pass   ·   200 ms pause" }
        }
    }
}
