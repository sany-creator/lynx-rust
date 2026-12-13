//! ScrollView & Events showcase: live scrollTop readout, smooth jump, dynamic list items.

use std::rc::Rc;

use lynx_dioxus::prelude::*;

use crate::theme::ThemeMode;
use crate::ui::{Button, ButtonKind, SectionLabel};

#[component]
pub fn ScrollShowcase() -> Element {
    let theme = use_context::<Signal<ThemeMode>>();
    let p = theme().palette();

    let mut scroller = use_signal(|| None::<Rc<MountedData>>);
    let mut scroll_top = use_signal(|| 0.0f64);
    let mut items = use_signal(|| {
        (1..=12)
            .map(|i| format!("List item #{i} — scroll me"))
            .collect::<Vec<_>>()
    });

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

                // Live scrollTop readout
                div {
                    background_color: "{p.surface}",
                    border_width: "1px",
                    border_style: "solid",
                    border_color: "{p.border}",
                    border_radius: "12px",
                    padding_left: "14px",
                    padding_right: "14px",
                    padding_top: "10px",
                    padding_bottom: "10px",
                    margin_bottom: "12px",
                    display: "flex",
                    flex_direction: "row",
                    align_items: "center",
                    justify_content: "space-between",
                    span { font_size: "12px", color: "{p.muted}", "scrollTop" }
                    span {
                        font_size: "15px",
                        font_weight: "bold",
                        color: "{p.accent}",
                        "{scroll_top().round()}"
                    }
                }

                SectionLabel { label: "SCROLL VIEW".to_owned() }

                div {
                    height: "230px",
                    background_color: "{p.canvas}",
                    border_width: "1px",
                    border_style: "solid",
                    border_color: "{p.border}",
                    border_radius: "12px",
                    margin_bottom: "12px",
                    overflow_y: "scroll",
                    onmounted: move |e| scroller.set(Some(e.data())),
                    onscroll: move |e| scroll_top.set(e.data().scroll_top()),

                    for item in items.read().iter() {
                        div {
                            key: "{item}",
                            background_color: "{p.surface}",
                            border_width: "1px",
                            border_style: "solid",
                            border_color: "{p.border}",
                            border_radius: "8px",
                            padding_left: "12px",
                            padding_right: "12px",
                            padding_top: "10px",
                            padding_bottom: "10px",
                            margin: "6px",
                            span { font_size: "13px", color: "{p.text}", "{item}" }
                        }
                    }
                }

                SectionLabel { label: "ACTIONS".to_owned() }

                div {
                    display: "flex",
                    flex_direction: "row",
                    flex_wrap: "wrap",
                    align_items: "center",
                    margin_bottom: "12px",

                    Button {
                        label: "Jump to top".to_owned(),
                        kind: ButtonKind::Neutral,
                        onclick: move |_| async move {
                            if let Some(el) = scroller.cloned() {
                                let _ = el
                                    .scroll(PixelsVector2D::new(0.0, 0.0), ScrollBehavior::Smooth)
                                    .await;
                            }
                        },
                    }
                    div { width: "8px" }
                    Button {
                        label: "Jump to bottom".to_owned(),
                        kind: ButtonKind::Neutral,
                        onclick: move |_| async move {
                            if let Some(el) = scroller.cloned() {
                                if let Ok(size) = el.get_scroll_size().await {
                                    let _ = el
                                        .scroll(
                                            PixelsVector2D::new(0.0, size.height),
                                            ScrollBehavior::Smooth,
                                        )
                                        .await;
                                }
                            }
                        },
                    }
                    div { width: "8px" }
                    Button {
                        label: "+ Add item".to_owned(),
                        kind: ButtonKind::Ghost,
                        onclick: move |_| {
                            let next = items.read().len() + 1;
                            items.write().push(format!("List item #{next} — added live"));
                        },
                    }
                    div { width: "8px" }
                    Button {
                        label: "− Remove".to_owned(),
                        kind: ButtonKind::Ghost,
                        onclick: move |_| {
                            items.write().pop();
                        },
                    }
                }

                span {
                    font_size: "12px",
                    color: "{p.muted}",
                    "The scroll view auto-upgrades to a native <scroll-view> element."
                }
            }
        }
    }
}
