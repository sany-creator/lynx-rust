//! Zero-DSL pure-Rust demo driving Lynx directly via `lynx-native-renderer`.
//!
//! Demonstrates:
//! - Direct Fiber tree construction (`SignId`, `set_style`, `set_attr`, `flush`)
//! - DOM event listeners (`tap`) with zero shadow DOM
//! - Cross-thread state updates via `Dispatcher::post` from a background `std::thread`
//! - Read-only layout & identity inspection via the `"lynx.element_query"` v1 extension

use std::thread;
use std::time::Duration;

use lynx_native_renderer::{
    Context, Dispatcher, Error, Event, Handler, HostId, ListenerFlags, Renderer, RendererApi,
    SignId,
};

const TAG_DEC: u64 = 1;
const TAG_INC: u64 = 2;
const TAG_RESET: u64 = 3;
const TAG_ASYNC_INC: u64 = 4;
const TAG_INSPECT: u64 = 5;

/// Pure-Rust application state (no DSL, no VDOM, no shadow tree).
pub struct DemoApp {
    count: i64,
    async_pending: bool,
    count_text: SignId,
    status_text: SignId,
    query_text: SignId,
    dispatcher: Dispatcher<Self>,
}

impl DemoApp {
    fn update_count_label(&self, ctx: &mut Context) -> Result<(), Error> {
        ctx.set_raw_text(self.count_text, &format!("Count: {}", self.count))
    }

    fn set_status(&self, ctx: &mut Context, msg: &str) -> Result<(), Error> {
        ctx.set_raw_text(self.status_text, msg)
    }

    fn set_query_output(&self, ctx: &mut Context, msg: &str) -> Result<(), Error> {
        ctx.set_raw_text(self.query_text, msg)
    }

    fn inspect_layout(&self, ctx: &mut Context) -> Result<(), Error> {
        let Some(query) = ctx.element_query() else {
            return self.set_query_output(ctx, "ElementQuery extension unavailable");
        };
        let card = query.find_by_id(ctx, ctx.root(), "counter-card")?;
        let Some(card_sign) = card else {
            return self.set_query_output(ctx, "counter-card not found");
        };
        let ident = query.identity(ctx, card_sign)?;
        let pos = query.position_info(ctx, card_sign)?;
        let children = query.children(ctx, card_sign)?;
        let summary = format!(
            "sign={} <{}#{}> box=({:.0},{:.0} {:.0}x{:.0}) children={}",
            ident.sign,
            ident.tag,
            ident.id,
            pos.left,
            pos.top,
            pos.width,
            pos.height,
            children.len()
        );
        self.set_query_output(ctx, &summary)
    }
}

impl Handler for DemoApp {
    fn on_event(&mut self, ctx: &mut Context, event: Event<'_>) -> Result<(), Error> {
        let Event::Dom(ev) = event else {
            return Ok(());
        };
        match ev.tag {
            TAG_DEC => {
                self.count -= 1;
                self.update_count_label(ctx)?;
                self.set_status(ctx, "Tapped -1 on UI thread")?;
                ctx.flush()?;
            }
            TAG_INC => {
                self.count += 1;
                self.update_count_label(ctx)?;
                self.set_status(ctx, "Tapped +1 on UI thread")?;
                ctx.flush()?;
            }
            TAG_RESET => {
                self.count = 0;
                self.update_count_label(ctx)?;
                self.set_status(ctx, "Reset counter to 0")?;
                ctx.flush()?;
            }
            TAG_ASYNC_INC => {
                if self.async_pending {
                    return Ok(());
                }
                self.async_pending = true;
                self.set_status(ctx, "Background thread working (300ms)...")?;
                ctx.flush()?;

                let dispatcher = self.dispatcher.clone();
                thread::spawn(move || {
                    thread::sleep(Duration::from_millis(300));
                    let _ = dispatcher.post(|ctx, app| {
                        app.async_pending = false;
                        app.count += 1;
                        app.update_count_label(ctx)?;
                        app.set_status(ctx, "Updated +1 via Dispatcher::post (bg thread)")?;
                        ctx.flush()
                    });
                });
            }
            TAG_INSPECT => {
                self.inspect_layout(ctx)?;
                self.set_status(ctx, "Queried live ElementManager via ElementQuery")?;
                ctx.flush()?;
            }
            _ => {}
        }
        Ok(())
    }
}

