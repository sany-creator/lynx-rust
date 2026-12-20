//! Migrated from Dioxus `v0.7.10` `examples/04-managing-state/use_effect.rs`.

use lynx_dioxus::prelude::*;

use crate::ROOT_STYLE;

#[component]
pub fn App() -> Element {
    let mut count = use_signal(|| 0);
    let mut name = use_signal(|| "world".to_string());

    use_effect(move || {
        println!("count is now {count}");
    });

    use_effect(move || {
        println!("greeting changed: hello, {name} — count is {count}");
    });

    rsx! {
        div { style: ROOT_STYLE,
            h1 { "Hello, {name}! ({count})" }

            button { onclick: move |_| count += 1, "Increment count" }
            input {
                value: "{name}",
                oninput: move |evt| name.set(evt.value()),
            }
            p { "Check your terminal — each change fires an effect." }
        }
    }
}
