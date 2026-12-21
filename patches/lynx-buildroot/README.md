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