fn create_text_node(
    ctx: &mut Context,
    parent: SignId,
    content: &str,
    font_size: &str,
    color: &str,
    bold: bool,
) -> Result<(SignId, SignId), Error> {
    let text = ctx.create_element("text")?;
    let raw = ctx.create_raw_text(content)?;
    ctx.set_style(text, "font-size", font_size)?;
    ctx.set_style(text, "color", color)?;
    if bold {
        ctx.set_style(text, "font-weight", "bold")?;
    }
    ctx.append_child(text, raw)?;
    ctx.append_child(parent, text)?;
    Ok((text, raw))
}

fn create_button(
    ctx: &mut Context,
    parent: SignId,
    id: &str,
    label: &str,
    bg_color: &str,
    text_color: &str,
    tag: u64,
) -> Result<SignId, Error> {
    let btn = ctx.create_element("view")?;
    ctx.set_attr(btn, "id", id)?;
    ctx.set_style(btn, "background-color", bg_color)?;
    ctx.set_style(btn, "border-radius", "12px")?;
    ctx.set_style(btn, "padding-left", "18px")?;
    ctx.set_style(btn, "padding-right", "18px")?;
    ctx.set_style(btn, "padding-top", "12px")?;
    ctx.set_style(btn, "padding-bottom", "12px")?;
    ctx.set_style(btn, "justify-content", "center")?;
    ctx.set_style(btn, "align-items", "center")?;

    let _ = create_text_node(ctx, btn, label, "16px", text_color, true)?;
    ctx.add_event_listener(btn, "tap", ListenerFlags::BUBBLE, tag)?;
    ctx.append_child(parent, btn)?;
    Ok(btn)
}

