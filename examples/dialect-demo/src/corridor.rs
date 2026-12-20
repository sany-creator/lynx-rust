//! 回忆走廊 — adapted from dialect-ui `v0.1.3` `index.html` + `css/corridor.css`.
//!
//! One full-screen room per desktop era, with a HUD for stepping between eras and
//! toggling light/dark mode. The specimen inside each window exercises the synced
//! Dialect components (Button, TextField, Checkbox, Radio, Switch, Select, Slider,
//! Segmented, Tabs, Progress, Tooltip, Window).

use std::rc::Rc;

use lynx_dioxus::prelude::*;

use crate::components::{
    ButtonVariant, DialectButton, DialectCheckbox, DialectProgress, DialectRadio,
    DialectSegmentedControl, DialectSelect, DialectSlider, DialectSwitch, DialectTabs,
    DialectTextField, DialectTooltipButton, DialectWindow, WindowFrame,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Platform {
    WinXP,
    Win10,
    Win11,
    MacOS15,
    MacOS26,
    Gnome,
}

impl Platform {
    pub const ALL: [Platform; 6] = [
        Platform::WinXP,
        Platform::Win10,
        Platform::Win11,
        Platform::MacOS15,
        Platform::MacOS26,
        Platform::Gnome,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::WinXP => "Windows XP",
            Self::Win10 => "Windows 10",
            Self::Win11 => "Windows 11",
            Self::MacOS15 => "macOS 15",
            Self::MacOS26 => "macOS 26",
            Self::Gnome => "GNOME 48",
        }
    }

    pub fn sub(self) -> &'static str {
        match self {
            Self::WinXP => "Classic · 2001",
            Self::Win10 => "Aero · 2015",
            Self::Win11 => "Fluent · 2021",
            Self::MacOS15 => "Sequoia · 2024",
            Self::MacOS26 => "Tahoe · 2025",
            Self::Gnome => "Adwaita · 2025",
        }
    }

    pub fn theme_class(self) -> &'static str {
        match self {
            Self::WinXP => "theme-winxp",
            Self::Win10 => "theme-win10",
            Self::Win11 => "theme-win11",
            Self::MacOS15 => "theme-macos15",
            Self::MacOS26 => "theme-macos",
            Self::Gnome => "theme-gnome",
        }
    }

    pub fn room_class(self) -> &'static str {
        match self {
            Self::WinXP => "room--winxp",
            Self::Win10 => "room--win10",
            Self::Win11 => "room--win11",
            Self::MacOS15 => "room--macos15",
            Self::MacOS26 => "room--macos",
            Self::Gnome => "room--gnome",
        }
    }

    pub fn window_frame(self) -> WindowFrame {
        match self {
            Self::WinXP => WindowFrame::WinXP,
            Self::Win10 => WindowFrame::Win10,
            Self::Win11 => WindowFrame::Win11,
            Self::MacOS15 => WindowFrame::MacOS15,
            Self::MacOS26 => WindowFrame::MacOS26,
            Self::Gnome => WindowFrame::Gnome,
        }
    }

    pub fn supports_dark(self) -> bool {
        !matches!(self, Self::WinXP)
    }

    pub fn accent(self) -> &'static str {
        match self {
            Self::WinXP => "#3a93ff",
            Self::Win10 => "#0078d7",
            Self::Win11 => "#60cdff",
            Self::MacOS15 => "#8b7bff",
            Self::MacOS26 => "#ff7ab6",
            Self::Gnome => "#3584e4",
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|p| *p == self).unwrap_or(0)
    }
}

/// Snapshot / initial-state context for [`Corridor`].
#[derive(Clone, Copy)]
pub struct InitialCorridor {
    pub platform: Platform,
    pub dark: bool,
}

/// Fixed room height; the window is 760px = HUD 52px + rooms 708px.
pub const ROOM_HEIGHT: f64 = 708.0;

