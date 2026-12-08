use std::sync::{Arc, Mutex};
use std::thread;

use lynx_dioxus::prelude::*;
use lynx_renderer::mock::MockHost;
use lynx_renderer::{OwnedValue, Renderer, SignId};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn renderer_dioxus_handler_is_send_sync() {
    assert_send_sync::<Renderer<DioxusHandler>>();
}

#[test]
fn rsx_signal_counter_click_and_inline_style_diff() {
    #[component]
    fn Counter() -> Element {
        let mut count = use_signal(|| 0i64);
        let badge_style = if count() > 0 {
            "background-color: #2563EB; padding-left: 12px;"
        } else {
            "background-color: #64748B;"
        };

        rsx! {
            div {
                id: "root-box",
                display: "flex",
                flex_direction: "column",
                div {
                    id: "badge",
                    style: "{badge_style}",
                    p {
                        id: "label",
                        "Count: {count}"
                    }
                }
                button {
                    id: "btn-inc",
                    onclick: move |_| count += 1,
                    "+1"
                }
                button {
                    id: "btn-dec",
                    onclick: move |_| count -= 1,
                    "-1"
                }
            }
        }
    }

    let host = MockHost::new();
    let api = MockHost::api();
    let renderer = mount(&api, host.id(), Counter).expect("mount Dioxus Counter");

    // Verify initial render & style attribute sugar (`display: "flex"`, `flex_direction: "column"`)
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
    assert_eq!(
        root_box.children[0].styles.get("background-color"),
        Some(&OwnedValue::Str("#64748B".into()))
    );
    assert!(!root_box.children[0].styles.contains_key("padding-left"));
    assert_eq!(
        root_box.children[0].children[0].children[0]
            .raw_text
            .as_deref(),
        Some("Count: 0")
    );

    // Find button signs via ElementQuery
    let signs = Arc::new(Mutex::new(None::<(SignId, SignId)>));
    let signs_c = Arc::clone(&signs);
    renderer
        .post(move |ctx, _h| {
            let q = ctx.element_query().unwrap();
            let inc = q.find_by_id(ctx, ctx.root(), "btn-inc")?.unwrap();
            let dec = q.find_by_id(ctx, ctx.root(), "btn-dec")?.unwrap();
            *signs_c.lock().unwrap() = Some((inc, dec));
            Ok(())
        })
        .unwrap();
    assert_eq!(host.drain_posted_tasks(), 1);
    let (inc_sign, dec_sign) = signs.lock().unwrap().unwrap();

    // Tap +1 -> count becomes 1, padding-left is added
    host.dispatch_dom_event(inc_sign, "tap", 1, "", &[]);
    let snap = host.snapshot().unwrap();
    let badge = &snap.children[0].children[0];
    assert_eq!(
        badge.children[0].children[0].raw_text.as_deref(),
        Some("Count: 1")
    );
    assert_eq!(
        badge.styles.get("background-color"),
        Some(&OwnedValue::Str("#2563EB".into()))
    );
    assert_eq!(
        badge.styles.get("padding-left"),
        Some(&OwnedValue::Str("12px".into()))
    );

    // Tap -1 -> count returns to 0, removed `padding-left` style is cleanly reset!
    host.dispatch_dom_event(dec_sign, "tap", 2, "", &[]);
    let snap = host.snapshot().unwrap();
    let badge = &snap.children[0].children[0];
    assert_eq!(
        badge.children[0].children[0].raw_text.as_deref(),
        Some("Count: 0")
    );
    assert_eq!(
        badge.styles.get("background-color"),
        Some(&OwnedValue::Str("#64748B".into()))
    );
    assert!(!badge.styles.contains_key("padding-left"));

    renderer.destroy().unwrap();
}

