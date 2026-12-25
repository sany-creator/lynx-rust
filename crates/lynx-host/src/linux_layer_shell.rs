//! Native Wayland `zwlr_layer_shell_v1` backend for floating overlay windows.
//!
//! When an app opens a window with `WindowPresentation::Overlay` on a Wayland compositor
//! that advertises `zwlr_layer_shell_v1`, the overlay presents via EGL or `wl_shm`.

use crate::WindowInput;
use crate::linux::Input::{self, Window};
use std::collections::HashMap;
use std::ffi::c_void;
use std::fs::File;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, RawFd};
use std::os::unix::fs::FileExt;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use wayland_client::protocol::wl_keyboard::{self, WlKeyboard};
use wayland_client::protocol::{wl_buffer, wl_shm, wl_shm_pool};
use xkbcommon::xkb;

use wayland_client::backend::{ObjectId, WaylandError};
use wayland_client::protocol::wl_callback::{self, WlCallback};
use wayland_client::protocol::wl_compositor::WlCompositor;
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_pointer::{self, Axis, AxisSource, ButtonState, WlPointer};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::{self, Capability, WlSeat};
use wayland_client::protocol::wl_surface::{self, WlSurface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{self, ZwpTextInputV3},
};
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::{
    Layer, ZwlrLayerShellV1,
};
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::{
    self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1,
};
use winit::event_loop::EventLoopProxy;

use crate::linux::LinuxEvent;
use crate::{OverlayAnchor, ScreenAnchor};

// Linux evdev mouse button codes (`linux/input-event-codes.h`).
const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;
const BTN_SIDE: u32 = 0x113;
const BTN_EXTRA: u32 = 0x114;
const BTN_FORWARD: u32 = 0x115;
const BTN_BACK: u32 = 0x116;

// Matches `K_MOUSE_BUTTON_*` in `linux.rs`.
const MOUSE_BUTTON_PRIMARY: i64 = 1 << 0;
const MOUSE_BUTTON_SECONDARY: i64 = 1 << 1;
const MOUSE_BUTTON_MIDDLE: i64 = 1 << 2;
const MOUSE_BUTTON_BACK: i64 = 1 << 3;
const MOUSE_BUTTON_FORWARD: i64 = 1 << 4;

fn round_offset(v: f64) -> i32 {
    if v.is_finite() { v.round() as i32 } else { 0 }
}

fn signed_margins(v: i32) -> (i32, i32) {
    (v.max(0), (-v).max(0))
}

/// Maps a cross-platform [`OverlayAnchor`] to `zwlr_layer_surface_v1` anchor flags and
/// `(top, right, bottom, left)` margin tuple in surface-local logical pixels.
pub(crate) fn layer_shell_anchor_and_margin(
    anchor: OverlayAnchor,
) -> (Anchor, (i32, i32, i32, i32)) {
    let x = round_offset(anchor.offset_x);
    let y = round_offset(anchor.offset_y);
    let (left_off, right_off) = signed_margins(x);
    let (top_off, bottom_off) = signed_margins(y);

    match anchor.point {
        ScreenAnchor::TopLeft => (Anchor::Top | Anchor::Left, (y, 0, 0, x)),
        ScreenAnchor::Top => (Anchor::Top, (y, right_off, 0, left_off)),
        ScreenAnchor::TopRight => (Anchor::Top | Anchor::Right, (y, x, 0, 0)),
        ScreenAnchor::Left => (Anchor::Left, (top_off, 0, bottom_off, x)),
        ScreenAnchor::Center => (Anchor::empty(), (top_off, right_off, bottom_off, left_off)),
        ScreenAnchor::Right => (Anchor::Right, (top_off, x, bottom_off, 0)),
        ScreenAnchor::BottomLeft => (Anchor::Bottom | Anchor::Left, (0, 0, y, x)),
        ScreenAnchor::Bottom => (Anchor::Bottom, (0, right_off, y, left_off)),
        ScreenAnchor::BottomRight => (Anchor::Bottom | Anchor::Right, (0, x, y, 0)),
    }
}

fn keyboard_interactivity(focusable: bool, version: u32) -> KeyboardInteractivity {
    if !focusable {
        KeyboardInteractivity::None
    } else if version >= 4 {
        KeyboardInteractivity::OnDemand
    } else {
        KeyboardInteractivity::Exclusive
    }
}

fn map_evdev_button(button: u32) -> i64 {
    match button {
        BTN_LEFT => MOUSE_BUTTON_PRIMARY,
        BTN_RIGHT => MOUSE_BUTTON_SECONDARY,
        BTN_MIDDLE => MOUSE_BUTTON_MIDDLE,
        BTN_SIDE | BTN_BACK => MOUSE_BUTTON_BACK,
        BTN_EXTRA | BTN_FORWARD => MOUSE_BUTTON_FORWARD,
        _ => 0,
    }
}

/// Performs a lightweight one-shot Wayland registry probe to check whether the active compositor
/// advertises `zwlr_layer_shell_v1`.
pub(crate) fn probe_available(egl: bool) -> bool {
    let Some(display) = std::env::var_os("WAYLAND_DISPLAY") else {
        return false;
    };
    if display.is_empty() {
        return false;
    }
    let Ok(conn) = Connection::connect_to_env() else {
        return false;
    };
    let mut queue = conn.new_event_queue::<ProbeState>();
    let qh = queue.handle();
    let mut state = ProbeState {
        has_layer_shell: false,
        has_shm: false,
    };
    let _registry = conn.display().get_registry(&qh, ());
    if queue.roundtrip(&mut state).is_err() {
        return false;
    }
    state.has_layer_shell && (egl || state.has_shm)
}

struct ProbeState {
    has_layer_shell: bool,
    has_shm: bool,
}

impl Dispatch<WlRegistry, ()> for ProbeState {
    fn event(
        state: &mut Self,
        _registry: &WlRegistry,
        event: wl_registry::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global { interface, .. } = event {
            state.has_layer_shell |= interface == "zwlr_layer_shell_v1";
            state.has_shm |= interface == "wl_shm";
        }
    }
}

#[derive(Debug)]
pub(crate) enum LayerShellInput {
    Keyboard {
        host_id: u64,
        event: Input,
    },
    Enter {
        host_id: u64,
        x: f64,
        y: f64,
    },
    Leave {
        host_id: u64,
    },
    Motion {
        host_id: u64,
        x: f64,
        y: f64,
    },
    Button {
        host_id: u64,
        button_mask: i64,
        pressed: bool,
    },
    Scroll {
        host_id: u64,
        dx: f64,
        dy: f64,
        precise: bool,
    },
}

#[derive(Debug)]
pub(crate) struct LayerShellConfigure {
    pub host_id: u64,
    pub width: u32,
    pub height: u32,
}

#[derive(Default)]
pub(crate) struct DispatchOutcome {
    pub frames: Vec<u64>,
    pub configures: Vec<LayerShellConfigure>,
    pub scale_changes: Vec<(u64, i32)>,
    pub closed: Vec<u64>,
    pub outputs_changed: bool,
    pub inputs: Vec<LayerShellInput>,
}

impl DispatchOutcome {
    fn consume_initial_configure(&mut self, host_id: u64) {
        // SurfaceRecord already holds the latest size for this window.
        self.configures.retain(|cfg| cfg.host_id != host_id);
    }
}

struct SurfaceRecord {
    buffers: Vec<ShmBuffer>,
    waiting_for_buffer: bool,
    text_requested: bool,
    caret: Option<(i32, i32, i32, i32)>,
    frame_pending: bool,
    host_id: u64,
    configured: bool,
    configured_width: u32,
    configured_height: u32,
    closed: bool,
    outputs: Vec<ObjectId>,
    scale: i32,
}

struct OutputInfo {
    scale: i32,
    refresh_millihertz: Option<u32>,
}

impl OutputInfo {
    fn update_mode(&mut self, flags: WEnum<wl_output::Mode>, refresh: i32) {
        if let WEnum::Value(flags) = flags
            && flags.contains(wl_output::Mode::Current)
        {
            self.refresh_millihertz = (refresh > 0).then_some(refresh as u32);
        }
    }
}

/// Standard Wayland / libinput logical scroll units per discrete wheel detent.
pub(crate) const WAYLAND_WHEEL_DETENT_UNITS: f64 = 15.0;

#[derive(Default)]
struct PendingScroll {
    dx: f64,
    dy: f64,
    discrete_x: i32,
    discrete_y: i32,
    source: Option<AxisSource>,
    has_axis: bool,
}

