//! Safe Rust wrapper for the standard `"lynx.element_query"` v1 read-only query extension,
//! backed by upstream Lynx `LynxElementQuery` (`Element::impl_id()` / [`SignId`]).

use std::any::Any;
use std::ffi::c_void;
use std::mem;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::ptr;

use lynx_native_renderer_sys as sys;

use crate::renderer::{Context, borrow_bytes, borrow_str, check_status};
use crate::types::{Error, Extension, OwnedValue, SignId, Status, Value, str_to_raw};

/// Owned element identity returned by [`ElementQuery::identity`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ElementIdentity {
    pub sign: SignId,
    pub tag: String,
    pub id: String,
}

/// Layout box metrics returned by [`ElementQuery::position_info`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ElementPositionInfo {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub padding_left: f32,
    pub padding_top: f32,
    pub padding_right: f32,
    pub padding_bottom: f32,
    pub margin_left: f32,
    pub margin_top: f32,
    pub margin_right: f32,
    pub margin_bottom: f32,
    pub border_left_width: f32,
    pub border_top_width: f32,
    pub border_right_width: f32,
    pub border_bottom_width: f32,
}

impl From<sys::LynxElementPositionInfo> for ElementPositionInfo {
    fn from(raw: sys::LynxElementPositionInfo) -> Self {
        Self {
            left: raw.left,
            top: raw.top,
            width: raw.width,
            height: raw.height,
            padding_left: raw.padding_left,
            padding_top: raw.padding_top,
            padding_right: raw.padding_right,
            padding_bottom: raw.padding_bottom,
            margin_left: raw.margin_left,
            margin_top: raw.margin_top,
            margin_right: raw.margin_right,
            margin_bottom: raw.margin_bottom,
            border_left_width: raw.border_left_width,
            border_top_width: raw.border_top_width,
            border_right_width: raw.border_right_width,
            border_bottom_width: raw.border_bottom_width,
        }
    }
}

impl From<ElementPositionInfo> for sys::LynxElementPositionInfo {
    fn from(info: ElementPositionInfo) -> Self {
        Self {
            left: info.left,
            top: info.top,
            width: info.width,
            height: info.height,
            padding_left: info.padding_left,
            padding_top: info.padding_top,
            padding_right: info.padding_right,
            padding_bottom: info.padding_bottom,
            margin_left: info.margin_left,
            margin_top: info.margin_top,
            margin_right: info.margin_right,
            margin_bottom: info.margin_bottom,
            border_left_width: info.border_left_width,
            border_top_width: info.border_top_width,
            border_right_width: info.border_right_width,
            border_bottom_width: info.border_bottom_width,
        }
    }
}

#[derive(Clone, Copy)]
struct ValidatedQueryVtable {
    is_alive: sys::LynxQueryIsAliveFn,
    get_identity: sys::LynxQueryGetIdentityFn,
    get_children: sys::LynxQueryGetChildrenFn,
    find_by_id: sys::LynxQueryFindByIdFn,
    get_position_info: sys::LynxQueryGetPositionInfoFn,
    get_attribute: sys::LynxQueryGetAttributeFn,
    get_attributes_json: sys::LynxQueryGetJsonFn,
    get_dataset_json: sys::LynxQueryGetJsonFn,
    to_json: sys::LynxQueryGetJsonFn,
}

/// Validated handle to the `"lynx.element_query"` v1 read-only extension table (`Clone + Copy + Send + Sync`).
///
/// Obtain via `ctx.extension::<ElementQuery>()` or `ctx.element_query()`.
#[derive(Clone, Copy)]
pub struct ElementQuery {
    vtable: ValidatedQueryVtable,
}

// SAFETY: Extension function pointers have static lifetime and are immutable.
unsafe impl Send for ElementQuery {}
unsafe impl Sync for ElementQuery {}

