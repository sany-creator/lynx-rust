# Lynx SDK 体积优化方案

> **Historical note:** this document records the earlier dynamic desktop SDK
> size-optimization work (`libLynx.dylib` / `liblynx.so` / `lynx.dll`). Starting
> with the static-only desktop delivery, release archives contain the static
> `libLynx.a` / `Lynx.lib` SDK packages; the Android AAR remains dynamic. See
> [Static Linking](static-linking.md) for the current delivery layout and
> measurements.

本文档记录预编译 Lynx SDK（macOS Clay、Linux Clay 与 Android `arm64-v8a`）的体积基线、已落地的配置级裁剪与后续可选的深度裁剪方案。

## 1. 当前体积基线

以下为最初优化前基线（`lynx-sdk-fb3beae2-8e4372a2`）实测；当前 `crates/lynx-build-support/src/sdk.rs` 已 pin 至完成本轮深度裁剪后的 CI 预构建版本 `lynx-sdk-fb3beae2-6602d17b`：

| 平台 | 核心产物（未压缩） | 主要体积来源 |
| --- | --- | --- |
| **macOS (`arm64`)** | `libLynx.dylib` 15.4 MB（归档 6.9 MB） | `__TEXT` 14.5 MB（`__text` 12.7 MB，已开启 `-Oz` + ThinLTO + `strip -x`）；`__LINKEDIT` 344 KB；已关闭 SVG/Skottie/PDF、V8、NAPI、Inspector、Logbox、LepusNG worklet |
| **Linux (`x86_64`)** | `liblynx.so` 37.6 MB | `.text` 21.9 MB（release 仍为 `-O2` 且未启用 LTO）；`.dynstr` 3.6 MB + `.dynsym` 1.3 MB + relocations/PLT ~3.0 MB（未过滤动态导出，存在 55,050 个动态导出符号）；`.eh_frame` 3.5 MB |
| **Android (`arm64-v8a`)** | `liblynx.so` 6.98 MB<br>`libquick.so` 2.59 MB<br>`libnapi.so` 0.41 MB<br>`classes.jar` 2.59 MB（AAR 5.30 MB） | Release 构建仍在 Gradle 中设置 `lynx_in_debug=true`（带入 Testbench Recorder/Replay）；`compiler_optimization_level=O3`；`enable_lite_keep_lepus_vm=true` 保留旧 Lepus VM；`enable_napi_binding=false` 仍打包 `libnapi.so`；`classes.jar` 压缩率低占 AAR 体积大头 |

## 2. 已落地的配置级裁剪

### macOS (`clay_macos`)

仅调整 [`scripts/build-lynx-sdk.sh`](../scripts/build-lynx-sdk.sh) 中的 GN 参数与打包步骤：

- 打包前执行 `strip -x libLynx.dylib`（仅清除非全局本地符号，保留导出表），`__LINKEDIT` 29.0 MB → 344 KB。
- `args.gn` 开启 `enable_lite = true`、`enable_lite_production = true`、`enable_lto = true`；关闭 `enable_v8`、`enable_lepusng_worklet`、`enable_napi_binding`、`enable_inspector`、`enable_inspector_test`、`enable_logbox`、`disable_rts_ng`、`disable_rts_devtool`、`skia_enable_skottie`、`build_lepus_compile`、`skia_enable_svg`、`enable_svg`。
- 保持 `enable_embedder_lite = false` 以保留 `ENABLE_WINDOWLESS` 无头渲染器。
- 结果：`libLynx.dylib` 45.4 MB → 15.4 MB（`__TEXT` 17.8 MB → 14.5 MB）。

### Linux (`liblynx.so`)

