# Lynx buildroot patch series

`third_party/lynx/build` is the Habitat-synced `lynx-family/buildroot` checkout
(ignored by the Lynx Git repository), so its compiler configuration cannot be
covered by `patches/lynx/`. The maintained patches here are applied by
`scripts/build-lynx-sdk.sh` after `hab sync` for desktop SDK builds.

## Patches

1. `0001-Enable-Oz-and-ThinLTO-for-Linux-release-builds.patch`
   - Adds a Linux branch to the release `optimize` config using `-Oz`,
     `-faddrsig`, ThinLTO, `ld.lld` ICF, and `-O2` LTO link optimization.
   - Keeps `enable_optimize_with_O2 = true` as an opt-out to `-O2` for
     performance-sensitive builds.

2. `0002-Add-opt-in-Windows-C++-exceptions.patch`
   - Adds an `enable_win_exceptions` GN arg that passes `/EHsc` to C++ compiles
     when enabled. `scripts/build-lynx-sdk.sh` sets it only for the Windows
     `lynx-cssc` host build, which links codec/parser targets that use `throw`;
     `lynx.dll` keeps the default exceptions-disabled configuration.

3. `0003-Enable-desktop-sccache.patch`
   - Enables GN's `use_sccache` by default when `LYNX_USE_SCCACHE=1` and
     extends it to Windows clang-cl. Regenerate GN files when toggling it.
   - SDK CI restores one disk cache per platform and saves a new snapshot
     after successful builds. The SDK and CSS compiler share the cache;
     Android uses CMake compiler launchers. Inspect the sccache job summary
     for hits, misses and cache errors.

4. `0004-Link-system-Fontconfig-on-Linux.patch`
   - Provides `//third_party/fontconfig` for Skia and Clay's text backend.
     Linux SDK builds require the system Fontconfig development package.

The following patches target the Habitat-managed `third_party/skia` checkout
and are applied at the same stage as the buildroot changes:

5. `0005-Read-Fontconfig-bindings-directly.patch`
   - Uses `FcPatternGetWithBinding` on Fontconfig 2.13+ to avoid a synthetic
     font match per candidate. Older headers keep the original implementation.

6. `0006-Check-family-before-file-access.patch`
   - Checks file accessibility only for fonts matching the requested family.

7. `0007-Add-opt-in-desktop-no-exceptions-flag.patch`
   - Adds an opt-in `disable_cpp_exceptions` GN arg (default `false`) for macOS
     and Linux runtime libraries while leaving host tools such as `lynx-cssc`
     unaffected. On Linux with `use_flutter_cxx = true`, switches bundled
     `libcxxabi` to `cxa_noexception.cpp` and `cxa_thread_atexit.cpp`, removing
     `libunwind` from `liblynx.so`.

8. `0008-Trim-Skia-tracing-OpenGL-framework-and-optimize-size.patch`
   - Gates macOS `OpenGL.framework` on `skia_use_gl`, defines
     `SK_DISABLE_TRACING` on non-Android builds when `enable_trace == "none"`,
     and guards `SK_ENABLE_OPTIMIZE_SIZE` macros in `SkTypes.h` with `#ifndef`
     so `skia_enable_optimize_size = true` works alongside
     `skia_enable_flutter_defines`.

9. `0009-Add-opt-in-standard-stack-protector-on-macOS.patch`
   - Adds an opt-in `use_standard_stack_protector` GN arg (default `false`) to
     switch macOS builds from `-fstack-protector-all` to
     `-fstack-protector --param=ssp-buffer-size=4` (matching Linux) while
     preserving unwind tables for crash backtraces.

10. `0010-Allow-linking-system-FreeType2-on-Linux.patch`
    - Adds an opt-in `use_system_freetype` GN arg (default `false`, Linux-only)
      to `third_party/freetype2/BUILD.gn` so Skia and HarfBuzz dynamically link
      `libfreetype.so.6` from the Debian sysroot (or host system) instead of
      embedding static FreeType2.
