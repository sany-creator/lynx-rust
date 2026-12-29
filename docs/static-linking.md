# 静态链接交付与链接元数据采集

本文档记录 `lynx-host` 可选 `static-link` 模式的交付设计：引擎静态归档如何构建、链接依赖如何自动采集到 `manifest.json`、如何随 GitHub Release 分发，以及 Rust 消费侧如何读取。

## 1. 目标与非目标

### 目标

- 桌面端（macOS / Linux / Windows）支持把预编译 LynxEngine 静态链接进最终 Rust 可执行文件，不依赖运行时 `libLynx.dylib` / `liblynx.so` / `lynx.dll` 加载。
- `icudtl.dat` 一并内嵌进最终二进制。
- 静态 SDK 的链接需求不靠 `build.rs` 长期手写：CI 在构建时自动从真实链接配置/产物采集，写进 `manifest.json` 并随静态归档上传 GitHub Release。
- 默认动态加载路径保持不变；静态链接是 opt-in feature。
- 保留引擎 C++ unwind 信息，保证原生崩溃栈和性能采样可用。

### 非目标

- 不改动 Android 的 AAR / 动态 `liblynx.so` 交付方式。
- 不要求用户机器安装 pkg-config / CMake / C++ 编译器。
- 不把系统库（Linux epoxy/fontconfig/freetype、macOS frameworks、Windows 系统 DLL）静态合并进 Lynx 包。
- 当前静态 SDK 面向 release 参数下的轻量 native-renderer 构建（QuickJS、无 V8/Napi）；遇到未识别的第三方 `.lib` 或 macOS framework 搜索路径时采集脚本会报错，而不是静默生成不完整的 manifest。

## 2. 产物布局

静态 SDK 归档（共 5 个桌面目标）：

```text
lynx-sdk-static-linux-x86_64.tar.gz
  ├── libLynx.a          # 已完成 root 裁剪、ThinLTO 预链接、strip 的原生归档
  ├── icudtl.dat
  └── manifest.json

lynx-sdk-static-linux-arm64.tar.gz
  ├── libLynx.a
  ├── icudtl.dat
  └── manifest.json

lynx-sdk-static-macos-arm64.tar.gz
  ├── libLynx.a          # ThinLTO 预链接 / ld -r 后的原生对象归档
  ├── libc++.a           # 与引擎 ABI 匹配的 libc++ 静态库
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

缓存目录为 `.deps/lynx-sdk/<TAG>/<slot>/`，静态 slot 名称与 `crates/lynx-build-support/src/sdk.rs` 及构建脚本一致：

| 目标 | slot | 归档 |
| --- | --- | --- |
| macOS arm64 | `macos-static` | `lynx-sdk-static-macos-arm64.tar.gz` |
| macOS x86_64 | `macos-x86_64-static` | `lynx-sdk-static-macos-x86_64.tar.gz` |
| Linux x86_64 | `linux-static` | `lynx-sdk-static-linux-x86_64.tar.gz` |
| Linux arm64 | `linux-arm64-static` | `lynx-sdk-static-linux-arm64.tar.gz` |
| Windows x64 | `windows-static` | `lynx-sdk-static-windows-x64.tar.gz` |

## 3. `manifest.json` 设计

静态 manifest 在 SDK manifest 公共字段（`tag`、`platform`、`lynx_sha`、`patches_sha256`、`maven_version`）之上增加：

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
    "library_dirs": [],
    "frameworks": [],
    "weak_frameworks": [],
    "framework_dirs": [],
    "linker_args": [],
    "whole_archive_libraries": []
  },
  "requirements": {
    "crt_mode": null,
    "cpp_runtime": null,
    "bundled_libs": [],
    "rust_target_features": []
  },
  "audit": {
    "source": "linux.ninja",
    "generated_by": "scripts/collect-static-link-info.py",
    "dynamic_imports_checked": true,
    "ignored_entries": 24,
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
- `link.libraries`：最终消费者链接时需要传递的系统/导入库名字，**保持顺序**；Rust 侧对应 `cargo:rustc-link-lib=<name>`。名称只允许安全字符（`[A-Za-z0-9_+.-]`），不允许路径分隔符或空白。
- `link.library_dirs` / `link.framework_dirs`：额外搜索目录，必须是 SDK 根目录内的相对路径；绝对路径、`..`、盘符/反斜杠会被拒绝。
- `link.frameworks` / `link.weak_frameworks`：macOS frameworks；名称不带 `.framework` 后缀，Rust 侧对应 `cargo:rustc-link-lib=framework=<name>`。当前 Rust 没有稳定的 weak framework 传递方式，因此 `weak_frameworks` 必须为空。
- `link.linker_args`：语义上必须传给最终链接器的原始 flag。依赖 crate 的 `build.rs` 无法可靠向下游二进制传递 `cargo:rustc-link-arg`，因此发布前必须为空；发现非空时 `build.rs` 直接报错。
- `link.whole_archive_libraries`：需要按 whole-archive 语义传递的库；当前为空，预留字段。
- `requirements.crt_mode`：Windows 必填（`md` 或 `mt`），非 Windows 必须为空；用于和 Rust `crt-static` 目标特性做一致性校验。
- `requirements.cpp_runtime`：Windows 必填，且必须与 `crt_mode` 精确配对（`md` ↔ `msvcprt`，`mt` ↔ `libcpmt`），非 Windows 必须为空。
- `requirements.bundled_libs`：静态归档中已自带的库（如 macOS `c++`）；`build.rs` 会校验对应文件（`libc++.a` 等）确实位于 SDK 根目录，按 `cargo:rustc-link-lib=static=<lib>` 强制静态链接（从 `link.libraries` 去重），并为归档文件发出 `rerun-if-changed`。
- `requirements.rust_target_features`：可选的必需 Rust 目标特性名列表；`build.rs` 校验当前 `CARGO_CFG_TARGET_FEATURE` 是否全部满足。
- 公开的 manifest/paths 结构体标记为 `#[non_exhaustive]`，后续增加诊断字段不破坏 semver。
- `audit`：仅用于诊断，不参与链接。只记录 target `.ninja` 文件名、采集脚本、动态依赖校验状态、系统依赖/未匹配导入的名称列表、被忽略条目的数量以及 probe 根符号数量，不写 CI 绝对路径。

