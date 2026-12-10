# Lynx Native Renderer & Rust UI

[English](README.md) | 简体中文

> [!WARNING]
> **实验性研究项目。** 并非 Lynx 或 Dioxus 官方支持集成。

直接用 Rust（支持静态原生编译与基于 WAMR 的动态 `wasm32` 模块）驱动 Lynx 原生 Fiber 节点引擎与 Clay 渲染管线——**无需 JS 运行时、无需 MTS/Lepus 模板产物、无 Shadow DOM、无中间指令序列化**。

## 分层架构

工作区按四层解耦组织：

```text
+----------------------------------------------------------------------+
|  应用与示例层                                                          |
|    examples/window-modal-demo  (macOS & Android 窗口/Dialog/Sheet)   |
|    examples/dioxus-calculator  (双目标：原生二进制 + wasm32 模块)       |
|    examples/wasm-runner        (动态加载 .wasm 的宿主运行器)            |
|    examples/dioxus-native-demo / examples/native-demo                |
+-----------------------------------+----------------------------------+
                                    |
+-----------------------------------v----------------------------------+
|  DSL 与动态运行时层                                                    |
|    crates/lynx-dioxus     — Dioxus 0.7 (dioxus-html + dioxus-hooks)  |
|    crates/lynx-wasm-host  — WAMR Fast-Interp 宿主 (WasmApp/Handler)  |
+-----------------------------------+----------------------------------+
                                    |
+-----------------------------------v----------------------------------+
|  核心渲染协议层（Send+Sync Renderer/Dispatcher，!Send Handler）        |
|    crates/lynx-renderer     — 安全 Rust 绑定 + wasm32 Guest ABI       |
|    crates/lynx-renderer-sys — 1:1 #[repr(C)] FFI 绑定                |
|    include/lynx_renderer.h  — 20 原语 C ABI + element_query v1       |
+-----------------------------------+----------------------------------+
                                    |
+-----------------------------------v----------------------------------+
|  跨平台宿主层                                                          |
|    crates/lynx-host       — Host / HostApp / WindowHandle / <Window> |
|                             macOS Clay (NSWindow/Sheet) + Android    |
|    examples/android       — Android LynxHostRuntime 与示例 APK        |
|    patches/lynx/          — Lynx Fiber C ABI 与 Clay/Android 宿主接口 |
+----------------------------------------------------------------------+
```

### 核心设计原则

1. **LynxEngine 单数据源（SSOT）**：节点直接使用 LynxEngine 原生 `int32_t` sign（`SignId`），Rust 与 Wasm 侧不维护 Shadow DOM，不做指令批处理序列化。
2. **20 个正交原语 + 版本化扩展**：`include/lynx_renderer.h` 只保留不可再分的保留模式原语；只读查询（`"lynx.element_query"` v1）与后续能力通过 `get_extension` 扩展。
3. **静/动双模式统一挂载（`Mountable`）**：静态编译的 `DioxusApp` 与动态加载的 `WasmApp`（WAMR Fast-Interp 解释执行）均实现 `lynx_renderer::Mountable`，`lynx-host` 在 macOS 与 Android 上以完全一致的方式打开和热替换页面。
4. **跨平台窗口与原生弹窗抽象**：`HostApp::open(WindowConfig, impl Mountable)` 与声明式 `<Window presentation={Window | Dialog | Sheet}>` 在 macOS 上映射为原生 `NSWindow` / 浮动 Dialog / 附着 Sheet，在 Android 上映射为 `LynxHostActivity` 与系统居中/底部 `Dialog`。

## 包结构与文档索引

| 层级 | 包 / 路径 | 职责 | 文档 |
| --- | --- | --- | --- |
| **Core ABI** | [`include/lynx_renderer.h`](include/lynx_renderer.h) | 20 原语 C ABI + `"lynx.element_query"` v1 | [API 规范](docs/native-renderer-api.md) |
| **Core (FFI)** | [`crates/lynx-renderer-sys`](crates/lynx-renderer-sys) | 最小 `#[repr(C)]` FFI 绑定 | [API 规范](docs/native-renderer-api.md) |
| **Core (Safe)** | [`crates/lynx-renderer`](crates/lynx-renderer) | 安全 Rust API、`Mountable`、`ElementQuery`、`MockHost`、`wasm32` Guest ABI | [Core README](crates/lynx-renderer/README.md) |
| **DSL** | [`crates/lynx-dioxus`](crates/lynx-dioxus) | Dioxus 0.7 后端（`dioxus-html`、`dioxus-hooks`、`<Modal>`、`MountedData`） | [Dioxus README](crates/lynx-dioxus/README.md) |
| **Wasm Host** | [`crates/lynx-wasm-host`](crates/lynx-wasm-host) | WAMR Fast-Interp 运行时（`WasmApp`、`WasmHandler`） | — |
| **Host** | [`crates/lynx-host`](crates/lynx-host) | macOS Clay 与 Android 跨平台宿主（`Host`、`HostApp`、`WindowHandle`、`<Window>`） | — |
| **CSS 工具链** | [`crates/lynx-css-build`](crates/lynx-css-build)、[`tools/stylist-lynx-cssc`](tools/stylist-lynx-cssc) | 构建期编译 Lynx 二进制 CSS 片段 | [LYNX_CSSC.md](LYNX_CSSC.md) |
| **SDK 分发** | [`scripts/fetch-lynx-sdk.sh`](scripts/fetch-lynx-sdk.sh)、[`scripts/build-lynx-sdk.sh`](scripts/build-lynx-sdk.sh) | 预编译 macOS / Android Lynx SDK 拉取与 CI/本地构建脚本 | [体积优化方案](docs/lynx-sdk-size-optimization.md) |
| **示例** | [`examples/window-modal-demo`](examples/window-modal-demo)、[`examples/dioxus-calculator`](examples/dioxus-calculator)、[`examples/wasm-runner`](examples/wasm-runner)、[`examples/android`](examples/android) | 多窗口/弹窗示例、原生+Wasm 计算器、Android 示例 App | — |

