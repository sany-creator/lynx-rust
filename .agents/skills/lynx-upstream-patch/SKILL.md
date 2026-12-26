---
name: lynx-upstream-patch
description: >-
  Manage the Quilt-style LynxEngine patch series in `patches/lynx/` against `third_party/lynx`.
  Use when adding or editing a LynxEngine patch, rebuilding and pinning a prebuilt SDK release in
  `crates/lynx-host/build.rs`, submitting a patch upstream to `lynx-family/lynx`, or bumping the
  `third_party/lynx` submodule and dropping/rebasing patches.
---

# Lynx Upstream Patch Workflow

All native changes to `third_party/lynx` live as ordered, single-concern patches listed in `patches/lynx/series` (one feature or fix per file, numbered `0001-...`, `0002-...`, etc.). Treat `patches/lynx/series` as the source of truth for the current patch list and numbering.

Pick the branch that matches the task:

1. **Add or edit a patch** — create a new numbered patch or update an existing one.
2. **Verify, publish SDK & pin checksums** — build locally or via CI, then update `crates/lynx-host/build.rs`.
3. **Submit a patch upstream** — turn a single `.patch` into a clean PR against `lynx-family/lynx`.
4. **Bump `third_party/lynx`** — advance the submodule, drop upstream-merged patches, and rebase the rest.

---

## Branch 1: Add or edit a patch

### 1. Prepare a clean patch stack in `third_party/lynx`

Start from the pinned upstream commit and apply the existing series as real commits so `git format-patch` preserves clean commit metadata without touching untracked `habitat` dependencies (never run `git add -A` inside `third_party/lynx`):

```bash
git -C third_party/lynx reset --hard HEAD
base_sha="$(git -C third_party/lynx rev-parse HEAD)"
while IFS= read -r patch; do
  [[ -z "$patch" || "$patch" == \#* ]] && continue
  git -C third_party/lynx apply --index "../../patches/lynx/$patch"
  git -C third_party/lynx -c user.name="$(git config user.name)" -c user.email="$(git config user.email)" commit -m "${patch%.patch}"
done < patches/lynx/series
```

### 2. Implement and commit a single concern

- **New feature or fix**: make edits in `third_party/lynx`, stage them, and commit on top of the stack with a clear upstream-style subject and body (explain *why*, not test logs). Keep unrelated fixes out of existing patches.
- **Edit an existing patch**: use `git -C third_party/lynx rebase -i "$base_sha"` (or amend the target commit) so only that patch changes.
- **Header sync**: if `third_party/lynx/core/public/lynx_renderer.h` changes, copy it to `include/lynx_renderer.h` and verify `cmp -s third_party/lynx/core/public/lynx_renderer.h include/lynx_renderer.h`.

### 3. Export patch(es) and update `patches/lynx/series`

- For a **new patch** on top of the stack, pick the next sequence number from `patches/lynx/series` (e.g. `0009`):
  ```bash
  git -C third_party/lynx format-patch -1 --start-number=<N> --no-signature -o ../../patches/lynx HEAD
  ```
  Append the generated filename to `patches/lynx/series`.
- For **re-exporting an edited stack**, export the affected commit(s) and keep filenames in `patches/lynx/series` aligned.

### 4. Restore `third_party/lynx` and dry-run verify

Reset the submodule back to the pinned commit before committing to the main repository (never leave a dirty `third_party/lynx` or commit its working tree). Because step 1 applied patches as commits via `git am`, `reset --hard` removes both edits and patch-created files while keeping untracked `habitat` dependencies intact:

```bash
git -C third_party/lynx reset --hard "$base_sha"
```

(If patches were previously applied without committing—for example by `scripts/build-lynx-sdk.sh`—also remove any leftover patch-created untracked directories such as `third_party/lynx/tools/lynx-cssc` without wiping `third_party/` habitat deps.)

Verify the entire `patches/lynx/series` applies cleanly in order from scratch, then restore `$base_sha` (applying with `--index` ensures later patches can modify files created by earlier patches, and `reset --hard` removes all patch-created files cleanly while keeping untracked `habitat` dependencies intact):

```bash
while IFS= read -r p; do
  [[ -z "$p" || "$p" == \#* ]] && continue
  git -C third_party/lynx apply --index "../../patches/lynx/$p"
done < patches/lynx/series
git -C third_party/lynx reset --hard "$base_sha"
```

Check `git status -sb` in the main repo: only `patches/lynx/...` (and `include/lynx_renderer.h` if changed) should be modified.

