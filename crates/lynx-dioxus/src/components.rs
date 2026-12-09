//! Cross-platform UI container components for `lynx-dioxus`.

use dioxus_core::{Element, EventHandler};
use dioxus_core_macro::{Props, component, rsx};
use dioxus_html as dioxus_elements;

/// Presentation style for [`Modal`].
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ModalPresentation {
    /// Centered dialog card over a dimmed backdrop.
    #[default]
    Dialog,
    /// Bottom sheet anchored to the bottom edge (similar to `FormSheet` / `BottomSheet`).
    Sheet,
}

/// Cross-platform in-view modal / bottom-sheet overlay component.
///
/// Renders within the same `VirtualDom` so `children` directly share local Dioxus signals and
/// contexts across macOS Clay, Android, iOS, and Wasm guests.
#[component]
pub fn Modal(
    open: bool,
    #[props(default)] presentation: ModalPresentation,
    #[props(default)] title: Option<String>,
    #[props(default)] onclose: Option<EventHandler<()>>,
    children: Element,
) -> Element {
    if !open {
        return rsx! {};
    }

    let (justify_content, card_radius, card_width, card_margin) = match presentation {
        ModalPresentation::Dialog => ("center", "16px", "86%", "0px"),
        ModalPresentation::Sheet => ("flex-end", "20px 20px 0px 0px", "100%", "0px"),
    };

    rsx! {
        div {
            position: "fixed",
            top: "0px",
            left: "0px",
            width: "100%",
            height: "100%",
            background_color: "rgba(0, 0, 0, 0.48)",
            display: "flex",
            flex_direction: "column",
            justify_content: "{justify_content}",
            align_items: "center",
            onclick: move |_| {
                if let Some(handler) = &onclose {
                    handler.call(());
                }
            },
            div {
                width: "{card_width}",
                margin: "{card_margin}",
                background_color: "#FFFFFF",
                border_radius: "{card_radius}",
                padding: "20px",
                display: "flex",
                flex_direction: "column",
                onclick: move |evt| {
                    evt.stop_propagation();
                },
                if let Some(heading) = title {
                    div {
                        display: "flex",
                        flex_direction: "row",
                        justify_content: "space-between",
                        align_items: "center",
                        margin_bottom: "12px",
                        p {
                            font_size: "18px",
                            font_weight: "bold",
                            color: "#111827",
                            "{heading}"
                        }
                        if onclose.is_some() {
                            button {
                                padding: "6px 12px",
                                background_color: "#E5E7EB",
                                border_radius: "8px",
                                color: "#111827",
                                font_size: "14px",
                                onclick: move |evt| {
                                    evt.stop_propagation();
                                    if let Some(handler) = &onclose {
                                        handler.call(());
                                    }
                                },
                                "Close"
                            }
                        }
                    }
                }
                {children}
            }
        }
    }
}
