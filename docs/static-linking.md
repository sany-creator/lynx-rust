# 静态链接交付与链接元数据采集

本文档记录桌面端 LynxEngine 的静态链接交付设计：引擎静态归档如何构建、链接依赖如何自动采集到 `manifest.json`、如何随 GitHub Release 分发，以及 Rust 消费侧和 CI 如何读取/验证。

从新版本开始，**桌面端（macOS / Linux / Windows）默认且只分发静态 SDK**。旧的动态桌面 SDK（`libLynx.dylib` / `liblynx.so` / `lynx.dll`）只保留在历史 Release 中；Android 仍通过 AAR / `liblynx.so` 交付。

## 1. 目标与非目标

### 目标

- 桌面端把预编译 LynxEngine 静态链接进最终 Rust 可执行文件，不依赖运行时动态库加载。
- `icudtl.dat` 内嵌进最终二进制。
- 桌面端 Release 只发布静态 SDK 归档；不再发布动态桌面包。
- 链接需求由 CI 从真实 GN link 配置自动采集到 `manifest.json`，不靠 `build.rs` 长期手写。
- 保留 C++ unwind 信息，保证原生崩溃栈和性能采样可用；支持本地构建未 strip 的 debug 静态 archive 进行 lldb/gdb 调试。
- CI 在 SDK tag 变化时可以直接从源码构建静态 SDK 并缓存，避免依赖尚未发布的 Release。

### 非目标

- 不改动 Android 的 AAR / 动态 `liblynx.so` 交付方式。
- 不要求用户机器安装 pkg-config / CMake / C++ 编译器；但 Linux 最终静态链接仍需要系统开发包（Debian/Ubuntu：`libxkbcommon-dev libepoxy-dev libfontconfig1-dev libfreetype-dev`）。
- 不把系统库（Linux epoxy/fontconfig/freetype、macOS frameworks、Windows 系统 DLL）静态合并进 Lynx 包。
- 当前静态 SDK 面向 release 参数下的轻量 native-renderer 构建（QuickJS、无 V8/Napi）；采集脚本遇到未识别的第三方 `.lib`、weak framework 或自定义 framework 搜索路径会报错。

## 2. 产物布局

静态桌面 SDK 归档（5 个目标）：

```text
lynx-sdk-static-linux-x86_64.tar.gz
  ├── libLynx.a          # root 裁剪 + ThinLTO 预链接 + strip 的原生归档
  ├── icudtl.dat
  └── manifest.json

lynx-sdk-static-linux-arm64.tar.gz
  ├── libLynx.a
  ├── icudtl.dat
  └── manifest.json

lynx-sdk-static-macos-arm64.tar.gz
  ├── libLynx.a          # 从公开 API 根裁剪并合并的原生对象归档
  ├── libc++.a           # 当前架构的 thin libc++ 静态库
  ├── icudtl.dat
  └── manifest.json

lynx-sdk-static-macos-x86_64.tar.gz
  ├── libLynx.a
  ├── libc++.a
  ├── icudtl.dat
  └── manifest.json

lynx-sdk-static-windows-x64.tar.gz
  ├── Lynx.lib           # /MD CRT 静态库
  ├── icudtl.dat
  └── manifest.json
```

Release 中同时保留 Android AAR（`lynx-sdk-android-arm64.tar.gz`）和各平台 `lynx-cssc-*.tar.gz`。缓存目录为 `.deps/lynx-sdk/<TAG>/<slot>/`，slot 名称与 `crates/lynx-build-support/src/sdk.rs` 及构建脚本一致：

| 目标 | slot | 归档 |
| --- | --- | --- |
| macOS arm64 | `macos-static` | `lynx-sdk-static-macos-arm64.tar.gz` |
| macOS x86_64 | `macos-x86_64-static` | `lynx-sdk-static-macos-x86_64.tar.gz` |
| Linux x86_64 | `linux-static` | `lynx-sdk-static-linux-x86_64.tar.gz` |
| Linux arm64 | `linux-arm64-static` | `lynx-sdk-static-linux-arm64.tar.gz` |
| Windows x64 | `windows-static` | `lynx-sdk-static-windows-x64.tar.gz` |

构建脚本内部仍会构建同配置的动态共享库 target，仅用于生成 GN target Ninja 和动态 import 交叉校验；它不会 staging、打包或上传动态桌面库。

## 3. `manifest.json` 设计

