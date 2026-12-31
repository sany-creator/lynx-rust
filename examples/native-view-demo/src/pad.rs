//! Host-side implementation of the custom `<x-gradient-pad>` Clay native view.

use std::sync::{Arc, Mutex};

use lynx_native_view::{
    MethodReply, MethodStatus, MotionEvent, MotionEventType, NativeValue, NativeValueMap,
    NativeView, NativeViewContext, NativeViewLayout, SurfaceBufferMode,
};

#[derive(Clone, Debug, Default)]
pub struct PadTelemetry {
    pub created: usize,
    pub attached: usize,
    pub detached: usize,
    pub destroyed: usize,
    pub dropped: usize,
    pub layout_updates: usize,
    pub prop_updates: usize,
    pub motion_events: usize,
    pub surface_draws: usize,
    pub last_surface_center_rgb: Option<(u8, u8, u8)>,
    pub last_color: Option<String>,
    pub last_press_echo: Option<String>,
    pub last_ping_echo: Option<String>,
    pub last_method: Option<String>,
}

pub struct GradientPadView {
    color_hex: String,
    accent_rgb: (u8, u8, u8),
    layout: Option<NativeViewLayout>,
    cursor: Option<(f32, f32)>,
    presses: i64,
    telemetry: Option<Arc<Mutex<PadTelemetry>>>,
}

impl GradientPadView {
    pub fn new() -> Self {
        Self::with_telemetry(None)
    }

    pub fn with_telemetry(telemetry: Option<Arc<Mutex<PadTelemetry>>>) -> Self {
        Self {
            color_hex: "#2563EB".to_owned(),
            accent_rgb: (0x25, 0x63, 0xEB),
            layout: None,
            cursor: None,
            presses: 0,
            telemetry,
        }
    }

    fn record(&self, f: impl FnOnce(&mut PadTelemetry)) {
        if let Some(t) = self.telemetry.as_ref()
            && let Ok(mut guard) = t.lock()
        {
            f(&mut guard);
        }
    }

    fn redraw(&mut self, ctx: &NativeViewContext) {
        let Some(layout) = self.layout else {
            return;
        };
        let width = layout.physical_width() as i32;
        let height = layout.physical_height() as i32;
        if width <= 0 || height <= 0 {
            return;
        }
        let Some(surface) = ctx.acquire_surface(width, height) else {
            return;
        };

        #[cfg(target_os = "macos")]
        let center_rgb = {
            let cursor_px = self.cursor.map(|(x, y)| {
                (
                    (x * layout.pixel_ratio.max(1.0)) as i32,
                    (y * layout.pixel_ratio.max(1.0)) as i32,
                )
            });
            macos_surface::paint_iosurface(surface.as_raw(), self.accent_rgb, cursor_px)
        };
        #[cfg(not(target_os = "macos"))]
        let center_rgb: Option<(u8, u8, u8)> = {
            let _ = surface;
            None
        };

        if ctx.swap_back() {
            ctx.mark_dirty();
            self.record(|t| {
                t.surface_draws += 1;
                if let Some(rgb) = center_rgb {
                    t.last_surface_center_rgb = Some(rgb);
                }
            });
        }
    }
}

impl Default for GradientPadView {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for GradientPadView {
    fn drop(&mut self) {
        self.record(|t| t.dropped += 1);
    }
}

impl NativeView for GradientPadView {
    fn is_surface_enabled(&self) -> bool {
        // Upstream Clay's Linux `EpoxyShmImageBacking::CreateSkiaRepresentation` dereferences
        // `gr_context` without a null check when painting `SharedImageExternalBitmap` in software
        // rendering mode, and this demo currently only paints pixels into macOS `IOSurface`s.
        cfg!(not(target_os = "linux"))
    }

    fn surface_buffer_mode(&self) -> SurfaceBufferMode {
        SurfaceBufferMode::Double
    }

    fn on_create(&mut self, _ctx: &NativeViewContext) -> bool {
        self.record(|t| t.created += 1);
        true
    }

    fn on_attach(&mut self, _ctx: &NativeViewContext) {
        self.record(|t| t.attached += 1);
    }

    fn on_detach(&mut self, _ctx: &NativeViewContext) {
        self.record(|t| t.detached += 1);
    }

    fn on_destroy(&mut self, _ctx: &NativeViewContext) {
        self.record(|t| t.destroyed += 1);
    }

    fn on_layout_changed(&mut self, ctx: &NativeViewContext, layout: NativeViewLayout) {
        self.layout = Some(layout);
        self.record(|t| t.layout_updates += 1);
        self.redraw(ctx);
    }

    fn on_properties_changed(
        &mut self,
        ctx: &NativeViewContext,
        attrs: &NativeValueMap,
        _events: &[String],
    ) {
        self.record(|t| t.prop_updates += 1);
        if let Some(last_press) = attrs.get("last-press").and_then(NativeValue::as_str) {
            self.record(|t| t.last_press_echo = Some(last_press.to_owned()));
        }
        if let Some(last_ping) = attrs.get("last-ping").and_then(NativeValue::as_str) {
            self.record(|t| t.last_ping_echo = Some(last_ping.to_owned()));
        }
        if let Some(hex) = attrs.get("color").and_then(NativeValue::as_str)
            && let Some(rgb) = parse_hex_rgb(hex)
        {
            self.color_hex = hex.to_owned();
            self.accent_rgb = rgb;
            self.record(|t| t.last_color = Some(hex.to_owned()));
            self.redraw(ctx);
        }
    }

