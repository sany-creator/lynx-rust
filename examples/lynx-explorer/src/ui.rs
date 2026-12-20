//! Small shared UI primitives used across the Explorer shell and showcase pages.

use lynx_dioxus::prelude::*;

use crate::theme::ThemeMode;

/// Visual emphasis for [`Button`].
#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub enum ButtonKind {
    /// Branded primary action.
    Primary,
    /// Neutral, elevated surface.
    #[default]
    Neutral,
    /// Subtle outline with accent text.
    Ghost,
}

/// A compact, theme-aware button.
#[component]
pub fn Button(
    label: String,
    onclick: EventHandler<MouseEvent>,
    #[props(default)] kind: ButtonKind,
) -> Element {
    let theme = use_context::<Signal<ThemeMode>>();
    let p = theme().palette();
    let (bg, fg, border) = match kind {
        ButtonKind::Primary => (p.primary, "#FFFFFF", p.primary),
        ButtonKind::Neutral => (p.elevated, p.text, p.border),
        ButtonKind::Ghost => (p.surface, p.accent, p.border),
    };

    rsx! {
        button {
            height: "36px",
            padding_left: "14px",
            padding_right: "14px",
            background_color: "{bg}",
            border_width: "1px",
            border_style: "solid",
            border_color: "{border}",
            border_radius: "9px",
            display: "flex",
            align_items: "center",
            justify_content: "center",
            onclick: move |e| onclick.call(e),
            span {
                font_size: "13px",
                font_weight: "bold",
                color: "{fg}",
                "{label}"
            }
        }
    }
}

/// Uppercase muted section label with a small accent marker.
#[component]
pub fn SectionLabel(label: String) -> Element {
    let theme = use_context::<Signal<ThemeMode>>();
    let p = theme().palette();

    rsx! {
        div {
            display: "flex",
            flex_direction: "row",
            align_items: "center",
            margin_bottom: "8px",
            div {
                width: "3px",
                height: "12px",
                border_radius: "2px",
                background_color: "{p.accent}",
                margin_right: "8px",
            }
            span {
                font_size: "11px",
                font_weight: "bold",
                color: "{p.muted}",
                "{label}"
            }
        }
    }
}

/// A small pill showing a short status line (accent color per `tone`).
#[component]
pub fn Badge(label: String, bg: &'static str, fg: &'static str) -> Element {
    rsx! {
        div {
            background_color: "{bg}",
            border_radius: "6px",
            padding_left: "8px",
            padding_right: "8px",
            padding_top: "4px",
            padding_bottom: "4px",
            display: "flex",
            align_items: "center",
            justify_content: "center",
            span {
                font_size: "11px",
                font_weight: "bold",
                color: "{fg}",
                "{label}"
            }
        }
    }
}

/// A compact `− value +` stepper used across the interactive showcases.
#[component]
pub fn Stepper(
    on_dec: EventHandler<MouseEvent>,
    on_inc: EventHandler<MouseEvent>,
    value: String,
) -> Element {
    let theme = use_context::<Signal<ThemeMode>>();
    let p = theme().palette();

    rsx! {
        div {
            display: "flex",
            flex_direction: "row",
            align_items: "center",
            button {
                width: "34px",
                height: "34px",
                background_color: "{p.elevated}",
                border_width: "1px",
                border_style: "solid",
                border_color: "{p.border}",
                border_radius: "9px",
                display: "flex",
                align_items: "center",
                justify_content: "center",
                onclick: move |e| on_dec.call(e),
                span { font_size: "16px", font_weight: "bold", color: "{p.text}", "−" }
            }
            div {
                min_width: "70px",
                display: "flex",
                align_items: "center",
                justify_content: "center",
                span { font_size: "14px", font_weight: "bold", color: "{p.text}", "{value}" }
            }
            button {
                width: "34px",
                height: "34px",
                background_color: "{p.elevated}",
                border_width: "1px",
                border_style: "solid",
                border_color: "{p.border}",
                border_radius: "9px",
                display: "flex",
                align_items: "center",
                justify_content: "center",
                onclick: move |e| on_inc.call(e),
                span { font_size: "16px", font_weight: "bold", color: "{p.text}", "+" }
            }
        }
    }
}
