#ifndef EXAMPLES_NATIVE_DEMO_MACOS_BRIDGE_H_
#define EXAMPLES_NATIVE_DEMO_MACOS_BRIDGE_H_

#include <stdint.h>

#include "include/lynx_renderer.h"
#include "platform/embedder/public/capi/lynx_view_builder_capi.h"
#include "platform/embedder/public/capi/lynx_view_capi.h"

// C-compatible declarations for C++ const-ref exports in libLynx.dylib.
void lynx_view_builder_set_screen_size(lynx_view_builder_t* builder,
                                       const float* width, const float* height,
                                       const float* pixel_ratio);
void lynx_view_builder_set_frame(lynx_view_builder_t* builder, const float* x,
                                 const float* y, const float* width,
                                 const float* height);
void lynx_view_set_frame(lynx_view_t* view, const float* x, const float* y,
                         const float* width, const float* height);

// Rust demo entry points exported by liblynx_native_demo.dylib.
void* lynx_native_demo_mount(uint64_t host_token,
                             const void* (*get_api)(uint32_t));
void lynx_native_demo_destroy(void* renderer_ptr);

#endif  // EXAMPLES_NATIVE_DEMO_MACOS_BRIDGE_H_
