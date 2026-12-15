//! Migrated from Dioxus `v0.7.10` `examples/02-building-ui/nested_listeners.rs`.

use lynx_dioxus::prelude::*;

use crate::ROOT_STYLE;

#[component]
pub fn App() -> Element {
    rsx! {
        div { style: ROOT_STYLE,
            div {
                onclick: move |_| println!("clicked! top"),
                "- div"
                button {
                    onclick: move |_| println!("clicked! bottom propagate"),
                    "Propagate"
                }
                button {
                    onclick: move |evt| {
                        println!("clicked! bottom no bubbling");
                        evt.stop_propagation();
                    },
                    "Dont propagate"
                }
                button {
                    "Does not handle clicks - only propagate"
                }
            }
        }
    }
}
