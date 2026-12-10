use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    if env::var_os("DOCS_RS").is_some() {
        return;
    }

    let manifest_dir =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is set"));
    let vendor_wamr = manifest_dir.join("vendor/wamr");
    let submodule_wamr = manifest_dir.join("../../third_party/wasm-micro-runtime");
    let wamr_dir = if vendor_wamr.join("CMakeLists.txt").is_file() {
        vendor_wamr.canonicalize().expect("vendor/wamr is readable")
    } else if submodule_wamr.join("CMakeLists.txt").is_file() {
        submodule_wamr
            .canonicalize()
            .expect("third_party/wasm-micro-runtime is readable")
    } else {
        panic!(
            "WAMR sources (CMakeLists.txt) not found in {} or {}; \
             run `git submodule update --init --depth 1 third_party/wasm-micro-runtime`",
            vendor_wamr.display(),
            submodule_wamr.display()
        );
    };

    println!(
        "cargo:rerun-if-changed={}",
        wamr_dir.join("CMakeLists.txt").display()
    );

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR is set"));
    let build_dir = out_dir.join("wamr-build");

    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let wamr_target = match target_arch.as_str() {
        "aarch64" => "AARCH64",
        "x86_64" => "X86_64",
        "arm" => "ARM",
        "x86" => "X86_32",
        "riscv64" => "RISCV64",
        other => panic!("unsupported target arch for WAMR: {other}"),
    };

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let wamr_platform = match target_os.as_str() {
        "macos" | "ios" => "darwin",
        "linux" => "linux",
        "android" => "android",
        "windows" => "windows",
        other => panic!("unsupported target os for WAMR: {other}"),
    };

    let mut configure = Command::new("cmake");
    configure
        .arg("-S")
        .arg(&wamr_dir)
        .arg("-B")
        .arg(&build_dir)
        .arg("-DBUILD_SHARED_LIBS=OFF")
        .arg("-DCMAKE_BUILD_TYPE=Release");

    if target_os == "android" {
        let ndk_root = env::var("ANDROID_NDK_HOME")
            .or_else(|_| env::var("ANDROID_NDK_ROOT"))
            .expect(
                "ANDROID_NDK_HOME or ANDROID_NDK_ROOT must be set for Android builds \
                 (NDK r23+ / 25.2.9519653 recommended)",
            );
        let toolchain = PathBuf::from(&ndk_root).join("build/cmake/android.toolchain.cmake");
        assert!(
            toolchain.is_file(),
            "Android NDK toolchain not found at {} (check ANDROID_NDK_HOME / ANDROID_NDK_ROOT; NDK r23+ required)",
            toolchain.display()
        );
        let abi = match target_arch.as_str() {
            "aarch64" => "arm64-v8a",
            "arm" => "armeabi-v7a",
            "x86_64" => "x86_64",
            "x86" => "x86",
            other => panic!("unsupported Android arch: {other}"),
        };
        configure
            .arg(format!("-DCMAKE_TOOLCHAIN_FILE={}", toolchain.display()))
            .arg(format!("-DANDROID_ABI={abi}"))
            .arg("-DANDROID_PLATFORM=android-24");
    }

    configure
        .arg(format!("-DWAMR_BUILD_PLATFORM={wamr_platform}"))
        .arg(format!("-DWAMR_BUILD_TARGET={wamr_target}"))
        .arg("-DWAMR_BUILD_INTERP=1")
        .arg("-DWAMR_BUILD_FAST_INTERP=1")
        .arg("-DWAMR_BUILD_AOT=0")
        .arg("-DWAMR_BUILD_JIT=0")
        .arg("-DWAMR_BUILD_FAST_JIT=0")
        .arg("-DWAMR_BUILD_LIBC_BUILTIN=1")
        .arg("-DWAMR_BUILD_LIBC_WASI=1")
        .arg("-DWAMR_BUILD_REF_TYPES=1")
        .arg("-DWAMR_BUILD_SIMD=1")
        .arg("-DWAMR_BUILD_MULTI_MODULE=0")
        .arg("-DWAMR_BUILD_LIB_PTHREAD=0")
        .arg("-DWAMR_BUILD_LIB_WASI_THREADS=0")
        .arg("-DWAMR_DISABLE_HW_BOUND_CHECK=1");

    let status = configure
        .status()
        .expect("failed to execute `cmake` to configure WAMR");
    assert!(status.success(), "cmake configure for WAMR failed");

    let jobs = std::thread::available_parallelism()
        .map(|n| n.get().to_string())
        .unwrap_or_else(|_| "4".to_owned());

    let status = Command::new("cmake")
        .arg("--build")
        .arg(&build_dir)
        .arg("--target")
        .arg("vmlib")
        .arg("--parallel")
        .arg(&jobs)
        .status()
        .expect("failed to execute `cmake --build` for WAMR");
    assert!(status.success(), "cmake build for WAMR failed");

    println!("cargo:rustc-link-search=native={}", build_dir.display());
    println!("cargo:rustc-link-lib=static=iwasm");
    if target_os == "linux" {
        println!("cargo:rustc-link-lib=m");
        println!("cargo:rustc-link-lib=dl");
        println!("cargo:rustc-link-lib=pthread");
    }
}
