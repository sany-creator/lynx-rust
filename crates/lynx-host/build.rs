use std::env;
use std::path::PathBuf;

use lynx_build_support::is_truthy_env;
use lynx_build_support::sdk::{
    FetchOptions, StaticSdkManifest, emit_sdk_env_directives, ensure_static_desktop_runtime,
};

fn main() {
    emit_sdk_env_directives();

    if env::var_os("DOCS_RS").is_some() {
        // rustdoc does not link the final binary, and docs.rs has no prebuilt
        // static SDK cache. Provide the compile-time ICU path expected by
        // embedded_icu.rs without requiring a linked engine archive.
        let out_dir =
            PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is set for build scripts"));
        let placeholder = out_dir.join("docs-rs-icudtl.dat");
        std::fs::write(&placeholder, []).expect("failed to write docs.rs ICU placeholder");
        println!(
            "cargo:rustc-env=LYNX_HOST_OUT_ICU={}",
            placeholder.display()
        );
        return;
    }

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if !matches!(target_os.as_str(), "macos" | "linux" | "windows") {
        return;
    }
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    if let Err(err) = configure_static_runtime(&target_os, &target_arch) {
        panic!("failed to configure LynxEngine runtime: {err}");
    }
}

fn configure_static_runtime(target_os: &str, target_arch: &str) -> Result<(), String> {
    let opts = FetchOptions {
        allow_download: !is_truthy_env("CI"),
    };
    let resolved = ensure_static_desktop_runtime(target_os, target_arch, opts)?;
    let archive = resolved.archive;
    println!("cargo:rerun-if-changed={}", archive.display());
    let parent = archive
        .parent()
        .ok_or_else(|| format!("{} has no parent directory", archive.display()))?;
    let archive_name = archive
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("{} has no valid file name", archive.display()))?;
    resolved
        .manifest
        .validate(target_os, target_arch, archive_name, parent)?;
    let link_name = static_link_library_name(target_os, archive_name)?;
    println!("cargo:rustc-link-search=native={}", parent.display());
    println!("cargo:rustc-link-lib=static={link_name}");
    let target_features = env::var("CARGO_CFG_TARGET_FEATURE").unwrap_or_default();
    emit_static_manifest_links(&resolved.manifest, parent, target_os, &target_features)?;
    println!(
        "cargo:rerun-if-changed={}",
        parent.join("manifest.json").display()
    );
    println!("cargo:rerun-if-changed={}", resolved.icu_data.display());
    println!(
        "cargo:rustc-env=LYNX_HOST_OUT_ICU={}",
        resolved.icu_data.display()
    );
    Ok(())
}

fn static_link_library_name(target_os: &str, archive_name: &str) -> Result<String, String> {
    let stem = if target_os == "windows" {
        archive_name.strip_suffix(".lib").ok_or_else(|| {
            format!("Windows static SDK archive must end in `.lib`: {archive_name}")
        })?
    } else {
        archive_name
            .strip_prefix("lib")
            .and_then(|name| name.strip_suffix(".a"))
            .ok_or_else(|| {
                format!("static SDK archive must be named `lib<name>.a`: {archive_name}")
            })?
    };
    let mut bytes = stem.bytes();
    let valid_first = bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    let valid_rest =
        bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'+' | b'.'));
    if !valid_first || !valid_rest || matches!(stem, "." | "..") {
        return Err(format!(
            "static SDK archive name contains unsupported characters: {archive_name}"
        ));
    }
    Ok(stem.to_owned())
}

fn emit_static_manifest_links(
    manifest: &StaticSdkManifest,
    sdk_root: &std::path::Path,
    target_os: &str,
    target_features: &str,
) -> Result<(), String> {
    let link = &manifest.link;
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
    for framework in &link.frameworks {
        println!("cargo:rustc-link-lib=framework={framework}");
    }

    let crt_static = target_features
        .split(',')
        .any(|feature| feature.trim().trim_start_matches('+') == "crt-static");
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
    }
    Ok(())
}
