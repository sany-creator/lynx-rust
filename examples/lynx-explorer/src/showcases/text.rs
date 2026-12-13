//! Typography & Inline Text showcase: size, weight, line-height, alignment, spans, tap counter.

use lynx_dioxus::prelude::*;

use crate::theme::ThemeMode;
use crate::ui::{SectionLabel, Stepper};

const ALIGNMENTS: [&str; 3] = ["left", "center", "right"];

#[component]
pub fn TextShowcase() -> Element {
    let theme = use_context::<Signal<ThemeMode>>();
    let p = theme().palette();

    let mut size = use_signal(|| 18i32);
    let mut bold = use_signal(|| false);
    let mut line_height = use_signal(|| 26i32);
    let mut align = use_signal(|| 0usize);
    let mut taps = use_signal(|| 0u32);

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

                // Live text sample
                div {
                    background_color: "{p.surface}",
                    border_width: "1px",
                    border_style: "solid",
                    border_color: "{p.border}",
                    border_radius: "14px",
                    padding: "16px",
                    margin_bottom: "16px",
                    display: "flex",
                    flex_direction: "column",

                    p {
                        font_size: "{size()}px",
                        font_weight: if bold() { "bold" } else { "normal" },
                        line_height: "{line_height()}px",
                        text_align: "{ALIGNMENTS[align()]}",
                        color: "{p.text}",
                        "The quick brown fox jumps over the lazy dog."
                    }

                    div { height: "14px" }

                    p {
                        font_size: "14px",
                        line_height: "22px",
                        color: "{p.muted}",
                        span { color: "{p.text}", "Inline " }
                        span { color: "{p.accent}", font_weight: "bold", "multi-colored" }
                        span { color: "{p.text}", " " }
                        span { color: "#10B981", "spans" }
                        span { color: "{p.text}", " share one " }
                        span { color: "#F59E0B", "flow" }
                        span { color: "{p.text}", "." }
                    }
                }

                SectionLabel { label: "FONT SIZE".to_owned() }
                div {
                    display: "flex",
                    flex_direction: "row",
                    align_items: "center",
                    margin_bottom: "16px",
                    Stepper {
                        on_dec: move |_| size.set((size() - 2).max(12)),
                        on_inc: move |_| size.set((size() + 2).min(40)),
                        value: format!("{}px", size()),
                    }
                }

                SectionLabel { label: "LINE HEIGHT".to_owned() }
                div {
                    display: "flex",
                    flex_direction: "row",
                    align_items: "center",
                    margin_bottom: "16px",
                    Stepper {
                        on_dec: move |_| line_height.set((line_height() - 2).max(14)),
                        on_inc: move |_| line_height.set((line_height() + 2).min(48)),
                        value: format!("{}px", line_height()),
                    }
                }

                SectionLabel { label: "WEIGHT & ALIGNMENT".to_owned() }
                div {
                    display: "flex",
                    flex_direction: "row",
                    flex_wrap: "wrap",
                    align_items: "center",
                    margin_bottom: "16px",

                    button {
                        height: "32px",
                        padding_left: "14px",
                        padding_right: "14px",
                        background_color: if bold() { "{p.elevated}" } else { "{p.surface}" },
                        border_width: "1px",
                        border_style: "solid",
                        border_color: if bold() { "{p.accent}" } else { "{p.border}" },
                        border_radius: "8px",
                        margin_right: "8px",
                        display: "flex",
                        align_items: "center",
                        justify_content: "center",
                        onclick: move |_| bold.toggle(),
                        span {
                            font_size: "12px",
                            font_weight: "bold",
                            color: if bold() { "{p.accent}" } else { "{p.muted}" },
                            if bold() { "Bold" } else { "Normal" }
                        }
                    }

                    for (i, a) in ALIGNMENTS.iter().enumerate() {
                        {
                            let active = align() == i;
                            rsx! {
                                button {
                                    key: "{a}",
                                    height: "32px",
                                    padding_left: "12px",
                                    padding_right: "12px",
                                    background_color: if active { "{p.elevated}" } else { "{p.surface}" },
                                    border_width: "1px",
                                    border_style: "solid",
                                    border_color: if active { "{p.accent}" } else { "{p.border}" },
                                    border_radius: "8px",
                                    margin_right: "8px",
                                    display: "flex",
                                    align_items: "center",
                                    justify_content: "center",
                                    onclick: move |_| align.set(i),
                                    span {
                                        font_size: "12px",
                                        font_weight: "bold",
                                        color: if active { "{p.accent}" } else { "{p.muted}" },
                                        "{a}"
                                    }
                                }
                            }
                        }
                    }
                }

                SectionLabel { label: "TAP COUNTER".to_owned() }
                div {
                    background_color: "{p.surface}",
                    border_width: "1px",
                    border_style: "solid",
                    border_color: "{p.border}",
                    border_radius: "14px",
                    padding: "18px",
                    display: "flex",
                    align_items: "center",
                    justify_content: "center",
                    onclick: move |_| taps += 1,
                    p {
                        font_size: "15px",
                        color: "{p.text}",
                        "Tap this text — count: "
                        span { color: "{p.accent}", font_weight: "bold", "{taps}" }
                    }
                }
            }
        }
    }
}
