//! Native Wayland `zwlr_layer_shell_v1` backend for floating overlay windows.
//!
//! When an app opens a window with `WindowConfig::overlay_anchor` set on a Wayland compositor
//! that advertises `zwlr_layer_shell_v1` (such as `niri`, Sway, Hyprland, or KWin) and EGL is
//! available, this module creates a `zwlr_layer_surface_v1` on `Layer::Overlay` instead of a
//! `winit` `xdg_toplevel`. Rendering reuses `linux_egl::EglWindow` directly on the same
//! `wl_display` / `wl_surface`.

use std::collections::HashMap;
use std::ffi::c_void;
use std::os::fd::{AsFd, AsRawFd, RawFd};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use wayland_client::backend::{ObjectId, WaylandError};
use wayland_client::protocol::wl_callback::{self, WlCallback};
use wayland_client::protocol::wl_compositor::WlCompositor;
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_pointer::{self, Axis, ButtonState, WlPointer};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::{self, Capability, WlSeat};
use wayland_client::protocol::wl_surface::{self, WlSurface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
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
pub(crate) fn probe_available() -> bool {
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
    };
    let _registry = conn.display().get_registry(&qh, ());
    if queue.roundtrip(&mut state).is_err() {
        return false;
    }
    state.has_layer_shell
}

struct ProbeState {
    has_layer_shell: bool,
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
        if let wl_registry::Event::Global { interface, .. } = event
            && interface == "zwlr_layer_shell_v1"
        {
            state.has_layer_shell = true;
        }
    }
}

#[derive(Debug)]
pub(crate) enum LayerShellInput {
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

struct SurfaceRecord {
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

struct LayerShellState {
    compositor: Option<WlCompositor>,
    layer_shell: Option<ZwlrLayerShellV1>,
    seat: Option<WlSeat>,
    pointer: Option<WlPointer>,
    outputs: HashMap<ObjectId, OutputInfo>,
    output_globals: HashMap<u32, ObjectId>,
    surface_to_host: HashMap<ObjectId, u64>,
    surfaces: HashMap<u64, SurfaceRecord>,
    pointer_host: Option<u64>,
    outcome: DispatchOutcome,
}

impl LayerShellState {
    fn new() -> Self {
        Self {
            compositor: None,
            layer_shell: None,
            seat: None,
            pointer: None,
            outputs: HashMap::new(),
            output_globals: HashMap::new(),
            surface_to_host: HashMap::new(),
            surfaces: HashMap::new(),
            pointer_host: None,
            outcome: DispatchOutcome::default(),
        }
    }

    fn take_outcome(&mut self) -> DispatchOutcome {
        std::mem::take(&mut self.outcome)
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
                "wl_compositor" if state.compositor.is_none() => {
                    let v = version.min(4);
                    state.compositor = Some(registry.bind::<WlCompositor, _, _>(name, v, qh, ()));
                }
                "zwlr_layer_shell_v1" if state.layer_shell.is_none() => {
                    let v = version.min(4);
                    state.layer_shell =
                        Some(registry.bind::<ZwlrLayerShellV1, _, _>(name, v, qh, ()));
                }
                "wl_seat" if state.seat.is_none() => {
                    let v = version.min(5);
                    state.seat = Some(registry.bind::<WlSeat, _, _>(name, v, qh, ()));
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
            if caps.contains(Capability::Pointer) {
                if state.pointer.is_none() {
                    state.pointer = Some(seat.get_pointer(qh, ()));
                }
            } else if let Some(ptr) = state.pointer.take() {
                if let Some(host_id) = state.pointer_host.take() {
                    state
                        .outcome
                        .inputs
                        .push(LayerShellInput::Leave { host_id });
                }
                ptr.release();
            }
        }
    }
}

impl Dispatch<WlPointer, ()> for LayerShellState {
    fn event(
        state: &mut Self,
        _pointer: &WlPointer,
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
                if let Some(host_id) = state.pointer_host
                    && let WEnum::Value(axis) = axis
                {
                    let (dx, dy) = match axis {
                        Axis::VerticalScroll => (0.0, value),
                        Axis::HorizontalScroll => (value, 0.0),
                        _ => (0.0, 0.0),
                    };
                    if dx != 0.0 || dy != 0.0 {
                        state
                            .outcome
                            .inputs
                            .push(LayerShellInput::Scroll { host_id, dx, dy });
                    }
                }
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
    pub(crate) fn connect(proxy: EventLoopProxy<LinuxEvent>) -> Result<Self, String> {
        let connection = Connection::connect_to_env()
            .map_err(|err| format!("failed to connect to Wayland display: {err}"))?;
        let mut event_queue = connection.new_event_queue::<LayerShellState>();
        let qh = event_queue.handle();
        let mut state = LayerShellState::new();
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
        width: f64,
        height: f64,
        anchor: OverlayAnchor,
        focusable: bool,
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
        self.event_queue.roundtrip(&mut self.state).map_err(|err| {
            self.remove_surface_state(host_id, &handle.wl_surface.id());
            handle.destroy();
            format!("layer-shell initial configure roundtrip failed: {err}")
        })?;

        // Some compositors deliver `configure` right after the first roundtrip reply.
        if !self
            .state
            .surfaces
            .get(&host_id)
            .is_some_and(|r| r.configured || r.closed)
        {
            let _ = self.event_queue.roundtrip(&mut self.state);
        }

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

        // Discard events consumed during the synchronous initial configure handshake.
        let _ = self.state.take_outcome();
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

    pub(crate) fn request_frame(&mut self, host_id: u64, surface: &LayerSurfaceHandle) {
        if let Some(rec) = self.state.surfaces.get_mut(&host_id)
            && !rec.frame_pending
            && !rec.closed
        {
            // EGL's next swap commits this request. Never force an empty commit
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
        self.state.surfaces.remove(&host_id);
        self.state.surface_to_host.remove(surface_id);
        if self.state.pointer_host == Some(host_id) {
            self.state.pointer_host = None;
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
}