- [`patches/lynx/0011-Add-Linux-symbol-export-filter-for-liblynx.patch`](../patches/lynx/0011-Add-Linux-symbol-export-filter-for-liblynx.patch)：新增 GNU version script `platform/linux/exported_symbols.sym`，仅导出公开 C API（`lynx_env_*`、`lynx_renderer_*`、`lynx_view_*`、`lynx_windowless_*` 等），配合移除 `disable_visibility_hidden = true` 让编译器默认隐藏内部符号，减少动态符号表与重定位并允许 GC 未引用代码。
- [`patches/lynx-buildroot/0001-Enable-Oz-and-ThinLTO-for-Linux-release-builds.patch`](../patches/lynx-buildroot/0001-Enable-Oz-and-ThinLTO-for-Linux-release-builds.patch)：为 `third_party/lynx/build/config/compiler/BUILD.gn` 的 release `optimize` 配置补充 Linux 分支，启用 `-Oz`、`-faddrsig`、ThinLTO（`-flto=thin`）、`-O2` LTO 链接优化以及 `ld.lld` 的 `--icf=all`（`enable_optimize_with_O2 = true` 可回退 `-O2`）。
- `third_party/lynx/build` 属于 Habitat 同步的 `lynx-family/buildroot`，不在 `third_party/lynx` Git 仓库内，因此单独维护在 `patches/lynx-buildroot/`，由 `scripts/build-lynx-sdk.sh` 在 `hab sync` 之后应用，并计入 `scripts/lynx-sdk-tag.sh` 的 SDK tag 指纹。
- 在 Linux x86_64 环境重建实测（`--platform linux --skip-sync`，完整应用 0001–0010 + buildroot patch）：
  - `liblynx.so`：37.64 MB → **15.81 MB（-58.0%）**，其中 `.text` 21.86 MB → 10.23 MB（-53.2%），`.dynstr` 3.57 MB → 14 KB。
  - 动态导出符号从 55,050 个降至 **319 个**，全部为公开 C API；`lynx-host` 使用的 55 个 `dlsym` 符号全部存在。
  - 通过 C 探针加载验证 `lynx_renderer_get_api()` 返回 `abi_version = 1`、`struct_size = sizeof(LynxRendererApi)`，且 `lynx_env_get_sdk_version()` 可正常调用。
  - 单独打包 `liblynx.so` 的 `.tar.gz` 从 15 MB 降至 6.6 MB。

### Android (`arm64-v8a`)

- 通过 Gradle 属性关闭 release 中的调试路径并切换到体积优化：
  - `-PbuildLynxDebugSo=true`：避免 `build.gradle` 在 release 中注入 `lynx_in_debug=true` 与 `enable_trace=perfetto`，移除 Testbench Recorder/Replay 等调试模块。
  - `-Pcompiler_optimization_level=Oz`：覆盖 `gradle.properties` 中的 `O3`。
  - `-Penable_lite_keep_lepus_vm=false`：仅保留 LepusNG/PrimJS 路径，剔除旧 Lepus VM 源码。
- 停止打包未启用的 `libnapi.so`（`enable_napi_binding=false` 时 `liblynx.so` 仅 `DT_NEEDED libquick.so`），同步更新 [`examples/android/app/build.gradle.kts`](../examples/android/app/build.gradle.kts)。
- 本地重建实测：
  - `liblynx.so`：6.98 MB → **4.26 MB（-39.0%）**，其中 `.text` 5.62 MB → 2.52 MB（-55.2%）。
  - `lynx-native-renderer` AAR：5.30 MB → **4.31 MB（-18.7%）**（剩余主要由 `classes.jar` 2.59 MB 构成）。
  - Android native 运行时产物（`liblynx.so` + `libquick.so`，移除 `libnapi.so`）：9.98 MB → **6.85 MB（-31.4%）**。

## 3. 深度裁剪：零 BoringSSL、`-fno-exceptions`、纯原生渲染（零 QuickJS）、系统 FreeType2 与 Skia/OpenGL 精简

在配置级裁剪之上，桌面端与 Android 预编译产物进一步落地以下深度裁剪补丁：

1. **桌面端关闭 C++ 异常与过量栈保护（保留 unwind tables 以支持崩溃堆栈回溯）**：
   - [`patches/lynx-buildroot/0007-Add-opt-in-desktop-no-exceptions-flag.patch`](../patches/lynx-buildroot/0007-Add-opt-in-desktop-no-exceptions-flag.patch) 新增默认关闭的 `disable_cpp_exceptions` GN 开关（不影响需要异常处理的 `lynx-cssc`），为 macOS / Linux 运行时库启用 `//build/config/gcc:no_exceptions`（`-fno-exceptions`）；并在 Linux `use_flutter_cxx = true` 下将 `libcxxabi` 切换为 `cxa_noexception.cpp` + `cxa_thread_atexit.cpp`，同步移除 `cxa_personality.cpp` 与 `libunwind` 依赖。
   - [`patches/lynx-buildroot/0009-Add-opt-in-standard-stack-protector-on-macOS.patch`](../patches/lynx-buildroot/0009-Add-opt-in-standard-stack-protector-on-macOS.patch) 新增独立的 `use_standard_stack_protector` 开关，将 macOS 栈保护由 `-fstack-protector-all` 对齐 Linux 的 `-fstack-protector --param=ssp-buffer-size=4`。macOS 与 Linux 均保留完整 unwind tables，以保证原生崩溃堆栈与性能采样可用。
