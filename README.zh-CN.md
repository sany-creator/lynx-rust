# Lynx Native Renderer & Rust UI

[English](README.md) | 简体中文

> [!WARNING]
> **实验性研究项目。** 并非 Lynx 或 Dioxus 官方支持的集成方案。

直接用 Rust 驱动 Lynx 原生 Fiber 引擎与 Clay 渲染器——**无 JavaScript 运行时、无 MTS/Lepus 模板包、无影子 DOM、无中间命令序列缓冲**。

## 分层架构

仓库按职责划分为四个相互解耦的层次：

```text
+----------------------------------------------------------------------+
|  应用层 (Examples)                                                   |
|    examples/dioxus-native-demo (纯 Rust fn main() -> cargo run)      |
|    examples/native-demo        (零 DSL 纯 Rust 示例)                 |
+-----------------------------------+----------------------------------+
                                    |
+-----------------------------------v----------------------------------+
|  DSL 层 (零 unsafe，对接上游标准 Rust UI API)                        |
|    crates/lynx-dioxus  — Dioxus 0.7 (dioxus-html + dioxus-hooks)     |
+-----------------------------------+----------------------------------+
                                    |
+-----------------------------------v----------------------------------+
|  核心层 (Model 2：Send+Sync Renderer/Dispatcher，!Send Handler)      |
|    crates/lynx-native-renderer     — Safe Rust API + ElementQuery    |
|    crates/lynx-native-renderer-sys — 1:1 #[repr(C)] FFI 绑定         |
|    include/lynx_renderer.h         — 20 核心原语 C ABI               |
+-----------------------------------+----------------------------------+
                                    |
+-----------------------------------v----------------------------------+
|  平台 / 宿主层 (Platform & Host)                                     |
|    crates/lynx-desktop   — 纯 Rust macOS Clay 窗口启动器             |
|    adapters/android      — Android LynxView JNI 集成                 |
|    patches/lynx/         — Lynx Fiber C ABI + Clay/Android 宿主接口  |
+----------------------------------------------------------------------+
```

### 核心设计原则

1. **C++ 单一数据源（SSOT）**：元素直接复用 Lynx Core 原生 `int32_t` `sign`（`SignId`），Rust 侧不维护影子 DOM 树，也没有 `CommandBatch` 中间缓冲。
2. **20 个核心原语 + 版本化扩展**：`include/lynx_renderer.h` 只包含不可再拆分的保留模式原语；只读查询（`"lynx.element_query"` v1）与后续能力通过 `get_extension` 插件化接入。
3. **Model 2 线程模型**：`Renderer<H>` 与 `Dispatcher<H>` 均为 `Send + Sync`（可从 UI、Tokio 或任意后台线程创建、投递任务和销毁），而业务状态 `H`（如 Dioxus `VirtualDom`）可以是 `!Send`，严格在 Lynx TASM 线程创建、执行与析构。
4. **标准 DSL 开发体验**：业务组件直接写标准 `dioxus-html` / `dioxus-hooks`（`#[component]`、`div`/`h1`/`button`/`input`、`onclick`/`oninput`/`onmounted`、`use_signal`/`use_memo`/`use_effect`、外部 CSS 样式表与 `class`），全程 `#![forbid(unsafe_code)]`。

## 模块索引与分层文档

| 层次 | 包 / 目录 | 职责说明 | 文档 |
| --- | --- | --- | --- |
| **Core ABI** | [`include/lynx_renderer.h`](include/lynx_renderer.h) | 20 核心原语 C ABI + `"lynx.element_query"` v1 | [API 规范](docs/native-renderer-api.md) |
| **Core (FFI)** | [`crates/lynx-native-renderer-sys`](crates/lynx-native-renderer-sys) | 极简 `#[repr(C)]` FFI 绑定 | [API 规范](docs/native-renderer-api.md) |
| **Core (Safe)** | [`crates/lynx-native-renderer`](crates/lynx-native-renderer) | Safe Rust Model 2 API、`ElementQuery`、纯 Rust 内存 `MockHost` | [Core 文档](crates/lynx-native-renderer/README.md) |
| **DSL** | [`crates/lynx-dioxus`](crates/lynx-dioxus) | Dioxus 0.7 后端（`dioxus-html`、`dioxus-hooks`、CSS 样式表、`MountedData`） | [Dioxus 文档](crates/lynx-dioxus/README.md) |
| **Platform** | [`crates/lynx-desktop`](crates/lynx-desktop) | 纯 Rust macOS Clay 窗口启动器（`cargo run` 直启、首屏零白闪） | [Desktop 文档](crates/lynx-desktop/README.md) |
| **Platform** | [`adapters/android`](adapters/android)、[`examples/android`](examples/android) | Android `LynxView` 宿主桥接与示例工程 | [Android 文档](adapters/android/README.md) |
| **CSS 工具链** | [`crates/lynx-css-build`](crates/lynx-css-build)、[`tools/stylist-lynx-cssc`](tools/stylist-lynx-cssc) | 编译期生成 Lynx 原生 CSS 二进制 fragment | [LYNX_CSSC.md](LYNX_CSSC.md) |
| **示例** | [`examples/dioxus-native-demo`](examples/dioxus-native-demo) | Dioxus 0.7 交互式 macOS Clay 桌面应用 | — |
| **示例** | [`examples/native-demo`](examples/native-demo) | 零 DSL 纯 Rust 计数器与布局查询示例 | — |

## 快速开始

### 1. 运行测试与 Lint（无需编译 Lynx C++）

所有 Core、DSL 与 CSS 测试均基于纯 Rust 内存 `MockHost` 运行：

```bash
cargo test --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
```

### 2. 在 macOS Clay 上运行 Dioxus 0.7 桌面示例

需先在 `third_party/lynx`（应用 `patches/lynx/` 后）编好 `out/clay_macos/libLynx.dylib`，随后直接运行：

```bash
cargo run -p lynx-dioxus-native-demo
```

`lynx-desktop` 会自动探测工作区内的 `libLynx.dylib` 和 `icudtl.dat`（也可通过环境变量 `LYNX_DYLIB_PATH` / `LYNX_ICU_DATA_PATH` 指定），并通过 Clay `on_frame_timing` 实现首屏直出、零空白帧闪烁。

## Lynx 补丁说明

对 Lynx 引擎的全部改动均以独立补丁维护在 [`patches/lynx/`](patches/lynx/README.md)：

1. `0001-Add-native-renderer-C-API-20-primitive-v1.patch` — 20 核心原语 C ABI 与 `"lynx.element_query"` v1
2. `0002-Add-lynx-cssc-host-tool.patch` — 编译期 `lynx-cssc` 工具
3. `0003-Add-Android-native-renderer-host-LynxJNI.patch` — Android `LynxView` 宿主注册
4. `0004-Add-Clay-embedder-native-renderer-host-CAPI.patch` — Clay embedder 宿主 CAPI（`lynx_view_register_native_renderer_host`）

## 开源协议

Apache-2.0，详见 [LICENSE](LICENSE) 与 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
