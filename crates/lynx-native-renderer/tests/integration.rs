use std::cell::Cell;
use std::ffi::c_void;
use std::num::NonZeroU64;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;

use lynx_native_renderer::mock::MockHost;
use lynx_native_renderer::{
    Capabilities, Context, Dispatcher, ElementIdentity, ElementPositionInfo, ElementQuery, Error,
    Event, EventPhase, Extension, Handler, ListenerFlags, OwnedValue, Renderer, RendererApi,
    SignId, Status, Value,
};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn api_and_dispatcher_are_send_sync_even_for_not_send_handler() {
    struct LocalHandler(#[allow(dead_code)] Rc<Cell<u32>>);
    impl Handler for LocalHandler {
        fn on_event(&mut self, _: &mut Context<'_>, _: Event<'_>) -> Result<(), Error> {
            Ok(())
        }
    }

    assert_send_sync::<RendererApi>();
    assert_send_sync::<Dispatcher<LocalHandler>>();
}

#[test]
fn tree_topology_ssot_and_recursive_destroy() {
    let host = MockHost::new();
    let api = MockHost::api();
    assert!(
        api.capabilities().contains(
            Capabilities::POST
                .union(Capabilities::INLINE_STYLE)
                .union(Capabilities::INVOKE)
                .union(Capabilities::COMPILED_CSS)
        )
    );

    let mut renderer = api
        .acquire(host.id(), |_ctx: &mut Context<'_>, _ev: Event<'_>| Ok(()))
        .unwrap();

    renderer
        .with(|ctx, _| -> Result<(), Error> {
            let root = ctx.root();
            assert_eq!(ctx.parent(root)?, None);

            let container = ctx.create_element("view")?;
            let a = ctx.create_element("view")?;
            let b = ctx.create_element("view")?;
            let c = ctx.create_element("text")?;
            let txt = ctx.create_raw_text("hello")?;

            ctx.append_child(root, container)?;
            ctx.append_child(container, a)?;
            ctx.append_child(container, c)?;
            ctx.insert_before(c, b)?; // [a, b, c]
            ctx.append_child(c, txt)?;
            ctx.set_raw_text(txt, "world")?;

            // Topology queries straight from C++ SSOT
            assert_eq!(ctx.parent(container)?, Some(root));
            assert_eq!(ctx.first_child(container)?, Some(a));
            assert_eq!(ctx.last_child(container)?, Some(c));
            assert_eq!(ctx.next_sibling(a)?, Some(b));
            assert_eq!(ctx.next_sibling(b)?, Some(c));
            assert_eq!(ctx.next_sibling(c)?, None);
            assert_eq!(ctx.prev_sibling(c)?, Some(b));
            assert_eq!(ctx.child_at(container, 1)?, Some(b));
            assert_eq!(ctx.child_at(container, 9)?, None);

            // insert_after + atomic move
            let d = ctx.create_element("view")?;
            ctx.insert_after(a, d)?; // [a, d, b, c]
            assert_eq!(ctx.next_sibling(a)?, Some(d));
            assert_eq!(ctx.next_sibling(d)?, Some(b));

            // Move `c` before `a` atomically -> [c, a, d, b]
            ctx.insert_before(a, c)?;
            assert_eq!(ctx.first_child(container)?, Some(c));
            assert_eq!(ctx.last_child(container)?, Some(b));

            // Attach listener on descendant, then recursively destroy `container`
            let _l = ctx.add_event_listener(c, "tap", ListenerFlags::BUBBLE, 42)?;
            ctx.destroy_node(container)?;

            // Root now empty; destroyed handles are stale
            assert_eq!(ctx.first_child(root)?, None);
            assert_eq!(
                ctx.parent(container).unwrap_err().status,
                Status::InvalidHandle
            );
            assert_eq!(ctx.parent(c).unwrap_err().status, Status::InvalidHandle);
            assert_eq!(
                ctx.set_raw_text(txt, "stale").unwrap_err().status,
                Status::InvalidHandle
            );
            assert_eq!(
                ctx.destroy_node(root).unwrap_err().status,
                Status::InvalidOperation
            );
            ctx.flush()?;
            Ok(())
        })
        .unwrap()
        .unwrap();

    assert_eq!(host.listener_count(), 0);
    assert_eq!(host.flush_count(), 1);
    assert!(host.snapshot().unwrap().children.is_empty());
}

#[test]
fn typed_attributes_inline_styles_and_stylesheets() {
    let host = MockHost::new();
    let api = MockHost::api();
    let mut renderer = api
        .acquire(host.id(), |_ctx: &mut Context<'_>, _ev: Event<'_>| Ok(()))
        .unwrap();

    let node = renderer
        .with(|ctx, _| -> Result<SignId, Error> {
            let view = ctx.create_element("view")?;
            ctx.append_child(ctx.root(), view)?;

            ctx.set_attr(view, "id", "hero")?;
            ctx.set_attr(view, "scroll-y", true)?;
            ctx.set_attr(view, "max-lines", 3i32)?;
            ctx.set_attr(view, "ratio", 1.5f64)?;
            ctx.set_attr(view, "raw", &[1u8, 2, 3][..])?;
            ctx.set_attr(view, "meta", Value::Json(r#"{"k":1}"#))?;
            ctx.set_attr(view, "temp", "gone")?;
            ctx.set_attr(view, "temp", None::<&str>)?; // removes via Option::None
            ctx.set_attr(view, "temp2", "also-gone")?;
            ctx.remove_attr(view, "temp2")?;

            ctx.set_style(view, "width", "100px")?;
            ctx.set_style(view, "opacity", 0.75f64)?;
            ctx.set_style(view, "z-index", 10)?;
            ctx.reset_style(view, "z-index")?;

            let s1 = ctx.add_style_sheet("application/vnd.lynx.css-fragment+v1", &[0xde, 0xad])?;
            let s2 = ctx.add_style_sheet("text/css", b".hero { color: red; }")?;
            assert_eq!(
                ctx.add_style_sheet("application/unknown", &[1])
                    .unwrap_err()
                    .status,
                Status::Unsupported
            );
            ctx.remove_style_sheet(s1)?;
            assert_eq!(
                ctx.remove_style_sheet(s1).unwrap_err().status,
                Status::InvalidHandle
            );
            let _ = s2;
            ctx.flush()?;
            Ok(view)
        })
        .unwrap()
        .unwrap();

    let snap = host.snapshot().unwrap();
    let child = &snap.children[0];
    assert_eq!(child.sign, node);
    assert_eq!(
        child.attributes.get("id"),
        Some(&OwnedValue::Str("hero".into()))
    );
    assert_eq!(
        child.attributes.get("scroll-y"),
        Some(&OwnedValue::Bool(true))
    );
    assert_eq!(child.attributes.get("max-lines"), Some(&OwnedValue::I64(3)));
    assert_eq!(child.attributes.get("ratio"), Some(&OwnedValue::F64(1.5)));
    assert_eq!(
        child.attributes.get("raw"),
        Some(&OwnedValue::Bytes(vec![1, 2, 3]))
    );
    assert_eq!(
        child.attributes.get("meta"),
        Some(&OwnedValue::Json(r#"{"k":1}"#.into()))
    );
    assert!(!child.attributes.contains_key("temp"));
    assert!(!child.attributes.contains_key("temp2"));
    assert_eq!(
        child.styles.get("width"),
        Some(&OwnedValue::Str("100px".into()))
    );
    assert_eq!(child.styles.get("opacity"), Some(&OwnedValue::F64(0.75)));
    assert!(!child.styles.contains_key("z-index"));

    let sheets = host.style_sheets();
    assert_eq!(sheets.len(), 1);
    assert_eq!(sheets[0].content_type, "text/css");
}

#[test]
fn dom_event_propagation_target_phase_and_dynamic_stop() {
    struct EventRecord {
        tag: u64,
        phase: EventPhase,
        target: Option<SignId>,
        current_target: SignId,
        timestamp_ms: i64,
        payload: Vec<u8>,
    }

    struct App {
        log: Vec<EventRecord>,
        stop_child_bubble: bool,
        stop_child_immediate: bool,
    }

    impl Handler for App {
        fn on_event(&mut self, _ctx: &mut Context<'_>, event: Event<'_>) -> Result<(), Error> {
            if let Event::Dom(mut e) = event {
                self.log.push(EventRecord {
                    tag: e.tag,
                    phase: e.phase,
                    target: e.target,
                    current_target: e.current_target,
                    timestamp_ms: e.timestamp_ms,
                    payload: e.payload.bytes.to_vec(),
                });
                if e.tag == 20 && self.stop_child_immediate {
                    e.stop_immediate_propagation();
                } else if e.tag == 20 && self.stop_child_bubble {
                    e.stop_propagation();
                }
            }
            Ok(())
        }
    }

    let host = MockHost::new();
    let api = MockHost::api();
    let mut renderer = api
        .acquire(
            host.id(),
            App {
                log: Vec::new(),
                stop_child_bubble: false,
                stop_child_immediate: false,
            },
        )
        .unwrap();

    let (parent, child) = renderer
        .with(|ctx, _| -> Result<(SignId, SignId), Error> {
            let parent = ctx.create_element("view")?;
            let child = ctx.create_element("view")?;
            ctx.append_child(ctx.root(), parent)?;
            ctx.append_child(parent, child)?;

            ctx.add_event_listener(parent, "tap", ListenerFlags::CAPTURE, 10)?;
            ctx.add_event_listener(child, "tap", ListenerFlags::BUBBLE, 20)?;
            ctx.add_event_listener(child, "tap", ListenerFlags::BUBBLE, 21)?;
            ctx.add_event_listener(parent, "tap", ListenerFlags::BUBBLE, 30)?;
            Ok((parent, child))
        })
        .unwrap()
        .unwrap();

    // 1. Full capture -> target (x2) -> bubble
    let report = host.dispatch_dom_event(child, "tap", 1234, "application/json", b"{\"x\":7}");
    assert_eq!(report.deliveries, 4);
    assert!(!report.stopped_propagation);
    renderer
        .with(|_, app| {
            let tags: Vec<_> = app.log.iter().map(|r| (r.tag, r.phase)).collect();
            assert_eq!(
                tags,
                vec![
                    (10, EventPhase::Capturing),
                    (20, EventPhase::AtTarget),
                    (21, EventPhase::AtTarget),
                    (30, EventPhase::Bubbling),
                ]
            );
            // Every listener sees the true originating `target == child`, while parent sees `current_target == parent`.
            assert_eq!(app.log[0].target, Some(child));
            assert_eq!(app.log[0].current_target, parent);
            assert_eq!(app.log[0].timestamp_ms, 1234);
            assert_eq!(app.log[0].payload, b"{\"x\":7}");
            app.log.clear();
            app.stop_child_bubble = true;
        })
        .unwrap();

    // 2. Dynamic stop_propagation: tag 21 still runs on same node, parent bubble (30) is blocked!
    let report = host.dispatch_dom_event(child, "tap", 1235, "application/json", b"{}");
    assert_eq!(report.deliveries, 3);
    assert!(report.stopped_propagation);
    assert!(!report.stopped_immediate);
    renderer
        .with(|_, app| {
            let tags: Vec<_> = app.log.iter().map(|r| r.tag).collect();
            assert_eq!(tags, vec![10, 20, 21]);
            app.log.clear();
            app.stop_child_immediate = true;
        })
        .unwrap();

    // 3. Dynamic stop_immediate_propagation: tag 21 AND parent bubble (30) are both blocked!
    let report = host.dispatch_dom_event(child, "tap", 1236, "application/json", b"{}");
    assert_eq!(report.deliveries, 2);
    assert!(report.stopped_immediate);
    renderer
        .with(|_, app| {
            let tags: Vec<_> = app.log.iter().map(|r| r.tag).collect();
            assert_eq!(tags, vec![10, 20]);
        })
        .unwrap();

    // 4. Unknown future event kinds are gracefully ignored and return OK.
    assert_eq!(host.dispatch_unknown_event(999), Status::Ok);
}

#[test]
fn invoke_and_async_result_delivery() {
    struct App {
        results: Vec<(u64, Result<Vec<u8>, Status>)>,
    }

    impl Handler for App {
        fn on_event(&mut self, _: &mut Context<'_>, event: Event<'_>) -> Result<(), Error> {
            if let Event::InvokeResult(res) = event {
                self.results.push((
                    res.tag.get(),
                    res.result.map(|p| p.bytes.to_vec()).map_err(|e| e.status),
                ));
            }
            Ok(())
        }
    }

    let host = MockHost::new();
    let api = MockHost::api();
    let mut renderer = api.acquire(host.id(), App { results: vec![] }).unwrap();

    let input = renderer
        .with(|ctx, _| -> Result<SignId, Error> {
            let input = ctx.create_element("input")?;
            ctx.append_child(ctx.root(), input)?;
            ctx.invoke(input, "focus", Value::Null, None)?;
            ctx.invoke(
                input,
                "boundingClientRect",
                Value::Json(r#"{"relativeTo":"viewport"}"#),
                NonZeroU64::new(77),
            )?;
            Ok(input)
        })
        .unwrap()
        .unwrap();

    let invokes = host.take_invokes();
    assert_eq!(invokes.len(), 2);
    assert_eq!(invokes[0].sign, input);
    assert_eq!(invokes[0].method, "focus");
    assert_eq!(invokes[0].params, None);
    assert_eq!(invokes[0].tag, 0);
    assert_eq!(invokes[1].method, "boundingClientRect");
    assert_eq!(invokes[1].tag, 77);

    assert_eq!(
        host.dispatch_invoke_result(77, Status::Ok, "application/json", b"{\"w\":320}"),
        Status::Ok
    );
    assert_eq!(
        host.dispatch_invoke_result(88, Status::Unsupported, "", &[]),
        Status::Ok
    );

    let app = renderer.release().unwrap();
    assert_eq!(
        app.results,
        vec![
            (77, Ok(b"{\"w\":320}".to_vec())),
            (88, Err(Status::Unsupported)),
        ]
    );
}

#[test]
fn cross_thread_post_and_cancel_on_release_drops_without_leak() {
    struct App {
        label: Option<SignId>,
        updates: Rc<Cell<usize>>, // intentionally !Send + !Sync
    }

    impl Handler for App {
        fn on_event(&mut self, _: &mut Context<'_>, _: Event<'_>) -> Result<(), Error> {
            Ok(())
        }
    }

    struct DropFlag(Arc<AtomicBool>);
    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    let host = MockHost::new();
    let api = MockHost::api();
    let updates = Rc::new(Cell::new(0));
    let mut renderer = api
        .acquire(
            host.id(),
            App {
                label: None,
                updates: Rc::clone(&updates),
            },
        )
        .unwrap();

    // Move `renderer` across a function boundary to verify heap-pinned userdata stability.
    fn move_renderer<H: Handler>(r: Renderer<H>) -> Renderer<H> {
        r
    }
    renderer = move_renderer(renderer);

    renderer
        .with(|ctx, app| -> Result<(), Error> {
            let text_el = ctx.create_element("text")?;
            let raw = ctx.create_raw_text("loading")?;
            ctx.append_child(ctx.root(), text_el)?;
            ctx.append_child(text_el, raw)?;
            app.label = Some(raw);
            Ok(())
        })
        .unwrap()
        .unwrap();

    // Post from a background thread to mutate both `Context` and `!Send` `App`.
    let dispatcher = renderer.dispatcher();
    let bg = thread::spawn(move || {
        dispatcher
            .post(|ctx, app| {
                let raw = app.label.unwrap();
                ctx.set_raw_text(raw, "loaded from worker")?;
                app.updates.set(app.updates.get() + 1);
                ctx.flush()
            })
            .unwrap();
    });
    bg.join().unwrap();

    assert_eq!(host.drain_posted_tasks(), 1);
    assert_eq!(updates.get(), 1);
    assert_eq!(
        host.snapshot().unwrap().children[0].children[0]
            .raw_text
            .as_deref(),
        Some("loaded from worker")
    );

    // Queue a second task, then release WITHOUT draining -> closure must NOT run, MUST drop!
    let ran = Arc::new(AtomicBool::new(false));
    let dropped = Arc::new(AtomicBool::new(false));
    let dispatcher2 = renderer.dispatcher();
    {
        let ran = Arc::clone(&ran);
        let flag = DropFlag(Arc::clone(&dropped));
        dispatcher2
            .post(move |_ctx, _app| {
                let _keep = &flag;
                ran.store(true, Ordering::SeqCst);
                Ok(())
            })
            .unwrap();
    }

    let _app = renderer.release().unwrap();
    assert!(!ran.load(Ordering::SeqCst));
    assert!(
        dropped.load(Ordering::SeqCst),
        "cancelled posted closure must be dropped cleanly"
    );

    // Posting after release fails immediately and drops the closure cleanly.
    let dropped_after = Arc::new(AtomicBool::new(false));
    let flag2 = DropFlag(Arc::clone(&dropped_after));
    let err = dispatcher2
        .post(move |_, _| {
            let _keep = &flag2;
            Ok(())
        })
        .unwrap_err();
    assert_eq!(err.status, Status::InvalidSession);
    assert!(dropped_after.load(Ordering::SeqCst));

    // Re-acquiring the released host succeeds.
    let reacquired = api
        .acquire(host.id(), |_ctx: &mut Context<'_>, _: Event<'_>| Ok(()))
        .unwrap();
    let _ = reacquired.release().unwrap();
}

#[test]
fn panic_in_callback_is_contained_and_poisons_session() {
    let host = MockHost::new();
    let api = MockHost::api();
    let mut renderer = api
        .acquire(host.id(), |_ctx: &mut Context<'_>, event: Event<'_>| {
            if matches!(event, Event::Dom(_)) {
                panic!("boom inside handler");
            }
            Ok(())
        })
        .unwrap();

    let listener = renderer
        .with(|ctx, _| -> Result<_, Error> {
            let btn = ctx.create_element("view")?;
            ctx.append_child(ctx.root(), btn)?;
            ctx.add_event_listener(btn, "tap", ListenerFlags::BUBBLE, 1)
        })
        .unwrap()
        .unwrap();

    assert_eq!(
        host.dispatch_listener_event(listener, None, "tap", "", &[]),
        Status::Panic
    );
    // Subsequent callback and `with` reject because session is poisoned.
    assert_eq!(
        host.dispatch_listener_event(listener, None, "tap", "", &[]),
        Status::HostError
    );
    assert_eq!(
        renderer.with(|_, _| ()).unwrap_err().status,
        Status::HostError
    );
}

#[test]
fn typed_extension_query_works() {
    #[repr(C)]
    struct CounterExtTable {
        version: u32,
        hits: &'static AtomicUsize,
    }

    struct CounterExt(&'static AtomicUsize);

    unsafe impl Extension for CounterExt {
        const NAME: &'static str = "test.counter";
        const MIN_VERSION: u32 = 1;

        unsafe fn from_raw(ptr: *const c_void) -> Option<Self> {
            let table = unsafe { &*ptr.cast::<CounterExtTable>() };
            if table.version >= Self::MIN_VERSION {
                Some(Self(table.hits))
            } else {
                None
            }
        }
    }

    static HITS: AtomicUsize = AtomicUsize::new(0);
    static TABLE: CounterExtTable = CounterExtTable {
        version: 1,
        hits: &HITS,
    };

    let host = MockHost::new();
    unsafe {
        host.register_extension("test.counter", 1, (&TABLE as *const CounterExtTable).cast());
    }

    let api = MockHost::api();
    let mut renderer = api
        .acquire(host.id(), |_ctx: &mut Context<'_>, _: Event<'_>| Ok(()))
        .unwrap();

    renderer
        .with(|ctx, _| {
            let ext = ctx
                .extension::<CounterExt>()
                .expect("extension should resolve");
            ext.0.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();

    assert_eq!(HITS.load(Ordering::SeqCst), 1);
}

#[test]
fn element_query_extension_reads_live_tree_via_sign_id() {
    let host = MockHost::new();
    let api = MockHost::api();
    assert_send_sync::<ElementQuery>();

    let mut renderer = api
        .acquire(host.id(), |_ctx: &mut Context<'_>, _: Event<'_>| Ok(()))
        .unwrap();

    let (container, btn) = renderer
        .with(|ctx, _| -> Result<(SignId, SignId), Error> {
            let root = ctx.root();
            let container = ctx.create_element("view")?;
            let btn = ctx.create_element("text")?;
            let label = ctx.create_raw_text("click")?;

            ctx.set_attr(container, "id", "card")?;
            ctx.set_attr(btn, "id", "submit-btn")?;
            ctx.set_attr(btn, "disabled", false)?;
            ctx.set_attr(btn, "max-lines", 2i32)?;
            ctx.set_attr(btn, "title", "Submit")?;
            ctx.set_attr(btn, "data-role", "primary")?;
            ctx.set_attr(btn, "data-index", 7i64)?;

            ctx.append_child(root, container)?;
            ctx.append_child(container, btn)?;
            ctx.append_child(btn, label)?;
            Ok((container, btn))
        })
        .unwrap()
        .unwrap();

    let expected_pos = ElementPositionInfo {
        left: 12.0,
        top: 24.0,
        width: 180.0,
        height: 44.0,
        padding_left: 8.0,
        padding_top: 4.0,
        padding_right: 8.0,
        padding_bottom: 4.0,
        margin_left: 2.0,
        margin_top: 6.0,
        margin_right: 2.0,
        margin_bottom: 6.0,
        border_left_width: 1.0,
        border_top_width: 1.0,
        border_right_width: 1.0,
        border_bottom_width: 1.0,
    };
    assert!(host.set_position_info(btn, expected_pos));

    renderer
        .with(|ctx, _| -> Result<(), Error> {
            let query = ctx
                .element_query()
                .expect("lynx.element_query extension must be present");

            assert!(query.is_alive(ctx, ctx.root())?);
            assert!(query.is_alive(ctx, container)?);
            assert!(query.is_alive(ctx, btn)?);

            assert_eq!(
                query.identity(ctx, btn)?,
                ElementIdentity {
                    sign: btn,
                    tag: "text".into(),
                    id: "submit-btn".into(),
                }
            );
            assert_eq!(query.children(ctx, ctx.root())?, vec![container]);
            assert_eq!(query.children(ctx, container)?, vec![btn]);
            assert_eq!(query.find_by_id(ctx, ctx.root(), "submit-btn")?, Some(btn));
            assert_eq!(query.find_by_id(ctx, ctx.root(), "missing")?, None);
            assert_eq!(query.position_info(ctx, btn)?, expected_pos);

            // Zero-copy & owned attribute reads
            let borrowed_len = query.with_attribute(ctx, btn, "title", |v| match v {
                Value::Str(s) => s.len(),
                _ => 0,
            })?;
            assert_eq!(borrowed_len, 6);
            assert_eq!(
                query.attribute(ctx, btn, "disabled")?,
                Some(OwnedValue::Bool(false))
            );
            assert_eq!(
                query.attribute(ctx, btn, "max-lines")?,
                Some(OwnedValue::I64(2))
            );
            // `id` is not exposed in attributes (matches LynxElementQuery::GetAttribute)
            assert_eq!(query.attribute(ctx, btn, "id")?, None);
            assert_eq!(query.attribute(ctx, btn, "nonexistent")?, None);

            let attrs_json = query.attributes_json(ctx, btn)?;
            assert!(attrs_json.contains(r#""disabled":false"#));
            assert!(attrs_json.contains(r#""max-lines":2"#));
            assert!(attrs_json.contains(r#""title":"Submit""#));

            let dataset_json = query.dataset_json(ctx, btn)?;
            assert!(dataset_json.contains(r#""role":"primary""#));
            assert!(dataset_json.contains(r#""index":7"#));

            let tree_json = query.to_json(ctx, container)?;
            assert!(tree_json.contains(r#""tagName":"view""#));
            assert!(tree_json.contains(r#""id":"submit-btn""#));
            assert!(tree_json.contains(r#""width":180"#));

            // Destroy `container` -> both container and btn become dead in ElementQuery.
            ctx.destroy_node(container)?;
            assert!(!query.is_alive(ctx, container)?);
            assert!(!query.is_alive(ctx, btn)?);
            assert_eq!(
                query.identity(ctx, btn).unwrap_err().status,
                Status::InvalidHandle
            );
            assert_eq!(
                query.position_info(ctx, btn).unwrap_err().status,
                Status::InvalidHandle
            );
            Ok(())
        })
        .unwrap()
        .unwrap();
}