    fn on_motion_event(&mut self, ctx: &NativeViewContext, event: &MotionEvent) {
        self.record(|t| t.motion_events += 1);
        if matches!(
            event.event_type,
            MotionEventType::Down | MotionEventType::Move
        ) {
            self.cursor = Some((event.x, event.y));
            self.redraw(ctx);
        }
        if event.event_type == MotionEventType::Down {
            self.presses += 1;
            let mut payload = NativeValueMap::new();
            payload.insert("x".to_owned(), NativeValue::Float(f64::from(event.x)));
            payload.insert("y".to_owned(), NativeValue::Float(f64::from(event.y)));
            payload.insert("count".to_owned(), NativeValue::Int(self.presses));
            payload.insert("source".to_owned(), NativeValue::from("e2e-roundtrip"));
            let _ = ctx.trigger_event("press", payload);
        }
    }

    fn on_method_invoked(
        &mut self,
        ctx: &NativeViewContext,
        method: &str,
        params: &NativeValueMap,
        reply: MethodReply,
    ) {
        self.record(|t| t.last_method = Some(method.to_owned()));
        match method {
            "ping" => {
                let seq = params.get("seq").and_then(NativeValue::as_i64).unwrap_or(0);
                let mut res = NativeValueMap::new();
                res.insert("status".to_owned(), NativeValue::from("pong"));
                res.insert("seq".to_owned(), NativeValue::Int(seq));
                res.insert(
                    "color".to_owned(),
                    NativeValue::from(self.color_hex.as_str()),
                );
                res.insert("presses".to_owned(), NativeValue::Int(self.presses));
                reply.ok(NativeValue::Map(res));
            }
            "reset" => {
                self.cursor = None;
                self.presses = 0;
                self.redraw(ctx);
                reply.ok(NativeValue::Bool(true));
            }
            _ => reply.err(MethodStatus::MethodNotFound, NativeValue::Null),
        }
    }
}

fn parse_hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let digits = hex.strip_prefix('#')?;
    if digits.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&digits[0..2], 16).ok()?;
    let g = u8::from_str_radix(&digits[2..4], 16).ok()?;
    let b = u8::from_str_radix(&digits[4..6], 16).ok()?;
    Some((r, g, b))
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod macos_surface {
    use std::ffi::c_void;

    #[link(name = "IOSurface", kind = "framework")]
    unsafe extern "C" {
        fn IOSurfaceLock(buffer: *mut c_void, options: u32, seed: *mut u32) -> i32;
        fn IOSurfaceUnlock(buffer: *mut c_void, options: u32, seed: *mut u32) -> i32;
        fn IOSurfaceGetWidth(buffer: *mut c_void) -> usize;
        fn IOSurfaceGetHeight(buffer: *mut c_void) -> usize;
        fn IOSurfaceGetBytesPerRow(buffer: *mut c_void) -> usize;
        fn IOSurfaceGetBaseAddress(buffer: *mut c_void) -> *mut u8;
    }

    pub(super) fn paint_iosurface(
        surface: *mut c_void,
        accent_rgb: (u8, u8, u8),
        cursor_px: Option<(i32, i32)>,
    ) -> Option<(u8, u8, u8)> {
        if surface.is_null() {
            return None;
        }
        unsafe {
            if IOSurfaceLock(surface, 0, std::ptr::null_mut()) != 0 {
                return None;
            }
            let width = IOSurfaceGetWidth(surface);
            let height = IOSurfaceGetHeight(surface);
            let stride = IOSurfaceGetBytesPerRow(surface);
            let base = IOSurfaceGetBaseAddress(surface);
            let mut center_rgb = None;
            if !base.is_null() && width > 0 && height > 0 && stride >= width * 4 {
                let (ar, ag, ab) = accent_rgb;
                for y in 0..height {
                    let row = std::slice::from_raw_parts_mut(base.add(y * stride), width * 4);
                    let vy = y as f32 / height.max(1) as f32;
                    for x in 0..width {
                        let vx = x as f32 / width.max(1) as f32;
                        let mut r = (f32::from(ar) * (0.35 + 0.65 * vx)) as u8;
                        let mut g = (f32::from(ag) * (0.35 + 0.65 * (1.0 - vy))) as u8;
                        let mut b = (f32::from(ab) * (0.45 + 0.55 * vy)) as u8;
                        if let Some((cx, cy)) = cursor_px {
                            let dx = (x as i32 - cx).abs();
                            let dy = (y as i32 - cy).abs();
                            if (dx <= 1 && dy <= 16) || (dy <= 1 && dx <= 16) {
                                r = 0xFF;
                                g = 0xFF;
                                b = 0xFF;
                            }
                        }
                        let off = x * 4;
                        // Clay's macOS IOSurface uses BGRA8888 native byte order.
                        row[off] = b;
                        row[off + 1] = g;
                        row[off + 2] = r;
                        row[off + 3] = 0xFF;
                    }
                }
                let cy = height / 2;
                let cx = width / 2;
                let px = std::slice::from_raw_parts(base.add(cy * stride + cx * 4), 4);
                center_rgb = Some((px[2], px[1], px[0]));
            }
            let _ = IOSurfaceUnlock(surface, 0, std::ptr::null_mut());
            center_rgb
        }
    }
}
