//! Framework-agnostic HTML/DSL -> Lynx semantic mappings.

/// Maps HTML / framework element tags onto native Lynx element tags.
///
/// Native Lynx tags (`view`, `text`, `image`, `scroll-view`, `input`, `list`, ...) pass through.
pub fn map_tag_to_lynx(tag: &str) -> &str {
    match tag {
        "div" | "section" | "main" | "header" | "footer" | "nav" | "article" | "aside"
        | "button" | "form" | "ul" | "ol" | "li" | "a" => "view",
        "p" | "span" | "label" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "strong" | "em"
        | "b" | "i" | "code" | "pre" | "small" => "text",
        "img" => "image",
        other => other,
    }
}

/// Typographic UA default styles for semantic HTML text elements (no forced browser margins).
pub fn ua_default_styles(tag: &str) -> &'static [(&'static str, &'static str)] {
    match tag {
        "h1" => &[("font-size", "32px"), ("font-weight", "bold")],
        "h2" => &[("font-size", "24px"), ("font-weight", "bold")],
        "h3" => &[("font-size", "19px"), ("font-weight", "bold")],
        "h4" => &[("font-size", "16px"), ("font-weight", "bold")],
        "h5" => &[("font-size", "13px"), ("font-weight", "bold")],
        "h6" => &[("font-size", "11px"), ("font-weight", "bold")],
        "strong" | "b" => &[("font-weight", "bold")],
        "em" | "i" => &[("font-style", "italic")],
        "small" => &[("font-size", "12px")],
        _ => &[],
    }
}

/// Maps HTML / DSL event names (with or without leading `"on"`) onto native Lynx event names.
pub fn map_event_to_lynx(name: &str) -> &str {
    let bare = name.strip_prefix("on").unwrap_or(name);
    match bare {
        "click" => "tap",
        "pointerdown" => "touchstart",
        "pointermove" => "touchmove",
        "pointerup" => "touchend",
        "pointercancel" => "touchcancel",
        "contextmenu" => "longpress",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_html_tags_and_events() {
        assert_eq!(map_tag_to_lynx("div"), "view");
        assert_eq!(map_tag_to_lynx("p"), "text");
        assert_eq!(map_tag_to_lynx("img"), "image");
        assert_eq!(map_tag_to_lynx("scroll-view"), "scroll-view");
        assert_eq!(map_event_to_lynx("onclick"), "tap");
        assert_eq!(map_event_to_lynx("pointerdown"), "touchstart");
        assert_eq!(map_event_to_lynx("onmousedown"), "mousedown");
        assert_eq!(map_event_to_lynx("onmousemove"), "mousemove");
        assert_eq!(map_event_to_lynx("onmouseup"), "mouseup");
        assert_eq!(map_event_to_lynx("onscroll"), "scroll");
    }

    #[test]
    fn exposes_ua_defaults() {
        assert_eq!(
            ua_default_styles("h1"),
            &[("font-size", "32px"), ("font-weight", "bold")]
        );
        assert!(ua_default_styles("div").is_empty());
    }
}
