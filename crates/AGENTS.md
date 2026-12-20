# Framework Libraries

Follow the [workspace dependency boundaries](../AGENTS.md#crate-architecture--boundaries).
Keep reusable behavior and its automated tests with the library that owns it.

Place runnable demos and manual comparison programs in [the top-level examples
directory](../examples/AGENTS.md). Do not add `crates/<library>/examples/`
or `[[example]]` targets to a framework crate for these programs.

When a feature spans both areas, keep the mechanism in the library and the
scenario in the example. For instance, `lynx-host` owns per-window frame
scheduling; `examples/frame-rate/` chooses the rates and draws the animation.
