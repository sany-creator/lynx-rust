//! Event descriptors and runtime event payload for `lynx-leptos`.
//!
//! Mirrors Leptos 0.8's `leptos::ev` unit-struct descriptor pattern so callers write
//! `.on(ev::click, move |_| ...)` identically to upstream Leptos builder syntax.

use std::cell::Cell;
use std::rc::Rc;

/// Event descriptor passed to [`crate::html::Element::on`].
pub trait EventDescriptor: Copy + 'static {
    /// Framework / HTML event name (mapped to Lynx via `lynx_dom::map_event_to_lynx`).
    const NAME: &'static str;
}

/// DOM event payload delivered to `.on(ev::..., |ev| ...)` callbacks.
#[derive(Clone, Debug)]
pub struct LynxEvent {
    name: String,
    content_type: String,
    payload: Vec<u8>,
    timestamp_ms: i64,
    propagation_stopped: Rc<Cell<bool>>,
}

impl LynxEvent {
    pub(crate) fn new(
        name: String,
        content_type: String,
        payload: Vec<u8>,
        timestamp_ms: i64,
    ) -> (Self, Rc<Cell<bool>>) {
        let propagation_stopped = Rc::new(Cell::new(false));
        (
            Self {
                name,
                content_type,
                payload,
                timestamp_ms,
                propagation_stopped: Rc::clone(&propagation_stopped),
            },
            propagation_stopped,
        )
    }

    /// Native Lynx event name (e.g. `"tap"`, `"input"`, `"scroll"`).
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Payload MIME / content type reported by the host (e.g. `"application/json"`).
    pub fn content_type(&self) -> &str {
        &self.content_type
    }

    /// Raw payload bytes.
    pub fn payload_bytes(&self) -> &[u8] {
        &self.payload
    }

    /// Payload interpreted as UTF-8, if valid.
    pub fn payload_str(&self) -> Option<&str> {
        std::str::from_utf8(&self.payload).ok()
    }

    /// Event timestamp in milliseconds.
    pub fn timestamp_ms(&self) -> i64 {
        self.timestamp_ms
    }

    /// Extracts the string `value` from a Lynx JSON event payload (`detail.value` or top-level `value`),
    /// falling back to raw UTF-8 text when the payload is plain text.
    pub fn value(&self) -> Option<String> {
        if self.payload.is_empty() {
            return None;
        }
        if let Ok(json) = serde_json::from_slice::<serde_json::Value>(&self.payload)
            && let Some(v) = json
                .get("detail")
                .and_then(|d| d.get("value"))
                .or_else(|| json.get("value"))
        {
            return match v {
                serde_json::Value::String(s) => Some(s.clone()),
                serde_json::Value::Null => None,
                other => Some(other.to_string()),
            };
        }
        if !self.content_type.contains("json") {
            return self.payload_str().map(str::to_owned);
        }
        None
    }

    /// Stops this event from bubbling to ancestor Lynx nodes.
    pub fn stop_propagation(&self) {
        self.propagation_stopped.set(true);
    }

    /// Returns true if [`Self::stop_propagation`] was called.
    pub fn is_propagation_stopped(&self) -> bool {
        self.propagation_stopped.get()
    }
}

/// Convenience helper matching Leptos's `event_target_value(&ev)` naming for input/change events.
pub fn event_target_value(ev: &LynxEvent) -> String {
    ev.value().unwrap_or_default()
}

macro_rules! define_events {
    ($(($ident:ident, $name:literal)),* $(,)?) => {
        $(
            #[allow(non_camel_case_types)]
            #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
            pub struct $ident;

            impl EventDescriptor for $ident {
                const NAME: &'static str = $name;
            }
        )*
    };
}

define_events!(
    (click, "click"),
    (tap, "tap"),
    (input, "input"),
    (change, "change"),
    (focus, "focus"),
    (blur, "blur"),
    (scroll, "scroll"),
    (keydown, "keydown"),
    (keyup, "keyup"),
    (mousedown, "mousedown"),
    (mousemove, "mousemove"),
    (mouseup, "mouseup"),
    (touchstart, "touchstart"),
    (touchmove, "touchmove"),
    (touchend, "touchend"),
    (touchcancel, "touchcancel"),
    (pointerdown, "pointerdown"),
    (pointermove, "pointermove"),
    (pointerup, "pointerup"),
    (pointercancel, "pointercancel"),
    (contextmenu, "contextmenu"),
    (longpress, "longpress"),
);