```json
{
  "schema": 1,
  "tag": "lynx-sdk-...",
  "platform": "linux-arm64",
  "variant": "static",
  "lynx_sha": "...",
  "patches_sha256": "...",
  "maven_version": "0.0.1-...",
  "engine": "libLynx.a",
  "link": {
    "libraries": ["epoxy", "fontconfig", "freetype", "dl", "pthread", "m", "rt"],
    "frameworks": []
  },
  "requirements": {
    "crt_mode": null,
    "cpp_runtime": null,
    "bundled_libs": []
  },
  "audit": {
    "source": "linux.ninja",
    "generated_by": "scripts/collect-static-link-info.py",
    "dynamic_imports_checked": true,
    "ignored_entries": 19,
    "probe_roots": 355
  }
}
```

### 字段语义与校验

- `schema`：必须为 `1`。
- `tag`：非空 SDK tag。
- `platform`：必须与目标匹配（`macos-arm64` / `macos-x86_64` / `linux-x86_64` / `linux-arm64` / `windows-x64`）。
- `variant`：必须为 `static`。
- `engine`：必须与实际静态归档文件名一致（`libLynx.a` / `Lynx.lib`）。
- `link.libraries`：消费者最终链接需要的系统/导入库名字，**保持顺序**；名称只允许安全字符，不允许路径分隔符或空白。
- `link.frameworks`：macOS frameworks；名称不带 `.framework` 后缀，Rust 侧对应 `cargo:rustc-link-lib=framework=<name>`。
- `requirements.crt_mode`：Windows 必填（`md` 或 `mt`），非 Windows 必须为空；与 Rust `crt-static` 目标特性做一致性校验。
- `requirements.cpp_runtime`：Windows 必填，且必须与 `crt_mode` 精确配对（`md` ↔ `msvcprt`，`mt` ↔ `libcpmt`），非 Windows 必须为空。
- `requirements.bundled_libs`：静态归档中已自带的库（如 macOS `c++`），必须同时出现在 `link.libraries` 中；`build.rs` 会校验对应归档文件位于 SDK 根目录，按 `cargo:rustc-link-lib=static=<lib>` 链接，并发出 `rerun-if-changed`。
- `audit`：仅用于诊断，不参与链接。只记录 target `.ninja` 文件名、采集脚本、动态依赖校验状态、系统依赖/未匹配导入名称、被忽略条目数量及 probe 根符号数量，不写 CI 绝对路径。
- 公开的 manifest/paths 结构体标记为 `#[non_exhaustive]`，后续增加字段不破坏 semver。schema 只包含当前生产和消费的字段，不保留未使用的占位字段。

## 4. 链接信息自动采集

### 4.1 主来源：GN 共享库 target 的生成 Ninja 文件

静态库 target 本身不执行链接，因此主来源是同一套 deps/config 构建出的动态 SDK target 的 GN 生成文件（例如 `out/clay_linux/obj/platform/linux/linux.ninja`、`out/clay_macos/obj/platform/darwin/macos/lynx_shared_library.ninja`、`out/clay_windows/obj/platform/windows/windows.ninja`）。

这些文件里的 `libs`、`ldflags`、`frameworks` 已经包含 GN 解析后的传递依赖。采集脚本 `scripts/collect-static-link-info.py` 解析 target `.ninja` 变量（支持 Ninja 行续接、引号内/外 `$:`/`$$`/`$ ` 转义，保留 Windows 反斜杠；不依赖链接后的 `.rsp`）。

### 4.2 辅助校验：真实产物依赖

- Linux：`readelf -d liblynx.so` 的 `DT_NEEDED` 交叉校验；
- macOS：`otool -L libLynx.dylib` 的 frameworks / dylibs 交叉校验；
- Windows：`llvm-readobj --coff-imports lynx.dll` 的 imported DLL 审计（只记录，不修改库列表，避免引入 MSVC SDK 中不存在的系统 DLL 导入库）；
- 上述工具缺失时输出 warning 并在 `audit.dynamic_imports_checked` 记录 `false`；构建脚本通过 `--llvm-bin` 显式传入 LLVM 工具目录，不污染 probe 编译器选择；
- 静态归档的链接完整性由 4.4 节 probe 链接校验覆盖。

### 4.3 分类规则

采集脚本只保留消费者需要的依赖；共享库专属链接参数会被丢弃（`audit.ignored_entries` 记录数量，不输出可能包含构建路径的原始 token）。

