//! Smoke test: every migrated page mounts on an in-memory `MockHost`.

use lynx_dioxus::prelude::Element;
use lynx_dioxus_examples::pages;
use lynx_renderer::mock::MockHost;

fn assert_mounts(name: &str, page: fn() -> Element) {
    let host = MockHost::new();
    let api = MockHost::api();
    let renderer = lynx_dioxus::mount(&api, host.id(), page)
        .unwrap_or_else(|err| panic!("{name} failed to mount: {err}"));
    assert!(
        host.snapshot().is_some(),
        "{name} did not produce a renderer tree"
    );
    renderer
        .destroy()
        .unwrap_or_else(|err| panic!("{name} failed to destroy: {err}"));
}

#[test]
fn all_migrated_pages_mount() {
    type Page = fn() -> Element;
    let pages: [(&str, Page); 11] = [
        ("lists", pages::lists::App),
        ("nested_listeners", pages::nested_listeners::App),
        ("event_handler_prop", pages::event_handler_prop::App),
        ("use_effect", pages::use_effect::App),
        ("custom_hook", pages::custom_hook::App),
        ("lifting_state", pages::lifting_state::App),
        ("read_signal", pages::read_signal::App),
        ("struct_signal", pages::struct_signal::App),
        ("inline_styles", pages::inline_styles::App),
        ("read_size", pages::read_size::App),
        ("scroll_to_offset", pages::scroll_to_offset::App),
    ];

    for (name, page) in pages {
        assert_mounts(name, page);
    }
}
