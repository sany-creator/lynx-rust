use std::sync::{Arc, Mutex};
use std::thread;

use lynx_dioxus::prelude::*;
use lynx_native_renderer::mock::MockHost;
use lynx_native_renderer::{OwnedValue, Renderer, SignId};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn renderer_dioxus_handler_is_send_sync() {
    assert_send_sync::<Renderer<DioxusHandler>>();
}

#[test]
fn rsx_signal_counter_tap_and_inline_style_diff() {
    #[allow(non_snake_case)]
    fn Counter() -> Element {
        let mut count = use_signal(|| 0i64);
        let badge_style = if count() > 0 {
            "background-color: #2563EB; padding-left: 12px;"
        } else {
            "background-color: #64748B;"
        };

        rsx! {
            view {
                id: "root-box",
                style: "display: flex; flex-direction: column;",
                view {
                    id: "badge",
                    style: "{badge_style}",
                    text {
                        id: "label",
                        "Count: {count}"
                    }
                }
                view {
                    id: "btn-inc",
                    ontap: move |_| count += 1,
                    text { "+1" }
                }
                view {
                    id: "btn-dec",
                    ontap: move |_| count -= 1,
                    text { "-1" }
                }
            }
        }
    }

    let host = MockHost::new();
    let api = MockHost::api();
    let renderer = mount(&api, host.id(), Counter).expect("mount Dioxus Counter");

    // Verify initial render & inline styles
    let snap = host.snapshot().unwrap();
    let root_box = &snap.children[0];
    assert_eq!(root_box.tag.as_deref(), Some("view"));
    assert_eq!(
        root_box.styles.get("display"),
        Some(&OwnedValue::Str("flex".into()))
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
    #[allow(non_snake_case)]
    fn ListApp() -> Element {
        let mut items = use_signal(|| vec!["alpha".to_owned(), "beta".to_owned()]);
        let mut show_banner = use_signal(|| false);

        rsx! {
            view {
                id: "wrap",
                if show_banner() {
                    text { id: "banner", "Visible!" }
                }
                view {
                    id: "list",
                    for item in items.read().iter() {
                        text { "{item}" }
                    }
                }
                view {
                    id: "toggle",
                    ontap: move |_| show_banner.toggle(),
                }
                view {
                    id: "push",
                    ontap: move |_| items.write().push("gamma".to_owned()),
                }
                view {
                    id: "pop",
                    ontap: move |_| { items.write().pop(); },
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
        wrap.children[1].children[2].children[0].raw_text.as_deref(),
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
    #[allow(non_snake_case)]
    fn AsyncApp() -> Element {
        let mut status = use_signal_sync(|| "idle".to_owned());

        rsx! {
            view {
                text { id: "status", "{status}" }
                view {
                    id: "go",
                    ontap: move |_| {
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

    // Mount from a non-TASM thread (Model 2)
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
    for _ in 0..50 {
        if host.drain_posted_tasks() > 0 {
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
fn html_tags_onclick_and_bare_text_auto_wrapping() {
    #[allow(non_snake_case)]
    fn HtmlCounter() -> Element {
        let mut count = use_signal(|| 0i64);
        rsx! {
            div {
                id: "page",
                h1 { "Title" }
                div {
                    id: "bare-text-div",
                    "Count: {count}"
                }
                button {
                    id: "inc-btn",
                    onclick: move |_| count += 1,
                    "+ 1"
                }
                img {
                    id: "logo",
                    src: "https://example.com/a.png",
                }
            }
        }
    }

    let host = MockHost::new();
    let api = MockHost::api();
    let renderer = mount(&api, host.id(), HtmlCounter).expect("mount HtmlCounter");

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
    assert_eq!(
        page.children[0].children[0].raw_text.as_deref(),
        Some("Title")
    );
    // div containing bare dynamic text -> auto-wrapped in <text>
    let bare_div = &page.children[1];
    assert_eq!(bare_div.tag.as_deref(), Some("view"));
    assert_eq!(bare_div.children[0].tag.as_deref(), Some("text"));
    assert_eq!(
        bare_div.children[0].children[0].raw_text.as_deref(),
        Some("Count: 0")
    );
    // button -> view, bare "+ 1" -> auto-wrapped in <text>
    let btn = &page.children[2];
    assert_eq!(btn.tag.as_deref(), Some("view"));
    assert_eq!(btn.children[0].tag.as_deref(), Some("text"));
    assert_eq!(btn.children[0].children[0].raw_text.as_deref(), Some("+ 1"));
    // img -> image
    assert_eq!(page.children[3].tag.as_deref(), Some("image"));

    // Find button and dispatch Lynx "tap" -> triggers Dioxus `onclick`!
    let btn_sign = Arc::new(Mutex::new(None));
    let btn_sign_c = Arc::clone(&btn_sign);
    renderer
        .post(move |ctx, _h| {
            let q = ctx.element_query().unwrap();
            *btn_sign_c.lock().unwrap() = q.find_by_id(ctx, ctx.root(), "inc-btn")?;
            Ok(())
        })
        .unwrap();
    host.drain_posted_tasks();
    let btn_sign = btn_sign.lock().unwrap().unwrap();

    host.dispatch_dom_event(btn_sign, "tap", 1, "", &[]);
    let snap = host.snapshot().unwrap();
    assert_eq!(
        snap.children[0].children[1].children[0].children[0]
            .raw_text
            .as_deref(),
        Some("Count: 1")
    );

    renderer.destroy().unwrap();
}
