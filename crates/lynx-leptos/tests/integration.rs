use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use lynx_leptos::{ev, html::*, prelude::*};
use lynx_renderer::mock::MockHost;
use lynx_renderer::{OwnedValue, Renderer, SignId};

fn assert_send_sync<T: Send + Sync>() {}

fn find_id(host: &MockHost, renderer: &Renderer<LeptosHandler>, id: &'static str) -> SignId {
    let slot = Arc::new(Mutex::new(None::<SignId>));
    let slot_c = Arc::clone(&slot);
    renderer
        .post(move |ctx, _h| {
            let q = ctx.element_query().expect("element_query");
            *slot_c.lock().unwrap() = q.find_by_id(ctx, ctx.root(), id)?;
            Ok(())
        })
        .unwrap();
    assert_eq!(host.drain_posted_tasks(), 1);
    slot.lock()
        .unwrap()
        .unwrap_or_else(|| panic!("missing element id `{id}`"))
}

#[test]
fn renderer_leptos_handler_is_send_sync() {
    assert_send_sync::<Renderer<LeptosHandler>>();
}

#[test]
fn counter_fine_grained_text_style_and_class_updates() {
    let host = MockHost::new();
    let api = MockHost::api();

    let renderer = mount(&api, host.id(), || {
        let (count, set_count) = signal(0_i64);
        let double = Memo::new(move |_| count.get() * 2);

        div()
            .id("root-box")
            .style(("display", "flex"))
            .style(("flex-direction", "column"))
            .child((
                div()
                    .id("badge")
                    .class("card")
                    .class(("positive", move || count.get() > 0))
                    .style(move || {
                        if count.get() > 0 {
                            "background-color: #2563EB; padding-left: 12px;"
                        } else {
                            "background-color: #64748B;"
                        }
                    })
                    .child((
                        p().id("label").child(("Count: ", count)),
                        p().id("double").child(("Double: ", double)),
                    )),
                button()
                    .id("btn-inc")
                    .on(ev::click, move |_| set_count.update(|n| *n += 1))
                    .child("+1"),
                button()
                    .id("btn-dec")
                    .disabled(move || count.get() == 0)
                    .on(ev::click, move |_| set_count.update(|n| *n -= 1))
                    .child("-1"),
            ))
    })
    .expect("mount Leptos counter");

    let snap = host.snapshot().unwrap();
    let root_box = &snap.children[0];
    assert_eq!(root_box.tag.as_deref(), Some("view"));
    assert_eq!(
        root_box.styles.get("display"),
        Some(&OwnedValue::Str("flex".into()))
    );
    assert_eq!(
        root_box.styles.get("flex-direction"),
        Some(&OwnedValue::Str("column".into()))
    );

    let badge = &root_box.children[0];
    assert_eq!(
        badge.attributes.get("class"),
        Some(&OwnedValue::Str("card".into()))
    );
    assert_eq!(
        badge.styles.get("background-color"),
        Some(&OwnedValue::Str("#64748B".into()))
    );
    assert!(!badge.styles.contains_key("padding-left"));
    assert_eq!(
        badge.children[0].children[0].raw_text.as_deref(),
        Some("Count: ")
    );
    assert_eq!(badge.children[0].children[1].raw_text.as_deref(), Some("0"));
    assert_eq!(badge.children[1].children[1].raw_text.as_deref(), Some("0"));

    // Record the initial SignIds of the reactive raw-text nodes to prove in-place updates.
    let count_text_sign = badge.children[0].children[1].sign;
    let double_text_sign = badge.children[1].children[1].sign;

    let inc_sign = find_id(&host, &renderer, "btn-inc");
    let dec_sign = find_id(&host, &renderer, "btn-dec");

    // Click +1: count -> 1, double -> 2, class -> "card positive", padding-left added.
    host.dispatch_dom_event(inc_sign, "tap", 1, "", &[]);
    let snap = host.snapshot().unwrap();
    let badge = &snap.children[0].children[0];
    assert_eq!(badge.children[0].children[1].sign, count_text_sign);
    assert_eq!(badge.children[1].children[1].sign, double_text_sign);
    assert_eq!(badge.children[0].children[1].raw_text.as_deref(), Some("1"));
    assert_eq!(badge.children[1].children[1].raw_text.as_deref(), Some("2"));
    assert_eq!(
        badge.attributes.get("class"),
        Some(&OwnedValue::Str("card positive".into()))
    );
    assert_eq!(
        badge.styles.get("background-color"),
        Some(&OwnedValue::Str("#2563EB".into()))
    );
    assert_eq!(
        badge.styles.get("padding-left"),
        Some(&OwnedValue::Str("12px".into()))
    );
    assert_eq!(
        snap.children[0].children[2].attributes.get("disabled"),
        Some(&OwnedValue::Bool(false))
    );

    // Click -1: count -> 0, padding-left reset, positive class removed, disabled -> true.
    host.dispatch_dom_event(dec_sign, "tap", 2, "", &[]);
    let snap = host.snapshot().unwrap();
    let badge = &snap.children[0].children[0];
    assert_eq!(badge.children[0].children[1].sign, count_text_sign);
    assert_eq!(badge.children[0].children[1].raw_text.as_deref(), Some("0"));
    assert_eq!(badge.children[1].children[1].raw_text.as_deref(), Some("0"));
    assert_eq!(
        badge.attributes.get("class"),
        Some(&OwnedValue::Str("card".into()))
    );
    assert_eq!(
        badge.styles.get("background-color"),
        Some(&OwnedValue::Str("#64748B".into()))
    );
    assert!(!badge.styles.contains_key("padding-left"));
    assert_eq!(
        snap.children[0].children[2].attributes.get("disabled"),
        Some(&OwnedValue::Bool(true))
    );

    renderer.destroy().unwrap();
}