/// Mounts the pure-Rust zero-DSL demo onto any `RendererApi` + `HostId`.
pub fn mount_demo(api: &RendererApi, host: HostId) -> Result<Renderer<DemoApp>, Error> {
    api.create_renderer(host, |ctx, dispatcher| {
        let root = ctx.root();
        ctx.set_style(root, "display", "flex")?;
        ctx.set_style(root, "flex-direction", "column")?;
        ctx.set_style(root, "width", "100%")?;
        ctx.set_style(root, "height", "100%")?;
        ctx.set_style(root, "background-color", "#F5F2EA")?;
        ctx.set_style(root, "padding-left", "24px")?;
        ctx.set_style(root, "padding-right", "24px")?;
        ctx.set_style(root, "padding-top", "64px")?;
        ctx.set_style(root, "padding-bottom", "24px")?;

        // Header
        let (_, _) = create_text_node(ctx, root, "Lynx Native Renderer", "26px", "#18222F", true)?;
        let (subtitle, _) = create_text_node(
            ctx,
            root,
            "Pure Rust · Zero DSL · SignId + ElementQuery",
            "14px",
            "#5B6472",
            false,
        )?;
        ctx.set_style(subtitle, "margin-top", "6px")?;
        ctx.set_style(subtitle, "margin-bottom", "24px")?;

        // Counter card
        let card = ctx.create_element("view")?;
        ctx.set_attr(card, "id", "counter-card")?;
        ctx.set_attr(card, "data-demo", "pure-rust")?;
        ctx.set_style(card, "display", "flex")?;
        ctx.set_style(card, "flex-direction", "column")?;
        ctx.set_style(card, "background-color", "#FFFFFF")?;
        ctx.set_style(card, "border-radius", "16px")?;
        ctx.set_style(card, "padding-left", "20px")?;
        ctx.set_style(card, "padding-right", "20px")?;
        ctx.set_style(card, "padding-top", "24px")?;
        ctx.set_style(card, "padding-bottom", "24px")?;
        ctx.set_style(card, "margin-bottom", "20px")?;
        ctx.append_child(root, card)?;

        let (_, count_text) = create_text_node(ctx, card, "Count: 0", "36px", "#0F172A", true)?;

        let (status_el, status_text) = create_text_node(
            ctx,
            card,
            "Ready — tap buttons below",
            "14px",
            "#475569",
            false,
        )?;
        ctx.set_style(status_el, "margin-top", "10px")?;

        // Primary action row: -1 / +1 / Reset
        let row = ctx.create_element("view")?;
        ctx.set_style(row, "display", "flex")?;
        ctx.set_style(row, "flex-direction", "row")?;
        ctx.set_style(row, "margin-bottom", "14px")?;
        ctx.append_child(root, row)?;

        let dec_btn = create_button(ctx, row, "btn-dec", "- 1", "#E2E8F0", "#0F172A", TAG_DEC)?;
        ctx.set_style(dec_btn, "margin-right", "12px")?;
        let inc_btn = create_button(ctx, row, "btn-inc", "+ 1", "#2563EB", "#FFFFFF", TAG_INC)?;
        ctx.set_style(inc_btn, "margin-right", "12px")?;
        let _reset_btn = create_button(
            ctx,
            row,
            "btn-reset",
            "Reset",
            "#F1F5F9",
            "#334155",
            TAG_RESET,
        )?;

        // Async post button
        let async_btn = create_button(
            ctx,
            root,
            "btn-async",
            "Async +1 (bg thread -> post)",
            "#0D9488",
            "#FFFFFF",
            TAG_ASYNC_INC,
        )?;
        ctx.set_style(async_btn, "margin-bottom", "12px")?;

        // ElementQuery inspect button
        let inspect_btn = create_button(
            ctx,
            root,
            "btn-inspect",
            "Inspect Layout (ElementQuery)",
            "#4F46E5",
            "#FFFFFF",
            TAG_INSPECT,
        )?;
        ctx.set_style(inspect_btn, "margin-bottom", "16px")?;

        // ElementQuery result panel
        let panel = ctx.create_element("view")?;
        ctx.set_style(panel, "background-color", "#1E293B")?;
        ctx.set_style(panel, "border-radius", "12px")?;
        ctx.set_style(panel, "padding-left", "16px")?;
        ctx.set_style(panel, "padding-right", "16px")?;
        ctx.set_style(panel, "padding-top", "14px")?;
        ctx.set_style(panel, "padding-bottom", "14px")?;
        ctx.append_child(root, panel)?;

        let (_, query_text) = create_text_node(
            ctx,
            panel,
            "Tap 'Inspect Layout' to query live ElementManager",
            "13px",
            "#E2E8F0",
            false,
        )?;

        ctx.flush()?;

        Ok(DemoApp {
            count: 0,
            async_pending: false,
            count_text,
            status_text,
            query_text,
            dispatcher,
        })
    })
}

#[cfg(target_os = "android")]
mod android_jni {
    use std::ffi::{CStr, c_char, c_int, c_void};

    use lynx_native_renderer::{HostId, Renderer, RendererApi, sys};

    use crate::{DemoApp, mount_demo};

    const RTLD_DEFAULT: *mut c_void = std::ptr::null_mut();
    const RTLD_NOW: c_int = 0x2;
    const RTLD_NOLOAD: c_int = 0x4;
    const ANDROID_LOG_INFO: c_int = 4;
    const ANDROID_LOG_ERROR: c_int = 6;

