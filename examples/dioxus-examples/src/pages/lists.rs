//! Migrated from Dioxus `v0.7.10` `examples/02-building-ui/lists.rs`.

use lynx_dioxus::prelude::*;

use crate::ROOT_STYLE;

#[component]
pub fn App() -> Element {
    let mut items = use_signal(|| {
        vec![
            "apple".to_string(),
            "banana".to_string(),
            "cherry".to_string(),
        ]
    });
    let mut next_id = use_signal(|| 0);

    rsx! {
        div { style: ROOT_STYLE,
            h1 { "Grocery list" }

            button {
                onclick: move |_| {
                    let n = next_id();
                    next_id += 1;
                    items.push(format!("item {n}"));
                },
                "Add item"
            }
            button {
                onclick: move |_| {
                    items.pop();
                },
                "Remove last"
            }

            ul {
                for item in items.iter() {
                    li { key: "{item}", "{item}" }
                }
            }

            p { "Uppercased:" }
            ul {
                {items.iter().map(|item| rsx! { li { "{item.to_uppercase()}" } })}
            }
        }
    }
}
