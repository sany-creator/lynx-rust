use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const DEFAULT_SDK_REPO: &str = "ykai55/lynx-rust";
const DEFAULT_SDK_TAG: &str = "lynx-sdk-fb3beae2-ad73fb42";
const MACOS_ARM64_ASSET: &str = "lynx-sdk-macos-arm64.tar.gz";
const MACOS_ARM64_SHA256: &str = "edc4085c7da46a262f0aad16b7a6300ab92eb7c52d60ce80f7e03a2566d89165";
const LINUX_X86_64_ASSET: &str = "lynx-sdk-linux-x86_64.tar.gz";
const LINUX_X86_64_SHA256: &str =
    "d563c404f05fc98920683d1e5b9dd7f470a44f0c6d3a2f9b95c6afcfeb7fd37b";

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
        _ => None,
    }
}

fn main() {
    println!("cargo:rerun-if-env-changed=LYNX_DYLIB_PATH");
    println!("cargo:rerun-if-env-changed=LYNX_ICU_DATA_PATH");
    println!("cargo:rerun-if-env-changed=LYNX_SDK_NO_AUTO_FETCH");
    println!("cargo:rerun-if-env-changed=LYNX_SDK_REPO");
    println!("cargo:rerun-if-env-changed=LYNX_SDK_TAG");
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
    if let Some(repo_root) = manifest_dir.parent().and_then(Path::parent) {
        let series_path = repo_root.join("patches/lynx/series");
        if series_path.is_file() {
            println!("cargo:rerun-if-changed={}", series_path.display());
        }

        let prebuilt_dylib = repo_root
            .join(".deps/lynx-sdk/current")
            .join(target.platform)
            .join(target.lib_name);
        let local_dylib = repo_root.join(target.local_out_rel);
        if prebuilt_dylib.is_file() || local_dylib.is_file() {
            return;
        }

        let fetch_script = repo_root.join("scripts/fetch-lynx-sdk.sh");
        if fetch_script.is_file() {
            if is_truthy("CI") {
                return;
            }
            fetch_via_monorepo_script(repo_root, &fetch_script, target.platform);
            return;
        }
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

    if !dylib_path.is_file() {
        if let Err(err) = fetch_prebuilt_into_out_dir(&out_dir, &sdk_dir, &repo, &tag, &target) {
            println!(
                "cargo:warning=Failed to auto-fetch prebuilt {} Lynx SDK ({err}); set LYNX_DYLIB_PATH or LYNX_SDK_NO_AUTO_FETCH=1.",
                target.platform
            );
            return;
        }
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
    let status = Command::new("bash")
        .arg(fetch_script)
        .arg("--platform")
        .arg(platform)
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

fn download_file(url: &str, dest: &Path) -> Result<(), String> {
    let mut cmd = Command::new("curl");
    cmd.args([
        "--fail",
        "--location",
        "--retry",
        "3",
        "--silent",
        "--show-error",
    ])
    .arg("--output")
    .arg(dest);
    if let Ok(token) = env::var("GITHUB_TOKEN") {
        if !token.is_empty() {
            cmd.arg("-H").arg(format!("Authorization: Bearer {token}"));
        }
    }
    cmd.arg(url);

    let output = cmd
        .output()
        .map_err(|e| format!("failed to invoke curl for {url}: {e}"))?;
    if !output.status.success() {
        let _ = fs::remove_file(dest);
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "curl failed for {url} ({}): {}",
            output.status,
            stderr.trim()
        ));
    }
    Ok(())
}

fn sha256_file(path: &Path) -> Result<String, String> {
    if let Ok(output) = Command::new("sha256sum").arg(path).output() {
        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            if let Some(hash) = stdout.split_whitespace().next() {
                return Ok(hash.to_owned());
            }
        }
    }
    let output = Command::new("shasum")
        .args(["-a", "256"])
        .arg(path)
        .output()
        .map_err(|e| format!("failed to invoke sha256sum or shasum: {e}"))?;
    if !output.status.success() {
        return Err(format!("shasum exited with {}", output.status));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    stdout
        .split_whitespace()
        .next()
        .map(str::to_owned)
        .ok_or_else(|| "unexpected shasum output".to_owned())
}

fn parse_sha256_entry(contents: &str, asset_name: &str) -> Option<String> {
    for line in contents.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(name) = parts.next() else {
            continue;
        };
        if name == asset_name || name.strip_prefix('*') == Some(asset_name) {
            return Some(hash.to_owned());
        }
    }
    None
}

fn is_truthy(var: &str) -> bool {
    matches!(
        env::var(var).ok().as_deref(),
        Some("1" | "true" | "TRUE" | "yes" | "YES")
    )
}
