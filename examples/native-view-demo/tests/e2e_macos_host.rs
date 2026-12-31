//! Full-stack macOS Metal E2E harness (`harness = false`) driving a real `lynx-host` window
//! with a dynamic `wasm32` guest and a host-registered `<x-gradient-pad>` custom native view.
//!
//! Verifies end-to-end:
//! 1. `lynx_host::run` + `HostApp::open` + `WindowConfig::with_lynx_view_configurator`
//! 2. Real Metal Clay `SharedImageSink` (`IOSurfaceRef`) acquisition, pixel write/readback, and
//!    `swap_back` presentation (initial blue `#2563EB` gradient -> Wasm `press` -> `invoke("ping")`
//!    -> `pong` -> updated green `#10B981` gradient)
//! 3. Clean teardown of `NativeView` (`on_destroy` + Rust `Drop`) and `retain_until_view_destroyed`
//!    resources strictly after `WindowHandle::close`.
//!
//! Opt-in execution (skipped automatically during plain `cargo test --workspace`):
//! ```bash
//! cargo build -p lynx-native-view-demo --lib --target wasm32-unknown-unknown --release
//! LYNX_RUN_MACOS_E2E=1 cargo test -p lynx-native-view-demo --test e2e_macos_host -- --nocapture
//! ```

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("e2e_macos_host is macOS-only; skipping");
}

#[cfg(target_os = "macos")]
fn main() {
    if std::env::var("LYNX_RUN_MACOS_E2E").as_deref() != Ok("1") {
        eprintln!("skipping e2e_macos_host (set LYNX_RUN_MACOS_E2E=1 to run)");
        return;
    }
    macos_e2e::run();
}

#[cfg(target_os = "macos")]
mod macos_e2e {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use lynx_host::{WindowConfig, WindowHandle};
    use lynx_native_view::{
        MethodReply, MotionEvent, NativeValue, NativeValueMap, NativeView, NativeViewBuilderExt,
        NativeViewContext, NativeViewHandle, NativeViewLayout, SurfaceBufferMode,
    };
    use lynx_native_view_demo::pad::{GradientPadView, PadTelemetry};
    use lynx_wasm::WasmApp;

    struct RetainedSentinel(Arc<AtomicBool>);
    impl Drop for RetainedSentinel {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    struct InspectablePad {
        inner: GradientPadView,
        handle_slot: Arc<Mutex<Option<NativeViewHandle>>>,
        layout_slot: Arc<Mutex<Option<NativeViewLayout>>>,
    }

    impl NativeView for InspectablePad {
        fn is_surface_enabled(&self) -> bool {
            self.inner.is_surface_enabled()
        }
        fn surface_buffer_mode(&self) -> SurfaceBufferMode {
            self.inner.surface_buffer_mode()
        }
        fn on_create(&mut self, ctx: &NativeViewContext) -> bool {
            *self.handle_slot.lock().unwrap() = Some(ctx.handle());
            self.inner.on_create(ctx)
        }
        fn on_attach(&mut self, ctx: &NativeViewContext) {
            self.inner.on_attach(ctx);
        }
        fn on_detach(&mut self, ctx: &NativeViewContext) {
            self.inner.on_detach(ctx);
        }
        fn on_destroy(&mut self, ctx: &NativeViewContext) {
            *self.handle_slot.lock().unwrap() = None;
            self.inner.on_destroy(ctx);
        }
        fn on_layout_changed(&mut self, ctx: &NativeViewContext, layout: NativeViewLayout) {
            *self.layout_slot.lock().unwrap() = Some(layout);
            self.inner.on_layout_changed(ctx, layout);
        }
        fn on_properties_changed(
            &mut self,
            ctx: &NativeViewContext,
            attrs: &NativeValueMap,
            events: &[String],
        ) {
            self.inner.on_properties_changed(ctx, attrs, events);
        }
        fn on_motion_event(&mut self, ctx: &NativeViewContext, event: &MotionEvent) {
            self.inner.on_motion_event(ctx, event);
        }
        fn on_method_invoked(
            &mut self,
            ctx: &NativeViewContext,
            method: &str,
            params: &NativeValueMap,
            reply: MethodReply,
        ) {
            self.inner.on_method_invoked(ctx, method, params, reply);
        }
    }

