//! Lynx Explorer — a polished dual-target demo shell for `lynx-dioxus`, `lynx-host`, and
//! `lynx-wasm`.
//!
//! The same Explorer UI (Home + Settings + Theme + Bottom Tab Bar + interactive Showcase
//! gallery) builds both as a native desktop binary and as a `wasm32-unknown-unknown` guest
//! `.wasm` for `lynx-wasm`.

// `deny` rather than `forbid`: `lynx_dioxus::export!` expands to `unsafe extern "C"` wasm guest /
// cdylib entry points and scopes them with its own `#[allow(unsafe_code)]`. The FFI boundary
// itself lives in `lynx-renderer`; this crate contains no hand-written `unsafe` code.
#![deny(unsafe_code)]

mod home;
mod settings;
mod showcases;
mod theme;
mod ui;

#[cfg(not(target_arch = "wasm32"))]
pub use home::desktop::fetch_wasm;
pub use home::file_label;
pub use showcases::ShowcaseId;
pub use theme::{Palette, ThemeMode};

use lynx_dioxus::prelude::*;

/// Window configuration for a guest `.wasm` page opened from the Explorer Home preset or the CLI.
///
/// Every guest opens in the same generic resizable window so it follows the window manager's
/// tiling/floating layout rather than pinning its own fixed size.
#[cfg(not(target_arch = "wasm32"))]
pub fn guest_window_config(source: &str) -> lynx_host::WindowConfig {
    let title = format!("Wasm · {}", file_label(source));
    lynx_host::WindowConfig::default()
        .with_title(title)
        .with_size(400.0, 620.0)
        .with_min_size(320.0, 480.0)
}

/// Desktop-only capability injected into the root context on native builds so the Home URL bar
/// can download and launch real `.wasm` guest pages. On `wasm32` this is an empty marker: the
/// Home Open action shows a clean note instead of launching.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Default)]
pub struct GuestLauncher(Option<lynx_host::HostApp>);

#[cfg(target_arch = "wasm32")]
#[derive(Clone, Default)]
pub struct GuestLauncher;

impl GuestLauncher {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new(host: lynx_host::HostApp) -> Self {
        Self(Some(host))
    }

    /// Whether this build can open native guest windows (always false on `wasm32`).
    #[cfg(not(target_arch = "wasm32"))]
    pub const fn available(&self) -> bool {
        self.0.is_some()
    }

    #[cfg(target_arch = "wasm32")]
    pub const fn available(&self) -> bool {
        false
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn host(&self) -> Option<&lynx_host::HostApp> {
        self.0.as_ref()
    }
}

/// Explorer root tab.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Tab {
    #[default]
    Home,
    Showcases,
    Settings,
}

impl Tab {
    pub const fn label(self) -> &'static str {
        match self {
            Tab::Home => "Home",
            Tab::Showcases => "Showcases",
            Tab::Settings => "Settings",
        }
    }
}

/// Optional launch parameters for the desktop binary (defaulted to Home for the wasm guest).
///
/// Injected into the root context by [`explorer_app`] and consumed by [`App`] to select the
/// initial tab / showcase page, prefill the Home URL bar, or prefill the Image showcase URL.
#[derive(Clone, Debug, Default)]
pub struct LaunchArgs {
    /// Initial root tab.
    pub tab: Tab,
    /// Initial showcase detail page (only meaningful when `tab == Tab::Showcases`).
    pub showcase: Option<ShowcaseId>,
    /// A `.wasm` path or URL to prefill in the Home URL bar.
    pub home_url: Option<String>,
    /// An initial image URL for the Image showcase (e.g. a local HTTP test server).
    pub image_url: Option<String>,
}

/// Explorer root component — behaves identically on desktop and as a Wasm guest.
pub fn app() -> Element {
    App()
}

/// Mount options injecting the guest-launcher context (used by the wasm guest export).
pub fn mount_options() -> MountOptions {
    MountOptions::default().with_context(GuestLauncher::default())
}

/// Builds the root [`DioxusApp`] for a native desktop window, injecting the [`HostApp`] so the
/// Home URL bar can download and launch real `.wasm` guest pages, plus any CLI [`LaunchArgs`].
#[cfg(not(target_arch = "wasm32"))]
pub fn explorer_app(host: &lynx_host::HostApp, launch: LaunchArgs) -> DioxusApp {
    DioxusApp::new(app)
        .with_context(GuestLauncher::new(host.clone()))
        .with_context(launch)
}

#[cfg(target_arch = "wasm32")]
lynx_dioxus::export!(app, options = mount_options());

