//! Showcase gallery menu and detail router.

pub mod animation;
pub mod css;
pub mod image;
pub mod layout;
pub mod scroll;
pub mod text;
pub mod view;

use lynx_dioxus::prelude::*;

use crate::theme::ThemeMode;

/// The seven interactive showcase pages.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShowcaseId {
    View,
    Layout,
    Text,
    Scroll,
    Css,
    Animation,
    Image,
}

impl ShowcaseId {
    pub const ALL: [ShowcaseId; 7] = [
        ShowcaseId::View,
        ShowcaseId::Layout,
        ShowcaseId::Text,
        ShowcaseId::Scroll,
        ShowcaseId::Css,
        ShowcaseId::Animation,
        ShowcaseId::Image,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            ShowcaseId::View => "View & Box Model",
            ShowcaseId::Layout => "Flex & Box Layout",
            ShowcaseId::Text => "Typography & Inline Text",
            ShowcaseId::Scroll => "ScrollView & Events",
            ShowcaseId::Css => "Gradients, Shadows & Variables",
            ShowcaseId::Animation => "Transitions & Transforms",
            ShowcaseId::Image => "Image Rendering",
        }
    }

    pub const fn subtitle(self) -> &'static str {
        match self {
            ShowcaseId::View => "Radii, borders, opacity, z-order",
            ShowcaseId::Layout => "Direction, alignment, flex-grow",
            ShowcaseId::Text => "Scale, weight, line-height, spans",
            ShowcaseId::Scroll => "Live scrollTop, jump, dynamic items",
            ShowcaseId::Css => "Gradients, shadows, pill radii",
            ShowcaseId::Animation => "Transition + transform morphs",
            ShowcaseId::Image => "data:, remote & local <image>",
        }
    }

    pub const fn icon(self) -> &'static str {
        match self {
            ShowcaseId::View => "V",
            ShowcaseId::Layout => "L",
            ShowcaseId::Text => "T",
            ShowcaseId::Scroll => "S",
            ShowcaseId::Css => "C",
            ShowcaseId::Animation => "A",
            ShowcaseId::Image => "I",
        }
    }

    pub const fn badge(self) -> &'static str {
        match self {
            ShowcaseId::View => "#2563EB",
            ShowcaseId::Layout => "#0D9488",
            ShowcaseId::Text => "#7C3AED",
            ShowcaseId::Scroll => "#D97706",
            ShowcaseId::Css => "#E11D48",
            ShowcaseId::Animation => "#059669",
            ShowcaseId::Image => "#4F46E5",
        }
    }

    pub const fn count(self) -> &'static str {
        match self {
            ShowcaseId::View => "5 demos",
            ShowcaseId::Layout => "4 demos",
            ShowcaseId::Text => "5 demos",
            ShowcaseId::Scroll => "3 demos",
            ShowcaseId::Css => "4 demos",
            ShowcaseId::Animation => "4 demos",
            ShowcaseId::Image => "4 demos",
        }
    }
}

/// Showcase gallery menu: category cards navigating to each interactive page.
#[component]
pub fn ShowcasesMenu(on_open: EventHandler<ShowcaseId>) -> Element {
    let theme = use_context::<Signal<ThemeMode>>();
    let p = theme().palette();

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

                div {
                    margin_bottom: "16px",
                    display: "flex",
                    flex_direction: "column",
                    span {
                        font_size: "13px",
                        color: "{p.muted}",
                        margin_bottom: "4px",
                        "Interactive rendering gallery"
                    }
                    span {
                        font_size: "20px",
                        font_weight: "bold",
                        color: "{p.text}",
                        "Pick a showcase"
                    }
                }

                for id in ShowcaseId::ALL {
                    {
                        rsx! {
                            button {
                                key: "{id.title()}",
                                background_color: "{p.surface}",
                                border_width: "1px",
                                border_style: "solid",
                                border_color: "{p.border}",
                                border_radius: "14px",
                                padding_left: "14px",
                                padding_right: "14px",
                                padding_top: "12px",
                                padding_bottom: "12px",
                                margin_bottom: "10px",
                                display: "flex",
                                flex_direction: "row",
                                align_items: "center",
                                onclick: move |_| on_open.call(id),

                                div {
                                    width: "40px",
                                    height: "40px",
                                    border_radius: "10px",
                                    background_color: "{id.badge()}",
                                    margin_right: "12px",
                                    display: "flex",
                                    align_items: "center",
                                    justify_content: "center",
                                    span {
                                        font_size: "16px",
                                        font_weight: "bold",
                                        color: "#FFFFFF",
                                        "{id.icon()}"
                                    }
                                }

                                div {
                                    flex: "1",
                                    display: "flex",
                                    flex_direction: "column",
                                    span {
                                        font_size: "14px",
                                        font_weight: "bold",
                                        color: "{p.text}",
                                        margin_bottom: "2px",
                                        "{id.title()}"
                                    }
                                    span {
                                        font_size: "12px",
                                        color: "{p.muted}",
                                        "{id.subtitle()}"
                                    }
                                }

                                div {
                                    display: "flex",
                                    flex_direction: "column",
                                    align_items: "flex-end",
                                    span {
                                        font_size: "10px",
                                        color: "{p.muted}",
                                        margin_bottom: "4px",
                                        "{id.count()}"
                                    }
                                    span { font_size: "18px", color: "{p.accent}", "→" }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Routes a [`ShowcaseId`] to its detail page.
#[component]
pub fn ShowcaseDetail(id: ShowcaseId) -> Element {
    match id {
        ShowcaseId::View => rsx! { view::ViewShowcase {} },
        ShowcaseId::Layout => rsx! { layout::LayoutShowcase {} },
        ShowcaseId::Text => rsx! { text::TextShowcase {} },
        ShowcaseId::Scroll => rsx! { scroll::ScrollShowcase {} },
        ShowcaseId::Css => rsx! { css::CssShowcase {} },
        ShowcaseId::Animation => rsx! { animation::AnimationShowcase {} },
        ShowcaseId::Image => rsx! { image::ImageShowcase {} },
    }
}
