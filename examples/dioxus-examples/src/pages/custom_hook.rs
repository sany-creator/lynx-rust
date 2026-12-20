//! Migrated from Dioxus `v0.7.10` `examples/04-managing-state/custom_hook.rs`.

use lynx_dioxus::prelude::dioxus_core::Callback;
use lynx_dioxus::prelude::*;

use crate::ROOT_STYLE;

#[component]
pub fn App() -> Element {
    let mut counter_a = use_counter(0);
    let mut counter_b = use_counter(100);

    let (name, set_name, reverse) = use_reversible_name("Ada");

    rsx! {
        div { style: ROOT_STYLE,
            h2 { "Two counters from one hook" }
            p { "A: {counter_a}" }
            button { onclick: move |_| counter_a += 1, "Increment A" }

            p { "B: {counter_b}" }
            button { onclick: move |_| counter_b += 1, "Increment B" }

            h2 { "Reversible name" }
            input {
                value: "{name}",
                oninput: move |evt| set_name.call(evt.value()),
            }
            button { onclick: move |_| reverse.call(()), "Reverse" }
            p { "Name: {name}" }
        }
    }
}

fn use_counter(initial: i32) -> Signal<i32> {
    use_signal(|| initial)
}

fn use_reversible_name(initial: &'static str) -> (Signal<String>, Callback<String>, Callback<()>) {
    let mut name = use_signal(|| initial.to_string());

    let set_name = use_callback(move |value: String| name.set(value));
    let reverse = use_callback(move |_| {
        let reversed = name.read().chars().rev().collect::<String>();
        name.set(reversed);
    });

    (name, set_name, reverse)
}
