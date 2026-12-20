//! Transitions & Transforms showcase: scale, rotate, translate, and width/color morphs.

use lynx_dioxus::prelude::*;

use crate::theme::ThemeMode;
use crate::ui::SectionLabel;

#[component]
pub fn AnimationShowcase() -> Element {
    let theme = use_context::<Signal<ThemeMode>>();
    let p = theme().palette();

    let mut morph = use_signal(|| false);
    let mut scale = use_signal(|| false);
    let mut rotate = use_signal(|| false);
    let mut translate = use_signal(|| false);

    let morph_width = if morph() { "190px" } else { "80px" };
    let morph_bg = if morph() { p.accent } else { p.primary };
    let scale_tf = if scale() { "scale(1.18)" } else { "scale(1.0)" };
    let rotate_tf = if rotate() {
        "rotate(30deg)"
    } else {
        "rotate(0deg)"
    };
    let translate_tf = if translate() {
        "translate(40px, 0px)"
    } else {
        "translate(0px, 0px)"
    };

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

                SectionLabel { label: "TRANSITION (width & color morph)".to_owned() }

                div {
                    height: "110px",
                    background_color: "{p.surface}",
                    border_width: "1px",
                    border_style: "solid",
                    border_color: "{p.border}",
                    border_radius: "14px",
                    margin_bottom: "16px",
                    padding: "16px",
                    display: "flex",
                    align_items: "center",
                    justify_content: "center",

                    button {
                        width: "{morph_width}",
                        height: "64px",
                        background_color: "{morph_bg}",
                        border_radius: "12px",
                        transition: "all 0.35s ease",
                        onclick: move |_| morph.toggle(),
                    }
                }

                SectionLabel { label: "TRANSFORM — SCALE".to_owned() }

                div {
                    height: "120px",
                    background_color: "{p.surface}",
                    border_width: "1px",
                    border_style: "solid",
                    border_color: "{p.border}",
                    border_radius: "14px",
                    margin_bottom: "16px",
                    display: "flex",
                    align_items: "center",
                    justify_content: "center",

                    button {
                        width: "70px",
                        height: "70px",
                        background_color: "{p.accent}",
                        border_radius: "14px",
                        transition: "transform 0.3s ease",
                        transform: "{scale_tf}",
                        onclick: move |_| scale.toggle(),
                    }
                }

                SectionLabel { label: "TRANSFORM — ROTATE".to_owned() }

                div {
                    height: "120px",
                    background_color: "{p.surface}",
                    border_width: "1px",
                    border_style: "solid",
                    border_color: "{p.border}",
                    border_radius: "14px",
                    margin_bottom: "16px",
                    display: "flex",
                    align_items: "center",
                    justify_content: "center",

                    button {
                        width: "70px",
                        height: "70px",
                        background_color: "#10B981",
                        border_radius: "18px",
                        transition: "transform 0.3s ease",
                        transform: "{rotate_tf}",
                        onclick: move |_| rotate.toggle(),
                    }
                }

                SectionLabel { label: "TRANSFORM — TRANSLATE".to_owned() }

                div {
                    height: "120px",
                    background_color: "{p.surface}",
                    border_width: "1px",
                    border_style: "solid",
                    border_color: "{p.border}",
                    border_radius: "14px",
                    display: "flex",
                    align_items: "center",
                    justify_content: "flex-start",
                    padding_left: "16px",

                    button {
                        width: "70px",
                        height: "70px",
                        background_color: "#F59E0B",
                        border_radius: "35px",
                        transition: "transform 0.3s ease",
                        transform: "{translate_tf}",
                        onclick: move |_| translate.toggle(),
                    }
                }

                span {
                    font_size: "12px",
                    color: "{p.muted}",
                    "Tap each card to toggle its transition + transform."
                }
            }
        }
    }
}
