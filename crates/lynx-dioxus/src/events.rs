//! `dioxus-html` event conversion from Lynx DOM events (`Event::Dom`).

use std::any::Any;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, Once};
use std::task::{Context as TaskContext, Poll, Waker};

use dioxus_core::ElementId;
use dioxus_html::geometry::{
    ClientPoint, Coordinates, ElementPoint, PagePoint, PixelsRect, PixelsSize, PixelsVector2D,
    ScreenPoint, WheelDelta, euclid::Point2D,
};
use dioxus_html::input_data::{MouseButton, MouseButtonSet};
use dioxus_html::{
    AnimationData, CancelData, ClipboardData, Code, CompositionData, DataTransfer, DragData,
    FileData, FocusData, FormData, HasAnimationData, HasCompositionData, HasDataTransferData,
    HasDragData, HasFileData, HasFocusData, HasImageData, HasKeyboardData, HasMouseData,
    HasPointerData, HasResizeData, HasTouchData, HasTransitionData, HasVisibleData, HasWheelData,
    HtmlEventConverter, ImageData, InteractionElementOffset, InteractionLocation, Key,
    KeyboardData, Location, MediaData, Modifiers, ModifiersInteraction, MountedData, MountedError,
    MountedResult, MouseData, PlatformEventData, PointerData, PointerInteraction,
    RenderedElementBacking, ResizeData, ScrollBehavior, ScrollData, SelectionData,
    SerializedCancelData, SerializedClipboardData, SerializedFocusData, SerializedFormData,
    SerializedMediaData, SerializedMouseData, SerializedScrollData, SerializedSelectionData,
    SerializedToggleData, ToggleData, TouchData, TouchPoint, TransitionData, VisibleData,
    WheelData,
};
use lynx_renderer::{Dispatcher, Value};

use crate::runtime::DioxusHandler;

#[derive(Default)]
pub(crate) struct InvokeSlot {
    result: Option<Result<Vec<u8>, String>>,
    waker: Option<Waker>,
}

