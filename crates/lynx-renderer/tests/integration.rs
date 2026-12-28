use std::cell::Cell;
use std::ffi::c_void;
use std::num::NonZeroU64;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, ThreadId};

use lynx_renderer::mock::MockHost;
use lynx_renderer::{
    Capabilities, Context, Dispatcher, ElementIdentity, ElementPositionInfo, ElementQuery, Error,
    Event, EventPhase, Extension, Handler, ListenerFlags, OwnedValue, Renderer, RendererApi,
    SignId, Status, Value,
};

fn assert_send_sync<T: Send + Sync>() {}

fn noop_handler() -> impl FnMut(&mut Context, Event<'_>) -> Result<(), Error> + 'static {
    |_ctx: &mut Context, _ev: Event<'_>| Ok(())
}

#[test]
fn api_renderer_and_dispatcher_are_send_sync_even_for_not_send_handler() {
    struct LocalHandler(#[allow(dead_code)] Rc<Cell<u32>>);
    impl Handler for LocalHandler {
        fn on_event(&mut self, _: &mut Context, _: Event<'_>) -> Result<(), Error> {
            Ok(())
        }
    }

    assert_send_sync::<RendererApi>();
    assert_send_sync::<Renderer<LocalHandler>>();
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

    let renderer = api
        .create_renderer(host.id(), |ctx, _disp| {
            let root = ctx.root();
            assert_eq!(ctx.parent(root).unwrap(), None);

            let container = ctx.create_element("view").unwrap();
            let a = ctx.create_element("view").unwrap();
            let b = ctx.create_element("view").unwrap();
            let c = ctx.create_element("text").unwrap();
            let txt = ctx.create_raw_text("hello").unwrap();

            ctx.append_child(root, container).unwrap();
            ctx.append_child(container, a).unwrap();
            ctx.append_child(container, c).unwrap();
            ctx.insert_before(c, b).unwrap(); // [a, b, c]
            ctx.append_child(c, txt).unwrap();
            ctx.set_raw_text(txt, "world").unwrap();

            // Topology queries straight from C++ SSOT
            assert_eq!(ctx.parent(container).unwrap(), Some(root));
            assert_eq!(ctx.first_child(container).unwrap(), Some(a));
            assert_eq!(ctx.last_child(container).unwrap(), Some(c));
            assert_eq!(ctx.next_sibling(a).unwrap(), Some(b));
            assert_eq!(ctx.next_sibling(b).unwrap(), Some(c));
            assert_eq!(ctx.next_sibling(c).unwrap(), None);
            assert_eq!(ctx.prev_sibling(c).unwrap(), Some(b));
            assert_eq!(ctx.child_at(container, 1).unwrap(), Some(b));
            assert_eq!(ctx.child_at(container, 9).unwrap(), None);

            // insert_after + atomic move
            let d = ctx.create_element("view").unwrap();
            ctx.insert_after(a, d).unwrap(); // [a, d, b, c]
            assert_eq!(ctx.next_sibling(a).unwrap(), Some(d));
            assert_eq!(ctx.next_sibling(d).unwrap(), Some(b));

            // Move `c` before `a` atomically -> [c, a, d, b]
            ctx.insert_before(a, c).unwrap();
            assert_eq!(ctx.first_child(container).unwrap(), Some(c));
            assert_eq!(ctx.last_child(container).unwrap(), Some(b));

            // Attach listener on descendant, then recursively destroy `container`
            let _l = ctx
                .add_event_listener(c, "tap", ListenerFlags::BUBBLE, 42)
                .unwrap();
            ctx.destroy_node(container).unwrap();

            // Root now empty; destroyed handles are stale
            assert_eq!(ctx.first_child(root).unwrap(), None);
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
            ctx.flush().unwrap();
            Ok(noop_handler())
        })
        .unwrap();

    assert_eq!(host.listener_count(), 0);
    assert_eq!(host.flush_count(), 1);
    assert!(host.snapshot().unwrap().children.is_empty());
    renderer.destroy().unwrap();
}

#[test]
fn typed_attributes_inline_styles_and_stylesheets() {
    let host = MockHost::new();
    let api = MockHost::api();
    let view_slot = Arc::new(Mutex::new(None));
    let view_slot_c = Arc::clone(&view_slot);

    let renderer = api
        .create_renderer(host.id(), move |ctx, _disp| {
            let view = ctx.create_element("view").unwrap();
            *view_slot_c.lock().unwrap() = Some(view);
            ctx.append_child(ctx.root(), view).unwrap();

            ctx.set_attr(view, "id", "hero").unwrap();
            ctx.set_attr(view, "scroll-y", true).unwrap();
            ctx.set_attr(view, "max-lines", 3i32).unwrap();
            ctx.set_attr(view, "ratio", 1.5f64).unwrap();
            ctx.set_attr(view, "raw", &[1u8, 2, 3][..]).unwrap();
            ctx.set_attr(view, "meta", Value::Json(r#"{"k":1}"#))
                .unwrap();
            ctx.set_attr(view, "temp", "gone").unwrap();
            ctx.set_attr(view, "temp", None::<&str>).unwrap(); // removes via Option::None
            ctx.set_attr(view, "temp2", "also-gone").unwrap();
            ctx.remove_attr(view, "temp2").unwrap();

            ctx.set_style(view, "width", "100px").unwrap();
            ctx.set_style(view, "opacity", 0.75f64).unwrap();
            ctx.set_style(view, "z-index", 10).unwrap();
            ctx.reset_style(view, "z-index").unwrap();

            let s1 = ctx
                .add_style_sheet("application/vnd.lynx.css-fragment+v1", &[0xde, 0xad])
                .unwrap();
            let s2 = ctx
                .add_style_sheet("text/css", b".hero { color: red; }")
                .unwrap();
            assert_eq!(
                ctx.add_style_sheet("application/unknown", &[1])
                    .unwrap_err()
                    .status,
                Status::Unsupported
            );
            ctx.remove_style_sheet(s1).unwrap();
            assert_eq!(
                ctx.remove_style_sheet(s1).unwrap_err().status,
                Status::InvalidHandle
            );
            let _ = s2;
            ctx.flush().unwrap();
            Ok(noop_handler())
        })
        .unwrap();

    let view = view_slot.lock().unwrap().unwrap();
    let snap = host.snapshot().unwrap();
    let child = &snap.children[0];
    assert_eq!(child.sign, view);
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
    renderer.destroy().unwrap();
}

#[test]
fn dom_event_propagation_target_phase_and_dynamic_stop() {
    #[derive(Clone)]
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
        fn on_event(&mut self, _ctx: &mut Context, event: Event<'_>) -> Result<(), Error> {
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
    let nodes = Arc::new(Mutex::new(None));
    let nodes_c = Arc::clone(&nodes);

    let renderer = api
        .create_renderer(host.id(), move |ctx, _disp| {
            let parent = ctx.create_element("view")?;
            let child = ctx.create_element("view")?;
            ctx.append_child(ctx.root(), parent)?;
            ctx.append_child(parent, child)?;

            ctx.add_event_listener(parent, "tap", ListenerFlags::CAPTURE, 10)?;
            ctx.add_event_listener(child, "tap", ListenerFlags::BUBBLE, 20)?;
            ctx.add_event_listener(child, "tap", ListenerFlags::BUBBLE, 21)?;
            ctx.add_event_listener(parent, "tap", ListenerFlags::BUBBLE, 30)?;
            *nodes_c.lock().unwrap() = Some((parent, child));
            Ok(App {
                log: Vec::new(),
                stop_child_bubble: false,
                stop_child_immediate: false,
            })
        })
        .unwrap();

    let (parent, child) = nodes.lock().unwrap().unwrap();

    // 1. Full capture -> target (x2) -> bubble
    let report = host.dispatch_dom_event(child, "tap", 1234, "application/json", b"{\"x\":7}");
    assert_eq!(report.deliveries, 4);
    assert!(!report.stopped_propagation);
    renderer
        .post(move |_ctx, app| {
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
            assert_eq!(app.log[0].target, Some(child));
            assert_eq!(app.log[0].current_target, parent);
            assert_eq!(app.log[0].timestamp_ms, 1234);
            assert_eq!(app.log[0].payload, b"{\"x\":7}");
            app.log.clear();
            app.stop_child_bubble = true;
            Ok(())
        })
        .unwrap();
    assert_eq!(host.drain_posted_tasks(), 1);

    // 2. Dynamic stop_propagation: tag 21 still runs on same node, parent bubble (30) is blocked!
    let report = host.dispatch_dom_event(child, "tap", 1235, "application/json", b"{}");
    assert_eq!(report.deliveries, 3);
    assert!(report.stopped_propagation);
    assert!(!report.stopped_immediate);
    renderer
        .post(|_ctx, app| {
            let tags: Vec<_> = app.log.iter().map(|r| r.tag).collect();
            assert_eq!(tags, vec![10, 20, 21]);
            app.log.clear();
            app.stop_child_immediate = true;
            Ok(())
        })
        .unwrap();
    assert_eq!(host.drain_posted_tasks(), 1);

    // 3. Dynamic stop_immediate_propagation: tag 21 AND parent bubble (30) are both blocked!
    let report = host.dispatch_dom_event(child, "tap", 1236, "application/json", b"{}");
    assert_eq!(report.deliveries, 2);
    assert!(report.stopped_immediate);
    renderer
        .post(|_ctx, app| {
            let tags: Vec<_> = app.log.iter().map(|r| r.tag).collect();
            assert_eq!(tags, vec![10, 20]);
            Ok(())
        })
        .unwrap();
    assert_eq!(host.drain_posted_tasks(), 1);

    // 4. Unknown future event kinds are gracefully ignored and return OK.
    assert_eq!(host.dispatch_unknown_event(999), Status::Ok);
    renderer.destroy().unwrap();
}

#[test]
fn invoke_and_async_result_delivery() {
    type InvokeResults = Arc<Mutex<Vec<(u64, Result<Vec<u8>, Status>)>>>;
    struct App {
        results: InvokeResults,
    }

    impl Handler for App {
        fn on_event(&mut self, _: &mut Context, event: Event<'_>) -> Result<(), Error> {
            if let Event::InvokeResult(res) = event {
                self.results.lock().unwrap().push((
                    res.tag.get(),
                    res.result.map(|p| p.bytes.to_vec()).map_err(|e| e.status),
                ));
            }
            Ok(())
        }
    }

    let host = MockHost::new();
    let api = MockHost::api();
    let input_slot = Arc::new(Mutex::new(None));
    let input_slot_c = Arc::clone(&input_slot);
    let results = Arc::new(Mutex::new(Vec::new()));
    let results_c = Arc::clone(&results);

    let renderer = api
        .create_renderer(host.id(), move |ctx, _disp| {
            let input = ctx.create_element("input")?;
            ctx.append_child(ctx.root(), input)?;
            ctx.invoke(input, "focus", Value::Null, None)?;
            ctx.invoke(
                input,
                "boundingClientRect",
                Value::Json(r#"{"relativeTo":"viewport"}"#),
                NonZeroU64::new(77),
            )?;
            *input_slot_c.lock().unwrap() = Some(input);
            Ok(App { results: results_c })
        })
        .unwrap();

    let input = input_slot.lock().unwrap().unwrap();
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

    renderer.destroy().unwrap();
    assert_eq!(
        *results.lock().unwrap(),
        vec![
            (77, Ok(b"{\"w\":320}".to_vec())),
            (88, Err(Status::Unsupported)),
        ]
    );
}

#[test]
fn cross_thread_post_and_cancel_on_destroy_drops_without_leak() {
    struct App {
        label: SignId,
        updates: Rc<Cell<usize>>, // intentionally !Send + !Sync
        shared_updates: Arc<AtomicUsize>,
    }

    impl Handler for App {
        fn on_event(&mut self, _: &mut Context, _: Event<'_>) -> Result<(), Error> {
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
    let shared_updates = Arc::new(AtomicUsize::new(0));
    let shared_updates_c = Arc::clone(&shared_updates);

    let mut renderer = api
        .create_renderer(host.id(), move |ctx, _disp| {
            let text_el = ctx.create_element("text")?;
            let raw = ctx.create_raw_text("loading")?;
            ctx.append_child(ctx.root(), text_el)?;
            ctx.append_child(text_el, raw)?;
            Ok(App {
                label: raw,
                updates: Rc::new(Cell::new(0)),
                shared_updates: shared_updates_c,
            })
        })
        .unwrap();

    // Move `renderer` across a function boundary to verify heap-pinned userdata stability.
    fn move_renderer<H: Handler>(r: Renderer<H>) -> Renderer<H> {
        r
    }
    renderer = move_renderer(renderer);

    // Post from a background thread to mutate both `Context` and `!Send` `App`.
    let dispatcher = renderer.dispatcher();
    let bg = thread::spawn(move || {
        dispatcher
            .post(|ctx, app| {
                ctx.set_raw_text(app.label, "loaded from worker")?;
                let next = app.updates.get() + 1;
                app.updates.set(next);
                app.shared_updates.store(next, Ordering::SeqCst);
                ctx.flush()
            })
            .unwrap();
    });
    bg.join().unwrap();

    assert_eq!(host.drain_posted_tasks(), 1);
    assert_eq!(shared_updates.load(Ordering::SeqCst), 1);
    assert_eq!(
        host.snapshot().unwrap().children[0].children[0]
            .raw_text
            .as_deref(),
        Some("loaded from worker")
    );

    // Queue a second task, then destroy WITHOUT draining -> closure must NOT run, MUST drop!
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

    renderer.destroy().unwrap();
    assert!(!ran.load(Ordering::SeqCst));
    assert!(
        dropped.load(Ordering::SeqCst),
        "cancelled posted closure must be dropped cleanly"
    );

    // Posting after destroy fails immediately and drops the closure cleanly.
    let dropped_after = Arc::new(AtomicBool::new(false));
    let flag2 = DropFlag(Arc::clone(&dropped_after));
    let err = dispatcher2
        .post(move |_, _| {
            let _keep = &flag2;
            Ok(())
        })
        .unwrap_err();
    assert_eq!(err.status, Status::InvalidRenderer);
    assert!(dropped_after.load(Ordering::SeqCst));

    // Re-creating a renderer on the freed host succeeds.
    let recreated = api
        .create_renderer(host.id(), |_ctx, _disp| Ok(noop_handler()))
        .unwrap();
    recreated.destroy().unwrap();
}

#[test]
fn deferred_mount_runs_fifo_and_drops_not_send_handler_on_tasm_thread() {
    struct LocalApp {
        _not_send: Rc<Cell<u32>>,
        label: SignId,
        events: Arc<Mutex<Vec<(&'static str, ThreadId)>>>,
    }

    impl Handler for LocalApp {
        fn on_event(&mut self, _: &mut Context, _: Event<'_>) -> Result<(), Error> {
            Ok(())
        }
    }

    impl Drop for LocalApp {
        fn drop(&mut self) {
            self.events
                .lock()
                .unwrap()
                .push(("drop", thread::current().id()));
        }
    }

    let tasm_tid = thread::current().id();
    let host = MockHost::with_deferred_mount();
    let host_id = host.id();
    let api = MockHost::api();
    let events = Arc::new(Mutex::new(Vec::new()));
    let events_mount = Arc::clone(&events);

    // Call create_renderer AND post AND destroy from a completely different thread (e.g. UI thread),
    // while `LocalApp` is `!Send + !Sync` and must be created, mutated, and dropped strictly on `tasm_tid`.
    let ui_thread = thread::spawn(move || {
        let renderer = api
            .create_renderer(host_id, move |ctx, _disp| {
                events_mount
                    .lock()
                    .unwrap()
                    .push(("mount", thread::current().id()));
                let txt = ctx.create_element("text")?;
                let raw = ctx.create_raw_text("mounted")?;
                ctx.append_child(ctx.root(), txt)?;
                ctx.append_child(txt, raw)?;
                Ok(LocalApp {
                    _not_send: Rc::new(Cell::new(1)),
                    label: raw,
                    events: Arc::clone(&events_mount),
                })
            })
            .unwrap();

        // Queue a post immediately after create_renderer — before on_mount has even run!
        renderer
            .post(|ctx, app| {
                app.events
                    .lock()
                    .unwrap()
                    .push(("post", thread::current().id()));
                ctx.set_raw_text(app.label, "mounted+posted")?;
                ctx.flush()
            })
            .unwrap();

        renderer
    });

    let renderer = ui_thread.join().unwrap();
    // Nothing has run on TASM yet.
    assert!(events.lock().unwrap().is_empty());

    // TASM thread drains mount -> post in FIFO order.
    assert_eq!(host.drain_posted_tasks(), 2);
    assert_eq!(
        host.snapshot().unwrap().children[0].children[0]
            .raw_text
            .as_deref(),
        Some("mounted+posted")
    );

    // Destroy `renderer` from another background thread -> schedules on_unmount onto TASM thread.
    let destroyer = thread::spawn(move || {
        renderer.destroy().unwrap();
    });
    destroyer.join().unwrap();

    // TASM drains deferred unmount -> `LocalApp::drop` runs on `tasm_tid`!
    assert_eq!(host.drain_posted_tasks(), 1);
    let log = events.lock().unwrap();
    assert_eq!(
        *log,
        vec![("mount", tasm_tid), ("post", tasm_tid), ("drop", tasm_tid)]
    );
}

#[test]
fn destroy_before_deferred_mount_cancels_mount_and_tasks_cleanly() {
    struct DropFlag(Arc<AtomicBool>);
    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    let host = MockHost::with_deferred_mount();
    let api = MockHost::api();

    let mount_ran = Arc::new(AtomicBool::new(false));
    let mount_dropped = Arc::new(AtomicBool::new(false));
    let post_ran = Arc::new(AtomicBool::new(false));
    let post_dropped = Arc::new(AtomicBool::new(false));

    let mount_flag = DropFlag(Arc::clone(&mount_dropped));
    let mount_ran_c = Arc::clone(&mount_ran);
    let renderer = api
        .create_renderer(host.id(), move |_ctx, _disp| {
            let _keep = &mount_flag;
            mount_ran_c.store(true, Ordering::SeqCst);
            Ok(noop_handler())
        })
        .unwrap();

    let post_flag = DropFlag(Arc::clone(&post_dropped));
    let post_ran_c = Arc::clone(&post_ran);
    renderer
        .post(move |_ctx, _h| {
            let _keep = &post_flag;
            post_ran_c.store(true, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();

    // Destroy before TASM thread ever drains the mount!
    renderer.destroy().unwrap();
    let _ = host.drain_posted_tasks();

    assert!(!mount_ran.load(Ordering::SeqCst));
    assert!(mount_dropped.load(Ordering::SeqCst));
    assert!(!post_ran.load(Ordering::SeqCst));
    assert!(post_dropped.load(Ordering::SeqCst));

    // Host must be reusable.
    let r2 = api
        .create_renderer(host.id(), |_ctx, _disp| Ok(noop_handler()))
        .unwrap();
    assert_eq!(host.drain_posted_tasks(), 1);
    r2.destroy().unwrap();
    let _ = host.drain_posted_tasks();
}

#[test]
fn mount_error_rolls_back_native_renderer_cleanly() {
    let host = MockHost::new();
    let api = MockHost::api();

    type NoopFn = fn(&mut Context, Event<'_>) -> Result<(), Error>;
    let err = api
        .create_renderer(host.id(), |ctx, _disp| -> Result<NoopFn, Error> {
            let _ = ctx.create_element("view")?;
            Err(Error::new(Status::InvalidArgument, "init aborted"))
        })
        .err()
        .expect("init error should propagate");
    assert_eq!(err.status, Status::InvalidArgument);

    // Host must be free to create a new renderer after failed init rollback.
    let renderer = api
        .create_renderer(host.id(), |_ctx, _disp| Ok(noop_handler()))
        .unwrap();
    renderer.destroy().unwrap();
}

#[test]
fn panic_in_callback_is_contained_and_poisons_renderer() {
    let host = MockHost::new();
    let api = MockHost::api();
    let listener_slot = Arc::new(Mutex::new(None));
    let listener_slot_c = Arc::clone(&listener_slot);

    let renderer = api
        .create_renderer(host.id(), move |ctx, _disp| {
            let btn = ctx.create_element("view")?;
            ctx.append_child(ctx.root(), btn)?;
            let listener = ctx.add_event_listener(btn, "tap", ListenerFlags::BUBBLE, 1)?;
            *listener_slot_c.lock().unwrap() = Some(listener);
            Ok(|_ctx: &mut Context, event: Event<'_>| {
                if matches!(event, Event::Dom(_)) {
                    panic!("boom inside handler");
                }
                Ok(())
            })
        })
        .unwrap();

    let listener = listener_slot.lock().unwrap().unwrap();
    assert_eq!(
        host.dispatch_listener_event(listener, None, "tap", "", &[]),
        Status::Panic
    );
    // Subsequent callback rejects because renderer is poisoned.
    assert_eq!(
        host.dispatch_listener_event(listener, None, "tap", "", &[]),
        Status::HostError
    );
    renderer.destroy().unwrap();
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
    let renderer = api
        .create_renderer(host.id(), |ctx, _disp| {
            let ext = ctx
                .extension::<CounterExt>()
                .expect("extension should resolve");
            ext.0.fetch_add(1, Ordering::SeqCst);
            Ok(noop_handler())
        })
        .unwrap();

    assert_eq!(HITS.load(Ordering::SeqCst), 1);
    renderer.destroy().unwrap();
}

#[test]
fn element_query_extension_reads_live_tree_via_sign_id() {
    let host = MockHost::new();
    let api = MockHost::api();
    assert_send_sync::<ElementQuery>();

    let nodes = Arc::new(Mutex::new(None));
    let nodes_c = Arc::clone(&nodes);

    let renderer = api
        .create_renderer(host.id(), move |ctx, _disp| {
            let root = ctx.root();
            let container = ctx.create_element("view").unwrap();
            let btn = ctx.create_element("text").unwrap();
            let label = ctx.create_raw_text("click").unwrap();

            ctx.set_attr(container, "id", "card").unwrap();
            ctx.set_attr(btn, "id", "submit-btn").unwrap();
            ctx.set_attr(btn, "disabled", false).unwrap();
            ctx.set_attr(btn, "max-lines", 2i32).unwrap();
            ctx.set_attr(btn, "title", "Submit").unwrap();
            ctx.set_attr(btn, "data-role", "primary").unwrap();
            ctx.set_attr(btn, "data-index", 7i64).unwrap();

            ctx.append_child(root, container).unwrap();
            ctx.append_child(container, btn).unwrap();
            ctx.append_child(btn, label).unwrap();
            *nodes_c.lock().unwrap() = Some((container, btn));
            Ok(noop_handler())
        })
        .unwrap();

    let (container, btn) = nodes.lock().unwrap().unwrap();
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
        .post(move |ctx, _h| {
            let query = ctx
                .element_query()
                .expect("lynx.element_query extension must be present");

            assert!(query.is_alive(ctx, ctx.root()).unwrap());
            assert!(query.is_alive(ctx, container).unwrap());
            assert!(query.is_alive(ctx, btn).unwrap());

            assert_eq!(
                query.identity(ctx, btn).unwrap(),
                ElementIdentity {
                    sign: btn,
                    tag: "text".into(),
                    id: "submit-btn".into(),
                }
            );
            assert_eq!(query.children(ctx, ctx.root()).unwrap(), vec![container]);
            assert_eq!(query.children(ctx, container).unwrap(), vec![btn]);
            assert_eq!(
                query.find_by_id(ctx, ctx.root(), "submit-btn").unwrap(),
                Some(btn)
            );
            assert_eq!(query.find_by_id(ctx, ctx.root(), "missing").unwrap(), None);
            assert_eq!(query.position_info(ctx, btn).unwrap(), expected_pos);

            let borrowed_len = query
                .with_attribute(ctx, btn, "title", |v| match v {
                    Value::Str(s) => s.len(),
                    _ => 0,
                })
                .unwrap();
            assert_eq!(borrowed_len, 6);
            assert_eq!(
                query.attribute(ctx, btn, "disabled").unwrap(),
                Some(OwnedValue::Bool(false))
            );
            assert_eq!(
                query.attribute(ctx, btn, "max-lines").unwrap(),
                Some(OwnedValue::I64(2))
            );
            assert_eq!(query.attribute(ctx, btn, "id").unwrap(), None);
            assert_eq!(query.attribute(ctx, btn, "nonexistent").unwrap(), None);

            let attrs_json = query.attributes_json(ctx, btn).unwrap();
            assert!(attrs_json.contains(r#""disabled":false"#));
            assert!(attrs_json.contains(r#""max-lines":2"#));
            assert!(attrs_json.contains(r#""title":"Submit""#));

            let dataset_json = query.dataset_json(ctx, btn).unwrap();
            assert!(dataset_json.contains(r#""role":"primary""#));
            assert!(dataset_json.contains(r#""index":7"#));

            let tree_json = query.to_json(ctx, container).unwrap();
            assert!(tree_json.contains(r#""tagName":"view""#));
            assert!(tree_json.contains(r#""id":"submit-btn""#));
            assert!(tree_json.contains(r#""width":180"#));

            // Destroy `container` -> both container and btn become dead in ElementQuery.
            ctx.destroy_node(container).unwrap();
            assert!(!query.is_alive(ctx, container).unwrap());
            assert!(!query.is_alive(ctx, btn).unwrap());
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
        .unwrap();
    assert_eq!(host.drain_posted_tasks(), 1);
    renderer.destroy().unwrap();
}

#[test]
fn reentrant_native_events_are_queued_and_delivered() {
    struct App {
        host: MockHost,
        node: SignId,
        log: Arc<Mutex<Vec<String>>>,
    }

    impl Handler for App {
        fn on_event(&mut self, _: &mut Context, event: Event<'_>) -> Result<(), Error> {
            if let Event::Dom(dom) = event {
                self.log
                    .lock()
                    .unwrap()
                    .push(format!("{}:{}", dom.name, dom.tag));
                if dom.name == "tap" {
                    // Simulates a native operation emitting a DOM event synchronously while
                    // the outer event callback is still on the stack.
                    let report = self.host.dispatch_dom_event(
                        self.node,
                        "scroll",
                        2,
                        "application/json",
                        b"{\"scrollTop\":42}",
                    );
                    assert_eq!(report.last_status, Status::Ok);
                }
            }
            Ok(())
        }
    }

    let host = MockHost::new();
    let api = MockHost::api();
    let log = Arc::new(Mutex::new(Vec::new()));
    let log_c = Arc::clone(&log);
    let host_c = host.clone();
    let node_slot = Arc::new(Mutex::new(None));
    let node_slot_c = Arc::clone(&node_slot);

    let renderer = api
        .create_renderer(host.id(), move |ctx, _disp| {
            let node = ctx.create_element("view")?;
            ctx.append_child(ctx.root(), node)?;
            ctx.add_event_listener(node, "tap", ListenerFlags::BUBBLE, 7)?;
            ctx.add_event_listener(node, "scroll", ListenerFlags::BUBBLE, 8)?;
            *node_slot_c.lock().unwrap() = Some(node);
            Ok(App {
                host: host_c,
                node,
                log: log_c,
            })
        })
        .unwrap();
    let node = node_slot.lock().unwrap().unwrap();

    // Reentrant during `on_event_trampoline`.
    let report = host.dispatch_dom_event(node, "tap", 1, "application/json", b"{}");
    assert_eq!(report.last_status, Status::Ok);
    assert_eq!(
        *log.lock().unwrap(),
        vec!["tap:7".to_owned(), "scroll:8".to_owned()]
    );

    // Reentrant during `task_trampoline` (e.g. `scroll` emitted by `invoke("scrollTo")`).
    log.lock().unwrap().clear();
    let host_c = host.clone();
    renderer
        .post(move |_ctx, _| {
            let report = host_c.dispatch_dom_event(
                node,
                "scroll",
                3,
                "application/json",
                b"{\"scrollTop\":708}",
            );
            assert_eq!(report.last_status, Status::Ok);
            Ok(())
        })
        .unwrap();
    assert_eq!(host.drain_posted_tasks(), 1);
    assert_eq!(*log.lock().unwrap(), vec!["scroll:8".to_owned()]);

    renderer.destroy().unwrap();
}

mod exported_handlers {
    use lynx_renderer::{Context, Dispatcher, Error, Event, Handler, Status};

    struct StaticBanner;

    impl Handler for StaticBanner {
        fn on_event(&mut self, _ctx: &mut Context, _event: Event<'_>) -> Result<(), Error> {
            Ok(())
        }
    }

    fn mount_banner(
        ctx: &mut Context,
        _dispatcher: Dispatcher<StaticBanner>,
        label: &str,
    ) -> Result<StaticBanner, Error> {
        let text = ctx.create_element("text")?;
        let raw = ctx.create_raw_text(label)?;
        ctx.append_child(text, raw)?;
        ctx.append_child(ctx.root(), text)?;
        ctx.flush()?;
        Ok(StaticBanner)
    }

    lynx_renderer::export_handler!(|ctx, dispatcher| mount_banner(ctx, dispatcher, "default"));
    lynx_renderer::export_handler!(
        mount = test_renderer_custom_mount,
        destroy = test_renderer_custom_destroy,
        |ctx, dispatcher| mount_banner(ctx, dispatcher, "custom")
    );
    lynx_renderer::export_handler!(
        mount = test_renderer_failing_mount,
        destroy = test_renderer_failing_destroy,
        |_ctx, _dispatcher| -> Result<StaticBanner, Error> {
            Err(Error::new(Status::InvalidOperation, "expected mount error"))
        }
    );
}

#[test]
fn export_handler_macro_mounts_and_destroys_native_c_entry_points() {
    let host = MockHost::new();
    let get_api = MockHost::get_api_fn();

    unsafe {
        assert!(exported_handlers::lynx_renderer_mount(0, get_api).is_null());
        exported_handlers::lynx_renderer_destroy(std::ptr::null_mut());
        assert!(exported_handlers::test_renderer_failing_mount(host.id().get(), get_api).is_null());
    }

    let handle = unsafe { exported_handlers::lynx_renderer_mount(host.id().get(), get_api) };
    assert!(!handle.is_null());
    let snap = host.snapshot().unwrap();
    assert_eq!(
        snap.children[0].children[0].raw_text.as_deref(),
        Some("default")
    );
    unsafe { exported_handlers::lynx_renderer_destroy(handle) };

    let host2 = MockHost::new();
    let handle2 =
        unsafe { exported_handlers::test_renderer_custom_mount(host2.id().get(), get_api) };
    assert!(!handle2.is_null());
    let snap2 = host2.snapshot().unwrap();
    assert_eq!(
        snap2.children[0].children[0].raw_text.as_deref(),
        Some("custom")
    );
    unsafe { exported_handlers::test_renderer_custom_destroy(handle2) };
}