    #[link(name = "dl")]
    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn dlclose(handle: *mut c_void) -> c_int;
    }

    #[link(name = "log")]
    unsafe extern "C" {
        fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
    }

    fn log_msg(prio: c_int, msg: &str) {
        let mut buf = msg.as_bytes().to_vec();
        buf.push(0);
        let tag = c"LynxNativeDemo";
        unsafe {
            __android_log_write(prio, tag.as_ptr(), buf.as_ptr().cast());
        }
    }

    fn resolve_get_api() -> Option<sys::LynxRendererGetApiFn> {
        let sym_name = c"lynx_renderer_get_api";
        let mut sym = unsafe { dlsym(RTLD_DEFAULT, sym_name.as_ptr()) };
        if sym.is_null() {
            for lib in [c"liblynx.so", c"liblynx_native_renderer.so"] {
                let handle = unsafe { dlopen(lib.as_ptr(), RTLD_NOW | RTLD_NOLOAD) };
                if handle.is_null() {
                    continue;
                }
                sym = unsafe { dlsym(handle, sym_name.as_ptr()) };
                unsafe { dlclose(handle) };
                if !sym.is_null() {
                    break;
                }
            }
        }
        if sym.is_null() {
            return None;
        }
        // SAFETY: `lynx_renderer_get_api` matches `sys::LynxRendererGetApiFn`.
        Some(unsafe { std::mem::transmute::<*mut c_void, sys::LynxRendererGetApiFn>(sym) })
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn Java_com_yew_lynx_example_NativeDemoHost_nativeMount(
        _env: *mut c_void,
        _class: *mut c_void,
        host_token: i64,
    ) -> i64 {
        let Some(host) = HostId::new(host_token as u64) else {
            log_msg(ANDROID_LOG_ERROR, "nativeMount: zero host token");
            return 0;
        };
        let Some(get_api) = resolve_get_api() else {
            log_msg(
                ANDROID_LOG_ERROR,
                "nativeMount: lynx_renderer_get_api symbol not found",
            );
            return 0;
        };
        let api = match unsafe { RendererApi::from_get_api(get_api) } {
            Ok(api) => api,
            Err(err) => {
                log_msg(ANDROID_LOG_ERROR, &format!("from_get_api failed: {err}"));
                return 0;
            }
        };
        match mount_demo(&api, host) {
            Ok(renderer) => {
                log_msg(ANDROID_LOG_INFO, "Mounted pure-Rust zero-DSL demo");
                Box::into_raw(Box::new(renderer)) as usize as i64
            }
            Err(err) => {
                log_msg(ANDROID_LOG_ERROR, &format!("mount_demo failed: {err}"));
                0
            }
        }
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn Java_com_yew_lynx_example_NativeDemoHost_nativeDestroy(
        _env: *mut c_void,
        _class: *mut c_void,
        renderer_ptr: i64,
    ) {
        if renderer_ptr == 0 {
            return;
        }
        let ptr = renderer_ptr as usize as *mut Renderer<DemoApp>;
        // SAFETY: `renderer_ptr` came from `Box::into_raw` in `nativeMount`.
        let renderer = unsafe { Box::from_raw(ptr) };
        match renderer.destroy() {
            Ok(_) => log_msg(ANDROID_LOG_INFO, "Destroyed pure-Rust zero-DSL demo"),
            Err(err) => log_msg(ANDROID_LOG_ERROR, &format!("destroy failed: {err}")),
        }
    }

    #[allow(dead_code)]
    fn _keep_cstr_import(_: &CStr) {}
}

#[cfg(not(target_os = "android"))]
mod desktop_ffi {
    use std::ffi::c_void;

    use lynx_native_renderer::{HostId, Renderer, RendererApi, sys};

    use crate::{DemoApp, mount_demo};

    /// Mounts the pure-Rust zero-DSL demo on a desktop (macOS/Windows/Linux) Clay host.
    ///
    /// # Safety
    ///
    /// `get_api` must obey the `include/lynx_renderer.h` contract.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn lynx_native_demo_mount(
        host_token: u64,
        get_api: sys::LynxRendererGetApiFn,
    ) -> *mut c_void {
        let Some(host) = HostId::new(host_token) else {
            eprintln!("[native-demo] mount failed: zero host token");
            return std::ptr::null_mut();
        };
        let api = match unsafe { RendererApi::from_get_api(get_api) } {
            Ok(api) => api,
            Err(err) => {
                eprintln!("[native-demo] from_get_api failed: {err}");
                return std::ptr::null_mut();
            }
        };
        match mount_demo(&api, host) {
            Ok(renderer) => {
                eprintln!("[native-demo] mounted pure-Rust zero-DSL demo on host={host_token}");
                Box::into_raw(Box::new(renderer)).cast::<c_void>()
            }
            Err(err) => {
                eprintln!("[native-demo] mount_demo failed: {err}");
                std::ptr::null_mut()
            }
        }
    }

    /// Destroys a demo `Renderer` returned by `lynx_native_demo_mount`.
    ///
    /// # Safety
    ///
    /// `renderer_ptr` must be null or a pointer returned by `lynx_native_demo_mount` that has not
    /// been destroyed yet.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn lynx_native_demo_destroy(renderer_ptr: *mut c_void) {
        if renderer_ptr.is_null() {
            return;
        }
        let renderer = unsafe { Box::from_raw(renderer_ptr.cast::<Renderer<DemoApp>>()) };
        if let Err(err) = renderer.destroy() {
            eprintln!("[native-demo] destroy failed: {err}");
        } else {
            eprintln!("[native-demo] destroyed pure-Rust zero-DSL demo");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use lynx_native_renderer::ElementPositionInfo;
    use lynx_native_renderer::mock::MockHost;

    #[test]
    fn pure_rust_demo_runs_tap_async_post_and_element_query() {
        let host = MockHost::new();
        let api = MockHost::api();
        let renderer = mount_demo(&api, host.id()).expect("mount demo");

        let signs = Arc::new(Mutex::new(None));
        let signs_clone = Arc::clone(&signs);
        renderer
            .post(move |ctx, _app| {
                let q = ctx.element_query().expect("element_query");
                let root = ctx.root();
                let inc_sign = q.find_by_id(ctx, root, "btn-inc")?.unwrap();
                let inspect_sign = q.find_by_id(ctx, root, "btn-inspect")?.unwrap();
                let async_sign = q.find_by_id(ctx, root, "btn-async")?.unwrap();
                let card_sign = q.find_by_id(ctx, root, "counter-card")?.unwrap();
                *signs_clone.lock().unwrap() =
                    Some((inc_sign, inspect_sign, async_sign, card_sign));
                Ok(())
            })
            .unwrap();
        assert_eq!(host.drain_posted_tasks(), 1);
        let (inc_sign, inspect_sign, async_sign, card_sign) =
            signs.lock().unwrap().expect("queried signs");

        host.set_position_info(
            card_sign,
            ElementPositionInfo {
                left: 24.0,
                top: 140.0,
                width: 364.0,
                height: 120.0,
                ..ElementPositionInfo::default()
            },
        );

        let read_count = |renderer: &Renderer<DemoApp>, host: &MockHost| -> i64 {
            let out = Arc::new(Mutex::new(0i64));
            let out_c = Arc::clone(&out);
            renderer
                .post(move |_ctx, app| {
                    *out_c.lock().unwrap() = app.count;
                    Ok(())
                })
                .unwrap();
            assert_eq!(host.drain_posted_tasks(), 1);
            *out.lock().unwrap()
        };

        // Tap +1 twice
        host.dispatch_dom_event(inc_sign, "tap", 1, "", &[]);
        host.dispatch_dom_event(inc_sign, "tap", 2, "", &[]);
        assert_eq!(read_count(&renderer, &host), 2);

        // Tap Inspect Layout -> ElementQuery fills query_text
        host.dispatch_dom_event(inspect_sign, "tap", 3, "", &[]);
        let snap = host.snapshot().unwrap();
        let query_panel_text = snap.children.last().unwrap().children[0].children[0]
            .raw_text
            .as_deref()
            .unwrap();
        assert!(query_panel_text.contains("<view#counter-card>"));
        assert!(query_panel_text.contains("364x120"));

        // Tap Async +1 -> wait for background thread to post, then drain on TASM thread
        host.dispatch_dom_event(async_sign, "tap", 4, "", &[]);
        thread::sleep(Duration::from_millis(400));
        assert_eq!(host.drain_posted_tasks(), 1);
        assert_eq!(read_count(&renderer, &host), 3);

        renderer.destroy().unwrap();
    }
}
