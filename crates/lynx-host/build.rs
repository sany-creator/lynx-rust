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
    let resolved = ensure_static_desktop_runtime(manifest_dir, target_os, target_arch, opts)?;
    let archive = resolved.archive;
    println!("cargo:rerun-if-changed={}", archive.display());
    let parent = archive
        .parent()
        .ok_or_else(|| format!("{} has no parent directory", archive.display()))?;
    let archive_name = archive
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("{} has no valid file name", archive.display()))?;
    println!("cargo:rustc-link-search=native={}", parent.display());
    println!("cargo:rustc-link-lib=static=Lynx");

    if let Some(manifest) = &resolved.manifest {
        manifest.validate(target_os, target_arch, archive_name, parent)?;
        let target_features = env::var("CARGO_CFG_TARGET_FEATURE").unwrap_or_default();
        emit_static_manifest_links(manifest, parent, target_os, &target_features)?;
        println!(
            "cargo:rerun-if-changed={}",
            parent.join("manifest.json").display()
        );
    } else {
        println!(
            "cargo:warning=static Lynx archive {} has no sibling manifest.json; using legacy per-platform link defaults",
            archive.display()
        );
        emit_static_default_links(manifest_dir, parent, target_os)?;
    }

    let icu = resolved.icu_data.filter(|path| path.is_file()).ok_or_else(|| {
        format!(
            "static Lynx SDK at {} is missing icudtl.dat; place icudtl.dat next to `{archive_name}` or set LYNX_ICU_DATA_PATH",
            parent.display()
        )
    })?;
    println!("cargo:rerun-if-changed={}", icu.display());
    println!("cargo:rustc-env=LYNX_HOST_OUT_ICU={}", icu.display());
    Ok(())
}

fn emit_static_manifest_links(
    manifest: &StaticSdkManifest,
    sdk_root: &std::path::Path,
    target_os: &str,
    target_features: &str,
) -> Result<(), String> {
    let link = &manifest.link;
    let available_features = target_features
        .split(',')
        .map(|feature| feature.trim().trim_start_matches('+'))
        .filter(|feature| !feature.is_empty())
        .collect::<Vec<_>>();
    for feature in &manifest.requirements.rust_target_features {
        let required = feature.trim_start_matches('+');
        if !available_features.contains(&required) {
            return Err(format!(
                "static SDK manifest requires Rust target feature `{required}`, but the active target features are `{target_features}`"
            ));
        }
    }

    for dir in &link.library_dirs {
        let path = sdk_root.join(dir);
        println!("cargo:rustc-link-search=native={}", path.display());
    }
    for dir in &link.framework_dirs {
        let path = sdk_root.join(dir);
        println!("cargo:rustc-link-search=framework={}", path.display());
    }
    let bundled_libs = &manifest.requirements.bundled_libs;
    for lib in bundled_libs {
        let candidates: Vec<std::path::PathBuf> = if target_os == "windows" {
            vec![
                sdk_root.join(format!("{lib}.lib")),
                sdk_root.join(format!("lib{lib}.lib")),
            ]
        } else {
            vec![sdk_root.join(format!("lib{lib}.a"))]
        };
        let archive = candidates.iter().find(|path| path.is_file()).ok_or_else(|| {
            format!(
                "static SDK manifest bundled library `{lib}` is missing next to the archive: {}",
                candidates
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })?;
        println!("cargo:rerun-if-changed={}", archive.display());
    }
    for lib in &link.libraries {
        if bundled_libs.contains(lib) {
            println!("cargo:rustc-link-lib=static={lib}");
        } else {
            println!("cargo:rustc-link-lib={lib}");
        }
    }
    for lib in &link.whole_archive_libraries {
        println!("cargo:rustc-link-lib=static:+whole-archive={lib}");
    }
    for lib in bundled_libs {
        if !link.libraries.contains(lib) && !link.whole_archive_libraries.contains(lib) {
            println!("cargo:rustc-link-lib=static={lib}");
        }
    }
    for framework in &link.frameworks {
        println!("cargo:rustc-link-lib=framework={framework}");
    }

    let crt_static = available_features.contains(&"crt-static");
    let requirements = &manifest.requirements;
    if target_os == "windows" {
        match requirements.crt_mode.as_deref() {
            Some("md") => {
                if crt_static {
                    return Err(
                        "static SDK was built with /MD (dynamic CRT) but Rust is building with crt-static; remove -C target-feature=+crt-static or use an /MT static SDK".into(),
                    );
                }
            }
            Some("mt") => {
                if !crt_static {
                    return Err(
                        "static SDK was built with /MT (static CRT) but Rust is using the default dynamic CRT; rebuild with RUSTFLAGS=\"-C target-feature=+crt-static\"".into(),
                    );
                }
            }
            Some(other) => return Err(format!("unsupported static SDK CRT mode `{other}`")),
            None => unreachable!("manifest validation requires Windows crt_mode"),
        }
        let runtime = requirements.cpp_runtime.as_deref().ok_or_else(|| {
            "Windows static SDK manifest is missing `requirements.cpp_runtime`".to_string()
        })?;
        println!("cargo:rustc-link-lib={runtime}");
    } else if requirements.crt_mode.is_some() || requirements.cpp_runtime.is_some() {
        return Err(format!(
            "unexpected CRT requirements in {target_os} static SDK manifest"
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
