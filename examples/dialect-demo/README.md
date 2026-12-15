# Dialect UI × lynx-rust

Native [Dialect UI](https://github.com/ykai55/dialect-ui) showcase running on LynxEngine.

Synced with upstream `ykai55/dialect-ui` at `93fc48e` (`@dialect-ui/core` `0.1.3`):

- `themes/tokens.css` and all 6 platform theme files are byte-identical to upstream
- `themes/components.css`, `themes/window.css` and `themes/corridor.css` are adapted for
  LynxEngine (no `:is/:has`, pseudo-elements, native range inputs, or webkit scrollbars)
- Added Rust components: `DialectSelect`, `DialectSlider`, `DialectTooltipButton`,
  `DialectWindow`, and real `<input>` support in `DialectTextField`

## Run

```sh
# Default: 回忆走廊 (corridor) page with all 6 desktop eras
cargo run -p lynx-dialect-demo

# Legacy single-theme gallery mode
cargo run -p lynx-dialect-demo -- gallery
```

The corridor page has a HUD for stepping through Windows XP / 10 / 11, macOS 15 / 26,
GNOME 48 and toggling light/dark mode. Each room shows a live specimen window with the
latest Dialect controls (buttons, tooltip, text field, checkbox/radio/switch, select,
slider, segmented, tabs, progress).

Rooms are laid out vertically in a native `<scroll-view>` (each room is 708px tall).
HUD navigation calls `MountedData::scroll()` (`scrollTo`) to move the scroll view, and
the scroll position remains the single source of truth: `onscroll` updates the HUD for
both user gestures and programmatic scrolls. Programmatic `scrollTo` emits the native
`scroll` event synchronously inside the invoke task; `lynx-renderer` queues and delivers
such re-entrant events once the outer callback returns.

## Styles / prebuilt CSS fallback

`build.rs` combines the theme variable tables, `components.css`, `window.css` and
`corridor.css`, then compiles them with `lynx-cssc`. `lynx-css-build` resolves the
prebuilt host compiler from `.deps/lynx-sdk/current/host-<os>-<arch>/lynx-cssc`
(fetched with the SDK by `scripts/fetch-lynx-sdk.sh`) or from an explicit `LYNX_CSSC`
or local `third_party/lynx/out/.../lynx-cssc` build. Without a compiler it falls back
to the checked-in `themes/dialect.lynx.css`, so update that fallback after changing any
CSS:

```sh
cargo build -p lynx-dialect-demo
# or override the compiler explicitly:
LYNX_CSSC=/path/to/third_party/lynx/out/clay_macos/lynx-cssc \
  cargo build -p lynx-dialect-demo
cp target/debug/build/lynx-dialect-demo-*/out/dialect.lynx.css \
  examples/dialect-demo/themes/dialect.lynx.css
```

## Snapshots (macOS)

```sh
DIALECT_SNAPSHOT_DIR=target/e2e/corridor \
  cargo run -p lynx-dialect-demo
```

This renders one headless corridor frame per era into the given directory.

## LynxEngine adaptations

- Select opens an in-flow `.menu` instead of a fixed-position popover.
- Slider is a custom track/fill/thumb with 10 click zones (Lynx has no native range input).
- Tooltip toggles on tap/click instead of hover-only.
- Window frames and the corridor shell avoid CSS attribute selectors, scroll snap,
  backdrop blur and keyframe animations.
- Each room sets `z-index: 0` so it is a native stacking context: LynxEngine hoists
  z-indexed nodes to the nearest native stacking context, and without this boundary the
  room stage, shell, and component z-index layers (for example Tabs) attach to the page
  root and stay pinned while the scroll-view scrolls.
- The specimen uses a compact two-column layout so all controls fit in the window;
  upstream's 8-item scrollable list is represented by 4 items.
