# Lynx SDK 体积优化方案

本文档记录预编译 Lynx SDK（macOS Clay、Linux Clay 与 Android `arm64-v8a`）的体积基线、已落地的配置级裁剪与后续可选的深度裁剪方案。

## 1. 当前体积基线

以下为优化前基线（`lynx-sdk-fb3beae2-8e4372a2`）实测；当前 pin 为包含本轮优化的 `lynx-sdk-fb3beae2-21abb758`：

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

## 3. 后续可选：彻底剥离 QuickJS / PrimJS / LepusNG

Lynx 上游目前不支持完全“无 JS 引擎”的构建配置（`Lynx.gni` 会在 Android 强制 `jsengine_type = "quickjs"`，iOS 强制为 `"jsc"`），且 `TemplateAssembler`、`ElementManager` 与 `lepus::Value` 对 PrimJS 存在编译期耦合。对 LTO 后的 macOS 符号级分析显示 QuickJS + Lepus + JS Runtime + Radon 合计约 1.5 MB，且 `core/renderer/` 与 `core/shell/` 有约 40 个文件直接耦合相关类型，补丁维护成本高于收益，因此暂不实施。

如后续确需进一步压缩，可单独新增 `patches/lynx/` patch：

1. 在 `Lynx.gni` / `core/BUILD.gn` / Android Gradle 引入纯原生渲染构建开关，跳过 `core/runtime/js`、`quickjs`、`napi`、`radon` 依赖与编译。
2. 为 `LynxShell`、`TemplateAssembler` 的 JS/Lepus 调用路径提供最小 no-op stub，确保 `native_renderer.cc` 仅使用纯 C++ 变体的 `lepus::Value`。
3. Android 侧移除 `libquick.so` 打包与加载依赖，macOS 侧从 `libLynx.dylib` 去除静态编入的 QuickJS/LepusNG 代码段。

## 4. 验证与回归门禁

每次体积优化改动完成后，通过以下流程验证正确性与体积收益：

1. 触发 GitHub Actions [`build-lynx-sdk.yml`](../.github/workflows/build-lynx-sdk.yml)（或本地 `./scripts/build-lynx-sdk.sh`）产出新 tag 的 Release 归档。
2. 对比 `size -m libLynx.dylib`、`llvm-size -A liblynx.so` / AAR 内各 `.so` 体积与归档大小，并确认导出符号 `_lynx_renderer_get_api`（macOS）、`lynx_renderer_get_api`（Android/Linux）及 Linux C API 导出完整存在。
3. 使用 `./scripts/fetch-lynx-sdk.sh --platform all` 拉取新产物后，实测 macOS `lynx-window-modal-demo`（Window / Dialog / Sheet）、Linux 无头 demo 与 Android 模拟器（Static Native + Dynamic Wasm + System Dialog/Sheet）全流程无回归。