2. **彻底移除 Clay 的 BoringSSL 依赖与无用系统框架**：
   - [`patches/lynx/0023-Decouple-Clay-from-BoringSSL.patch`](../patches/lynx/0023-Decouple-Clay-from-BoringSSL.patch) 将桌面端 `LynxWebSocketModule` 门控在 `use_net_loader` 下，并在 `use_net_loader = false` 时改用 `clay/common/sha1.cc` 内置 RFC 3174 SHA-1 实现（`lynx-host` 已通过 `lynx_generic_resource_fetcher` 承接 HTTP/HTTPS 资源加载）。
   - [`patches/lynx/0028-Gate-unused-macOS-frameworks-and-napi_binding_jsc.patch`](../patches/lynx/0028-Gate-unused-macOS-frameworks-and-napi_binding_jsc.patch) 在 macOS 裁剪未使用的 `napi_binding_jsc`、`CoreData`、`WebKit` 与 `JavaScriptCore` 框架。配合关闭 `enable_clay_map`、`enable_clay_bounce`、`enable_clay_nested_scroll`、`enable_non_builtin_views`、`skia_use_perfetto`、`skia_use_piex` 与开启 `-fvisibility=hidden`。
3. **纯原生渲染构建开关（零 QuickJS / BTSRuntime / Radon，覆盖桌面端与 Android）**：
   - [`patches/lynx/0024-Add-native-renderer-only-build-option-without-QuickJ.patch`](../patches/lynx/0024-Add-native-renderer-only-build-option-without-QuickJ.patch) 引入 `enable_native_renderer_only` GN 开关，移除 `third_party/quickjs:quickjs_source`（含 `libregexp`）、JSI QuickJS、LepusNG VM 与 QuickJS/LepusNG profiler 编译单元，复用上游内置的无 JS shim（`lynx_value_extended_empty.cc` 与 `empty_renderer_functions.cc`），并在 `js_realm_manager.cc`、`js_cache_manager_facade.cc`、`regexp_api.cc`、`string_api.cc`、`template_entry.cc` 与 Clay `LynxModuleFactory` 入口处门控剩余引用，使非 LTO 平台（如 Windows）与 Android 同样零未定义 QuickJS / `libregexp` 符号；macOS 与 Linux 切换至 `exported_symbols_native_renderer.sym` 最小导出表（声明为 GN `inputs`，完整覆盖 `lynx-host` 全部 C API）。
   - [`patches/lynx/0027-Support-native-renderer-only-builds-without-libquick.patch`](../patches/lynx/0027-Support-native-renderer-only-builds-without-libquick.patch) 将 `enable_native_renderer_only` 接入 Android：`webassembly_bridge.cc` 门控 QuickJS 引用、`platform/android/lynx_android/` 透传 Gradle/BuildConfig/GN 参数、启用时跳过 `-lquick` 链接且 `LynxLiteConfigs.requireQuickSharedLibrary()` 返回 `false`。`scripts/build-lynx-sdk.sh` 同步为 Android 开启 `-Penable_native_renderer_only=true` 与 `-Penable_packrel=true`（`DT_ANDROID_RELA` 要求 Android API 23+，与 `examples/android` 的 `minSdkVersion 24` 及 16 KB 页对齐兼容），停止打包 `libquick.so` 并通过 `readelf -d` 断言 `liblynx.so` 不含 `DT_NEEDED libquick.so`。
