//! Cross-platform `<Window>` demo showcasing system `Dialog`, system `Sheet`, and independent
//! child `Window` identically on macOS Clay and Android.

#![forbid(unsafe_code)]

mod window;

use std::sync::Arc;

use lynx_dioxus::prelude::*;
use lynx_host::WindowPresentation;
use window::{Window, WindowContent, with_host_app};

#[derive(Clone)]
struct DismissCallback(Arc<dyn Fn() + Send + Sync>);

/// Builds the root [`DioxusApp`] with [`lynx_host::HostApp`] injected into context.
pub fn root_app(app: &lynx_host::HostApp) -> DioxusApp {
    with_host_app(app, DioxusApp::new(MainPage))
}

#[component]
pub fn MainPage() -> Element {
    let mut show_dialog = use_signal_sync(|| false);
    let mut show_sheet = use_signal_sync(|| false);
    let mut show_window = use_signal(|| false);
    let bridge = use_lynx_bridge();

    let dialog_content = use_hook(|| {
        let bridge_cb = bridge.clone();
        WindowContent::new(move || {
            let b = bridge_cb.clone();
            DioxusApp::new(SystemDialogPage).with_context(DismissCallback(Arc::new(move || {
                let mut sig = show_dialog;
                sig.set(false);
                let _ = b.schedule_render();
            })))
        })
    });
    let sheet_content = use_hook(|| {
        let bridge_cb = bridge.clone();
        WindowContent::new(move || {
            let b = bridge_cb.clone();
            DioxusApp::new(SystemSheetPage).with_context(DismissCallback(Arc::new(move || {
                let mut sig = show_sheet;
                sig.set(false);
                let _ = b.schedule_render();
            })))
        })
    });
    let child_content = use_hook(|| WindowContent::new(|| DioxusApp::new(ChildWindowPage)));

    rsx! {
        div {
            width: "100%",
            height: "100%",
            background_color: "#F8FAFC",
            padding: "24px",
            display: "flex",
            flex_direction: "column",
            p {
                font_size: "24px",
                font_weight: "bold",
                color: "#0F172A",
                margin_bottom: "8px",
                "Window & Modal Demo"
            }
            p {
                font_size: "14px",
                color: "#475569",
                margin_bottom: "20px",
                "Native OS Dialog, Sheet, and Multi-Window via <Window>"
            }
            button {
                padding: "14px 18px",
                margin_bottom: "12px",
                background_color: "#2563EB",
                border_radius: "10px",
                color: "#FFFFFF",
                font_size: "16px",
                onclick: move |_| show_dialog.toggle(),
                if show_dialog() {
                    "Close System Dialog"
                } else {
                    "Open System Dialog"
                }
            }
            button {
                padding: "14px 18px",
                margin_bottom: "12px",
                background_color: "#0D9488",
                border_radius: "10px",
                color: "#FFFFFF",
                font_size: "16px",
                onclick: move |_| show_sheet.toggle(),
                if show_sheet() {
                    "Close System Sheet"
                } else {
                    "Open System Sheet"
                }
            }
            button {
                padding: "14px 18px",
                margin_bottom: "12px",
                background_color: "#7C3AED",
                border_radius: "10px",
                color: "#FFFFFF",
                font_size: "16px",
                onclick: move |_| show_window.toggle(),
                if show_window() {
                    "Close Child <Window>"
                } else {
                    "Open Child <Window>"
                }
            }
            p {
                font_size: "13px",
                color: "#64748B",
                margin_top: "8px",
                "Dialog: {show_dialog()} | Sheet: {show_sheet()} | Window: {show_window()}"
            }

            if show_dialog() {
                Window {
                    title: "System Dialog",
                    width: 340.0,
                    height: 240.0,
                    presentation: WindowPresentation::Dialog,
                    background_color: 0xFFFF_FFFFu32,
                    onclose: move |_| show_dialog.set(false),
                    content: dialog_content.clone(),
                }
            }

            if show_sheet() {
                Window {
                    title: "System Sheet",
                    width: 360.0,
                    height: 280.0,
                    presentation: WindowPresentation::Sheet,
                    background_color: 0xFFFF_FFFFu32,
                    onclose: move |_| show_sheet.set(false),
                    content: sheet_content.clone(),
                }
            }

            if show_window() {
                Window {
                    title: "Child Window",
                    width: 340.0,
                    height: 420.0,
                    presentation: WindowPresentation::Window,
                    background_color: 0xFF0F_172Au32,
                    onclose: move |_| show_window.set(false),
                    content: child_content.clone(),
                }
            }
        }
    }
}

