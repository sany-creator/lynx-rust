//! Safe, framework-agnostic, zero-shadow-DOM Rust bindings over the Lynx
//! Native Renderer C ABI (`include/lynx_renderer.h`).

#![deny(unsafe_op_in_unsafe_fn)]

pub mod mock;
mod query;
mod renderer;
mod types;

pub use lynx_native_renderer_sys as sys;
pub use query::{ElementIdentity, ElementPositionInfo, ElementQuery};
pub use renderer::{Context, Dispatcher, Handler, ReleaseError, Renderer, RendererApi};
pub use types::{
    Capabilities, DomEvent, Error, Event, EventPhase, Extension, HostId, InvokeResult,
    ListenerFlags, ListenerId, NodeRelation, OwnedValue, Payload, SignId, Status, StyleSheetId,
    Value,
};
