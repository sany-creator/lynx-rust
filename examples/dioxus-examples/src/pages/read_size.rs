//! Migrated from Dioxus `v0.7.10` `examples/08-apis/read_size.rs`.
//!
//! The upstream example attaches a stylesheet via `asset!`. This migration drops that
//! stylesheet (adding only a minimal root style) and keeps the `MountedData::get_client_rect`
//! behavior unchanged.

use std::rc::Rc;

use lynx_dioxus::dioxus_html::geometry::euclid::Rect;
use lynx_dioxus::prelude::*;

use crate::ROOT_STYLE;

#[component]
pub fn App() -> Element {
    let mut div_element = use_signal(|| None as Option<Rc<MountedData>>);
    let mut dimensions = use_signal(Rect::zero);

    let read_dims = move |_| async move {
        let read = div_element.read();
        let client_rect = read.as_ref().map(|el| el.get_client_rect());

        if let Some(client_rect) = client_rect {
            if let Ok(rect) = client_rect.await {
                dimensions.set(rect);
            }
        }
    };

    rsx! {
        div { style: ROOT_STYLE,
            div {
                width: "70%",
                height: "160px",
                background_color: "red",
                onmounted: move |cx| div_element.set(Some(cx.data())),
                "This element is {dimensions():?}"
            }

            button { onclick: read_dims, "Read dimensions" }
        }
    }
}
