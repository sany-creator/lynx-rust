//! View & Box Model showcase: background, radius, borders, opacity, visibility, z-order.

use lynx_dioxus::prelude::*;

use crate::theme::ThemeMode;
use crate::ui::{Button, ButtonKind, SectionLabel, Stepper};

const SWATCHES: [&str; 5] = ["#2563EB", "#10B981", "#F59E0B", "#EF4444", "#8B5CF6"];

#[component]
pub fn ViewShowcase() -> Element {
    let theme = use_context::<Signal<ThemeMode>>();
    let p = theme().palette();

    let mut bg = use_signal(|| 0usize);
    let mut radius = use_signal(|| 8i32);
    let mut border_w = use_signal(|| 2i32);
    let mut border_c = use_signal(|| 0usize);
    let mut opaque = use_signal(|| true);
    let mut visible = use_signal(|| true);
    let zs = use_signal(|| [1i32, 2, 3]);

    let opacity = if opaque() { "1" } else { "0.35" };
    let visibility = if visible() { "visible" } else { "hidden" };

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

                // Live box stage
                div {
                    height: "170px",
                    background_color: "{p.surface}",
                    border_width: "1px",
                    border_style: "solid",
                    border_color: "{p.border}",
                    border_radius: "14px",
                    margin_bottom: "16px",
                    display: "flex",
                    align_items: "center",
                    justify_content: "center",

                    div {
                        width: "150px",
                        height: "110px",
                        background_color: "{SWATCHES[bg()]}",
                        border_width: "{border_w()}px",
                        border_style: "solid",
                        border_color: "{SWATCHES[border_c()]}",
                        border_radius: "{radius()}px",
                        opacity: "{opacity}",
                        visibility: "{visibility}",
                    }
                }

                SectionLabel { label: "BACKGROUND".to_owned() }

                div {
                    display: "flex",
                    flex_direction: "row",
                    align_items: "center",
                    margin_bottom: "16px",
                    for (i, color) in SWATCHES.iter().enumerate() {
                        {
                            let active = bg() == i;
                            let ring = if active { p.accent } else { p.border };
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
                                    onclick: move |_| bg.set(i),
                                }
                            }
                        }
                    }
                }

                SectionLabel { label: "BORDER RADIUS".to_owned() }

                div {
                    display: "flex",
                    flex_direction: "row",
                    align_items: "center",
                    margin_bottom: "16px",
                    Stepper {
                        on_dec: move |_| radius.set((radius() - 4).max(0)),
                        on_inc: move |_| radius.set((radius() + 4).min(40)),
                        value: format!("{}px", radius()),
                    }
                }

                SectionLabel { label: "BORDER WIDTH & COLOR".to_owned() }

                div {
                    display: "flex",
                    flex_direction: "row",
                    align_items: "center",
                    margin_bottom: "10px",
                    Stepper {
                        on_dec: move |_| border_w.set((border_w() - 1).max(0)),
                        on_inc: move |_| border_w.set((border_w() + 1).min(6)),
                        value: format!("{}px", border_w()),
                    }
                }

                div {
                    display: "flex",
                    flex_direction: "row",
                    align_items: "center",
                    margin_bottom: "16px",
                    for (i, color) in SWATCHES.iter().enumerate() {
                        {
                            let active = border_c() == i;
                            let ring = if active { p.accent } else { p.border };
                            rsx! {
                                button {
                                    key: "b{color}",
                                    width: "30px",
                                    height: "30px",
                                    border_radius: "15px",
                                    background_color: "{color}",
                                    border_width: if active { "3px" } else { "1px" },
                                    border_style: "solid",
                                    border_color: "{ring}",
                                    margin_right: "10px",
                                    onclick: move |_| border_c.set(i),
                                }
                            }
                        }
                    }
                }

                SectionLabel { label: "OPACITY & VISIBILITY".to_owned() }

                div {
                    display: "flex",
                    flex_direction: "row",
                    align_items: "center",
                    margin_bottom: "16px",
                    Button {
                        label: if opaque() { "Opacity: 100%".to_owned() } else { "Opacity: 35%".to_owned() },
                        kind: ButtonKind::Neutral,
                        onclick: move |_| opaque.toggle(),
                    }
                    div { width: "10px" }
                    Button {
                        label: if visible() { "Visible".to_owned() } else { "Hidden".to_owned() },
                        kind: ButtonKind::Ghost,
                        onclick: move |_| visible.toggle(),
                    }
                }

                SectionLabel { label: "NESTED Z-ORDER (tap to raise)".to_owned() }

                div {
                    height: "130px",
                    background_color: "{p.surface}",
                    border_width: "1px",
                    border_style: "solid",
                    border_color: "{p.border}",
                    border_radius: "14px",
                    padding: "16px",
                    display: "flex",
                    flex_direction: "row",
                    align_items: "center",
                    justify_content: "center",

                    for i in 0..3 {
                        {
                            let raise = {
                                let mut zs = zs;
                                move |_| {
                                    let max = zs().iter().copied().max().unwrap_or(0);
                                    zs.write()[i] = max + 1;
                                }
                            };
                            rsx! {
                                button {
                                    key: "z{i}",
                                    width: "74px",
                                    height: "74px",
                                    background_color: "{SWATCHES[i]}",
                                    border_width: "2px",
                                    border_style: "solid",
                                    border_color: "{p.canvas}",
                                    border_radius: "12px",
                                    margin_left: if i == 0 { "0px" } else { "-16px" },
                                    position: "relative",
                                    z_index: "{zs()[i]}",
                                    display: "flex",
                                    align_items: "center",
                                    justify_content: "center",
                                    onclick: raise,
                                    span { font_size: "12px", font_weight: "bold", color: "#FFFFFF", "{zs()[i]}" }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
