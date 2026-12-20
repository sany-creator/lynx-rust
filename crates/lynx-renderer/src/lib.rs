//! Safe, framework-agnostic, zero-shadow-DOM Rust bindings over the Lynx
//! Native Renderer C ABI (`include/lynx_renderer.h`) and its flat `wasm32` guest ABI.

#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(not(target_arch = "wasm32"))]
pub mod mock;
#[cfg(not(target_arch = "wasm32"))]
mod query;
#[cfg(not(target_arch = "wasm32"))]
mod renderer;
mod types;
pub mod wasm_abi;
#[cfg(target_arch = "wasm32")]
mod wasm_guest;

pub use lynx_renderer_sys as sys;
#[cfg(not(target_arch = "wasm32"))]
pub use query::{ElementIdentity, ElementPositionInfo, ElementQuery};
#[cfg(not(target_arch = "wasm32"))]
pub use renderer::{Context, Dispatcher, Handler, Mountable, Renderer, RendererApi};
pub use types::{
    Capabilities, DomEvent, Error, Event, EventPhase, Extension, HostId, InvokeResult,
    ListenerFlags, ListenerId, NodeRelation, OwnedValue, Payload, SignId, Status, StyleSheetId,
    Value,
};
#[cfg(target_arch = "wasm32")]
pub use wasm_guest::{
    __wasm_runtime, Context, Dispatcher, ElementPositionInfo, ElementQuery, Handler,
};
