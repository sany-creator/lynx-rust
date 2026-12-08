//! Lynx element, attribute, and event definitions for Dioxus `rsx!`.

#![allow(non_upper_case_globals)]

/// Payload delivered to Dioxus event handlers (`Event<LynxEventData>`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LynxEventData {
    pub name: String,
    pub content_type: String,
    pub payload: Vec<u8>,
    pub timestamp_ms: i64,
}

impl LynxEventData {
    /// Returns the event payload as UTF-8 text when valid (typically JSON).
    pub fn as_str(&self) -> Option<&str> {
        std::str::from_utf8(&self.payload).ok()
    }
}

pub mod dioxus_elements {
    pub type AttributeDescription = (&'static str, Option<&'static str>, bool);

    pub mod global_attributes {
        use super::AttributeDescription;

        pub const id: AttributeDescription = ("id", None, false);
        pub const class: AttributeDescription = ("class", None, false);
        pub const style: AttributeDescription = ("style", None, false);
        pub const name: AttributeDescription = ("name", None, false);
        pub const flatten: AttributeDescription = ("flatten", None, false);
    }

    pub mod elements {
        pub mod view {
            pub use super::super::global_attributes::*;

            pub const TAG_NAME: &str = "view";
            pub const NAME_SPACE: Option<&str> = None;
        }

        pub mod text {
            use super::super::AttributeDescription;
            pub use super::super::global_attributes::*;

            pub const TAG_NAME: &str = "text";
            pub const NAME_SPACE: Option<&str> = None;
            pub const text_maxline: AttributeDescription = ("text-maxline", None, false);
        }

        pub mod image {
            use super::super::AttributeDescription;
            pub use super::super::global_attributes::*;

            pub const TAG_NAME: &str = "image";
            pub const NAME_SPACE: Option<&str> = None;
            pub const src: AttributeDescription = ("src", None, false);
            pub const mode: AttributeDescription = ("mode", None, false);
            pub const placeholder: AttributeDescription = ("placeholder", None, false);
        }

        pub mod scroll_view {
            use super::super::AttributeDescription;
            pub use super::super::global_attributes::*;

            pub const TAG_NAME: &str = "scroll-view";
            pub const NAME_SPACE: Option<&str> = None;
            pub const scroll_x: AttributeDescription = ("scroll-x", None, false);
            pub const scroll_y: AttributeDescription = ("scroll-y", None, false);
            pub const scroll_orientation: AttributeDescription =
                ("scroll-orientation", None, false);
            pub const bounces: AttributeDescription = ("bounces", None, false);
        }

        pub mod input {
            use super::super::AttributeDescription;
            pub use super::super::global_attributes::*;

            pub const TAG_NAME: &str = "input";
            pub const NAME_SPACE: Option<&str> = None;
            pub const value: AttributeDescription = ("value", None, false);
            pub const placeholder: AttributeDescription = ("placeholder", None, false);
            pub const r#type: AttributeDescription = ("type", None, false);
            pub const disabled: AttributeDescription = ("disabled", None, false);
        }

        // Standard HTML element aliases (mapped to Lynx native elements by the backend).
        macro_rules! define_html_element {
            ($mod_name:ident, $tag:literal) => {
                pub mod $mod_name {
                    pub use super::super::global_attributes::*;

                    pub const TAG_NAME: &str = $tag;
                    pub const NAME_SPACE: Option<&str> = None;
                }
            };
        }

        define_html_element!(div, "div");
        define_html_element!(section, "section");
        define_html_element!(main, "main");
        define_html_element!(header, "header");
        define_html_element!(footer, "footer");
        define_html_element!(nav, "nav");
        define_html_element!(article, "article");
        define_html_element!(aside, "aside");
        define_html_element!(button, "button");
        define_html_element!(ul, "ul");
        define_html_element!(ol, "ol");
        define_html_element!(li, "li");
        define_html_element!(p, "p");
        define_html_element!(span, "span");
        define_html_element!(label, "label");
        define_html_element!(h1, "h1");
        define_html_element!(h2, "h2");
        define_html_element!(h3, "h3");
        define_html_element!(h4, "h4");
        define_html_element!(h5, "h5");
        define_html_element!(h6, "h6");

        pub mod img {
            use super::super::AttributeDescription;
            pub use super::super::global_attributes::*;

            pub const TAG_NAME: &str = "img";
            pub const NAME_SPACE: Option<&str> = None;
            pub const src: AttributeDescription = ("src", None, false);
            pub const alt: AttributeDescription = ("alt", None, false);
        }
    }

    pub mod events {
        use dioxus_core::{Attribute, Event, ListenerCallback, SpawnIfAsync, SuperInto};

        use super::super::LynxEventData;

        macro_rules! define_lynx_event {
            ($fn_name:ident, $attr_name:literal) => {
                pub fn $fn_name<Marker>(
                    event_handler: impl SuperInto<ListenerCallback<LynxEventData>, Marker>,
                ) -> Attribute {
                    let event_handler: ListenerCallback<LynxEventData> = event_handler.super_into();
                    Attribute::new($attr_name, event_handler, None, false)
                }

                pub mod $fn_name {
                    use super::*;

                    pub fn call_with_explicit_closure<Marker, Return>(
                        event_handler: impl FnMut(Event<LynxEventData>) -> Return + 'static,
                    ) -> Attribute
                    where
                        Return: SpawnIfAsync<Marker> + 'static,
                    {
                        super::$fn_name(event_handler)
                    }
                }
            };
        }

        // Lynx native events
        define_lynx_event!(ontap, "ontap");
        define_lynx_event!(onlongpress, "onlongpress");
        define_lynx_event!(ontouchstart, "ontouchstart");
        define_lynx_event!(ontouchmove, "ontouchmove");
        define_lynx_event!(ontouchend, "ontouchend");
        define_lynx_event!(ontouchcancel, "ontouchcancel");
        define_lynx_event!(onscroll, "onscroll");
        define_lynx_event!(oninput, "oninput");
        define_lynx_event!(onfocus, "onfocus");
        define_lynx_event!(onblur, "onblur");

        // Standard HTML event aliases (mapped to Lynx events by the backend)
        define_lynx_event!(onclick, "onclick");
        define_lynx_event!(onmousedown, "onmousedown");
        define_lynx_event!(onmousemove, "onmousemove");
        define_lynx_event!(onmouseup, "onmouseup");
        define_lynx_event!(oncontextmenu, "oncontextmenu");
    }

    pub use elements::{
        article, aside, button, div, footer, h1, h2, h3, h4, h5, h6, header, image, img, input,
        label, li, main, nav, ol, p, scroll_view, section, span, text, ul, view,
    };
}