**Done when**: the new/updated `.patch` is listed in `patches/lynx/series`, dry-run apply succeeds on a clean `third_party/lynx`, and `third_party/lynx` is reset to `$base_sha`.

---

## Branch 2: Verify, publish SDK & pin checksums

Modifying `patches/lynx/**` or `third_party/lynx` changes the content-addressed SDK tag computed by `scripts/lynx-sdk-tag.sh`.

### 1. Local verification (when testing before pushing)

Build the target platform locally (automatically applies `patches/lynx/series` and stages `.deps/lynx-sdk/current/`):

```bash
./scripts/build-lynx-sdk.sh --platform macos --skip-sync
```

Run the affected example or test against the staged SDK, then reset `third_party/lynx` back to the pinned commit (`git -C third_party/lynx reset --hard HEAD`) before committing.

### 2. Publish prebuilt SDK via GitHub Actions

1. Commit and push the `patches/lynx/` changes to `main`.
2. `.github/workflows/build-lynx-sdk.yml` triggers automatically on pushes touching `patches/lynx/**`, `third_party/lynx`, or `scripts/build-lynx-sdk.sh` (or trigger manually via `gh workflow run build-lynx-sdk.yml`).
3. Confirm the expected tag with `./scripts/lynx-sdk-tag.sh` and wait for the workflow run to finish publishing the GitHub Release for that tag.

### 3. Pin the new tag and SHA-256 checksums

Fetch the release asset checksums from the published release (e.g. `gh release view <TAG> --json assets` or download and run `shasum -a 256`), then update `crates/lynx-host/build.rs`:

- `DEFAULT_SDK_TAG`
- `MACOS_ARM64_SHA256`
- `LINUX_X86_64_SHA256`

Validate by running `cargo check -p lynx-host` (with no local `LYNX_DYLIB_PATH` override if testing auto-fetch) and commit the `crates/lynx-host/build.rs` update.

**Done when**: the GitHub Release for `./scripts/lynx-sdk-tag.sh` contains the rebuilt platform archives, `crates/lynx-build-support/src/sdk.rs` pins the matching tag and SHA-256s, and `cargo check --workspace` passes.

---

## Branch 3: Submit a patch upstream to `lynx-family/lynx`

Each file in `patches/lynx/series` maps to one upstream PR.

1. In a clean clone or worktree of `lynx-family/lynx` (or a branch from `origin/develop` / `origin/main` matching upstream's default branch), apply the target patch:
   ```bash
   git am --3way /path/to/lynx-rust/patches/lynx/<NNNN-name>.patch
   ```
   If the patch depends on an earlier unmerged patch in `series`, apply prerequisites first or split the dependency clearly in the PR description.
2. Run upstream's relevant unit test or build target for the touched component.
3. Push the branch to your fork and open a PR against `lynx-family/lynx` (English title and body, scoped to that single change).

**Done when**: the branch applies cleanly on upstream HEAD with a single focused commit and the upstream PR is opened.

---

## Branch 4: Bump `third_party/lynx` submodule

When advancing `third_party/lynx` to a newer upstream commit (especially after one or more patches land upstream):

1. Fetch and checkout the target upstream commit in `third_party/lynx`:
   ```bash
   git -C third_party/lynx fetch origin
   git -C third_party/lynx checkout <NEW_UPSTREAM_SHA>
   ```
2. For each patch in `patches/lynx/series`:
   - If the change is **already merged upstream**, delete the `.patch` file and remove it from `patches/lynx/series`.
   - Otherwise, apply it with `git -C third_party/lynx am --3way "../../patches/lynx/$patch"`, resolve any conflicts, and re-export the updated `.patch` file.
3. Keep `include/lynx_renderer.h` in sync with `third_party/lynx/core/public/lynx_renderer.h`.
4. Reset `third_party/lynx` back to `<NEW_UPSTREAM_SHA>` (`git -C third_party/lynx reset --hard <NEW_UPSTREAM_SHA>`), verify dry-run apply of the full updated `series`, and commit the submodule pointer + `patches/lynx/` updates together.
5. Follow **Branch 2** to rebuild/publish the prebuilt SDK for the new tag and update `crates/lynx-host/build.rs`.

**Done when**: `third_party/lynx` points to `<NEW_UPSTREAM_SHA>`, merged patches are removed, all remaining patches apply cleanly on `<NEW_UPSTREAM_SHA>`, and the prebuilt SDK + `crates/lynx-host/build.rs` are updated to the new tag.