#[component]
fn App() -> Element {
    let mut theme = use_signal(|| ThemeMode::Dark);
    use_context_provider(|| theme);

    let launch = use_hook(|| dioxus_core::try_consume_context::<LaunchArgs>().unwrap_or_default());
    let launch_tab = launch.tab;
    let launch_showcase = launch.showcase;
    let mut tab = use_signal(move || launch_tab);
    let mut showcase = use_signal(move || launch_showcase);
    use_context_provider(|| launch);

    let history = use_signal_sync(Vec::<String>::new);
    use_context_provider(|| history);

    let p = theme().palette();
    let in_detail = tab() == Tab::Showcases && showcase().is_some();
    let show_tab_bar = !in_detail;

    let title = match (tab(), showcase()) {
        (Tab::Showcases, Some(id)) => id.title(),
        (Tab::Showcases, None) => "Showcases",
        (Tab::Home, _) => "Lynx Explorer",
        (Tab::Settings, _) => "Settings",
    };

    let theme_icon = match theme() {
        ThemeMode::Dark => "☀",
        ThemeMode::Light => "☾",
    };

    rsx! {
        div {
            width: "100%",
            height: "100%",
            background_color: "{p.canvas}",
            display: "flex",
            flex_direction: "column",

            // Top navigation bar
            div {
                height: "52px",
                background_color: "{p.surface}",
                border_bottom_width: "1px",
                border_bottom_style: "solid",
                border_bottom_color: "{p.border}",
                padding_left: "16px",
                padding_right: "16px",
                display: "flex",
                flex_direction: "row",
                align_items: "center",
                justify_content: "space-between",

                div {
                    display: "flex",
                    flex_direction: "row",
                    align_items: "center",

                    if in_detail {
                        button {
                            width: "32px",
                            height: "32px",
                            border_radius: "8px",
                            background_color: "{p.elevated}",
                            border_width: "1px",
                            border_style: "solid",
                            border_color: "{p.border}",
                            margin_right: "10px",
                            display: "flex",
                            align_items: "center",
                            justify_content: "center",
                            onclick: move |_| showcase.set(None),
                            span { font_size: "16px", color: "{p.text}", "←" }
                        }
                    } else if tab() == Tab::Home {
                        div {
                            width: "28px",
                            height: "28px",
                            border_radius: "8px",
                            background_color: "{p.primary}",
                            margin_right: "10px",
                            display: "flex",
                            align_items: "center",
                            justify_content: "center",
                            span { font_size: "14px", font_weight: "bold", color: "#FFFFFF", "L" }
                        }
                    }

                    span {
                        font_size: "17px",
                        font_weight: "bold",
                        color: "{p.text}",
                        "{title}"
                    }
                }

                // Top-right theme toggle icon button
                button {
                    width: "32px",
                    height: "32px",
                    border_radius: "8px",
                    background_color: "{p.elevated}",
                    border_width: "1px",
                    border_style: "solid",
                    border_color: "{p.border}",
                    display: "flex",
                    align_items: "center",
                    justify_content: "center",
                    onclick: move |_| theme.set(theme().toggle()),
                    span { font_size: "15px", color: "{p.text}", "{theme_icon}" }
                }
            }

            // Main content area
            div {
                flex: "1",
                overflow_y: "hidden",
                display: "flex",
                flex_direction: "column",

                match (tab(), showcase()) {
                    (Tab::Home, _) => rsx! { home::Home {} },
                    (Tab::Settings, _) => rsx! { settings::Settings {} },
                    (Tab::Showcases, None) => rsx! {
                        showcases::ShowcasesMenu {
                            on_open: move |id| showcase.set(Some(id)),
                        }
                    },
                    (Tab::Showcases, Some(id)) => rsx! { showcases::ShowcaseDetail { id } },
                }
            }

            // Bottom tab bar (visible on all root tabs, hidden inside showcase detail pages)
            if show_tab_bar {
                div {
                    height: "58px",
                    background_color: "{p.surface}",
                    border_top_width: "1px",
                    border_top_style: "solid",
                    border_top_color: "{p.border}",
                    padding_left: "8px",
                    padding_right: "8px",
                    display: "flex",
                    flex_direction: "row",
                    align_items: "center",

                    for (t, icon) in [
                        (Tab::Home, "⌂"),
                        (Tab::Showcases, "⊞"),
                        (Tab::Settings, "⚙"),
                    ] {
                        {
                            let active = tab() == t;
                            let pill_bg = if active { p.elevated } else { "rgba(0, 0, 0, 0)" };
                            let fg = if active { p.accent } else { p.muted };
                            let weight = if active { "bold" } else { "normal" };
                            rsx! {
                                button {
                                    key: "{t.label()}",
                                    flex: "1",
                                    height: "46px",
                                    display: "flex",
                                    flex_direction: "column",
                                    align_items: "center",
                                    justify_content: "center",
                                    onclick: move |_| {
                                        showcase.set(None);
                                        tab.set(t);
                                    },
                                    div {
                                        width: "44px",
                                        height: "24px",
                                        border_radius: "12px",
                                        background_color: "{pill_bg}",
                                        margin_bottom: "3px",
                                        display: "flex",
                                        align_items: "center",
                                        justify_content: "center",
                                        span {
                                            font_size: "15px",
                                            color: "{fg}",
                                            "{icon}"
                                        }
                                    }
                                    span {
                                        font_size: "11px",
                                        font_weight: "{weight}",
                                        color: "{fg}",
                                        "{t.label()}"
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