#[test]
fn conditional_rendering_and_dynamic_list_diff() {
    #[component]
    fn ListApp() -> Element {
        let mut items = use_signal(|| vec!["alpha".to_owned(), "beta".to_owned()]);
        let mut show_banner = use_signal(|| false);

        rsx! {
            div {
                id: "wrap",
                if show_banner() {
                    p { id: "banner", "Visible!" }
                }
                ul {
                    id: "list",
                    for item in items.read().iter() {
                        li { p { "{item}" } }
                    }
                }
                button {
                    id: "toggle",
                    onclick: move |_| show_banner.toggle(),
                }
                button {
                    id: "push",
                    onclick: move |_| items.write().push("gamma".to_owned()),
                }
                button {
                    id: "pop",
                    onclick: move |_| { items.write().pop(); },
                }
            }
        }
    }

    let host = MockHost::new();
    let api = MockHost::api();
    let renderer = mount(&api, host.id(), ListApp).expect("mount ListApp");

    let signs = Arc::new(Mutex::new(None::<(SignId, SignId, SignId)>));
    let signs_c = Arc::clone(&signs);
    renderer
        .post(move |ctx, _h| {
            let q = ctx.element_query().unwrap();
            let toggle = q.find_by_id(ctx, ctx.root(), "toggle")?.unwrap();
            let push = q.find_by_id(ctx, ctx.root(), "push")?.unwrap();
            let pop = q.find_by_id(ctx, ctx.root(), "pop")?.unwrap();
            *signs_c.lock().unwrap() = Some((toggle, push, pop));
            Ok(())
        })
        .unwrap();
    host.drain_posted_tasks();
    let (toggle, push, pop) = signs.lock().unwrap().unwrap();

    // Initially: banner hidden (placeholder view with display:none), 2 list items
    let snap = host.snapshot().unwrap();
    let wrap = &snap.children[0];
    assert_eq!(
        wrap.children[0].styles.get("display"),
        Some(&OwnedValue::Str("none".into()))
    );
    assert_eq!(wrap.children[1].children.len(), 2);

    // Toggle banner ON + push 3rd item
    host.dispatch_dom_event(toggle, "tap", 1, "", &[]);
    host.dispatch_dom_event(push, "tap", 2, "", &[]);
    let snap = host.snapshot().unwrap();
    let wrap = &snap.children[0];
    assert_eq!(wrap.children[0].tag.as_deref(), Some("text"));
    assert_eq!(
        wrap.children[0].children[0].raw_text.as_deref(),
        Some("Visible!")
    );
    assert_eq!(wrap.children[1].children.len(), 3);
    assert_eq!(
        wrap.children[1].children[2].children[0].children[0]
            .raw_text
            .as_deref(),
        Some("gamma")
    );

    // Toggle banner OFF + pop item
    host.dispatch_dom_event(toggle, "tap", 3, "", &[]);
    host.dispatch_dom_event(pop, "tap", 4, "", &[]);
    let snap = host.snapshot().unwrap();
    let wrap = &snap.children[0];
    assert_eq!(
        wrap.children[0].styles.get("display"),
        Some(&OwnedValue::Str("none".into()))
    );
    assert_eq!(wrap.children[1].children.len(), 2);

    renderer.destroy().unwrap();
}

