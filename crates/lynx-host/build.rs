use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=LYNX_DYLIB_PATH");
    println!("cargo:rerun-if-env-changed=LYNX_SDK_NO_AUTO_FETCH");
    println!("cargo:rerun-if-env-changed=CI");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let Some(repo_root) = manifest_dir.parent().and_then(Path::parent) else {
        return;
    };

    let series_path = repo_root.join("patches/lynx/series");
    if series_path.is_file() {
        println!("cargo:rerun-if-changed={}", series_path.display());
    }

    if is_truthy("LYNX_SDK_NO_AUTO_FETCH") || is_truthy("CI") {
        return;
    }
    if env::var_os("LYNX_DYLIB_PATH").is_some_and(|v| !v.is_empty()) {
        return;
    }

    let prebuilt_dylib = repo_root.join(".deps/lynx-sdk/current/macos/libLynx.dylib");
    let local_dylib = repo_root.join("third_party/lynx/out/clay_macos/libLynx.dylib");
    if prebuilt_dylib.is_file() || local_dylib.is_file() {
        return;
    }

    let fetch_script = repo_root.join("scripts/fetch-lynx-sdk.sh");
    if !fetch_script.is_file() {
        return;
    }

    let status = Command::new("bash")
        .arg(&fetch_script)
        .arg("--platform")
        .arg("macos")
        .current_dir(repo_root)
        .status();

    match status {
        Ok(s) if s.success() => {}
        Ok(s) => {
            println!(
                "cargo:warning=Auto-fetch of prebuilt macOS Lynx SDK exited with {s}; run `./scripts/fetch-lynx-sdk.sh --platform macos` or set LYNX_DYLIB_PATH."
            );
        }
        Err(err) => {
            println!(
                "cargo:warning=Failed to invoke scripts/fetch-lynx-sdk.sh ({err}); run `./scripts/fetch-lynx-sdk.sh --platform macos` or set LYNX_DYLIB_PATH."
            );
        }
    }
}

fn is_truthy(var: &str) -> bool {
    matches!(
        env::var(var).ok().as_deref(),
        Some("1" | "true" | "TRUE" | "yes" | "YES")
    )
}
