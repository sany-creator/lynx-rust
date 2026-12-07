//! Pure-Rust in-memory mock host implementing the exact `include/lynx_renderer.h` C ABI
//! and the standard `"lynx.element_query"` v1 read-only query extension.
//!
//! Intended for testing applications, framework adapters, and boundary invariants on any OS
//! without linking the C++ Lynx runtime.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ffi::c_void;
use std::mem;
use std::ptr;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::thread::{self, ThreadId};

use lynx_native_renderer_sys as sys;

use crate::query::ElementPositionInfo;
use crate::renderer::RendererApi;
use crate::types::{EventPhase, HostId, ListenerId, SignId, Status, str_to_raw};

pub use crate::types::OwnedValue;

const INITIAL_SIGN_ID: sys::LynxSign = 10;

/// Snapshot of a node in [`MockHost`].
#[derive(Clone, Debug, PartialEq)]
pub struct NodeSnapshot {
    pub sign: SignId,
    pub tag: Option<String>,
    pub raw_text: Option<String>,
    pub attributes: HashMap<String, OwnedValue>,
    pub styles: HashMap<String, OwnedValue>,
    pub children: Vec<NodeSnapshot>,
}

/// Recorded `invoke()` call captured by [`MockHost`].
#[derive(Clone, Debug, PartialEq)]
pub struct RecordedInvoke {
    pub sign: SignId,
    pub method: String,
    pub params: Option<OwnedValue>,
    pub tag: u64,
}

/// Recorded stylesheet entry in [`MockHost`].
#[derive(Clone, Debug, PartialEq)]
pub struct RecordedStyleSheet {
    pub content_type: String,
    pub data: Vec<u8>,
}

/// Result of dispatching a DOM event across a node's propagation chain in [`MockHost`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DispatchReport {
    pub deliveries: usize,
    pub stopped_propagation: bool,
    pub stopped_immediate: bool,
    pub last_status: Status,
}

#[derive(Clone)]
struct Slot<T> {
    generation: u16,
    value: Option<T>,
}

struct GenTable<T> {
    slots: Vec<Slot<T>>,
}

impl<T> Default for GenTable<T> {
    fn default() -> Self {
        Self { slots: Vec::new() }
    }
}

impl<T> GenTable<T> {
    fn insert(&mut self, value: T) -> Option<u32> {
        for (idx, slot) in self.slots.iter_mut().enumerate() {
            if slot.value.is_none() {
                slot.value = Some(value);
                return Some(Self::encode(idx, slot.generation));
            }
        }
        if self.slots.len() >= u16::MAX as usize {
            return None;
        }
        let idx = self.slots.len();
        self.slots.push(Slot {
            generation: 1,
            value: Some(value),
        });
        Some(Self::encode(idx, 1))
    }

    fn get(&self, handle: u32) -> Option<&T> {
        let (idx, generation) = Self::decode(handle)?;
        let slot = self.slots.get(idx)?;
        if slot.generation == generation {
            slot.value.as_ref()
        } else {
            None
        }
    }

    fn take(&mut self, handle: u32) -> Option<T> {
        let (idx, generation) = Self::decode(handle)?;
        let slot = self.slots.get_mut(idx)?;
        if slot.generation != generation {
            return None;
        }
        let value = slot.value.take()?;
        slot.generation = slot.generation.wrapping_add(1).max(1);
        Some(value)
    }

    fn encode(idx: usize, generation: u16) -> u32 {
        (u32::from(generation) << 16) | ((idx as u32) + 1)
    }

    fn decode(handle: u32) -> Option<(usize, u16)> {
        let idx = (handle & 0xffff) as u16;
        let generation = (handle >> 16) as u16;
        if idx == 0 || generation == 0 {
            return None;
        }
        Some(((idx - 1) as usize, generation))
    }
}

enum MockNodeKind {
    Root,
    Element(String),
    RawText(String),
}

struct MockNode {
    kind: MockNodeKind,
    parent: Option<sys::LynxSign>,
    children: Vec<sys::LynxSign>,
    attributes: HashMap<String, OwnedValue>,
    styles: HashMap<String, OwnedValue>,
    position: ElementPositionInfo,
}

impl MockNode {
    fn new(kind: MockNodeKind) -> Self {
        Self {
            kind,
            parent: None,
            children: Vec::new(),
            attributes: HashMap::new(),
            styles: HashMap::new(),
            position: ElementPositionInfo::default(),
        }
    }

    fn tag_str(&self) -> &str {
        match &self.kind {
            MockNodeKind::Root => "page",
            MockNodeKind::Element(tag) => tag.as_str(),
            MockNodeKind::RawText(_) => "raw-text",
        }
    }

    fn id_selector(&self) -> &str {
        match self.attributes.get("id") {
            Some(OwnedValue::Str(s)) => s.as_str(),
            _ => "",
        }
    }
}

#[derive(Clone)]
struct MockListener {
    sign: sys::LynxSign,
    name: String,
    flags: u32,
    tag: u64,
}

struct PendingTask {
    task_fn: sys::LynxTaskFn,
    task_userdata: usize,
}

struct PendingMount {
    on_mount: sys::LynxOnMountFn,
    init_userdata: usize,
}

struct PendingUnmount {
    on_unmount: sys::LynxOnUnmountFn,
    app_state: usize,
}

struct MockSession {
    host: sys::LynxHost,
    owner: ThreadId,
    app_state: usize,
    mounted: bool,
    pending_mount: Option<PendingMount>,
    on_event: sys::LynxOnEventFn,
    on_unmount: sys::LynxOnUnmountFn,
    root: sys::LynxSign,
    next_sign: sys::LynxSign,
    nodes: HashMap<sys::LynxSign, MockNode>,
    listeners: GenTable<MockListener>,
    listener_order: Vec<u32>,
    stylesheets: GenTable<RecordedStyleSheet>,
    invokes: Vec<RecordedInvoke>,
    flushes: usize,
    pending_tasks: VecDeque<PendingTask>,
}

impl MockSession {
    fn alloc_sign(&mut self) -> Option<sys::LynxSign> {
        let sign = self.next_sign;
        self.next_sign = self.next_sign.checked_add(1)?;
        Some(sign)
    }

    fn get_node(&self, sign: sys::LynxSign) -> Option<&MockNode> {
        if sign < 0 {
            return None;
        }
        self.nodes.get(&sign)
    }

    fn get_node_mut(&mut self, sign: sys::LynxSign) -> Option<&mut MockNode> {
        if sign < 0 {
            return None;
        }
        self.nodes.get_mut(&sign)
    }
}

struct MockHostSlot {
    owner: ThreadId,
    defer_mount: bool,
    active_renderer: Option<sys::LynxRenderer>,
    extensions: HashMap<(String, u32), usize>,
    pending_unmounts: VecDeque<PendingUnmount>,
}

struct MockRegistry {
    next_host: u64,
    next_renderer: u64,
    hosts: HashMap<sys::LynxHost, MockHostSlot>,
    sessions: HashMap<sys::LynxRenderer, MockSession>,
}

impl MockRegistry {
    fn new() -> Self {
        Self {
            next_host: 1,
            next_renderer: 1,
            hosts: HashMap::new(),
            sessions: HashMap::new(),
        }
    }
}

