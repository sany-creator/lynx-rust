#ifndef EXAMPLES_NATIVE_DEMO_MACOS_BRIDGE_H_
#define EXAMPLES_NATIVE_DEMO_MACOS_BRIDGE_H_

#include <stdint.h>

#include "include/lynx_renderer.h"
#include "platform/embedder/public/capi/lynx_view_builder_capi.h"
#include "platform/embedder/public/capi/lynx_view_capi.h"

// C-compatible declarations for C++ const-ref and patched native-renderer exports
// from the LynxEngine static archive.
void lynx_view_builder_set_screen_size(lynx_view_builder_t* builder,
                                       const float* width, const float* height,
                                       const float* pixel_ratio);
void lynx_view_builder_set_frame(lynx_view_builder_t* builder, const float* x,
                                 const float* y, const float* width,
                                 const float* height);
void lynx_view_set_frame(lynx_view_t* view, const float* x, const float* y,
                         const float* width, const float* height);

// Patched C API exports provided by patches/lynx/0004 (not in the stock upstream
// capi headers checked out in a clean third_party/lynx clone).
uint64_t lynx_view_register_native_renderer_host(lynx_view_t* view);
int lynx_view_unregister_native_renderer_host(lynx_view_t* view,
                                               uint64_t host_token);

// Rust demo entry points linked statically from liblynx_native_demo.a.
void* lynx_native_demo_mount(uint64_t host_token,
                             LynxRendererGetApiFn get_api);
void lynx_native_demo_destroy(void* renderer_ptr);

#endif  // EXAMPLES_NATIVE_DEMO_MACOS_BRIDGE_H_
