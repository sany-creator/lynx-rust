# Lynx native renderer patch series

This directory contains the clean-slate native renderer patch series applied to
the pinned upstream Lynx source. The maintained series is the 3 patches
`0001-0003` listed in `series`.

## Base Revision

- Upstream: <https://github.com/lynx-family/lynx>
- Commit: `fb3beae2f0d2f7e536b686fb551f1d4723d14eef`

## Patches

1. `0001-Add-native-renderer-C-API-20-primitive-v1.patch`
   - Adds `core/public/lynx_renderer.h` (byte-identical to
     `include/lynx_renderer.h`) and exports `lynx_renderer_get_api(1)`.
   - Implements all 20 core orthogonal primitives over Lynx's Fiber
     `ElementManager` as Single Source of Truth (SSOT), identifying elements
     directly by Lynx Core's native `LynxSign` (`Element::impl_id()`,
     `LYNX_INVALID_SIGN = -1`) without a duplicate handle table:
     - Lifecycle & extension seam: `acquire`, `release`, `get_extension`.
     - Standard `"lynx.element_query"` v1 read-only query extension backed
       directly by upstream `LynxElementQuery` (`is_alive`, `get_identity`,
       `get_children`, `find_by_id`, `get_position_info`, `get_attribute`,
       `get_attributes_json`, `get_dataset_json`, `to_json`).
     - Tree & O(1) topology queries: `create_element`, `create_raw_text`,
       `set_raw_text`, `append_child`, `insert_before`, `remove_node`,
       `destroy_node`, `get_related_node`.
     - Typed attributes (`id`, `class`, `style`, `data-*`, typed `lepus::Value`
       including JSON) and O(1) single-property inline style (`set_style`).
     - Per-handle compiled CSS stylesheets (`add_style_sheet`,
       `remove_style_sheet`) using `ElementManager::AdoptStyleSheet` /
       `RemoveStyleSheet` and strict `DecodedCSSFragmentEnd` validation.
     - Events (`add_event_listener`, `remove_event_listener`) with
       capture/bubble/catch flags, `target` / `current_target` / `phase` /
       `timestamp_ms`, and dynamic `stop_propagation` /
       `stop_immediate_propagation`.
     - Native UI method invocation (`invoke` -> async `LYNX_EVENT_INVOKE_RESULT`).
     - Frame commit (`flush`) and thread-safe `post` with guaranteed
       exactly-once live/cancel delivery.
   - Adds `core/renderer/native_renderer_unittest.cc`.
2. `0002-Add-lynx-cssc-host-tool.patch`
   - Adds the standalone host `lynx-cssc` executable and the focused
     `lynx_cssc_native_test_exec` C++ unit test target.
3. `0003-Add-Android-native-renderer-host-LynxJNI.patch`
   - Adds `LynxShell::CanRunOnTasmThreadNow()`, `LynxJNI` native bindings, and
     `LynxView` / `LynxTemplateRender` host registration and teardown adapted
     to upstream's `LynxJNI.java` and `mNativeShellLifecycleLock` lifecycle.

## Applying & Testing

```bash
while IFS= read -r patch; do
  git -C third_party/lynx apply "../../patches/lynx/$patch"
done < patches/lynx/series

cmp -s third_party/lynx/core/public/lynx_renderer.h include/lynx_renderer.h

cd third_party/lynx
tools/env.sh gn gen out/native-renderer-test \
  --args='enable_unittests=true is_debug=false use_flutter_cxx=false'
tools/env.sh ninja -C out/native-renderer-test lynx-cssc lynx-cssc-tests
./out/native-renderer-test/lynx_cssc_native_test_exec
```

> Note: On macOS with Xcode 27+, Lynx's bundled LLVM 18 `ld64.lld` may reject
> `arm64e.x1-macos` `.tbd` stubs from `MacOSX27.0.sdk`; link against a macOS 15
> SDK (e.g. `/Library/Developer/CommandLineTools/SDKs/MacOSX15.4.sdk`).
