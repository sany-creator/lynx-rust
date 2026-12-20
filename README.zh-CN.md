# lynx-rust

[English](README.md) | 简体中文

[![Crates.io](https://img.shields.io/crates/v/lynx-dioxus.svg)](https://crates.io/crates/lynx-dioxus)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

**用 Rust 直接驱动 LynxEngine 构建跨平台原生 UI —— Dioxus 0.7 开发体验、零 JS 运行时开销，并支持基于 Wasm 的动态热加载。**

> [!NOTE]
> 实验性项目，并非 Lynx 或 Dioxus 官方支持集成。

## 核心特性

- **纯 Rust 声明式开发（`rsx!` + Hooks）** — 基于 Dioxus 0.7，直接编写 `use_signal` / `use_memo` / `use_effect`、标准元素标签、内联样式与编译期 CSS。
- **原生性能、无 JS 运行时** — 直接驱动 LynxEngine 原生 Fiber 节点引擎与 Clay / Android 原生渲染管线，无 Shadow DOM、无中间指令序列化。
- **开箱即用，无需本地编译引擎** — 首次执行 `cargo run` 自动从 GitHub Releases 拉取匹配的预编译 LynxEngine SDK。
- **静态原生 + 动态 Wasm 双模式** — 同一份 Dioxus 页面代码既可静态编进二进制，也可编译为 `wasm32` 通过内置 WAMR 动态加载与热替换。
- **跨平台多窗口与弹窗** — 通过统一的 `lynx-host` 接口，在 macOS、Linux、Windows 与 Android 上打开多窗口、Dialog 与 Sheet。

## 快速开始

新建一个 Rust 项目并添加依赖：

```bash
cargo new my-lynx-app
cd my-lynx-app
cargo add lynx-dioxus
```

替换 `src/main.rs`：

```rust
use lynx_dioxus::prelude::*;

fn main() {
    lynx_dioxus::launch(App);
}

#[component]
fn App() -> Element {
    let mut count = use_signal(|| 0);

    rsx! {
        div {
            display: "flex",
            flex_direction: "column",
            align_items: "center",
            justify_content: "center",
            width: "100%",
            height: "100%",
            background_color: "#f5f5f7",
            p {
                font_size: "36px",
                font_weight: "700",
                color: "#1d1d1f",
                "Count: {count}"
            }
            div {
                margin_top: "16px",
                padding: "10px 24px",
                border_radius: "8px",
                background_color: "#007aff",
                onclick: move |_| count += 1,
                p {
                    color: "#ffffff",
                    font_size: "16px",
                    "Increment"
                }
            }
        }
    }
}
```

直接运行：

```bash
cargo run
```

首次构建时，`lynx-host` 会自动下载与当前版本匹配的预编译 LynxEngine SDK，无需手动编译引擎。

> **Windows：** `lynx-host` 通过同一套 SDK 解析逻辑加载 `lynx.dll` + `icudtl.dat`（`.deps/lynx-sdk/current/windows/`、`LYNX_DYLIB_PATH` / `LYNX_ICU_DATA_PATH` 或 `third_party/lynx/out/clay_windows/`）。如需在 Windows 本地构建引擎，请在 Git Bash 中运行 `./scripts/build-lynx-sdk.sh --platform windows`，并预先安装 Visual Studio 2022（含 Clang/LLVM 组件）和 Python。GUI 程序建议添加 `#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]`（示例程序已添加），避免双击 exe 启动时弹出控制台黑框。

### 自定义窗口配置

```rust
use lynx_dioxus::{DioxusApp, WindowConfig};

fn main() {
    lynx_dioxus::launch_with_config(
        WindowConfig::default()
            .with_title("My Lynx App")
            .with_size(640.0, 480.0),
        DioxusApp::new(App),
    );
}
```

### 多窗口、Dialog 与 Sheet

通过 `HostApp` 打开子窗口、浮动弹窗或附着 Sheet（macOS 映射为原生 `NSWindow` / Sheet，Android 映射为 `Activity` / 系统 `Dialog`，Linux / Windows 映射为置顶窗口）：

```rust
use lynx_dioxus::{DioxusApp, HostApp, WindowConfig, WindowPresentation};

// 在已启动的 HostApp 中打开弹窗：
let dialog = host.open(
    WindowConfig::default()
        .with_title("Settings")
        .with_size(360.0, 260.0)
        .with_presentation(WindowPresentation::Sheet),
    DioxusApp::new(SettingsDialog),
)?;
```

完整多窗口与弹窗示例见 [`examples/window-modal-demo`](examples/window-modal-demo)。

### 动态加载 Wasm 页面（可选）

同一份 Dioxus 组件只需一行 `lynx_dioxus::export!(App);` 即可编译为 `wasm32-unknown-unknown` 模块，并在运行时通过 `lynx-wasm` 动态挂载：

```rust
use lynx_host::{WindowConfig, run_window};
use lynx_wasm::WasmApp;

fn main() {
    let wasm_bytes = std::fs::read("my_page.wasm").unwrap();
    run_window(
        WindowConfig::default().with_title("Dynamic Wasm Page"),
        WasmApp::new(wasm_bytes),
    );
}
```

## 运行仓库示例

克隆仓库（无需初始化 `third_party/lynx`）：

```bash
git clone https://github.com/sany-creator/lynx-rust.git
cd lynx-rust
git submodule update --init --depth 1 third_party/wasm-micro-runtime
```

运行桌面端示例（macOS / Linux / Windows）：

```bash
# 多窗口 + Dialog / Sheet 示例
cargo run -p lynx-window-modal-demo

# Dialect UI 展示（编译 CSS 片段、主题与原生控件）
cargo run -p lynx-dialect-demo

# 静态编译 Dioxus 计算器
cargo run -p lynx-dioxus-calculator

# WAMR 动态加载 Wasm 计算器（支持本地路径或 http(s):// URL）
cargo build -p lynx-dioxus-calculator --target wasm32-unknown-unknown --release
cargo run -p lynx-explorer -- target/wasm32-unknown-unknown/release/lynx_dioxus_calculator.wasm

# Lynx Explorer — Wasm URL 加载器 + 设置 + 主题 + 交互式展示廊
cargo run -p lynx-explorer
# 可选首参直接跳转到某页面（showcases、settings、view、layout、text、scroll、css、animation、image）
# 或直接传入本地 .wasm 路径 / http(s):// URL 启动对应页面。
# 同一套 Explorer 界面也可构建为 wasm32 guest .wasm：
cargo build -p lynx-explorer --lib --target wasm32-unknown-unknown --release

# Linux：在同一块高刷屏上对比 60 和 144 FPS，也可为每个窗口指定帧率。
cargo run -p frame-rate
cargo run -p frame-rate -- 60 120
```

构建 Android 示例 APK（`arm64-v8a`，需安装 JDK 11、Android SDK 33、NDK r23+ 以及 Rust 目标 `aarch64-linux-android`）：

```bash
(cd examples/android && ./gradlew :app:assembleDebug)
```

### 打包 macOS `.app`

在 macOS 上，可以把任意使用 `lynx-host` 的 workspace 二进制打成自包含的 `.app`，自动把 `libLynx.dylib` 放入 `Contents/Frameworks`、`icudtl.dat` 放入 `Contents/Resources`：

```bash
cargo package-macos --package lynx-dioxus-calculator --app-name "Lynx Calculator"
# -> target/macos-package/Lynx Calculator.app

cargo package-macos --package lynx-dialect-demo --app-name "Lynx Dialect Demo" --run
```

`cargo package-macos` 是 `cargo xtask package-macos` 的 Cargo alias（配置在 `.cargo/config.toml`）。默认使用 ad-hoc 签名，产物可复制到仓库外运行（`lynx-host` 的运行时加载会优先使用 `Contents/Frameworks` 与 `Contents/Resources`）。支持 `--output-dir`、`--dylib` / `--icu`、`--sign-identity`、`--skip-build`、`--skip-sign`，`--` 之后的参数会透传给 `cargo build`（例如 `-- --locked`）。完整选项见 `cargo package-macos --help`。

## 实现思路简介

`lynx-rust` 不嵌入 JS 引擎，也不在跨语言边界上做虚拟 DOM 批处理序列化，而是通过极简的 20 原语 C ABI 将 Rust 直接接到 LynxEngine 的 Fiber 节点引擎上：

- **直连操作**：Dioxus 的 `WriteMutations` 直接调用 LynxEngine 节点原语（`create_element`、`set_style`、`add_event_listener`、`flush` 等），以 LynxEngine 原生 `SignId` 作为唯一数据源，无 Shadow DOM 副本。
- **静/动统一挂载**：静态编译的 `DioxusApp` 与运行在 WAMR Fast-Interp 中的动态 `WasmApp` 实现同一个 `Mountable` trait，由 `lynx-host` 在各端以完全一致的方式挂载和热替换。

如需了解完整分层架构、Crate 边界、20 原语 C ABI 规范、LynxEngine 补丁维护与本地测试方式，请参阅：

- **[架构与设计文档](docs/architecture.md)**
- **[Native Renderer C ABI 规范](docs/native-renderer-api.md)**
- **[已知限制与集成缺口](docs/limitations.md)**
- **[LynxEngine SDK 体积优化方案](docs/lynx-sdk-size-optimization.md)**
- **[Linux Wayland 测试](docs/wayland-testing.md)** — 在独立的后台 Wayland 会话中运行图形测试，避免抢占键盘焦点

## 许可证

Apache-2.0，详见 [LICENSE](LICENSE) 与 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
