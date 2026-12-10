use std::rc::Rc;
use std::thread;
use std::time::Duration;

use lynx_dioxus::prelude::*;

#[component]
fn ActionButton(
    id: &'static str,
    variant: &'static str,
    light_text: bool,
    label: String,
    onclick: EventHandler<MouseEvent>,
) -> Element {
    let btn_class = if variant.is_empty() {
        "btn".to_owned()
    } else {
        format!("btn {variant}")
    };
    let label_class = if light_text {
        "btn-label light"
    } else {
        "btn-label"
    };

    rsx! {
        button {
            id: "{id}",
            class: "{btn_class}",
            onclick: move |e| onclick.call(e),
            span { class: "{label_class}", "{label}" }
        }
    }
}

#[component]
pub fn App() -> Element {
    let mut count = use_signal(|| 0i64);
    let mut show_banner = use_signal(|| true);
    let mut note = use_signal(String::new);
    let mut card_el = use_signal(|| None::<Rc<MountedData>>);
    let mut list_el = use_signal(|| None::<Rc<MountedData>>);
    let mut rect_info = use_signal(|| "Measuring card...".to_owned());
    let mut bubble_status = use_signal(|| "Tap outer box vs Stop button".to_owned());
    let mut items = use_signal(|| {
        vec![
            "Compiled Lynx CSS fragment via lynx-cssc".to_owned(),
            "onmounted + get_client_rect() via ElementQuery".to_owned(),
            "e.stop_propagation() synced to Lynx bubble".to_owned(),
            "overflow-y: scroll -> native <scroll-view>".to_owned(),
            "scroll() -> ctx.invoke(\"scrollTo\")".to_owned(),
            "get_scroll_offset() -> ctx.invoke(\"getScrollInfo\")".to_owned(),
            "Item #7 — scroll down to see me".to_owned(),
            "Item #8 — smooth scrollTo test".to_owned(),
            "Item #9 — native Clay ScrollWrapper".to_owned(),
            "Item #10 — bottom of list".to_owned(),
        ]
    });
    let mut async_status = use_signal_sync(|| "Ready — click buttons below".to_owned());

    let doubled = use_memo(move || count() * 2);

    let card_class = match count().cmp(&0) {
        std::cmp::Ordering::Greater => "card positive",
        std::cmp::Ordering::Less => "card negative",
        std::cmp::Ordering::Equal => "card",
    };

    rsx! {
        div {
            id: "app-root",
            class: "page",

            h1 { class: "title", "Dioxus 0.7 × Lynx" }
            p {
                class: "subtitle",
                "CSS classes · MountedData rect · input · scroll-view · stop_propagation"
            }

            if show_banner() {
                div {
                    id: "banner",
                    class: "banner",
                    p {
                        class: "banner-text",
                        "Styled by external app.css · Card rect: {rect_info}"
                    }
                }
            }

            div {
                id: "counter-card",
                class: "{card_class}",
                onmounted: move |e| async move {
                    let data = e.data();
                    card_el.set(Some(data.clone()));
                    if let Ok(rect) = data.get_client_rect().await {
                        rect_info.set(format!(
                            "{:.0}×{:.0} @ ({:.0}, {:.0})",
                            rect.width(),
                            rect.height(),
                            rect.origin.x,
                            rect.origin.y
                        ));
                    }
                },
                p {
                    class: "counter-value",
                    "Count: {count}  (2× = {doubled})"
                }
                p { class: "muted", "{async_status}" }
            }

            div {
                class: "row",
                ActionButton {
                    id: "btn-dec",
                    variant: "",
                    light_text: false,
                    label: "- 1".to_owned(),
                    onclick: move |_| {
                        count -= 1;
                        async_status.set("Clicked -1".to_owned());
                    }
                }
                ActionButton {
                    id: "btn-inc",
                    variant: "primary",
                    light_text: true,
                    label: "+ 1".to_owned(),
                    onclick: move |_| {
                        count += 1;
                        async_status.set("Clicked +1".to_owned());
                    }
                }
                ActionButton {
                    id: "btn-reset",
                    variant: "",
                    light_text: false,
                    label: "Reset".to_owned(),
                    onclick: move |_| {
                        count.set(0);
                        async_status.set("Reset to 0".to_owned());
                    }
                }
                ActionButton {
                    id: "btn-measure",
                    variant: "teal",
                    light_text: true,
                    label: "Measure".to_owned(),
                    onclick: move |_| async move {
                        if let Some(el) = card_el.cloned() {
                            if let Ok(rect) = el.get_client_rect().await {
                                rect_info.set(format!(
                                    "{:.0}×{:.0} @ ({:.0}, {:.0})",
                                    rect.width(),
                                    rect.height(),
                                    rect.origin.x,
                                    rect.origin.y
                                ));
                            }
                        }
                    }
                }
            }

            input {
                id: "note-input",
                class: "input-box",
                placeholder: "Type here (oninput -> FormEvent::value)...",
                value: "{note}",
                oninput: move |e| note.set(e.value()),
            }
            if !note().is_empty() {
                p { class: "muted", margin_bottom: "8px", "Input value: {note}" }
            }

            div {
                id: "bubble-outer",
                class: "bubble-box",
                onclick: move |_| bubble_status.set("Outer box tapped (bubbled)".to_owned()),
                span { class: "btn-label", "{bubble_status}" }
                button {
                    id: "btn-stop",
                    class: "btn primary",
                    margin_right: "0px",
                    onclick: move |e| {
                        e.stop_propagation();
                        bubble_status.set("Inner tapped (stop_propagation!)".to_owned());
                    },
                    span { class: "btn-label light", "Stop" }
                }
            }

            div {
                class: "row",
                ActionButton {
                    id: "btn-async",
                    variant: "teal",
                    light_text: true,
                    label: "Async Bg".to_owned(),
                    onclick: move |_| {
                        async_status.set("Background thread working (300ms)...".to_owned());
                        let mut async_status = async_status;
                        thread::spawn(move || {
                            thread::sleep(Duration::from_millis(300));
                            async_status.set("Updated from bg thread via SyncSignal!".to_owned());
                        });
                    }
                }
                ActionButton {
                    id: "btn-toggle",
                    variant: "green",
                    light_text: true,
                    label: "Banner".to_owned(),
                    onclick: move |_| show_banner.toggle(),
                }
                ActionButton {
                    id: "btn-add-item",
                    variant: "amber",
                    light_text: true,
                    label: "+ Item".to_owned(),
                    onclick: move |_| {
                        let next_idx = items.read().len() + 1;
                        items.write().push(format!("Dynamic item #{next_idx}"));
                    }
                }
                ActionButton {
                    id: "btn-pop-item",
                    variant: "red",
                    light_text: true,
                    label: "- Item".to_owned(),
                    onclick: move |_| {
                        items.write().pop();
                    }
                }
            }

            div {
                class: "row",
                ActionButton {
                    id: "btn-scroll-down",
                    variant: "primary",
                    light_text: true,
                    label: "Scroll ↓".to_owned(),
                    onclick: move |_| async move {
                        if let Some(el) = list_el.cloned() {
                            match el
                                .scroll(PixelsVector2D::new(0.0, 120.0), ScrollBehavior::Smooth)
                                .await
                            {
                                Ok(()) => async_status
                                    .set("invoke(scrollTo, offset=120) -> OK".to_owned()),
                                Err(e) => async_status.set(format!("scrollTo error: {e}")),
                            }
                        }
                    }
                }
                ActionButton {
                    id: "btn-scroll-top",
                    variant: "",
                    light_text: false,
                    label: "Top ↑".to_owned(),
                    onclick: move |_| async move {
                        if let Some(el) = list_el.cloned() {
                            match el
                                .scroll(PixelsVector2D::new(0.0, 0.0), ScrollBehavior::Smooth)
                                .await
                            {
                                Ok(()) => {
                                    async_status.set("invoke(scrollTo, offset=0) -> OK".to_owned())
                                }
                                Err(e) => async_status.set(format!("scrollTo error: {e}")),
                            }
                        }
                    }
                }
                ActionButton {
                    id: "btn-scroll-info",
                    variant: "teal",
                    light_text: true,
                    label: "ScrollInfo".to_owned(),
                    onclick: move |_| async move {
                        if let Some(el) = list_el.cloned() {
                            match (el.get_scroll_offset().await, el.get_scroll_size().await) {
                                (Ok(off), Ok(sz)) => async_status.set(format!(
                                    "invoke(getScrollInfo) -> y={:.0}, content={:.0}×{:.0}",
                                    off.y, sz.width, sz.height
                                )),
                                (Err(e), _) | (_, Err(e)) => {
                                    async_status.set(format!("getScrollInfo error: {e}"))
                                }
                            }
                        }
                    }
                }
            }

            div {
                id: "item-list",
                class: "scroll-list",
                overflow_y: "scroll",
                onmounted: move |e| list_el.set(Some(e.data())),
                for item in items.read().iter() {
                    div {
                        class: "list-item",
                        span { class: "list-item-text", "• {item}" }
                    }
                }
            }
        }
    }
}
