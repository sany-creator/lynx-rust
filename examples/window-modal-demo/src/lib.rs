//! Cross-platform `<Window>` + `<Modal>` demo running identically on macOS Clay and Android.

#![forbid(unsafe_code)]

use lynx_dioxus::prelude::*;
use lynx_host::dioxus::{Window, WindowContent, with_host_app};

/// Builds the root [`DioxusApp`] with [`lynx_host::HostApp`] injected into context.
pub fn root_app(app: &lynx_host::HostApp) -> DioxusApp {
    with_host_app(app, DioxusApp::new(MainPage))
}

#[component]
pub fn MainPage() -> Element {
    let mut count = use_signal(|| 0i64);
    let mut show_dialog = use_signal(|| false);
    let mut show_sheet = use_signal(|| false);
    let mut show_window = use_signal(|| false);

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
                font_size: "15px",
                color: "#475569",
                margin_bottom: "20px",
                "Local signal count: {count}"
            }
            button {
                padding: "14px 18px",
                margin_bottom: "12px",
                background_color: "#2563EB",
                border_radius: "10px",
                color: "#FFFFFF",
                font_size: "16px",
                onclick: move |_| show_dialog.set(true),
                "Open Dialog Modal"
            }
            button {
                padding: "14px 18px",
                margin_bottom: "12px",
                background_color: "#0D9488",
                border_radius: "10px",
                color: "#FFFFFF",
                font_size: "16px",
                onclick: move |_| show_sheet.set(true),
                "Open Bottom Sheet"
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
                if show_window() {
                    "Child <Window> state: OPEN"
                } else {
                    "Child <Window> state: CLOSED"
                }
            }

            Modal {
                open: show_dialog(),
                presentation: ModalPresentation::Dialog,
                title: "Dialog Modal",
                onclose: move |_| show_dialog.set(false),
                p {
                    font_size: "15px",
                    color: "#334155",
                    margin_bottom: "14px",
                    "Shares parent local signal directly: {count}"
                }
                button {
                    padding: "12px 16px",
                    background_color: "#2563EB",
                    border_radius: "8px",
                    color: "#FFFFFF",
                    font_size: "15px",
                    onclick: move |_| count += 1,
                    "+1 Local Count"
                }
            }

            Modal {
                open: show_sheet(),
                presentation: ModalPresentation::Sheet,
                title: "Bottom Sheet",
                onclose: move |_| show_sheet.set(false),
                p {
                    font_size: "15px",
                    color: "#334155",
                    margin_bottom: "14px",
                    "Anchored bottom sheet inside the same LynxView. Count = {count}"
                }
                button {
                    padding: "12px 16px",
                    background_color: "#0D9488",
                    border_radius: "8px",
                    color: "#FFFFFF",
                    font_size: "15px",
                    onclick: move |_| count += 10,
                    "+10 Local Count"
                }
            }

            if show_window() {
                Window {
                    title: "Child Window (Independent LynxView)",
                    width: 340.0,
                    height: 420.0,
                    background_color: 0xFF0F_172Au32,
                    onclose: move |_| show_window.set(false),
                    content: child_content.clone(),
                }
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
