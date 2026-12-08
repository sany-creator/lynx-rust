use std::thread;
use std::time::Duration;

use lynx_dioxus::prelude::*;

#[allow(non_snake_case)]
pub fn App() -> Element {
    let mut count = use_signal(|| 0i64);
    let mut show_banner = use_signal(|| true);
    let mut items = use_signal(|| {
        vec![
            "Standard HTML tags: div / h1 / p / button / ul / li".to_owned(),
            "Standard onclick -> Lynx tap".to_owned(),
        ]
    });
    let mut async_status = use_signal_sync(|| "Ready — click buttons below".to_owned());

    let count_bg = match count().cmp(&0) {
        std::cmp::Ordering::Greater => "#EFF6FF",
        std::cmp::Ordering::Less => "#FEF2F2",
        std::cmp::Ordering::Equal => "#FFFFFF",
    };

    rsx! {
        div {
            id: "app-root",
            style: "display: flex; flex-direction: column; width: 100%; height: 100%; background-color: #F5F2EA; padding-left: 24px; padding-right: 24px; padding-top: 32px; padding-bottom: 24px;",

            h1 {
                style: "font-size: 26px; font-weight: bold; color: #18222F;",
                "Dioxus 0.7 × Lynx"
            }
            p {
                style: "font-size: 13px; color: #5B6472; margin-top: 4px; margin-bottom: 16px;",
                "HTML tags (div / p / button / onclick) -> Lynx Native"
            }

            if show_banner() {
                div {
                    id: "banner",
                    style: "background-color: #DCFCE7; border-radius: 10px; padding-left: 14px; padding-right: 14px; padding-top: 10px; padding-bottom: 10px; margin-bottom: 14px;",
                    p {
                        style: "font-size: 13px; color: #166534; font-weight: bold;",
                        "Conditional banner is visible (click Toggle below)"
                    }
                }
            }

            div {
                id: "counter-card",
                style: "display: flex; flex-direction: column; background-color: {count_bg}; border-radius: 16px; padding-left: 20px; padding-right: 20px; padding-top: 20px; padding-bottom: 20px; margin-bottom: 16px;",
                p {
                    style: "font-size: 36px; font-weight: bold; color: #0F172A;",
                    "Count: {count}"
                }
                p {
                    style: "font-size: 13px; color: #475569; margin-top: 8px;",
                    "{async_status}"
                }
            }

            div {
                style: "display: flex; flex-direction: row; margin-bottom: 12px;",
                button {
                    id: "btn-dec",
                    style: "background-color: #E2E8F0; border-radius: 12px; padding-left: 18px; padding-right: 18px; padding-top: 12px; padding-bottom: 12px; margin-right: 10px;",
                    onclick: move |_| {
                        count -= 1;
                        async_status.set("Clicked -1 (onclick -> tap)".to_owned());
                    },
                    "- 1"
                }
                button {
                    id: "btn-inc",
                    style: "background-color: #2563EB; border-radius: 12px; padding-left: 18px; padding-right: 18px; padding-top: 12px; padding-bottom: 12px; margin-right: 10px;",
                    onclick: move |_| {
                        count += 1;
                        async_status.set("Clicked +1 (onclick -> tap)".to_owned());
                    },
                    span { style: "font-size: 15px; font-weight: bold; color: #FFFFFF;", "+ 1" }
                }
                button {
                    id: "btn-reset",
                    style: "background-color: #F1F5F9; border-radius: 12px; padding-left: 18px; padding-right: 18px; padding-top: 12px; padding-bottom: 12px;",
                    onclick: move |_| {
                        count.set(0);
                        async_status.set("Reset counter to 0".to_owned());
                    },
                    "Reset"
                }
            }

            button {
                id: "btn-async",
                style: "background-color: #0D9488; border-radius: 12px; padding-left: 16px; padding-right: 16px; padding-top: 12px; padding-bottom: 12px; margin-bottom: 10px;",
                onclick: move |_| {
                    async_status.set("Background thread working (300ms)...".to_owned());
                    let mut async_status = async_status;
                    thread::spawn(move || {
                        thread::sleep(Duration::from_millis(300));
                        async_status.set("Auto-updated from bg thread via SyncSignal!".to_owned());
                    });
                },
                span { style: "font-size: 15px; font-weight: bold; color: #FFFFFF;", "Async Update (bg thread -> SyncSignal)" }
            }

            div {
                style: "display: flex; flex-direction: row; margin-bottom: 12px;",
                button {
                    id: "btn-toggle",
                    style: "background-color: #16A34A; border-radius: 12px; padding-left: 14px; padding-right: 14px; padding-top: 10px; padding-bottom: 10px; margin-right: 10px;",
                    onclick: move |_| show_banner.toggle(),
                    span { style: "font-size: 14px; font-weight: bold; color: #FFFFFF;", "Toggle Banner" }
                }
                button {
                    id: "btn-add-item",
                    style: "background-color: #D97706; border-radius: 12px; padding-left: 14px; padding-right: 14px; padding-top: 10px; padding-bottom: 10px; margin-right: 10px;",
                    onclick: move |_| {
                        let next_idx = items.read().len() + 1;
                        items.write().push(format!("Dynamic item #{next_idx}"));
                    },
                    span { style: "font-size: 14px; font-weight: bold; color: #FFFFFF;", "+ Item" }
                }
                button {
                    id: "btn-pop-item",
                    style: "background-color: #DC2626; border-radius: 12px; padding-left: 14px; padding-right: 14px; padding-top: 10px; padding-bottom: 10px;",
                    onclick: move |_| { items.write().pop(); },
                    span { style: "font-size: 14px; font-weight: bold; color: #FFFFFF;", "- Item" }
                }
            }

            ul {
                id: "item-list",
                style: "display: flex; flex-direction: column; background-color: #FFFFFF; border-radius: 12px; padding-left: 14px; padding-right: 14px; padding-top: 10px; padding-bottom: 10px;",
                for item in items.read().iter() {
                    li {
                        style: "margin-bottom: 4px;",
                        span {
                            style: "font-size: 13px; color: #334155;",
                            "• {item}"
                        }
                    }
                }
            }
        }
    }
}
