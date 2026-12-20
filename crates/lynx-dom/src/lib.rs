//! Framework-agnostic DOM bridge between declarative UI DSLs (Dioxus, Yew, ...) and
//! [`lynx_renderer`].
//!
//! This crate owns everything that is *not* specific to a UI framework:
//! - HTML/DSL tag -> Lynx element tag mapping, UA default styles, and event name mapping;
//! - [`DomBridge`], the consolidated per-renderer bookkeeping (node mapping, styles,
//!   text-container/raw-text wrapping relations, event listener routing, pending `mounted`).
//!
//! Framework runtime crates (`lynx-dioxus`, `lynx-yew`, ...) only translate their own
//! mutation/event types to calls on [`DomBridge`] and `lynx_renderer::Context`.

#![forbid(unsafe_code)]

mod mapping;
mod state;

pub use mapping::{map_event_to_lynx, map_tag_to_lynx, ua_default_styles};
pub use state::{DomBridge, ListenerBinding, NodeKey};