## 4. 链接信息自动采集

### 4.1 主来源：GN 共享库 target 的生成 Ninja 文件

静态库 target 本身不执行链接，因此主来源是同一套 deps/config 构建出的动态 SDK target 的 GN 生成文件（例如 `out/clay_linux/obj/platform/linux/linux.ninja`、`out/clay_macos/obj/platform/darwin/macos/lynx_shared_library.ninja`、`out/clay_windows/obj/platform/windows/windows.ninja`）。

这些文件里的 `libs`、`ldflags`、`frameworks`、`weak_frameworks` 已经包含 GN 解析后的传递依赖（例如 Linux `platform/linux/BUILD.gn` 顶层只写了 `epoxy`、`rt`，但生成结果会带出依赖 config 提供的 `fontconfig`、`freetype`、`pthread` 等）。采集脚本：`scripts/collect-static-link-info.py`（解析 target `.ninja` 变量，支持 Ninja 行续接与 `$:`/`$$`/`$ ` 转义；不依赖链接后的 `.rsp`，因为 Ninja 不保证保留响应文件）。

### 4.2 辅助校验：真实产物依赖

- Linux：`readelf -d liblynx.so` 的 `DT_NEEDED` 交叉校验；
- macOS：`otool -L libLynx.dylib` 的 frameworks / dylibs 交叉校验；
- Windows：`llvm-readobj --coff-imports lynx.dll` 的 imported DLL 审计（只校验、不修改链接库列表）；
- 上述工具缺失时脚本输出 warning，并在 `audit.dynamic_imports_checked` 中记录 `false`（构建脚本会把 `buildtools/llvm/bin` 加入采集脚本的 `PATH`）；
- 静态归档的链接完整性由 4.4 节的 probe 链接校验覆盖（`nm -u` 本身无法映射到系统库，因此不作为独立校验步骤）。

### 4.3 分类规则

采集脚本只保留消费者需要的依赖；共享库专属链接参数会被丢弃（`audit.ignored_entries` 记录数量，不输出可能包含构建路径的原始 token）。

