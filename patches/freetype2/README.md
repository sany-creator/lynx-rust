# FreeType2 Patch Series (`patches/freetype2/`)

Quilt-style patch series applied to `third_party/lynx/third_party/freetype2`
(the Habitat-synced FreeType2 checkout, on top of Lynx's own
`patches/freetype2/` adaptation) by `scripts/build-lynx-sdk.sh` after `hab sync`
on desktop SDK builds. Follow [`../AGENTS.md`](../AGENTS.md) for patch rules.
[`series`](series) is the single source of truth for active patches and
application order.

## Patch Summary and Upstream Status

| Patch | Category | Summary | Upstream Status |
| --- | --- | --- | --- |
| `0001-Allow-linking-system-FreeType2-on-Linux.patch` | Build | Add opt-in `use_system_freetype` GN arg (Linux-only) to dynamically link sysroot/system `libfreetype.so.6` instead of compiling static FreeType2. | Upstreamable |
