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
