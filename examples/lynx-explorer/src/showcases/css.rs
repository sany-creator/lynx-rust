//! Gradients, Shadows & Variables showcase: linear gradients, box-shadow elevations, pill radii.

use lynx_dioxus::prelude::*;

use crate::theme::ThemeMode;
use crate::ui::SectionLabel;

const ACCENTS: [&str; 4] = ["#2563EB", "#7C3AED", "#E11D48", "#059669"];

#[component]
pub fn CssShowcase() -> Element {
    let theme = use_context::<Signal<ThemeMode>>();
    let p = theme().palette();

    let mut accent = use_signal(|| 0usize);

    let shadows: [&str; 3] = if p.is_dark {
        [
            "0 1px 2px rgba(0,0,0,0.45)",
            "0 4px 12px rgba(0,0,0,0.55)",
            "0 12px 28px rgba(0,0,0,0.65)",
        ]
    } else {
        [
            "0 1px 2px rgba(15,23,42,0.10)",
            "0 4px 12px rgba(15,23,42,0.16)",
            "0 12px 28px rgba(15,23,42,0.22)",
        ]
    };
    let shadow_labels = ["sm", "md", "lg"];

    rsx! {
        div {
            width: "100%",
            height: "100%",
            display: "flex",
            flex_direction: "column",

            div {
                flex: "1",
                overflow_y: "scroll",
                padding_left: "18px",
                padding_right: "18px",
                padding_top: "18px",
                padding_bottom: "18px",
                display: "flex",
                flex_direction: "column",

                SectionLabel { label: "LINEAR GRADIENT".to_owned() }

                div {
                    height: "110px",
                    background_image: "linear-gradient(135deg, {ACCENTS[accent()]}, {p.primary})",
                    border_radius: "14px",
                    margin_bottom: "16px",
                    display: "flex",
                    align_items: "flex-end",
                    padding_left: "16px",
                    padding_bottom: "14px",
                    span {
                        font_size: "14px",
                        font_weight: "bold",
                        color: "#FFFFFF",
                        "linear-gradient(135deg, …)"
                    }
                }

                SectionLabel { label: "ACCENT COLOR".to_owned() }

                div {
                    display: "flex",
                    flex_direction: "row",
                    align_items: "center",
                    margin_bottom: "16px",

                    for (i, color) in ACCENTS.iter().enumerate() {
                        {
                            let active = accent() == i;
                            let ring = if active { p.text } else { p.border };
                            rsx! {
                                button {
                                    key: "{color}",
                                    width: "34px",
                                    height: "34px",
                                    border_radius: "17px",
                                    background_color: "{color}",
                                    border_width: if active { "3px" } else { "1px" },
                                    border_style: "solid",
                                    border_color: "{ring}",
                                    margin_right: "10px",
                                    onclick: move |_| accent.set(i),
                                }
                            }
                        }
                    }
                }

                SectionLabel { label: "BOX-SHADOW ELEVATION".to_owned() }

                for (i, shadow) in shadows.iter().enumerate() {
                    {
                        rsx! {
                            div {
                                key: "shadow{i}",
                                height: "56px",
                                background_color: "{p.surface}",
                                border_width: "1px",
                                border_style: "solid",
                                border_color: "{p.border}",
                                border_radius: "12px",
                                box_shadow: "{shadow}",
                                margin_bottom: "16px",
                                padding_left: "14px",
                                display: "flex",
                                align_items: "center",
                                span {
                                    font_size: "13px",
                                    font_weight: "bold",
                                    color: "{p.text}",
                                    "Elevation {shadow_labels[i]}"
                                }
                            }
                        }
                    }
                }

                SectionLabel { label: "PILL & CIRCLE RADII".to_owned() }

                div {
                    display: "flex",
                    flex_direction: "row",
                    align_items: "center",
                    margin_bottom: "16px",

                    div {
                        height: "40px",
                        padding_left: "20px",
                        padding_right: "20px",
                        background_color: "{ACCENTS[accent()]}",
                        border_radius: "999px",
                        margin_right: "14px",
                        display: "flex",
                        align_items: "center",
                        justify_content: "center",
                        span { font_size: "13px", font_weight: "bold", color: "#FFFFFF", "Pill" }
                    }

                    div {
                        width: "64px",
                        height: "64px",
                        background_color: "{ACCENTS[accent()]}",
                        border_radius: "50%",
                        display: "flex",
                        align_items: "center",
                        justify_content: "center",
                        span { font_size: "12px", font_weight: "bold", color: "#FFFFFF", "Circle" }
                    }
                }
            }
        }
    }
}