- **Linux 保留**：`-l<name>`、`-pthread`（映射为 `pthread`）。不采集 `-L`/sysroot 路径。
- **Linux 丢弃**：`-shared`、`-fPIC`、`-Wl,-soname*`、`-Wl,--version-script*`、`-Wl,--dynamic-list*`、`-Wl,-rpath*`、`-Wl,--gc-sections`、`-Wl,--as-needed`、`-Wl,-z,*`、`-Wl,--build-id*`、`-Wl,--no-undefined`、`-Wl,--undefined-version`、`-fuse-ld=*`、LTO/plugin 参数、`--sysroot`、对象文件和引擎内部静态库路径。
- **macOS 保留**：`-framework`、`-Wl,-framework,*` 与 `frameworks` 变量（统一去掉 `.framework` 后缀并去重）；`-l<name>` 展开为库名，并确保包含 `c++`、`objc`；`libc++.a` 作为 bundled lib 记录。weak framework 与 `-F` 自定义 framework 搜索路径会报错。
- **macOS 丢弃**：`-dynamiclib`、`-Wl,-install_name*`、`-Wl,-exported_symbols_list*`、`-Wl,-rpath*`、`-arch`、deployment target、`-isysroot`、`-dead_strip`、对象/内部归档路径。
- **Windows 保留**：bare `.lib` 中属于系统库白名单的导入库（如 `user32`、`dxguid`、`dxgi`、`d3d9`、`dwmapi`、`imm32` 等）；引擎内部路径 `.lib`（含 `/` 或 `\`）被忽略。
- **Windows 丢弃**：CRT 库转为 `requirements`；`/DLL`、`/OUT:*`、`/IMPLIB:*`、`/PDB:*`、`/DEBUG`、`/NOENTRY`、`/MACHINE:*`、`/SUBSYSTEM:*`、`/ENTRY:*`、`/FIXED:NO`、`/NXCOMPAT`、`/DYNAMICBASE`、`/maxilksize:*`、`/DELAYLOAD:*`、`/OPT:REF*`、`/OPT:ICF*`、`/ignore:*`、`/LIBPATH:*`、`/DEFAULTLIB:*`、`/NODEFAULTLIB:*` 等。
- **未知输入**：未知 Linux flag/library token、未知 macOS flag/framework 路径、未知 Windows flag/bare `.lib` 一律报错退出，避免静默漏掉重要参数。

### 4.4 Probe 链接校验

生成 manifest 后，Linux/macOS 用仅来自 manifest 的 link directives 链接一个引用全部导出 C API 的 probe：

- Linux：`-Wl,--no-undefined` + 系统 `cc`，链接后运行 probe；
- macOS：系统 `/usr/bin/clang` + `-Wl,-undefined,error`，按目标 arch/SDK/deployment target 交叉链接（非本机架构只链接不执行）；
- Windows：暂不运行独立 probe（需要 MSVC/SDK lib 路径环境），由 Windows SDK 构建任务中的真实静态 demo smoke-link 覆盖；后续可补独立 probe。

## 5. 各平台静态构建流程

### Linux

1. 同一 `out/clay_linux` 构建动态 `liblynx.so`（仅作 manifest/probe 内部来源）和 `platform/linux:linux_static`（`complete_static_lib`，`enable_lto = true`）。
2. 从 bitcode 归档用 `llvm-nm` 提取全部 `_?lynx_*` API 根符号。
3. 用 GNU ld + LLVMgold 插件做 ThinLTO 预链接 + GC（插件优先匹配 buildtools clang 主版本）：

   ```bash
   ld -r --gc-sections --gc-keep-exported \
     --plugin /usr/lib/llvm-18/lib/LLVMgold.so \
     -plugin-opt=O2 \
     -plugin-opt=-function-sections -plugin-opt=-data-sections \
     -u <roots...> \
     -o libLynx.o obj/platform/linux/libLynx.a
   ```

4. `strip --strip-unneeded -R .comment`，重新 `ar rcs libLynx.a`；
5. 保留 C++ unwind 表（不传 `-fno-unwind-tables`）；只打包静态归档，不打包动态库。

### macOS

1. 同一 `out/clay_macos` 构建动态 `libLynx.dylib`（内部 manifest 来源）和 `lynx_static_library`。macOS 静态/动态 target 均使用 GN `enable_lto = false` 生成原生 Mach-O 对象，避免 Chromium buildtools clang 生成的 ThinLTO bitcode 与旧版 Xcode Apple clang 的 LTO 后端版本不兼容（Xcode 16.4 上曾导致 x86_64 预链接崩溃）。
2. 提取 API 根符号后，用系统 `ld -r -arch <arch> -platform_version macos <min> <sdk_version> -ObjC -u <root>... libLynx.a` 仅拉取从公开 API 根可达的归档成员并合并为原生对象（`-ObjC` 保留独立 TU 中的 Objective-C category）；deployment target 从 `build/config/mac/mac_sdk.gni` 的 `mac_deployment_target` 读取（arm64 自动 clamp 到至少 `11.0`），也支持 `LYNX_MACOS_DEPLOYMENT_TARGET` 覆盖；`-platform_version` 的 SDK 版本由 `xcrun --sdk macosx --show-sdk-version`（或 `LYNX_MACOS_SDK_VERSION`）提供，并透传 `SDKROOT`/deployment target 给采集脚本。最终 Rust 链接默认带 `-dead_strip`，进一步移除未引用原生代码。
3. `strip -x`，`ar rcs libLynx.a`；
4. 用 `lipo -thin <arch>` 从 buildtools 的 universal `libc++.a` 提取当前架构（单架构归档则校验后直接复制），连同 `icudtl.dat`、manifest 按上表 slot 打包；macOS `tar` 设置 `COPYFILE_DISABLE=1`。

### Windows

1. 独立 `out/clay_windows_static` 以 `windows_runtime_library_mode = "md"`、`symbol_level = 0` 生成 `Lynx.lib`；动态 target `out/clay_windows` 仅构建用于 manifest 采集/import 审计，不再打包。
2. 使用 `buildtools/llvm/bin/llvm-objcopy.exe --strip-debug --remove-section=.llvm_addrsig` 降低归档体积（保留所有符号；不能使用会破坏 COFF 重定位的 `--strip-unneeded`）；工具缺失时打印 warning 并回退为未裁剪归档。
3. 从动态构建 target Ninja 和 import 表生成 manifest，CRT 字段覆盖为 `md` / `msvcprt`；manifest 校验强制 MD/msvcprt 配对。
4. Windows 静态对象仍带 C API 的 `__declspec(dllexport)` 指令：对 `.exe` 消费者无害，静态链接进下游 Windows DLL 时可能把 `lynx_*` 暴露到该 DLL 导出表。

## 6. Release、缓存、CI 与消费侧

### 发布与下载

- `.github/workflows/build-lynx-sdk.yml` 只上传/合并/发布 5 个静态桌面归档 + `lynx-cssc-*` + Android AAR 和 `SHA256SUMS.txt`；不再发布新的动态桌面归档。
- `scripts/lynx-sdk-tag.sh` 的指纹包含 `patches/`、`scripts/build-lynx-sdk.sh` 和 `scripts/collect-static-link-info.py`，任一采集/打包脚本变更都会重新发布 SDK。
- `scripts/fetch-lynx-sdk.sh` 默认下载静态桌面 SDK（`--platform macos|linux|windows|all`），Android 仍下载 AAR；同时下载 host `lynx-cssc`；下载后做路径/类型 tar 校验和 SHA-256 校验。
- `crates/lynx-build-support/src/sdk.rs` 只保留静态桌面 asset spec、host `lynx-cssc` 和 Android；缓存/下载的静态 slot 必须同时包含归档、`manifest.json`、`icudtl.dat`；`ensure_static_desktop_runtime(target_os, target_arch, opts)` 统一解析 `LYNX_STATIC_LIB` 显式本地 SDK 与缓存/下载 SDK；不再包含动态桌面 runtime 解析。

### Rust 消费侧

- `crates/lynx-host/build.rs` 默认静态链接（无 feature 开关）：解析 SDK 后校验 manifest、发出 link directives、把 ICU 路径编译进去；没有动态加载分支，也没有硬编码静态默认链接列表。
- `crates/lynx-host/src/embedded_icu.rs` 把内嵌 ICU 写入每用户私有目录（Unix：`$XDG_RUNTIME_DIR` 或 temp 下的 `lynx-host-<uid>` 0700 目录并校验属主/权限；Windows：`%TEMP%/lynx-host`）：先写唯一 `.tmp`（`create_new`、Unix 0600）、`sync_all`，再原子 `rename` 到内容寻址文件名；已存在文件需完整内容校验，遇到 symlink/外属目录不写入并回退到进程独立私有目录。
- `LYNX_STATIC_LIB` 可覆盖本地静态 SDK 目录（必须带 sibling `manifest.json`/`icudtl.dat`，ICU 可用 `LYNX_ICU_DATA_PATH` 覆盖）；`LYNX_SDK_TAG` 可覆盖缓存 tag；`LYNX_SDK_NO_AUTO_FETCH`/`LYNX_OFFLINE`/`CARGO_NET_OFFLINE` 控制离线。
- Windows 默认 MD 静态 SDK；MT 需要 `RUSTFLAGS=-C target-feature=+crt-static` 且使用匹配的 MT manifest。

### CI 静态 SDK 引导（无 stub）

桌面端默认静态后，verify CI 的 `cargo check/test` 需要当前平台真实静态 SDK。由于 PR 修改 `patches/` 或构建/采集脚本时 SDK tag 会变化，而新 tag 的 Release 尚不存在，CI 采用“按 tag 缓存，miss 时源码构建”：

- `.github/actions/static-sdk`：
  1. 计算 SDK tag（job 中 `scripts/lynx-sdk-tag.sh --tag`）；
  2. 用 GitHub Actions cache 以 `lynx-static-sdk-v1-<os>-<arch>-<tag>` 恢复 `.deps/lynx-sdk/<tag>/`；
  3. cache hit → 直接使用；cache miss → 初始化 `third_party/lynx`、准备 Node/pnpm/Python/平台依赖，调用同一个 `scripts/build-lynx-sdk.sh` 从源码构建本平台静态 SDK（macOS 构建 arm64 + x86_64 两个 slot，步骤间 reset submodule），构建后清理 submodule 工作树；
  4. `.github/workflows/verify.yml` 的 Linux/macOS/Windows 任务通过 `LYNX_SDK_TAG` 指向该缓存目录，运行默认 workspace check/test/clippy。
- 普通 Rust PR 的 tag 不变 → cache hit，验证速度与之前接近；修改 patch/构建脚本的 PR 首次会源码编译一次静态 SDK，后续同 tag 复用缓存；Release 任务使用同一个构建脚本和 collector，保证测试/发布一致。
- `.github/workflows/build-lynx-sdk.yml` 的 Windows 构建任务在打包后执行真实静态 demo smoke-link（`LYNX_SDK_TAG` 指向刚构建的缓存 slot）。

### 调试静态 SDK

Release 静态归档经过 strip 以减小体积；需要调试引擎时，在本地用 debug 配置构建未 strip 的静态 archive（GN `is_debug = true`、`symbol_level = 2`、`stripped_symbols = false`，并跳过预链接 strip），配套 `manifest.json`/`icudtl.dat` 后用 `LYNX_STATIC_LIB` 指向它，即可用 lldb/gdb 在 `lynx_*` 和 C++ 符号上设断点；C++ unwind 信息在编译/预链接阶段保留，崩溃栈和性能采样可用。动态加载不是调试静态引擎的必要条件。

## 7. 验证与发布要求

验证覆盖（本地与 CI 可重复执行，不代表发布状态）：

- `./scripts/verify.sh`：patch series 应用/恢复、workspace check/test、clippy、shellcheck、collector Python 单元测试。
- `scripts/tests/test_collect_static_link_info.py`：parser 分类、Ninja 转义/续行、Windows 反斜杠路径、原子写 manifest 等单测。
- `lynx-build-support` 单测：manifest schema/身份/名称安全/Windows CRT 配对/bundled lib/tar 条目校验。
- `verify.yml`：Linux/macOS/Windows 通过 `static-sdk` action 恢复或源码构建当前 tag 的真实静态 SDK，再跑默认 check/test/clippy。
- `build-lynx-sdk.yml`：Linux 安装 `llvm-18-linker-tools`，Windows 构建任务打包后执行真实静态 demo smoke-link。

发布前检查：

- **SDK tag 与 checksum pin**：修改 `patches/`、`scripts/build-lynx-sdk.sh` 或 `scripts/collect-static-link-info.py` 会产生新 tag；必须由 `build-lynx-sdk.yml` 发布包含静态桌面归档、Android AAR、cssc 和 `SHA256SUMS.txt` 的 Release，然后把 `DEFAULT_SDK_TAG` 与 5 个静态桌面 asset（以及 cssc/Android）的 SHA-256 pin 到 `crates/lynx-build-support/src/sdk.rs`。在 pin 之前，新 tag 的第一次下载会使用同 Release 的 `SHA256SUMS.txt` 校验。
- **平台验证**：macOS/Windows 原生静态打包脚本需在对应 CI runner 上实际执行；Windows 运行时 E2E 仍需真实 Windows 环境（静态归档未做 root 预链接，最终链接按可达 COFF 对象拉取）。Linux GUI E2E 需要隔离的 Wayland session（见 `docs/wayland-testing.md`）。
- **版本与 Public API Review**：桌面端从动态加载切换为默认且唯一的静态链接属于行为/API 变更（移除 `static-link` feature、动态 loader、`WindowConfig::lynx_dylib_path`、`ensure_desktop_runtime`/动态资产 specs；新增静态 manifest types/`ensure_static_desktop_runtime`），本次变更将 workspace 版本从 `0.4.4` bump 到 `0.5.0`（旧 `v0.4.4` Release 仍为动态版），并由 maintainer 按 `docs/architecture.md#public-api-review` 明确批准后才能合并发布。
