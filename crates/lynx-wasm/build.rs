use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use lynx_build_support::{cache_dir, offline};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    for var in [
        "LYNX_WAMR_LIB_DIR",
        "LYNX_WAMR_CACHE_DIR",
        "LYNX_WAMR_SOURCE_KEY",
        "LYNX_CACHE_DIR",
        "LYNX_OFFLINE",
        "CARGO_NET_OFFLINE",
    ] {
        println!("cargo:rerun-if-env-changed={var}");
    }

    if env::var_os("DOCS_RS").is_some() {
        return;
    }

    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let lib_file_name = if target_os == "windows" {
        "iwasm.lib"
    } else {
        "libiwasm.a"
    };

    // Explicit prebuilt WAMR library takes precedence and works completely offline.
    if let Some(lib_dir) = env::var_os("LYNX_WAMR_LIB_DIR").filter(|v| !v.is_empty()) {
        let lib_dir = PathBuf::from(lib_dir);
        if !lib_dir.join(lib_file_name).is_file() {
            panic!(
                "LYNX_WAMR_LIB_DIR={} does not contain {}",
                lib_dir.display(),
                lib_file_name
            );
        }
        link_wamr(&lib_dir, &target_os);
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
             run `git submodule update --init --depth 1 third_party/wasm-micro-runtime`, \
             set LYNX_WAMR_LIB_DIR to a prebuilt libiwasm.a directory, or build online once",
            vendor_wamr.display(),
            submodule_wamr.display()
        );
    };

    println!(
        "cargo:rerun-if-changed={}",
        wamr_dir.join("CMakeLists.txt").display()
    );

    let cache_key = wamr_cache_key(&wamr_dir, &target_os, &target_arch);
    let cache_root = env::var_os("LYNX_WAMR_CACHE_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| cache_dir(&manifest_dir).join("wamr"));
    let cache_slot = cache_root.join(&cache_key);
    let cached_lib = cache_slot.join(lib_file_name);
    if cached_lib.is_file() {
        println!(
            "cargo:warning=Using cached WAMR static library at {}",
            cached_lib.display()
        );
        link_wamr(&cache_slot, &target_os);
        return;
    }

    if offline() {
        panic!(
            "LYNX_OFFLINE is set and no cached WAMR library exists for {cache_key} at {}; \
             populate the cache online once, set LYNX_WAMR_CACHE_DIR, or set LYNX_WAMR_LIB_DIR \
             to a prebuilt libiwasm.a directory",
            cached_lib.display()
        );
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR is set"));
    let build_dir = out_dir.join("wamr-build");

    let wamr_target = match target_arch.as_str() {
        "aarch64" => "AARCH64",
        "x86_64" => "X86_64",
        "arm" => "ARM",
        "x86" => "X86_32",
        "riscv64" => "RISCV64",
        other => panic!("unsupported target arch for WAMR: {other}"),
    };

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

    let status = configure.status().unwrap_or_else(|err| {
        panic!(
            "failed to execute `cmake` to configure WAMR ({err}); install cmake or set \
             LYNX_WAMR_LIB_DIR to a prebuilt libiwasm.a directory"
        )
    });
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

    let built_lib = build_dir.join(lib_file_name);
    if built_lib.is_file() {
        persist_cache(&built_lib, &cache_slot, &cached_lib);
    }
    link_wamr(&build_dir, &target_os);
}

fn link_wamr(lib_dir: &Path, target_os: &str) {
    println!("cargo:rustc-link-search=native={}", lib_dir.display());
    println!("cargo:rustc-link-lib=static=iwasm");
    if target_os == "linux" {
        println!("cargo:rustc-link-lib=m");
        println!("cargo:rustc-link-lib=dl");
        println!("cargo:rustc-link-lib=pthread");
    }
}

fn wamr_cache_key(wamr_dir: &Path, target_os: &str, target_arch: &str) -> String {
    // `crates/lynx-wasm/vendor/wamr` is a directory of symlinks into the real WAMR checkout,
    // so resolve `CMakeLists.txt` before asking git for the submodule revision.
    let git_dir = wamr_dir
        .join("CMakeLists.txt")
        .canonicalize()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| wamr_dir.to_path_buf());
    let source = env::var("LYNX_WAMR_SOURCE_KEY")
        .ok()
        .filter(|value| !value.is_empty())
        .or_else(|| {
            Command::new("git")
                .current_dir(&git_dir)
                .args(["rev-parse", "HEAD"])
                .output()
                .ok()
                .filter(|out| out.status.success())
                .and_then(|out| String::from_utf8(out.stdout).ok())
                .map(|sha| sha.trim().to_owned())
                .filter(|sha| sha.len() == 40 && sha.chars().all(|c| c.is_ascii_hexdigit()))
        })
        .unwrap_or_else(|| "unknown".to_owned());
    let sanitized: String = source
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    format!("wamr-{sanitized}-{target_os}-{target_arch}-fastinterp-v1")
}

fn persist_cache(built_lib: &Path, cache_slot: &Path, cached_lib: &Path) {
    if let Err(err) = fs::create_dir_all(cache_slot) {
        println!("cargo:warning=Failed to create WAMR cache dir: {err}");
        return;
    }
    let tmp = cache_slot.join(format!("libiwasm.a.tmp.{}", std::process::id()));
    let result = fs::copy(built_lib, &tmp).and_then(|_| fs::rename(&tmp, cached_lib));
    if let Err(err) = result {
        let _ = fs::remove_file(&tmp);
        println!("cargo:warning=Failed to populate WAMR cache: {err}");
    }
}
