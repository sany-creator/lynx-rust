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
    #[props(default = false)] multiline: bool,
    #[props(default)] onclick: Option<EventHandler<()>>,
    #[props(default)] oninput: Option<EventHandler<String>>,
) -> Element {
    let field_class = if focused { "field s-focus" } else { "field" };
    let input_class = if multiline {
        "field__input field__input--multiline"
    } else {
        "field__input"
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
                input {
                    class: "{input_class}",
                    r#type: "text",
                    value: "{value}",
                    placeholder: "{placeholder}",
                    oninput: move |evt| {
                        if let Some(cb) = &oninput {
                            cb.call(evt.value());
                        }
                    },
                }
                div {
                    class: "field__underline",
                }
            }
        }
    }
}

/* ============================================================
dialect-ui 0.1.3 additions (Select / Slider / Tooltip / Window)
============================================================ */

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WindowFrame {
    Win11,
    Win10,
    WinXP,
    MacOS15,
    MacOS26,
    Gnome,
}

impl WindowFrame {
    pub fn class(self) -> &'static str {
        match self {
            Self::Win11 => "window--win11",
            Self::Win10 => "window--win10",
            Self::WinXP => "window--winxp",
            Self::MacOS15 => "window--macos15",
            Self::MacOS26 => "window--macos",
            Self::Gnome => "window--gnome",
        }
    }
}

#[component]
pub fn DialectWindow(
    frame: WindowFrame,
    title: String,
    #[props(default)] onclose: Option<EventHandler<()>>,
    children: Element,
) -> Element {
    let frame_class = format!("window {}", frame.class());
    let mac = matches!(frame, WindowFrame::MacOS26 | WindowFrame::MacOS15);
    let gnome = matches!(frame, WindowFrame::Gnome);

    rsx! {
        div {
            class: "{frame_class}",
            div {
                class: "window__bar",
                if mac {
                    div {
                        class: "window__traffic",
                        div {
                            class: "window__traffic-dot window__traffic-dot--close",
                            p { class: "window__traffic-glyph", "×" }
                        }
                        div {
                            class: "window__traffic-dot window__traffic-dot--min",
                            p { class: "window__traffic-glyph", "−" }
                        }
                        div {
                            class: "window__traffic-dot window__traffic-dot--zoom",
                            p { class: "window__traffic-glyph", "+" }
                        }
                    }
                }
                p {
                    class: "window__title",
                    "{title}"
                }
                if !mac {
                    div {
                        class: "window__controls",
                        if !gnome {
                            div { class: "window__caption", "–" }
                            div { class: "window__caption", "□" }
                        }
                        div {
                            class: "window__caption window__caption--close",
                            onclick: move |_| {
                                if let Some(cb) = &onclose {
                                    cb.call(());
                                }
                            },
                            "✕"
                        }
                    }
                }
            }
            div {
                class: "window__body",
                {children}
            }
        }
    }
}

#[component]
pub fn DialectSelect(
    options: Vec<String>,
    selected: usize,
    #[props(default = false)] disabled: bool,
    #[props(default)] onchange: Option<EventHandler<usize>>,
) -> Element {
    let mut open = use_signal(|| false);
    let label = options.get(selected).cloned().unwrap_or_default();
    let button_class = if open() {
        "select__button s-open"
    } else {
        "select__button"
    };

    rsx! {
        div {
            class: "select",
            div {
                class: "{button_class}",
                onclick: move |_| {
                    if !disabled {
                        open.toggle();
                    }
                },
                p {
                    class: "select__value",
                    "{label}"
                }
                div {
                    class: "select__chevron",
                    if open() {
                        p { class: "select__chevron-glyph", "▴" }
                    } else {
                        p { class: "select__chevron-glyph", "▾" }
                    }
                }
            }
            if open() {
                div {
                    class: "menu",
                    for (idx, option) in options.iter().enumerate() {
                        {
                            let item_class = if idx == selected {
                                "menu__item s-selected"
                            } else {
                                "menu__item"
                            };
                            let option = option.clone();
                            rsx! {
                                div {
                                    key: "{idx}",
                                    class: "{item_class}",
                                    onclick: move |_| {
                                        open.set(false);
                                        if let Some(cb) = &onchange {
                                            cb.call(idx);
                                        }
                                    },
                                    "{option}"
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
pub fn DialectSlider(
    value: f64,
    #[props(default = 0.0)] min: f64,
    #[props(default = 100.0)] max: f64,
    #[props(default = true)] show_value: bool,
    #[props(default)] onchange: Option<EventHandler<f64>>,
) -> Element {
    let span = (max - min).max(1.0);
    let pct = ((value - min) / span).clamp(0.0, 1.0) * 100.0;
    let fill_style = format!("width: {pct:.1}%");
    let thumb_style = format!("left: {pct:.1}%");
    let display = format!("{value:.0}");

    rsx! {
        div {
            class: "slider-row",
            div {
                class: "slider",
                div {
                    class: "slider__track",
                    div {
                        class: "slider__fill",
                        style: "{fill_style}",
                    }
                    div {
                        class: "slider__thumb",
                        style: "{thumb_style}",
                    }
                }
                for i in 0..10 {
                    {
                        let left = i * 10;
                        let target = min + span * ((i as f64 + 0.5) / 10.0);
                        rsx! {
                            div {
                                key: "{i}",
                                class: "slider__zone",
                                style: "left: {left}%; width: 10%;",
                                onclick: move |_| {
                                    if let Some(cb) = &onchange {
                                        cb.call(target);
                                    }
                                },
                            }
                        }
                    }
                }
            }
            if show_value {
                p {
                    class: "slider__value",
                    "{display}"
                }
            }
        }
    }
}

#[component]
pub fn DialectTooltipButton(
    label: String,
    tip: String,
    #[props(default = ButtonVariant::Default)] variant: ButtonVariant,
) -> Element {
    let mut visible = use_signal(|| false);
    let mut class = String::from("btn");
    if variant == ButtonVariant::Primary {
        class.push_str(" btn--primary");
    }

    rsx! {
        div {
            class: "tooltip-anchor",
            div {
                class: "{class}",
                onclick: move |_| visible.toggle(),
                p {
                    class: "btn__label",
                    "{label}"
                }
            }
            if visible() {
                div {
                    class: "tooltip",
                    p {
                        class: "tooltip__text",
                        "{tip}"
                    }
                }
            }
        }
    }
}
