//! Shared constants for the flat `lynx-renderer` Wasm guest <-> host ABI.

/// Guest <-> host ABI major revision (packed into the high 16 bits of the version word).
///
/// Compatibility rule: hosts accept guests with the **same major version** regardless of minor
/// version, and reject any major-version mismatch. Within one major version, iterations must stay
/// backward compatible: existing import/export names, signatures, and semantics are frozen, and
/// new behavior must be additive (or gated behind an explicit capability/handshake).
pub const ABI_VERSION_MAJOR: u32 = 1;

/// Guest <-> host ABI minor revision (packed into the low 16 bits of the version word).
pub const ABI_VERSION_MINOR: u32 = 0;

/// Packs a `(major, minor)` ABI revision into the single `u32` returned by
/// `lynx_wasm_abi_version()`.
pub const fn encode_abi_version(major: u32, minor: u32) -> u32 {
    (major << 16) | (minor & 0xffff)
}

/// Returns the major revision of a packed ABI version word.
pub const fn abi_version_major(version: u32) -> u32 {
    version >> 16
}

/// Returns the minor revision of a packed ABI version word.
pub const fn abi_version_minor(version: u32) -> u32 {
    version & 0xffff
}

/// Current guest <-> host ABI revision (`major.minor` packed into a `u32`).
///
/// Guests export `lynx_wasm_abi_version()` returning this value; hosts verify major-version
/// compatibility before invoking any other guest export.
pub const ABI_VERSION: u32 = encode_abi_version(ABI_VERSION_MAJOR, ABI_VERSION_MINOR);

/// Wasm import module name providing the flat `lynx-renderer` host primitives.
pub const IMPORT_MODULE: &str = "lynx_renderer";

/// Sentinel `val_tag` instructing `set_attribute` / `set_style` to remove / reset the key.
pub const VALUE_TAG_REMOVE: u32 = u32::MAX;

/// Required host imports: `(import_name, WAMR signature)` in registration order.
///
/// Both the host symbol registration table and guest-side `extern "C"` declarations must be
/// kept in sync with this contract table (verified by tests). Within an `ABI_VERSION_MAJOR`
/// revision this table is frozen except for strictly additive, capability-gated changes;
/// renaming/removing an import or changing its signature requires a major-version bump.
pub const HOST_IMPORTS: &[(&str, &str)] = &[
    ("capabilities", "()I"),
    ("create_element", "(iii)i"),
    ("create_raw_text", "(iii)i"),
    ("set_raw_text", "(iii)i"),
    ("append_child", "(ii)i"),
    ("insert_before", "(ii)i"),
    ("remove_node", "(i)i"),
    ("destroy_node", "(i)i"),
    ("get_related_node", "(iii)i"),
    ("set_attribute", "(iiiiIFii)i"),
    ("set_style", "(iiiiIFii)i"),
    ("add_style_sheet", "(iiiii)i"),
    ("remove_style_sheet", "(i)i"),
    ("add_event_listener", "(iiiiIi)i"),
    ("remove_event_listener", "(i)i"),
    ("invoke", "(iiiiIFiiI)i"),
    ("flush", "()i"),
    ("post", "(I)i"),
    ("has_element_query", "()i"),
    ("query_position_info", "(ii)i"),
];

/// Exported Wasm guest function names.
pub const EXPORT_ABI_VERSION: &str = "lynx_wasm_abi_version";
pub const EXPORT_ALLOC: &str = "lynx_wasm_alloc";
pub const EXPORT_DEALLOC: &str = "lynx_wasm_dealloc";
pub const EXPORT_MOUNT: &str = "lynx_wasm_mount";
pub const EXPORT_ON_DOM_EVENT: &str = "lynx_wasm_on_dom_event";
pub const EXPORT_ON_INVOKE_RESULT: &str = "lynx_wasm_on_invoke_result";
pub const EXPORT_RUN_TASK: &str = "lynx_wasm_run_task";
pub const EXPORT_UNMOUNT: &str = "lynx_wasm_unmount";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_word_round_trips() {
        for (major, minor) in [(0, 0), (1, 0), (1, 7), (42, 65535)] {
            let packed = encode_abi_version(major, minor);
            assert_eq!(abi_version_major(packed), major);
            assert_eq!(abi_version_minor(packed), minor);
        }
    }

    /// Backward-compatibility guard: changing/removing a host import or its signature within
    /// ABI major 1 would break existing guests, so this snapshot must only change together with
    /// an `ABI_VERSION_MAJOR` bump.
    #[test]
    fn v1_host_import_contract_is_frozen() {
        assert_eq!(ABI_VERSION_MAJOR, 1);
        let expected: &[(&str, &str)] = &[
            ("capabilities", "()I"),
            ("create_element", "(iii)i"),
            ("create_raw_text", "(iii)i"),
            ("set_raw_text", "(iii)i"),
            ("append_child", "(ii)i"),
            ("insert_before", "(ii)i"),
            ("remove_node", "(i)i"),
            ("destroy_node", "(i)i"),
            ("get_related_node", "(iii)i"),
            ("set_attribute", "(iiiiIFii)i"),
            ("set_style", "(iiiiIFii)i"),
            ("add_style_sheet", "(iiiii)i"),
            ("remove_style_sheet", "(i)i"),
            ("add_event_listener", "(iiiiIi)i"),
            ("remove_event_listener", "(i)i"),
            ("invoke", "(iiiiIFiiI)i"),
            ("flush", "()i"),
            ("post", "(I)i"),
            ("has_element_query", "()i"),
            ("query_position_info", "(ii)i"),
        ];
        assert_eq!(
            HOST_IMPORTS, expected,
            "host import contract changed within ABI major 1; bump ABI_VERSION_MAJOR or keep the v1 contract frozen"
        );
    }
}
