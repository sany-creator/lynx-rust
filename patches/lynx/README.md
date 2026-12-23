# Lynx native renderer patch series

This directory contains the clean-slate native renderer patch series applied to
the pinned upstream Lynx source. The maintained series is the ordered list in
`series`.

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
     `lynx_cssc_native_test_exec` C++ unit test target. The executable links the
     renderer DOM, AES, and rapidjson targets so the encoder's vtable and
     element references resolve on every host platform. Windows links with
     `/FORCE:MULTIPLE` because `dom:dom` and the template generator both
     define `lynx::tasm::Fragment`.
3. `0003-Add-Android-native-renderer-host-LynxJNI.patch`
   - Adds `LynxShell::CanRunOnTasmThreadNow()`, `LynxJNI` native bindings, and
     `LynxView` / `LynxTemplateRender` host registration and teardown adapted
     to upstream's `LynxJNI.java` and `mNativeShellLifecycleLock` lifecycle.
4. `0004-Add-Clay-embedder-native-renderer-host-CAPI.patch`
   - Adds Clay embedder host C API (`lynx_view_register_native_renderer_host`)
     and exports `lynx_renderer_*` from the macOS dylib.
5. `0005-Downgrade-teardown-lifecycle-logs-from-LOGE.patch`
   - Downgrades routine teardown lifecycle logs (`ElementManager::WillDestroy`,
     `LayoutContext::UnlinkNode*`) from `LOGE`.
6. `0006-Downgrade-missing-view-log-in-ViewContext-RemoveView.patch`
   - Downgrades the missing-view log in Clay `ViewContext::RemoveView` to
     `FML_DLOG`.
7. `0007-Release-ServiceManager-before-EmbedderThreadHost-teardown.patch`
   - Releases the Clay `ServiceManager` before `EmbedderThreadHost` teardown so
     `Actor<UIFrameService>` shuts down on a live `EmbedderTaskRunner`.
8. `0008-Destroy-pending-tasks-before-marking-EmbedderTaskRunner-destroyed.patch`
   - Drains and destroys pending closures in
     `EmbedderTaskRunner::OnThreadHostDestroyed()` before setting
     `thread_host_destroyed_ = true`.
9. `0009-Enable-default-PageConfig-CSS-and-layout-features-in.patch`
   - Enables default `PageConfig` CSS and layout features in `NativeRenderer`.
10. `0010-Add-napi-env-dependency-for-Windows-lite-builds.patch`
    - Links `third_party/napi:env` into the Windows lite build so `core/shell`'s
      `Napi::` wrapper references resolve when `enable_napi_binding = false`.
11. `0011-Add-Linux-symbol-export-filter-for-liblynx.patch`
    - Adds the GNU version script for exporting only the public C API from
      `liblynx.so` and links the Linux target with it.
12. `0012-Port-lynx-cssc-binary-writer-to-Windows.patch`
    - Replaces the POSIX-only directory helpers in the template binary writer
      (`dirent.h`, `lstat`, `unistd.h`) with Win32 equivalents and neutralizes
      the `windows.h` `GetObject` macro that collides with rapidjson.
13. `0013-Enable-host-tool-sources-on-Windows.patch`
    - Adds an opt-in `enable_host_tool` arg so `lynx-cssc` keeps the Lepus
      encoder sources, QuickJS, and the default `LynxEnv` implementation that
      Windows runtime builds strip, while `lynx.dll` stays unchanged.
14. `0014-Use-Google-Maven-mirror-for-Jacoco.patch`
    - Switches the JaCoCo dependency download to Google's Maven Central mirror
      to avoid HTTP 429 responses from `repo1.maven.org` on shared CI runners.
15. `0015-Cache-Linux-default-font-manager.patch`
    - Reuses the default Linux font manager across text nodes.
16. `0016-Redraw-replaced-GLDirect-surfaces.patch`
    - Lets an asynchronous GLDirect host request a frame after replacing its
      surface. Clay replays the last layer tree if the viewport size matches
      and requests a paint if replay is unavailable or fails.
17. `0017-Prewarm-Linux-font-manager.patch`
    - Exports `lynx_windowless_preload_fonts` in Linux Skia builds with
      Fontconfig so the host can initialize the shared manager before layout.
18. `0018-Reuse-Linux-system-family-check.patch`
    - Caches one successful system font family lookup per thread on Linux
      with Skia. Sibling text nodes can reuse the result for the same family.
19. `0019-Windowless-focused-editing-state.patch`
    - Exposes optional synchronous get/set functions for the focused Clay
      editor. Text is UTF-8; selection and composition offsets count UTF-16
      units. Linux reports the caret after alignment and scrolling.
20. `0020-Align-single-line-input-placeholder.patch`
    - Uses the leading caret gutter and measured paragraph height to align
      single-line placeholders with entered text.

Compiler-config patches for the Habitat-synced `third_party/lynx/build` checkout
are kept in [`../lynx-buildroot/`](../lynx-buildroot/).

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
