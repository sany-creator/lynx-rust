//! Migrated from Dioxus `v0.7.10` `examples/04-managing-state/read_signal.rs`.

use lynx_dioxus::prelude::*;

use crate::ROOT_STYLE;

#[component]
pub fn App() -> Element {
    let mut count = use_signal(|| 0);
    let doubled = use_memo(move || count() * 2);

    rsx! {
        div { style: ROOT_STYLE,
            h1 { "Parent" }
            button { onclick: move |_| count += 1, "Increment" }

            Display { label: "Count", value: count }
            Display { label: "Doubled", value: doubled }
            Display { label: "Constant", value: 42 }
        }
    }
}

#[component]
fn Display(label: String, value: ReadSignal<i32>) -> Element {
    rsx! {
        p { "{label}: {value}" }
    }
}