## 快速开始（无需本地编译 LynxEngine）

如果克隆时未加 `--recursive`，只需初始化轻量的 WAMR 子模块（无需初始化 `third_party/lynx`）：

```bash
git submodule update --init --depth 1 third_party/wasm-micro-runtime
```

### 1. 运行全套单测与 Lint

所有 Core、DSL、CSS 与真实 WAMR 集成测试均可基于纯 Rust 内存 `MockHost` 运行：

```bash
cargo build -p lynx-dioxus-calculator --target wasm32-unknown-unknown --release
cargo test --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
```

### 2. 在 macOS Clay 上直接运行（首次自动拉取预编译 SDK）

首次构建时，`crates/lynx-host/build.rs` 会自动从 GitHub Releases 下载与当前提交匹配的预编译 macOS Lynx SDK 到 `.deps/lynx-sdk/current/macos/`（无需克隆 `third_party/lynx` submodule，无需本地编译 LynxEngine；设置 `LYNX_SDK_NO_AUTO_FETCH=1` 可关闭自动拉取）：

```bash
# 多窗口 + macOS 原生 Dialog / Sheet 示例
cargo run -p lynx-window-modal-demo

# 静态编译 Dioxus 计算器
cargo run -p lynx-dioxus-calculator

# WAMR 动态加载 Wasm 计算器
cargo run -p lynx-wasm-runner -- target/wasm32-unknown-unknown/release/lynx_dioxus_calculator.wasm
```

`lynx-host` 会自动从 `.deps/lynx-sdk/current/macos/` 查找 `libLynx.dylib` 与 `icudtl.dat`（未拉取时回退到 `third_party/lynx/out/clay_macos/` 或 `LYNX_DYLIB_PATH` / `LYNX_ICU_DATA_PATH`）；也可手动执行 `./scripts/fetch-lynx-sdk.sh --platform macos` 预先拉取。

### 3. 构建并运行 Android（`arm64-v8a`）

环境要求：JDK 11、Android SDK 33、Android NDK r23+（推荐 `25.2.9519653`，通过 `ANDROID_NDK_HOME` 指定或安装在 `$ANDROID_HOME/ndk/` 下）、CMake 3.22+，以及 Rust 目标 `wasm32-unknown-unknown` 与 `aarch64-linux-android`。

`examples/android` 会在构建时自动拉取预编译 Android Lynx SDK 到 `.deps/lynx-sdk/current/android/`、自动配置 NDK Clang 链接器并编译两个 Rust 产物（`lynx-dioxus-calculator` + `lynx-android-bridge`），一条命令即可打包 APK（如需跳过 Cargo 复用已有产物，可传 `-PskipCargoBuild=true` 或设 `LYNX_SKIP_CARGO_BUILD=1`）：

```bash
(cd examples/android && ./gradlew :app:assembleDebug)
```

## Lynx 补丁与预编译 CI

所有原生引擎改动均以有序补丁保存在 [`patches/lynx/`](patches/lynx/README.md)：

1. `0001-Add-native-renderer-C-API-20-primitive-v1.patch` — 核心 20 原语 C ABI 与 `"lynx.element_query"` v1
2. `0002-Add-lynx-cssc-host-tool.patch` — 构建期 `lynx-cssc` 编译器
3. `0003-Add-Android-native-renderer-host-LynxJNI.patch` — Android `LynxView` 宿主注册
4. `0004-Add-Clay-embedder-native-renderer-host-CAPI.patch` — Clay embedder 宿主 CAPI（`lynx_view_register_native_renderer_host`）

当 `third_party/lynx` 或 `patches/lynx/` 发生变更时，GitHub Actions（[`.github/workflows/build-lynx-sdk.yml`](.github/workflows/build-lynx-sdk.yml)）会自动构建并发布按内容寻址的 SDK Release（`lynx-sdk-<lynx_sha8>-<patches_sha8>`）；本地改动 LynxEngine 源码或补丁时也可直接运行 `./scripts/build-lynx-sdk.sh --platform macos|android`。

## 许可证

Apache-2.0，详见 [LICENSE](LICENSE) 与 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
