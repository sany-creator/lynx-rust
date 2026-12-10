//! Shared constants for the flat `lynx-renderer` Wasm guest <-> host ABI.

/// Wasm import module name providing the flat `lynx-renderer` host primitives.
pub const IMPORT_MODULE: &str = "lynx_renderer";

/// Sentinel `val_tag` instructing `set_attribute` / `set_style` to remove / reset the key.
pub const VALUE_TAG_REMOVE: u32 = u32::MAX;

/// Exported Wasm guest function names.
pub const EXPORT_ALLOC: &str = "lynx_wasm_alloc";
pub const EXPORT_DEALLOC: &str = "lynx_wasm_dealloc";
pub const EXPORT_MOUNT: &str = "lynx_wasm_mount";
pub const EXPORT_ON_DOM_EVENT: &str = "lynx_wasm_on_dom_event";
pub const EXPORT_ON_INVOKE_RESULT: &str = "lynx_wasm_on_invoke_result";
pub const EXPORT_RUN_TASK: &str = "lynx_wasm_run_task";
pub const EXPORT_UNMOUNT: &str = "lynx_wasm_unmount";
