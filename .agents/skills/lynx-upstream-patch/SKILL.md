---
name: lynx-upstream-patch
description: >-
  Manage the per-repository Quilt-style upstream patch series under `patches/`
  (`patches/lynx/`, `patches/lynx-buildroot/`, `patches/skia/`,
  `patches/freetype2/`). Use when adding, editing, splitting, or merging an
  upstream patch, rebuilding and pinning a prebuilt SDK release in
  `crates/lynx-build-support/src/sdk.rs`, submitting a patch upstream, or
  bumping `third_party/lynx` and dropping/rebasing patches.
---

# Upstream Patch Workflow

Follow [`patches/AGENTS.md`](../../patches/AGENTS.md) for patch placement,
split/merge rules, numbering stability, commit formatting, and README status
tracking. Each upstream repository has its own patch directory whose `series`
file is the source of truth:

| Patch Directory | Target Checkout (`TARGET_REPO`) |
| --- | --- |
| `patches/lynx` | `third_party/lynx` |
| `patches/lynx-buildroot` | `third_party/lynx/build` |
| `patches/skia` | `third_party/lynx/third_party/skia` |
| `patches/freetype2` | `third_party/lynx/third_party/freetype2` |

Pick the branch that matches the task:

1. **Add, edit, split, or merge a patch** — update a repository's patch series cleanly.
2. **Verify, publish SDK & pin checksums** — build locally or via CI, then update `crates/lynx-build-support/src/sdk.rs`.
3. **Submit a patch upstream** — turn a single `.patch` into a clean PR against its upstream repository.
4. **Bump `third_party/lynx`** — advance the submodule, drop upstream-merged patches, and rebase the rest.

---

## Branch 1: Add, edit, split, or merge a patch

Set `PATCH_DIR` (e.g. `patches/lynx`) and `TARGET_REPO` (e.g. `third_party/lynx`)
from the table above.

### 1. Prepare a clean patch stack in `$TARGET_REPO`

Start from the pinned upstream commit and apply the existing series as real
commits so `git format-patch` preserves clean metadata without touching
untracked Habitat checkouts (never run `git add -A` inside `third_party/lynx`):

```bash
git -C "$TARGET_REPO" reset --hard HEAD
base_sha="$(git -C "$TARGET_REPO" rev-parse HEAD)"
while IFS= read -r patch; do
  [[ -z "$patch" || "$patch" == \#* ]] && continue
  git -C "$TARGET_REPO" apply --index "$PWD/$PATCH_DIR/$patch"
  git -C "$TARGET_REPO" -c user.name="$(git config user.name)" -c user.email="$(git config user.email)" commit -m "${patch%.patch}"
done < "$PATCH_DIR/series"
```

### 2. Implement, fold, or split along single-concern boundaries

- **New concern**: stage edits in `$TARGET_REPO` and commit on top of the stack
  with an English upstream-style `Subject:` and body explaining *what* and
  *why* (no test logs, no `Upstream-Status` trailers).
- **Follow-up to an unmerged patch** (editing files created by an earlier patch
  or completing a new GN arg/macro it introduced): amend/squash into that
  earlier commit via `git -C "$TARGET_REPO" rebase -i "$base_sha"` instead of
  appending a fixup patch.
- **Header sync**: if `third_party/lynx/core/public/lynx_renderer.h` changes,
  copy it to `include/lynx_renderer.h` and verify
  `cmp -s third_party/lynx/core/public/lynx_renderer.h include/lynx_renderer.h`.

### 3. Export patch(es), update `series` and `README.md`

- **New patch**: pick the next unused 4-digit sequence number in `$PATCH_DIR/series`
  (do not renumber untouched existing patches):
  ```bash
  git -C "$TARGET_REPO" format-patch -1 --start-number=<N> --no-signature -o "$PWD/$PATCH_DIR" HEAD
  ```
  Append the filename to `$PATCH_DIR/series`.
- **Edited / split / folded patch**: export only the affected commit(s) using
  `--start-number=<N> --no-signature`, keeping untouched patch numbers intact
  (gaps are allowed). Remove deleted patch files and update `$PATCH_DIR/series`.
- Update the categorized summary & upstream-status table in `$PATCH_DIR/README.md`.

### 4. Restore `$TARGET_REPO` and dry-run verify

Reset `$TARGET_REPO` back to `$base_sha` before committing to the main repo:

```bash
git -C "$TARGET_REPO" reset --hard "$base_sha"
```

Verify the full `$PATCH_DIR/series` applies cleanly in order from scratch and
reverses cleanly, then restore `$base_sha`:

```bash
while IFS= read -r p; do
  [[ -z "$p" || "$p" == \#* ]] && continue
  git -C "$TARGET_REPO" apply --index "$PWD/$PATCH_DIR/$p"
done < "$PATCH_DIR/series"
git -C "$TARGET_REPO" reset --hard "$base_sha"
```

