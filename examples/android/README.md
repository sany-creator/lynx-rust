# Android Example (`arm64-v8a`)

Standalone Android demo APK hosting both static Dioxus apps (`lynx-dioxus-calculator`, `lynx-window-modal-demo`) and dynamic WAMR `.wasm` modules through `lynx-host` and `lynx-android-bridge`.

## Prerequisites

- JDK 11
- Android SDK platform 33 & Build-Tools `33.0.1`
- Android NDK r23+ (`25.2.9519653` recommended; set `ANDROID_NDK_HOME` or install under `$ANDROID_HOME/ndk/`)
- CMake 3.22+
- Rust targets:
  ```bash
  rustup target add wasm32-unknown-unknown aarch64-linux-android
  ```
- Lightweight WAMR submodule (no need to initialize `third_party/lynx`):
  ```bash
  git submodule update --init --depth 1 third_party/wasm-micro-runtime
  ```

## Build APK

```bash
cd examples/android
./gradlew :app:assembleDebug
```

Gradle automatically:
1. Fetches the matching prebuilt Android Lynx SDK from GitHub Releases into `.deps/lynx-sdk/current/android/` (set `LYNX_SDK_NO_AUTO_FETCH=1` to disable).
2. Builds `lynx-dioxus-calculator` (`wasm32-unknown-unknown`) and `lynx-android-bridge` (`aarch64-linux-android`), auto-configuring `CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER` from the detected NDK.
3. Stages `liblynx_android_bridge.so`, Lynx/PrimJS `.so` libraries, and `calculator.wasm` into `target/android-build/app/outputs/apk/debug/app-debug.apk`.

### Skipping Automatic Cargo Builds

If you already built the Rust artifacts manually, skip the Gradle Cargo step with either:

```bash
./gradlew :app:assembleDebug -PskipCargoBuild=true
# or
LYNX_SKIP_CARGO_BUILD=1 ./gradlew :app:assembleDebug
```

### Optional `local.properties`

```properties
sdk.dir=/path/to/Android/sdk
ndk.dir=/path/to/Android/sdk/ndk/25.2.9519653
cargo.path=/absolute/path/to/cargo
```