impl InvokeSlot {
    pub(crate) fn complete(slot: &Arc<Mutex<Self>>, outcome: Result<Vec<u8>, String>) {
        let waker = {
            let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
            guard.result = Some(outcome);
            guard.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

struct InvokeFuture {
    slot: Arc<Mutex<InvokeSlot>>,
}

impl Future for InvokeFuture {
    type Output = Result<Vec<u8>, String>;

    fn poll(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Self::Output> {
        let mut guard = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(result) = guard.result.take() {
            return Poll::Ready(result);
        }
        guard.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

/// Internal payload carried inside [`PlatformEventData`] for synthetic `onmounted` events.
pub(crate) struct LynxMountedPayload {
    pub(crate) element: ElementId,
    pub(crate) dispatcher: Dispatcher<DioxusHandler>,
}

struct LynxMountedElement {
    element: ElementId,
    dispatcher: Dispatcher<DioxusHandler>,
}

enum RectQueryError {
    NotSupported,
    Failed(String),
}

#[derive(Default)]
struct RectQuerySlot {
    result: Option<Result<PixelsRect, RectQueryError>>,
    waker: Option<Waker>,
}

struct RectQueryFuture {
    slot: Arc<Mutex<RectQuerySlot>>,
}

impl Future for RectQueryFuture {
    type Output = MountedResult<PixelsRect>;

    fn poll(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Self::Output> {
        let mut guard = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(result) = guard.result.take() {
            return Poll::Ready(result.map_err(|err| match err {
                RectQueryError::NotSupported => MountedError::NotSupported,
                RectQueryError::Failed(msg) => {
                    MountedError::OperationFailed(Box::new(std::io::Error::other(msg)))
                }
            }));
        }
        guard.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

impl LynxMountedElement {
    fn invoke_json(&self, method: &'static str, params_json: Option<String>) -> InvokeFuture {
        let slot = Arc::new(Mutex::new(InvokeSlot::default()));
        let slot_cb = Arc::clone(&slot);
        let element = self.element;

        let post_res = self.dispatcher.post(move |ctx, handler| {
            let value = match params_json.as_deref() {
                Some(json) => Value::Json(json),
                None => Value::Null,
            };
            handler.start_invoke(ctx, element, method, value, slot_cb);
            Ok(())
        });
        if let Err(err) = post_res {
            InvokeSlot::complete(&slot, Err(err.to_string()));
        }
        InvokeFuture { slot }
    }
}

impl RenderedElementBacking for LynxMountedElement {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn get_scroll_offset(&self) -> Pin<Box<dyn Future<Output = MountedResult<PixelsVector2D>>>> {
        let fut = self.invoke_json("getScrollInfo", None);
        Box::pin(async move {
            let bytes = fut.await.map_err(|msg| {
                MountedError::OperationFailed(Box::new(std::io::Error::other(msg)))
            })?;
            let json: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| {
                MountedError::OperationFailed(Box::new(std::io::Error::other(e.to_string())))
            })?;
            let x = json_f64(&json, &["scrollLeft", "scrollX"]).unwrap_or(0.0);
            let y = json_f64(&json, &["scrollTop", "scrollY"]).unwrap_or(0.0);
            Ok(PixelsVector2D::new(x, y))
        })
    }

    fn get_scroll_size(&self) -> Pin<Box<dyn Future<Output = MountedResult<PixelsSize>>>> {
        let fut = self.invoke_json("getScrollInfo", None);
        Box::pin(async move {
            let bytes = fut.await.map_err(|msg| {
                MountedError::OperationFailed(Box::new(std::io::Error::other(msg)))
            })?;
            let json: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| {
                MountedError::OperationFailed(Box::new(std::io::Error::other(e.to_string())))
            })?;
            let w = json_f64(&json, &["scrollWidth"]).unwrap_or(0.0);
            let h = json_f64(&json, &["scrollHeight"]).unwrap_or(0.0);
            Ok(PixelsSize::new(w, h))
        })
    }

    fn scroll(
        &self,
        coordinates: PixelsVector2D,
        behavior: ScrollBehavior,
    ) -> Pin<Box<dyn Future<Output = MountedResult<()>>>> {
        let offset = if coordinates.y != 0.0 {
            coordinates.y
        } else {
            coordinates.x
        };
        let smooth = matches!(behavior, ScrollBehavior::Smooth);
        let params = serde_json::json!({
            "offset": offset,
            "smooth": smooth,
        })
        .to_string();
        let fut = self.invoke_json("scrollTo", Some(params));
        Box::pin(async move {
            fut.await
                .map(|_| ())
                .map_err(|msg| MountedError::OperationFailed(Box::new(std::io::Error::other(msg))))
        })
    }

    fn get_client_rect(&self) -> Pin<Box<dyn Future<Output = MountedResult<PixelsRect>>>> {
        let slot = Arc::new(Mutex::new(RectQuerySlot::default()));
        let slot_cb = Arc::clone(&slot);
        let element = self.element;

        let post_res = self.dispatcher.post(move |ctx, handler| {
            let outcome = match handler.sign_for(element) {
                None => Err(RectQueryError::Failed(format!(
                    "element {:?} is no longer mounted",
                    element
                ))),
                Some(sign) => match ctx.element_query() {
                    None => Err(RectQueryError::NotSupported),
                    Some(query) => match query.position_info(ctx, sign) {
                        Ok(info) => Ok(PixelsRect::new(
                            Point2D::new(info.left as f64, info.top as f64),
                            PixelsSize::new(info.width as f64, info.height as f64),
                        )),
                        Err(err) => Err(RectQueryError::Failed(err.to_string())),
                    },
                },
            };

            let waker = {
                let mut guard = slot_cb.lock().unwrap_or_else(|e| e.into_inner());
                guard.result = Some(outcome);
                guard.waker.take()
            };
            if let Some(waker) = waker {
                waker.wake();
            }
            Ok(())
        });

        if let Err(err) = post_res {
            let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
            guard.result = Some(Err(RectQueryError::Failed(err.to_string())));
        }

        Box::pin(RectQueryFuture { slot })
    }
}

/// Raw event payload forwarded from Lynx `Event::Dom` inside [`PlatformEventData`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LynxEventData {
    pub name: String,
    pub content_type: String,
    pub payload: Vec<u8>,
    pub timestamp_ms: i64,
}

impl LynxEventData {
    /// Returns the event payload as UTF-8 text when valid (typically JSON).
    pub fn as_str(&self) -> Option<&str> {
        std::str::from_utf8(&self.payload).ok()
    }

    /// Parses the event payload as JSON when present and valid.
    pub fn json(&self) -> Option<serde_json::Value> {
        let text = self.as_str()?.trim();
        if text.is_empty() {
            return None;
        }
        serde_json::from_str(text).ok()
    }
}

static REGISTER_CONVERTER: Once = Once::new();

/// Ensures [`LynxEventConverter`] is registered globally with `dioxus-html`.
pub(crate) fn ensure_event_converter() {
    REGISTER_CONVERTER.call_once(|| {
        dioxus_html::set_event_converter(Box::new(LynxEventConverter));
    });
}

fn json_f64(root: &serde_json::Value, keys: &[&str]) -> Option<f64> {
    for &key in keys {
        if let Some(v) = root.get(key).and_then(|v| v.as_f64()) {
            return Some(v);
        }
        if let Some(v) = root
            .get("detail")
            .and_then(|d| d.get(key))
            .and_then(|v| v.as_f64())
        {
            return Some(v);
        }
    }
    None
}

fn json_str(root: &serde_json::Value, keys: &[&str]) -> Option<String> {
    for &key in keys {
        if let Some(v) = root.get(key) {
            if let Some(s) = v.as_str() {
                return Some(s.to_owned());
            }
            if v.is_number() || v.is_boolean() {
                return Some(v.to_string());
            }
        }
        if let Some(v) = root.get("detail").and_then(|d| d.get(key)) {
            if let Some(s) = v.as_str() {
                return Some(s.to_owned());
            }
            if v.is_number() || v.is_boolean() {
                return Some(v.to_string());
            }
        }
    }
    None
}

struct LynxEventConverter;

impl HtmlEventConverter for LynxEventConverter {
    fn convert_animation_data(&self, _event: &PlatformEventData) -> AnimationData {
        AnimationData::new(EmptyEventData)
    }

    fn convert_cancel_data(&self, _event: &PlatformEventData) -> CancelData {
        CancelData::new(SerializedCancelData {})
    }

    fn convert_clipboard_data(&self, _event: &PlatformEventData) -> ClipboardData {
        ClipboardData::new(SerializedClipboardData {})
    }

    fn convert_composition_data(&self, _event: &PlatformEventData) -> CompositionData {
        CompositionData::new(EmptyEventData)
    }

    fn convert_drag_data(&self, _event: &PlatformEventData) -> DragData {
        DragData::new(EmptyEventData)
    }

    fn convert_focus_data(&self, _event: &PlatformEventData) -> FocusData {
        FocusData::new(SerializedFocusData {})
    }

    fn convert_form_data(&self, event: &PlatformEventData) -> FormData {
        let value = event
            .downcast::<LynxEventData>()
            .map(|raw| {
                if let Some(json) = raw.json() {
                    json_str(&json, &["value", "text"]).unwrap_or_default()
                } else {
                    raw.as_str().unwrap_or_default().to_owned()
                }
            })
            .unwrap_or_default();
        FormData::new(SerializedFormData::new(value, Vec::new()))
    }

    fn convert_image_data(&self, _event: &PlatformEventData) -> ImageData {
        ImageData::new(EmptyEventData)
    }

    fn convert_keyboard_data(&self, _event: &PlatformEventData) -> KeyboardData {
        KeyboardData::new(EmptyEventData)
    }

    fn convert_media_data(&self, _event: &PlatformEventData) -> MediaData {
        MediaData::new(SerializedMediaData {})
    }

    fn convert_mounted_data(&self, event: &PlatformEventData) -> MountedData {
        if let Some(payload) = event.downcast::<LynxMountedPayload>() {
            return MountedData::new(LynxMountedElement {
                element: payload.element,
                dispatcher: payload.dispatcher.clone(),
            });
        }
        MountedData::new(())
    }

    fn convert_mouse_data(&self, event: &PlatformEventData) -> MouseData {
        let coords = event
            .downcast::<LynxEventData>()
            .and_then(|raw| raw.json())
            .map(|json| {
                let x = json_f64(&json, &["clientX", "x", "pageX"]).unwrap_or(0.0);
                let y = json_f64(&json, &["clientY", "y", "pageY"]).unwrap_or(0.0);
                let px = json_f64(&json, &["pageX", "x"]).unwrap_or(x);
                let py = json_f64(&json, &["pageY", "y"]).unwrap_or(y);
                Coordinates::new(
                    ScreenPoint::new(px, py),
                    ClientPoint::new(x, y),
                    ElementPoint::new(x, y),
                    PagePoint::new(px, py),
                )
            })
            .unwrap_or_else(|| {
                Coordinates::new(
                    ScreenPoint::zero(),
                    ClientPoint::zero(),
                    ElementPoint::zero(),
                    PagePoint::zero(),
                )
            });

        MouseData::new(SerializedMouseData::new(
            Some(MouseButton::Primary),
            MouseButtonSet::empty(),
            coords,
            Modifiers::empty(),
        ))
    }

    fn convert_pointer_data(&self, _event: &PlatformEventData) -> PointerData {
        PointerData::new(EmptyEventData)
    }

    fn convert_resize_data(&self, _event: &PlatformEventData) -> ResizeData {
        ResizeData::new(EmptyEventData)
    }

    fn convert_scroll_data(&self, event: &PlatformEventData) -> ScrollData {
        let data = event
            .downcast::<LynxEventData>()
            .and_then(|raw| raw.json())
            .map(|json| SerializedScrollData {
                scroll_top: json_f64(&json, &["scrollTop", "scroll_top"]).unwrap_or(0.0),
                scroll_left: json_f64(&json, &["scrollLeft", "scroll_left"]).unwrap_or(0.0),
                scroll_width: json_f64(&json, &["scrollWidth", "scroll_width"]).unwrap_or(0.0)
                    as i32,
                scroll_height: json_f64(&json, &["scrollHeight", "scroll_height"]).unwrap_or(0.0)
                    as i32,
                client_width: json_f64(&json, &["clientWidth", "client_width"]).unwrap_or(0.0)
                    as i32,
                client_height: json_f64(&json, &["clientHeight", "client_height"]).unwrap_or(0.0)
                    as i32,
            })
            .unwrap_or(SerializedScrollData {
                scroll_top: 0.0,
                scroll_left: 0.0,
                scroll_width: 0,
                scroll_height: 0,
                client_width: 0,
                client_height: 0,
            });
        ScrollData::new(data)
    }

    fn convert_selection_data(&self, _event: &PlatformEventData) -> SelectionData {
        SelectionData::new(SerializedSelectionData {})
    }

    fn convert_toggle_data(&self, _event: &PlatformEventData) -> ToggleData {
        ToggleData::new(SerializedToggleData {})
    }

    fn convert_touch_data(&self, _event: &PlatformEventData) -> TouchData {
        TouchData::new(EmptyEventData)
    }

    fn convert_transition_data(&self, _event: &PlatformEventData) -> TransitionData {
        TransitionData::new(EmptyEventData)
    }

    fn convert_visible_data(&self, _event: &PlatformEventData) -> VisibleData {
        VisibleData::new(EmptyEventData)
    }

    fn convert_wheel_data(&self, _event: &PlatformEventData) -> WheelData {
        WheelData::new(EmptyEventData)
    }
}

/// Zero-sized fallback backing for HTML event groups whose payload is not yet populated by Lynx.
struct EmptyEventData;

impl InteractionLocation for EmptyEventData {
    fn client_coordinates(&self) -> ClientPoint {
        ClientPoint::zero()
    }

    fn page_coordinates(&self) -> PagePoint {
        PagePoint::zero()
    }

    fn screen_coordinates(&self) -> ScreenPoint {
        ScreenPoint::zero()
    }
}

impl InteractionElementOffset for EmptyEventData {
    fn element_coordinates(&self) -> ElementPoint {
        ElementPoint::zero()
    }
}

impl ModifiersInteraction for EmptyEventData {
    fn modifiers(&self) -> Modifiers {
        Modifiers::empty()
    }
}

impl PointerInteraction for EmptyEventData {
    fn held_buttons(&self) -> MouseButtonSet {
        MouseButtonSet::empty()
    }

    fn trigger_button(&self) -> Option<MouseButton> {
        None
    }
}

impl HasMouseData for EmptyEventData {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl HasFileData for EmptyEventData {
    fn files(&self) -> Vec<FileData> {
        Vec::new()
    }
}

impl dioxus_html::NativeDataTransfer for EmptyEventData {
    fn get_data(&self, _format: &str) -> Option<String> {
        None
    }

    fn set_data(&self, _format: &str, _data: &str) -> Result<(), String> {
        Ok(())
    }

    fn clear_data(&self, _format: Option<&str>) -> Result<(), String> {
        Ok(())
    }

    fn effect_allowed(&self) -> String {
        String::new()
    }

    fn set_effect_allowed(&self, _effect: &str) {}

    fn drop_effect(&self) -> String {
        String::new()
    }

    fn set_drop_effect(&self, _effect: &str) {}

    fn files(&self) -> Vec<FileData> {
        Vec::new()
    }
}

impl HasDataTransferData for EmptyEventData {
    fn data_transfer(&self) -> DataTransfer {
        DataTransfer::new(EmptyEventData)
    }
}

impl HasDragData for EmptyEventData {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl HasAnimationData for EmptyEventData {
    fn animation_name(&self) -> String {
        String::new()
    }

    fn pseudo_element(&self) -> String {
        String::new()
    }

    fn elapsed_time(&self) -> f32 {
        0.0
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl HasCompositionData for EmptyEventData {
    fn data(&self) -> String {
        String::new()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl HasFocusData for EmptyEventData {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl HasImageData for EmptyEventData {
    fn load_error(&self) -> bool {
        false
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl HasKeyboardData for EmptyEventData {
    fn key(&self) -> Key {
        Key::Unidentified
    }

    fn code(&self) -> Code {
        Code::Unidentified
    }

    fn location(&self) -> Location {
        Location::Standard
    }

    fn is_auto_repeating(&self) -> bool {
        false
    }

    fn is_composing(&self) -> bool {
        false
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl HasPointerData for EmptyEventData {
    fn pointer_id(&self) -> i32 {
        0
    }

    fn width(&self) -> f64 {
        0.0
    }

    fn height(&self) -> f64 {
        0.0
    }

    fn pressure(&self) -> f32 {
        0.0
    }

    fn tangential_pressure(&self) -> f32 {
        0.0
    }

    fn tilt_x(&self) -> i32 {
        0
    }

    fn tilt_y(&self) -> i32 {
        0
    }

    fn twist(&self) -> i32 {
        0
    }

    fn pointer_type(&self) -> String {
        String::new()
    }

    fn is_primary(&self) -> bool {
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl HasResizeData for EmptyEventData {
    fn get_border_box_size(&self) -> dioxus_html::ResizeResult<PixelsSize> {
        Ok(PixelsSize::zero())
    }

    fn get_content_box_size(&self) -> dioxus_html::ResizeResult<PixelsSize> {
        Ok(PixelsSize::zero())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl HasTouchData for EmptyEventData {
    fn touches(&self) -> Vec<TouchPoint> {
        Vec::new()
    }

    fn touches_changed(&self) -> Vec<TouchPoint> {
        Vec::new()
    }

    fn target_touches(&self) -> Vec<TouchPoint> {
        Vec::new()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl HasTransitionData for EmptyEventData {
    fn property_name(&self) -> String {
        String::new()
    }

    fn pseudo_element(&self) -> String {
        String::new()
    }

    fn elapsed_time(&self) -> f32 {
        0.0
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl HasVisibleData for EmptyEventData {
    fn get_bounding_client_rect(&self) -> dioxus_html::VisibleResult<PixelsRect> {
        Ok(PixelsRect::zero())
    }

    fn get_intersection_ratio(&self) -> dioxus_html::VisibleResult<f64> {
        Ok(0.0)
    }

    fn get_intersection_rect(&self) -> dioxus_html::VisibleResult<PixelsRect> {
        Ok(PixelsRect::zero())
    }

    fn is_intersecting(&self) -> dioxus_html::VisibleResult<bool> {
        Ok(false)
    }

    fn get_root_bounds(&self) -> dioxus_html::VisibleResult<PixelsRect> {
        Ok(PixelsRect::zero())
    }

    fn get_time(&self) -> dioxus_html::VisibleResult<std::time::SystemTime> {
        Ok(std::time::UNIX_EPOCH)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl HasWheelData for EmptyEventData {
    fn delta(&self) -> WheelDelta {
        WheelDelta::pixels(0.0, 0.0, 0.0)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
