//! Safe [`NativeView`] trait, borrowed [`NativeViewContext`], and ref-counted [`NativeViewHandle`].

use std::ffi::{CString, c_int};
use std::ops::Deref;
use std::ptr::{self, NonNull};

use lynx_renderer::{Error, Status};

use crate::ffi::{LynxNativeViewOpaque, NativeViewApi};
use crate::types::{
    MethodReply, MethodStatus, MotionEvent, NativeValue, NativeValueMap, NativeViewLayout,
    SurfaceBufferMode, SurfaceColorSpace, SurfaceHandle,
};
use crate::value::encode_lynx_value;

/// Borrowed context passed to [`NativeView`] callbacks for interacting with Clay.
///
/// To retain a handle beyond a callback (for example, to push surfaces or events from a background
/// producer thread), call [`Self::handle`] to acquire a ref-counted [`NativeViewHandle`].
pub struct NativeViewContext {
    raw: NonNull<LynxNativeViewOpaque>,
    api: NativeViewApi,
}

impl NativeViewContext {
    pub(crate) fn from_raw(raw: NonNull<LynxNativeViewOpaque>, api: NativeViewApi) -> Self {
        Self { raw, api }
    }

    /// Retains a ref-counted [`NativeViewHandle`] that can outlive the callback and be shared
    /// across threads.
    pub fn handle(&self) -> NativeViewHandle {
        unsafe {
            let _ = (self.api.retain)(self.raw.as_ptr());
        }
        NativeViewHandle {
            inner: Self {
                raw: self.raw,
                api: self.api,
            },
        }
    }

    /// Acquires the next back-buffer surface of size `(width, height)` in physical pixels.
    ///
    /// The returned [`SurfaceHandle`] is borrowed from Clay and must not be released by the caller.
    /// After writing to the surface, call [`Self::swap_back`] and [`Self::mark_dirty`].
    pub fn acquire_surface(&self, width: i32, height: i32) -> Option<SurfaceHandle> {
        if width <= 0 || height <= 0 {
            return None;
        }
        let ptr = unsafe { (self.api.acquire_surface)(self.raw.as_ptr(), width, height) };
        SurfaceHandle::from_raw(ptr.cast())
    }

    /// Acquires a back-buffer surface and assigns a 3x3 row-major texture coordinate transform.
    pub fn acquire_surface_with_transform(
        &self,
        width: i32,
        height: i32,
        transform: &[f32; 9],
    ) -> Option<SurfaceHandle> {
        if width <= 0 || height <= 0 {
            return None;
        }
        let acquire = self.api.acquire_surface_with_transform?;
        let ptr = unsafe { acquire(self.raw.as_ptr(), width, height, transform.as_ptr()) };
        SurfaceHandle::from_raw(ptr.cast())
    }

    /// Acquires a back-buffer surface for serialized windowless synchronous composition.
    pub fn acquire_surface_for_sync_draw(&self, width: i32, height: i32) -> Option<SurfaceHandle> {
        if width <= 0 || height <= 0 {
            return None;
        }
        let acquire = self.api.acquire_surface_for_sync_draw?;
        let ptr = unsafe { acquire(self.raw.as_ptr(), width, height) };
        SurfaceHandle::from_raw(ptr.cast())
    }

    /// Presents an externally owned platform graphics handle into Clay's `SharedImageSink`.
    ///
    /// # Safety
    ///
    /// `handle` must be a valid platform graphics handle compatible with the active Clay backend
    /// (for example, an `IOSurfaceRef` on macOS or a D3D shared `HANDLE` on Windows).
    pub unsafe fn present_surface(
        &self,
        width: i32,
        height: i32,
        transform: Option<&[f32; 9]>,
        handle: SurfaceHandle,
    ) -> bool {
        if width <= 0 || height <= 0 {
            return false;
        }
        let transform_ptr = transform.map_or(ptr::null(), |m| m.as_ptr());
        unsafe {
            (self.api.present_surface)(
                self.raw.as_ptr(),
                width,
                height,
                transform_ptr,
                handle.as_raw().cast(),
            )
        }
    }

    /// Publishes the currently acquired back buffer so Clay composites it on the next frame.
    pub fn swap_back(&self) -> bool {
        unsafe { (self.api.swap_back)(self.raw.as_ptr()) }
    }

    /// Dispatches a custom DOM event (for example, `"ready"` or `"press"`) back to the Lynx page.
    pub fn trigger_event(&self, name: &str, params: NativeValueMap) -> Result<(), Error> {
        if name.is_empty() {
            return Err(Error::new(
                Status::InvalidArgument,
                "native view event name must not be empty",
            ));
        }
        let cname = CString::new(name).map_err(|_| {
            Error::new(
                Status::InvalidArgument,
                "native view event name must not contain interior NUL bytes",
            )
        })?;
        // `NativePlatformView::TriggerEvent` consumes `raw_params` and drops its reference.
        let raw_params = encode_lynx_value(&self.api, &NativeValue::Map(params));
        unsafe { (self.api.trigger_event)(self.raw.as_ptr(), cname.as_ptr(), raw_params) };
        Ok(())
    }