4. **macOS 移除 OpenGL 后端**：[`patches/lynx/0025-Allow-disabling-OpenGL-on-macOS-Metal-Clay-builds.patch`](../patches/lynx/0025-Allow-disabling-OpenGL-on-macOS-Metal-Clay-builds.patch) 允许 macOS Metal 构建关闭 `shell_enable_gl` 与 `skia_use_gl`（窗口走 Metal、无头走 Software），移除 Ganesh-GL、`CGLImageRepresentation` 与 `OpenGL.framework`。
5. **Skia 深度精简与 Linux 动态链接系统 FreeType2**：
   - Skia 补丁拆分为独立关注点维护在 [`patches/skia/`](../patches/skia/README.md)：[`0003-Gate-macOS-OpenGL-framework-on-skia_use_gl.patch`](../patches/skia/0003-Gate-macOS-OpenGL-framework-on-skia_use_gl.patch)（按 `skia_use_gl` 门控 macOS `OpenGL.framework`）、[`0004-Disable-Skia-tracing-when-enable_trace-is-none.patch`](../patches/skia/0004-Disable-Skia-tracing-when-enable_trace-is-none.patch)（`enable_trace == "none"` 时为桌面端定义 `SK_DISABLE_TRACING`）、[`0005-Guard-SK_ENABLE_OPTIMIZE_SIZE-macros-with-ifndef.patch`](../patches/skia/0005-Guard-SK_ENABLE_OPTIMIZE_SIZE-macros-with-ifndef.patch)（修复 `SkTypes.h` 宏重定义以启用 `skia_enable_optimize_size = true` / `SK_DISABLE_SDF_TEXT`）；并在桌面端关闭 `skia_enable_precompile`、`skia_enable_sksl_in_raster_pipeline` 以及未使用的 WebP/JPEG 编码器（使用 Skia 内置 `skia_use_no_webp_encode` / `skia_use_no_jpeg_encode`，保留全部图片解码与 PNG 截图编码；注意 `lynx_view_take_snapshot` 因此仅支持 PNG 格式，JPEG 快照请求会返回失败）。
   - [`patches/freetype2/0001-Allow-linking-system-FreeType2-on-Linux.patch`](../patches/freetype2/0001-Allow-linking-system-FreeType2-on-Linux.patch) 与 [`patches/skia/0006-Inherit-FreeType2-include-dirs-from-public-config.patch`](../patches/skia/0006-Inherit-FreeType2-include-dirs-from-public-config.patch) 新增默认关闭的 Linux 专属 `use_system_freetype` 开关并移除 Skia 中的硬编码头文件目录；Linux 构建启用后，Skia 与 HarfBuzz 共同动态链接 Debian sysroot 中的 `libfreetype.so.6`（`libfontconfig.so.1` 运行期本就依赖它，保持 `GLIBC_2.18` 兼容），避免静链 790 KB 的 `libfreetype2.a`；打包时使用 `strip --strip-unneeded -R .comment -R .note.gnu.gold-version` 清理额外元数据节。

### CI 最终实测汇总（`lynx-sdk-fb3beae2-6602d17b`，保留 unwind tables）

