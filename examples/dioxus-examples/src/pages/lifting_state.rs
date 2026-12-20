//! Migrated from Dioxus `v0.7.10` `examples/04-managing-state/lifting_state.rs`.

use lynx_dioxus::prelude::*;

use crate::ROOT_STYLE;

#[component]
pub fn App() -> Element {
    let counter = use_signal(|| 0);

    rsx! {
        div { style: ROOT_STYLE,
            h1 { "Two views of the same counter" }
            Controls { counter }
            Display { counter }
        }
    }
}

#[component]
fn Controls(mut counter: Signal<i32>) -> Element {
    rsx! {
        button { onclick: move |_| counter += 1, "Increment" }
        button { onclick: move |_| counter -= 1, "Decrement" }
        button { onclick: move |_| counter.set(0), "Reset" }
    }
}

#[component]
fn Display(counter: Signal<i32>) -> Element {
    rsx! {
        p { "Count is: {counter}" }
        p {
            if counter() > 0 { "Positive" }
            else if counter() < 0 { "Negative" }
            else { "Zero" }
        }
    }
}