#[component]
fn SystemDialogPage() -> Element {
    let mut taps = use_signal(|| 0i64);
    let dismiss = use_context::<DismissCallback>();

    rsx! {
        div {
            width: "100%",
            height: "100%",
            background_color: "#FFFFFF",
            padding: "22px",
            display: "flex",
            flex_direction: "column",
            justify_content: "center",
            p {
                font_size: "20px",
                font_weight: "bold",
                color: "#0F172A",
                margin_bottom: "8px",
                "System Dialog"
            }
            p {
                font_size: "14px",
                color: "#475569",
                margin_bottom: "16px",
                "Android system Dialog / macOS floating dialog (taps: {taps})"
            }
            button {
                padding: "12px 16px",
                margin_bottom: "10px",
                background_color: "#2563EB",
                border_radius: "8px",
                color: "#FFFFFF",
                font_size: "15px",
                onclick: move |_| taps += 1,
                "+1 inside System Dialog"
            }
            button {
                padding: "10px 16px",
                background_color: "#E2E8F0",
                border_radius: "8px",
                color: "#0F172A",
                font_size: "14px",
                onclick: move |_| (dismiss.0)(),
                "Close Dialog"
            }
        }
    }
}

#[component]
fn SystemSheetPage() -> Element {
    let mut taps = use_signal(|| 0i64);
    let dismiss = use_context::<DismissCallback>();

    rsx! {
        div {
            width: "100%",
            height: "100%",
            background_color: "#FFFFFF",
            padding: "22px",
            display: "flex",
            flex_direction: "column",
            justify_content: "center",
            p {
                font_size: "20px",
                font_weight: "bold",
                color: "#0F172A",
                margin_bottom: "8px",
                "System Sheet"
            }
            p {
                font_size: "14px",
                color: "#475569",
                margin_bottom: "16px",
                "Android bottom Dialog / macOS attached sheet (taps: {taps})"
            }
            button {
                padding: "12px 16px",
                margin_bottom: "10px",
                background_color: "#0D9488",
                border_radius: "8px",
                color: "#FFFFFF",
                font_size: "15px",
                onclick: move |_| taps += 1,
                "+1 inside System Sheet"
            }
            button {
                padding: "10px 16px",
                background_color: "#E2E8F0",
                border_radius: "8px",
                color: "#0F172A",
                font_size: "14px",
                onclick: move |_| (dismiss.0)(),
                "Done"
            }
        }
    }
}

#[component]
fn ChildWindowPage() -> Element {
    let mut sub_count = use_signal(|| 0i64);

    rsx! {
        div {
            width: "100%",
            height: "100%",
            background_color: "#0F172A",
            padding: "24px",
            display: "flex",
            flex_direction: "column",
            justify_content: "center",
            align_items: "center",
            p {
                font_size: "22px",
                font_weight: "bold",
                color: "#F8FAFC",
                margin_bottom: "12px",
                "Child <Window>"
            }
            p {
                font_size: "15px",
                color: "#94A3B8",
                margin_bottom: "20px",
                "Independent NSWindow / Android Activity (clicks: {sub_count})"
            }
            button {
                padding: "14px 20px",
                background_color: "#38BDF8",
                border_radius: "10px",
                color: "#0F172A",
                font_size: "16px",
                font_weight: "bold",
                onclick: move |_| sub_count += 1,
                "Tap inside Child Window"
            }
        }
    }
}