// SAFETY: Validates header version, reserved field, struct_size, and every function pointer
// before wrapping the `"lynx.element_query"` v1 C table.
unsafe impl Extension for ElementQuery {
    const NAME: &'static str = sys::LYNX_EXT_ELEMENT_QUERY_NAME;
    const MIN_VERSION: u32 = sys::LYNX_EXT_ELEMENT_QUERY_VERSION;

    unsafe fn from_raw(ptr: *const c_void) -> Option<Self> {
        if ptr.is_null() {
            return None;
        }
        // SAFETY: Caller guarantees a readable, aligned extension header at `ptr`.
        let header = unsafe { ptr::read(ptr.cast::<sys::LynxElementQueryExtHeader>()) };
        if header.version < Self::MIN_VERSION
            || header.reserved != 0
            || header.struct_size < mem::size_of::<sys::LynxElementQueryExtV1>()
        {
            return None;
        }
        // SAFETY: `struct_size` covers the full v1 table.
        let raw = unsafe { ptr::read(ptr.cast::<sys::LynxElementQueryExtV1>()) };
        Some(Self {
            vtable: ValidatedQueryVtable {
                is_alive: raw.is_alive?,
                get_identity: raw.get_identity?,
                get_children: raw.get_children?,
                find_by_id: raw.find_by_id?,
                get_position_info: raw.get_position_info?,
                get_attribute: raw.get_attribute?,
                get_attributes_json: raw.get_attributes_json?,
                get_dataset_json: raw.get_dataset_json?,
                to_json: raw.to_json?,
            },
        })
    }
}

impl ElementQuery {
    /// Returns `true` if `sign` currently refers to a live element in the session's `ElementManager`.
    pub fn is_alive(&self, ctx: &Context<'_>, sign: SignId) -> Result<bool, Error> {
        let mut alive = 0u8;
        let status = unsafe {
            (self.vtable.is_alive)(ctx.raw_renderer(), sign.get(), ptr::addr_of_mut!(alive))
        };
        check_status(status, "element_query.is_alive")?;
        Ok(alive != 0)
    }

    /// Reads `{ sign, tag, id }` for a live element.
    pub fn identity(&self, ctx: &Context<'_>, sign: SignId) -> Result<ElementIdentity, Error> {
        struct State {
            out: Option<Result<ElementIdentity, Error>>,
        }
        unsafe extern "C" fn visit(ud: *mut c_void, raw: *const sys::LynxElementIdentity) {
            let state = unsafe { &mut *ud.cast::<State>() };
            if raw.is_null() {
                state.out = Some(Err(Error::new(
                    Status::HostError,
                    "element_query.get_identity delivered a null identity pointer",
                )));
                return;
            }
            let ident = unsafe { &*raw };
            let parsed = (|| -> Result<ElementIdentity, Error> {
                let sign = SignId::new(ident.sign).ok_or_else(|| {
                    Error::new(
                        Status::HostError,
                        "element_query.get_identity returned an invalid sign",
                    )
                })?;
                let tag = unsafe { borrow_str(ident.tag) }?.to_owned();
                let id = unsafe { borrow_str(ident.id) }?.to_owned();
                Ok(ElementIdentity { sign, tag, id })
            })();
            state.out = Some(parsed);
        }

        let mut state = State { out: None };
        let status = unsafe {
            (self.vtable.get_identity)(
                ctx.raw_renderer(),
                sign.get(),
                Some(visit),
                ptr::addr_of_mut!(state).cast(),
            )
        };
        check_status(status, "element_query.get_identity")?;
        state.out.unwrap_or_else(|| {
            Err(Error::new(
                Status::HostError,
                "element_query.get_identity returned OK without invoking visitor",
            ))
        })
    }

