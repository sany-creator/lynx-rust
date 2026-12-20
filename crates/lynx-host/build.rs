use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use lynx_build_support::{
    download_file, is_truthy_env as is_truthy, offline, parse_sha256_entry, sha256_file,
    workspace_root,
};

const DEFAULT_SDK_REPO: &str = "sany-creator/lynx-rust";
const DEFAULT_SDK_TAG: &str = "lynx-sdk-fb3beae2-1e73d636";
const MACOS_ARM64_ASSET: &str = "lynx-sdk-macos-arm64.tar.gz";
const MACOS_ARM64_SHA256: &str = "90b3126115965411cc2054d41f4b08cf03fb836d0d7346e7ccfc11bc5d97b41b";
const LINUX_X86_64_ASSET: &str = "lynx-sdk-linux-x86_64.tar.gz";
const LINUX_X86_64_SHA256: &str =
    "79ea6ae48fe0340bb36c6d0ed2d0986b66554c2616b8df15c20f682aeb55fe38";
const WINDOWS_X86_64_ASSET: &str = "lynx-sdk-windows-x64.tar.gz";
const WINDOWS_X86_64_SHA256: &str =
    "bd2b7d640e71ea66b9694f2cf523822da1fca8a88683cbd73b998470925d661e";

struct DesktopTarget {
    platform: &'static str,
    lib_name: &'static str,
    local_out_rel: &'static str,
    supported_arch: &'static str,
    asset_name: &'static str,
    pinned_sha256: Option<&'static str>,
}

fn desktop_target() -> Option<DesktopTarget> {
    match env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("macos") => Some(DesktopTarget {
            platform: "macos",
            lib_name: "libLynx.dylib",
            local_out_rel: "third_party/lynx/out/clay_macos/libLynx.dylib",
            supported_arch: "aarch64",
            asset_name: MACOS_ARM64_ASSET,
            pinned_sha256: Some(MACOS_ARM64_SHA256),
        }),
        Ok("linux") => Some(DesktopTarget {
            platform: "linux",
            lib_name: "liblynx.so",
            local_out_rel: "third_party/lynx/out/clay_linux/liblynx.so",
            supported_arch: "x86_64",
            asset_name: LINUX_X86_64_ASSET,
            pinned_sha256: Some(LINUX_X86_64_SHA256),
        }),
        Ok("windows") => Some(DesktopTarget {
            platform: "windows",
            lib_name: "lynx.dll",
            local_out_rel: "third_party/lynx/out/clay_windows/lynx.dll",
            supported_arch: "x86_64",
            asset_name: WINDOWS_X86_64_ASSET,
            pinned_sha256: Some(WINDOWS_X86_64_SHA256),
        }),
        _ => None,
    }
}

fn main() {
    println!("cargo:rerun-if-env-changed=LYNX_DYLIB_PATH");
    println!("cargo:rerun-if-env-changed=LYNX_ICU_DATA_PATH");
    println!("cargo:rerun-if-env-changed=LYNX_SDK_NO_AUTO_FETCH");
    println!("cargo:rerun-if-env-changed=LYNX_SDK_REPO");
    println!("cargo:rerun-if-env-changed=LYNX_SDK_TAG");
    println!("cargo:rerun-if-env-changed=LYNX_OFFLINE");
    println!("cargo:rerun-if-env-changed=LYNX_CACHE_DIR");
    println!("cargo:rerun-if-env-changed=DOCS_RS");
    println!("cargo:rerun-if-env-changed=CI");

    let Some(target) = desktop_target() else {
        return;
    };

    if env::var_os("DOCS_RS").is_some() || is_truthy("LYNX_SDK_NO_AUTO_FETCH") {
        return;
    }
    if env::var_os("LYNX_DYLIB_PATH").is_some_and(|v| !v.is_empty()) {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    if let Some(repo_root) = workspace_root(&manifest_dir) {
        let series_path = repo_root.join("patches/lynx/series");
        if series_path.is_file() {
            println!("cargo:rerun-if-changed={}", series_path.display());
        }

        let prebuilt_dylib = repo_root
            .join(".deps/lynx-sdk/current")
            .join(target.platform)
            .join(target.lib_name);
        let local_dylib = repo_root.join(target.local_out_rel);
        if prebuilt_dylib.is_file() {
            // Re-run this build script if the cached SDK disappears or changes, so `cargo run`
            // can auto-fetch again instead of reusing a stale build-script result.
            println!("cargo:rerun-if-changed={}", prebuilt_dylib.display());
            return;
        }
        if local_dylib.is_file() {
            println!("cargo:rerun-if-changed={}", local_dylib.display());
            return;
        }

        if is_truthy("CI") {
            return;
        }

        let fetch_script = repo_root.join("scripts/fetch-lynx-sdk.sh");
        if fetch_script.is_file() && target.platform != "windows" {
            if offline() {
                println!(
                    "cargo:warning=LYNX_OFFLINE is set but no cached {} Lynx SDK was found at {} or {}; set LYNX_DYLIB_PATH or run ./scripts/fetch-lynx-sdk.sh online first.",
                    target.platform,
                    prebuilt_dylib.display(),
                    local_dylib.display()
                );
                return;
            }
            fetch_via_monorepo_script(&repo_root, &fetch_script, target.platform);
            if prebuilt_dylib.is_file() {
                println!("cargo:rerun-if-changed={}", prebuilt_dylib.display());
            }
            return;
        }
    }

    if offline() {
        println!(
            "cargo:warning=LYNX_OFFLINE is set but no {} Lynx SDK is available; set LYNX_DYLIB_PATH to a local SDK.",
            target.platform
        );
        return;
    }

    // Standalone (crates.io) build: fetch prebuilt desktop SDK into OUT_DIR.
    if env::var("CARGO_CFG_TARGET_ARCH").as_deref() != Ok(target.supported_arch) {
        println!(
            "cargo:warning=Prebuilt {} Lynx SDK is currently published for {} only; set LYNX_DYLIB_PATH to provide a custom {}.",
            target.platform, target.supported_arch, target.lib_name
        );
        return;
    }

    let Ok(out_dir) = env::var("OUT_DIR") else {
        return;
    };
    let out_dir = PathBuf::from(out_dir);

    let repo = env::var("LYNX_SDK_REPO")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_SDK_REPO.to_owned());
    let tag = env::var("LYNX_SDK_TAG")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_SDK_TAG.to_owned());

    let sdk_dir = out_dir.join("lynx-sdk").join(&tag);
    let dylib_path = sdk_dir.join(target.lib_name);
    let icu_path = sdk_dir.join("icudtl.dat");

    if !dylib_path.is_file()
        && let Err(err) = fetch_prebuilt_into_out_dir(&out_dir, &sdk_dir, &repo, &tag, &target)
    {
        println!(
            "cargo:warning=Failed to auto-fetch prebuilt {} Lynx SDK ({err}); set LYNX_DYLIB_PATH or LYNX_SDK_NO_AUTO_FETCH=1.",
            target.platform
        );
        return;
    }

    if dylib_path.is_file() {
        println!(
            "cargo:rustc-env=LYNX_HOST_OUT_DYLIB={}",
            dylib_path.display()
        );
    }
    if icu_path.is_file() {
        println!("cargo:rustc-env=LYNX_HOST_OUT_ICU={}", icu_path.display());
    }
}

