//! Migrated from Dioxus `v0.7.10` `examples/04-managing-state/struct_signal.rs`.

use lynx_dioxus::prelude::*;

use crate::ROOT_STYLE;

#[derive(Clone)]
struct User {
    name: String,
    age: u32,
    admin: bool,
}

#[component]
pub fn App() -> Element {
    let mut user = use_signal(|| User {
        name: "Ada".to_string(),
        age: 36,
        admin: false,
    });

    rsx! {
        div { style: ROOT_STYLE,
            h1 { "User profile" }
            p { "Name: {user.read().name}" }
            p { "Age: {user.read().age}" }
            p { "Admin: {user.read().admin}" }

            button {
                onclick: move |_| user.write().age += 1,
                "Happy birthday!"
            }
            button {
                onclick: move |_| {
                    let mut guard = user.write();
                    guard.admin = !guard.admin;
                },
                "Toggle admin"
            }

            input {
                value: "{user.read().name}",
                oninput: move |evt| user.write().name = evt.value(),
            }

            button {
                onclick: move |_| user.set(User {
                    name: "Grace".to_string(),
                    age: 85,
                    admin: true,
                }),
                "Reset to Grace"
            }
        }
    }
}