| 平台 | 优化前基线 | 配置级裁剪后（`78cae6b4`） | 深度裁剪后（`6602d17b`） | 归档变化（`78cae6b4` → `6602d17b`） | 验证状态 |
| --- | --- | --- | --- | --- | --- |
| **macOS (`arm64`)** | `libLynx.dylib` 45.4 MiB | `libLynx.dylib` 15.52 MiB（`.tar.gz` 6.86 MiB） | **`libLynx.dylib` 7.35 MiB**（`7,705,264 B`，`103` 导出，保留 `__unwind_info`） | 6.86 MiB → **3.95 MiB（-42.3%）** | 线上产物实测：`dialect-demo` 6 张 1520×1520 无头渲染、工作区测试与 `lynx-cssc` 全通过 |
| **macOS (`x86_64`)** | — | `.tar.gz` 7.28 MiB | **`libLynx.dylib` 7.92 MiB**（`8,306,200 B`，`103` 导出，保留 `__unwind_info`） | 7.28 MiB → **4.16 MiB（-42.9%）** | 线上产物导出表、框架依赖与 SHA-256 校验通过 |
| **Linux (`x86_64`)** | `liblynx.so` 37.64 MiB | `liblynx.so` 15.81 MiB（`.tar.gz` 7.03 MiB） | **`liblynx.so` 8.94 MiB**（`9,372,928 B`，`104` 导出，`GLIBC_2.18`，保留 `.eh_frame`） | 7.03 MiB → **4.28 MiB（-39.1%）** | 线上产物 `DT_NEEDED`、`GLIBC_2.18`、导出表与 SHA-256 校验通过 |
| **Linux (`arm64`)** | — | `.tar.gz` 6.84 MiB | **`liblynx.so` 8.63 MiB**（`9,052,848 B`，`104` 导出，`GLIBC_2.18`，保留 `.eh_frame`） | 6.84 MiB → **4.30 MiB（-37.2%）** | OrbStack `ubuntu:24.04` `arm64` 加载线上产物 `dlopen`、`lynx_renderer_get_api` 与 `lynx-cssc` 全通过 |
| **Windows (`x64`)** | — | `.tar.gz` 7.93 MiB | **`lynx.dll` 13.33 MiB**（`13,979,648 B`） | 7.93 MiB → **6.19 MiB（-21.9%）** | 线上产物 COFF 导出表（含 `lynx_renderer_get_api` 与 `lynx_resource_response_set_error_message`）及 SHA-256 校验通过 |
| **Android (`arm64-v8a`)** | 原生 9.98 MiB（`liblynx` 6.98 + `libquick` 2.59 + `libnapi` 0.41） | 原生 6.85 MiB（`liblynx` 4.26 + `libquick` 2.59，`.tar.gz` 5.50 MiB） | **`liblynx.so` 2.72 MiB**（`2,847,240 B`，`libquick.so` **`0 B`**；AAR **3.59 MiB**） | 5.50 MiB → **4.00 MiB（-27.2%）** | 线上产物零 `DT_NEEDED libquick.so`、`DT_ANDROID_RELA` `34 KB`、16 KB `LOAD` 对齐（`0x4000`）、仅 3 个导出符号（要求 Android API 23+） |

## 4. 图形后端选型：桌面端保留 Skia，暂不切换 Skity

在保留 Skia 的前提下，macOS `arm64` `libLynx.dylib` 已降至 **7.35 MiB**（含 `icudtl.dat` 的归档为 **3.95 MiB**），其中 Skia 自身仅占约 `1.60 MiB`（外加 ICU + HarfBuzz `0.66 MiB` 与 `icudtl.dat` `761 KiB`）。尽管上游 Clay 支持 `enable_skity = true`（Skity + `tttext`），但经源码级核查，现阶段**桌面端（macOS / Linux / Windows）保持 Skia，暂不切换 Skity**，原因如下：

1. **桌面软件渲染与无头渲染路径严重受限**：
   - `lynx-rust` 依赖 Linux / Windows 的软件回退渲染（`softbuffer`）以及 macOS / Windows 的无头渲染（`render_headless`）。
   - Skity 自带 CPU 软渲染器（`third_party/skity/src/render/sw/sw_canvas.cc`）功能尚不完整；上游桌面无头渲染在开启 `enable_skity && enable_software_rendering` 时（`clay/shell/platform/headless/BUILD.gn`）直接断言要求启用 **ANGLE + Vulkan + SwiftShader**，会额外引入 10 MB 以上运行时产物，反而显著增大交付体积。
2. **Linux 桌面字体系统退化**：
   - `clay/third_party/txt/BUILD.gn` 在 `is_linux && enable_skity` 时会跳过 `platform_linux.cc`（Fontconfig 字体发现、多字体回退及已有的 Linux 字体预热缓存补丁），回退到通用桩文件 `platform.cc`。
3. **2D 渲染能力存在明确缺口**：
   - `clay/gfx/skity/skity_canvas.cc` 中 `DrawImageNine` 与 `DrawPicture` 尚未实现（直接 `FML_DCHECK(false)`）。
   - `clay/gfx/skity/rendering_material.cc` 中 `ImageFilter` 的 `Matrix`、`ComposeFilter`、`ColorFilter` 均未实现（返回 `nullptr`），`BlendMode` 仅覆盖部分模式，其余回退为 `kSrcOut`。
   - `clay/gfx/style/runtime_effect.cc` 不支持 `RuntimeEffect`，`image_painter.cc` 不支持渐变抖动（`setDither`）。
