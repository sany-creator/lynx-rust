use std::env;
use std::path::PathBuf;

use lynx_build_support::is_truthy_env;
use lynx_build_support::sdk::{FetchOptions, emit_sdk_env_directives, ensure_desktop_runtime};
use lynx_build_support::workspace_root;

fn main() {
    emit_sdk_env_directives();
    println!("cargo:rerun-if-env-changed=LYNX_STATIC_LIB");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if !matches!(target_os.as_str(), "macos" | "linux" | "windows") {
        return;
    }
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_default());

    if env::var_os("CARGO_FEATURE_STATIC_LINK").is_some() {
        if let Err(err) = configure_static_runtime(&manifest_dir, &target_os, &target_arch) {
            panic!("failed to configure static LynxEngine runtime: {err}");
        }
        return;
    }

    // `libLynx` is loaded dynamically via `dlopen` at runtime, so CI check/test jobs that run
    // against `MockHost` do not need to download the desktop runtime archive.
    let opts = FetchOptions {
        allow_download: !is_truthy_env("CI"),
    };

    match ensure_desktop_runtime(&manifest_dir, &target_os, &target_arch, opts) {
        Ok(paths) => {
            if paths.dylib.is_file() {
                println!("cargo:rerun-if-changed={}", paths.dylib.display());
                println!(
                    "cargo:rustc-env=LYNX_HOST_OUT_DYLIB={}",
                    paths.dylib.display()
                );
            }
            if let Some(icu) = paths.icu_data
                && icu.is_file()
            {
                println!("cargo:rustc-env=LYNX_HOST_OUT_ICU={}", icu.display());
            }
        }
        Err(err) => {
            if !is_truthy_env("CI") && env::var_os("DOCS_RS").is_none() {
                println!(
                    "cargo:warning=Could not resolve prebuilt {target_os}-{target_arch} Lynx SDK ({err}); set LYNX_DYLIB_PATH or LYNX_SDK_NO_AUTO_FETCH=1."
                );
            }
        }
    }
}

fn configure_static_runtime(
    manifest_dir: &std::path::Path,
    target_os: &str,
    target_arch: &str,
) -> Result<(), String> {
    let archive = static_library_path(manifest_dir, target_os, target_arch)?;
    println!("cargo:rerun-if-changed={}", archive.display());
    let parent = archive
        .parent()
        .ok_or_else(|| format!("{} has no parent directory", archive.display()))?;
    println!("cargo:rustc-link-search=native={}", parent.display());
    println!("cargo:rustc-link-lib=static=Lynx");

    match target_os {
        "macos" => {
            if let Some(root) = workspace_root(manifest_dir) {
                let llvm_lib = root.join("third_party/lynx/buildtools/llvm/lib");
                if llvm_lib.is_dir() {
                    println!("cargo:rustc-link-search=native={}", llvm_lib.display());
                }
            }
            println!("cargo:rustc-link-lib=c++");
            println!("cargo:rustc-link-lib=objc");
            for framework in [
                "Cocoa",
                "AppKit",
                "Foundation",
                "CoreFoundation",
                "CoreGraphics",
                "CoreText",
                "CoreServices",
                "CoreVideo",
                "ApplicationServices",
                "ImageIO",
                "IOSurface",
                "Metal",
                "QuartzCore",
                "Carbon",
            ] {
                println!("cargo:rustc-link-lib=framework={framework}");
            }
        }
        "linux" => {
            for lib in [
                "epoxy",
                "fontconfig",
                "freetype",
                "dl",
                "pthread",
                "m",
                "rt",
            ] {
                println!("cargo:rustc-link-lib={lib}");
            }
        }
        "windows" => {
            let cpp_runtime =
                env::var("LYNX_WINDOWS_CPP_RUNTIME").unwrap_or_else(|_| "msvcprt".to_string());
            for lib in [
                "user32", "gdi32", "dwmapi", "dxgi", "dxguid", "d3d9", "d3d11", "opengl32",
                "imm32", "ole32", "oleaut32", "shell32", "shlwapi", "advapi32", "ws2_32",
                "wininet", "winmm", "rpcrt4", "uuid", "version",
            ] {
                println!("cargo:rustc-link-lib={lib}");
            }
            println!("cargo:rustc-link-lib={cpp_runtime}");
        }
        other => return Err(format!("unsupported desktop static target `{other}`")),
    }

    // Prefer an `icudtl.dat` shipped next to the static archive (the artifact layout), then
    // fall back to the dynamic SDK resolver for `icudtl.dat` only.
    let sibling_icu = parent.join("icudtl.dat");
    let explicit_icu = env::var_os("LYNX_ICU_DATA_PATH")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_file());
    let icu = if sibling_icu.is_file() {
        Some(sibling_icu)
    } else if explicit_icu.is_some() {
        explicit_icu
    } else {
        let opts = FetchOptions {
            allow_download: !is_truthy_env("CI"),
        };
        ensure_desktop_runtime(manifest_dir, target_os, target_arch, opts)
            .ok()
            .and_then(|paths| paths.icu_data)
            .filter(|p| p.is_file())
    };
    if let Some(icu) = icu {
        println!("cargo:rerun-if-changed={}", icu.display());
        println!("cargo:rustc-env=LYNX_HOST_OUT_ICU={}", icu.display());
    }
    Ok(())
}

fn static_library_path(
    manifest_dir: &std::path::Path,
    target_os: &str,
    target_arch: &str,
) -> Result<PathBuf, String> {
    if let Some(path) = env::var_os("LYNX_STATIC_LIB")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        if path.is_file() {
            return Ok(path);
        }
        return Err(format!(
            "LYNX_STATIC_LIB points to a missing file: {}",
            path.display()
        ));
    }

    let (out_dir_name, relative) = match (target_os, target_arch) {
        ("macos", "aarch64" | "x86_64") => {
            ("clay_macos_static", "obj/platform/darwin/macos/libLynx.a")
        }
        ("linux", "x86_64" | "aarch64") => ("clay_linux_static", "obj/platform/linux/libLynx.a"),
        ("windows", "x86_64") => ("clay_windows_static", "obj/platform/windows/Lynx.lib"),
        _ => {
            return Err(format!(
                "unsupported desktop static target `{target_os}-{target_arch}`"
            ));
        }
    };
    if let Some(root) = workspace_root(manifest_dir) {
        let candidate = root
            .join("third_party/lynx/out")
            .join(out_dir_name)
            .join(relative);
        if candidate.is_file() {
            return Ok(candidate);
        }
        return Err(format!(
            "static LynxEngine archive not found at {}; build it with `scripts/build-lynx-sdk.sh` or set LYNX_STATIC_LIB",
            candidate.display()
        ));
    }
    Err("cannot locate workspace root for static LynxEngine archive; set LYNX_STATIC_LIB".into())
}