impl PendingScroll {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn record_axis(&mut self, axis: Axis, value: f64) {
        match axis {
            Axis::VerticalScroll => self.dy += value,
            Axis::HorizontalScroll => self.dx += value,
            _ => return,
        }
        self.has_axis = true;
    }

    fn record_source(&mut self, source: AxisSource) {
        self.source = Some(source);
    }

    fn record_discrete(&mut self, axis: Axis, discrete: i32) {
        match axis {
            Axis::VerticalScroll => self.discrete_y += discrete,
            Axis::HorizontalScroll => self.discrete_x += discrete,
            _ => {}
        }
    }

    /// Drains the accumulated frame into a `LayerShellInput::Scroll` in Wayland
    /// logical units (positive = down/right).
    ///
    /// Wayland guarantees `axis_discrete` is paired with `axis` in the same frame,
    /// so prefer `dx`/`dy` even for discrete wheels (preserving high-res wheel
    /// micro-steps and compositor `scroll_factor` settings) and fall back to
    /// `discrete * WAYLAND_WHEEL_DETENT_UNITS` only when `axis` is zero.
    fn take_scroll(&mut self, host_id: u64) -> Option<LayerShellInput> {
        let pending = std::mem::take(self);
        if !pending.has_axis && pending.discrete_x == 0 && pending.discrete_y == 0 {
            return None;
        }
        let is_wheel = matches!(
            pending.source,
            Some(AxisSource::Wheel | AxisSource::WheelTilt)
        ) || pending.discrete_x != 0
            || pending.discrete_y != 0;
        let precise = !is_wheel;
        let dx = if pending.dx != 0.0 {
            pending.dx
        } else if pending.discrete_x != 0 {
            f64::from(pending.discrete_x) * WAYLAND_WHEEL_DETENT_UNITS
        } else {
            0.0
        };
        let dy = if pending.dy != 0.0 {
            pending.dy
        } else if pending.discrete_y != 0 {
            f64::from(pending.discrete_y) * WAYLAND_WHEEL_DETENT_UNITS
        } else {
            0.0
        };
        (dx != 0.0 || dy != 0.0).then_some(LayerShellInput::Scroll {
            host_id,
            dx,
            dy,
            precise,
        })
    }
}

struct LayerShellState {
    proxy: EventLoopProxy<LinuxEvent>,
    shm: Option<wl_shm::WlShm>,
    text_manager: Option<(u32, ZwpTextInputManagerV3)>,
    text_input: Option<ZwpTextInputV3>,
    text_focus: Option<u64>,
    ime: Composition,
    seat_name: Option<u32>,
    keyboard: Option<WlKeyboard>,
    keys: Keyboard,
    compositor: Option<WlCompositor>,
    layer_shell: Option<ZwlrLayerShellV1>,
    seat: Option<WlSeat>,
    pointer: Option<WlPointer>,
    outputs: HashMap<ObjectId, OutputInfo>,
    output_globals: HashMap<u32, ObjectId>,
    surface_to_host: HashMap<ObjectId, u64>,
    surfaces: HashMap<u64, SurfaceRecord>,
    pointer_host: Option<u64>,
    pending_scroll: PendingScroll,
    outcome: DispatchOutcome,
}

impl LayerShellState {
    fn new(proxy: EventLoopProxy<LinuxEvent>) -> Self {
        Self {
            proxy,
            shm: None,
            seat_name: None,
            text_manager: None,
            text_input: None,
            text_focus: None,
            ime: Composition::default(),
            keyboard: None,
            keys: Keyboard::default(),
            compositor: None,
            layer_shell: None,
            seat: None,
            pointer: None,
            outputs: HashMap::new(),
            output_globals: HashMap::new(),
            surface_to_host: HashMap::new(),
            surfaces: HashMap::new(),
            pointer_host: None,
            pending_scroll: PendingScroll::default(),
            outcome: DispatchOutcome::default(),
        }
    }

    fn take_outcome(&mut self) -> DispatchOutcome {
        std::mem::take(&mut self.outcome)
    }

    fn flush_scroll(&mut self) {
        let Some(host_id) = self.pointer_host else {
            self.pending_scroll.reset();
            return;
        };
        if let Some(scroll) = self.pending_scroll.take_scroll(host_id) {
            self.outcome.inputs.push(scroll);
        }
    }

    fn recompute_surface_scale(&mut self, host_id: u64) {
        let Some(rec) = self.surfaces.get_mut(&host_id) else {
            return;
        };
        let next_scale = rec
            .outputs
            .iter()
            .filter_map(|id| self.outputs.get(id).map(|out| out.scale))
            .max()
            .unwrap_or(1)
            .max(1);
        if next_scale != rec.scale {
            rec.scale = next_scale;
            self.outcome.scale_changes.push((host_id, next_scale));
        }
    }
}

