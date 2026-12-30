//! Dual-target page (static Rust + `wasm32` guest) demonstrating a host-registered desktop
//! custom native view (`<x-gradient-pad>`).
//!
//! Zero host or platform dependencies live in the page itself: it uses only `lynx-renderer`'s
//! standard 20 primitives (`create_element`, `set_attr`, `add_event_listener`, `invoke`).

#![deny(unsafe_code)]

use std::num::NonZeroU64;

use lynx_renderer::{
    Context, Dispatcher, Error, Event, Handler, InvokeResult, ListenerFlags, SignId, Value,
};
#[cfg(not(target_arch = "wasm32"))]
use lynx_renderer::{HostId, Mountable, Renderer, RendererApi};

#[cfg(not(target_arch = "wasm32"))]
pub mod pad;

const TAG_PAD_PRESS: u64 = 1;
const TAG_BTN_BLUE: u64 = 2;
const TAG_BTN_TEAL: u64 = 3;
const TAG_BTN_AMBER: u64 = 4;
const TAG_BTN_PING: u64 = 5;
const TAG_INVOKE_PING: NonZeroU64 = NonZeroU64::new(100).unwrap();

/// Interactive page mounting a host-registered `<x-gradient-pad>` element.
pub struct NativeViewDemoHandler {
    pad_sign: SignId,
    status_text: SignId,
    press_count: u64,
    ping_count: u64,
}

impl NativeViewDemoHandler {
    pub fn mount(ctx: &mut Context, _dispatcher: Dispatcher<Self>) -> Result<Self, Error> {
        let root = ctx.root();
        ctx.set_style(root, "display", "flex")?;
        ctx.set_style(root, "flex-direction", "column")?;
        ctx.set_style(root, "width", "100%")?;
        ctx.set_style(root, "height", "100%")?;
        ctx.set_style(root, "padding", "24px")?;
        ctx.set_style(root, "background-color", "#0F172A")?;

        let title = ctx.create_element("text")?;
        ctx.set_style(title, "font-size", "22px")?;
        ctx.set_style(title, "font-weight", "bold")?;
        ctx.set_style(title, "color", "#F8FAFC")?;
        ctx.set_style(title, "margin-bottom", "8px")?;
        let title_raw = ctx.create_raw_text("Desktop Custom Native View (x-gradient-pad)")?;
        ctx.append_child(title, title_raw)?;
        ctx.append_child(root, title)?;

        let status = ctx.create_element("text")?;
        ctx.set_style(status, "font-size", "14px")?;
        ctx.set_style(status, "color", "#94A3B8")?;
        ctx.set_style(status, "margin-bottom", "16px")?;
        let status_text = ctx.create_raw_text("Tap the custom surface or invoke ping()")?;
        ctx.append_child(status, status_text)?;
        ctx.append_child(root, status)?;

        let pad_sign = ctx.create_element("x-gradient-pad")?;
        ctx.set_style(pad_sign, "width", "100%")?;
        ctx.set_style(pad_sign, "height", "240px")?;
        ctx.set_style(pad_sign, "border-radius", "12px")?;
        ctx.set_style(pad_sign, "margin-bottom", "16px")?;
        ctx.set_attr(pad_sign, "color", "#2563EB")?;
        ctx.add_event_listener(pad_sign, "press", ListenerFlags::BUBBLE, TAG_PAD_PRESS)?;
        ctx.append_child(root, pad_sign)?;

        let controls = ctx.create_element("view")?;
        ctx.set_style(controls, "display", "flex")?;
        ctx.set_style(controls, "flex-direction", "row")?;
        ctx.append_child(root, controls)?;

        add_button(ctx, controls, "Blue", "#2563EB", TAG_BTN_BLUE)?;
        add_button(ctx, controls, "Teal", "#0D9488", TAG_BTN_TEAL)?;
        add_button(ctx, controls, "Amber", "#D97706", TAG_BTN_AMBER)?;
        add_button(ctx, controls, "Ping()", "#7C3AED", TAG_BTN_PING)?;

        ctx.flush()?;

        Ok(Self {
            pad_sign,
            status_text,
            press_count: 0,
            ping_count: 0,
        })
    }

    fn set_status(&self, ctx: &mut Context, text: &str) -> Result<(), Error> {
        ctx.set_raw_text(self.status_text, text)?;
        ctx.flush()
    }
}

