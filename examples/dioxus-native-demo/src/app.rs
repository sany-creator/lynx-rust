use std::thread;
use std::time::Duration;

use lynx_dioxus::prelude::*;

#[component]
fn ActionButton(
    id: &'static str,
    bg: &'static str,
    fg: &'static str,
    label: String,
    onclick: EventHandler<MouseEvent>,
) -> Element {
    rsx! {
        button {
            id: "{id}",
            background_color: "{bg}",
            border_radius: "12px",
            padding_left: "16px",
            padding_right: "16px",
            padding_top: "10px",
            padding_bottom: "10px",
            margin_right: "10px",
            onclick: move |e| onclick.call(e),
            span {
                font_size: "14px",
                font_weight: "bold",
                color: "{fg}",
                "{label}"
            }
        }
    }
}

#[component]
pub fn App() -> Element {
    let mut count = use_signal(|| 0i64);
    let mut show_banner = use_signal(|| true);
    let mut mounted = use_signal(|| false);
    let mut items = use_signal(|| {
        vec![
            "Standard dioxus-html + dioxus-hooks (#[component], use_memo, use_effect)".to_owned(),
            "Pure-Rust macOS Clay window via fn main() { lynx_dioxus::launch(App); }".to_owned(),
        ]
    });
    let mut async_status = use_signal_sync(|| "Ready — click buttons below".to_owned());

    let doubled = use_memo(move || count() * 2);

    let count_bg = match count().cmp(&0) {
        std::cmp::Ordering::Greater => "#EFF6FF",
        std::cmp::Ordering::Less => "#FEF2F2",
        std::cmp::Ordering::Equal => "#FFFFFF",
    };

    rsx! {
        div {
            id: "app-root",
            display: "flex",
            flex_direction: "column",
            width: "100%",
            height: "100%",
            background_color: "#F5F2EA",
            padding_left: "24px",
            padding_right: "24px",
            padding_top: "28px",
            padding_bottom: "24px",
            onmounted: move |_| mounted.set(true),

            h1 {
                font_size: "26px",
                color: "#18222F",
                "Dioxus 0.7 × Lynx"
            }
            p {
                font_size: "13px",
                color: "#5B6472",
                margin_top: "4px",
                margin_bottom: "16px",
                "Pure Rust fn main() · dioxus-html · mounted={mounted}"
            }

            if show_banner() {
                div {
                    id: "banner",
                    background_color: "#DCFCE7",
                    border_radius: "10px",
                    padding_left: "14px",
                    padding_right: "14px",
                    padding_top: "10px",
                    padding_bottom: "10px",
                    margin_bottom: "14px",
                    p {
                        font_size: "13px",
                        font_weight: "bold",
                        color: "#166534",
                        "Conditional banner is visible (click Toggle below)"
                    }
                }
            }

            div {
                id: "counter-card",
                display: "flex",
                flex_direction: "column",
                background_color: "{count_bg}",
                border_radius: "16px",
                padding_left: "20px",
                padding_right: "20px",
                padding_top: "18px",
                padding_bottom: "18px",
                margin_bottom: "16px",
                p {
                    font_size: "34px",
                    font_weight: "bold",
                    color: "#0F172A",
                    "Count: {count}  (2× = {doubled})"
                }
                p {
                    font_size: "13px",
                    color: "#475569",
                    margin_top: "8px",
                    "{async_status}"
                }
            }

            div {
                display: "flex",
                flex_direction: "row",
                margin_bottom: "12px",
                ActionButton {
                    id: "btn-dec",
                    bg: "#E2E8F0",
                    fg: "#0F172A",
                    label: "- 1".to_owned(),
                    onclick: move |_| {
                        count -= 1;
                        async_status.set("Clicked -1 (onclick -> tap)".to_owned());
                    }
                }
                ActionButton {
                    id: "btn-inc",
                    bg: "#2563EB",
                    fg: "#FFFFFF",
                    label: "+ 1".to_owned(),
                    onclick: move |_| {
                        count += 1;
                        async_status.set("Clicked +1 (onclick -> tap)".to_owned());
                    }
                }
                ActionButton {
                    id: "btn-reset",
                    bg: "#F1F5F9",
                    fg: "#334155",
                    label: "Reset".to_owned(),
                    onclick: move |_| {
                        count.set(0);
                        async_status.set("Reset counter to 0".to_owned());
                    }
                }
            }

            button {
                id: "btn-async",
                background_color: "#0D9488",
                border_radius: "12px",
                padding_left: "16px",
                padding_right: "16px",
                padding_top: "12px",
                padding_bottom: "12px",
                margin_bottom: "12px",
                onclick: move |_| {
                    async_status.set("Background thread working (300ms)...".to_owned());
                    let mut async_status = async_status;
                    thread::spawn(move || {
                        thread::sleep(Duration::from_millis(300));
                        async_status.set("Auto-updated from bg thread via SyncSignal!".to_owned());
                    });
                },
                span {
                    font_size: "14px",
                    font_weight: "bold",
                    color: "#FFFFFF",
                    "Async Update (bg thread -> SyncSignal)"
                }
            }

            div {
                display: "flex",
                flex_direction: "row",
                margin_bottom: "12px",
                ActionButton {
                    id: "btn-toggle",
                    bg: "#16A34A",
                    fg: "#FFFFFF",
                    label: "Toggle Banner".to_owned(),
                    onclick: move |_| show_banner.toggle(),
                }
                ActionButton {
                    id: "btn-add-item",
                    bg: "#D97706",
                    fg: "#FFFFFF",
                    label: "+ Item".to_owned(),
                    onclick: move |_| {
                        let next_idx = items.read().len() + 1;
                        items.write().push(format!("Dynamic item #{next_idx}"));
                    }
                }
                ActionButton {
                    id: "btn-pop-item",
                    bg: "#DC2626",
                    fg: "#FFFFFF",
                    label: "- Item".to_owned(),
                    onclick: move |_| {
                        items.write().pop();
                    }
                }
            }

            ul {
                id: "item-list",
                display: "flex",
                flex_direction: "column",
                background_color: "#FFFFFF",
                border_radius: "12px",
                padding_left: "14px",
                padding_right: "14px",
                padding_top: "10px",
                padding_bottom: "10px",
                for item in items.read().iter() {
                    li {
                        margin_bottom: "4px",
                        span {
                            font_size: "13px",
                            color: "#334155",
                            "• {item}"
                        }
                    }
                }
            }
        }
    }
}
