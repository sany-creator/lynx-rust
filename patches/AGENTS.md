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

## Changing a Patch: PR, SDK Release, and Merge Flow

Follow this sequence when a PR changes `third_party/lynx` or any patch file:

1. **Edit and verify the patch series**
   - Apply the current series to the target checkout, make the change there,
     regenerate the patch with `git format-patch --no-signature`, update
     `series`, and update the directory's `README.md` status table.
   - Keep the target checkout clean after exporting the patch (only ignored
     build directories may remain).
   - Run `./scripts/verify.sh`. It verifies patch application/reversion, the
     pinned header copy, workspace tests, formatting, Clippy, and scripts.
   - If the change affects engine behavior, build a local static SDK with
     `./scripts/build-lynx-sdk.sh --platform macos|linux|windows` and point
     `LYNX_STATIC_LIB` (or `LYNX_SDK_TAG` after populating the cache) at it.
     `verify.sh` only prints a note when `DEFAULT_SDK_TAG` trails the computed
     patch tag; CI uses the computed tag and builds it from source on a cache
     miss.

2. **Open the PR and let Verify run**
   - `verify.yml` runs on every PR. Each job computes the new tag with
     `./scripts/lynx-sdk-tag.sh --tag`; `.github/actions/static-sdk` restores
     `lynx-static-sdk-v1-<os>-<arch>-<tag>` from Actions cache and, on a cache
     miss, builds the real static SDK from source on that platform and saves it.
   - The first run for a new tag is therefore much slower than a normal Rust PR.
   - `build-lynx-sdk.yml` does not run on `pull_request`; it runs on pushes to
     `main` (path-filtered) or via `workflow_dispatch`.

3. **Publish the new SDK tag and pin it in the same PR (recommended)**
   - Dispatch the release build from the PR branch:
     ```bash
     gh workflow run build-lynx-sdk.yml \
       --repo sany-creator/lynx-rust \
       --ref <pr-branch> \
       -f platform=all
     ```
   - Wait for all build jobs and the publish job to succeed. The release
     contains the 5 static desktop archives, 5 host `lynx-cssc` archives, the
     Android AAR, and `SHA256SUMS.txt`.
   - Download `SHA256SUMS.txt` and update
     `crates/lynx-build-support/src/sdk.rs`:
     - `DEFAULT_SDK_TAG` to the new tag;
     - the 5 static desktop `pinned_sha256` values;
     - the 5 host `lynx-cssc` `pinned_sha256` values;
     - the Android AAR `pinned_sha256` value.
   - Commit and push the pin to the same PR. The tag is unchanged, so Verify
     can reuse the cache created by step 2.

4. **Merge**
   - Confirm all Verify jobs are green, the PR is mergeable/clean, and any
     Public API change has explicit maintainer approval per
     `docs/architecture.md#public-api-review`.
   - Merge using the repository's normal merge-commit style.
   - After merge, the push to `main` triggers `build-lynx-sdk.yml` again; the
     `plan` job detects that all assets for this tag already exist and skips
     rebuilding them. Use `force_rebuild=true` only when intentionally
     republishing a tag.

5. **Publish crates (when releasing a version)**
   - Update the workspace version in the root `Cargo.toml`; pushing a matching
     `vX.Y.Z` tag triggers `publish-crates.yml`.
   - That workflow verifies the tag equals the workspace version, verifies
     `DEFAULT_SDK_TAG == ./scripts/lynx-sdk-tag.sh --tag`, fetches the pinned
     static Linux SDK and host `lynx-cssc`, and only then runs/publishes the
     crates. It deliberately fails before the SDK pin is updated.

If a patch PR must be merged before its SDK release is ready, merge it first and
open a follow-up pin PR after the `main` build workflow publishes the tag.
Until that follow-up lands, the default SDK tag remains the previous release and
crate publication is blocked by the tag gate above.

See `docs/static-linking.md` for the static SDK layout, manifest validation,
cache/download details, and platform build notes.