fn add_button(
    ctx: &mut Context,
    parent: SignId,
    label: &str,
    bg: &str,
    tag: u64,
) -> Result<(), Error> {
    let btn = ctx.create_element("view")?;
    ctx.set_style(btn, "padding", "10px 14px")?;
    ctx.set_style(btn, "margin-right", "10px")?;
    ctx.set_style(btn, "border-radius", "8px")?;
    ctx.set_style(btn, "background-color", bg)?;
    ctx.add_event_listener(btn, "tap", ListenerFlags::BUBBLE, tag)?;

    let text = ctx.create_element("text")?;
    ctx.set_style(text, "color", "#FFFFFF")?;
    ctx.set_style(text, "font-size", "14px")?;
    ctx.set_style(text, "font-weight", "bold")?;
    let raw = ctx.create_raw_text(label)?;
    ctx.append_child(text, raw)?;
    ctx.append_child(btn, text)?;
    ctx.append_child(parent, btn)?;
    Ok(())
}

impl Handler for NativeViewDemoHandler {
    fn on_event(&mut self, ctx: &mut Context, event: Event<'_>) -> Result<(), Error> {
        match event {
            Event::Dom(dom) => match dom.tag {
                TAG_PAD_PRESS => {
                    self.press_count += 1;
                    let detail = std::str::from_utf8(dom.payload.bytes).unwrap_or("");
                    ctx.set_attr(self.pad_sign, "last-press", detail)?;
                    if detail.contains("e2e-roundtrip") {
                        self.ping_count += 1;
                        let params = format!(r#"{{"seq":{}}}"#, self.ping_count);
                        ctx.invoke(
                            self.pad_sign,
                            "ping",
                            Value::Json(&params),
                            Some(TAG_INVOKE_PING),
                        )?;
                    }
                    self.set_status(ctx, &format!("press #{}: {detail}", self.press_count))?;
                }
                TAG_BTN_BLUE => {
                    ctx.set_attr(self.pad_sign, "color", "#2563EB")?;
                    self.set_status(ctx, "color -> #2563EB")?;
                }
                TAG_BTN_TEAL => {
                    ctx.set_attr(self.pad_sign, "color", "#0D9488")?;
                    self.set_status(ctx, "color -> #0D9488")?;
                }
                TAG_BTN_AMBER => {
                    ctx.set_attr(self.pad_sign, "color", "#D97706")?;
                    self.set_status(ctx, "color -> #D97706")?;
                }
                TAG_BTN_PING => {
                    self.ping_count += 1;
                    let params = format!(r#"{{"seq":{}}}"#, self.ping_count);
                    ctx.invoke(
                        self.pad_sign,
                        "ping",
                        Value::Json(&params),
                        Some(TAG_INVOKE_PING),
                    )?;
                    ctx.flush()?;
                }
                _ => {}
            },
            Event::InvokeResult(InvokeResult { tag, result }) if tag == TAG_INVOKE_PING => {
                match result {
                    Ok(payload) => {
                        let body = std::str::from_utf8(payload.bytes).unwrap_or("");
                        ctx.set_attr(self.pad_sign, "last-ping", body)?;
                        if body.contains("pong") {
                            ctx.set_attr(self.pad_sign, "color", "#10B981")?;
                        }
                        self.set_status(ctx, &format!("ping reply: {body}"))?;
                    }
                    Err(err) => {
                        self.set_status(ctx, &format!("ping error: {err}"))?;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// Static native [`Mountable`] wrapper for [`NativeViewDemoHandler`].
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Default)]
pub struct NativeViewDemoPage;

#[cfg(not(target_arch = "wasm32"))]
impl Mountable for NativeViewDemoPage {
    type Handler = NativeViewDemoHandler;

    fn mount(self, api: &RendererApi, host: HostId) -> Result<Renderer<Self::Handler>, Error> {
        api.create_renderer(host, NativeViewDemoHandler::mount)
    }

    fn try_clone(&self) -> Option<Self> {
        Some(*self)
    }
}

#[cfg(target_arch = "wasm32")]
#[allow(unsafe_code)]
mod __wasm_exports {
    use super::*;

    lynx_renderer::export_wasm_guest!(|ctx, dispatcher| {
        NativeViewDemoHandler::mount(ctx, dispatcher)
    });
}
