use lynx_dioxus::prelude::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonVariant {
    Default,
    Primary,
}

#[component]
pub fn DialectButton(
    #[props(default = ButtonVariant::Default)] variant: ButtonVariant,
    #[props(default = false)] disabled: bool,
    #[props(default)] onclick: Option<EventHandler<()>>,
    label: String,
) -> Element {
    let mut pressed = use_signal(|| false);
    let mut class = String::from("btn");
    if variant == ButtonVariant::Primary {
        class.push_str(" btn--primary");
    }
    if disabled {
        class.push_str(" s-disabled");
    } else if pressed() {
        class.push_str(" s-active");
    }

    rsx! {
        div {
            class: "{class}",
            onmousedown: move |_| {
                if !disabled {
                    pressed.set(true);
                }
            },
            onmouseup: move |_| pressed.set(false),
            onmouseleave: move |_| pressed.set(false),
            onclick: move |_| {
                if !disabled {
                    if let Some(cb) = &onclick {
                        cb.call(());
                    }
                }
            },
            p {
                class: "btn__label",
                "{label}"
            }
        }
    }
}

#[component]
pub fn DialectSwitch(
    checked: bool,
    #[props(default = false)] disabled: bool,
    #[props(default)] onchange: Option<EventHandler<bool>>,
    label: String,
) -> Element {
    let mut pressed = use_signal(|| false);
    let mut class = String::from("switch");
    if checked {
        class.push_str(" s-checked");
    }
    if disabled {
        class.push_str(" s-disabled");
    } else if pressed() {
        class.push_str(" s-active");
    }

    rsx! {
        div {
            class: "{class}",
            onmousedown: move |_| {
                if !disabled {
                    pressed.set(true);
                }
            },
            onmouseup: move |_| pressed.set(false),
            onmouseleave: move |_| pressed.set(false),
            onclick: move |_| {
                if !disabled {
                    if let Some(cb) = &onchange {
                        cb.call(!checked);
                    }
                }
            },
            div {
                class: "switch__track",
                div {
                    class: "switch__knob",
                    p {
                        class: "switch__mark",
                        "✓"
                    }
                }
            }
            p {
                class: "switch__label",
                "{label}"
            }
        }
    }
}

#[component]
pub fn DialectCheckbox(
    checked: bool,
    #[props(default = false)] disabled: bool,
    #[props(default)] onchange: Option<EventHandler<bool>>,
    label: String,
) -> Element {
    let mut pressed = use_signal(|| false);
    let mut class = String::from("check");
    if checked {
        class.push_str(" s-checked");
    }
    if disabled {
        class.push_str(" s-disabled");
    } else if pressed() {
        class.push_str(" s-active");
    }

    rsx! {
        div {
            class: "{class}",
            onmousedown: move |_| {
                if !disabled {
                    pressed.set(true);
                }
            },
            onmouseup: move |_| pressed.set(false),
            onmouseleave: move |_| pressed.set(false),
            onclick: move |_| {
                if !disabled {
                    if let Some(cb) = &onchange {
                        cb.call(!checked);
                    }
                }
            },
            div {
                class: "check__box",
                if checked {
                    p {
                        class: "check__mark",
                        "✓"
                    }
                }
            }
            p {
                class: "check__label",
                "{label}"
            }
        }
    }
}

#[component]
pub fn DialectRadio(
    selected: bool,
    #[props(default = false)] disabled: bool,
    #[props(default)] onselect: Option<EventHandler<()>>,
    label: String,
) -> Element {
    let mut pressed = use_signal(|| false);
    let mut class = String::from("radio");
    if selected {
        class.push_str(" s-checked");
    }
    if disabled {
        class.push_str(" s-disabled");
    } else if pressed() {
        class.push_str(" s-active");
    }

    rsx! {
        div {
            class: "{class}",
            onmousedown: move |_| {
                if !disabled {
                    pressed.set(true);
                }
            },
            onmouseup: move |_| pressed.set(false),
            onmouseleave: move |_| pressed.set(false),
            onclick: move |_| {
                if !disabled {
                    if let Some(cb) = &onselect {
                        cb.call(());
                    }
                }
            },
            div {
                class: "radio__dot",
                div {
                    class: "radio__inner",
                }
            }
            p {
                class: "radio__label",
                "{label}"
            }
        }
    }
}

#[component]
pub fn DialectSegmentedControl(
    items: Vec<String>,
    selected: usize,
    #[props(default)] onchange: Option<EventHandler<usize>>,
) -> Element {
    rsx! {
        div {
            class: "segmented",
            for (idx, item) in items.into_iter().enumerate() {
                {
                    let is_selected = idx == selected;
                    let item_class = if is_selected {
                        "segmented__item s-selected"
                    } else {
                        "segmented__item"
                    };
                    rsx! {
                        div {
                            key: "{idx}",
                            class: "{item_class}",
                            onclick: move |_| {
                                if let Some(cb) = &onchange {
                                    cb.call(idx);
                                }
                            },
                            p {
                                class: "segmented__label",
                                "{item}"
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn DialectProgress(value: f64) -> Element {
    let pct = value.clamp(0.0, 100.0);
    let fill_width = format!("{pct:.0}%");

    rsx! {
        div {
            class: "progress",
            div {
                class: "progress__fill",
                width: "{fill_width}",
            }
        }
    }
}

#[component]
pub fn DialectTabs(
    tabs: Vec<(String, String)>,
    selected: usize,
    #[props(default)] onchange: Option<EventHandler<usize>>,
) -> Element {
    let active_content = tabs
        .get(selected)
        .map(|(_, body)| body.clone())
        .unwrap_or_default();

    rsx! {
        div {
            class: "tabs",
            div {
                class: "tabs__panel",
                p {
                    class: "tabs__panel-text",
                    "{active_content}"
                }
            }
            div {
                class: "tabs__list",
                for (idx, (title, _)) in tabs.into_iter().enumerate() {
                    {
                        let is_selected = idx == selected;
                        let tab_class = if is_selected {
                            "tabs__tab s-selected"
                        } else {
                            "tabs__tab"
                        };
                        rsx! {
                            div {
                                key: "{idx}",
                                class: "{tab_class}",
                                onclick: move |_| {
                                    if let Some(cb) = &onchange {
                                        cb.call(idx);
                                    }
                                },
                                p {
                                    class: "tabs__label",
                                    "{title}"
                                }
                                if is_selected {
                                    div {
                                        class: "tabs__indicator",
                                    }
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
pub fn DialectTextField(
    label: String,
    value: String,
    placeholder: String,
    #[props(default = false)] focused: bool,
    #[props(default)] onclick: Option<EventHandler<()>>,
) -> Element {
    let field_class = if focused { "field s-focus" } else { "field" };
    let show_placeholder = value.is_empty();
    let display_text = if show_placeholder { placeholder } else { value };
    let text_class = if show_placeholder {
        "field__placeholder"
    } else {
        "field__text"
    };

    rsx! {
        div {
            class: "{field_class}",
            p {
                class: "field__label",
                "{label}"
            }
            div {
                class: "field__wrap",
                onclick: move |_| {
                    if let Some(cb) = &onclick {
                        cb.call(());
                    }
                },
                div {
                    class: "field__input",
                    p {
                        class: "{text_class}",
                        "{display_text}"
                    }
                }
                div {
                    class: "field__underline",
                }
            }
        }
    }
}
