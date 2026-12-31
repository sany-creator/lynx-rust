//! Safe Rust value, layout, input, and surface handle types for desktop Clay native views.

use std::collections::BTreeMap;
use std::ffi::{c_int, c_void};
use std::ptr::NonNull;

use crate::ffi::{
    LynxNativeViewCallback, LynxNativeViewCallbackInfo, NativeViewApi, NativeViewMotionEventRaw,
};
use crate::value::encode_lynx_value;

/// Dynamic key-value map exchanged with Clay native views (attributes, event payloads, method params).
pub type NativeValueMap = BTreeMap<String, NativeValue>;

/// Dynamic value exchanged across the `lynx_value` C ABI boundary.
#[derive(Clone, Debug, PartialEq)]
pub enum NativeValue {
    Null,
    Undefined,
    Bool(bool),
    Int(i64),
    Uint(u64),
    Float(f64),
    String(String),
    Array(Vec<NativeValue>),
    Map(NativeValueMap),
}

impl NativeValue {
    pub fn as_bool(&self) -> Option<bool> {
        match *self {
            Self::Bool(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match *self {
            Self::Int(v) => Some(v),
            Self::Uint(v) => i64::try_from(v).ok(),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match *self {
            Self::Float(v) => Some(v),
            Self::Int(v) => Some(v as f64),
            Self::Uint(v) => Some(v as f64),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[NativeValue]> {
        match self {
            Self::Array(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    pub fn as_map(&self) -> Option<&NativeValueMap> {
        match self {
            Self::Map(map) => Some(map),
            _ => None,
        }
    }
}

impl From<bool> for NativeValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<i32> for NativeValue {
    fn from(value: i32) -> Self {
        Self::Int(i64::from(value))
    }
}

impl From<i64> for NativeValue {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<u64> for NativeValue {
    fn from(value: u64) -> Self {
        Self::Uint(value)
    }
}

impl From<f64> for NativeValue {
    fn from(value: f64) -> Self {
        Self::Float(value)
    }
}

impl From<&str> for NativeValue {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

impl From<String> for NativeValue {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<Vec<NativeValue>> for NativeValue {
    fn from(value: Vec<NativeValue>) -> Self {
        Self::Array(value)
    }
}

impl From<NativeValueMap> for NativeValue {
    fn from(value: NativeValueMap) -> Self {
        Self::Map(value)
    }
}

/// Geometry reported by Clay whenever a native view's layout changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NativeViewLayout {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub pixel_ratio: f32,
}

impl NativeViewLayout {
    /// Physical backing width in pixels (`ceil(width * pixel_ratio)`).
    pub fn physical_width(&self) -> u32 {
        (self.width.max(0.0) * self.pixel_ratio.max(1.0)).ceil() as u32
    }

    /// Physical backing height in pixels (`ceil(height * pixel_ratio)`).
    pub fn physical_height(&self) -> u32 {
        (self.height.max(0.0) * self.pixel_ratio.max(1.0)).ceil() as u32
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum MotionEventType {
    Unknown,
    Down,
    Up,
    Move,
    Hover,
    Signal,
    Cancel,
    PanZoomStart,
    PanZoomUpdate,
    PanZoomEnd,
}

impl MotionEventType {
    fn from_raw(raw: c_int) -> Self {
        match raw {
            1 => Self::Down,
            2 => Self::Up,
            3 => Self::Move,
            4 => Self::Hover,
            5 => Self::Signal,
            6 => Self::Cancel,
            7 => Self::PanZoomStart,
            8 => Self::PanZoomUpdate,
            9 => Self::PanZoomEnd,
            _ => Self::Unknown,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum PointerDeviceType {
    Touch,
    Mouse,
    Stylus,
    InvertedStylus,
    Trackpad,
}

impl PointerDeviceType {
    fn from_raw(raw: c_int) -> Self {
        match raw {
            0 => Self::Touch,
            2 => Self::Stylus,
            3 => Self::InvertedStylus,
            4 => Self::Trackpad,
            _ => Self::Mouse,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum ScrollSignalKind {
    None,
    StartScroll,
    Scroll,
    EndScroll,
}

impl ScrollSignalKind {
    fn from_raw(raw: c_int) -> Self {
        match raw {
            1 => Self::StartScroll,
            2 => Self::Scroll,
            3 => Self::EndScroll,
            _ => Self::None,
        }
    }
}

/// Mouse button bitmask matching `lynx_native_mouse_button`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub struct MouseButtons(u32);

impl MouseButtons {
    pub const NONE: Self = Self(0);
    pub const PRIMARY: Self = Self(1 << 0);
    pub const SECONDARY: Self = Self(1 << 1);
    pub const MIDDLE: Self = Self(1 << 2);
    pub const BACK: Self = Self(1 << 3);
    pub const FORWARD: Self = Self(1 << 4);

    pub const fn from_bits(bits: u32) -> Self {
        Self(bits)
    }

    pub const fn bits(self) -> u32 {
        self.0
    }

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub struct KeyModifiers {
    pub alt: bool,
    pub ctrl: bool,
    pub shift: bool,
    pub meta: bool,
}

/// Pointer/mouse/scroll/trackpad event forwarded by Clay to a native view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionEvent {
    pub timestamp: u64,
    pub event_type: MotionEventType,
    pub device: PointerDeviceType,
    pub signal_kind: ScrollSignalKind,
    pub pointer_id: i32,
    pub device_id: i32,
    pub buttons: MouseButtons,
    /// Coordinates relative to the native view's origin in logical pixels.
    pub x: f32,
    pub y: f32,
    /// Coordinates in the containing viewport in logical pixels.
    pub page_x: f32,
    pub page_y: f32,
    pub delta_x: f32,
    pub delta_y: f32,
    pub scale: f64,
    pub modifiers: KeyModifiers,
}

impl MotionEvent {
    pub(crate) fn from_raw(raw: &NativeViewMotionEventRaw) -> Self {
        Self {
            timestamp: raw.timestamp,
            event_type: MotionEventType::from_raw(raw.event_type),
            device: PointerDeviceType::from_raw(raw.device),
            signal_kind: ScrollSignalKind::from_raw(raw.signal_kind),
            pointer_id: raw.pointer_id,
            device_id: raw.device_id,
            buttons: MouseButtons::from_bits(raw.buttons),
            x: raw.x,
            y: raw.y,
            page_x: raw.page_x,
            page_y: raw.page_y,
            delta_x: raw.delta_x,
            delta_y: raw.delta_y,
            scale: raw.scale,
            modifiers: KeyModifiers {
                alt: raw.alt_key != 0,
                ctrl: raw.ctrl_key != 0,
                shift: raw.shift_key != 0,
                meta: raw.meta_key != 0,
            },
        }
    }
}

/// Swapchain buffering mode for a surface-backed Clay native view.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
#[repr(i32)]
pub enum SurfaceBufferMode {
    Single = 0,
    #[default]
    Double = 1,
    Triple = 2,
}

/// Source pixel encoding for a surface-backed Clay native view.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
#[repr(i32)]
pub enum SurfaceColorSpace {
    #[default]
    Srgb = 0,
    DisplayP3 = 1,
}

impl SurfaceColorSpace {
    pub(crate) fn from_raw(raw: c_int) -> Self {
        match raw {
            1 => Self::DisplayP3,
            _ => Self::Srgb,
        }
    }
}

/// Opaque native graphics surface handle exchanged with Clay's `SharedImageSink`.
///
/// Platform meaning (borrowed from `acquire_surface*` and must not be freed by the caller):
/// - **macOS**: `IOSurfaceRef` (CPU-lockable via `IOSurfaceLock` or zero-copy Metal texture).
/// - **Linux**: Clay SHM image backing handle.
/// - **Windows**: D3D shared `HANDLE` for the active graphics backend.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct SurfaceHandle(NonNull<c_void>);

impl SurfaceHandle {
    /// Wraps a non-null raw platform surface handle.
    pub fn from_raw(ptr: *mut c_void) -> Option<Self> {
        NonNull::new(ptr).map(Self)
    }

    /// Returns the raw platform handle pointer.
    pub fn as_raw(self) -> *mut c_void {
        self.0.as_ptr()
    }
}

/// UI method invocation status codes matching `clay::LynxUIMethodResult`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(i32)]
pub enum MethodStatus {
    Success = 0,
    Unknown = 1,
    NodeNotFound = 2,
    MethodNotFound = 3,
    ParamInvalid = 4,
    SelectorNotSupported = 5,
    NoUiForNode = 6,
    InvalidStateError = 7,
    OperationError = 8,
}

/// One-shot reply handle passed to [`crate::NativeView::on_method_invoked`].
///
/// If dropped without calling [`Self::ok`] or [`Self::err`], automatically replies with
/// [`MethodStatus::OperationError`] so the engine callback never leaks.
pub struct MethodReply {
    api: NativeViewApi,
    callback: LynxNativeViewCallback,
    info: LynxNativeViewCallbackInfo,
    sent: bool,
}

impl MethodReply {
    pub(crate) fn new(
        api: NativeViewApi,
        callback: LynxNativeViewCallback,
        info: LynxNativeViewCallbackInfo,
    ) -> Self {
        Self {
            api,
            callback,
            info,
            sent: false,
        }
    }

    /// Completes the UI method invocation successfully with `data`.
    pub fn ok(self, data: NativeValue) {
        self.send(MethodStatus::Success, data);
    }

    /// Completes the UI method invocation with an error `status` and optional `data`.
    pub fn err(self, status: MethodStatus, data: NativeValue) {
        self.send(status, data);
    }

    /// Completes the UI method invocation with an explicit `status` and `data`.
    pub fn send(mut self, status: MethodStatus, data: NativeValue) {
        self.send_inner(status, &data);
    }

    fn send_inner(&mut self, status: MethodStatus, data: &NativeValue) {
        if self.sent {
            return;
        }
        self.sent = true;
        // `NativeViewPluginEmbedder` consumes `raw` and releases its reference after converting.
        let raw = encode_lynx_value(&self.api, data);
        unsafe { (self.callback)(self.info, status as c_int, raw) };
    }
}

impl Drop for MethodReply {
    fn drop(&mut self) {
        if !self.sent {
            self.send_inner(MethodStatus::OperationError, &NativeValue::Null);
        }
    }
}