impl Dispatch<WlRegistry, ()> for LayerShellState {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } => match interface.as_str() {
                "wl_shm" if state.shm.is_none() => {
                    state.shm = Some(registry.bind(name, 1, qh, ()));
                }
                "wl_compositor" if state.compositor.is_none() => {
                    let v = version.min(4);
                    state.compositor = Some(registry.bind::<WlCompositor, _, _>(name, v, qh, ()));
                }
                "zwlr_layer_shell_v1" if state.layer_shell.is_none() => {
                    let v = version.min(4);
                    state.layer_shell =
                        Some(registry.bind::<ZwlrLayerShellV1, _, _>(name, v, qh, ()));
                }
                "zwp_text_input_manager_v3" if state.text_manager.is_none() => {
                    state.text_manager = Some((name, registry.bind(name, 1, qh, ())));
                    state.bind_text_input(qh);
                }
                "wl_seat" if state.seat.is_none() => {
                    state.seat_name = Some(name);
                    let v = version.min(5);
                    state.seat = Some(registry.bind::<WlSeat, _, _>(name, v, qh, ()));
                    state.bind_text_input(qh);
                }
                "wl_output" => {
                    let v = version.min(4);
                    let output = registry.bind::<WlOutput, _, _>(name, v, qh, ());
                    let out_id = output.id();
                    state.outputs.insert(
                        out_id.clone(),
                        OutputInfo {
                            scale: 1,
                            refresh_millihertz: None,
                        },
                    );
                    state.output_globals.insert(name, out_id);
                    state.outcome.outputs_changed = true;
                }
                _ => {}
            },
            wl_registry::Event::GlobalRemove { name } => {
                if state
                    .text_manager
                    .as_ref()
                    .is_some_and(|(id, _)| *id == name)
                {
                    state.release_text_input();
                    if let Some((_, manager)) = state.text_manager.take() {
                        manager.destroy();
                    }
                }
                if state.seat_name == Some(name) {
                    state.release_text_input();
                    state.release_keyboard();
                    state.release_pointer();
                    state.seat_name = None;
                    if let Some(seat) = state.seat.take()
                        && seat.version() >= 5
                    {
                        seat.release();
                    }
                }
                if let Some(out_id) = state.output_globals.remove(&name) {
                    state.outputs.remove(&out_id);
                    let affected: Vec<u64> = state
                        .surfaces
                        .values_mut()
                        .filter_map(|rec| {
                            let before = rec.outputs.len();
                            rec.outputs.retain(|id| id != &out_id);
                            (rec.outputs.len() != before).then_some(rec.host_id)
                        })
                        .collect();
                    for host_id in affected {
                        state.recompute_surface_scale(host_id);
                    }
                    state.outcome.outputs_changed = true;
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlCompositor, ()> for LayerShellState {
    fn event(
        _state: &mut Self,
        _proxy: &WlCompositor,
        _event: <WlCompositor as Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrLayerShellV1, ()> for LayerShellState {
    fn event(
        _state: &mut Self,
        _proxy: &ZwlrLayerShellV1,
        _event: <ZwlrLayerShellV1 as Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlOutput, ()> for LayerShellState {
    fn event(
        state: &mut Self,
        output: &WlOutput,
        event: wl_output::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let out_id = output.id();
        let Some(info) = state.outputs.get_mut(&out_id) else {
            return;
        };
        if let wl_output::Event::Mode { flags, refresh, .. } = event {
            info.update_mode(flags, refresh);
        } else if let wl_output::Event::Scale { factor } = event {
            info.scale = factor.max(1);
            let affected: Vec<u64> = state
                .surfaces
                .values()
                .filter(|rec| rec.outputs.contains(&out_id))
                .map(|rec| rec.host_id)
                .collect();
            for host_id in affected {
                state.recompute_surface_scale(host_id);
            }
        }
    }
}

impl Dispatch<WlSeat, ()> for LayerShellState {
    fn event(
        state: &mut Self,
        seat: &WlSeat,
        event: wl_seat::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = event
        {
            if state.seat.as_ref() != Some(seat) {
                return;
            }
            if caps.contains(Capability::Keyboard) {
                if state.keyboard.is_none() {
                    state.keyboard = Some(seat.get_keyboard(qh, ()));
                }
            } else {
                state.release_keyboard();
            }
            if caps.contains(Capability::Pointer) {
                if state.pointer.is_none() {
                    state.pointer = Some(seat.get_pointer(qh, ()));
                }
            } else {
                state.release_pointer();
            }
        }
    }
}

wayland_client::delegate_noop!(LayerShellState: ignore ZwpTextInputManagerV3);
wayland_client::delegate_noop!(LayerShellState: ignore wl_shm::WlShm);
wayland_client::delegate_noop!(LayerShellState: ignore wl_shm_pool::WlShmPool);

struct ShmBuffer {
    file: File,
    buffer: wl_buffer::WlBuffer,
    size: (i32, i32),
    busy: bool,
}

impl Drop for ShmBuffer {
    fn drop(&mut self) {
        self.buffer.destroy();
    }
}

impl Dispatch<wl_buffer::WlBuffer, u64> for LayerShellState {
    fn event(
        state: &mut Self,
        buffer: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        id: &u64,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event
            && let Some(rec) = state.surfaces.get_mut(id)
            && let Some(slot) = rec.buffers.iter_mut().find(|slot| slot.buffer == *buffer)
        {
            slot.busy = false;
            if std::mem::take(&mut rec.waiting_for_buffer) {
                // Releases can also arrive in another surface's configure roundtrip.
                let _ = state.proxy.send_event(LinuxEvent::Redraw(*id));
            }
        }
    }
}

// text-input-v3 buffers updates until done. A single batch can both commit
// a candidate and start a new composition.
#[derive(Default)]
struct Composition {
    host: Option<u64>,
    commit: Option<String>,
    preedit: Option<String>,
    preedit_visible: bool,
}

impl Composition {
    fn retarget(&mut self, host: Option<u64>) -> Option<(u64, WindowInput)> {
        if self.host == host {
            return None;
        }
        let old = std::mem::replace(
            self,
            Self {
                host,
                ..Default::default()
            },
        );
        old.host
            .filter(|_| old.preedit_visible)
            .map(|id| (id, WindowInput::Preedit(String::new())))
    }

    fn done(&mut self, outcome: &mut DispatchOutcome) {
        let Some(host_id) = self.host else {
            return;
        };
        if let Some(text) = self.commit.take().filter(|s| !s.is_empty()) {
            outcome.inputs.push(LayerShellInput::Keyboard {
                host_id,
                event: Window(WindowInput::Text(text)),
            });
        }
        let preedit = self.preedit.take().unwrap_or_default();
        self.preedit_visible = !preedit.is_empty();
        outcome.inputs.push(LayerShellInput::Keyboard {
            host_id,
            event: Window(WindowInput::Preedit(preedit)),
        });
    }
}

impl LayerShellState {
    fn bind_text_input(&mut self, qh: &QueueHandle<Self>) {
        if let (Some((_, manager)), Some(seat)) = (&self.text_manager, &self.seat) {
            self.text_input = Some(manager.get_text_input(seat, qh, ()));
        }
    }

    fn release_text_input(&mut self) {
        if let Some(input) = self.text_input.take() {
            input.destroy();
        }
        self.clear_text_focus();
    }

    fn clear_text_focus(&mut self) {
        self.text_focus = None;
        if let Some((host_id, event)) = self.ime.retarget(None) {
            self.outcome.inputs.push(LayerShellInput::Keyboard {
                host_id,
                event: Window(event),
            });
        }
    }

    fn sync_text_input(&mut self) -> Option<(u64, WindowInput)> {
        let input = self.text_input.as_ref()?;
        let target = self
            .text_focus
            .filter(|id| self.surfaces.get(id).is_some_and(|s| s.text_requested));
        if target == self.ime.host {
            return None;
        }
        if self.ime.host.is_some() {
            input.disable();
            input.commit();
        }
        let clear = self.ime.retarget(target);
        if let Some(id) = target {
            input.enable();
            if let Some((x, y, w, h)) = self.surfaces[&id].caret {
                input.set_cursor_rectangle(x, y, w, h);
            }
            input.commit();
        }
        clear
    }
}

impl Dispatch<ZwpTextInputV3, ()> for LayerShellState {
    fn event(
        state: &mut Self,
        input: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_text_input_v3::Event::*;
        if state.text_input.as_ref() != Some(input) {
            return;
        }
        match event {
            Enter { surface } => {
                state.clear_text_focus();
                state.text_focus = state.surface_to_host.get(&surface.id()).copied();
                let _ = state.sync_text_input();
            }
            Leave { .. } => state.clear_text_focus(),
            PreeditString { text, .. } if state.ime.host.is_some() => state.ime.preedit = text,
            CommitString { text } if state.ime.host.is_some() => state.ime.commit = text,
            Done { .. } => state.ime.done(&mut state.outcome),
            _ => {}
        }
    }
}

#[derive(Default)]
struct Keyboard {
    host: Option<u64>,
    layout: Option<xkb::State>,
    timing: Option<(Duration, Duration)>,
    repeating: Option<(xkb::Keycode, Instant)>,
}

impl Keyboard {
    fn translate(&self, key: xkb::Keycode) -> Option<Input> {
        use xkb::Keysym;
        let layout = self.layout.as_ref()?;
        let active = |name| layout.mod_name_is_active(name, xkb::STATE_MODS_EFFECTIVE);
        if active(xkb::MOD_NAME_CTRL) {
            if active(xkb::MOD_NAME_ALT)
                || active(xkb::MOD_NAME_LOGO)
                || active(xkb::MOD_NAME_SHIFT)
            {
                return None;
            }
            let c = char::from_u32(layout.key_get_one_sym(key).raw())?;
            return c
                .is_ascii_alphabetic()
                .then(|| Window(WindowInput::Ctrl(c.to_ascii_lowercase())));
        }
        match layout.key_get_one_sym(key) {
            Keysym::Return | Keysym::KP_Enter => Some(Window(WindowInput::Enter)),
            Keysym::Escape => Some(Window(WindowInput::Escape)),
            Keysym::BackSpace => Some(Window(WindowInput::Backspace)),
            Keysym::Delete | Keysym::KP_Delete => Some(Input::Delete),
            Keysym::Left | Keysym::KP_Left => Some(Input::Left),
            Keysym::Right | Keysym::KP_Right => Some(Input::Right),
            Keysym::Home | Keysym::KP_Home => Some(Input::Home),
            Keysym::End | Keysym::KP_End => Some(Input::End),
            Keysym::Up | Keysym::KP_Up => Some(Window(WindowInput::Up)),
            Keysym::Down | Keysym::KP_Down => Some(Window(WindowInput::Down)),
            _ => {
                let text = layout.key_get_utf8(key);
                (!text.is_empty() && !text.contains(char::is_control))
                    .then_some(Window(WindowInput::Text(text)))
            }
        }
    }

    fn press(&mut self, key: xkb::Keycode, now: Instant) -> Option<LayerShellInput> {
        if self.layout.as_ref()?.key_get_one_sym(key).is_modifier_key() {
            return None;
        }
        self.repeating = None;
        let host_id = self.host?;
        let event = self.translate(key)?;
        if let Some((delay, _)) = self.timing
            && !matches!(
                event,
                Window(WindowInput::Enter) | Window(WindowInput::Escape)
            )
            && self.layout.as_ref()?.get_keymap().key_repeats(key)
        {
            self.repeating = Some((key, now + delay));
        }
        Some(LayerShellInput::Keyboard { host_id, event })
    }

    fn repeat_key(&mut self, now: Instant) -> Option<(u64, Input)> {
        let (key, deadline) = self.repeating?;
        if now < deadline {
            return None;
        }
        self.repeating = None;
        let input = (self.host?, self.translate(key)?);
        self.repeating = Some((key, now + self.timing?.1));
        Some(input)
    }

    fn blur(&mut self, outcome: &mut DispatchOutcome) {
        self.repeating = None;
        if let Some(host_id) = self.host.take() {
            outcome.inputs.push(LayerShellInput::Keyboard {
                host_id,
                event: Window(WindowInput::FocusLost),
            });
        }
    }
}

impl LayerShellState {
    fn release_keyboard(&mut self) {
        self.keys.blur(&mut self.outcome);
        self.keys = Keyboard::default();
        if let Some(kbd) = self.keyboard.take()
            && kbd.version() >= 3
        {
            kbd.release();
        }
    }

    fn release_pointer(&mut self) {
        self.pending_scroll.reset();
        if let Some(host_id) = self.pointer_host.take() {
            self.outcome.inputs.push(LayerShellInput::Leave { host_id });
        }
        if let Some(ptr) = self.pointer.take()
            && ptr.version() >= 3
        {
            ptr.release();
        }
    }
}

impl Dispatch<WlKeyboard, ()> for LayerShellState {
    fn event(
        state: &mut Self,
        keyboard: &WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use std::os::unix::fs::FileExt;
        use wl_keyboard::Event::*;
        if state.keyboard.as_ref() != Some(keyboard) {
            return;
        }
        let keys = &mut state.keys;
        match event {
            Keymap { format, fd, size } => {
                keys.layout = None;
                keys.repeating = None;
                if format != WEnum::Value(wl_keyboard::KeymapFormat::XkbV1)
                    || size > 16 * 1024 * 1024
                {
                    return;
                }
                // The compositor can pass an fd whose shared offset is at EOF.
                let mut bytes = vec![0; size as usize];
                if std::fs::File::from(fd)
                    .read_exact_at(&mut bytes, 0)
                    .is_err()
                {
                    return;
                }
                let Ok(mut text) = String::from_utf8(bytes) else {
                    return;
                };
                if text.ends_with('\0') {
                    text.pop();
                }
                if text.contains('\0') {
                    return;
                }
                let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
                keys.layout = xkb::Keymap::new_from_string(
                    &ctx,
                    text,
                    xkb::KEYMAP_FORMAT_TEXT_V1,
                    xkb::KEYMAP_COMPILE_NO_FLAGS,
                )
                .map(|map| xkb::State::new(&map));
            }
            Enter { surface, .. } => {
                keys.repeating = None;
                keys.host = state.surface_to_host.get(&surface.id()).copied();
            }
            Leave { surface, .. }
                if state.surface_to_host.get(&surface.id()).copied() == keys.host =>
            {
                keys.blur(&mut state.outcome)
            }
            Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                if let Some(layout) = keys.layout.as_mut() {
                    layout.update_mask(mods_depressed, mods_latched, mods_locked, 0, 0, group);
                }
            }
            RepeatInfo { rate, delay } => {
                keys.repeating = None;
                keys.timing = (rate > 0 && delay >= 0).then(|| {
                    (
                        Duration::from_millis(delay as u64),
                        Duration::from_secs_f64(1.0 / rate.min(1000) as f64),
                    )
                });
            }
            Key {
                key,
                state: WEnum::Value(action),
                ..
            } => {
                // Wayland supplies evdev codes; XKB keycodes start at 8.
                let key = xkb::Keycode::new(key.saturating_add(8));
                if action == wl_keyboard::KeyState::Pressed {
                    if let Some(event) = keys.press(key, Instant::now()) {
                        state.outcome.inputs.push(event);
                    }
                } else if keys.repeating.is_some_and(|(k, _)| k == key) {
                    keys.repeating = None;
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlPointer, ()> for LayerShellState {
    fn event(
        state: &mut Self,
        pointer: &WlPointer,
        event: wl_pointer::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                surface,
                surface_x,
                surface_y,
                ..
            } => {
                if let Some(&host_id) = state.surface_to_host.get(&surface.id()) {
                    state.pointer_host = Some(host_id);
                    state.pending_scroll.reset();
                    state.outcome.inputs.push(LayerShellInput::Enter {
                        host_id,
                        x: surface_x,
                        y: surface_y,
                    });
                }
            }
            wl_pointer::Event::Leave { surface, .. } => {
                if let Some(&host_id) = state.surface_to_host.get(&surface.id())
                    && state.pointer_host == Some(host_id)
                {
                    state.pointer_host = None;
                    state.pending_scroll.reset();
                    state
                        .outcome
                        .inputs
                        .push(LayerShellInput::Leave { host_id });
                }
            }
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                if let Some(host_id) = state.pointer_host {
                    state.outcome.inputs.push(LayerShellInput::Motion {
                        host_id,
                        x: surface_x,
                        y: surface_y,
                    });
                }
            }
            wl_pointer::Event::Button {
                button,
                state: btn_state,
                ..
            } => {
                if let Some(host_id) = state.pointer_host
                    && let WEnum::Value(btn_state) = btn_state
                {
                    let mask = map_evdev_button(button);
                    if mask != 0 {
                        state.outcome.inputs.push(LayerShellInput::Button {
                            host_id,
                            button_mask: mask,
                            pressed: btn_state == ButtonState::Pressed,
                        });
                    }
                }
            }
            wl_pointer::Event::Axis { axis, value, .. } => {
                if state.pointer_host.is_some()
                    && let WEnum::Value(axis) = axis
                {
                    state.pending_scroll.record_axis(axis, value);
                    if pointer.version() < 5 {
                        state.flush_scroll();
                    }
                }
            }
            wl_pointer::Event::AxisSource {
                axis_source: WEnum::Value(source),
            } => {
                if state.pointer_host.is_some() {
                    state.pending_scroll.record_source(source);
                }
            }
            // Note: `wl_seat` is currently bound at v5 max; bumping it to v8+
            // requires handling `wl_pointer::Event::AxisValue120` here as well.
            wl_pointer::Event::AxisDiscrete {
                axis: WEnum::Value(axis),
                discrete,
            } => {
                if state.pointer_host.is_some() {
                    state.pending_scroll.record_discrete(axis, discrete);
                }
            }
            wl_pointer::Event::Frame => {
                state.flush_scroll();
            }
            _ => {}
        }
    }
}

impl Dispatch<WlCallback, ObjectId> for LayerShellState {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        _: wl_callback::Event,
        surface_id: &ObjectId,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // A remapped overlay keeps its host ID but gets a new wl_surface.
        if let Some(&id) = state.surface_to_host.get(surface_id)
            && let Some(rec) = state.surfaces.get_mut(&id)
        {
            rec.frame_pending = false;
            state.outcome.frames.push(id);
        }
    }
}

impl Dispatch<WlSurface, u64> for LayerShellState {
    fn event(
        state: &mut Self,
        surface: &WlSurface,
        event: wl_surface::Event,
        host_id: &u64,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if state.surface_to_host.get(&surface.id()) != Some(host_id) {
            return;
        }
        match event {
            wl_surface::Event::Enter { output } => {
                let out_id = output.id();
                if let Some(rec) = state.surfaces.get_mut(host_id)
                    && !rec.outputs.contains(&out_id)
                {
                    rec.outputs.push(out_id);
                    state.recompute_surface_scale(*host_id);
                }
            }
            wl_surface::Event::Leave { output } => {
                let out_id = output.id();
                if let Some(rec) = state.surfaces.get_mut(host_id) {
                    rec.outputs.retain(|id| id != &out_id);
                    state.recompute_surface_scale(*host_id);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, u64> for LayerShellState {
    fn event(
        state: &mut Self,
        layer_surface: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        host_id: &u64,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                layer_surface.ack_configure(serial);
                if let Some(rec) = state.surfaces.get_mut(host_id) {
                    rec.configured = true;
                    rec.configured_width = width;
                    rec.configured_height = height;
                }
                state.outcome.configures.push(LayerShellConfigure {
                    host_id: *host_id,
                    width,
                    height,
                });
            }
            zwlr_layer_surface_v1::Event::Closed => {
                if let Some(rec) = state.surfaces.get_mut(host_id) {
                    rec.closed = true;
                }
                state.outcome.closed.push(*host_id);
            }
            _ => {}
        }
    }
}

#[derive(Default)]
struct PumpState {
    armed: bool,
    stop: bool,
}

/// Zero-busy-wait background `poll(2)` waiter for the layer-shell Wayland socket.
///
/// The waiter never touches the `EventQueue`; it only blocks until the Wayland fd is readable,
/// then wakes the main thread via `EventLoopProxy::send_event(LinuxEvent::LayerShellDispatch)`
/// and waits until the main thread finishes draining and calls [`LayerShellPump::rearm`].
struct LayerShellPump {
    stop_fd: RawFd,
    sync: Arc<(Mutex<PumpState>, Condvar)>,
    join: Option<JoinHandle<()>>,
}

impl LayerShellPump {
    fn start(wl_fd: RawFd, proxy: EventLoopProxy<LinuxEvent>) -> Result<Self, String> {
        let stop_fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if stop_fd < 0 {
            return Err(format!(
                "eventfd failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        let sync = Arc::new((
            Mutex::new(PumpState {
                armed: true,
                stop: false,
            }),
            Condvar::new(),
        ));
        let thread_sync = Arc::clone(&sync);
        let join = std::thread::Builder::new()
            .name("lynx-layer-shell-poll".to_owned())
            .spawn(move || {
                loop {
                    {
                        let (lock, cv) = &*thread_sync;
                        let Ok(mut st) = lock.lock() else {
                            break;
                        };
                        while !st.armed && !st.stop {
                            st = match cv.wait(st) {
                                Ok(guard) => guard,
                                Err(_) => return,
                            };
                        }
                        if st.stop {
                            break;
                        }
                        st.armed = false;
                    }

                    let mut pfds = [
                        libc::pollfd {
                            fd: wl_fd,
                            events: libc::POLLIN,
                            revents: 0,
                        },
                        libc::pollfd {
                            fd: stop_fd,
                            events: libc::POLLIN,
                            revents: 0,
                        },
                    ];
                    let rc = unsafe { libc::poll(pfds.as_mut_ptr(), 2, -1) };
                    if rc < 0 {
                        let err = std::io::Error::last_os_error();
                        if err.kind() == std::io::ErrorKind::Interrupted {
                            let (lock, _) = &*thread_sync;
                            if let Ok(mut st) = lock.lock() {
                                st.armed = true;
                            }
                            continue;
                        }
                        break;
                    }
                    if (pfds[1].revents & libc::POLLIN) != 0 {
                        break;
                    }
                    if (pfds[0].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
                        break;
                    }
                    if (pfds[0].revents & libc::POLLIN) != 0
                        && proxy.send_event(LinuxEvent::LayerShellDispatch).is_err()
                    {
                        break;
                    }
                }
            })
            .map_err(|err| {
                unsafe { libc::close(stop_fd) };
                format!("failed to spawn layer-shell poll thread: {err}")
            })?;

        Ok(Self {
            stop_fd,
            sync,
            join: Some(join),
        })
    }

    fn rearm(&self) {
        let (lock, cv) = &*self.sync;
        if let Ok(mut st) = lock.lock()
            && !st.stop
        {
            st.armed = true;
            cv.notify_one();
        }
    }
}

impl Drop for LayerShellPump {
    fn drop(&mut self) {
        {
            let (lock, cv) = &*self.sync;
            if let Ok(mut st) = lock.lock() {
                st.stop = true;
                cv.notify_all();
            }
        }
        let val: u64 = 1;
        unsafe {
            libc::write(
                self.stop_fd,
                (&val as *const u64).cast::<c_void>(),
                std::mem::size_of::<u64>(),
            );
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        unsafe {
            libc::close(self.stop_fd);
        }
    }
}

/// Owned handle to a configured `zwlr_layer_surface_v1` + `wl_surface`.
pub(crate) struct LayerSurfaceHandle {
    pub wl_surface: WlSurface,
    pub layer_surface: ZwlrLayerSurfaceV1,
    pub wl_display_ptr: *mut c_void,
    pub wl_surface_ptr: *mut c_void,
    anchor: OverlayAnchor,
    focusable: bool,
    layer_shell_version: u32,
    pub logical_width: f64,
    pub logical_height: f64,
    pub scale: i32,
}

impl LayerSurfaceHandle {
    pub(crate) fn apply_properties_and_commit(&self) {
        let (wl_anchor, (top, right, bottom, left)) = layer_shell_anchor_and_margin(self.anchor);
        if self.layer_shell_version >= 2 {
            // Re-assert `Layer::Overlay` on every configure/remap because compositors such as
            // Smithay/niri reset cached layer-surface state (including `layer` back to
            // `Background`) when unmapped via a null buffer commit.
            self.layer_surface.set_layer(Layer::Overlay);
        }
        self.layer_surface.set_anchor(wl_anchor);
        self.layer_surface.set_margin(top, right, bottom, left);
        self.layer_surface.set_exclusive_zone(0);
        self.layer_surface.set_size(
            self.logical_width.round().max(1.0) as u32,
            self.logical_height.round().max(1.0) as u32,
        );
        self.layer_surface
            .set_keyboard_interactivity(keyboard_interactivity(
                self.focusable,
                self.layer_shell_version,
            ));
        if self.scale > 1 {
            self.wl_surface.set_buffer_scale(self.scale);
        }
        self.wl_surface.commit();
    }

    pub(crate) fn set_size_and_commit(&mut self, width: f64, height: f64) {
        self.logical_width = width.max(1.0);
        self.logical_height = height.max(1.0);
        self.layer_surface.set_size(
            self.logical_width.round().max(1.0) as u32,
            self.logical_height.round().max(1.0) as u32,
        );
        self.wl_surface.commit();
    }

    pub(crate) fn set_buffer_scale(&mut self, scale: i32) {
        self.scale = scale.max(1);
        self.wl_surface.set_buffer_scale(self.scale);
    }

    pub(crate) fn unmap(&self) {
        self.wl_surface.attach(None, 0, 0);
        self.wl_surface.commit();
    }

    pub(crate) fn destroy(&self) {
        self.layer_surface.destroy();
        self.wl_surface.destroy();
    }
}

/// Shared Wayland connection + `zwlr_layer_shell_v1` event queue integrated with `winit`.
///
/// Field drop order matters: `pump` is dropped before `event_queue` and `connection` so the poll
/// thread always exits while `wl_fd` is still open.
pub(crate) struct LayerShellSession {
    pump: LayerShellPump,
    event_queue: EventQueue<LayerShellState>,
    state: LayerShellState,
    wl_fd: RawFd,
    connection: Connection,
}

impl LayerShellSession {
    pub(crate) fn request_text(&mut self, id: u64, enabled: bool) -> Option<(u64, WindowInput)> {
        let surface = self.state.surfaces.get_mut(&id)?;
        surface.text_requested = enabled;
        // Local blur can happen without any further Wayland socket activity.
        let clear = self.state.sync_text_input();
        self.flush();
        clear
    }

    pub(crate) fn set_caret(&mut self, id: u64, rect: (i32, i32, i32, i32)) {
        let Some(surface) = self.state.surfaces.get_mut(&id) else {
            return;
        };
        if surface.caret == Some(rect) {
            return;
        }
        surface.caret = Some(rect);
        if self.state.ime.host == Some(id)
            && let Some(input) = &self.state.text_input
        {
            input.set_cursor_rectangle(rect.0, rect.1, rect.2, rect.3);
            input.commit();
            self.flush();
        }
    }
    pub(crate) fn repeat_deadline(&self) -> Option<Instant> {
        self.state.keys.repeating.map(|(_, deadline)| deadline)
    }

    pub(crate) fn repeat_key(&mut self, now: Instant) -> Option<(u64, Input)> {
        self.state.keys.repeat_key(now)
    }
    pub(crate) fn connect(proxy: EventLoopProxy<LinuxEvent>) -> Result<Self, String> {
        let connection = Connection::connect_to_env()
            .map_err(|err| format!("failed to connect to Wayland display: {err}"))?;
        let mut event_queue = connection.new_event_queue::<LayerShellState>();
        let qh = event_queue.handle();
        let mut state = LayerShellState::new(proxy.clone());
        let _registry = connection.display().get_registry(&qh, ());
        event_queue
            .roundtrip(&mut state)
            .map_err(|err| format!("Wayland registry roundtrip failed: {err}"))?;
        // Collect initial output modes, scale factors and seat capabilities.
        let _ = event_queue.roundtrip(&mut state);

        if state.compositor.is_none() {
            return Err("Wayland compositor missing wl_compositor global".to_owned());
        }
        if state.layer_shell.is_none() {
            return Err("Wayland compositor missing zwlr_layer_shell_v1 global".to_owned());
        }

        let wl_fd = connection.as_fd().as_raw_fd();
        let pump = LayerShellPump::start(wl_fd, proxy)?;

        Ok(Self {
            pump,
            event_queue,
            state,
            wl_fd,
            connection,
        })
    }

    /// Creates a `zwlr_layer_surface_v1` on `Layer::Overlay`, performs the initial empty commit,
    /// and waits for the compositor's initial `configure` event (calling `ack_configure`).
    pub(crate) fn create_surface(
        &mut self,
        host_id: u64,
        namespace: String,
        (width, height): (f64, f64),
        anchor: OverlayAnchor,
        focusable: bool,
        text_requested: bool,
    ) -> Result<LayerSurfaceHandle, String> {
        let compositor = self
            .state
            .compositor
            .as_ref()
            .ok_or_else(|| "missing wl_compositor".to_owned())?
            .clone();
        let layer_shell = self
            .state
            .layer_shell
            .as_ref()
            .ok_or_else(|| "missing zwlr_layer_shell_v1".to_owned())?
            .clone();
        let layer_shell_version = layer_shell.version();

        let wl_display_ptr = self.connection.display().id().as_ptr().cast::<c_void>();
        if wl_display_ptr.is_null() {
            return Err("wayland-client backend does not expose native wl_display ptr".to_owned());
        }

        let qh = self.event_queue.handle();
        let wl_surface = compositor.create_surface(&qh, host_id);
        let wl_surface_ptr = wl_surface.id().as_ptr().cast::<c_void>();
        if wl_surface_ptr.is_null() {
            wl_surface.destroy();
            return Err("wayland-client backend does not expose native wl_surface ptr".to_owned());
        }

        let layer_surface = layer_shell.get_layer_surface(
            &wl_surface,
            None,
            Layer::Overlay,
            namespace,
            &qh,
            host_id,
        );

        let initial_w = width.max(1.0);
        let initial_h = height.max(1.0);
        let handle = LayerSurfaceHandle {
            wl_surface,
            layer_surface,
            wl_display_ptr,
            wl_surface_ptr,
            anchor,
            focusable,
            layer_shell_version,
            logical_width: initial_w,
            logical_height: initial_h,
            scale: 1,
        };

        self.state
            .surface_to_host
            .insert(handle.wl_surface.id(), host_id);
        self.state.surfaces.insert(
            host_id,
            SurfaceRecord {
                buffers: Vec::new(),
                waiting_for_buffer: false,
                text_requested,
                caret: None,
                frame_pending: false,
                host_id,
                configured: false,
                configured_width: 0,
                configured_height: 0,
                closed: false,
                outputs: Vec::new(),
                scale: 1,
            },
        );

        // Initial commit with NO buffer attached — compositor responds with `configure`.
        handle.apply_properties_and_commit();
        let handshake = self.event_queue.roundtrip(&mut self.state);

        // Some compositors deliver `configure` right after the first roundtrip reply.
        if handshake.is_ok()
            && !self
                .state
                .surfaces
                .get(&host_id)
                .is_some_and(|r| r.configured || r.closed)
        {
            let _ = self.event_queue.roundtrip(&mut self.state);
        }

        self.state.outcome.consume_initial_configure(host_id);
        // The roundtrip may have drained the socket while queuing other
        // windows' events. Dispatch them even if the pump sees no more data.
        let _ = self.state.proxy.send_event(LinuxEvent::LayerShellDispatch);
        handshake.map_err(|err| {
            self.remove_surface_state(host_id, &handle.wl_surface.id());
            handle.destroy();
            format!("layer-shell initial configure roundtrip failed: {err}")
        })?;
        let (configured, closed, cw, ch, scale) = match self.state.surfaces.get(&host_id) {
            Some(rec) => (
                rec.configured,
                rec.closed,
                rec.configured_width,
                rec.configured_height,
                rec.scale,
            ),
            None => (false, true, 0, 0, 1),
        };
        if closed || !configured {
            self.remove_surface_state(host_id, &handle.wl_surface.id());
            handle.destroy();
            return Err("compositor did not configure zwlr_layer_surface_v1".to_owned());
        }

        let mut handle = handle;
        if cw > 0 && ch > 0 {
            handle.logical_width = cw as f64;
            handle.logical_height = ch as f64;
        }
        if scale > 1 {
            handle.set_buffer_scale(scale);
        }

        let _ = self.event_queue.flush();
        self.pump.rearm();
        Ok(handle)
    }

    pub(crate) fn refresh_rate_millihertz(&self, host_id: u64) -> Option<u32> {
        self.state
            .surfaces
            .get(&host_id)?
            .outputs
            .iter()
            .filter_map(|output| self.state.outputs.get(output)?.refresh_millihertz)
            .max()
    }

    pub(crate) fn has_shm(&self) -> bool {
        self.state.shm.is_some()
    }

    pub(crate) fn present_software(
        &mut self,
        id: u64,
        surface: &LayerSurfaceHandle,
        pixels: &[u32],
        width: usize,
        height: usize,
    ) -> std::io::Result<bool> {
        let Some(rec) = self.state.surfaces.get_mut(&id) else {
            return Ok(false);
        };
        let scale = surface.scale.max(1) as f64;
        if rec.closed
            || width != (surface.logical_width * scale).round() as usize
            || height != (surface.logical_height * scale).round() as usize
        {
            return Ok(false);
        }
        let bytes = bytemuck::cast_slice::<u32, u8>(pixels);
        let len =
            i32::try_from(bytes.len()).map_err(|_| std::io::Error::other("SHM frame too large"))?;
        if len == 0 || width.checked_mul(height) != Some(pixels.len()) {
            return Err(std::io::Error::other("invalid SHM frame"));
        }
        let size = (width as i32, height as i32);
        // Never overwrite compositor-owned storage. A release retries the
        // newest frame if both slots were busy when the renderer notified us.
        rec.buffers.retain(|b| b.busy || b.size == size);
        if rec.buffers.iter().all(|b| b.busy) {
            if rec.buffers.len() == 2 {
                rec.waiting_for_buffer = true;
                return Ok(false);
            }
            let shm = self
                .state
                .shm
                .as_ref()
                .ok_or_else(|| std::io::Error::other("missing wl_shm"))?;
            // SAFETY: the name is NUL terminated and a successful call returns a new owned fd.
            let fd = unsafe { libc::memfd_create(c"lynx-overlay".as_ptr(), libc::MFD_CLOEXEC) };
            if fd < 0 {
                return Err(std::io::Error::last_os_error());
            }
            let file = unsafe { File::from_raw_fd(fd) };
            file.set_len(len as u64)?;
            let qh = self.event_queue.handle();
            let pool = shm.create_pool(file.as_fd(), len, &qh, ());
            let buffer = pool.create_buffer(
                0,
                size.0,
                size.1,
                size.0 * 4,
                wl_shm::Format::Argb8888,
                &qh,
                id,
            );
            pool.destroy();
            rec.buffers.push(ShmBuffer {
                file,
                buffer,
                size,
                busy: false,
            });
        }
        let slot = rec
            .buffers
            .iter_mut()
            .find(|b| !b.busy)
            .expect("free SHM buffer");
        slot.file.write_all_at(bytes, 0)?;
        slot.busy = true;
        rec.waiting_for_buffer = false;
        let wl = &surface.wl_surface;
        wl.attach(Some(&slot.buffer), 0, 0);
        if wl.version() >= 4 {
            wl.damage_buffer(0, 0, size.0, size.1);
        } else {
            wl.damage(0, 0, i32::MAX, i32::MAX);
        }
        wl.commit();
        self.flush();
        Ok(true)
    }

    pub(crate) fn request_frame(&mut self, host_id: u64, surface: &LayerSurfaceHandle) {
        if let Some(rec) = self.state.surfaces.get_mut(&host_id)
            && !rec.frame_pending
            && !rec.closed
        {
            // The next swap or SHM submission commits this request. Never force an empty commit
            // or accumulate callbacks when the compositor stops drawing a surface.
            surface
                .wl_surface
                .frame(&self.event_queue.handle(), surface.wl_surface.id());
            rec.frame_pending = true;
        }
    }

    pub(crate) fn has_outputs(&self) -> bool {
        !self.state.outputs.is_empty()
    }

    pub(crate) fn remove_surface_state(&mut self, host_id: u64, surface_id: &ObjectId) {
        if self.state.text_focus == Some(host_id) {
            self.state.text_focus = None;
        }
        if self.state.ime.host == Some(host_id) {
            if let Some(input) = &self.state.text_input {
                input.disable();
                input.commit();
            }
            self.state.ime = Composition::default();
        }
        if self.state.keys.host == Some(host_id) {
            self.state.keys.host = None;
            self.state.keys.repeating = None;
        }
        self.state.surfaces.remove(&host_id);
        self.state.surface_to_host.remove(surface_id);
        if self.state.pointer_host == Some(host_id) {
            self.state.pointer_host = None;
            self.state.pending_scroll.reset();
        }
    }

    pub(crate) fn flush(&self) {
        let _ = self.connection.flush();
    }

    pub(crate) fn dispatch(&mut self) -> DispatchOutcome {
        let _ = self.event_queue.dispatch_pending(&mut self.state);
        loop {
            let mut pfd = libc::pollfd {
                fd: self.wl_fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let rc = unsafe { libc::poll(&mut pfd, 1, 0) };
            if rc <= 0 || (pfd.revents & libc::POLLIN) == 0 {
                break;
            }
            let Some(guard) = self.event_queue.prepare_read() else {
                let _ = self.event_queue.dispatch_pending(&mut self.state);
                continue;
            };
            match guard.read() {
                Ok(n) if n > 0 => {
                    let _ = self.event_queue.dispatch_pending(&mut self.state);
                }
                Ok(_) => break,
                Err(WaylandError::Io(ref err)) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    break;
                }
                Err(err) => {
                    eprintln!("[lynx-host] layer-shell Wayland read error: {err}");
                    break;
                }
            }
        }
        let _ = self.event_queue.flush();
        self.pump.rearm();
        self.state.take_outcome()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ime_batch_commits_once_before_the_next_preedit() {
        let mut ime = Composition {
            host: Some(7),
            commit: Some("你".into()),
            preedit: Some("hao".into()),
            ..Default::default()
        };
        let mut outcome = DispatchOutcome::default();
        ime.done(&mut outcome);
        ime.done(&mut outcome);
        assert!(matches!(
            outcome.inputs.as_slice(),
            [
                LayerShellInput::Keyboard { host_id: 7, event: Window(WindowInput::Text(a)) },
                LayerShellInput::Keyboard { host_id: 7, event: Window(WindowInput::Preedit(b)) },
                LayerShellInput::Keyboard { host_id: 7, event: Window(WindowInput::Preedit(c)) },
            ] if a == "你" && b == "hao" && c.is_empty()
        ));
    }

    #[test]
    fn same_surface_blur_clears_preedit_immediately_and_refocus_starts_clean() {
        let mut ime = Composition::default();
        let mut outcome = DispatchOutcome::default();
        assert_eq!(ime.retarget(Some(7)), None);
        ime.preedit = Some("ni".into());
        ime.done(&mut outcome);
        assert!(
            matches!(outcome.inputs.as_slice(), [LayerShellInput::Keyboard {
            host_id: 7, event: Window(WindowInput::Preedit(s))
        }] if s == "ni")
        );
        outcome.inputs.clear();
        assert_eq!(ime.retarget(Some(7)), None);
        ime.commit = Some("你".into());
        ime.preedit = Some("hao".into());
        assert_eq!(
            ime.retarget(None),
            Some((7, WindowInput::Preedit(String::new())))
        );
        assert_eq!(ime.retarget(None), None);
        assert_eq!(ime.retarget(Some(7)), None);
        ime.done(&mut outcome);
        assert!(
            matches!(outcome.inputs.as_slice(), [LayerShellInput::Keyboard {
            host_id: 7, event: Window(WindowInput::Preedit(s))
        }] if s.is_empty())
        );
        assert_eq!(ime.retarget(None), None);
    }

    #[test]
    fn initial_configure_preserves_other_windows_events() {
        let mut outcome = DispatchOutcome::default();
        for host_id in [1, 2] {
            outcome.configures.push(LayerShellConfigure {
                host_id,
                width: 320,
                height: 240,
            });
        }
        outcome.frames.push(1);
        outcome.inputs.push(LayerShellInput::Keyboard {
            host_id: 1,
            event: Window(WindowInput::Text("你".into())),
        });
        outcome.consume_initial_configure(2);
        assert!(
            matches!(outcome.inputs.as_slice(), [LayerShellInput::Keyboard { host_id: 1, event: Window(WindowInput::Text(s)) }] if s == "你")
        );
        assert_eq!(outcome.frames, [1]);
        assert!(matches!(
            outcome.configures.as_slice(),
            [LayerShellConfigure { host_id: 1, .. }]
        ));
    }

    fn us_keyboard() -> Keyboard {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let map = xkb::Keymap::new_from_names(
            &context,
            "",
            "",
            "us",
            "",
            None,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .unwrap();
        Keyboard {
            layout: Some(xkb::State::new(&map)),
            timing: Some((Duration::from_millis(400), Duration::from_millis(40))),
            ..Keyboard::default()
        }
    }

    #[test]
    fn shift_preserves_backspace_repeat_deadline() {
        let mut keys = us_keyboard();
        keys.host = Some(1);
        let now = Instant::now();
        keys.press(22u32.into(), now);
        let deadline = keys.repeating.unwrap().1;
        assert!(keys.press(50u32.into(), now).is_none());
        let layout = keys.layout.as_mut().unwrap();
        let shift = 1 << layout.get_keymap().mod_get_index(xkb::MOD_NAME_SHIFT);
        layout.update_mask(shift, 0, 0, 0, 0, 0);
        assert_eq!(
            keys.repeat_key(deadline),
            Some((1, Window(WindowInput::Backspace)))
        );
        keys.layout.as_mut().unwrap().update_mask(0, 0, 0, 0, 0, 0);
        assert_eq!(
            keys.repeat_key(deadline + Duration::from_millis(40)),
            Some((1, Window(WindowInput::Backspace)))
        );
    }

    #[test]
    fn untranslatable_repeat_stops_timer() {
        let mut keys = us_keyboard();
        keys.host = Some(1);
        keys.press(22u32.into(), Instant::now());
        let deadline = keys.repeating.unwrap().1;
        let layout = keys.layout.as_mut().unwrap();
        let ctrl = 1 << layout.get_keymap().mod_get_index(xkb::MOD_NAME_CTRL);
        layout.update_mask(ctrl, 0, 0, 0, 0, 0);
        assert_eq!(keys.repeat_key(deadline), None);
        assert!(keys.repeating.is_none());
    }

    #[test]
    fn editing_keys_remain_internal_through_repeat() {
        let mut keys = us_keyboard();
        keys.host = Some(1);
        for (code, expected) in [
            (119u32, Input::Delete),
            (113, Input::Left),
            (114, Input::Right),
            (110, Input::Home),
            (115, Input::End),
        ] {
            let Some(LayerShellInput::Keyboard { event, .. }) =
                keys.press(code.into(), Instant::now())
            else {
                panic!("missing editing key")
            };
            assert_eq!(event, expected);
            assert_eq!(
                keys.repeat_key(keys.repeating.unwrap().1),
                Some((1, expected))
            );
        }
    }

    #[test]
    fn keyboard_routes_only_to_focus_and_cancels_repeat_on_leave() {
        let mut keys = us_keyboard();
        let map = keys.layout.as_ref().unwrap().get_keymap();
        let now = Instant::now();
        assert!(keys.press(38u32.into(), now).is_none());
        keys.host = Some(12);
        let ctrl = 1 << map.mod_get_index(xkb::MOD_NAME_CTRL);
        keys.layout
            .as_mut()
            .unwrap()
            .update_mask(ctrl, 0, 0, 0, 0, 0);
        assert_eq!(
            keys.translate(57u32.into()),
            Some(Window(WindowInput::Ctrl('n')))
        );
        assert_eq!(
            keys.translate(33u32.into()),
            Some(Window(WindowInput::Ctrl('p')))
        );
        keys.layout.as_mut().unwrap().update_mask(0, 0, 0, 0, 0, 0);
        assert_eq!(
            keys.translate(57u32.into()),
            Some(Window(WindowInput::Text("n".into())))
        );
        for (code, expected) in [
            (38u32, Window(WindowInput::Text("a".into()))),
            (36, Window(WindowInput::Enter)),
            (9, Window(WindowInput::Escape)),
            (111, Window(WindowInput::Up)),
            (116, Window(WindowInput::Down)),
            (22, Window(WindowInput::Backspace)),
        ] {
            assert!(
                matches!(keys.press(code.into(), now), Some(LayerShellInput::Keyboard {host_id: 12, event}) if event == expected)
            );
        }
        assert_eq!(keys.repeating.unwrap().1, now + Duration::from_millis(400));
        let mut outcome = DispatchOutcome::default();
        keys.blur(&mut outcome);
        assert!(keys.repeating.is_none());
        assert!(matches!(
            outcome.inputs.as_slice(),
            [LayerShellInput::Keyboard {
                host_id: 12,
                event: Window(WindowInput::FocusLost)
            }]
        ));
    }

    #[test]
    fn follows_only_current_output_modes_and_clears_unknown_refresh() {
        use wl_output::Mode;
        let mut output = OutputInfo {
            scale: 1,
            refresh_millihertz: None,
        };
        output.update_mode(WEnum::Value(Mode::Current | Mode::Preferred), 144_050);
        output.update_mode(WEnum::Value(Mode::Preferred), 60_000);
        assert_eq!(output.refresh_millihertz, Some(144_050));
        output.update_mode(WEnum::Value(Mode::Current), 59_997);
        assert_eq!(output.refresh_millihertz, Some(59_997));
        output.update_mode(WEnum::Value(Mode::Current), 0);
        assert_eq!(output.refresh_millihertz, None);
    }

    #[test]
    fn maps_all_nine_anchors_and_signed_margins() {
        assert_eq!(
            layer_shell_anchor_and_margin(OverlayAnchor::new(ScreenAnchor::TopLeft, 12.0, 24.0)),
            (Anchor::Top | Anchor::Left, (24, 0, 0, 12))
        );
        assert_eq!(
            layer_shell_anchor_and_margin(OverlayAnchor::new(ScreenAnchor::Top, 0.0, 20.0)),
            (Anchor::Top, (20, 0, 0, 0))
        );
        assert_eq!(
            layer_shell_anchor_and_margin(OverlayAnchor::new(ScreenAnchor::Top, 15.0, 20.0)),
            (Anchor::Top, (20, 0, 0, 15))
        );
        assert_eq!(
            layer_shell_anchor_and_margin(OverlayAnchor::new(ScreenAnchor::Top, -15.0, 20.0)),
            (Anchor::Top, (20, 15, 0, 0))
        );
        assert_eq!(
            layer_shell_anchor_and_margin(OverlayAnchor::new(ScreenAnchor::TopRight, 10.0, 48.0)),
            (Anchor::Top | Anchor::Right, (48, 10, 0, 0))
        );
        assert_eq!(
            layer_shell_anchor_and_margin(OverlayAnchor::new(ScreenAnchor::Left, 16.0, -8.0)),
            (Anchor::Left, (0, 0, 8, 16))
        );
        assert_eq!(
            layer_shell_anchor_and_margin(OverlayAnchor::new(ScreenAnchor::Center, 10.0, -6.0)),
            (Anchor::empty(), (0, 0, 6, 10))
        );
        assert_eq!(
            layer_shell_anchor_and_margin(OverlayAnchor::new(ScreenAnchor::Right, 16.0, 12.0)),
            (Anchor::Right, (12, 16, 0, 0))
        );
        assert_eq!(
            layer_shell_anchor_and_margin(OverlayAnchor::new(ScreenAnchor::BottomLeft, 8.0, 32.0)),
            (Anchor::Bottom | Anchor::Left, (0, 0, 32, 8))
        );
        assert_eq!(
            layer_shell_anchor_and_margin(OverlayAnchor::new(ScreenAnchor::Bottom, 0.0, 48.0)),
            (Anchor::Bottom, (0, 0, 48, 0))
        );
        assert_eq!(
            layer_shell_anchor_and_margin(OverlayAnchor::new(ScreenAnchor::Bottom, -20.0, 48.0)),
            (Anchor::Bottom, (0, 20, 48, 0))
        );
        assert_eq!(
            layer_shell_anchor_and_margin(OverlayAnchor::new(
                ScreenAnchor::BottomRight,
                14.0,
                28.0
            )),
            (Anchor::Bottom | Anchor::Right, (0, 14, 28, 0))
        );
    }

    #[test]
    fn non_focusable_uses_none_interactivity_and_focusable_respects_version() {
        assert_eq!(
            keyboard_interactivity(false, 4),
            KeyboardInteractivity::None
        );
        assert_eq!(
            keyboard_interactivity(false, 1),
            KeyboardInteractivity::None
        );
        assert_eq!(
            keyboard_interactivity(true, 4),
            KeyboardInteractivity::OnDemand
        );
        assert_eq!(
            keyboard_interactivity(true, 3),
            KeyboardInteractivity::Exclusive
        );
    }

    #[test]
    fn rounds_and_sanitizes_non_finite_offsets() {
        assert_eq!(
            layer_shell_anchor_and_margin(OverlayAnchor::new(
                ScreenAnchor::BottomRight,
                f64::NAN,
                f64::INFINITY
            )),
            (Anchor::Bottom | Anchor::Right, (0, 0, 0, 0))
        );
    }

    #[test]
    fn pending_scroll_discrete_wheel_preserves_axis_units_and_scroll_factor() {
        let mut pending = PendingScroll::default();
        pending.record_source(AxisSource::Wheel);
        pending.record_axis(Axis::VerticalScroll, 15.0);
        pending.record_discrete(Axis::VerticalScroll, 1);
        assert!(matches!(
            pending.take_scroll(7),
            Some(LayerShellInput::Scroll {
                host_id: 7,
                dx,
                dy,
                precise: false,
            }) if dx == 0.0 && dy == 15.0
        ));
        assert!(pending.take_scroll(7).is_none());

        // Compositor-configured scroll_factor (e.g. 2x -> 30.0 per detent) is preserved.
        pending.record_source(AxisSource::Wheel);
        pending.record_axis(Axis::VerticalScroll, 30.0);
        pending.record_discrete(Axis::VerticalScroll, 1);
        assert!(matches!(
            pending.take_scroll(7),
            Some(LayerShellInput::Scroll {
                host_id: 7,
                dx,
                dy,
                precise: false,
            }) if dx == 0.0 && dy == 30.0
        ));

        // Fallback when axis value is zero but discrete step is reported.
        pending.record_discrete(Axis::VerticalScroll, -1);
        assert!(matches!(
            pending.take_scroll(7),
            Some(LayerShellInput::Scroll {
                host_id: 7,
                dx,
                dy,
                precise: false,
            }) if dx == 0.0 && dy == -WAYLAND_WHEEL_DETENT_UNITS
        ));
    }

    #[test]
    fn pending_scroll_high_res_wheel_does_not_double_count_on_detent_frame() {
        let mut pending = PendingScroll::default();
        let mut total = 0.0;
        for step in 0..4 {
            pending.record_source(AxisSource::Wheel);
            pending.record_axis(Axis::VerticalScroll, 3.75);
            if step == 3 {
                pending.record_discrete(Axis::VerticalScroll, 1);
            }
            let Some(LayerShellInput::Scroll { dy, precise, .. }) = pending.take_scroll(1) else {
                panic!("expected scroll event on micro-step {step}");
            };
            assert!(!precise);
            assert_eq!(dy, 3.75);
            total += dy;
        }
        assert_eq!(total, WAYLAND_WHEEL_DETENT_UNITS);
    }

    #[test]
    fn pending_scroll_touchpad_combined_axes_and_v4_fallback() {
        let mut pending = PendingScroll::default();
        pending.record_source(AxisSource::Finger);
        pending.record_axis(Axis::HorizontalScroll, -4.5);
        pending.record_axis(Axis::VerticalScroll, 12.25);
        assert!(matches!(
            pending.take_scroll(3),
            Some(LayerShellInput::Scroll {
                host_id: 3,
                dx,
                dy,
                precise: true,
            }) if dx == -4.5 && dy == 12.25
        ));

        // Continuous source is also precise.
        pending.record_source(AxisSource::Continuous);
        pending.record_axis(Axis::VerticalScroll, 6.0);
        assert!(matches!(
            pending.take_scroll(3),
            Some(LayerShellInput::Scroll {
                dy,
                precise: true,
                ..
            }) if dy == 6.0
        ));

        // v1-v4 servers emit Axis without AxisSource or Frame; immediate flush stays precise.
        pending.record_axis(Axis::VerticalScroll, 10.0);
        assert!(matches!(
            pending.take_scroll(3),
            Some(LayerShellInput::Scroll {
                dy,
                precise: true,
                ..
            }) if dy == 10.0
        ));
    }

    #[test]
    fn pending_scroll_reset_clears_partial_frame_state() {
        let mut pending = PendingScroll::default();
        pending.record_source(AxisSource::Wheel);
        pending.record_discrete(Axis::VerticalScroll, 1);
        pending.reset();
        assert!(pending.take_scroll(5).is_none());

        // Subsequent touchpad scroll must not inherit stale wheel source/discrete state.
        pending.record_source(AxisSource::Finger);
        pending.record_axis(Axis::VerticalScroll, 2.5);
        assert!(matches!(
            pending.take_scroll(5),
            Some(LayerShellInput::Scroll {
                dy,
                precise: true,
                ..
            }) if dy == 2.5
        ));
    }
}