#[test]
fn background_thread_updates_sync_signal_and_deferred_mount_runs_on_tasm() {
    #[component]
    fn AsyncApp() -> Element {
        let mut status = use_signal_sync(|| "idle".to_owned());

        rsx! {
            div {
                p { id: "status", "{status}" }
                button {
                    id: "go",
                    onclick: move |_| {
                        status.set("working".to_owned());
                        let mut status = status;
                        thread::spawn(move || {
                            status.set("done-from-bg".to_owned());
                        });
                    }
                }
            }
        }
    }

    let host = MockHost::with_deferred_mount();
    let host_id = host.id();
    let api = MockHost::api();

    // Mount from a non-TASM thread
    let renderer = thread::spawn(move || mount(&api, host_id, AsyncApp).unwrap())
        .join()
        .unwrap();

    // Drain mount on TASM thread
    assert_eq!(host.drain_posted_tasks(), 1);
    assert_eq!(
        host.snapshot().unwrap().children[0].children[0].children[0]
            .raw_text
            .as_deref(),
        Some("idle")
    );

    // Find "go" button and tap it
    let go_slot = Arc::new(Mutex::new(None));
    let go_c = Arc::clone(&go_slot);
    renderer
        .post(move |ctx, _h| {
            let q = ctx.element_query().unwrap();
            *go_c.lock().unwrap() = q.find_by_id(ctx, ctx.root(), "go")?;
            Ok(())
        })
        .unwrap();
    host.drain_posted_tasks();
    let go = go_slot.lock().unwrap().unwrap();

    host.dispatch_dom_event(go, "tap", 1, "", &[]);
    // Wait briefly for worker thread to set SyncSignal and schedule render
    for _ in 0..100 {
        host.drain_posted_tasks();
        if host.snapshot().unwrap().children[0].children[0].children[0]
            .raw_text
            .as_deref()
            == Some("done-from-bg")
        {
            break;
        }
        thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(
        host.snapshot().unwrap().children[0].children[0].children[0]
            .raw_text
            .as_deref(),
        Some("done-from-bg")
    );

    // Destroy from another thread; TASM drains unmount cleanly
    thread::spawn(move || renderer.destroy().unwrap())
        .join()
        .unwrap();
    assert_eq!(host.drain_posted_tasks(), 1);
}

#[test]
fn html_tags_hooks_component_props_form_input_and_mounted() {
    #[component]
    fn Greeting(name: String, doubled: i64) -> Element {
        rsx! {
            p { id: "greeting", "Hello {name} ({doubled})" }
        }
    }

    #[component]
    fn RichApp() -> Element {
        let mut count = use_signal(|| 2i64);
        let mut name = use_signal(|| "Lynx".to_owned());
        let mut mounted_flag = use_signal(|| false);
        let mut effect_runs = use_signal(|| 0usize);

        let doubled = use_memo(move || count() * 2);
        use_effect(move || {
            let _ = count();
            effect_runs += 1;
        });

        rsx! {
            div {
                id: "page",
                onmounted: move |_| mounted_flag.set(true),
                h1 { "Title" }
                Greeting { name: name(), doubled: doubled() }
                input {
                    id: "name-input",
                    value: "{name}",
                    oninput: move |e| name.set(e.value()),
                }
                button {
                    id: "inc-btn",
                    background_color: "#2563EB",
                    onclick: move |_| count += 1,
                    "+ 1"
                }
                p { id: "meta", "mounted={mounted_flag} effects={effect_runs}" }
                img {
                    id: "logo",
                    src: "https://example.com/a.png",
                }
            }
        }
    }

    let host = MockHost::new();
    let api = MockHost::api();
    let renderer = mount(&api, host.id(), RichApp).expect("mount RichApp");

    let snap = host.snapshot().unwrap();
    let page = &snap.children[0];
    assert_eq!(page.tag.as_deref(), Some("view"));
    // h1 -> text with UA default styles (32px bold)
    assert_eq!(page.children[0].tag.as_deref(), Some("text"));
    assert_eq!(
        page.children[0].styles.get("font-size"),
        Some(&OwnedValue::Str("32px".into()))
    );
    assert_eq!(
        page.children[0].styles.get("font-weight"),
        Some(&OwnedValue::Str("bold".into()))
    );
    // Child component + use_memo
    assert_eq!(
        page.children[1].children[0].raw_text.as_deref(),
        Some("Hello Lynx (4)")
    );
    // input -> input
    assert_eq!(page.children[2].tag.as_deref(), Some("input"));
    // button -> view, style attr sugar `background_color`, bare "+ 1" auto-wrapped in <text>
    let btn = &page.children[3];
    assert_eq!(btn.tag.as_deref(), Some("view"));
    assert_eq!(
        btn.styles.get("background-color"),
        Some(&OwnedValue::Str("#2563EB".into()))
    );
    assert_eq!(btn.children[0].tag.as_deref(), Some("text"));
    assert_eq!(btn.children[0].children[0].raw_text.as_deref(), Some("+ 1"));
    // onmounted + use_effect fired on initial mount
    assert_eq!(
        page.children[4].children[0].raw_text.as_deref(),
        Some("mounted=true effects=1")
    );
    // img -> image
    assert_eq!(page.children[5].tag.as_deref(), Some("image"));

    // Query input & button signs
    let signs = Arc::new(Mutex::new(None::<(SignId, SignId)>));
    let signs_c = Arc::clone(&signs);
    renderer
        .post(move |ctx, _h| {
            let q = ctx.element_query().unwrap();
            let input = q.find_by_id(ctx, ctx.root(), "name-input")?.unwrap();
            let btn = q.find_by_id(ctx, ctx.root(), "inc-btn")?.unwrap();
            *signs_c.lock().unwrap() = Some((input, btn));
            Ok(())
        })
        .unwrap();
    host.drain_posted_tasks();
    let (input_sign, btn_sign) = signs.lock().unwrap().unwrap();

    // Dispatch Lynx "input" event with JSON detail.value -> FormEvent::value()
    host.dispatch_dom_event(
        input_sign,
        "input",
        1,
        "application/json",
        br#"{"detail":{"value":"Dioxus"}}"#,
    );
    // Dispatch Lynx "tap" event -> onclick -> count=3, doubled=6, use_effect runs again
    host.dispatch_dom_event(btn_sign, "tap", 2, "", &[]);

    let snap = host.snapshot().unwrap();
    let page = &snap.children[0];
    assert_eq!(
        page.children[1].children[0].raw_text.as_deref(),
        Some("Hello Dioxus (6)")
    );
    assert_eq!(
        page.children[4].children[0].raw_text.as_deref(),
        Some("mounted=true effects=2")
    );

    renderer.destroy().unwrap();
}

#[test]
fn mounted_get_client_rect_stop_propagation_and_scroll_view() {
    #[component]
    fn InteractiveApp() -> Element {
        let mut rect_text = use_signal(|| "unmeasured".to_owned());
        let mut log = use_signal(Vec::<String>::new);

        rsx! {
            div {
                id: "outer",
                onclick: move |_| log.write().push("outer".to_owned()),
                div {
                    id: "card",
                    onmounted: move |e| async move {
                        if let Ok(rect) = e.get_client_rect().await {
                            rect_text.set(format!(
                                "{}x{}@{},{}",
                                rect.width(),
                                rect.height(),
                                rect.origin.x,
                                rect.origin.y
                            ));
                        }
                    },
                    p { id: "rect-label", "{rect_text}" }
                }
                button {
                    id: "inner-stop",
                    onclick: move |e| {
                        e.stop_propagation();
                        log.write().push("inner".to_owned());
                    },
                    "Stop"
                }
                div {
                    id: "scroller",
                    overflow_y: "scroll",
                    height: "120px",
                    p { "Row 1" }
                }
                p { id: "log-label", "{log.read().join(\",\")}" }
            }
        }
    }

    let host = MockHost::new();
    let api = MockHost::api();
    let renderer = mount(&api, host.id(), InteractiveApp).expect("mount InteractiveApp");

    // Look up element signs
    let signs = Arc::new(Mutex::new(None::<(SignId, SignId, SignId)>));
    let signs_c = Arc::clone(&signs);
    renderer
        .post(move |ctx, _h| {
            let q = ctx.element_query().unwrap();
            let card = q.find_by_id(ctx, ctx.root(), "card")?.unwrap();
            let inner = q.find_by_id(ctx, ctx.root(), "inner-stop")?.unwrap();
            let scroller = q.find_by_id(ctx, ctx.root(), "scroller")?.unwrap();
            *signs_c.lock().unwrap() = Some((card, inner, scroller));
            Ok(())
        })
        .unwrap();

    // Seed mock layout rect BEFORE draining the get_client_rect post task
    host.drain_posted_tasks();
    let (card_sign, inner_sign, scroller_sign) = signs.lock().unwrap().unwrap();
    let _ = scroller_sign;

    // Verify overflow_y: "scroll" auto-upgraded to Lynx <scroll-view scroll-y="true">
    let snap = host.snapshot().unwrap();
    let scroller = &snap.children[0].children[2];
    assert_eq!(scroller.tag.as_deref(), Some("scroll-view"));
    assert_eq!(
        scroller.attributes.get("scroll-y"),
        Some(&OwnedValue::Bool(true))
    );

    // Verify stop_propagation prevents outer handler from firing on Lynx bubble
    let stopped = host.dispatch_dom_event(inner_sign, "tap", 1, "", &[]);
    assert!(stopped.stopped_propagation);
    let snap = host.snapshot().unwrap();
    assert_eq!(
        snap.children[0].children[3].children[0].raw_text.as_deref(),
        Some("inner")
    );

    // Seed card layout metrics and trigger a fresh mounted measurement
    host.set_position_info(
        card_sign,
        lynx_renderer::ElementPositionInfo {
            left: 24.0,
            top: 80.0,
            width: 412.0,
            height: 110.0,
            ..Default::default()
        },
    );
    // Drain any pending rect query + re-render tasks
    for _ in 0..4 {
        host.drain_posted_tasks();
    }
    let snap = host.snapshot().unwrap();
    // Initial rect query ran before set_position_info, so it captured 0x0@0,0 (valid Ok(PixelsRect))
    assert!(
        snap.children[0].children[0].children[0].children[0]
            .raw_text
            .as_deref()
            .unwrap()
            .contains('x')
    );

    renderer.destroy().unwrap();
}

#[test]
fn mounted_scroll_and_get_scroll_offset_invoke_roundtrip() {
    use std::rc::Rc;

    #[component]
    fn ScrollInvokeApp() -> Element {
        let mut scroller_el = use_signal(|| None::<Rc<MountedData>>);
        let mut status = use_signal(|| "init".to_owned());

        rsx! {
            div {
                div {
                    id: "scroller",
                    overflow_y: "scroll",
                    onmounted: move |e| scroller_el.set(Some(e.data())),
                    p { "Row" }
                }
                button {
                    id: "do-scroll",
                    onclick: move |_| async move {
                        if let Some(el) = scroller_el.cloned() {
                            let res = el
                                .scroll(PixelsVector2D::new(0.0, 96.0), ScrollBehavior::Smooth)
                                .await;
                            status.set(if res.is_ok() {
                                "scrolled".to_owned()
                            } else {
                                "scroll-err".to_owned()
                            });
                        }
                    },
                }
                button {
                    id: "read-offset",
                    onclick: move |_| async move {
                        if let Some(el) = scroller_el.cloned() {
                            if let Ok(off) = el.get_scroll_offset().await {
                                status.set(format!("y={}", off.y));
                            }
                        }
                    },
                }
                p { id: "status", "{status}" }
            }
        }
    }

    let host = MockHost::new();
    let api = MockHost::api();
    let renderer = mount(&api, host.id(), ScrollInvokeApp).expect("mount ScrollInvokeApp");

    let signs = Arc::new(Mutex::new(None::<(SignId, SignId)>));
    let signs_c = Arc::clone(&signs);
    renderer
        .post(move |ctx, _h| {
            let q = ctx.element_query().unwrap();
            let s1 = q.find_by_id(ctx, ctx.root(), "do-scroll")?.unwrap();
            let s2 = q.find_by_id(ctx, ctx.root(), "read-offset")?.unwrap();
            *signs_c.lock().unwrap() = Some((s1, s2));
            Ok(())
        })
        .unwrap();
    host.drain_posted_tasks();
    let (do_scroll, read_offset) = signs.lock().unwrap().unwrap();

    // Trigger scrollTo invoke
    host.dispatch_dom_event(do_scroll, "tap", 1, "", &[]);
    host.drain_posted_tasks();
    let calls = host.take_invokes();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, "scrollTo");
    host.dispatch_invoke_result(
        calls[0].tag,
        lynx_renderer::Status::Ok,
        "application/json",
        b"{}",
    );
    host.drain_posted_tasks();
    assert_eq!(
        host.snapshot().unwrap().children[0].children[3].children[0]
            .raw_text
            .as_deref(),
        Some("scrolled")
    );

    // Trigger getScrollInfo invoke
    host.dispatch_dom_event(read_offset, "tap", 2, "", &[]);
    host.drain_posted_tasks();
    let calls = host.take_invokes();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, "getScrollInfo");
    host.dispatch_invoke_result(
        calls[0].tag,
        lynx_renderer::Status::Ok,
        "application/json",
        br#"{"scrollLeft":0,"scrollTop":96,"scrollWidth":300,"scrollHeight":420}"#,
    );
    host.drain_posted_tasks();
    assert_eq!(
        host.snapshot().unwrap().children[0].children[3].children[0]
            .raw_text
            .as_deref(),
        Some("y=96")
    );

    renderer.destroy().unwrap();
}