#[test]
fn conditional_show_option_either_and_anyview_run_cleanups() {
    let cleanups = Arc::new(AtomicUsize::new(0));
    let cleanups_c = Arc::clone(&cleanups);
    let show_builds = Arc::new(AtomicUsize::new(0));
    let show_builds_c = Arc::clone(&show_builds);

    let host = MockHost::new();
    let api = MockHost::api();

    let renderer = mount(&api, host.id(), move || {
        let (count, set_count) = signal(0_i32);
        let (mode, set_mode) = signal(0_u8);

        div().child((
            // `show` memoizes `count > 0`, so 1 -> 2 must NOT rebuild the branch!
            show(
                move || count.get() > 0,
                move || {
                    show_builds_c.fetch_add(1, Ordering::SeqCst);
                    let c = Arc::clone(&cleanups_c);
                    Owner::on_cleanup(move || {
                        c.fetch_add(1, Ordering::SeqCst);
                    });
                    p().id("pos-banner").child("Positive")
                },
                || p().id("zero-banner").child("Non-positive"),
            ),
            // Option conditional
            move || (count.get() >= 2).then(|| p().id("opt-tip").child("At least 2")),
            // Multi-branch match with `.into_any()`
            move || match mode.get() {
                0 => p().id("mode-text").child("Mode A").into_any(),
                1 => div().id("mode-box").child(p().child("Mode B")).into_any(),
                _ => span().id("mode-span").child("Mode C").into_any(),
            },
            button()
                .id("inc")
                .on(ev::click, move |_| set_count.update(|n| *n += 1))
                .child("+"),
            button()
                .id("reset")
                .on(ev::click, move |_| set_count.set(0))
                .child("0"),
            button()
                .id("next-mode")
                .on(ev::click, move |_| set_mode.update(|m| *m = (*m + 1) % 3))
                .child("mode"),
        ))
    })
    .unwrap();

    let inc = find_id(&host, &renderer, "inc");
    let reset = find_id(&host, &renderer, "reset");
    let next_mode = find_id(&host, &renderer, "next-mode");

    assert_eq!(show_builds.load(Ordering::SeqCst), 0);
    assert_eq!(cleanups.load(Ordering::SeqCst), 0);
    let _ = find_id(&host, &renderer, "zero-banner");
    let _ = find_id(&host, &renderer, "mode-text");

    // 0 -> 1: `show` flips to true (1 build), Option still None.
    host.dispatch_dom_event(inc, "tap", 1, "", &[]);
    assert_eq!(show_builds.load(Ordering::SeqCst), 1);
    let banner_sign = find_id(&host, &renderer, "pos-banner");

    // 1 -> 2: `show` stays true (still 1 build, same SignId!), Option becomes Some.
    host.dispatch_dom_event(inc, "tap", 2, "", &[]);
    assert_eq!(show_builds.load(Ordering::SeqCst), 1);
    assert_eq!(find_id(&host, &renderer, "pos-banner"), banner_sign);
    let _ = find_id(&host, &renderer, "opt-tip");

    // Reset to 0: `show` flips back to false -> old branch Owner cleanup runs!
    host.dispatch_dom_event(reset, "tap", 3, "", &[]);
    assert_eq!(cleanups.load(Ordering::SeqCst), 1);
    let _ = find_id(&host, &renderer, "zero-banner");

    // Switch AnyView branches: p -> div -> span
    host.dispatch_dom_event(next_mode, "tap", 4, "", &[]);
    let _ = find_id(&host, &renderer, "mode-box");
    host.dispatch_dom_event(next_mode, "tap", 5, "", &[]);
    let _ = find_id(&host, &renderer, "mode-span");

    renderer.destroy().unwrap();
}

