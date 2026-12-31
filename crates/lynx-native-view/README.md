# `lynx-native-view`

Safe Rust abstraction for registering desktop Clay custom native views (`lynx_view_builder_register_native_view`) on `lynx-host`'s `LynxViewBuilder`.

## Scope

- Desktop Clay targets only (`macOS`, `Linux`, `Windows`).
- Works with static Rust pages (`lynx-dioxus`, `lynx-leptos`, raw `lynx-renderer`) and dynamic `wasm32` pages (`lynx-wasm`) without changing `lynx-renderer`'s 20-primitive ABI.
- Exposes typed raw platform surface handles (`IOSurfaceRef` on macOS, Clay SHM image on Linux, D3D shared `HANDLE` on Windows) so GPU-backed renderers remain zero-copy. On Linux, surface-backed views (`is_surface_enabled() == true`) require EGL rendering (software mode supports non-surface native views only).

## Usage

```rust
use lynx_host::WindowConfig;
use lynx_native_view::{
    MethodReply, MotionEvent, NativeValueMap, NativeView, NativeViewBuilderExt,
    NativeViewContext, NativeViewLayout,
};

struct MyCustomView;

impl NativeView for MyCustomView {
    fn on_properties_changed(
        &mut self,
        _ctx: &NativeViewContext,
        attrs: &NativeValueMap,
        _events: &[String],
    ) {
        let _ = attrs;
    }

    fn on_layout_changed(&mut self, _ctx: &NativeViewContext, _layout: NativeViewLayout) {}

    fn on_motion_event(&mut self, ctx: &NativeViewContext, event: &MotionEvent) {
        let _ = (ctx, event);
    }

    fn on_method_invoked(
        &mut self,
        _ctx: &NativeViewContext,
        method: &str,
        _params: &NativeValueMap,
        reply: MethodReply,
    ) {
        let _ = method;
        reply.ok(NativeValueMap::new().into());
    }
}

let config = WindowConfig::default().with_lynx_view_configurator(|builder| {
    builder.register_native_view("x-custom-view", || MyCustomView)
});
```
