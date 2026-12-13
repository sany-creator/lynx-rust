//! Flex & Box Layout showcase: direction, justification, alignment, and flex-grow playground.

use lynx_dioxus::prelude::*;

use crate::theme::ThemeMode;
use crate::ui::SectionLabel;

const DIRECTIONS: [&str; 2] = ["row", "column"];
const JUSTIFY: [&str; 4] = ["flex-start", "center", "space-between", "space-around"];
const ALIGN: [&str; 4] = ["flex-start", "center", "flex-end", "stretch"];
const ITEM_COLORS: [&str; 3] = ["#2563EB", "#10B981", "#F59E0B"];

#[component]
pub fn LayoutShowcase() -> Element {
    let theme = use_context::<Signal<ThemeMode>>();
    let p = theme().palette();

    let mut direction = use_signal(|| 0usize);
    let mut justify = use_signal(|| 0usize);
    let mut align = use_signal(|| 1usize);
    let grow = use_signal(|| [1i32, 1, 1]);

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

                // Playground
                div {
                    height: "190px",
                    background_color: "{p.surface}",
                    border_width: "1px",
                    border_style: "solid",
                    border_color: "{p.border}",
                    border_radius: "14px",
                    padding: "12px",
                    margin_bottom: "16px",
                    display: "flex",
                    flex_direction: "{DIRECTIONS[direction()]}",
                    justify_content: "{JUSTIFY[justify()]}",
                    align_items: "{ALIGN[align()]}",

                    for i in 0..3 {
                        {
                            let bg = ITEM_COLORS[i];
                            rsx! {
                                div {
                                    key: "item{i}",
                                    width: "44px",
                                    height: "44px",
                                    flex_grow: "{grow()[i]}",
                                    background_color: "{bg}",
                                    border_radius: "9px",
                                    margin: "4px",
                                    display: "flex",
                                    align_items: "center",
                                    justify_content: "center",
                                    span { font_size: "12px", font_weight: "bold", color: "#FFFFFF", "{grow()[i]}" }
                                }
                            }
                        }
                    }
                }

                SectionLabel { label: "FLEX DIRECTION".to_owned() }
                Chips { options: &DIRECTIONS, selected: direction(), on_select: move |i| direction.set(i) }

                SectionLabel { label: "JUSTIFY CONTENT".to_owned() }
                Chips { options: &JUSTIFY, selected: justify(), on_select: move |i| justify.set(i) }

                SectionLabel { label: "ALIGN ITEMS".to_owned() }
                Chips { options: &ALIGN, selected: align(), on_select: move |i| align.set(i) }

                SectionLabel { label: "FLEX GROW RATIO".to_owned() }

                for i in 0..3 {
                    {
                        let dec = {
                            let mut grow = grow;
                            move |_| grow.write()[i] = (grow()[i] - 1).max(1)
                        };
                        let inc = {
                            let mut grow = grow;
                            move |_| grow.write()[i] = (grow()[i] + 1).min(4)
                        };
                        rsx! {
                            div {
                                key: "grow{i}",
                                display: "flex",
                                flex_direction: "row",
                                align_items: "center",
                                margin_bottom: "10px",
                                div {
                                    width: "22px",
                                    height: "22px",
                                    border_radius: "6px",
                                    background_color: "{ITEM_COLORS[i]}",
                                    margin_right: "10px",
                                }
                                span {
                                    flex: "1",
                                    font_size: "13px",
                                    color: "{p.text}",
                                    "Item {i + 1}"
                                }
                                button {
                                    width: "32px",
                                    height: "32px",
                                    background_color: "{p.elevated}",
                                    border_width: "1px",
                                    border_style: "solid",
                                    border_color: "{p.border}",
                                    border_radius: "8px",
                                    display: "flex",
                                    align_items: "center",
                                    justify_content: "center",
                                    onclick: dec,
                                    span { font_size: "15px", font_weight: "bold", color: "{p.text}", "−" }
                                }
                                span {
                                    min_width: "40px",
                                    text_align: "center",
                                    font_size: "14px",
                                    font_weight: "bold",
                                    color: "{p.text}",
                                    "{grow()[i]}"
                                }
                                button {
                                    width: "32px",
                                    height: "32px",
                                    background_color: "{p.elevated}",
                                    border_width: "1px",
                                    border_style: "solid",
                                    border_color: "{p.border}",
                                    border_radius: "8px",
                                    display: "flex",
                                    align_items: "center",
                                    justify_content: "center",
                                    onclick: inc,
                                    span { font_size: "15px", font_weight: "bold", color: "{p.text}", "+" }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Chips(
    options: &'static [&'static str],
    selected: usize,
    on_select: EventHandler<usize>,
) -> Element {
    let theme = use_context::<Signal<ThemeMode>>();
    let p = theme().palette();

    rsx! {
        div {
            display: "flex",
            flex_direction: "row",
            flex_wrap: "wrap",
            margin_bottom: "16px",

            for (i, opt) in options.iter().enumerate() {
                {
                    let active = selected == i;
                    let bg = if active { p.elevated } else { p.surface };
                    let fg = if active { p.accent } else { p.muted };
                    let border = if active { p.accent } else { p.border };
                    rsx! {
                        button {
                            key: "{opt}",
                            height: "32px",
                            padding_left: "12px",
                            padding_right: "12px",
                            background_color: "{bg}",
                            border_width: "1px",
                            border_style: "solid",
                            border_color: "{border}",
                            border_radius: "8px",
                            margin_right: "8px",
                            margin_bottom: "6px",
                            display: "flex",
                            align_items: "center",
                            justify_content: "center",
                            onclick: move |_| on_select.call(i),
                            span { font_size: "12px", font_weight: "bold", color: "{fg}", "{opt}" }
                        }
                    }
                }
            }
        }
    }
}
