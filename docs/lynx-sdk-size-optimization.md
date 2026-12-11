# Lynx SDK 体积优化方案

本文档记录当前预编译 Lynx SDK（macOS Clay 与 Android `arm64-v8a`）的体积基线分析与分阶段瘦身方案，目标是移除非 JS 渲染路径中不必要的符号表、调试设施、JS 引擎与多余模块。

## 1. 当前体积基线

基于 GitHub Actions 构建并发布的 [`lynx-sdk-fb3beae2-7b82c3a2`](https://github.com/ykai55/lynx-rust/releases/tag/lynx-sdk-fb3beae2-7b82c3a2) 实测数据：

| 平台 | 归档体积（`.tar.gz`） | 核心产物（未压缩） | 主要体积来源 |
| --- | --- | --- | --- |
| **macOS (`arm64`)** | 12 MB | `libLynx.dylib` 45.4 MB<br>`icudtl.dat` 0.76 MB | `__LINKEDIT`（未 strip 本地符号表）**29.1 MB（61%）**<br>`__TEXT` 代码段 **17.8 MB**（含 QuickJS、NAPI、LepusNG worklet、Skottie、SVG、Inspector test，未开 LTO）<br>`__DATA` + `__DATA_CONST` **0.7 MB** |
| **Android (`arm64-v8a`)** | 6.9 MB | `liblynx.so` 7.33 MB<br>`libquick.so` 2.50 MB<br>`libnapi.so` 0.40 MB<br>`liblynx_v8_bridge.so` 0.13 MB<br>`classes.jar` 2.47 MB | 未开启 lite 模式（带 Inspector、Testbench、Logbox、NAPI、V8 bridge、Radon）；额外附带 PrimJS/QuickJS 两个 `.so`（合计 2.90 MB） |

## 2. 分阶段瘦身方案

### 阶段一：配置级裁剪 + 符号 Strip（零 C++ Patch，优先落地）

仅通过调整 [`scripts/build-lynx-sdk.sh`](../scripts/build-lynx-sdk.sh) 中的 GN / Gradle 参数与打包步骤即可完成，风险低、收益大：

1. **macOS (`clay_macos`)**
   - 打包前执行 `strip -x libLynx.dylib`（仅清除非全局本地符号，保留 `LYNX_EXPORT` 导出表），直接去掉约 **27 MB** `__LINKEDIT`。
   - 调整 `args.gn` 开启 Lynx 已有 lite/LTO 开关：
     - 开启：`enable_lite = true`、`enable_lite_production = true`、`enable_embedder_lite = true`、`enable_lto = true`。
     - 关闭：`enable_v8 = false`、`enable_lepusng_worklet = false`、`enable_napi_binding = false`、`enable_inspector = false`、`enable_inspector_test = false`、`enable_logbox = false`、`disable_rts_ng = true`、`disable_rts_devtool = true`、`skia_enable_skottie = false`、`build_lepus_compile = false`。
     - 可选关闭：`skia_enable_svg = false`、`enable_svg = false`（若业务无需内建 SVG 渲染）。
2. **Android (`arm64-v8a`)**
   - 在 `gradlew` 参数中传入：
     - `-Penable_lite=true`
     - `-Penable_lite_production=true`
     - `-Penable_napi_binding=false`
     - `-Penable_lepusng_worklet=false`
     - `-Penable_v8=false`
   - 移除无用的 `liblynx_v8_bridge.so`，同时关闭 Inspector、Testbench、Logbox、NAPI 绑定与部分 Radon/JS 胶水代码。

**阶段一实测收益**（Release [`lynx-sdk-fb3beae2-9345a712`](https://github.com/ykai55/lynx-rust/releases/tag/lynx-sdk-fb3beae2-9345a712)）：
- **macOS (`arm64`)**：`libLynx.dylib` 从 **45.4 MB → 14.8 MB（-67.4%）**（`__LINKEDIT` 29.0 MB → 336 KB，`__TEXT` 17.8 MB → 14.5 MB），归档 `.tar.gz` 从 **12 MB → 6.9 MB（-42.5%）**。注：保持 `enable_embedder_lite = false` 以保留 `ENABLE_WINDOWLESS` 无头渲染器。
- **Android (`arm64-v8a`)**：`liblynx.so` 从 **7.33 MB → 6.58 MB（-10.2%）**，彻底移除 `liblynx_v8_bridge.so`（0.13 MB），归档 `.tar.gz` 从 **6.9 MB → 6.6 MB**。

> **为什么暂不实施阶段二**：对 LTO 后的 macOS `libLynx.dylib` 做符号级剖析发现，QuickJS + Lepus + JS Runtime + Radon 合计仅占 **1.49 MB**（压缩约 0.6 MB），而源码中 `core/renderer/` 与 `core/shell/` 有 40 个文件直接耦合 `LEPUSValue` / `QuickContext`。阶段二补丁维护与上游同步成本远高于收益，因此当前保持零侵入的阶段一方案。

### 阶段二：彻底剥离 QuickJS / PrimJS / LepusNG（需新增 `patches/lynx/0005`）

Lynx 上游目前不支持完全“无 JS 引擎”的构建配置（见 `third_party/lynx/core/Lynx.gni`：`jsengine_type = "none"` 在 Android 上会被强制改写为 `"quickjs"`，在 iOS 上改写为 `"jsc"`），且 `TemplateAssembler`、`ElementManager` 与 `lepus::Value` 对 `primjs`（QuickJS `LEPUSValue`）存在编译期耦合。

要彻底清零 JS 引擎开销，需要新增独立补丁 `patches/lynx/0005-Disable-JS-runtime-for-native-renderer.patch`：

1. **构建系统开关**：在 `Lynx.gni` / `core/BUILD.gn` / `platform/android/lynx_android/build.gradle` 引入纯原生渲染构建开关（如 `enable_native_renderer_only = true`），跳过 `core/runtime/js`、`quickjs`、`napi` 与 `radon` 源码编译和依赖链接。
2. **C++ 最小空桩**：
   - 为 `LynxShell`、`TemplateAssembler` 中仅 JS/Lepus 路径调用的接口提供最小 no-op stub；
   - 确保 `native_renderer.cc` 仅使用纯 C++ 变体的 `lepus::Value`（不触发 `LEPUSContext` / `LEPUSRuntime` 初始化与链接）。
3. **产物打包精简**：
   - Android 侧移除 `libquick.so`（2.50 MB）与 `libnapi.so`（0.40 MB）的打包与加载依赖，不再在 `examples/android/app/build.gradle.kts` 中复制这两个 `.so`；
   - macOS 侧从 `libLynx.dylib` 中移除静态编入的 QuickJS 与 LepusNG 代码段（预计再减 **2–3 MB**）。

**阶段二预期收益**：
- Android：native `.so` 总量从 **10.36 MB → ~3–4 MB**（彻底消除 `libquick.so` 与 `libnapi.so`）。
- macOS：`libLynx.dylib` 进一步压至 **~10 MB** 左右。

## 3. 验证与回归门禁

每次体积优化改动完成后，通过以下流程验证正确性与体积收益：

1. 触发 GitHub Actions [`build-lynx-sdk.yml`](../.github/workflows/build-lynx-sdk.yml)（或本地 `./scripts/build-lynx-sdk.sh`）产出新 tag 的 Release 归档。
2. 对比 `size -m libLynx.dylib`、AAR 内各 `.so` 体积与 `.tar.gz` 归档大小，并确认导出符号 `_lynx_renderer_get_api` 与 `_lynx_view_register_native_renderer_host` 完整存在。
3. 使用 `./scripts/fetch-lynx-sdk.sh --platform all` 拉取新产物后，实测 macOS `lynx-window-modal-demo`（Window / Dialog / Sheet）与 Android 模拟器（Static Native + Dynamic Wasm + System Dialog/Sheet）全流程无回归。