fn registry() -> MutexGuard<'static, MockRegistry> {
    static REGISTRY: OnceLock<Mutex<MockRegistry>> = OnceLock::new();
    REGISTRY
        .get_or_init(|| Mutex::new(MockRegistry::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Handle to a registered in-memory mock host. Dropping it unregisters the host.
pub struct MockHost {
    id: HostId,
}

impl MockHost {
    pub fn new() -> Self {
        Self::create_with_mode(false)
    }

    /// Creates a mock host that queues `on_mount` onto the TASM task queue (simulating
    /// `MOST_ON_TASM` / `MULTI_THREADS` deferred mount until [`Self::drain_posted_tasks`]).
    pub fn with_deferred_mount() -> Self {
        Self::create_with_mode(true)
    }

    fn create_with_mode(defer_mount: bool) -> Self {
        let mut reg = registry();
        let raw = reg.next_host;
        reg.next_host += 1;
        reg.hosts.insert(
            raw,
            MockHostSlot {
                owner: thread::current().id(),
                defer_mount,
                active_renderer: None,
                extensions: HashMap::new(),
                pending_unmounts: VecDeque::new(),
            },
        );
        Self {
            id: HostId::new(raw).expect("nonzero mock host id"),
        }
    }

    pub const fn id(&self) -> HostId {
        self.id
    }

    /// Returns a validated [`RendererApi`] backed by the mock C ABI table.
    pub fn api() -> RendererApi {
        // SAFETY: `mock_get_api` implements the `include/lynx_renderer.h` contract.
        unsafe { RendererApi::from_get_api(mock_get_api) }.expect("mock API table is valid")
    }

    /// Returns the raw `lynx_renderer_get_api` function pointer for direct FFI tests.
    pub const fn get_api_fn() -> sys::LynxRendererGetApiFn {
        mock_get_api
    }

    /// Registers a raw extension pointer returned by `get_extension(renderer, name, min_version)`.
    ///
    /// # Safety
    ///
    /// `ptr` must remain valid for the lifetime of any renderer acquired from this host.
    pub unsafe fn register_extension(&self, name: &str, version: u32, ptr: *const c_void) {
        let mut reg = registry();
        if let Some(host) = reg.hosts.get_mut(&self.id.get()) {
            host.extensions
                .insert((name.to_owned(), version), ptr as usize);
        }
    }

    /// Sets simulated layout box metrics for `sign` so tests can exercise `ElementQuery::position_info`.
    pub fn set_position_info(&self, sign: SignId, info: ElementPositionInfo) -> bool {
        let mut reg = registry();
        let Some(renderer) = reg
            .hosts
            .get(&self.id.get())
            .and_then(|h| h.active_renderer)
        else {
            return false;
        };
        let Some(session) = reg.sessions.get_mut(&renderer) else {
            return false;
        };
        let Some(node) = session.get_node_mut(sign.get()) else {
            return false;
        };
        node.position = info;
        true
    }

    /// Captures a snapshot of the live tree rooted at the session's root node.
    pub fn snapshot(&self) -> Option<NodeSnapshot> {
        let reg = registry();
        let renderer = reg.hosts.get(&self.id.get())?.active_renderer?;
        let session = reg.sessions.get(&renderer)?;
        Some(snapshot_node(session, session.root))
    }

    pub fn flush_count(&self) -> usize {
        let reg = registry();
        reg.hosts
            .get(&self.id.get())
            .and_then(|h| h.active_renderer)
            .and_then(|r| reg.sessions.get(&r))
            .map_or(0, |s| s.flushes)
    }

    pub fn listener_count(&self) -> usize {
        let reg = registry();
        reg.hosts
            .get(&self.id.get())
            .and_then(|h| h.active_renderer)
            .and_then(|r| reg.sessions.get(&r))
            .map_or(0, |s| s.listener_order.len())
    }

    pub fn style_sheets(&self) -> Vec<RecordedStyleSheet> {
        let reg = registry();
        reg.hosts
            .get(&self.id.get())
            .and_then(|h| h.active_renderer)
            .and_then(|r| reg.sessions.get(&r))
            .map(|s| {
                s.stylesheets
                    .slots
                    .iter()
                    .filter_map(|slot| slot.value.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn take_invokes(&self) -> Vec<RecordedInvoke> {
        let mut reg = registry();
        let Some(renderer) = reg
            .hosts
            .get(&self.id.get())
            .and_then(|h| h.active_renderer)
        else {
            return Vec::new();
        };
        reg.sessions
            .get_mut(&renderer)
            .map(|s| mem::take(&mut s.invokes))
            .unwrap_or_default()
    }

    /// Dispatches a DOM event starting from `target`, running capture -> target -> bubble phases
    /// and honoring both static `STOP_PROPAGATION` flags and dynamic `out_actions`.
    pub fn dispatch_dom_event(
        &self,
        target: SignId,
        name: &str,
        timestamp_ms: i64,
        content_type: &str,
        payload: &[u8],
    ) -> DispatchReport {
        let (renderer, userdata, on_event, plan) = {
            let reg = registry();
            let Some(renderer) = reg
                .hosts
                .get(&self.id.get())
                .and_then(|h| h.active_renderer)
            else {
                return DispatchReport {
                    deliveries: 0,
                    stopped_propagation: false,
                    stopped_immediate: false,
                    last_status: Status::InvalidSession,
                };
            };
            let Some(session) = reg.sessions.get(&renderer) else {
                return DispatchReport {
                    deliveries: 0,
                    stopped_propagation: false,
                    stopped_immediate: false,
                    last_status: Status::InvalidSession,
                };
            };

            // Build root -> target path.
            let mut path = Vec::new();
            let mut cursor = Some(target.get());
            while let Some(sign) = cursor {
                if let Some(n) = session.get_node(sign) {
                    path.push(sign);
                    cursor = n.parent;
                } else {
                    break;
                }
            }
            path.reverse();

            // Build ordered delivery steps: capture (root..target), at-target, bubble (parent..root).
            let mut plan: Vec<(sys::LynxSign, EventPhase, u32, u32, u64)> = Vec::new();
            for &sign in &path {
                let is_target = sign == target.get();
                let phase = if is_target {
                    EventPhase::AtTarget
                } else {
                    EventPhase::Capturing
                };
                for &lid in &session.listener_order {
                    if let Some(l) = session.listeners.get(lid) {
                        let is_capture = (l.flags & sys::LYNX_LISTENER_CAPTURE) != 0;
                        if l.sign == sign && l.name == name && (is_capture || is_target) {
                            if is_target && !is_capture {
                                continue;
                            }
                            plan.push((sign, phase, lid, l.flags, l.tag));
                        }
                    }
                }
            }
            for &sign in path.iter().rev() {
                let is_target = sign == target.get();
                let phase = if is_target {
                    EventPhase::AtTarget
                } else {
                    EventPhase::Bubbling
                };
                for &lid in &session.listener_order {
                    if let Some(l) = session.listeners.get(lid) {
                        let is_capture = (l.flags & sys::LYNX_LISTENER_CAPTURE) != 0;
                        if l.sign == sign && l.name == name && !is_capture {
                            plan.push((sign, phase, lid, l.flags, l.tag));
                        }
                    }
                }
            }
            (renderer, session.app_state, session.on_event, plan)
        };

        let mut report = DispatchReport {
            deliveries: 0,
            stopped_propagation: false,
            stopped_immediate: false,
            last_status: Status::Ok,
        };
        let mut stop_after_sign: Option<sys::LynxSign> = None;

        for (current_target, phase, lid, flags, tag) in plan {
            if let Some(stopped_sign) = stop_after_sign {
                if current_target != stopped_sign {
                    break;
                }
            }
            // Verify listener is still live before invoking.
            {
                let reg = registry();
                let still_live = reg
                    .sessions
                    .get(&renderer)
                    .and_then(|s| s.listeners.get(lid))
                    .is_some();
                if !still_live {
                    continue;
                }
            }

            let mut actions: u32 = 0;
            let raw_event = sys::LynxEvent {
                kind: sys::LYNX_EVENT_DOM,
                struct_size: mem::size_of::<sys::LynxEvent>() as u32,
                data: sys::LynxEventData {
                    dom: sys::LynxDomEvent {
                        target: target.get(),
                        current_target,
                        listener: lid,
                        phase: match phase {
                            EventPhase::None => sys::LYNX_EVENT_PHASE_NONE,
                            EventPhase::Capturing => sys::LYNX_EVENT_PHASE_CAPTURING,
                            EventPhase::AtTarget => sys::LYNX_EVENT_PHASE_AT_TARGET,
                            EventPhase::Bubbling => sys::LYNX_EVENT_PHASE_BUBBLING,
                        },
                        timestamp_ms,
                        tag,
                        name: str_to_raw(name),
                        content_type: str_to_raw(content_type),
                        payload: crate::types::bytes_to_raw(payload),
                        out_actions: ptr::addr_of_mut!(actions),
                    },
                },
            };

            let status =
                unsafe { on_event(userdata as *mut c_void, renderer, ptr::addr_of!(raw_event)) };
            report.deliveries += 1;
            report.last_status = Status::from_raw(status);

            let static_stop = (flags & sys::LYNX_LISTENER_STOP_PROPAGATION) != 0;
            let dyn_stop = (actions & sys::LYNX_EVENT_ACTION_STOP_PROPAGATION) != 0;
            let dyn_stop_imm = (actions & sys::LYNX_EVENT_ACTION_STOP_IMMEDIATE_PROPAGATION) != 0;

            if dyn_stop_imm {
                report.stopped_immediate = true;
                report.stopped_propagation = true;
                break;
            }
            if static_stop || dyn_stop {
                report.stopped_propagation = true;
                stop_after_sign = Some(current_target);
            }
        }

        report
    }

    /// Delivers a single DOM event directly to a specific listener handle (for targeted unit tests).
    pub fn dispatch_listener_event(
        &self,
        listener: ListenerId,
        target: Option<SignId>,
        name: &str,
        content_type: &str,
        payload: &[u8],
    ) -> Status {
        let (renderer, userdata, on_event, current_target, tag) = {
            let reg = registry();
            let Some(renderer) = reg
                .hosts
                .get(&self.id.get())
                .and_then(|h| h.active_renderer)
            else {
                return Status::InvalidSession;
            };
            let Some(session) = reg.sessions.get(&renderer) else {
                return Status::InvalidSession;
            };
            let Some(l) = session.listeners.get(listener.get()) else {
                return Status::InvalidHandle;
            };
            (renderer, session.app_state, session.on_event, l.sign, l.tag)
        };
        let mut actions = 0u32;
        let raw_event = sys::LynxEvent {
            kind: sys::LYNX_EVENT_DOM,
            struct_size: mem::size_of::<sys::LynxEvent>() as u32,
            data: sys::LynxEventData {
                dom: sys::LynxDomEvent {
                    target: target.map_or(current_target, SignId::get),
                    current_target,
                    listener: listener.get(),
                    phase: sys::LYNX_EVENT_PHASE_AT_TARGET,
                    timestamp_ms: 0,
                    tag,
                    name: str_to_raw(name),
                    content_type: str_to_raw(content_type),
                    payload: crate::types::bytes_to_raw(payload),
                    out_actions: ptr::addr_of_mut!(actions),
                },
            },
        };
        let status =
            unsafe { on_event(userdata as *mut c_void, renderer, ptr::addr_of!(raw_event)) };
        Status::from_raw(status)
    }

    /// Delivers an asynchronous `LYNX_EVENT_INVOKE_RESULT` event to the active session.
    pub fn dispatch_invoke_result(
        &self,
        tag: u64,
        call_status: Status,
        content_type: &str,
        payload: &[u8],
    ) -> Status {
        let (renderer, userdata, on_event) = {
            let reg = registry();
            let Some(renderer) = reg
                .hosts
                .get(&self.id.get())
                .and_then(|h| h.active_renderer)
            else {
                return Status::InvalidSession;
            };
            let Some(session) = reg.sessions.get(&renderer) else {
                return Status::InvalidSession;
            };
            (renderer, session.app_state, session.on_event)
        };
        let raw_event = sys::LynxEvent {
            kind: sys::LYNX_EVENT_INVOKE_RESULT,
            struct_size: mem::size_of::<sys::LynxEvent>() as u32,
            data: sys::LynxEventData {
                invoke_result: sys::LynxInvokeResultEvent {
                    tag,
                    call_status: call_status.to_raw(),
                    reserved: 0,
                    content_type: str_to_raw(content_type),
                    payload: crate::types::bytes_to_raw(payload),
                },
            },
        };
        let status =
            unsafe { on_event(userdata as *mut c_void, renderer, ptr::addr_of!(raw_event)) };
        Status::from_raw(status)
    }

    /// Delivers an unknown future event kind to verify forward-compatibility behavior.
    pub fn dispatch_unknown_event(&self, kind: u32) -> Status {
        let (renderer, userdata, on_event) = {
            let reg = registry();
            let Some(renderer) = reg
                .hosts
                .get(&self.id.get())
                .and_then(|h| h.active_renderer)
            else {
                return Status::InvalidSession;
            };
            let Some(session) = reg.sessions.get(&renderer) else {
                return Status::InvalidSession;
            };
            (renderer, session.app_state, session.on_event)
        };
        let raw_event = sys::LynxEvent {
            kind,
            struct_size: mem::size_of::<sys::LynxEvent>() as u32,
            data: sys::LynxEventData {
                invoke_result: sys::LynxInvokeResultEvent {
                    tag: 0,
                    call_status: 0,
                    reserved: 0,
                    content_type: sys::LynxStr {
                        data: ptr::null(),
                        len: 0,
                    },
                    payload: sys::LynxBytes {
                        data: ptr::null(),
                        len: 0,
                    },
                },
            },
        };
        let status =
            unsafe { on_event(userdata as *mut c_void, renderer, ptr::addr_of!(raw_event)) };
        Status::from_raw(status)
    }

    /// Drains pending mounts, `post()` tasks, and cross-thread unmounts on the host's TASM thread.
    pub fn drain_posted_tasks(&self) -> usize {
        let mut count = 0;
        loop {
            // 1. Drain any pending cross-thread unmounts first.
            let pending_unmount = {
                let mut reg = registry();
                reg.hosts
                    .get_mut(&self.id.get())
                    .filter(|h| h.owner == thread::current().id())
                    .and_then(|h| h.pending_unmounts.pop_front())
            };
            if let Some(u) = pending_unmount {
                unsafe { (u.on_unmount)(u.app_state as *mut c_void) };
                count += 1;
                continue;
            }

            // 2. Run pending mount (FIFO before any posted tasks).
            let pending_mount = {
                let mut reg = registry();
                let Some(renderer) = reg
                    .hosts
                    .get(&self.id.get())
                    .and_then(|h| h.active_renderer)
                else {
                    break;
                };
                let Some(session) = reg.sessions.get_mut(&renderer) else {
                    break;
                };
                if session.owner != thread::current().id() {
                    break;
                }
                session
                    .pending_mount
                    .take()
                    .map(|m| (renderer, session.root, m))
            };
            if let Some((renderer, root, mount)) = pending_mount {
                run_mount_on_owner_thread(renderer, root, mount);
                count += 1;
                continue;
            }

            // 3. Run next posted task if mounted.
            let next = {
                let mut reg = registry();
                let Some(renderer) = reg
                    .hosts
                    .get(&self.id.get())
                    .and_then(|h| h.active_renderer)
                else {
                    break;
                };
                let Some(session) = reg.sessions.get_mut(&renderer) else {
                    break;
                };
                if session.owner != thread::current().id() || !session.mounted {
                    break;
                }
                session
                    .pending_tasks
                    .pop_front()
                    .map(|task| (session.app_state, renderer, task))
            };
            let Some((app_state, renderer, task)) = next else {
                break;
            };
            unsafe {
                (task.task_fn)(
                    app_state as *mut c_void,
                    renderer,
                    task.task_userdata as *mut c_void,
                    sys::LYNX_STATUS_OK,
                );
            }
            count += 1;
        }
        count
    }
}

impl Default for MockHost {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for MockHost {
    fn drop(&mut self) {
        let (pending_mount, cancelled, unmount, extra_unmounts) = {
            let mut reg = registry();
            if let Some(host) = reg.hosts.remove(&self.id.get()) {
                let session = host.active_renderer.and_then(|r| reg.sessions.remove(&r));
                if let Some(s) = session {
                    let u = if s.mounted && s.app_state != 0 {
                        Some(PendingUnmount {
                            on_unmount: s.on_unmount,
                            app_state: s.app_state,
                        })
                    } else {
                        None
                    };
                    (s.pending_mount, s.pending_tasks, u, host.pending_unmounts)
                } else {
                    (None, VecDeque::new(), None, host.pending_unmounts)
                }
            } else {
                (None, VecDeque::new(), None, VecDeque::new())
            }
        };
        if let Some(m) = pending_mount {
            cancel_mount(m);
        }
        cancel_tasks(cancelled);
        if let Some(u) = unmount {
            unsafe { (u.on_unmount)(u.app_state as *mut c_void) };
        }
        for u in extra_unmounts {
            unsafe { (u.on_unmount)(u.app_state as *mut c_void) };
        }
    }
}

fn cancel_mount(mount: PendingMount) {
    unsafe {
        let _ = (mount.on_mount)(
            mount.init_userdata as *mut c_void,
            0,
            sys::LYNX_INVALID_SIGN,
            sys::LYNX_STATUS_INVALID_SESSION,
            ptr::null_mut(),
        );
    }
}

fn run_mount_on_owner_thread(
    renderer: sys::LynxRenderer,
    root: sys::LynxSign,
    mount: PendingMount,
) {
    let mut app_state: *mut c_void = ptr::null_mut();
    let status = unsafe {
        (mount.on_mount)(
            mount.init_userdata as *mut c_void,
            renderer,
            root,
            sys::LYNX_STATUS_OK,
            ptr::addr_of_mut!(app_state),
        )
    };
    let (cancelled, late_unmount) = {
        let mut reg = registry();
        if status == sys::LYNX_STATUS_OK {
            if let Some(session) = reg.sessions.get_mut(&renderer) {
                session.app_state = app_state as usize;
                session.mounted = true;
                (VecDeque::new(), None)
            } else {
                // Destroyed while mounting; clean up returned state immediately.
                (VecDeque::new(), None)
            }
        } else {
            // Mount failed: tear down session and cancel any queued post() tasks.
            let cancelled = if let Some(session) = reg.sessions.remove(&renderer) {
                if let Some(host) = reg.hosts.get_mut(&session.host) {
                    if host.active_renderer == Some(renderer) {
                        host.active_renderer = None;
                    }
                }
                session.pending_tasks
            } else {
                VecDeque::new()
            };
            (cancelled, None::<PendingUnmount>)
        }
    };
    cancel_tasks(cancelled);
    if let Some(u) = late_unmount {
        unsafe { (u.on_unmount)(u.app_state as *mut c_void) };
    }
}

fn cancel_tasks(tasks: VecDeque<PendingTask>) {
    for task in tasks {
        unsafe {
            (task.task_fn)(
                ptr::null_mut(),
                0,
                task.task_userdata as *mut c_void,
                sys::LYNX_STATUS_INVALID_SESSION,
            );
        }
    }
}

fn snapshot_node(session: &MockSession, sign: sys::LynxSign) -> NodeSnapshot {
    let node = session.get_node(sign).expect("live node in tree");
    let (tag, raw_text) = match &node.kind {
        MockNodeKind::Root => (Some("page".to_owned()), None),
        MockNodeKind::Element(tag) => (Some(tag.clone()), None),
        MockNodeKind::RawText(text) => (None, Some(text.clone())),
    };
    let children = node
        .children
        .iter()
        .map(|&child| snapshot_node(session, child))
        .collect();
    NodeSnapshot {
        sign: SignId::new(sign).expect("valid sign"),
        tag,
        raw_text,
        attributes: node.attributes.clone(),
        styles: node.styles.clone(),
        children,
    }
}

// ---- Minimal deterministic JSON formatting helpers for MockHost ElementQuery ----

fn push_json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn push_owned_value_json(out: &mut String, v: &OwnedValue) {
    match v {
        OwnedValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        OwnedValue::I64(i) => out.push_str(&i.to_string()),
        OwnedValue::F64(f) => {
            if f.is_finite() {
                out.push_str(&f.to_string());
            } else {
                out.push_str("null");
            }
        }
        OwnedValue::Str(s) => push_json_str(out, s),
        OwnedValue::Bytes(_) => out.push_str("null"),
        OwnedValue::Json(j) => out.push_str(j),
    }
}

fn format_attr_map_json(entries: &BTreeMap<&str, &OwnedValue>) -> String {
    let mut out = String::from("{");
    for (idx, (k, v)) in entries.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        push_json_str(&mut out, k);
        out.push(':');
        push_owned_value_json(&mut out, v);
    }
    out.push('}');
    out
}

fn collect_exposed_attributes(node: &MockNode) -> BTreeMap<&str, &OwnedValue> {
    node.attributes
        .iter()
        .filter(|(k, _)| k.as_str() != "id" && !k.starts_with("data-"))
        .map(|(k, v)| (k.as_str(), v))
        .collect()
}

fn collect_dataset(node: &MockNode) -> BTreeMap<&str, &OwnedValue> {
    node.attributes
        .iter()
        .filter_map(|(k, v)| k.strip_prefix("data-").map(|rest| (rest, v)))
        .collect()
}

fn dump_element_json(session: &MockSession, sign: sys::LynxSign, out: &mut String) {
    let Some(node) = session.get_node(sign) else {
        out.push_str("{}");
        return;
    };
    use std::fmt::Write;
    out.push_str("{\"sign\":");
    let _ = write!(out, "{sign}");
    out.push_str(",\"tagName\":");
    push_json_str(out, node.tag_str());
    out.push_str(",\"id\":");
    push_json_str(out, node.id_selector());
    out.push_str(",\"positionInfo\":{\"left\":");
    let _ = write!(
        out,
        "{},\"top\":{},\"width\":{},\"height\":{}",
        node.position.left, node.position.top, node.position.width, node.position.height
    );
    out.push_str("},\"dataset\":");
    out.push_str(&format_attr_map_json(&collect_dataset(node)));
    out.push_str(",\"attributes\":");
    out.push_str(&format_attr_map_json(&collect_exposed_attributes(node)));
    out.push_str(",\"children\":[");
    for (idx, &child) in node.children.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        dump_element_json(session, child, out);
    }
    out.push_str("]}");
}

fn find_by_id_subtree(session: &MockSession, root: sys::LynxSign, id: &str) -> sys::LynxSign {
    let Some(node) = session.get_node(root) else {
        return sys::LYNX_INVALID_SIGN;
    };
    if node.id_selector() == id {
        return root;
    }
    for &child in &node.children {
        let found = find_by_id_subtree(session, child, id);
        if found != sys::LYNX_INVALID_SIGN {
            return found;
        }
    }
    sys::LYNX_INVALID_SIGN
}

// ---- Raw C ABI Implementation for MockHost ----

unsafe fn read_str(span: sys::LynxStr) -> Result<String, sys::LynxStatus> {
    if span.len == 0 {
        return Ok(String::new());
    }
    if span.data.is_null() {
        return Err(sys::LYNX_STATUS_INVALID_ARGUMENT);
    }
    let bytes = unsafe { std::slice::from_raw_parts(span.data.cast::<u8>(), span.len) };
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|_| sys::LYNX_STATUS_INVALID_ARGUMENT)
}

unsafe fn read_bytes(span: sys::LynxBytes) -> Result<Vec<u8>, sys::LynxStatus> {
    if span.len == 0 {
        return Ok(Vec::new());
    }
    if span.data.is_null() {
        return Err(sys::LYNX_STATUS_INVALID_ARGUMENT);
    }
    Ok(unsafe { std::slice::from_raw_parts(span.data, span.len) }.to_vec())
}

unsafe fn read_value(ptr: *const sys::LynxValue) -> Result<Option<OwnedValue>, sys::LynxStatus> {
    if ptr.is_null() {
        return Ok(None);
    }
    let value = unsafe { &*ptr };
    if value.reserved != 0 {
        return Err(sys::LYNX_STATUS_INVALID_ARGUMENT);
    }
    match value.tag {
        sys::LYNX_VALUE_NULL => Ok(None),
        sys::LYNX_VALUE_BOOL => {
            let b = unsafe { value.data.boolean };
            if b > 1 {
                return Err(sys::LYNX_STATUS_INVALID_ARGUMENT);
            }
            Ok(Some(OwnedValue::Bool(b != 0)))
        }
        sys::LYNX_VALUE_I64 => Ok(Some(OwnedValue::I64(unsafe { value.data.i64 }))),
        sys::LYNX_VALUE_F64 => Ok(Some(OwnedValue::F64(unsafe { value.data.f64 }))),
        sys::LYNX_VALUE_STR => Ok(Some(OwnedValue::Str(unsafe { read_str(value.data.str) }?))),
        sys::LYNX_VALUE_BYTES => Ok(Some(OwnedValue::Bytes(unsafe {
            read_bytes(value.data.bytes)
        }?))),
        sys::LYNX_VALUE_JSON => Ok(Some(OwnedValue::Json(unsafe { read_str(value.data.str) }?))),
        _ => Err(sys::LYNX_STATUS_INVALID_ARGUMENT),
    }
}

fn with_session_mut(
    renderer: sys::LynxRenderer,
    f: impl FnOnce(&mut MockSession) -> sys::LynxStatus,
) -> sys::LynxStatus {
    let mut reg = registry();
    let Some(session) = reg.sessions.get_mut(&renderer) else {
        return sys::LYNX_STATUS_INVALID_SESSION;
    };
    if session.owner != thread::current().id() {
        return sys::LYNX_STATUS_WRONG_THREAD;
    }
    f(session)
}

fn with_session_extract<T>(
    renderer: sys::LynxRenderer,
    f: impl FnOnce(&MockSession) -> Result<T, sys::LynxStatus>,
) -> Result<T, sys::LynxStatus> {
    let reg = registry();
    let Some(session) = reg.sessions.get(&renderer) else {
        return Err(sys::LYNX_STATUS_INVALID_SESSION);
    };
    if session.owner != thread::current().id() {
        return Err(sys::LYNX_STATUS_WRONG_THREAD);
    }
    f(session)
}

fn detach_if_attached(session: &mut MockSession, sign: sys::LynxSign) {
    if let Some(parent) = session.get_node_mut(sign).and_then(|n| n.parent.take()) {
        if let Some(parent_node) = session.get_node_mut(parent) {
            parent_node.children.retain(|&c| c != sign);
        }
    }
}

fn is_ancestor(
    session: &MockSession,
    mut ancestor: sys::LynxSign,
    candidate: sys::LynxSign,
) -> bool {
    loop {
        if ancestor == candidate {
            return true;
        }
        match session.get_node(ancestor).and_then(|n| n.parent) {
            Some(p) => ancestor = p,
            None => return false,
        }
    }
}

unsafe extern "C" fn mock_create_renderer(
    host: sys::LynxHost,
    config: *const sys::LynxRendererConfig,
    out_renderer: *mut sys::LynxRenderer,
) -> sys::LynxStatus {
    if host == 0 || config.is_null() || out_renderer.is_null() {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    }
    let cfg = unsafe { &*config };
    if (cfg.struct_size as usize) < mem::size_of::<sys::LynxRendererConfig>() || cfg.flags != 0 {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    }
    let (Some(on_mount), Some(on_event), Some(on_unmount)) =
        (cfg.on_mount, cfg.on_event, cfg.on_unmount)
    else {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    };

    let (renderer, root, inline_mount) = {
        let mut reg = registry();
        let Some(host_slot) = reg.hosts.get_mut(&host) else {
            return sys::LYNX_STATUS_INVALID_SESSION;
        };
        if host_slot.active_renderer.is_some() {
            return sys::LYNX_STATUS_INVALID_OPERATION;
        }
        let owner = host_slot.owner;
        let run_inline = !host_slot.defer_mount && owner == thread::current().id();

        let root = INITIAL_SIGN_ID;
        let mut nodes = HashMap::new();
        nodes.insert(root, MockNode::new(MockNodeKind::Root));

        let renderer = reg.next_renderer;
        reg.next_renderer += 1;
        reg.hosts
            .get_mut(&host)
            .expect("checked host")
            .active_renderer = Some(renderer);

        let mount = PendingMount {
            on_mount,
            init_userdata: cfg.init_userdata as usize,
        };
        let (pending_mount, inline) = if run_inline {
            (None, Some(mount))
        } else {
            (Some(mount), None)
        };

        reg.sessions.insert(
            renderer,
            MockSession {
                host,
                owner,
                app_state: 0,
                mounted: false,
                pending_mount,
                on_event,
                on_unmount,
                root,
                next_sign: INITIAL_SIGN_ID + 1,
                nodes,
                listeners: GenTable::default(),
                listener_order: Vec::new(),
                stylesheets: GenTable::default(),
                invokes: Vec::new(),
                flushes: 0,
                pending_tasks: VecDeque::new(),
            },
        );
        (renderer, root, inline)
    };

    unsafe { *out_renderer = renderer };
    if let Some(mount) = inline_mount {
        run_mount_on_owner_thread(renderer, root, mount);
    }
    sys::LYNX_STATUS_OK
}

unsafe extern "C" fn mock_destroy_renderer(renderer: sys::LynxRenderer) -> sys::LynxStatus {
    let (pending_mount, cancelled, inline_unmount) = {
        let mut reg = registry();
        let Some(session) = reg.sessions.remove(&renderer) else {
            return sys::LYNX_STATUS_INVALID_SESSION;
        };
        let unmount = if session.mounted && session.app_state != 0 {
            Some(PendingUnmount {
                on_unmount: session.on_unmount,
                app_state: session.app_state,
            })
        } else {
            None
        };
        let inline_unmount = if session.owner == thread::current().id() {
            if let Some(host) = reg.hosts.get_mut(&session.host) {
                host.active_renderer = None;
            }
            unmount
        } else {
            if let Some(host) = reg.hosts.get_mut(&session.host) {
                host.active_renderer = None;
                if let Some(u) = unmount {
                    host.pending_unmounts.push_back(u);
                }
            }
            None
        };
        (session.pending_mount, session.pending_tasks, inline_unmount)
    };
    if let Some(m) = pending_mount {
        cancel_mount(m);
    }
    cancel_tasks(cancelled);
    if let Some(u) = inline_unmount {
        unsafe { (u.on_unmount)(u.app_state as *mut c_void) };
    }
    sys::LYNX_STATUS_OK
}

unsafe extern "C" fn mock_get_extension(
    renderer: sys::LynxRenderer,
    name: sys::LynxStr,
    min_version: u32,
) -> *const c_void {
    let Ok(name) = (unsafe { read_str(name) }) else {
        return ptr::null();
    };
    if name == sys::LYNX_EXT_ELEMENT_QUERY_NAME
        && min_version <= sys::LYNX_EXT_ELEMENT_QUERY_VERSION
    {
        if renderer == 0 {
            return ptr::addr_of!(MOCK_ELEMENT_QUERY_EXT).cast();
        }
        let reg = registry();
        let valid = reg
            .sessions
            .get(&renderer)
            .is_some_and(|s| s.owner == thread::current().id());
        return if valid {
            ptr::addr_of!(MOCK_ELEMENT_QUERY_EXT).cast()
        } else {
            ptr::null()
        };
    }
    let reg = registry();
    let host_id = if renderer == 0 {
        return ptr::null();
    } else if let Some(session) = reg.sessions.get(&renderer) {
        if session.owner != thread::current().id() {
            return ptr::null();
        }
        session.host
    } else {
        return ptr::null();
    };
    let Some(host) = reg.hosts.get(&host_id) else {
        return ptr::null();
    };
    host.extensions
        .iter()
        .find(|((ext_name, ver), _)| ext_name == &name && *ver >= min_version)
        .map_or(ptr::null(), |(_, &addr)| addr as *const c_void)
}

unsafe extern "C" fn mock_create_element(
    renderer: sys::LynxRenderer,
    tag: sys::LynxStr,
    out_sign: *mut sys::LynxSign,
) -> sys::LynxStatus {
    if out_sign.is_null() {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    }
    let Ok(tag) = (unsafe { read_str(tag) }) else {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    };
    if tag.is_empty() || tag == "page" || tag == "raw-text" {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    }
    with_session_mut(renderer, |session| {
        let Some(sign) = session.alloc_sign() else {
            return sys::LYNX_STATUS_RESOURCE_EXHAUSTED;
        };
        session
            .nodes
            .insert(sign, MockNode::new(MockNodeKind::Element(tag)));
        unsafe { *out_sign = sign };
        sys::LYNX_STATUS_OK
    })
}

unsafe extern "C" fn mock_create_raw_text(
    renderer: sys::LynxRenderer,
    text: sys::LynxStr,
    out_sign: *mut sys::LynxSign,
) -> sys::LynxStatus {
    if out_sign.is_null() {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    }
    let Ok(text) = (unsafe { read_str(text) }) else {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    };
    with_session_mut(renderer, |session| {
        let Some(sign) = session.alloc_sign() else {
            return sys::LYNX_STATUS_RESOURCE_EXHAUSTED;
        };
        session
            .nodes
            .insert(sign, MockNode::new(MockNodeKind::RawText(text)));
        unsafe { *out_sign = sign };
        sys::LYNX_STATUS_OK
    })
}

unsafe extern "C" fn mock_set_raw_text(
    renderer: sys::LynxRenderer,
    sign: sys::LynxSign,
    text: sys::LynxStr,
) -> sys::LynxStatus {
    let Ok(text) = (unsafe { read_str(text) }) else {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    };
    with_session_mut(renderer, |session| {
        let Some(entry) = session.get_node_mut(sign) else {
            return sys::LYNX_STATUS_INVALID_HANDLE;
        };
        match &mut entry.kind {
            MockNodeKind::RawText(stored) => {
                *stored = text;
                sys::LYNX_STATUS_OK
            }
            _ => sys::LYNX_STATUS_INVALID_OPERATION,
        }
    })
}

unsafe extern "C" fn mock_append_child(
    renderer: sys::LynxRenderer,
    parent: sys::LynxSign,
    child: sys::LynxSign,
) -> sys::LynxStatus {
    with_session_mut(renderer, |session| {
        let Some(parent_entry) = session.get_node(parent) else {
            return sys::LYNX_STATUS_INVALID_HANDLE;
        };
        let Some(child_entry) = session.get_node(child) else {
            return sys::LYNX_STATUS_INVALID_HANDLE;
        };
        if child == session.root || matches!(parent_entry.kind, MockNodeKind::RawText(_)) {
            return sys::LYNX_STATUS_INVALID_OPERATION;
        }
        if matches!(child_entry.kind, MockNodeKind::RawText(_))
            && !matches!(parent_entry.kind, MockNodeKind::Element(ref tag) if tag == "text")
        {
            return sys::LYNX_STATUS_INVALID_OPERATION;
        }
        if is_ancestor(session, parent, child) {
            return sys::LYNX_STATUS_INVALID_OPERATION;
        }
        detach_if_attached(session, child);
        session
            .get_node_mut(parent)
            .expect("validated parent")
            .children
            .push(child);
        session.get_node_mut(child).expect("validated child").parent = Some(parent);
        sys::LYNX_STATUS_OK
    })
}

unsafe extern "C" fn mock_insert_before(
    renderer: sys::LynxRenderer,
    anchor: sys::LynxSign,
    child: sys::LynxSign,
) -> sys::LynxStatus {
    with_session_mut(renderer, |session| {
        let Some(anchor_entry) = session.get_node(anchor) else {
            return sys::LYNX_STATUS_INVALID_HANDLE;
        };
        let Some(parent) = anchor_entry.parent else {
            return sys::LYNX_STATUS_INVALID_OPERATION;
        };
        let Some(child_entry) = session.get_node(child) else {
            return sys::LYNX_STATUS_INVALID_HANDLE;
        };
        if child == session.root || child == anchor || is_ancestor(session, parent, child) {
            return sys::LYNX_STATUS_INVALID_OPERATION;
        }
        let parent_entry = session.get_node(parent).expect("valid parent");
        if matches!(child_entry.kind, MockNodeKind::RawText(_))
            && !matches!(parent_entry.kind, MockNodeKind::Element(ref tag) if tag == "text")
        {
            return sys::LYNX_STATUS_INVALID_OPERATION;
        }
        detach_if_attached(session, child);
        let parent_mut = session.get_node_mut(parent).expect("valid parent");
        let Some(pos) = parent_mut.children.iter().position(|&c| c == anchor) else {
            return sys::LYNX_STATUS_INTERNAL_ERROR;
        };
        parent_mut.children.insert(pos, child);
        session.get_node_mut(child).expect("valid child").parent = Some(parent);
        sys::LYNX_STATUS_OK
    })
}

unsafe extern "C" fn mock_remove_node(
    renderer: sys::LynxRenderer,
    sign: sys::LynxSign,
) -> sys::LynxStatus {
    with_session_mut(renderer, |session| {
        if session.get_node(sign).is_none() {
            return sys::LYNX_STATUS_INVALID_HANDLE;
        }
        if sign == session.root {
            return sys::LYNX_STATUS_INVALID_OPERATION;
        }
        detach_if_attached(session, sign);
        sys::LYNX_STATUS_OK
    })
}

unsafe extern "C" fn mock_destroy_node(
    renderer: sys::LynxRenderer,
    sign: sys::LynxSign,
) -> sys::LynxStatus {
    with_session_mut(renderer, |session| {
        if session.get_node(sign).is_none() {
            return sys::LYNX_STATUS_INVALID_HANDLE;
        }
        if sign == session.root {
            return sys::LYNX_STATUS_INVALID_OPERATION;
        }
        detach_if_attached(session, sign);
        let mut stack = vec![sign];
        let mut subtree = Vec::new();
        while let Some(curr) = stack.pop() {
            if let Some(entry) = session.nodes.remove(&curr) {
                subtree.push(curr);
                stack.extend(entry.children);
            }
        }
        let mut kept = Vec::with_capacity(session.listener_order.len());
        for lid in session.listener_order.drain(..) {
            let belongs = session
                .listeners
                .get(lid)
                .is_some_and(|l| subtree.contains(&l.sign));
            if belongs {
                session.listeners.take(lid);
            } else {
                kept.push(lid);
            }
        }
        session.listener_order = kept;
        sys::LYNX_STATUS_OK
    })
}

unsafe extern "C" fn mock_get_related_node(
    renderer: sys::LynxRenderer,
    sign: sys::LynxSign,
    relation: sys::LynxNodeRelation,
    out_sign: *mut sys::LynxSign,
) -> sys::LynxStatus {
    if out_sign.is_null() {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    }
    with_session_mut(renderer, |session| {
        let Some(entry) = session.get_node(sign) else {
            return sys::LYNX_STATUS_INVALID_HANDLE;
        };
        let result = match relation {
            sys::LYNX_NODE_PARENT => entry.parent.unwrap_or(sys::LYNX_INVALID_SIGN),
            sys::LYNX_NODE_FIRST_CHILD => entry
                .children
                .first()
                .copied()
                .unwrap_or(sys::LYNX_INVALID_SIGN),
            sys::LYNX_NODE_LAST_CHILD => entry
                .children
                .last()
                .copied()
                .unwrap_or(sys::LYNX_INVALID_SIGN),
            sys::LYNX_NODE_PREV_SIBLING => entry
                .parent
                .and_then(|p| session.get_node(p))
                .and_then(|p| {
                    let pos = p.children.iter().position(|&c| c == sign)?;
                    pos.checked_sub(1).and_then(|i| p.children.get(i).copied())
                })
                .unwrap_or(sys::LYNX_INVALID_SIGN),
            sys::LYNX_NODE_NEXT_SIBLING => entry
                .parent
                .and_then(|p| session.get_node(p))
                .and_then(|p| {
                    let pos = p.children.iter().position(|&c| c == sign)?;
                    p.children.get(pos + 1).copied()
                })
                .unwrap_or(sys::LYNX_INVALID_SIGN),
            _ => return sys::LYNX_STATUS_INVALID_ARGUMENT,
        };
        unsafe { *out_sign = result };
        sys::LYNX_STATUS_OK
    })
}

unsafe extern "C" fn mock_set_attribute(
    renderer: sys::LynxRenderer,
    sign: sys::LynxSign,
    name: sys::LynxStr,
    value: *const sys::LynxValue,
) -> sys::LynxStatus {
    let Ok(name) = (unsafe { read_str(name) }) else {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    };
    if name.is_empty() {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    }
    let val = match unsafe { read_value(value) } {
        Ok(v) => v,
        Err(status) => return status,
    };
    with_session_mut(renderer, |session| {
        let Some(entry) = session.get_node_mut(sign) else {
            return sys::LYNX_STATUS_INVALID_HANDLE;
        };
        if matches!(entry.kind, MockNodeKind::RawText(_)) {
            return sys::LYNX_STATUS_INVALID_OPERATION;
        }
        match val {
            Some(v) => {
                entry.attributes.insert(name, v);
            }
            None => {
                entry.attributes.remove(&name);
            }
        }
        sys::LYNX_STATUS_OK
    })
}

unsafe extern "C" fn mock_set_style(
    renderer: sys::LynxRenderer,
    sign: sys::LynxSign,
    property: sys::LynxStr,
    value: *const sys::LynxValue,
) -> sys::LynxStatus {
    let Ok(property) = (unsafe { read_str(property) }) else {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    };
    if property.is_empty() {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    }
    let val = match unsafe { read_value(value) } {
        Ok(v) => v,
        Err(status) => return status,
    };
    with_session_mut(renderer, |session| {
        let Some(entry) = session.get_node_mut(sign) else {
            return sys::LYNX_STATUS_INVALID_HANDLE;
        };
        if matches!(entry.kind, MockNodeKind::RawText(_)) {
            return sys::LYNX_STATUS_INVALID_OPERATION;
        }
        match val {
            Some(v) => {
                entry.styles.insert(property, v);
            }
            None => {
                entry.styles.remove(&property);
            }
        }
        sys::LYNX_STATUS_OK
    })
}

unsafe extern "C" fn mock_add_style_sheet(
    renderer: sys::LynxRenderer,
    content_type: sys::LynxStr,
    data: sys::LynxBytes,
    out_sheet: *mut sys::LynxStyleSheet,
) -> sys::LynxStatus {
    if out_sheet.is_null() {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    }
    let Ok(content_type) = (unsafe { read_str(content_type) }) else {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    };
    if content_type != "application/vnd.lynx.css-fragment+v1" && content_type != "text/css" {
        return sys::LYNX_STATUS_UNSUPPORTED;
    }
    let Ok(bytes) = (unsafe { read_bytes(data) }) else {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    };
    if bytes.is_empty() {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    }
    with_session_mut(renderer, |session| {
        let Some(handle) = session.stylesheets.insert(RecordedStyleSheet {
            content_type,
            data: bytes,
        }) else {
            return sys::LYNX_STATUS_RESOURCE_EXHAUSTED;
        };
        unsafe { *out_sheet = handle };
        sys::LYNX_STATUS_OK
    })
}

unsafe extern "C" fn mock_remove_style_sheet(
    renderer: sys::LynxRenderer,
    sheet: sys::LynxStyleSheet,
) -> sys::LynxStatus {
    with_session_mut(renderer, |session| {
        if session.stylesheets.take(sheet).is_some() {
            sys::LYNX_STATUS_OK
        } else {
            sys::LYNX_STATUS_INVALID_HANDLE
        }
    })
}

unsafe extern "C" fn mock_add_event_listener(
    renderer: sys::LynxRenderer,
    sign: sys::LynxSign,
    name: sys::LynxStr,
    flags: u32,
    tag: u64,
    out_listener: *mut sys::LynxListener,
) -> sys::LynxStatus {
    if out_listener.is_null() {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    }
    let valid_flags = sys::LYNX_LISTENER_STOP_PROPAGATION | sys::LYNX_LISTENER_CAPTURE;
    if (flags & !valid_flags) != 0 {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    }
    let Ok(name) = (unsafe { read_str(name) }) else {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    };
    if name.is_empty() {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    }
    with_session_mut(renderer, |session| {
        let Some(entry) = session.get_node(sign) else {
            return sys::LYNX_STATUS_INVALID_HANDLE;
        };
        if matches!(entry.kind, MockNodeKind::RawText(_)) {
            return sys::LYNX_STATUS_INVALID_OPERATION;
        }
        let Some(handle) = session.listeners.insert(MockListener {
            sign,
            name,
            flags,
            tag,
        }) else {
            return sys::LYNX_STATUS_RESOURCE_EXHAUSTED;
        };
        session.listener_order.push(handle);
        unsafe { *out_listener = handle };
        sys::LYNX_STATUS_OK
    })
}

unsafe extern "C" fn mock_remove_event_listener(
    renderer: sys::LynxRenderer,
    listener: sys::LynxListener,
) -> sys::LynxStatus {
    with_session_mut(renderer, |session| {
        if session.listeners.take(listener).is_none() {
            return sys::LYNX_STATUS_INVALID_HANDLE;
        }
        session.listener_order.retain(|&id| id != listener);
        sys::LYNX_STATUS_OK
    })
}

unsafe extern "C" fn mock_invoke(
    renderer: sys::LynxRenderer,
    sign: sys::LynxSign,
    method: sys::LynxStr,
    params: *const sys::LynxValue,
    tag: u64,
) -> sys::LynxStatus {
    let Ok(method) = (unsafe { read_str(method) }) else {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    };
    if method.is_empty() {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    }
    let parsed_params = match unsafe { read_value(params) } {
        Ok(v) => v,
        Err(status) => return status,
    };
    with_session_mut(renderer, |session| {
        if session.get_node(sign).is_none() {
            return sys::LYNX_STATUS_INVALID_HANDLE;
        }
        session.invokes.push(RecordedInvoke {
            sign: SignId::new(sign).expect("valid sign"),
            method,
            params: parsed_params,
            tag,
        });
        sys::LYNX_STATUS_OK
    })
}

unsafe extern "C" fn mock_flush(renderer: sys::LynxRenderer) -> sys::LynxStatus {
    with_session_mut(renderer, |session| {
        session.flushes += 1;
        sys::LYNX_STATUS_OK
    })
}

unsafe extern "C" fn mock_post(
    renderer: sys::LynxRenderer,
    task_fn: Option<sys::LynxTaskFn>,
    task_userdata: *mut c_void,
) -> sys::LynxStatus {
    let Some(task_fn) = task_fn else {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    };
    let mut reg = registry();
    let Some(session) = reg.sessions.get_mut(&renderer) else {
        return sys::LYNX_STATUS_INVALID_SESSION;
    };
    session.pending_tasks.push_back(PendingTask {
        task_fn,
        task_userdata: task_userdata as usize,
    });
    sys::LYNX_STATUS_OK
}

// ---- MockHost "lynx.element_query" v1 Extension ----

unsafe extern "C" fn mock_query_is_alive(
    renderer: sys::LynxRenderer,
    sign: sys::LynxSign,
    out_alive: *mut u8,
) -> sys::LynxStatus {
    if out_alive.is_null() {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    }
    match with_session_extract(renderer, |session| Ok(session.get_node(sign).is_some())) {
        Ok(alive) => {
            unsafe { *out_alive = u8::from(alive) };
            sys::LYNX_STATUS_OK
        }
        Err(status) => status,
    }
}

unsafe extern "C" fn mock_query_get_identity(
    renderer: sys::LynxRenderer,
    sign: sys::LynxSign,
    visitor: Option<sys::LynxIdentityVisitor>,
    userdata: *mut c_void,
) -> sys::LynxStatus {
    let Some(visitor) = visitor else {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    };
    let extracted = with_session_extract(renderer, |session| {
        let Some(node) = session.get_node(sign) else {
            return Err(sys::LYNX_STATUS_INVALID_HANDLE);
        };
        Ok((node.tag_str().to_owned(), node.id_selector().to_owned()))
    });
    let (tag, id) = match extracted {
        Ok(pair) => pair,
        Err(status) => return status,
    };
    let raw = sys::LynxElementIdentity {
        sign,
        reserved: 0,
        tag: str_to_raw(&tag),
        id: str_to_raw(&id),
    };
    unsafe { visitor(userdata, ptr::addr_of!(raw)) };
    sys::LYNX_STATUS_OK
}

unsafe extern "C" fn mock_query_get_children(
    renderer: sys::LynxRenderer,
    sign: sys::LynxSign,
    visitor: Option<sys::LynxSignListVisitor>,
    userdata: *mut c_void,
) -> sys::LynxStatus {
    let Some(visitor) = visitor else {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    };
    let children = match with_session_extract(renderer, |session| {
        let Some(node) = session.get_node(sign) else {
            return Err(sys::LYNX_STATUS_INVALID_HANDLE);
        };
        Ok(node.children.clone())
    }) {
        Ok(children) => children,
        Err(status) => return status,
    };
    let ptr = if children.is_empty() {
        ptr::null()
    } else {
        children.as_ptr()
    };
    unsafe { visitor(userdata, ptr, children.len()) };
    sys::LYNX_STATUS_OK
}

unsafe extern "C" fn mock_query_find_by_id(
    renderer: sys::LynxRenderer,
    root_sign: sys::LynxSign,
    id: sys::LynxStr,
    out_sign: *mut sys::LynxSign,
) -> sys::LynxStatus {
    if out_sign.is_null() {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    }
    let Ok(id) = (unsafe { read_str(id) }) else {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    };
    match with_session_extract(renderer, |session| {
        if session.get_node(root_sign).is_none() {
            return Err(sys::LYNX_STATUS_INVALID_HANDLE);
        }
        Ok(find_by_id_subtree(session, root_sign, &id))
    }) {
        Ok(found) => {
            unsafe { *out_sign = found };
            sys::LYNX_STATUS_OK
        }
        Err(status) => status,
    }
}

unsafe extern "C" fn mock_query_get_position_info(
    renderer: sys::LynxRenderer,
    sign: sys::LynxSign,
    out_info: *mut sys::LynxElementPositionInfo,
) -> sys::LynxStatus {
    if out_info.is_null() {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    }
    match with_session_extract(renderer, |session| {
        let Some(node) = session.get_node(sign) else {
            return Err(sys::LYNX_STATUS_INVALID_HANDLE);
        };
        Ok(node.position)
    }) {
        Ok(info) => {
            unsafe { *out_info = sys::LynxElementPositionInfo::from(info) };
            sys::LYNX_STATUS_OK
        }
        Err(status) => status,
    }
}

unsafe extern "C" fn mock_query_get_attribute(
    renderer: sys::LynxRenderer,
    sign: sys::LynxSign,
    name: sys::LynxStr,
    visitor: Option<sys::LynxValueVisitor>,
    userdata: *mut c_void,
) -> sys::LynxStatus {
    let Some(visitor) = visitor else {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    };
    let Ok(name) = (unsafe { read_str(name) }) else {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    };
    let value = match with_session_extract(renderer, |session| {
        let Some(node) = session.get_node(sign) else {
            return Err(sys::LYNX_STATUS_INVALID_HANDLE);
        };
        if name == "id" {
            return Ok(None);
        }
        Ok(node.attributes.get(&name).cloned())
    }) {
        Ok(v) => v,
        Err(status) => return status,
    };
    let raw = match &value {
        Some(v) => v.as_value().to_raw(),
        None => crate::types::Value::Null.to_raw(),
    };
    unsafe { visitor(userdata, ptr::addr_of!(raw)) };
    sys::LYNX_STATUS_OK
}

unsafe extern "C" fn mock_query_get_attributes_json(
    renderer: sys::LynxRenderer,
    sign: sys::LynxSign,
    visitor: Option<sys::LynxStrVisitor>,
    userdata: *mut c_void,
) -> sys::LynxStatus {
    let Some(visitor) = visitor else {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    };
    let json = match with_session_extract(renderer, |session| {
        let Some(node) = session.get_node(sign) else {
            return Err(sys::LYNX_STATUS_INVALID_HANDLE);
        };
        Ok(format_attr_map_json(&collect_exposed_attributes(node)))
    }) {
        Ok(j) => j,
        Err(status) => return status,
    };
    unsafe { visitor(userdata, str_to_raw(&json)) };
    sys::LYNX_STATUS_OK
}

unsafe extern "C" fn mock_query_get_dataset_json(
    renderer: sys::LynxRenderer,
    sign: sys::LynxSign,
    visitor: Option<sys::LynxStrVisitor>,
    userdata: *mut c_void,
) -> sys::LynxStatus {
    let Some(visitor) = visitor else {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    };
    let json = match with_session_extract(renderer, |session| {
        let Some(node) = session.get_node(sign) else {
            return Err(sys::LYNX_STATUS_INVALID_HANDLE);
        };
        Ok(format_attr_map_json(&collect_dataset(node)))
    }) {
        Ok(j) => j,
        Err(status) => return status,
    };
    unsafe { visitor(userdata, str_to_raw(&json)) };
    sys::LYNX_STATUS_OK
}

unsafe extern "C" fn mock_query_to_json(
    renderer: sys::LynxRenderer,
    root_sign: sys::LynxSign,
    visitor: Option<sys::LynxStrVisitor>,
    userdata: *mut c_void,
) -> sys::LynxStatus {
    let Some(visitor) = visitor else {
        return sys::LYNX_STATUS_INVALID_ARGUMENT;
    };
    let json = match with_session_extract(renderer, |session| {
        if session.get_node(root_sign).is_none() {
            return Err(sys::LYNX_STATUS_INVALID_HANDLE);
        }
        let mut out = String::new();
        dump_element_json(session, root_sign, &mut out);
        Ok(out)
    }) {
        Ok(j) => j,
        Err(status) => return status,
    };
    unsafe { visitor(userdata, str_to_raw(&json)) };
    sys::LYNX_STATUS_OK
}

static MOCK_ELEMENT_QUERY_EXT: sys::LynxElementQueryExtV1 = sys::LynxElementQueryExtV1 {
    version: sys::LYNX_EXT_ELEMENT_QUERY_VERSION,
    reserved: 0,
    struct_size: mem::size_of::<sys::LynxElementQueryExtV1>(),
    is_alive: Some(mock_query_is_alive),
    get_identity: Some(mock_query_get_identity),
    get_children: Some(mock_query_get_children),
    find_by_id: Some(mock_query_find_by_id),
    get_position_info: Some(mock_query_get_position_info),
    get_attribute: Some(mock_query_get_attribute),
    get_attributes_json: Some(mock_query_get_attributes_json),
    get_dataset_json: Some(mock_query_get_dataset_json),
    to_json: Some(mock_query_to_json),
};

static MOCK_API: sys::LynxRendererApi = sys::LynxRendererApi {
    abi_version: sys::LYNX_RENDERER_ABI_VERSION,
    reserved: 0,
    struct_size: mem::size_of::<sys::LynxRendererApi>(),
    capabilities: sys::LYNX_CAP_POST
        | sys::LYNX_CAP_INLINE_STYLE
        | sys::LYNX_CAP_INVOKE
        | sys::LYNX_CAP_COMPILED_CSS
        | sys::LYNX_CAP_TEXT_CSS,
    create_renderer: Some(mock_create_renderer),
    destroy_renderer: Some(mock_destroy_renderer),
    get_extension: Some(mock_get_extension),
    create_element: Some(mock_create_element),
    create_raw_text: Some(mock_create_raw_text),
    set_raw_text: Some(mock_set_raw_text),
    append_child: Some(mock_append_child),
    insert_before: Some(mock_insert_before),
    remove_node: Some(mock_remove_node),
    destroy_node: Some(mock_destroy_node),
    get_related_node: Some(mock_get_related_node),
    set_attribute: Some(mock_set_attribute),
    set_style: Some(mock_set_style),
    add_style_sheet: Some(mock_add_style_sheet),
    remove_style_sheet: Some(mock_remove_style_sheet),
    add_event_listener: Some(mock_add_event_listener),
    remove_event_listener: Some(mock_remove_event_listener),
    invoke: Some(mock_invoke),
    flush: Some(mock_flush),
    post: Some(mock_post),
};

unsafe extern "C" fn mock_get_api(abi_version: u32) -> *const c_void {
    if abi_version == sys::LYNX_RENDERER_ABI_VERSION {
        ptr::addr_of!(MOCK_API).cast()
    } else {
        ptr::null()
    }
}