    /// Requests keyboard/input focus for this native view inside Clay.
    pub fn request_focus(&self) {
        unsafe { (self.api.request_focus)(self.raw.as_ptr()) };
    }

    /// Marks this native view dirty so Clay schedules a repaint.
    pub fn mark_dirty(&self) {
        unsafe { (self.api.mark_dirty)(self.raw.as_ptr()) };
    }

    /// Declares the source pixel color space of buffers produced by this view.
    pub fn set_surface_color_space(&self, color_space: SurfaceColorSpace) -> bool {
        let Some(set_cs) = self.api.set_surface_color_space else {
            return false;
        };
        unsafe { set_cs(self.raw.as_ptr(), color_space as c_int) }
    }

    /// Returns the currently configured surface color space.
    pub fn surface_color_space(&self) -> SurfaceColorSpace {
        let Some(get_cs) = self.api.get_surface_color_space else {
            return SurfaceColorSpace::Srgb;
        };
        SurfaceColorSpace::from_raw(unsafe { get_cs(self.raw.as_ptr()) })
    }
}

/// Ref-counted, thread-safe handle to a Clay native view (`lynx_native_view_retain` / `release`).
///
/// Derefs to [`NativeViewContext`], allowing background threads to submit frames, trigger events,
/// or mark the view dirty safely.
pub struct NativeViewHandle {
    inner: NativeViewContext,
}

// SAFETY: `LynxNativeViewPrivate` uses atomic refcounting and `NativeViewApi` is immutable.
unsafe impl Send for NativeViewHandle {}
unsafe impl Sync for NativeViewHandle {}

impl Clone for NativeViewHandle {
    fn clone(&self) -> Self {
        self.inner.handle()
    }
}

impl Deref for NativeViewHandle {
    type Target = NativeViewContext;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl Drop for NativeViewHandle {
    fn drop(&mut self) {
        unsafe { (self.inner.api.release)(self.inner.raw.as_ptr()) };
    }
}

/// Host-side implementation of a custom Clay native component.
///
/// Every method has a default implementation so components only override what they need.
/// Destruction of the Rust value itself happens when Clay releases the final reference to the
/// underlying `lynx_native_view_t`.
pub trait NativeView: Send + 'static {
    /// Whether this view handles scrolling gestures itself (defaults to `false`).
    fn is_scroll_enabled(&self) -> bool {
        false
    }

    /// Whether Clay should allocate a `SharedImageSink` for custom surface rendering
    /// (defaults to `false`).
    fn is_surface_enabled(&self) -> bool {
        false
    }

    /// Swapchain buffer mode when [`Self::is_surface_enabled`] is `true` (defaults to `Double`).
    fn surface_buffer_mode(&self) -> SurfaceBufferMode {
        SurfaceBufferMode::Double
    }

    /// Called once when Clay initializes the native view instance. Return `false` to abort creation.
    fn on_create(&mut self, _ctx: &NativeViewContext) -> bool {
        true
    }

    /// Called when the element is attached to Clay's view tree.
    fn on_attach(&mut self, _ctx: &NativeViewContext) {}

    /// Called when the element is detached from Clay's view tree.
    fn on_detach(&mut self, _ctx: &NativeViewContext) {}

    /// Called when the Lynx DOM element is destroyed.
    fn on_destroy(&mut self, _ctx: &NativeViewContext) {}

    /// Called whenever Clay lays out or resizes the view.
    fn on_layout_changed(&mut self, _ctx: &NativeViewContext, _layout: NativeViewLayout) {}

    /// Called whenever the page updates attributes or registered event names on this element.
    fn on_properties_changed(
        &mut self,
        _ctx: &NativeViewContext,
        _attrs: &NativeValueMap,
        _events: &[String],
    ) {
    }

    /// Called when Clay forwards a pointer, mouse, scroll, or trackpad event to this view.
    fn on_motion_event(&mut self, _ctx: &NativeViewContext, _event: &MotionEvent) {}

    /// Called when focus enters or leaves this view.
    fn on_focus_changed(&mut self, _ctx: &NativeViewContext, _focused: bool, _is_leaf: bool) {}

    /// Called when the page invokes a UI method (`ctx.invoke(sign, method, params)`).
    fn on_method_invoked(
        &mut self,
        _ctx: &NativeViewContext,
        _method: &str,
        _params: &NativeValueMap,
        reply: MethodReply,
    ) {
        reply.err(MethodStatus::MethodNotFound, NativeValue::Null);
    }
}
