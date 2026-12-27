# Skia Patch Series (`patches/skia/`)

Quilt-style patch series applied to `third_party/lynx/third_party/skia` (the
Habitat-synced Skia checkout, on top of Lynx's own `patches/skia/` adaptation)
by `scripts/build-lynx-sdk.sh` after `hab sync` on desktop SDK builds. Follow
[`../AGENTS.md`](../AGENTS.md) for patch rules. [`series`](series) is the single
source of truth for active patches and application order.

## Patch Summary and Upstream Status

| Patch | Category | Summary | Upstream Status |
| --- | --- | --- | --- |
| `0001-Read-Fontconfig-bindings-directly.patch` | Bugfix | Use `FcPatternGetWithBinding()` on Fontconfig 2.13+ instead of synthetic `FcFontMatch` calls per candidate. | Upstreamable |
| `0002-Check-family-before-file-access.patch` | Bugfix | Check `FontFamilyNameMatches()` before `FontAccessible()` in `SkFontMgr_fontconfig` to avoid unnecessary `access()` syscalls. | Upstreamable |
| `0003-Gate-macOS-OpenGL-framework-on-skia_use_gl.patch` | Build | Only link `OpenGL.framework` on macOS when `skia_use_gl` is enabled. | Upstreamable |
| `0004-Disable-Skia-tracing-when-enable_trace-is-none.patch` | Build | Define `SK_DISABLE_TRACING` on non-Android Skia builds when `enable_trace == "none"`. | Upstreamable |
| `0005-Guard-SK_ENABLE_OPTIMIZE_SIZE-macros-with-ifndef.patch` | Bugfix | Guard `SK_FORCE_RASTER_PIPELINE_BLITTER` and `SK_DISABLE_SDF_TEXT` in `include/core/SkTypes.h` with `#ifndef` so `skia_enable_optimize_size` coexists with Flutter defines. | Upstreamable |
| `0006-Inherit-FreeType2-include-dirs-from-public-config.patch` | Build | Drop the redundant hardcoded `//third_party/freetype2/include` override in `optional("typeface_freetype")` so Skia inherits include paths from `//third_party/freetype2`'s `public_configs`. | Upstreamable |
