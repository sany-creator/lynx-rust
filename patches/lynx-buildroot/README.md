# Lynx Buildroot Patch Series (`patches/lynx-buildroot/`)

Quilt-style patch series applied to `third_party/lynx/build` (the Habitat-synced
`lynx-family/buildroot` checkout) by `scripts/build-lynx-sdk.sh` after `hab sync`
on desktop SDK builds. Follow [`../AGENTS.md`](../AGENTS.md) for patch rules.
[`series`](series) is the single source of truth for active patches and
application order.

## Patch Summary and Upstream Status

| Patch | Category | Summary | Upstream Status |
| --- | --- | --- | --- |
| `0001-Enable-Oz-and-ThinLTO-for-Linux-release-builds.patch` | Build | Add a Linux release `optimize` branch using `-Oz`, `-faddrsig`, ThinLTO, `ld.lld` ICF, and `-O2` LTO link optimization (opt-out via `enable_optimize_with_O2`). | Upstreamable |
| `0002-Add-opt-in-Windows-C++-exceptions.patch` | Build | Add opt-in `enable_win_exceptions` GN arg passing `/EHsc` for Windows host tools such as `lynx-cssc` without changing `lynx.dll`. | Upstreamable |
| `0003-Enable-desktop-sccache.patch` | Build | Default GN's `use_sccache` from `LYNX_USE_SCCACHE=1` and extend sccache prefixing to Windows `clang-cl`. | Upstreamable |
| `0004-Link-system-Fontconfig-on-Linux.patch` | Build | Provide `//build/secondary/third_party/fontconfig` for Linux Skia and Clay text builds. | Upstreamable |
| `0007-Add-opt-in-desktop-no-exceptions-flag.patch` | Build | Add opt-in `disable_cpp_exceptions` GN arg enabling `-fno-exceptions` on macOS/Linux and selecting `cxa_noexception.cpp` + `cxa_thread_atexit.cpp` on Linux `libcxxabi`. | Upstreamable |
| `0009-Add-opt-in-standard-stack-protector-on-macOS.patch` | Build | Add opt-in `use_standard_stack_protector` GN arg switching macOS from `-fstack-protector-all` to `-fstack-protector --param=ssp-buffer-size=4`. | Upstreamable |