fn fetch_via_monorepo_script(repo_root: &Path, fetch_script: &Path, platform: &str) {
    let tag = env::var("LYNX_SDK_TAG")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_SDK_TAG.to_owned());
    let status = Command::new("bash")
        .arg(fetch_script)
        .arg("--platform")
        .arg(platform)
        .arg("--tag")
        .arg(&tag)
        .current_dir(repo_root)
        .status();

    match status {
        Ok(s) if s.success() => {}
        Ok(s) => {
            println!(
                "cargo:warning=Auto-fetch of prebuilt {platform} Lynx SDK exited with {s}; run `./scripts/fetch-lynx-sdk.sh --platform {platform}` or set LYNX_DYLIB_PATH."
            );
        }
        Err(err) => {
            println!(
                "cargo:warning=Failed to invoke scripts/fetch-lynx-sdk.sh ({err}); run `./scripts/fetch-lynx-sdk.sh --platform {platform}` or set LYNX_DYLIB_PATH."
            );
        }
    }
}

fn fetch_prebuilt_into_out_dir(
    out_dir: &Path,
    sdk_dir: &Path,
    repo: &str,
    tag: &str,
    target: &DesktopTarget,
) -> Result<(), String> {
    let base_url = format!("https://github.com/{repo}/releases/download/{tag}");
    let archive_url = format!("{base_url}/{}", target.asset_name);
    let archive_path = out_dir.join(format!("{}.part", target.asset_name));

    download_file(&archive_url, &archive_path)?;

    let expected_sha = if let (true, Some(pinned)) = (
        repo == DEFAULT_SDK_REPO && tag == DEFAULT_SDK_TAG,
        target.pinned_sha256,
    ) {
        pinned.to_owned()
    } else {
        let sums_url = format!("{base_url}/SHA256SUMS.txt");
        let sums_path = out_dir.join("SHA256SUMS.txt.part");
        download_file(&sums_url, &sums_path)?;
        let sums = fs::read_to_string(&sums_path)
            .map_err(|e| format!("failed to read SHA256SUMS.txt: {e}"))?;
        let _ = fs::remove_file(&sums_path);
        parse_sha256_entry(&sums, target.asset_name).ok_or_else(|| {
            format!(
                "no checksum entry for {} in SHA256SUMS.txt",
                target.asset_name
            )
        })?
    };

    let actual_sha = sha256_file(&archive_path)?;
    if actual_sha != expected_sha {
        let _ = fs::remove_file(&archive_path);
        return Err(format!(
            "checksum mismatch for {}: expected {expected_sha}, got {actual_sha}",
            target.asset_name
        ));
    }

    let stage_dir = out_dir.join("lynx-sdk-stage");
    let _ = fs::remove_dir_all(&stage_dir);
    fs::create_dir_all(&stage_dir)
        .map_err(|e| format!("failed to create staging dir {}: {e}", stage_dir.display()))?;

    let status = Command::new("tar")
        .arg("-C")
        .arg(&stage_dir)
        .arg("-xzf")
        .arg(&archive_path)
        .status()
        .map_err(|e| format!("failed to invoke tar: {e}"))?;
    let _ = fs::remove_file(&archive_path);
    if !status.success() {
        let _ = fs::remove_dir_all(&stage_dir);
        return Err(format!("tar extraction exited with {status}"));
    }

    if let Some(parent) = sdk_dir.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
    }
    let _ = fs::remove_dir_all(sdk_dir);
    fs::rename(&stage_dir, sdk_dir).map_err(|e| {
        format!(
            "failed to move {} to {}: {e}",
            stage_dir.display(),
            sdk_dir.display()
        )
    })?;

    Ok(())
}
