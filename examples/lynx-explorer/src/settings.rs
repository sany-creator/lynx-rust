//! Explorer Settings page: appearance, runtime info, and showcase stats.

use lynx_dioxus::prelude::*;

use crate::theme::ThemeMode;
use crate::ui::SectionLabel;

#[component]
pub fn Settings() -> Element {
    let mut theme = use_context::<Signal<ThemeMode>>();
    let mut history = use_context::<SyncSignal<Vec<String>>>();
    let showcase_opens = use_context::<Signal<u32>>();

    let p = theme().palette();
    let target = if cfg!(target_arch = "wasm32") {
        "WebAssembly"
    } else {
        "Native Desktop"
    };

    let history_count = history.read().len();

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

                SectionLabel { label: "APPEARANCE".to_owned() }

                for mode in [ThemeMode::Dark, ThemeMode::Light] {
                    {
                        let active = theme() == mode;
                        let ring = if active { p.accent } else { p.border };
                        let check = if active { p.accent } else { "rgba(0, 0, 0, 0)" };
                        let fg = if active { p.text } else { p.muted };
                        let mp = mode.palette();
                        rsx! {
                            button {
                                key: "{mode.label()}",
                                background_color: "{p.surface}",
                                border_width: "1px",
                                border_style: "solid",
                                border_color: "{ring}",
                                border_radius: "12px",
                                padding_left: "14px",
                                padding_right: "14px",
                                padding_top: "12px",
                                padding_bottom: "12px",
                                margin_bottom: "10px",
                                display: "flex",
                                flex_direction: "row",
                                align_items: "center",
                                onclick: move |_| theme.set(mode),

                                div {
                                    width: "34px",
                                    height: "34px",
                                    border_radius: "9px",
                                    background_color: "{mp.canvas}",
                                    border_width: "1px",
                                    border_style: "solid",
                                    border_color: "{mp.border}",
                                    margin_right: "12px",
                                    display: "flex",
                                    align_items: "center",
                                    justify_content: "center",
                                    span {
                                        font_size: "13px",
                                        font_weight: "bold",
                                        color: "{mp.text}",
                                        "Aa"
                                    }
                                }

                                div {
                                    flex: "1",
                                    display: "flex",
                                    flex_direction: "column",
                                    span {
                                        font_size: "14px",
                                        font_weight: "bold",
                                        color: "{fg}",
                                        margin_bottom: "2px",
                                        "{mode.label()} theme"
                                    }
                                    span {
                                        font_size: "12px",
                                        color: "{p.muted}",
                                        "Canvas {mp.canvas} · Text {mp.text}"
                                    }
                                }

                                div {
                                    width: "18px",
                                    height: "18px",
                                    border_radius: "9px",
                                    background_color: "{p.surface}",
                                    border_width: "2px",
                                    border_style: "solid",
                                    border_color: "{ring}",
                                    display: "flex",
                                    align_items: "center",
                                    justify_content: "center",
                                    span { font_size: "10px", font_weight: "bold", color: "{check}", "✓" }
                                }
                            }
                        }
                    }
                }

                SectionLabel { label: "RUNTIME & ENGINE".to_owned() }

                div {
                    background_color: "{p.surface}",
                    border_width: "1px",
                    border_style: "solid",
                    border_color: "{p.border}",
                    border_radius: "12px",
                    padding_top: "6px",
                    padding_bottom: "6px",
                    margin_bottom: "16px",
                    display: "flex",
                    flex_direction: "column",

                    InfoRow { label: "Target".to_owned(), value: target.to_owned() }
                    InfoRow { label: "Renderer".to_owned(), value: "LynxEngine Clay".to_owned() }
                    InfoRow { label: "UI DSL".to_owned(), value: "Dioxus 0.7".to_owned() }
                    InfoRow { label: "Wasm Engine".to_owned(), value: "WAMR Fast-Interp".to_owned() }
                    InfoRow { label: "JS Runtime".to_owned(), value: "Disabled (Zero JS)".to_owned() }
                }

                SectionLabel { label: "SHOWCASE STATS".to_owned() }

                div {
                    background_color: "{p.surface}",
                    border_width: "1px",
                    border_style: "solid",
                    border_color: "{p.border}",
                    border_radius: "12px",
                    padding_left: "14px",
                    padding_right: "14px",
                    padding_top: "14px",
                    padding_bottom: "14px",
                    margin_bottom: "16px",
                    display: "flex",
                    flex_direction: "column",

                    StatRow { label: "Showcases explored".to_owned(), value: "{showcase_opens()}" }
                    StatRow { label: "Available showcases".to_owned(), value: "7".to_owned() }
                    StatRow { label: "Opened pages this session".to_owned(), value: "{history_count}" }
                }

                button {
                    height: "40px",
                    background_color: "{p.surface}",
                    border_width: "1px",
                    border_style: "solid",
                    border_color: "{p.border}",
                    border_radius: "10px",
                    display: "flex",
                    align_items: "center",
                    justify_content: "center",
                    onclick: move |_| history.clear(),
                    span {
                        font_size: "13px",
                        font_weight: "bold",
                        color: "#EF4444",
                        "Reset session history"
                    }
                }
            }
        }
    }
}

#[component]
fn InfoRow(label: String, value: String) -> Element {
    let theme = use_context::<Signal<ThemeMode>>();
    let p = theme().palette();

    rsx! {
        div {
            padding_left: "14px",
            padding_right: "14px",
            padding_top: "8px",
            padding_bottom: "8px",
            display: "flex",
            flex_direction: "row",
            align_items: "center",
            justify_content: "space-between",
            span { font_size: "13px", color: "{p.muted}", "{label}" }
            span { font_size: "13px", font_weight: "bold", color: "{p.text}", "{value}" }
        }
    }
}

#[component]
fn StatRow(label: String, value: String) -> Element {
    let theme = use_context::<Signal<ThemeMode>>();
    let p = theme().palette();

    rsx! {
        div {
            display: "flex",
            flex_direction: "row",
            align_items: "center",
            justify_content: "space-between",
            margin_bottom: "12px",
            span { font_size: "13px", color: "{p.muted}", "{label}" }
            span { font_size: "15px", font_weight: "bold", color: "{p.accent}", "{value}" }
        }
    }
}