Check `git status -sb` in the main repo: `third_party/lynx` must be clean.

**Done when**: every updated/added `.patch` uses `git format-patch --no-signature`
with repo-relative paths, `$PATCH_DIR/series` and `$PATCH_DIR/README.md` are in
sync, dry-run apply passes on a clean `$TARGET_REPO`, and `$TARGET_REPO` is
reset to `$base_sha`.

---

## Branch 2: Verify, publish SDK & pin checksums

Modifying any file under `patches/` or `third_party/lynx` changes the
content-addressed SDK tag computed by `scripts/lynx-sdk-tag.sh`.

### 1. Local verification (when testing before pushing)

Build the target platform locally (automatically applies all patch series and
stages `.deps/lynx-sdk/<TAG>/`):

```bash
./scripts/build-lynx-sdk.sh --platform macos --skip-sync
```

Run the affected example or test against the staged SDK, then reset
`third_party/lynx` (and any patched Habitat checkouts) back to clean upstream
HEAD before committing.

### 2. Publish prebuilt SDK via GitHub Actions

1. Commit and push the `patches/` changes to `main`.
2. `.github/workflows/build-lynx-sdk.yml` triggers automatically on pushes
   touching `patches/**`, `third_party/lynx`, or `scripts/build-lynx-sdk.sh`
   (or trigger manually via `gh workflow run build-lynx-sdk.yml`).
3. Confirm the expected tag with `./scripts/lynx-sdk-tag.sh` and wait for the
   workflow run to finish publishing the GitHub Release for that tag.

### 3. Pin the new tag and SHA-256 checksums

Fetch the release asset checksums from the published release (e.g.
`gh release view <TAG> --json assets` or `SHA256SUMS.txt`), then update
`crates/lynx-build-support/src/sdk.rs`:

- `DEFAULT_SDK_TAG`
- Platform SDK and `lynx-cssc` SHA-256 constants

Validate with `cargo check --workspace` and commit the `sdk.rs` update.

**Done when**: the GitHub Release for `./scripts/lynx-sdk-tag.sh` contains the
rebuilt platform archives, `crates/lynx-build-support/src/sdk.rs` pins the
matching tag and SHA-256s, and `cargo check --workspace` passes.

---

## Branch 3: Submit a patch upstream

Each `.patch` file is repo-relative and maps to one upstream PR.

1. In a clean clone or worktree of the upstream repository (`lynx-family/lynx`,
   `lynx-family/buildroot`, `skia`, or `freetype2`), apply the target patch:
   ```bash
   git am --3way /path/to/lynx-rust/<PATCH_DIR>/<NNNN-name>.patch
   ```
   If the patch depends on an earlier unmerged patch in `series`, apply
   prerequisites first and note the dependency in the PR description.
2. Run upstream's relevant unit test or build target for the touched component.
3. Push the branch to your fork and open an upstream PR (English title and body,
   scoped to that single change).
4. Record `Submitted (<PR URL>)` in `$PATCH_DIR/README.md`.

**Done when**: the branch applies cleanly on upstream HEAD with a single focused
commit, the upstream PR is opened, and `$PATCH_DIR/README.md` records the URL.

---

## Branch 4: Bump `third_party/lynx` submodule

When advancing `third_party/lynx` to a newer upstream commit (especially after
one or more patches land upstream):

1. Fetch and checkout the target upstream commit in `third_party/lynx`:
   ```bash
   git -C third_party/lynx fetch origin
   git -C third_party/lynx checkout <NEW_UPSTREAM_SHA>
   ```
2. For each patch in `patches/lynx/series` (and, after `hab sync`, each Habitat
   patch series whose pinned revision moved):
   - If the change is **already merged upstream**, delete the `.patch` file,
     remove it from `series`, and drop it from `README.md` (do **not** renumber
     remaining patches).
   - Otherwise, apply it with `git -C "$TARGET_REPO" am --3way`, resolve any
     conflicts, and re-export the updated `.patch` file keeping its existing
     number.
3. Keep `include/lynx_renderer.h` in sync with
   `third_party/lynx/core/public/lynx_renderer.h`.
4. Reset `third_party/lynx` (and Habitat checkouts) back to clean upstream
   commits, verify dry-run apply of every updated `series`, and commit the
   submodule pointer + `patches/` updates together.
5. Follow **Branch 2** to rebuild/publish the prebuilt SDK for the new tag and
   update `crates/lynx-build-support/src/sdk.rs`.

**Done when**: `third_party/lynx` points to `<NEW_UPSTREAM_SHA>`, merged patches
are removed without renumbering survivors, all remaining series apply cleanly,
and the prebuilt SDK + `crates/lynx-build-support/src/sdk.rs` are updated.
