//! Migrated from Dioxus `v0.7.10` `examples/08-apis/scroll_to_offset.rs`.
//!
//! Uses `MountedData::scroll` and relies on `lynx-dioxus` upgrading a static
//! `overflow_y: "auto"` style to a native `<scroll-view>`.

use lynx_dioxus::prelude::*;

use crate::ROOT_STYLE;

#[component]
pub fn App() -> Element {
    rsx! {
        div { style: ROOT_STYLE,
            ScrollToCoordinates {}
            ScrollToCoordinates {}
        }
    }
}

#[component]
fn ScrollToCoordinates() -> Element {
    let mut element = use_signal(|| None);

    rsx! {
        div { border: "1px solid black", position: "relative",

            div {
                height: "260px",
                overflow_y: "auto",

                onmounted: move |event| element.set(Some(event.data())),

                for i in 0..100 {
                    div { height: "20px", "Item {i}" }
                }
            }

            div { position: "absolute", top: 0, right: 0,
                input {
                    r#type: "number",
                    min: "0",
                    max: "99",
                    oninput: move |event| async move {
                        if let Some(ul) = element.cloned() {
                            let data = event.data();
                            if let Ok(value) = data.parsed::<f64>() {
                                ul.scroll(
                                    PixelsVector2D::new(0.0, 20.0 * value),
                                    ScrollBehavior::Smooth,
                                )
                                .await
                                .unwrap();
                            }
                        }
                    },
                }
            }
        }
    }
}