    /// Returns direct child signs of `sign` in tree order.
    pub fn children(&self, ctx: &Context<'_>, sign: SignId) -> Result<Vec<SignId>, Error> {
        struct State {
            out: Option<Result<Vec<SignId>, Error>>,
        }
        unsafe extern "C" fn visit(ud: *mut c_void, signs: *const sys::LynxSign, count: usize) {
            let state = unsafe { &mut *ud.cast::<State>() };
            if count == 0 {
                state.out = Some(Ok(Vec::new()));
                return;
            }
            if signs.is_null() || count > isize::MAX as usize / mem::size_of::<sys::LynxSign>() {
                state.out = Some(Err(Error::new(
                    Status::HostError,
                    "element_query.get_children delivered malformed sign slice",
                )));
                return;
            }
            let slice = unsafe { std::slice::from_raw_parts(signs, count) };
            let mut result = Vec::with_capacity(count);
            for &raw in slice {
                match SignId::new(raw) {
                    Some(id) => result.push(id),
                    None => {
                        state.out = Some(Err(Error::new(
                            Status::HostError,
                            "element_query.get_children returned an invalid child sign",
                        )));
                        return;
                    }
                }
            }
            state.out = Some(Ok(result));
        }

        let mut state = State { out: None };
        let status = unsafe {
            (self.vtable.get_children)(
                ctx.raw_renderer(),
                sign.get(),
                Some(visit),
                ptr::addr_of_mut!(state).cast(),
            )
        };
        check_status(status, "element_query.get_children")?;
        state.out.unwrap_or_else(|| {
            Err(Error::new(
                Status::HostError,
                "element_query.get_children returned OK without invoking visitor",
            ))
        })
    }

    /// Searches the subtree rooted at `root` for the first element whose `id` selector equals `id`.
    pub fn find_by_id(
        &self,
        ctx: &Context<'_>,
        root: SignId,
        id: &str,
    ) -> Result<Option<SignId>, Error> {
        let mut raw = sys::LYNX_INVALID_SIGN;
        let status = unsafe {
            (self.vtable.find_by_id)(
                ctx.raw_renderer(),
                root.get(),
                str_to_raw(id),
                ptr::addr_of_mut!(raw),
            )
        };
        check_status(status, "element_query.find_by_id")?;
        Ok(SignId::new(raw))
    }

    /// Reads the layout box metrics (position, size, padding, margin, border widths) for `sign`.
    pub fn position_info(
        &self,
        ctx: &Context<'_>,
        sign: SignId,
    ) -> Result<ElementPositionInfo, Error> {
        let mut raw = sys::LynxElementPositionInfo::default();
        let status = unsafe {
            (self.vtable.get_position_info)(ctx.raw_renderer(), sign.get(), ptr::addr_of_mut!(raw))
        };
        check_status(status, "element_query.get_position_info")?;
        Ok(ElementPositionInfo::from(raw))
    }

