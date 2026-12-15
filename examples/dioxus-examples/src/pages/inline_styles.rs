//! Migrated from Dioxus `v0.7.10` `examples/03-assets-styling/inline_styles.rs`.

use lynx_dioxus::prelude::*;

use crate::ROOT_STYLE;

#[component]
pub fn App() -> Element {
    rsx! {
        div { style: ROOT_STYLE,
            div {
                background_color: "#1e3a8a",
                color: "white",
                padding: "20px",
                border_radius: "8px",
                font_family: "system-ui, sans-serif",

                h1 { "Inline styling" }
                p { "Property names are snake_case here, kebab-case in real CSS." }
            }

            div {
                style: "margin-top: 12px; border: 2px dashed tomato; padding: 10px;",
                "Use `style:` when you want a plain CSS string."
            }

            div { style: "display: flex; flex-direction: row; gap: 4px;",
                for i in 1..=5 {
                    span {
                        display: "inline-block",
                        width: "32px",
                        height: "32px",
                        background_color: "hsl({i * 60}, 70%, 55%)",
                    }
                }
            }
        }
    }
}