    pub(super) fn run() {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let repo_root = manifest_dir
            .parent()
            .and_then(Path::parent)
            .expect("repo root");
        let wasm_path =
            repo_root.join("target/wasm32-unknown-unknown/release/lynx_native_view_demo.wasm");
        let wasm_bytes = std::fs::read(&wasm_path).unwrap_or_else(|err| {
            eprintln!(
                "missing wasm guest `{}` (build with `cargo build -p lynx-native-view-demo --lib --target wasm32-unknown-unknown --release`): {err}",
                wasm_path.display()
            );
            std::process::exit(1);
        });

        let telemetry = Arc::new(Mutex::new(PadTelemetry::default()));
        let handle_slot: Arc<Mutex<Option<NativeViewHandle>>> = Arc::new(Mutex::new(None));
        let layout_slot: Arc<Mutex<Option<NativeViewLayout>>> = Arc::new(Mutex::new(None));
        let retained_dropped = Arc::new(AtomicBool::new(false));
        let closed = Arc::new(AtomicBool::new(false));

        let telemetry_cfg = Arc::clone(&telemetry);
        let handle_cfg = Arc::clone(&handle_slot);
        let layout_cfg = Arc::clone(&layout_slot);
        let retained_cfg = Arc::clone(&retained_dropped);
        let closed_cb = Arc::clone(&closed);

        // Hard watchdog so the AppKit runloop can never hang CI.
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(20));
            eprintln!("[e2e_macos_host] timed out after 20s");
            std::process::exit(1);
        });

        lynx_host::run(move |app| {
            let config = WindowConfig::default()
                .with_title("Lynx Native View macOS Metal E2E")
                .with_size(480.0, 400.0)
                .with_focusable(false)
                .with_on_close(move || {
                    closed_cb.store(true, Ordering::SeqCst);
                })
                .with_lynx_view_configurator(move |builder| {
                    builder
                        .retain_until_view_destroyed(RetainedSentinel(Arc::clone(&retained_cfg)));
                    let t = Arc::clone(&telemetry_cfg);
                    let h = Arc::clone(&handle_cfg);
                    let l = Arc::clone(&layout_cfg);
                    builder.register_native_view("x-gradient-pad", move || InspectablePad {
                        inner: GradientPadView::with_telemetry(Some(Arc::clone(&t))),
                        handle_slot: Arc::clone(&h),
                        layout_slot: Arc::clone(&l),
                    })
                });

            let win = match app.open(config, WasmApp::new(wasm_bytes)) {
                Ok(win) => win,
                Err(err) => {
                    eprintln!("[e2e_macos_host] HostApp::open failed: {err}");
                    std::process::exit(1);
                }
            };

            let telemetry_worker = Arc::clone(&telemetry);
            let handle_worker = Arc::clone(&handle_slot);
            let layout_worker = Arc::clone(&layout_slot);
            let retained_worker = Arc::clone(&retained_dropped);
            let closed_worker = Arc::clone(&closed);

            std::thread::spawn(move || {
                if let Err(err) = drive_assertions(
                    &win,
                    &telemetry_worker,
                    &handle_worker,
                    &layout_worker,
                    &retained_worker,
                    &closed_worker,
                ) {
                    eprintln!("[e2e_macos_host] FAILED: {err}");
                    std::process::exit(1);
                }
                eprintln!(
                    "[e2e_macos_host] PASSED (real lynx-host Metal IOSurface + Wasm round-trip + retained teardown verified)"
                );
                std::process::exit(0);
            });
        });
    }

    fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if pred() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        pred()
    }

    fn drive_assertions(
        win: &WindowHandle,
        telemetry: &Arc<Mutex<PadTelemetry>>,
        handle_slot: &Arc<Mutex<Option<NativeViewHandle>>>,
        layout_slot: &Arc<Mutex<Option<NativeViewLayout>>>,
        retained_dropped: &Arc<AtomicBool>,
        closed: &Arc<AtomicBool>,
    ) -> Result<(), String> {
        if !wait_until(Duration::from_secs(5), || {
            let t = telemetry.lock().unwrap();
            t.attached >= 1
                && t.surface_draws >= 1
                && t.last_color.as_deref() == Some("#2563EB")
                && t.last_surface_center_rgb.is_some()
        }) {
            return Err(format!(
                "timed out waiting for initial Wasm mount/draw: {:?}",
                telemetry.lock().unwrap()
            ));
        }

        let layout = layout_slot
            .lock()
            .unwrap()
            .ok_or_else(|| "missing NativeViewLayout".to_owned())?;
        if layout.width <= 0.0 || layout.height <= 0.0 {
            return Err(format!("expected non-zero layout, got {layout:?}"));
        }
        let (r1, g1, b1) = telemetry
            .lock()
            .unwrap()
            .last_surface_center_rgb
            .ok_or_else(|| "missing initial IOSurface center pixel".to_owned())?;
        eprintln!(
            "[e2e_macos_host] frame #1 (blue #2563EB) layout={}x{}@{} IOSurface center RGB=({r1}, {g1}, {b1})",
            layout.width, layout.height, layout.pixel_ratio
        );
        if !(b1 > r1.saturating_add(60) && b1 > g1.saturating_add(40)) {
            return Err(format!(
                "expected blue #2563EB pixel in IOSurface, got RGB=({r1}, {g1}, {b1})"
            ));
        }

        // Trigger the Wasm round-trip: `press` -> Wasm `invoke("ping")` -> `pong` -> `color="#10B981"`.
        {
            let guard = handle_slot.lock().unwrap();
            let nv = guard
                .as_ref()
                .ok_or_else(|| "missing NativeViewHandle".to_owned())?;
            let mut payload = NativeValueMap::new();
            payload.insert("source".to_owned(), NativeValue::from("e2e-roundtrip"));
            nv.trigger_event("press", payload)
                .map_err(|err| format!("trigger_event failed: {err}"))?;
        }

        let initial_draws = telemetry.lock().unwrap().surface_draws;
        if !wait_until(Duration::from_secs(5), || {
            let t = telemetry.lock().unwrap();
            t.last_color.as_deref() == Some("#10B981")
                && t.surface_draws > initial_draws
                && t.last_method.as_deref() == Some("ping")
                && t.last_ping_echo
                    .as_deref()
                    .is_some_and(|s| s.contains("pong"))
                && t.last_press_echo
                    .as_deref()
                    .is_some_and(|s| s.contains("e2e-roundtrip"))
        }) {
            return Err(format!(
                "timed out waiting for Wasm round-trip: {:?}",
                telemetry.lock().unwrap()
            ));
        }

        let (r2, g2, b2) = telemetry
            .lock()
            .unwrap()
            .last_surface_center_rgb
            .ok_or_else(|| "missing updated IOSurface center pixel".to_owned())?;
        eprintln!(
            "[e2e_macos_host] frame #2 (green #10B981) IOSurface center RGB=({r2}, {g2}, {b2})"
        );
        if !(g2 > r2.saturating_add(60) && g2 > b2.saturating_add(15)) {
            return Err(format!(
                "expected green #10B981 pixel in IOSurface after Wasm round-trip, got RGB=({r2}, {g2}, {b2})"
            ));
        }

        if retained_dropped.load(Ordering::SeqCst) {
            return Err("builder-retained resource dropped before window close".to_owned());
        }

        win.close();
        if !wait_until(Duration::from_secs(5), || {
            let t = telemetry.lock().unwrap();
            closed.load(Ordering::SeqCst)
                && retained_dropped.load(Ordering::SeqCst)
                && t.destroyed == 1
                && t.dropped == 1
        }) {
            return Err(format!(
                "timed out waiting for clean teardown (closed={}, retained_dropped={}, telemetry={:?})",
                closed.load(Ordering::SeqCst),
                retained_dropped.load(Ordering::SeqCst),
                telemetry.lock().unwrap()
            ));
        }

        Ok(())
    }
}
