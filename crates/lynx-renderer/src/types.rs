use std::ffi::c_void;
use std::fmt;
use std::num::{NonZeroU32, NonZeroU64};

use lynx_renderer_sys as sys;

// ---- Identifiers & Handles ----

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct HostId(pub NonZeroU64);

impl HostId {
    pub fn new(raw: sys::LynxHost) -> Option<Self> {
        NonZeroU64::new(raw).map(Self)
    }

    pub const fn get(self) -> sys::LynxHost {
        self.0.get()
    }
}

/// Zero-cost newtype over Lynx Core's native element sign ID (`Element::impl_id()`).
///
/// Always non-negative (`>= 0`); `LYNX_INVALID_SIGN` (`-1`) maps to `None`.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct SignId(i32);

impl SignId {
    pub const fn new(raw: sys::LynxSign) -> Option<Self> {
        if raw < 0 { None } else { Some(Self(raw)) }
    }

    pub const fn get(self) -> sys::LynxSign {
        self.0
    }
}

impl fmt::Display for SignId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct ListenerId(pub NonZeroU32);

impl ListenerId {
    pub fn new(raw: sys::LynxListener) -> Option<Self> {
        NonZeroU32::new(raw).map(Self)
    }

    pub const fn get(self) -> sys::LynxListener {
        self.0.get()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct StyleSheetId(pub NonZeroU32);

impl StyleSheetId {
    pub fn new(raw: sys::LynxStyleSheet) -> Option<Self> {
        NonZeroU32::new(raw).map(Self)
    }

    pub const fn get(self) -> sys::LynxStyleSheet {
        self.0.get()
    }
}

// ---- Status & Error ----

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Status {
    Ok,
    InvalidArgument,
    InvalidRenderer,
    InvalidHandle,
    InvalidOperation,
    WrongThread,
    Reentrant,
    Unsupported,
    ResourceExhausted,
    HostError,
    Panic,
    InternalError,
}

impl Status {
    pub const fn from_raw(raw: sys::LynxStatus) -> Self {
        match raw {
            sys::LYNX_STATUS_OK => Self::Ok,
            sys::LYNX_STATUS_INVALID_ARGUMENT => Self::InvalidArgument,
            sys::LYNX_STATUS_INVALID_RENDERER => Self::InvalidRenderer,
            sys::LYNX_STATUS_INVALID_HANDLE => Self::InvalidHandle,
            sys::LYNX_STATUS_INVALID_OPERATION => Self::InvalidOperation,
            sys::LYNX_STATUS_WRONG_THREAD => Self::WrongThread,
            sys::LYNX_STATUS_REENTRANT => Self::Reentrant,
            sys::LYNX_STATUS_UNSUPPORTED => Self::Unsupported,
            sys::LYNX_STATUS_RESOURCE_EXHAUSTED => Self::ResourceExhausted,
            sys::LYNX_STATUS_HOST_ERROR => Self::HostError,
            sys::LYNX_STATUS_PANIC => Self::Panic,
            _ => Self::InternalError,
        }
    }

    pub const fn to_raw(self) -> sys::LynxStatus {
        match self {
            Self::Ok => sys::LYNX_STATUS_OK,
            Self::InvalidArgument => sys::LYNX_STATUS_INVALID_ARGUMENT,
            Self::InvalidRenderer => sys::LYNX_STATUS_INVALID_RENDERER,
            Self::InvalidHandle => sys::LYNX_STATUS_INVALID_HANDLE,
            Self::InvalidOperation => sys::LYNX_STATUS_INVALID_OPERATION,
            Self::WrongThread => sys::LYNX_STATUS_WRONG_THREAD,
            Self::Reentrant => sys::LYNX_STATUS_REENTRANT,
            Self::Unsupported => sys::LYNX_STATUS_UNSUPPORTED,
            Self::ResourceExhausted => sys::LYNX_STATUS_RESOURCE_EXHAUSTED,
            Self::HostError => sys::LYNX_STATUS_HOST_ERROR,
            Self::Panic => sys::LYNX_STATUS_PANIC,
            Self::InternalError => sys::LYNX_STATUS_INTERNAL_ERROR,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Error {
    pub status: Status,
    pub message: String,
}

impl Error {
    pub fn new(status: Status, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    pub(crate) fn from_status(raw: sys::LynxStatus, operation: &'static str) -> Self {
        let status = Status::from_raw(raw);
        Self::new(
            status,
            format!("native renderer `{operation}` failed with {status:?} ({raw})"),
        )
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

// ---- Capabilities & Flags ----

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub struct Capabilities(u64);

impl Capabilities {
    pub const NONE: Self = Self(0);
    pub const POST: Self = Self(sys::LYNX_CAP_POST);
    pub const INLINE_STYLE: Self = Self(sys::LYNX_CAP_INLINE_STYLE);
    pub const INVOKE: Self = Self(sys::LYNX_CAP_INVOKE);
    pub const COMPILED_CSS: Self = Self(sys::LYNX_CAP_COMPILED_CSS);
    pub const TEXT_CSS: Self = Self(sys::LYNX_CAP_TEXT_CSS);

    pub const fn from_bits(bits: u64) -> Self {
        Self(bits)
    }

    pub const fn bits(self) -> u64 {
        self.0
    }

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub struct ListenerFlags(u32);

impl ListenerFlags {
    pub const BUBBLE: Self = Self(sys::LYNX_LISTENER_BUBBLE);
    pub const STOP_PROPAGATION: Self = Self(sys::LYNX_LISTENER_STOP_PROPAGATION);
    pub const CAPTURE: Self = Self(sys::LYNX_LISTENER_CAPTURE);
    pub const CAPTURE_STOP_PROPAGATION: Self =
        Self(sys::LYNX_LISTENER_CAPTURE | sys::LYNX_LISTENER_STOP_PROPAGATION);

    pub const fn bits(self) -> u32 {
        self.0
    }

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

// ---- Topology Relation ----

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum NodeRelation {
    Parent,
    FirstChild,
    LastChild,
    PrevSibling,
    NextSibling,
}

impl NodeRelation {
    pub const fn to_raw(self) -> sys::LynxNodeRelation {
        match self {
            Self::Parent => sys::LYNX_NODE_PARENT,
            Self::FirstChild => sys::LYNX_NODE_FIRST_CHILD,
            Self::LastChild => sys::LYNX_NODE_LAST_CHILD,
            Self::PrevSibling => sys::LYNX_NODE_PREV_SIBLING,
            Self::NextSibling => sys::LYNX_NODE_NEXT_SIBLING,
        }
    }
}

// ---- Zero-copy & Owned Values ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value<'a> {
    Null,
    Bool(bool),
    I64(i64),
    F64(f64),
    Str(&'a str),
    Bytes(&'a [u8]),
    Json(&'a str),
}

/// Owned counterpart of [`Value<'a>`] returned by read-only queries and [`crate::mock::MockHost`].
#[derive(Clone, Debug, PartialEq)]
pub enum OwnedValue {
    Bool(bool),
    I64(i64),
    F64(f64),
    Str(String),
    Bytes(Vec<u8>),
    Json(String),
}

impl OwnedValue {
    pub fn as_value(&self) -> Value<'_> {
        match self {
            Self::Bool(v) => Value::Bool(*v),
            Self::I64(v) => Value::I64(*v),
            Self::F64(v) => Value::F64(*v),
            Self::Str(s) => Value::Str(s.as_str()),
            Self::Bytes(b) => Value::Bytes(b.as_slice()),
            Self::Json(j) => Value::Json(j.as_str()),
        }
    }
}

impl Value<'_> {
    pub fn to_owned_value(self) -> Option<OwnedValue> {
        match self {
            Self::Null => None,
            Self::Bool(v) => Some(OwnedValue::Bool(v)),
            Self::I64(v) => Some(OwnedValue::I64(v)),
            Self::F64(v) => Some(OwnedValue::F64(v)),
            Self::Str(s) => Some(OwnedValue::Str(s.to_owned())),
            Self::Bytes(b) => Some(OwnedValue::Bytes(b.to_vec())),
            Self::Json(j) => Some(OwnedValue::Json(j.to_owned())),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn to_raw(self) -> sys::LynxValue {
        match self {
            Self::Null => sys::LynxValue {
                tag: sys::LYNX_VALUE_NULL,
                reserved: 0,
                data: sys::LynxValueData { i64: 0 },
            },
            Self::Bool(b) => sys::LynxValue {
                tag: sys::LYNX_VALUE_BOOL,
                reserved: 0,
                data: sys::LynxValueData {
                    boolean: u8::from(b),
                },
            },
            Self::I64(v) => sys::LynxValue {
                tag: sys::LYNX_VALUE_I64,
                reserved: 0,
                data: sys::LynxValueData { i64: v },
            },
            Self::F64(v) => sys::LynxValue {
                tag: sys::LYNX_VALUE_F64,
                reserved: 0,
                data: sys::LynxValueData { f64: v },
            },
            Self::Str(s) => sys::LynxValue {
                tag: sys::LYNX_VALUE_STR,
                reserved: 0,
                data: sys::LynxValueData { str: str_to_raw(s) },
            },
            Self::Bytes(b) => sys::LynxValue {
                tag: sys::LYNX_VALUE_BYTES,
                reserved: 0,
                data: sys::LynxValueData {
                    bytes: bytes_to_raw(b),
                },
            },
            Self::Json(j) => sys::LynxValue {
                tag: sys::LYNX_VALUE_JSON,
                reserved: 0,
                data: sys::LynxValueData { str: str_to_raw(j) },
            },
        }
    }
}

impl From<bool> for Value<'_> {
    fn from(v: bool) -> Self {
        Self::Bool(v)
    }
}

impl From<i32> for Value<'_> {
    fn from(v: i32) -> Self {
        Self::I64(i64::from(v))
    }
}

impl From<i64> for Value<'_> {
    fn from(v: i64) -> Self {
        Self::I64(v)
    }
}

impl From<f32> for Value<'_> {
    fn from(v: f32) -> Self {
        Self::F64(f64::from(v))
    }
}

impl From<f64> for Value<'_> {
    fn from(v: f64) -> Self {
        Self::F64(v)
    }
}

impl<'a> From<&'a str> for Value<'a> {
    fn from(v: &'a str) -> Self {
        Self::Str(v)
    }
}

impl<'a> From<&'a [u8]> for Value<'a> {
    fn from(v: &'a [u8]) -> Self {
        Self::Bytes(v)
    }
}

impl<'a, T: Into<Value<'a>>> From<Option<T>> for Value<'a> {
    fn from(v: Option<T>) -> Self {
        match v {
            Some(inner) => inner.into(),
            None => Self::Null,
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn str_to_raw(s: &str) -> sys::LynxStr {
    sys::LynxStr {
        data: if s.is_empty() {
            std::ptr::null()
        } else {
            s.as_ptr().cast()
        },
        len: s.len(),
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn bytes_to_raw(b: &[u8]) -> sys::LynxBytes {
    sys::LynxBytes {
        data: if b.is_empty() {
            std::ptr::null()
        } else {
            b.as_ptr()
        },
        len: b.len(),
    }
}

// ---- Events ----

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum EventPhase {
    None,
    Capturing,
    AtTarget,
    Bubbling,
}

impl EventPhase {
    pub(crate) const fn from_raw(raw: sys::LynxEventPhase) -> Self {
        match raw {
            sys::LYNX_EVENT_PHASE_CAPTURING => Self::Capturing,
            sys::LYNX_EVENT_PHASE_AT_TARGET => Self::AtTarget,
            sys::LYNX_EVENT_PHASE_BUBBLING => Self::Bubbling,
            _ => Self::None,
        }
    }

    pub const fn to_raw(self) -> sys::LynxEventPhase {
        match self {
            Self::None => sys::LYNX_EVENT_PHASE_NONE,
            Self::Capturing => sys::LYNX_EVENT_PHASE_CAPTURING,
            Self::AtTarget => sys::LYNX_EVENT_PHASE_AT_TARGET,
            Self::Bubbling => sys::LYNX_EVENT_PHASE_BUBBLING,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Payload<'a> {
    pub content_type: &'a str,
    pub bytes: &'a [u8],
}

#[derive(Debug)]
pub struct DomEvent<'a> {
    pub target: Option<SignId>,
    pub current_target: SignId,
    pub listener: ListenerId,
    pub phase: EventPhase,
    pub timestamp_ms: i64,
    pub tag: u64,
    pub name: &'a str,
    pub payload: Payload<'a>,
    pub(crate) out_actions: Option<&'a mut u32>,
}

impl DomEvent<'_> {
    pub fn stop_propagation(&mut self) {
        if let Some(actions) = self.out_actions.as_deref_mut() {
            *actions |= sys::LYNX_EVENT_ACTION_STOP_PROPAGATION;
        }
    }

    pub fn stop_immediate_propagation(&mut self) {
        if let Some(actions) = self.out_actions.as_deref_mut() {
            *actions |= sys::LYNX_EVENT_ACTION_STOP_IMMEDIATE_PROPAGATION;
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InvokeResult<'a> {
    pub tag: NonZeroU64,
    pub result: Result<Payload<'a>, Error>,
}

#[derive(Debug)]
#[non_exhaustive]
pub enum Event<'a> {
    Dom(DomEvent<'a>),
    InvokeResult(InvokeResult<'a>),
    Unknown(u32),
}

// ---- Extension Seam ----

/// Implemented by optional named, versioned extension crates.
///
/// # Safety
///
/// `from_raw` must validate the returned extension table header (`version` and `struct_size`)
/// and uphold the ABI contract of the extension named `NAME`.
pub unsafe trait Extension: Sized {
    const NAME: &'static str;
    const MIN_VERSION: u32;

    /// Wraps a non-null raw extension table pointer returned by `get_extension`.
    ///
    /// # Safety
    ///
    /// `ptr` is a non-null pointer returned by `LynxRendererApi::get_extension` for
    /// `(Self::NAME, Self::MIN_VERSION)` whose lifetime covers the current renderer/API.
    unsafe fn from_raw(ptr: *const c_void) -> Option<Self>;
}
