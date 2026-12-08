#ifndef EXAMPLES_DIOXUS_NATIVE_DEMO_MACOS_BRIDGE_H_
#define EXAMPLES_DIOXUS_NATIVE_DEMO_MACOS_BRIDGE_H_

#include <stdint.h>

#include "include/lynx_renderer.h"
#include "platform/embedder/public/capi/lynx_view_builder_capi.h"
#include "platform/embedder/public/capi/lynx_view_capi.h"

void lynx_view_builder_set_screen_size(lynx_view_builder_t* builder,
                                       const float* width, const float* height,
                                       const float* pixel_ratio);
void lynx_view_builder_set_frame(lynx_view_builder_t* builder, const float* x,
                                 const float* y, const float* width,
                                 const float* height);
void lynx_view_set_frame(lynx_view_t* view, const float* x, const float* y,
                         const float* width, const float* height);

void* lynx_dioxus_mount(uint64_t host_token, LynxRendererGetApiFn get_api);
void lynx_dioxus_destroy(void* renderer_ptr);

#endif  // EXAMPLES_DIOXUS_NATIVE_DEMO_MACOS_BRIDGE_H_
