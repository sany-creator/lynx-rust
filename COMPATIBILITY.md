# Compatibility and support status

`lynx-rust` is an experimental preview. This page records the exact source
revisions, native targets, and evidence behind the current support claim.

## Matrix

| Component | Revision or target | Evidence |
| --- | --- | --- |
| LynxEngine | `fb3beae2f0d2f7e536b686fb551f1d4723d14eef` | Pinned gitlink, full `patches/lynx/series`, public-header byte comparison, native renderer tests, `scripts/check-architecture.sh` |
| Dioxus | `0.7.10` | Real `VirtualDom` and `WriteMutations` adapter, renderer/macro integration tests |
| Rust | `1.88` MSRV, `1.97.1` pinned toolchain | `rust-version` workspace metadata; `cargo +1.88.0 check --workspace --all-targets`, pinned-toolchain check/test/Clippy |
| Native renderer ABI | `LynxNativeRendererApiV1`, version 1 | Size/version/function validation, opaque handles, callbacks, timers, compiled stylesheet import |
| Wasm guest ABI | `lynx_wasm_abi_version()` major 1 | Packed `major.minor` handshake; cross-major guests are rejected before any guest entry point |
| Compiled CSS | Pinned Lynx native CSS profile | `lynx-cssc` compiles a `ruleList`; `scripts/test-lynx-cssc.sh` covers compile/import/selector matching when a compiler is available |
| Android app | API 24+, `arm64-v8a` | Native `LynxView` host through `com.lynx.host.LynxHostRuntime`; prebuilt Maven artifact |

## Runtime contract

- The C ABI exposes 20 orthogonal primitives plus the versioned
  `"lynx.element_query"` extension. Elements use LynxEngine's native `SignId`;
  there is no shadow DOM and no serialized command batch.
- Nodes, listeners, callbacks, and native handles are nonzero opaque IDs scoped
  by their owning backend and host objects.
- `create_renderer`, `destroy_renderer`, and `post` are thread-safe. All other
  rendering calls run on the host's TASM thread; wrong-thread and reentrant
  calls return `WRONG_THREAD` / `REENTRANT`.
- Rust callbacks are wrapped in `catch_unwind`; a panic is contained and poisons
  the renderer instead of unwinding into C++.
- Host application is ordered and does not promise rollback after a partial
  native failure; such a failure poisons the session.
- Normal destroy removes framework state and then releases the native renderer.
  Abandon skips application teardown and exists only for emergency cleanup.
- Android registration rejects a host with an active BTS runtime, MTS context,
  or template lifecycle.

## Android artifacts

The stock and native products are separate at the same pinned revision:

| Maven coordinate | Shared library | Contract |
| --- | --- | --- |
| `org.lynxsdk.lynx:lynx:0.0.1-fb3beae2` | `liblynx.so` | Preserved stock JavaScript/template product |
| `org.lynxsdk.lynx:lynx-native-renderer:0.0.1-fb3beae2` | `liblynx_native_renderer.so` | Opt-in native renderer product used by `examples/android` |

The native product excludes the stock JavaScript runtime, Quick/PrimJS, NAPI,
V8, LynxJSSDK, and a standalone Wasm runtime. The example APK packages the
native renderer and the Rust bridge library (including the embedded pure-Rust
`wasmi` runtime). `examples/android` is `arm64-v8a` only.

## Platform artifacts

| Target | Prebuilt SDK contents |
| --- | --- |
| macOS `arm64` | `libLynx.a` (+ bundled `libc++.a`), `icudtl.dat`, `manifest.json`, `host-macos-arm64/lynx-cssc` |
| macOS `x86_64` | `libLynx.a` (+ bundled `libc++.a`), `icudtl.dat`, `manifest.json`, `host-macos-x86_64/lynx-cssc` |
| Linux `x86_64` | `libLynx.a`, `icudtl.dat`, `manifest.json`, `host-linux-x86_64/lynx-cssc` |
| Linux `arm64` | `libLynx.a`, `icudtl.dat`, `manifest.json`, `host-linux-arm64/lynx-cssc` |
| Windows `x86_64` | `Lynx.lib`, `icudtl.dat`, `manifest.json`, `host-windows-x64/lynx-cssc.exe` |
| Android `arm64-v8a` | Maven `lynx-native-renderer` AAR |

Prebuilt desktop artifacts are static-only for new SDK tags; legacy dynamic
desktop archives remain in older releases. Windows ARM64 and other Android ABIs
require a local engine build; the scripts in this repository assemble the six
listed targets. `lynx-host` requires a matching static SDK (or explicit
`LYNX_STATIC_LIB`) and fails build resolution when it is missing.

## Limits

No claim is made for other Lynx or Dioxus revisions; Windows ARM64 or other
Android ABIs; iOS, Harmony, or web; accessibility; performance; asynchronous
Dioxus scheduling; or production use. See
[Known Limitations & Integration Gaps](docs/limitations.md) for the current
integration gaps.

Engine-facing tests in CI use the in-memory `MockHost` with a real static SDK
built or restored by the verify workflow. Physical-device runs, headless
screenshot checks, and the CSS compiler smoke test remain manual/platform-runner steps; no CI job currently covers them.

A Lynx pin change requires rebasing `patches/lynx/series` and rerunning patch,
header, host, Android, and device verification.