#[test]
fn keyed_for_each_reuses_signs_reorders_and_cleans_up_removed_rows() {
    #[derive(Clone, Debug)]
    struct Row {
        id: u32,
        label: &'static str,
    }

    let cleaned = Arc::new(Mutex::new(Vec::<u32>::new()));
    let cleaned_c = Arc::clone(&cleaned);
    let host = MockHost::new();
    let api = MockHost::api();

    let renderer = mount(&api, host.id(), move || {
        let (rows, set_rows) = signal(vec![
            Row { id: 1, label: "A" },
            Row { id: 2, label: "B" },
            Row { id: 3, label: "C" },
        ]);

        div().child((
            ul().id("list").child(for_each(
                move || rows.get(),
                |row| row.id,
                move |row| {
                    let cleaned_item = Arc::clone(&cleaned_c);
                    let row_id = row.id;
                    Owner::on_cleanup(move || {
                        cleaned_item.lock().unwrap().push(row_id);
                    });
                    li().id(format!("row-{}", row.id))
                        .child(p().child(row.label))
                },
            )),
            button()
                .id("reverse-drop-2")
                .on(ev::click, move |_| {
                    set_rows.set(vec![
                        Row { id: 3, label: "C" },
                        Row { id: 4, label: "D" },
                        Row { id: 1, label: "A" },
                    ]);
                })
                .child("reorder"),
        ))
    })
    .unwrap();

    let sign_1 = find_id(&host, &renderer, "row-1");
    let sign_3 = find_id(&host, &renderer, "row-3");
    let reorder_btn = find_id(&host, &renderer, "reverse-drop-2");

    host.dispatch_dom_event(reorder_btn, "tap", 1, "", &[]);

    // Row 2 was cleaned up; rows 1 and 3 kept their exact SignIds!
    assert_eq!(*cleaned.lock().unwrap(), vec![2]);
    assert_eq!(find_id(&host, &renderer, "row-1"), sign_1);
    assert_eq!(find_id(&host, &renderer, "row-3"), sign_3);
    let sign_4 = find_id(&host, &renderer, "row-4");

    // Verify rendered order inside `#list` is [row-3, row-4, row-1] (followed by hidden anchor).
    let snap = host.snapshot().unwrap();
    let list_node = &snap.children[0].children[0];
    let visible_signs: Vec<SignId> = list_node
        .children
        .iter()
        .filter(|n| n.styles.get("display") != Some(&OwnedValue::Str("none".into())))
        .map(|n| n.sign)
        .collect();
    assert_eq!(visible_signs, vec![sign_3, sign_4, sign_1]);

    renderer.destroy().unwrap();
    let mut all_cleaned = cleaned.lock().unwrap().clone();
    all_cleaned.sort();
    assert_eq!(all_cleaned, vec![1, 2, 3, 4]);
}

