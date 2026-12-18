# Repository Guidelines (`lynx-rust`)

## Crate Architecture & Boundaries

Keep the three layers strictly separated:

1. **Core Rendering Protocol**: `crates/lynx-renderer-sys` -> `crates/lynx-renderer`
   - 20 framework-agnostic rendering primitives, `Handler`, and `Mountable`.
   - Zero OS/windowing dependencies and zero UI framework dependencies.
   - `crates/lynx-dom` is the framework-agnostic DOM bridge (HTML tag/event/UA mappings + consolidated `NodeState` bookkeeping); it depends only on `lynx-renderer` and is shared by page runtimes.
2. **Platform Container Layer**: `crates/lynx-host`
   - Imperative OS window / `Activity` / `Dialog` / `Sheet` + `LynxView` lifecycle primitives (`HostApp`, `WindowHandle`, `Host`, `HostCapabilities`, injectable `HostBackend`); desktop backends are AppKit on macOS and `winit` + `softbuffer` on Linux/Windows.
   - Must stay framework-agnostic: do **not** add UI framework dependencies (such as `lynx-dioxus` or `yew`) back into `lynx-host`.
3. **Page Runtime Layer** (peer `impl Mountable` crates):
   - `crates/lynx-dioxus` — static Dioxus 0.7 pages (depends on `lynx-dom` and, on non-`wasm32` targets, `lynx-host` to expose `launch` / `launch_with_config`).
   - `crates/lynx-wasm` — dynamic Wasm pages executed via embedded WAMR Fast-Interp (host verifies the guest `lynx_wasm_abi_version()` handshake: same major accepted across minor versions, cross-major rejected; keep changes within a major backward compatible).
4. **Build Support**: `crates/lynx-build-support` centralizes native artifact download/checksum (in-process SHA-256 so Windows works without shell tools), cache discovery, offline policy, and WAMR cache helpers used by build scripts. `scripts/check-architecture.sh` enforces layer boundaries in CI. The workspace-local `xtask` crate (aliased in `.cargo/config.toml`) provides `cargo package-macos` / `cargo xtask package-macos` to assemble a self-contained signed macOS `.app` bundle.

## LynxEngine Patch Series (`patches/lynx/`)

All changes to `third_party/lynx` are maintained as an ordered Quilt-style patch series in `patches/lynx/series` so each change can be upstreamed independently:

- **One feature or fix per patch**: Add a new sequentially numbered `.patch` file (`0005-...`, `0006-...`, etc.) and append it to `patches/lynx/series`. Do **not** fold unrelated fixes or features into existing patches (`0001`–`0004`).
- **Keep patches upstreamable**: Generate patches as clean `git format-patch` / unified diffs scoped to a single concern (e.g., a standalone bugfix, a build flag, or an embedder API) so each file maps cleanly to one upstream PR.
- **Drop merged patches on submodule bumps**: When an upstream PR lands and `third_party/lynx` is updated past that commit, delete the corresponding `.patch` file and remove it from `patches/lynx/series`.
- **Prebuilt SDK rebuilds**: `scripts/lynx-sdk-tag.sh` hashes `third_party/lynx` HEAD together with `patches/lynx/series` and all listed patches. Modifying any patch requires rebuilding and publishing the prebuilt SDK via `.github/workflows/build-lynx-sdk.yml` and updating the pinned tag/checksum in `crates/lynx-host/build.rs`.

## Documentation & Release Conventions

- In user-facing READMEs, refer to the underlying engine as **LynxEngine** rather than "C++".
- Run Linux GUI checks in an isolated background Wayland session using available tools. Never open test windows on the user's desktop or download or install tools automatically. If isolation is unavailable, skip the GUI check and report it. See [Wayland testing](docs/wayland-testing.md).
- Workspace crate versions are managed centrally in root `Cargo.toml` (`[workspace.package].version` and `[workspace.dependencies]`). Pushing a matching `vX.Y.Z` tag triggers `.github/workflows/publish-crates.yml` to publish all 9 library crates to crates.io.
- Never commit local-only files (`.vscode/`, `.deps/`, or dirty working state inside `third_party/lynx`).
