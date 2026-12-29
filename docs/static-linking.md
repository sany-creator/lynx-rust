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

## 2. 产物布局

每个平台的静态 SDK 归档建议包含：

```text
lynx-sdk-static-linux-arm64.tar.gz
  ├── libLynx.a          # 已完成 root 裁剪、ThinLTO 预链接、strip 的原生归档
  ├── icudtl.dat
  └── manifest.json

lynx-sdk-static-macos-arm64.tar.gz
  ├── libLynx.a          # ThinLTO 预链接 / ld -r 后的原生对象归档
  ├── libc++.a           # 与引擎 ABI 匹配的 libc++ 静态库
  ├── icudtl.dat
  └── manifest.json

lynx-sdk-static-windows-x64.tar.gz
  ├── Lynx.lib           # /MD CRT 静态库
  ├── icudtl.dat
  └── manifest.json
```

缓存目录布局为 `.deps/lynx-sdk/<TAG>/<slot>-static/`（Linux `linux-static` 等），与动态 SDK 的 `linux` / `macos` / `windows` 槽位并列。

## 3. `manifest.json` 设计

静态 manifest 在现有 SDK manifest 字段（`tag`、`platform`、`lynx_sha`、`patches_sha256`、`maven_version`）之上增加：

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
  }
}
```

### 字段语义

- `link.libraries`：最终消费者链接时需要传递的系统/导入库名字，**保持顺序**；Rust 侧对应 `cargo:rustc-link-lib=<name>`。
- `link.library_dirs`：需要额外传给链接器的搜索目录，只能是相对 SDK 根目录的路径或逻辑名（不能写 CI 绝对路径）。
- `link.frameworks` / `link.weak_frameworks`：macOS frameworks；Rust 侧对应 `cargo:rustc-link-lib=framework=<name>`（weak framework 需要单独验证传递方式）。
- `link.framework_dirs`：额外 framework 搜索目录。
- `link.linker_args`：语义上必须传给最终链接器的原始 flag。由于依赖 crate 的 `build.rs` 无法可靠向下游二进制传递 `cargo:rustc-link-arg`，发布前必须确认这里为空；若有必需项，必须在 CI probe 阶段显式处理（例如转成 whole-archive 或在工作区配置中声明）。
- `requirements.crt_mode`：Windows CRT 模式（`md` 或 `mt`），用于和 Rust `crt-static` 目标特性做一致性校验。
- `requirements.cpp_runtime`：Windows C++ 运行库（`msvcprt` 对应 MD，`libcpmt` 对应 MT）。
- `requirements.bundled_libs`：静态归档中已自带、需要额外 link search 的库（如 macOS `c++`）。
- `requirements.rust_target_features`：可选的目标特性提示。

## 4. 链接信息自动采集

### 4.1 主来源：GN 共享库 target 的生成 Ninja 文件

静态库 target 本身不执行链接，因此主来源是同一套 deps/config 构建出的动态 SDK target 的 GN 生成文件（例如 `out/clay_linux/obj/platform/linux/linux.ninja`、`out/clay_macos/obj/platform/darwin/macos/lynx_shared_library.ninja`、`out/clay_windows/obj/platform/windows/windows.ninja`）。

这些文件里的 `libs`、`ldflags`、`frameworks`、`weak_frameworks`、`lib_dirs` 已经包含 GN 解析后的传递依赖（例如 Linux `platform/linux/BUILD.gn` 顶层只写了 `epoxy`、`rt`，但生成结果会带出依赖 config 提供的 `fontconfig`、`freetype`、`pthread` 等）。

采集脚本：`scripts/collect-static-link-info.py`（解析 target `.ninja` 变量，不依赖链接后的 `.rsp`，因为 Ninja 不保证保留响应文件）。

### 4.2 辅助校验：真实产物依赖

- Linux：`readelf -d liblynx.so` 的 `DT_NEEDED`；
- macOS：`otool -L libLynx.dylib` 的 frameworks / dylibs；
- Windows：`llvm-readobj --coff-imports lynx.dll` 的 imported DLLs；
- 静态归档自身未定义符号：`nm -u` / `llvm-nm -u`，防止遗漏 link-only 库（例如 Windows `dxguid.lib`、`d3d11.lib` 提供的 GUID 数据不会出现在 DLL imports 中）。

### 4.3 分类规则

采集脚本只保留消费者需要的依赖；共享库专属链接参数会被丢弃并记录到审计信息中。

- **Linux 保留**：`-l<name>`、相对/bundled `-L`、`-pthread`（映射为库或 requirement）；whole-archive 若需要则记录。
- **Linux 丢弃**：`-shared`、`-Wl,-soname*`、`-Wl,--version-script*`、`-Wl,--dynamic-list*`、`-Wl,-rpath*`、`-Wl,--gc-sections`、`-Wl,--as-needed`、`-Wl,-z,*`、`-Wl,--build-id*`、`-Wl,--no-undefined`、`-Wl,--undefined-version`、`-fuse-ld=*`、LTO/plugin 参数、`--sysroot`、对象文件和引擎内部静态库路径。
- **macOS 保留**：`-framework`、`-weak_framework`、`-F`、`-l`（含 `c++`、`objc`）。
- **macOS 丢弃**：`-dynamiclib`、`-Wl,-install_name*`、`-Wl,-exported_symbols_list*`、`-Wl,-rpath*`、`-arch`、deployment target、`-isysroot`、`-dead_strip`、对象/内部归档路径；`libc++.a` 作为 bundled lib 记录。
- **Windows 保留**：所有 `.lib` 输入（过滤掉引擎内部/out 目录产物）、系统默认库与 link-only 库；CRT 模式与 C++ runtime 单独记录。
- **Windows 丢弃**：`/DLL`、`/OUT:*`、`/IMPLIB:*`、`/PDB:*`、`/DEBUG`、`/NOENTRY`、`/MACHINE:*`、`/SUBSYSTEM:*`、`/ENTRY:*`、`/FIXED:NO`、`/NXCOMPAT`、`/DYNAMICBASE`、`/maxilksize:*`、`/DELAYLOAD:*`、`/OPT:REF*`、`/OPT:ICF*`、`/ignore:*`、对象文件和内部库路径。
- **未知 flag**：默认报错退出，要求显式加入 allow/deny 规则，避免静默漏掉重要参数。

### 4.4 Probe 链接校验

生成 `manifest.json` 后，CI 用**仅来自 manifest 的 link directives** 链接一个引用全部导出 C API 的 probe：

- Linux：使用 `-Wl,--no-undefined` 和系统 `cc`，链接后运行 probe；
- macOS：使用系统 `clang` + `-Wl,-undefined,error`（按目标 arch/SDK 交叉链接；非本机架构只链接不执行）；
- Windows：当前由 GN link 变量 + 动态库 `--coff-imports` 交叉校验，并由 host 静态链接任务验证；独立 Windows probe 需要 MSVC/SDK 路径环境，列为后续补强项。

probe 链接失败就让 CI 失败，确保发布出去的 manifest 在干净环境里足以完成最终链接。

## 5. 各平台静态构建流程

### Linux

1. 同一 `out/clay_linux` 构建动态 `liblynx.so` 和 `platform/linux:linux_static`（`complete_static_lib`，`enable_lto = true`）。
2. 从 bitcode 归档用 `llvm-nm` 提取全部 `_?lynx_*` API 根符号。
3. 用 GNU ld + LLVMgold 插件做 ThinLTO 预链接 + GC：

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
2. 提取 API 根符号，用系统 `clang++ -flto=thin -r -nostdlib -arch <arch> ...` 将 bitcode 归档预链接为普通原生 Mach-O 对象；
3. `strip -x`，`ar rcs libLynx.a`；
4. 复制 `buildtools/llvm/lib/libc++.a` 到静态 stage，连同 `icudtl.dat`、manifest 打包。

### Windows

1. 独立 `out/clay_windows_static` 以 `windows_runtime_library_mode = "md"` 生成 `Lynx.lib`（与 Rust MSVC 默认动态 CRT 对齐）；动态 SDK 保持现有 CRT 配置不变。
2. `llvm-objcopy --strip-debug --remove-section=.llvm_addrsig` 处理成员，降低归档体积（保留所有符号；不能使用会破坏 COFF 重定位的 `--strip-unneeded`）。
3. 从动态构建链接命令和 import 表生成 manifest，CRT 字段覆盖为 `md` / `msvcprt`。

## 6. Release、缓存与消费侧

- `.github/workflows/build-lynx-sdk.yml` 上传 `lynx-sdk-static-<platform>.tar.gz`，`publish` job 将其纳入 Release 和 `SHA256SUMS.txt`。
- `crates/lynx-build-support/src/sdk.rs` 增加 static asset spec、`ensure_static_runtime` 与 manifest 解析。
- `crates/lynx-host/build.rs` 在 `static-link` feature 下优先读取静态 SDK manifest 并输出 link directives；手工 `LYNX_STATIC_LIB` 且无 manifest 时回退到内置默认列表。
- Windows 默认选择 MD 静态 SDK；如果需要无 VC++ Redistributable 的 MT 方案，必须由用户显示设置 `RUSTFLAGS=-C target-feature=+crt-static`，build.rs 会校验 manifest `crt_mode` 与 Rust `crt-static` 是否一致。

## 7. 当前状态与验证记录

已实现：

- `patches/lynx/0029-Add-static-library-targets.patch`：新增 Linux `linux_static`、Windows `windows_static`、macOS `lynx_static_library`。
- `scripts/collect-static-link-info.py`：从 target `.ninja` 采集并归一化链接信息，Linux/macOS 支持全 API probe 链接校验。
- `scripts/build-lynx-sdk.sh`：新增 `macos-static` / `linux-static` / `windows-static` stage 和 `lynx-sdk-static-<platform>.tar.gz` Release 包。
- `.github/workflows/build-lynx-sdk.yml`：上传/合并 static 归档，Linux 构建安装 `llvm-18-linker-tools` 提供 LLVMgold 插件。
- `crates/lynx-build-support/src/sdk.rs`：新增 static asset spec、manifest 结构与 `ensure_static_desktop_runtime`。
- `crates/lynx-host/build.rs`：`static-link` 优先按 manifest 输出 link directives，缺少 manifest 的本地 `LYNX_STATIC_LIB` 回退到默认列表；Windows 校验 manifest `crt_mode` 与 Rust `crt-static` 是否一致。

实测（Linux arm64，容器内）：

- `scripts/collect-static-link-info.py` 从真实 `linux.ninja` 采集到 7 个系统库（`epoxy`, `rt`, `dl`, `fontconfig`, `freetype`, `pthread`, `m`），355 个 API 根的 probe 链接并运行成功。
- 以 `LYNX_STATIC_LIB` 指向带 manifest 的静态 SDK 目录构建 `lynx-window-modal-demo`：`cargo build --features lynx-host/static-link` 成功，strip 后 15,885,200 B（与手工构建一致）。
- Windows x64 通过 `cargo-xwin` 用采集到的 manifest 链接成功（31 个系统导入库，`crt_mode=md`, `cpp_runtime=msvcprt`），输出 15,653,888 B；`LLVMgold` 插件缺失时 Linux 打包会明确报错。
- Linux `scripts/build-lynx-sdk.sh --platform linux --skip-sync --package /work/dist-test` 端到端执行成功：
  - 生成 `lynx-sdk-static-linux-arm64.tar.gz`（含 `libLynx.a`、`icudtl.dat`、`manifest.json`）；
  - manifest 实际列出 7 个系统库，`audit.probe_roots = 355`；
  - 用该生成目录作为 `LYNX_STATIC_LIB` 构建 `lynx-window-modal-demo --features lynx-host/static-link` 成功，strip 后 15,885,200 B。
- macOS 主机使用采集后的 manifest 驱动 `lynx-window-modal-demo` 静态链接成功（`libraries=[c++, objc]` + 14 frameworks），输出 11,626,880 B。
- 注意：`scripts/build-lynx-sdk.sh` 的 Windows 静态分支依赖 Windows 原生 runner 与 MSVC SDK 路径；本环境只验证了 manifest 驱动链接，完整 Windows 脚本需在 CI 上执行。macOS 静态打包脚本同样建议由 macOS CI runner 实测。
- `scripts/verify.sh` 的 Python 语法检查已覆盖采集脚本；Linux 端到端构建生成了新的候选 SDK tag（`patches` 变化导致），发布后需同步更新 `DEFAULT_SDK_TAG`/checksums。

未完成/需 CI 验证：

- macOS 静态打包脚本与 Windows 原生安装包流程需由对应 CI runner 实际构建验证（当前环境没有完整 Windows/mac CI）。
- Windows 独立 probe 链接校验待补强。
- 发布新 SDK tag 需更新 `DEFAULT_SDK_TAG` 和 `SHA256SUMS`/checksums。

（实现过程中如发现新约束会继续补充本节。）

