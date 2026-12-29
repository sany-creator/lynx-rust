use std::env;
use std::path::PathBuf;

use lynx_build_support::is_truthy_env;
use lynx_build_support::sdk::{
    FetchOptions, StaticSdkManifest, emit_sdk_env_directives, ensure_desktop_runtime,
    ensure_static_desktop_runtime,
};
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
    let opts = FetchOptions {
        allow_download: !is_truthy_env("CI"),
    };
    let resolved = match ensure_static_desktop_runtime(manifest_dir, target_os, target_arch, opts) {
        Ok(paths) => paths,
        Err(err) => {
            // Local builds may have an in-tree static archive without a staged
            // SDK manifest; fall back to the legacy local output lookup.
            match static_library_path(manifest_dir, target_os, target_arch) {
                Some(archive) => {
                    let _ = err;
                    lynx_build_support::sdk::StaticDesktopRuntimePaths {
                        archive,
                        icu_data: None,
                        manifest: None,
                    }
                }
                None => return Err(err),
            }
        }
    };

    let archive = resolved.archive;
    println!("cargo:rerun-if-changed={}", archive.display());
    let parent = archive
        .parent()
        .ok_or_else(|| format!("{} has no parent directory", archive.display()))?;
    println!("cargo:rustc-link-search=native={}", parent.display());
    println!("cargo:rustc-link-lib=static=Lynx");

    if let Some(manifest) = &resolved.manifest {
        emit_static_manifest_links(manifest, parent, target_os)?;
    } else {
        emit_static_default_links(manifest_dir, parent, target_os)?;
    }

    let sibling_icu = parent.join("icudtl.dat");
    let explicit_icu = env::var_os("LYNX_ICU_DATA_PATH")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_file());
    let icu = resolved.icu_data.filter(|p| p.is_file()).or_else(|| {
        if sibling_icu.is_file() {
            Some(sibling_icu)
        } else if explicit_icu.is_some() {
            explicit_icu
        } else {
            ensure_desktop_runtime(manifest_dir, target_os, target_arch, opts)
                .ok()
                .and_then(|paths| paths.icu_data)
                .filter(|p| p.is_file())
        }
    });
    if let Some(icu) = icu {
        println!("cargo:rerun-if-changed={}", icu.display());
        println!("cargo:rustc-env=LYNX_HOST_OUT_ICU={}", icu.display());
    }
    Ok(())
}

fn emit_static_manifest_links(
    manifest: &StaticSdkManifest,
    sdk_root: &std::path::Path,
    target_os: &str,
) -> Result<(), String> {
    let link = &manifest.link;
    if !link.linker_args.is_empty() {
        return Err(format!(
            "static SDK manifest requires linker args that cannot be propagated from a dependency crate: {:?}",
            link.linker_args
        ));
    }
    for dir in &link.library_dirs {
        let path = sdk_root.join(dir);
        println!("cargo:rustc-link-search=native={}", path.display());
    }
    for dir in &link.framework_dirs {
        let path = sdk_root.join(dir);
        println!("cargo:rustc-link-search=native={}", path.display());
    }
    for lib in &link.libraries {
        println!("cargo:rustc-link-lib={lib}");
    }
    for lib in &link.whole_archive_libraries {
        println!("cargo:rustc-link-lib=static:+whole-archive={lib}");
    }
    for framework in &link.frameworks {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
    if let Some(framework) = link.weak_frameworks.first() {
        // Rust has no stable weak-framework link kind; our release manifests
        // currently keep weak_frameworks empty, so fail loudly if one appears.
        return Err(format!(
            "static SDK manifest declares weak framework `{framework}` which cannot be propagated by build.rs"
        ));
    }

    let target_features = env::var("CARGO_CFG_TARGET_FEATURE").unwrap_or_default();
    let crt_static = target_features
        .split(',')
        .any(|feature| feature.trim() == "crt-static");
    let requirements = &manifest.requirements;
    if target_os == "windows" {
        match requirements.crt_mode.as_deref() {
            Some("md") => {
                if crt_static {
                    return Err(
                        "static SDK was built with /MD (dynamic CRT) but Rust is building with crt-static; remove -C target-feature=+crt-static or use an /MT static SDK".into(),
                    );
                }
                let runtime = requirements.cpp_runtime.as_deref().unwrap_or("msvcprt");
                println!("cargo:rustc-link-lib={runtime}");
            }
            Some("mt") => {
                if !crt_static {
                    return Err(
                        "static SDK was built with /MT (static CRT) but Rust is using the default dynamic CRT; rebuild with RUSTFLAGS=\"-C target-feature=+crt-static\"".into(),
                    );
                }
                let runtime = requirements.cpp_runtime.as_deref().unwrap_or("libcpmt");
                println!("cargo:rustc-link-lib={runtime}");
            }
            Some(other) => {
                return Err(format!("unsupported static SDK CRT mode `{other}`"));
            }
            None => {
                let runtime =
                    env::var("LYNX_WINDOWS_CPP_RUNTIME").unwrap_or_else(|_| "msvcprt".to_string());
                println!("cargo:rustc-link-lib={runtime}");
            }
        }
    } else if requirements.crt_mode.is_some() {
        return Err(format!(
            "unexpected crt_mode in {target_os} static SDK manifest"
        ));
    }
    Ok(())
}

fn emit_static_default_links(
    manifest_dir: &std::path::Path,
    parent: &std::path::Path,
    target_os: &str,
) -> Result<(), String> {
    match target_os {
        "macos" => {
            if let Some(root) = workspace_root(manifest_dir) {
                let llvm_lib = root.join("third_party/lynx/buildtools/llvm/lib");
                if llvm_lib.is_dir() {
                    println!("cargo:rustc-link-search=native={}", llvm_lib.display());
                }
            }
            if !parent.join("libc++.a").is_file() {
                println!(
                    "cargo:warning=static Lynx archive has no manifest and no sibling libc++.a; ensure the ABI-compatible libc++ is on the link path"
                );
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
    Ok(())
}

fn static_library_path(
    manifest_dir: &std::path::Path,
    target_os: &str,
    target_arch: &str,
) -> Option<PathBuf> {
    let root = workspace_root(manifest_dir)?;
    let candidates: &[&str] = match (target_os, target_arch) {
        ("macos", "aarch64" | "x86_64") => &[
            "third_party/lynx/out/clay_macos/obj/platform/darwin/macos/libLynx.a",
            "third_party/lynx/out/clay_macos_static/obj/platform/darwin/macos/libLynx.a",
        ],
        ("linux", "x86_64" | "aarch64") => &[
            "third_party/lynx/out/clay_linux/obj/platform/linux/libLynx.a",
            "third_party/lynx/out/clay_linux_static/obj/platform/linux/libLynx.a",
        ],
        ("windows", "x86_64") => {
            &["third_party/lynx/out/clay_windows_static/obj/platform/windows/Lynx.lib"]
        }
        _ => &[],
    };
    candidates
        .iter()
        .map(|rel| root.join(rel))
        .find(|candidate| candidate.is_file())
}
