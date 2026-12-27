# Upstream Patch Series Guidelines

All local changes to `third_party/lynx` and its Habitat-synced dependencies are
maintained as Quilt-style patch series under `patches/` so each concern can be
reviewed, rebased, and upstreamed independently.

## Directory Layout (One Directory per Upstream Repository)

Place every patch in the directory that owns its target repository. Generate
and apply each patch from that repository's root so paths inside the diff are
repo-relative and ready for `git am` upstream without rewriting prefixes.

| Directory | Target Checkout | Apply Stage | Upstream Destination |
| --- | --- | --- | --- |
| `patches/lynx/` | `third_party/lynx` | Before `hab sync` (all platforms) | `lynx-family/lynx` |
| `patches/lynx-buildroot/` | `third_party/lynx/build` | After `hab sync` (desktop) | `lynx-family/buildroot` |
| `patches/skia/` | `third_party/lynx/third_party/skia` | After `hab sync` (desktop) | `lynx-family/lynx` (`patches/skia/`) or upstream Skia |
| `patches/freetype2/` | `third_party/lynx/third_party/freetype2` | After `hab sync` (desktop) | `lynx-family/lynx` (`patches/freetype2/`) or upstream FreeType |

Never span multiple upstream repositories in a single `.patch` file. When a
feature touches two repositories (for example, a build option in `freetype2`
plus a consumer cleanup in `skia`), add one focused patch to each directory.

## Granularity: Split and Merge Rules

- **One concern per patch**: Each `.patch` file must encapsulate a single
  logical feature, bugfix, build option, or workaround corresponding to one
  upstream PR.
- **Fold follow-ups into the introducing patch**:
  - Changes that only edit files **created** by an earlier unmerged patch in
    the same series belong in that introducing patch, not in a trailing fixup
    patch.
  - Changes that complete or fix a **new GN argument, build macro, or internal
    contract** introduced by an earlier unmerged patch belong in that
    introducing patch. Keep separate patches only along deliberate architecture
    layers (for example, core C API vs. Android JNI vs. Clay embedder C API),
    not along chronological edit history.
- **Split unrelated concerns**:
  - Split any patch whose changes can be reviewed, merged, or reverted
    independently (a subject joining unrelated topics with "and" or touching
    unrelated subsystems is a strong signal to split).
  - Separate **upstreamable internal fixes** from **`lynx-rust`-specific public
    APIs, exported symbols, or CI workarounds** so local additions never block
    upstreaming a clean fix.
  - Keep GN arguments and build flags semantically orthogonal; do not overload
    an existing flag to toggle an unrelated compiler or hardening setting.

## Numbering and Naming

- Name files `NNNN-<short-slug>.patch` with a 4-digit zero-padded sequence
  number matching `git format-patch --start-number=<N> --no-signature`.
- **Keep existing numbers stable (gaps are allowed)**: When a patch is dropped
  after landing upstream, folded into an earlier patch, or split, do **not**
  renumber unrelated patches. Append new patches using the next unused number
  in `series`.
- Each directory's `series` file is the **single source of truth** for active
  patches and their application order.

## Patch Format and Commit Metadata

- Generate every patch with `git format-patch --no-signature` from the target
  repository root so it includes standard headers (`From:`, `Date:`,
  `Subject:`), diffstat, and repo-relative paths. Do not commit raw `git diff`
  files without commit metadata.
- Write `Subject:` and body in English in upstream PR style: explain *what*
  changed and *why*. Omit test execution logs, build transcripts, and
  `lynx-rust`-internal references unless the patch itself defines a native
  renderer or host API.
- Keep upstream tracking metadata out of `.patch` files (no `Upstream-Status`
  trailers in commit bodies) so patches can be applied verbatim via `git am`.
- Every patch in `series` must apply cleanly in order (`git apply --check` /
  `git apply --index`) and reverse-check cleanly (`git apply --reverse --check`
  when applied) for `scripts/build-lynx-sdk.sh`'s idempotent apply loop.

## Documentation and Upstream Status Tracking

- Keep `series` as the only canonical ordered list of patches. Do not duplicate
  the numbered patch list in `docs/architecture.md` or other top-level docs;
  link to this guide and the directory `README.md` / `series` files instead.
- Maintain a categorized summary table in each `patches/<repo>/README.md` with
  columns for **Patch**, **Category** (`Feature`, `Bugfix`, `Build`,
  `Workaround`), **Summary**, and **Upstream Status**:
  - `Upstreamable` — standalone and ready to open as an upstream PR.
  - `Submitted (<PR URL>)` — upstream PR is open.
  - `Depends on <NNNN>` — builds on an earlier unmerged patch in the series.
  - `Local-Only` — intentional `lynx-rust`-specific workaround or policy not
    meant for upstream.

## Sync, Verification, and SDK Tagging

- Whenever `third_party/lynx/core/public/lynx_renderer.h` changes, copy it to
  `include/lynx_renderer.h` and verify `cmp -s` succeeds.
- Leave `third_party/lynx` and all Habitat checkouts clean after exporting
  patches; never commit dirty submodule state.
- `scripts/lynx-sdk-tag.sh` hashes `third_party/lynx` HEAD together with every
  patch directory's `series` and listed patches. Modifying any patch changes
  the SDK tag and requires rebuilding/publishing the prebuilt SDK via
  `.github/workflows/build-lynx-sdk.yml` and pinning the new tag and checksums
  in `crates/lynx-build-support/src/sdk.rs`.