4. **文本排版引擎被迫切换至 `tttext`**：
   - `clay/common/config.gni` 在 `enable_skity = true` 时强制开启 `clay_enable_tttext = true` 并关闭 `clay_enable_skshaper`。`third_party/textlayout` 默认使用简易断行（`boundary_analyst = "simple"`），在复杂多语言（RTL、Emoji ZWJ、CJK 避头尾、连字与字距）一致性与成熟度上弱于 Skia + SkParagraph + HarfBuzz + ICU，且会打破现有像素级回归基线。
5. **上游定位与构建维护成本**：
   - 上游将 Skity 主要定位于移动端与轻量嵌入式（`enable_skity = is_android || is_ios || enable_clay_lite`），桌面 Clay 主力验证后端仍为 Skia；同时 `third_party/textlayout/config.gni` 存在重复 `declare_args` 冲突，且 `skity_build_gni.py` 在 GN 阶段依赖外部 CMake 工具链。

**重新评估条件**：仅当上游 Skity 同时补齐纯 CPU 软渲染（无需 SwiftShader）、Linux Fontconfig 字体集成、完整 `ImageFilter`/`BlendMode` 支持，且 `tttext` 通过 `dialect-demo` 与多语言文本回归验收后，再考虑作为桌面可选后端。

## 5. 剩余可选优化方向

经过第 3 节的深度裁剪后，macOS（`7.35 MiB` / `7.92 MiB`）与 Linux（`8.63 MiB` / `8.94 MiB`）已进入收益递减区间（剩余体积主要为 Skia 核心、Clay/Lynx 渲染核心、`libc++`、ICU/HarfBuzz、重定位表与 unwind 表）：

- **桌面端保留项说明**：
  - macOS 与 Linux 保留完整 unwind tables（`__unwind_info` / `.eh_frame`）以保证原生崩溃堆栈与性能采样可用。
  - Linux `use_flutter_cxx = true` 静态链入 `libc++` 换取了跨发行版便携性（仅依赖 `GLIBC_2.18`，不绑定宿主 `GLIBCXX` ABI），保留现状。
  - Linux 桌面 GPU 渲染依赖 OpenGL/EGL（`libepoxy.so.0`），保持 `skia_use_gl = true`；不启用依赖 glibc ≥ 2.36 的 `--pack-dyn-relocs=relr`。
  - Clang 在 Linux `-Oz` 下已默认省略帧指针；`../embedder/lynx_service` 在开启 `--gc-sections` 后仅残留不足 1 KB 且被 `platform/embedder` 内部引用，无需改动。
- **Android 应用侧后续可选优化**：
  - `lynx-native-renderer` AAR 剩余体积主要由 `classes.jar`（`2.59 MB`）构成；下游 Android 应用可在自身 `build.gradle.kts` 中启用 R8（`isMinifyEnabled = true`、`isShrinkResources = true`）并配合 `consumerProguardFiles` 裁剪未使用的 Java 类，预计可在最终 APK 中再减少约 `1.5–2.0 MB` DEX 体积。
- **Windows (`x64`)**：
  - 已接入零 BoringSSL、零 QuickJS/`libregexp`/Radon 与 Skia 精简（`lynx.dll` 13.33 MiB，归档 6.19 MiB，`-21.9%`）；若后续需进一步压小 `lynx.dll`，可评估在 CI 中验证 `enable_lto = true`（ThinLTO）与导出表收窄（当前为 `disable_visibility_hidden = true`）。

## 6. 验证与回归门禁

每次体积优化改动完成后，通过以下流程验证正确性与体积收益：

1. 触发 GitHub Actions [`build-lynx-sdk.yml`](../.github/workflows/build-lynx-sdk.yml)（或本地 `./scripts/build-lynx-sdk.sh`）产出新 tag 的 Release 归档。
2. 对比 `size -m libLynx.dylib`、`llvm-size -A liblynx.so` / AAR 内各 `.so` 体积与归档大小，并确认导出符号 `_lynx_renderer_get_api`（macOS）、`lynx_renderer_get_api`（Android/Linux）及 Linux C API 导出完整存在。
3. 使用 `./scripts/fetch-lynx-sdk.sh --platform all` 拉取新产物后，实测 macOS `lynx-window-modal-demo`（Window / Dialog / Sheet）、Linux 无头 demo 与 Android 模拟器（Static Native + Dynamic Wasm + System Dialog/Sheet）全流程无回归。
