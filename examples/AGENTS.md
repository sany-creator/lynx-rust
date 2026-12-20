# Example Applications

- Give each standalone Rust demo or visual comparison its own workspace package
  at `examples/<name>/` with `Cargo.toml` and `src/main.rs`. Register it in
  the root `[workspace].members`, inherit workspace metadata and dependencies,
  and set `publish = false`.
- Keep small, related snippets in an existing collection when they fit its
  scope, such as `examples/dioxus-examples/`. Add a page to `lynx-explorer`
  when it belongs in the gallery. Keep standalone experiments and their CLI
  options in their own packages.
- Use the same public framework APIs available to applications. Put reusable
  framework changes in the [owning library](../crates/AGENTS.md).
- Document the `cargo run -p <package> -- [args]` command and platform
  requirements in the example README or the relevant section of both root
  READMEs. Verify the documented command; follow the [Linux GUI isolation
  rules](../docs/wayland-testing.md) for windowed checks.
