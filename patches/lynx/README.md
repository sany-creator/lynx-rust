# LynxEngine Patch Series (`patches/lynx/`)

Quilt-style patch series applied to `third_party/lynx` (pinned upstream
`lynx-family/lynx` commit `fb3beae2f0d2f7e536b686fb551f1d4723d14eef`). Follow
[`../AGENTS.md`](../AGENTS.md) for patch granularity, stable numbering, and
formatting rules. [`series`](series) is the single source of truth for active
patches and application order.

## Patch Summary and Upstream Status

| Patch | Category | Summary | Upstream Status |
| --- | --- | --- | --- |
| `0001-Add-native-renderer-C-API-20-primitive-v1.patch` | Feature | Core 20-primitive native renderer C ABI (`core/public/lynx_renderer.h`, byte-identical to `include/lynx_renderer.h`), `"lynx.element_query"` v1 extension, default modern `PageConfig` flags, and unit tests. | Upstreamable |
| `0002-Add-lynx-cssc-host-tool.patch` | Feature | Standalone host `lynx-cssc` CSS fragment compiler and `lynx_cssc_native_test_exec` test target. | Depends on `0001` |
| `0003-Add-Android-native-renderer-host-LynxJNI.patch` | Feature | `LynxShell::CanRunOnTasmThreadNow()`, `LynxJNI` bindings, and Android `LynxView` / `LynxTemplateRender` host registration and teardown. | Depends on `0001` |
| `0004-Add-Clay-embedder-native-renderer-host-CAPI.patch` | Feature | Clay embedder host C API (`lynx_view_register_native_renderer_host` / `unregister`) and macOS `_lynx_renderer_*` symbol export. | Depends on `0001`, `0003` |
| `0005-Downgrade-teardown-lifecycle-logs-from-LOGE.patch` | Bugfix | Downgrade routine teardown logs (`ElementManager::WillDestroy`, `LayoutContext::UnlinkNode*`) from `LOGE`. | Upstreamable |
| `0006-Downgrade-missing-view-log-in-ViewContext-RemoveView.patch` | Bugfix | Downgrade missing-view log in Clay `ViewContext::RemoveView` to `FML_DLOG` matching `DestroyView`. | Upstreamable |
| `0007-Release-ServiceManager-before-EmbedderThreadHost-teardown.patch` | Bugfix | Release Clay `ServiceManager` before `EmbedderThreadHost` teardown so `Actor<UIFrameService>` destroys on a live task runner. | Upstreamable |
| `0008-Destroy-pending-tasks-before-marking-EmbedderTaskRunner-destroyed.patch` | Bugfix | Drain and destroy pending closures in `EmbedderTaskRunner::OnThreadHostDestroyed()` before setting `thread_host_destroyed_ = true`. | Upstreamable |
| `0010-Add-napi-env-dependency-for-Windows-lite-builds.patch` | Build | Link `third_party/napi:env` into Windows lite builds when `enable_napi_binding = false`. | Upstreamable |
| `0011-Add-Linux-symbol-export-filter-for-liblynx.patch` | Build | Add GNU version script (`platform/linux/exported_symbols.sym`) to export only the public C API from `liblynx.so`. | Upstreamable |
| `0012-Port-lynx-cssc-binary-writer-to-Windows.patch` | Bugfix | Port POSIX directory helpers in `template_binary_writer.cc` to Win32 and `#undef GetObject` for rapidjson. | Upstreamable |
| `0013-Enable-host-tool-sources-on-Windows.patch` | Build | Add opt-in `enable_host_tool` GN arg so Windows host tool builds keep Lepus compiler and default `LynxEnv` sources. | Upstreamable |
| `0014-Use-Google-Maven-mirror-for-Jacoco.patch` | Workaround | Fetch JaCoCo from Google's Maven Central mirror to avoid HTTP 429 rate limits from `repo1.maven.org` on CI runners. | Local-Only |
| `0015-Cache-Linux-default-font-manager.patch` | Bugfix | Cache Linux `txt::GetDefaultFontManager()` as a process-wide singleton to avoid repeated font scans per text node. | Upstreamable |
| `0016-Redraw-replaced-GLDirect-surfaces.patch` | Feature | Replay the last matching layer tree (or request a paint fallback) when an asynchronous GLDirect host replaces its surface without resizing. | Upstreamable |
| `0017-Prewarm-Linux-font-manager.patch` | Feature | Export `lynx_windowless_preload_fonts()` on Linux Skia+Fontconfig builds so hosts can prewarm the shared font manager during startup. | Depends on `0015` |
| `0018-Reuse-Linux-system-family-check.patch` | Bugfix | Cache the most recent successful system font family lookup per thread in `FontCollection::IfSystemFontFamily()` on Linux Skia builds. | Upstreamable |
| `0019-Report-painted-Linux-caret.patch` | Bugfix | Report Linux headless caret geometry after `EditableView::PostPaint()` with horizontal scroll and text-alignment offsets applied. | Upstreamable |
| `0020-Align-single-line-input-placeholder.patch` | Bugfix | Align single-line input placeholders using the leading caret gutter and measured paragraph height. | Upstreamable |
| `0021-Linux-single-line-Home-End.patch` | Feature | Handle `Home` and `End` keys in Linux headless single-line editable views. | Upstreamable |
| `0022-Support-Linux-arm64-hosts-in-Habitat-DEPS.patch` | Build | Normalize `aarch64` to `arm64` in Habitat `DEPS` / `DEPS.clay` and fetch Linux arm64 prebuilts and Debian sid sysroot. | Upstreamable |
| `0023-Decouple-Clay-from-BoringSSL.patch` | Build | Gate `LynxWebSocketModule` and BoringSSL deps on `use_net_loader` and provide a self-contained RFC 3174 SHA-1 fallback in `clay/common/sha1.cc`. | Upstreamable |
| `0024-Add-native-renderer-only-build-option-without-QuickJ.patch` | Feature | Add opt-in `enable_native_renderer_only` GN arg dropping QuickJS, LepusNG VM, BTS JS runtime, and Clay JS module registration with minimal desktop symbol exports. | Depends on `0001`, `0004`, `0011`, `0023` |
| `0025-Allow-disabling-OpenGL-on-macOS-Metal-Clay-builds.patch` | Build | Allow disabling `shell_enable_gl` / `skia_use_gl` on macOS Metal Clay builds and guard `CGLImageRepresentation`. | Upstreamable |
| `0027-Support-native-renderer-only-builds-without-libquick.patch` | Feature | Wire `enable_native_renderer_only` into Android Gradle/`BuildConfig`/GN so `liblynx.so` builds and loads without `libquick.so`. | Depends on `0024` |
| `0028-Gate-unused-macOS-frameworks-and-napi_binding_jsc.patch` | Build | Gate `CoreData`, `WebKit`, `JavaScriptCore`, and `napi_binding_jsc` in `platform/darwin/macos/BUILD.gn` behind `enable_lite_production` / `enable_napi_binding`. | Upstreamable |
| `0029-Add-static-library-targets.patch` | Build | Add `complete_static_lib` targets on Linux, Windows, and macOS (`linux_static`, `windows_static`, `lynx_static_library`) for prebuilt static SDK artifacts. | Upstreamable |
| `0030-Document-desktop-static-library-targets.patch` | Build | Document the Linux/macOS/Windows `complete_static_lib` targets and their final-link system library contract. | Depends on `0029` |

Habitat dependency patches live in their own repository directories:
[`../lynx-buildroot/`](../lynx-buildroot/README.md),
[`../skia/`](../skia/README.md), and
[`../freetype2/`](../freetype2/README.md).

## Applying & Testing

```bash
while IFS= read -r patch; do
  [[ -z "$patch" || "$patch" == \#* ]] && continue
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
