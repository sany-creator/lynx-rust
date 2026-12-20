//! Migrated from Dioxus `v0.7.10` `examples/02-building-ui/event_handler_prop.rs`.

use lynx_dioxus::prelude::*;

use crate::ROOT_STYLE;

#[component]
pub fn App() -> Element {
    let mut log = use_signal(Vec::<String>::new);

    rsx! {
        div { style: ROOT_STYLE,
            h1 { "Custom event handlers" }

            FancyButton {
                label: "Say hi",
                onpress: move |name: String| log.write().push(format!("Hi, {name}!")),
            }
            FancyButton {
                label: "Say bye",
                onpress: move |name: String| log.write().push(format!("Bye, {name}!")),
            }

            ul {
                for entry in log.iter() {
                    li { "{entry}" }
                }
            }
        }
    }
}

#[component]
fn FancyButton(label: String, onpress: EventHandler<String>) -> Element {
    rsx! {
        button {
            onclick: move |_| onpress.call(label.clone()),
            "{label}"
        }
    }
}