- **Linux 保留**：`-l<name>`、`-pthread`（映射为 `pthread`）。不采集 `-L`/sysroot 路径（`library_dirs` 为空，系统库使用消费者机器默认搜索路径）。
- **Linux 丢弃**：`-shared`、`-fPIC`、`-Wl,-soname*`、`-Wl,--version-script*`、`-Wl,--dynamic-list*`、`-Wl,-rpath*`、`-Wl,--gc-sections`、`-Wl,--as-needed`、`-Wl,-z,*`、`-Wl,--build-id*`、`-Wl,--no-undefined`、`-Wl,--undefined-version`、`-fuse-ld=*`、LTO/plugin 参数、`--sysroot`、对象文件和引擎内部静态库路径。
- **macOS 保留**：`libs`/`ldflags` 中的 `-framework`、`-weak_framework`、`-Wl,-framework,*`、`-Wl,-weak_framework,*` 与 `frameworks`/`weak_frameworks` 变量（统一去掉 `.framework` 后缀并去重）；`-l<name>` 展开为库名，并确保包含 `c++`、`objc`；`libc++.a` 作为 bundled lib 记录。
- **macOS 丢弃**：`-dynamiclib`、`-Wl,-install_name*`、`-Wl,-exported_symbols_list*`、`-Wl,-rpath*`、`-arch`、deployment target、`-isysroot`、`-dead_strip`、`-F`（当前静态 manifest 不支持自定义 framework 搜索路径，遇到会报错）、对象/内部归档路径。
- **Windows 保留**：bare `.lib` 中属于系统库白名单的导入库（如 `user32`、`dxguid`、`dxgi`、`d3d9`、`dwmapi`、`imm32` 等）；引擎内部路径 `.lib`（含 `/` 或 `\`）被忽略。动态 import 交叉校验仅写入 `audit`（`dynamic_imports` / `unmatched_imports`），不自动追加库，避免引入 MSVC SDK 中不存在导入库的系统 DLL（如 `bcryptprimitives.lib`）。
- **Windows 丢弃**：CRT 库（`msvcprt`/`libcpmt`/`msvcrt`/`libcmt`/`vcruntime`/`ucrt`/`delayimp` 等）转为 `requirements`；`/DLL`、`/OUT:*`、`/IMPLIB:*`、`/PDB:*`、`/DEBUG`、`/NOENTRY`、`/MACHINE:*`、`/SUBSYSTEM:*`、`/ENTRY:*`、`/FIXED:NO`、`/NXCOMPAT`、`/DYNAMICBASE`、`/maxilksize:*`、`/DELAYLOAD:*`、`/OPT:REF*`、`/OPT:ICF*`、`/ignore:*`、`/LIBPATH:*`、`/DEFAULTLIB:*`、`/NODEFAULTLIB:*` 等。
- **未知输入**：未知 Linux flag/library token、未知 macOS flag/framework 路径、未知 Windows flag/bare `.lib` 默认报错退出，要求显式加入 allow/deny 规则，避免静默漏掉重要参数。

### 4.4 Probe 链接校验

生成 `manifest.json` 后，CI 用**仅来自 manifest 的 link directives** 链接一个引用全部导出 C API 的 probe：

- Linux：使用 `-Wl,--no-undefined` 和系统 `cc`（采集脚本通过 `--llvm-bin` 单独定位 `llvm-nm`/`llvm-readelf`，不再把 buildtools clang 放到 `PATH` 前面），链接后运行 probe；
- macOS：优先使用系统 `/usr/bin/clang` + `-Wl,-undefined,error`（按目标 arch/SDK/`LYNX_MACOS_DEPLOYMENT_TARGET` 交叉链接；非本机架构只链接不执行；buildtools clang 仅用于 `llvm-nm`）；
- Windows：发布流程暂不运行独立 probe（需要 MSVC/SDK lib 路径环境），由 `scripts/check-static-feature.sh` 的 static feature 编译/链接检查、`build.rs` manifest 校验及真实 Windows host 静态链接任务覆盖；独立 Windows probe 列为后续补强项。

probe 链接失败就让 CI 失败，确保发布出去的 manifest 在干净环境里足以完成最终链接。

## 5. 各平台静态构建流程

### Linux

1. 同一 `out/clay_linux` 构建动态 `liblynx.so` 和 `platform/linux:linux_static`（`complete_static_lib`，`enable_lto = true`）。
2. 从 bitcode 归档用 `llvm-nm` 提取全部 `_?lynx_*` API 根符号。
3. 用 GNU ld + LLVMgold 插件做 ThinLTO 预链接 + GC（插件优先匹配 buildtools clang 主版本对应的 `/usr/lib/llvm-<major>/lib/LLVMgold.so`）：

   ```bash
   ld -r --gc-sections --gc-keep-exported \
     --plugin /usr/lib/llvm-18/lib/LLVMgold.so \
     -plugin-opt=O2 \
     -plugin-opt=-function-sections -plugin-opt=-data-sections \
     -u <roots...> \
     -o libLynx.o obj/platform/linux/libLynx.a
   ```

4. `strip --strip-unneeded -R .comment`，重新 `ar rcs libLynx.a`；
5. 保留 C++ unwind 表（不传 `-fno-unwind-tables`）。

### macOS

1. 同一 `out/clay_macos` 构建动态 `libLynx.dylib` 和 `lynx_static_library`。
2. 提取 API 根符号，用系统 `clang++ -flto=thin -r -nostdlib -ObjC -arch <arch> ...` 将 bitcode 归档预链接为普通原生 Mach-O 对象（`-ObjC` 保留独立 TU 中的 Objective-C category）；deployment target 从 `build/config/mac/mac_sdk.gni` 的 `mac_deployment_target` 读取，也支持 `LYNX_MACOS_DEPLOYMENT_TARGET` 覆盖，并透传 `SDKROOT`/deployment target 给采集脚本。该流程要求 runner 的 Apple Clang 能读取 buildtools LLVM 18 ThinLTO bitcode（当前 macOS CI runner 已验证）。
3. `strip -x`，`ar rcs libLynx.a`；
4. 用 `lipo -thin <arch>` 从 buildtools 的 universal `libc++.a` 提取当前架构归档到静态 stage（避免把双架构归档整份打进包），连同 `icudtl.dat`、manifest 按上表 slot 打包；macOS `tar` 设置 `COPYFILE_DISABLE=1` 避免 AppleDouble 杂项文件。

### Windows

1. 独立 `out/clay_windows_static` 以 `windows_runtime_library_mode = "md"`、`symbol_level = 0` 生成 `Lynx.lib`（与 Rust MSVC 默认动态 CRT 对齐）；动态 SDK 保持现有 CRT 配置不变。
2. 使用 `buildtools/llvm/bin/llvm-objcopy.exe --strip-debug --remove-section=.llvm_addrsig` 降低归档体积（保留所有符号；不能使用会破坏 COFF 重定位的 `--strip-unneeded`）；若该工具不存在则打印 warning 并回退为未裁剪归档。
3. 从动态构建 target Ninja 和 import 表生成 manifest，CRT 字段覆盖为 `md` / `msvcprt`（静态 `windows_static` target 没有链接步骤与 Ninja link 变量，因此主来源是与静态 target 同 deps 的动态 target `.ninja`；manifest 校验会强制 MD/msvcprt 配对）。
4. Windows 静态对象仍带 C API 的 `__declspec(dllexport)` 指令：对 `.exe` 消费者无害，但静态链接进下游 Windows DLL 时可能把 `lynx_*` 暴露到该 DLL 的导出表。

### 静态 feature 编译检查

`scripts/check-static-feature.sh` 在 CI 的 Linux / macOS / Windows 任务中创建一个最小本地静态 SDK fixture（空归档占位文件、虚拟 `icudtl.dat`、最小 manifest），运行：

```bash
cargo check -p lynx-host --all-targets --locked --features static-link
cargo clippy -p lynx-host --all-targets --locked --features static-link -- -D warnings
```

用于保证 `static_api`、静态 loader、vsync/resource-fetcher 静态路径以及 `build.rs` manifest 校验每次 PR 都会被编译和 lint（不需要下载真实 SDK）。

## 6. Release、缓存与消费侧

- `.github/workflows/build-lynx-sdk.yml` 上传 `lynx-sdk-static-<platform>.tar.gz`，`publish` job 将其纳入 Release 和 `SHA256SUMS.txt`；Windows 任务使用 180 分钟超时以容纳动态 + 静态两次构建。
- `scripts/lynx-sdk-tag.sh` 的指纹包含 `patches/`、`scripts/build-lynx-sdk.sh` 和 `scripts/collect-static-link-info.py`，任一采集/打包脚本变更都会重新发布 SDK。
- `scripts/fetch-lynx-sdk.sh --static` 可下载当前平台（或 `--platform all` 的全部平台）静态归档到对应 slot。
- `crates/lynx-build-support/src/sdk.rs`：
  - 静态 asset spec 的 slot / asset 名与上表一致；
  - 缓存/下载的静态 slot 必须同时包含归档文件和 `manifest.json`；
  - `ensure_static_desktop_runtime` 支持 `LYNX_STATIC_LIB` 显式指定本地归档（可无 manifest 作为 legacy 回退，但会有 warning），否则走缓存/下载；
  - `LYNX_ICU_DATA_PATH` 显式指向不存在的文件会直接报错，不再静默忽略；
  - 下载归档在解压前校验 tar 条目路径（拒绝绝对路径、`..`、盘符、反斜杠）和条目类型（只允许普通文件/目录，拒绝 symlink/hardlink）；
  - 仍由 `sha256_file` 校验下载归档：已发布 tag 在 `sdk.rs` 中 pin 哈希；新 tag 在发布前使用同 Release 的 `SHA256SUMS.txt`，**发布新 tag 后必须把 5 个 static asset 的 SHA-256 也 pin 进 `sdk.rs`**。
- `crates/lynx-host/build.rs` 在 `static-link` feature 下：
  - 直接使用 `ensure_static_desktop_runtime` 的结果，不再在出错时静默回退到 `third_party/lynx/out/...` 旧归档；
  - 对 manifest 做完整校验（schema / tag / platform / variant / engine / 路径安全 / 库名 / framework 后缀 / bundled lib 文件存在 / Windows CRT 字段）；
  - 校验 `requirements.rust_target_features` 是当前 target features 的子集；
  - 找不到 `icudtl.dat` 时直接报错并提示放置位置或设置 `LYNX_ICU_DATA_PATH`；
  - 对 `archive`、`manifest.json`、`icudtl.dat` 输出 `rerun-if-changed`。
- 内嵌 ICU 数据在运行时由共享的 `embedded_icu` helper 写入每用户私有目录（Unix：`$XDG_RUNTIME_DIR` 或 temp 目录下的 `lynx-host-<uid>` 0700 目录并校验属主/权限；Windows 使用 `%TEMP%/lynx-host`）：先写入同目录唯一 `.tmp`（`create_new`、Unix 0600）、`sync_all`，再原子 `rename` 到内容寻址文件名；已存在文件需完整内容校验，遇到 symlink/外属目录不写入并回退到进程独立私有目录，失败输出明确 warning。`LYNX_ICU_DATA_PATH` 相对路径会先转为绝对路径再传给 `include_bytes!`。
- Windows 默认选择 MD 静态 SDK；如果需要无 VC++ Redistributable 的 MT 方案，必须由用户显式设置 `RUSTFLAGS=-C target-feature=+crt-static`，`build.rs` 会校验 manifest `crt_mode` 与 Rust `crt-static` 是否一致。

## 7. 当前状态与验证记录

已实现：

- `patches/lynx/0029-Add-static-library-targets.patch`：新增 Linux `linux_static`、Windows `windows_static`（含 `win_v8_config` `public_configs`）、macOS `lynx_static_library`。
- `scripts/collect-static-link-info.py`：从 target `.ninja` 采集并归一化链接信息，严格分类未知输入，Linux/macOS 全 API probe 校验，原子写 manifest；`scripts/tests/test_collect_static_link_info.py` 覆盖主要 parser 规则。
- `scripts/build-lynx-sdk.sh`：按 `sdk.rs` slot 生成 5 个静态 stage/归档；Linux 匹配 LLVMgold 版本；macOS 读取 deployment target；Windows 缺少 `llvm-objcopy.exe` 时告警。
- `.github/workflows/build-lynx-sdk.yml`：上传/合并 static 归档，Linux 构建安装 `llvm-18-linker-tools`，Release notes 说明 static SDK 与 `fetch --static`。
- `.github/workflows/verify.yml`：Linux/macOS/Windows 都运行 `scripts/check-static-feature.sh`。
- `crates/lynx-build-support/src/sdk.rs`：新增 static asset spec、严格 manifest 结构/验证、缓存/下载/解包安全校验、`ensure_static_desktop_runtime`。
- `crates/lynx-host/build.rs`、`src/embedded_icu.rs` 及各平台 static binding：manifest 驱动链接、ICU 安全落盘、静态 feature dead-code/clippy 清理、macOS `lynx_view_unregister_native_renderer_host` 返回类型修正为 `c_int`。

实测记录（两轮 review 修复后）：

- `./scripts/verify.sh`：通过（patch series 应用/恢复、workspace check/test、clippy、shellcheck、collector Python 单元测试）。
- `scripts/tests/test_collect_static_link_info.py`：13 个 parser/分类/转义/原子写入测试通过；`lynx-build-support` 单测 12 个通过；`cargo test -p lynx-host --lib --features static-link` 14 个测试（含 embedded ICU 私有目录/落盘）通过。
- `./scripts/check-static-feature.sh`：macOS 主机和 Linux arm64 容器均通过（`cargo check` + `cargo clippy -D warnings`）；Windows target 的 `cargo xwin check/clippy --features static-link` 通过。
- 第二轮 review 修复后额外验证：macOS manifest + `static=c++` 静态链接 `lynx-dialect-demo` 快照与动态 6/6 一致；Linux `collect-static-link-info.py --llvm-bin` 使用系统 `cc` 完成 355 根 probe；Windows 反斜杠 `.lib` 路径与 Ninja `$` 转义解析单测通过。
- Linux 端到端（容器内 `build-lynx-sdk.sh --platform linux --skip-sync --package ...`）：生成 `linux-arm64-static` slot 和 `lynx-sdk-static-linux-arm64.tar.gz`；manifest 采集到 7 个系统库（`epoxy`, `rt`, `dl`, `fontconfig`, `freetype`, `pthread`, `m`），`audit.probe_roots = 355`，`audit.source = linux.ninja`，无绝对构建路径泄漏。
- Linux 缓存槽消费：设置 `LYNX_CACHE_DIR`/`LYNX_SDK_TAG`、不设置 `LYNX_STATIC_LIB`，`cargo build --features lynx-host/static-link` 从 `linux-arm64-static` slot 读取 manifest 并成功链接，strip 后 15,885,200 B。
- macOS：用采集脚本从真实 `libLynx.dylib` + 合成 target `.ninja` 生成 manifest 并完成 320 根 probe；`lynx-dialect-demo` static（manifest 驱动）与 dynamic 在 `env -i` 干净环境下 6/6 快照 PNG 逐字节一致。
- Windows x64：用采集脚本生成的 30 库 MD manifest（不再强制 `d3d11`；import 交叉校验仅审计）通过 `cargo-xwin` 静态链接 `lynx-window-modal-demo`，输出 15,654,912 B；`llvm-readobj` import 交叉校验已验证可用并写入 `audit`。
- ShellCheck 对全部相关脚本无告警；`scripts/check-static-feature.sh` 已加入 `verify.yml` 的 Linux/macOS/Windows 任务；Windows SDK 构建任务新增 Rust static demo smoke-link 步骤。

未完成/需 CI 验证（最新状态以最终复跑和 CI 为准）：

- **SDK tag 发布与 pin**：本轮修改 `patches/`、`scripts/build-lynx-sdk.sh`、`scripts/collect-static-link-info.py` 后会生成新的 SDK tag（以最终提交后的 `scripts/lynx-sdk-tag.sh --tag` 为准）。合并后必须运行 `build-lynx-sdk.yml` 发布新 tag 的 dynamic+static 资产，再更新 `DEFAULT_SDK_TAG` 并把 5 个 static asset 的 SHA-256 pin 到 `sdk.rs`。在此之前 static feature 的默认下载无法命中旧 Release。
- macOS/Windows 原生打包脚本仍需由对应 CI runner 实际执行验证。
- Windows 独立 probe 链接校验待补强；Windows 运行时 E2E 仍依赖真实 Windows runner（静态归档未做 root 预链接，最终链接按可达对象拉取，需由 Windows runner 的 smoke-link/运行时验证覆盖纯静态初始化对象）。
- 新增公开 feature `static-link` 与 `lynx-build-support` 公开 type/function 需要 maintainer 按 Public API Review 流程明确批准后才能合并。