#[component]
pub fn Corridor() -> Element {
    let initial = try_use_context::<InitialCorridor>();
    let mut dark = use_signal(|| initial.map(|init| init.dark).unwrap_or(false));
    let mut current = use_signal(|| initial.map(|init| init.platform.index()).unwrap_or(0));
    let mut rooms_handle = use_signal(|| None::<Rc<MountedData>>);
    let snapshot_platform = initial.map(|init| init.platform);

    let active_index = current().min(Platform::ALL.len() - 1);
    let active = snapshot_platform.unwrap_or_else(|| Platform::ALL[active_index]);
    let dark_mode = dark();

    rsx! {
        div { class: "corridor-root",
            Hud {
                platform: active,
                index: active.index(),
                dark: dark_mode,
                onpick: move |idx: usize| {
                    if let Some(el) = rooms_handle() {
                        let offset = idx as f64 * ROOM_HEIGHT;
                        spawn(async move {
                            // Scroll position stays the single source of truth: `onscroll`
                            // updates the HUD for both gestures and programmatic `scrollTo`
                            // (the renderer queues the re-entrant `scroll` event emitted
                            // inside the invoke task).
                            let _ = el
                                .scroll(
                                    PixelsVector2D::new(0.0, offset),
                                    ScrollBehavior::Instant,
                                )
                                .await;
                        });
                    }
                },
                ondark: move |next: bool| dark.set(next),
            }

            if let Some(platform) = snapshot_platform {
                div { class: "corridor-single",
                    RoomView {
                        key: "{active_index}",
                        platform,
                        dark: dark_mode && platform.supports_dark(),
                        index: active_index,
                    }
                }
            } else {
                div {
                    class: "rooms",
                    height: "708px",
                    overflow_y: "auto",
                    onmounted: move |event| rooms_handle.set(Some(event.data())),
                    onscroll: move |event| {
                        let top = event.data().scroll_top();
                        let idx = ((top / ROOM_HEIGHT).round() as usize)
                            .min(Platform::ALL.len() - 1);
                        current.set(idx);
                    },
                    for (idx, platform) in Platform::ALL.iter().enumerate() {
                        RoomView {
                            key: "{idx}",
                            platform: *platform,
                            dark: dark_mode && platform.supports_dark(),
                            index: idx,
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Hud(
    platform: Platform,
    index: usize,
    dark: bool,
    onpick: EventHandler<usize>,
    ondark: EventHandler<bool>,
) -> Element {
    let accent = platform.accent();
    let dot_style = format!("background-color: {accent}");
    let total = Platform::ALL.len();
    let index_text = format!("{:02} / {:02}", index + 1, total);
    let sub = if platform == Platform::WinXP && dark {
        format!("{} · 经典无暗色", platform.sub())
    } else {
        platform.sub().to_string()
    };

    rsx! {
        div { class: "corridor-hud",
            div { class: "hud__era",
                div { class: "hud__dot", style: "{dot_style}" }
                p { class: "hud__name", "{platform.label()}" }
                p { class: "hud__sub", "{sub}" }
            }
            div { class: "hud__steps",
                for (idx, _) in Platform::ALL.iter().enumerate() {
                    {
                        let step_class = if idx == index {
                            "hud__step s-current"
                        } else {
                            "hud__step"
                        };
                        rsx! {
                            div {
                                key: "{idx}",
                                class: "{step_class}",
                                onclick: move |_| onpick.call(idx),
                            }
                        }
                    }
                }
            }
            div { class: "hud__right",
                p { class: "hud__index", "{index_text}" }
                div { class: "hud__nav",
                    {
                        rsx! {
                            div {
                                class: "hud__navbtn",
                                onclick: move |_| {
                                    if index > 0 {
                                        onpick.call(index - 1);
                                    }
                                },
                                "‹"
                            }
                            div {
                                class: "hud__navbtn",
                                onclick: move |_| {
                                    if index + 1 < total {
                                        onpick.call(index + 1);
                                    }
                                },
                                "›"
                            }
                        }
                    }
                }
                div { class: "hud__modes",
                    {
                        let light_class = if dark { "hud__mode" } else { "hud__mode s-active" };
                        let dark_class = if dark { "hud__mode s-active" } else { "hud__mode" };
                        rsx! {
                            div {
                                class: "{light_class}",
                                onclick: move |_| ondark.call(false),
                                "明"
                            }
                            div {
                                class: "{dark_class}",
                                onclick: move |_| ondark.call(true),
                                "暗"
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn RoomView(platform: Platform, dark: bool, index: usize) -> Element {
    let mut closed = use_signal(|| false);
    let mut classes = format!(
        "dialect-root room {} {}",
        platform.room_class(),
        platform.theme_class()
    );
    if dark {
        classes.push_str(" mode-dark");
    } else {
        classes.push_str(" mode-light");
    }
    let frame = platform.window_frame();

    rsx! {
        div { key: "{index}", class: "{classes}",
            div { class: "room__wall" }
            div { class: "room__stage",
                if closed() {
                    div { class: "room__closed",
                        p { class: "room__closed-text", "{platform.label()} window closed" }
                        DialectButton {
                            label: "Reopen".to_string(),
                            variant: ButtonVariant::Primary,
                            onclick: move |_| closed.set(false),
                        }
                    }
                } else {
                    DialectWindow {
                        frame,
                        title: "Settings".to_string(),
                        onclose: move |_| closed.set(true),
                        Specimen {}
                    }
                }
            }
            Shell { platform }
        }
    }
}

#[component]
fn Shell(platform: Platform) -> Element {
    match platform {
        Platform::WinXP => rsx! {
            div { class: "shell shell--xp",
                p { class: "tb-start", "start" }
                div { class: "tb-quick",
                    div { class: "tb-quick-dot" }
                    div { class: "tb-quick-dot" }
                    div { class: "tb-quick-dot" }
                }
                p { class: "tb-clock", "3:07 PM" }
            }
        },
        Platform::Win10 => rsx! {
            div { class: "shell shell--win10",
                div { class: "tb-start" }
                div { class: "tb-search" }
                div { class: "tb-icons",
                    div { class: "tb-icon tb-icon--blue" }
                    div { class: "tb-icon" }
                    div { class: "tb-icon" }
                    div { class: "tb-icon" }
                }
                p { class: "tb-clock", "3:07 PM" }
            }
        },
        Platform::Win11 => rsx! {
            div { class: "shell shell--win11",
                div { class: "tb-icons",
                    div { class: "tb-icon tb-icon--blue" }
                    div { class: "tb-icon" }
                    div { class: "tb-icon" }
                    div { class: "tb-icon" }
                }
                p { class: "tb-clock", "3:07 PM" }
            }
        },
        Platform::MacOS15 | Platform::MacOS26 => rsx! {
            div { class: "shell shell--mac",
                div { class: "mb",
                    p { class: "mb__brand", "Dialect" }
                    p { class: "mb__item", "File" }
                    p { class: "mb__item", "Edit" }
                    p { class: "mb__item", "View" }
                    p { class: "mb__item", "Window" }
                    p { class: "mb__item", "Help" }
                    p { class: "mb__clock", "Wed 9:41 AM" }
                }
                div { class: "dock-wrap",
                    div { class: "dock",
                        div { class: "dock-icon" }
                        div { class: "dock-icon dock-icon--orange" }
                        div { class: "dock-icon dock-icon--green" }
                        div { class: "dock-icon dock-icon--pink" }
                        div { class: "dock-icon dock-icon--gray" }
                    }
                }
            }
        },
        Platform::Gnome => rsx! {
            div { class: "shell shell--gnome",
                div { class: "topbar",
                    p { class: "mb__item", "Activities" }
                    p { class: "mb__item", "9:41" }
                    p { class: "gnome__clock", "Wed 22 Oct" }
                }
                div { class: "dock-wrap",
                    div { class: "dock",
                        div { class: "dock-icon dock-icon--blue" }
                        div { class: "dock-icon" }
                        div { class: "dock-icon" }
                        div { class: "dock-icon" }
                        div { class: "dock-icon" }
                    }
                }
            }
        },
    }
}

#[component]
fn Specimen() -> Element {
    let mut email = use_signal(String::new);
    let mut send_copy = use_signal(|| true);
    let mut remember = use_signal(|| false);
    let mut choice = use_signal(|| 0usize);
    let mut wifi = use_signal(|| true);
    let mut bluetooth = use_signal(|| false);
    let mut select_idx = use_signal(|| 0usize);
    let mut volume = use_signal(|| 40.0f64);
    let mut seg_idx = use_signal(|| 0usize);
    let mut tab_idx = use_signal(|| 0usize);
    let long_checks = use_signal(|| vec![true, false, true, false, false, false, false, false]);

    rsx! {
        div { class: "panel",
            div { class: "specimen-columns",
                div { class: "specimen-col",
                    div { class: "group",
                        p { class: "group__title", "Buttons" }
                        div { class: "row",
                            DialectButton { label: "Cancel".to_string() }
                            DialectButton {
                                label: "Save changes".to_string(),
                                variant: ButtonVariant::Primary,
                            }
                            DialectButton {
                                label: "Disabled".to_string(),
                                disabled: true,
                            }
                        }
                    }

                    div { class: "group",
                        p { class: "group__title", "Tooltip" }
                        div { class: "row",
                            DialectTooltipButton {
                                label: "Save changes".to_string(),
                                tip: "Saves your changes".to_string(),
                            }
                            DialectTooltipButton {
                                label: "Delete".to_string(),
                                tip: "Deletes this item".to_string(),
                            }
                        }
                    }

                    div { class: "group",
                        p { class: "group__title", "Text field" }
                        DialectTextField {
                            label: "Email address".to_string(),
                            value: email(),
                            placeholder: "name@example.com".to_string(),
                            oninput: move |value| email.set(value),
                        }
                    }

                    div { class: "group",
                        p { class: "group__title", "Selection" }
                        div { class: "stack",
                            DialectCheckbox {
                                checked: send_copy(),
                                label: "Send me a copy".to_string(),
                                onchange: move |value| send_copy.set(value),
                            }
                            DialectCheckbox {
                                checked: remember(),
                                label: "Remember this device".to_string(),
                                onchange: move |value| remember.set(value),
                            }
                        }
                        div { class: "row row--tight",
                            DialectRadio {
                                selected: choice() == 0,
                                label: "Light".to_string(),
                                onselect: move |_| choice.set(0),
                            }
                            DialectRadio {
                                selected: choice() == 1,
                                label: "Dark".to_string(),
                                onselect: move |_| choice.set(1),
                            }
                            DialectRadio {
                                selected: choice() == 2,
                                label: "Auto".to_string(),
                                onselect: move |_| choice.set(2),
                            }
                        }
                        div { class: "stack",
                            DialectSwitch {
                                checked: wifi(),
                                label: "Wi-Fi".to_string(),
                                onchange: move |value| wifi.set(value),
                            }
                            DialectSwitch {
                                checked: bluetooth(),
                                label: "Bluetooth".to_string(),
                                onchange: move |value| bluetooth.set(value),
                            }
                        }
                    }
                }

                div { class: "specimen-col",
                    div { class: "group",
                        p { class: "group__title", "More" }
                        div { class: "row",
                            DialectSelect {
                                options: vec![
                                    "Option A".to_string(),
                                    "Option B".to_string(),
                                    "Option C".to_string(),
                                ],
                                selected: select_idx(),
                                onchange: move |idx| select_idx.set(idx),
                            }
                        }
                        DialectSlider {
                            value: volume(),
                            min: 0.0,
                            max: 100.0,
                            show_value: true,
                            onchange: move |value| volume.set(value),
                        }
                    }

                    div { class: "group",
                        p { class: "group__title", "Segmented" }
                        DialectSegmentedControl {
                            items: vec!["Day".to_string(), "Week".to_string(), "Month".to_string()],
                            selected: seg_idx(),
                            onchange: move |idx| seg_idx.set(idx),
                        }
                    }

                    div { class: "group",
                        p { class: "group__title", "Tabs" }
                        DialectTabs {
                            tabs: vec![
                                ("General".to_string(), "General settings live here.".to_string()),
                                ("Advanced".to_string(), "Advanced settings live here.".to_string()),
                            ],
                            selected: tab_idx(),
                            onchange: move |idx| tab_idx.set(idx),
                        }
                    }

                    div { class: "group",
                        p { class: "group__title", "Long content" }
                        div { class: "stack",
                            for i in 0..4 {
                                {
                                    let checked = long_checks().get(i).copied().unwrap_or(false);
                                    let label = format!("List item {}", i + 1);
                                    let mut checks = long_checks;
                                    rsx! {
                                        DialectCheckbox {
                                            key: "{i}",
                                            checked,
                                            label,
                                            onchange: move |value| {
                                                let mut guard = checks.write();
                                                if i < guard.len() {
                                                    guard[i] = value;
                                                }
                                            },
                                        }
                                    }
                                }
                            }
                        }
                    }

                    div { class: "group",
                        p { class: "group__title", "Progress" }
                        DialectProgress { value: 40.0 }
                        div { class: "progress progress--indeterminate",
                            div { class: "progress__fill" }
                        }
                    }
                }
            }
        }
    }
}