#[test]
fn context_input_value_stop_propagation_and_bridge_post() {
    let host = MockHost::new();
    let api = MockHost::api();
    let outer_clicks = Arc::new(AtomicUsize::new(0));
    let outer_clicks_c = Arc::clone(&outer_clicks);
    let bridge_slot = Arc::new(Mutex::new(None::<LynxBridge>));
    let bridge_slot_c = Arc::clone(&bridge_slot);

    let renderer = mount_with_options(
        &api,
        host.id(),
        move || {
            let prefix = use_context::<String>().unwrap_or_default();
            let bridge = use_lynx_bridge();
            *bridge_slot_c.lock().unwrap() = Some(bridge);
            let (text, set_text) = signal(format!("{prefix}init"));
            let text_for_post = set_text;
            provide_context(text_for_post);

            div()
                .id("outer")
                .on(ev::click, move |_| {
                    outer_clicks_c.fetch_add(1, Ordering::SeqCst);
                })
                .child((
                    p().id("out").child(text),
                    input()
                        .id("field")
                        .on(ev::input, move |e| set_text.set(event_target_value(&e))),
                    button()
                        .id("inner-stop")
                        .on(ev::click, move |e| {
                            e.stop_propagation();
                            set_text.set("stopped".to_owned());
                        })
                        .child("stop"),
                ))
        },
        MountOptions::default().with_context("ctx:".to_owned()),
    )
    .unwrap();

    let snap = host.snapshot().unwrap();
    assert_eq!(
        snap.children[0].children[0].children[0].raw_text.as_deref(),
        Some("ctx:init")
    );

    // Input JSON payload -> `event_target_value(&e)` updates reactive text.
    let field = find_id(&host, &renderer, "field");
    host.dispatch_dom_event(
        field,
        "input",
        1,
        "application/json",
        br#"{"detail":{"value":"hello lynx"}}"#,
    );
    let snap = host.snapshot().unwrap();
    assert_eq!(
        snap.children[0].children[0].children[0].raw_text.as_deref(),
        Some("hello lynx")
    );

    // Click inner button with `stop_propagation()` -> outer handler must NOT fire.
    let inner = find_id(&host, &renderer, "inner-stop");
    host.dispatch_dom_event(inner, "tap", 2, "", &[]);
    assert_eq!(outer_clicks.load(Ordering::SeqCst), 0);
    let snap = host.snapshot().unwrap();
    assert_eq!(
        snap.children[0].children[0].children[0].raw_text.as_deref(),
        Some("stopped")
    );

    // Background thread hops onto TASM thread via `LynxBridge::post`.
    let bridge = bridge_slot.lock().unwrap().clone().unwrap();
    bridge
        .post(|| {
            let setter = use_context::<WriteSignal<String>>().expect("setter in root owner");
            setter.set("from-bridge".to_owned());
        })
        .unwrap();
    assert_eq!(host.drain_posted_tasks(), 1);
    let snap = host.snapshot().unwrap();
    assert_eq!(
        snap.children[0].children[0].children[0].raw_text.as_deref(),
        Some("from-bridge")
    );

    renderer.destroy().unwrap();
}

mod exported_apps {
    use lynx_leptos::{html::*, prelude::*};

    fn exported_root() -> impl IntoView {
        let prefix = use_context::<String>().unwrap_or_else(|| "default:".to_owned());
        p().child(format!("{prefix}ready"))
    }

    fn custom_options() -> MountOptions {
        MountOptions::default()
            .with_css(".card { color: #111; }")
            .with_context("custom:".to_owned())
    }

    lynx_leptos::export!(exported_root);
    lynx_leptos::export!(
        exported_root,
        options = custom_options(),
        mount = test_leptos_custom_mount,
        destroy = test_leptos_custom_destroy
    );
}

#[test]
fn export_macro_mounts_and_destroys_native_c_entry_points() {
    let host = MockHost::new();
    let get_api = MockHost::get_api_fn();

    // Null host token returns null; null destroy handle is a safe no-op.
    unsafe {
        assert!(exported_apps::lynx_leptos_mount(0, get_api).is_null());
        exported_apps::lynx_leptos_destroy(std::ptr::null_mut());
    }

    let handle = unsafe { exported_apps::lynx_leptos_mount(host.id().get(), get_api) };
    assert!(!handle.is_null());
    let snap = host.snapshot().unwrap();
    assert_eq!(
        snap.children[0].children[0].raw_text.as_deref(),
        Some("default:ready")
    );
    unsafe { exported_apps::lynx_leptos_destroy(handle) };

    let host2 = MockHost::new();
    let handle2 = unsafe { exported_apps::test_leptos_custom_mount(host2.id().get(), get_api) };
    assert!(!handle2.is_null());
    assert_eq!(host2.style_sheets().len(), 1);
    let snap2 = host2.snapshot().unwrap();
    assert_eq!(
        snap2.children[0].children[0].raw_text.as_deref(),
        Some("custom:ready")
    );
    unsafe { exported_apps::test_leptos_custom_destroy(handle2) };
}