    /// Zero-copy read of a single attribute value on `sign`.
    ///
    /// Passes [`Value::Null`] when the attribute is absent.
    pub fn with_attribute<F, R>(
        &self,
        ctx: &Context<'_>,
        sign: SignId,
        name: &str,
        f: F,
    ) -> Result<R, Error>
    where
        F: FnOnce(Value<'_>) -> R,
    {
        struct State<F, R> {
            callback: Option<F>,
            outcome: Option<Result<R, Error>>,
            panic: Option<Box<dyn Any + Send>>,
        }

        unsafe extern "C" fn visit<F, R>(ud: *mut c_void, raw: *const sys::LynxValue)
        where
            F: FnOnce(Value<'_>) -> R,
        {
            let state = unsafe { &mut *ud.cast::<State<F, R>>() };
            let value = match unsafe { decode_value(raw) } {
                Ok(v) => v,
                Err(err) => {
                    state.outcome = Some(Err(err));
                    return;
                }
            };
            if let Some(cb) = state.callback.take() {
                match catch_unwind(AssertUnwindSafe(|| cb(value))) {
                    Ok(res) => state.outcome = Some(Ok(res)),
                    Err(payload) => state.panic = Some(payload),
                }
            }
        }

        let mut state = State::<F, R> {
            callback: Some(f),
            outcome: None,
            panic: None,
        };
        let status = unsafe {
            (self.vtable.get_attribute)(
                ctx.raw_renderer(),
                sign.get(),
                str_to_raw(name),
                Some(visit::<F, R>),
                ptr::addr_of_mut!(state).cast(),
            )
        };
        if let Some(payload) = state.panic.take() {
            resume_unwind(payload);
        }
        check_status(status, "element_query.get_attribute")?;
        state.outcome.unwrap_or_else(|| {
            Err(Error::new(
                Status::HostError,
                "element_query.get_attribute returned OK without invoking visitor",
            ))
        })
    }

    /// Owned read of a single attribute value on `sign` (`None` if absent).
    pub fn attribute(
        &self,
        ctx: &Context<'_>,
        sign: SignId,
        name: &str,
    ) -> Result<Option<OwnedValue>, Error> {
        self.with_attribute(ctx, sign, name, |v| v.to_owned_value())
    }

    /// Reads all exposed attributes of `sign` as a UTF-8 JSON object string.
    pub fn attributes_json(&self, ctx: &Context<'_>, sign: SignId) -> Result<String, Error> {
        self.read_json(
            ctx,
            sign,
            self.vtable.get_attributes_json,
            "element_query.get_attributes_json",
        )
    }

    /// Reads the `data-*` dataset of `sign` as a UTF-8 JSON object string.
    pub fn dataset_json(&self, ctx: &Context<'_>, sign: SignId) -> Result<String, Error> {
        self.read_json(
            ctx,
            sign,
            self.vtable.get_dataset_json,
            "element_query.get_dataset_json",
        )
    }

    /// Serializes the subtree rooted at `root` as a UTF-8 JSON debug snapshot (`LynxElementQuery::ToJSONString`).
    pub fn to_json(&self, ctx: &Context<'_>, root: SignId) -> Result<String, Error> {
        self.read_json(ctx, root, self.vtable.to_json, "element_query.to_json")
    }

    fn read_json(
        &self,
        ctx: &Context<'_>,
        sign: SignId,
        func: sys::LynxQueryGetJsonFn,
        op: &'static str,
    ) -> Result<String, Error> {
        struct State {
            out: Option<Result<String, Error>>,
        }
        unsafe extern "C" fn visit(ud: *mut c_void, text: sys::LynxStr) {
            let state = unsafe { &mut *ud.cast::<State>() };
            state.out = Some(unsafe { borrow_str(text) }.map(str::to_owned));
        }

        let mut state = State { out: None };
        let status = unsafe {
            func(
                ctx.raw_renderer(),
                sign.get(),
                Some(visit),
                ptr::addr_of_mut!(state).cast(),
            )
        };
        check_status(status, op)?;
        state.out.unwrap_or_else(|| {
            Err(Error::new(
                Status::HostError,
                format!("{op} returned OK without invoking visitor"),
            ))
        })
    }
}

unsafe fn decode_value<'a>(raw: *const sys::LynxValue) -> Result<Value<'a>, Error> {
    if raw.is_null() {
        return Ok(Value::Null);
    }
    let val = unsafe { &*raw };
    if val.reserved != 0 {
        return Err(Error::new(
            Status::HostError,
            "element_query returned LynxValue with nonzero reserved field",
        ));
    }
    match val.tag {
        sys::LYNX_VALUE_NULL => Ok(Value::Null),
        sys::LYNX_VALUE_BOOL => Ok(Value::Bool(unsafe { val.data.boolean } != 0)),
        sys::LYNX_VALUE_I64 => Ok(Value::I64(unsafe { val.data.i64 })),
        sys::LYNX_VALUE_F64 => Ok(Value::F64(unsafe { val.data.f64 })),
        sys::LYNX_VALUE_STR => Ok(Value::Str(unsafe { borrow_str(val.data.str) }?)),
        sys::LYNX_VALUE_BYTES => Ok(Value::Bytes(unsafe { borrow_bytes(val.data.bytes) }?)),
        sys::LYNX_VALUE_JSON => Ok(Value::Json(unsafe { borrow_str(val.data.str) }?)),
        _ => Err(Error::new(
            Status::HostError,
            format!("element_query returned unknown LynxValue tag {}", val.tag),
        )),
    }
}
