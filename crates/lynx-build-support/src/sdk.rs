//! Unified prebuilt Lynx SDK and `lynx-cssc` resolution, caching, and verification.
//!
//! Resolution order for every artifact:
//! 1. Explicit single-file environment override (`LYNX_DYLIB_PATH` / `LYNX_ICU_DATA_PATH` / `LYNX_CSSC`)
//! 2. Local LynxEngine C++ build output under `third_party/lynx/out/...` (when present)
//! 3. Cache directory: `$LYNX_CACHE_DIR/lynx-sdk/<TAG>/` (set to `<repo>/.deps` inside the
//!    `lynx-rust` repository via `.cargo/config.toml`, or explicitly configured by users for
//!    cross-project sharing), otherwise Cargo's `$OUT_DIR/lynx-sdk/<TAG>/`.
//! 4. On cache miss (when downloads are permitted), download from GitHub Releases, verify SHA-256
//!    in-process, extract atomically into the cache slot under a cross-platform lock file.

use std::env;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use crate::{
    download_file, is_truthy_env, offline, parse_sha256_entry, sha256_file, workspace_root,
};

pub const DEFAULT_SDK_REPO: &str = "sany-creator/lynx-rust";
pub const DEFAULT_SDK_TAG: &str = "lynx-sdk-fb3beae2-78cae6b4";

const LOCK_TIMEOUT: Duration = Duration::from_secs(180);
const STALE_LOCK_AGE: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, Debug)]
struct AssetSpec {
    slot: &'static str,
    asset_name: &'static str,
    marker_file: &'static str,
    pinned_sha256: Option<&'static str>,
}

/// Options controlling whether missing SDK artifacts may be downloaded from GitHub Releases.
#[derive(Clone, Copy, Debug)]
pub struct FetchOptions {
    pub allow_download: bool,
}

impl Default for FetchOptions {
    fn default() -> Self {
        Self {
            allow_download: true,
        }
    }
}

/// Resolved desktop LynxEngine runtime library and companion ICU data file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopRuntimePaths {
    pub dylib: PathBuf,
    pub icu_data: Option<PathBuf>,
}

/// Resolved Android LynxEngine Maven repository and native `jniLibs` directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AndroidRuntimePaths {
    pub root: PathBuf,
    pub maven_dir: PathBuf,
    pub jni_libs_dir: PathBuf,
}

/// Emits standard Cargo `rerun-if-env-changed` directives for SDK resolution variables.
pub fn emit_sdk_env_directives() {
    for var in [
        "LYNX_DYLIB_PATH",
        "LYNX_ICU_DATA_PATH",
        "LYNX_CSSC",
        "LYNX_CACHE_DIR",
        "LYNX_SDK_REPO",
        "LYNX_SDK_TAG",
        "LYNX_SDK_NO_AUTO_FETCH",
        "LYNX_OFFLINE",
        "CARGO_NET_OFFLINE",
        "DOCS_RS",
        "CI",
    ] {
        println!("cargo:rerun-if-env-changed={var}");
    }
}

pub fn sdk_repo() -> String {
    env::var("LYNX_SDK_REPO")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_SDK_REPO.to_owned())
}

pub fn sdk_tag() -> String {
    env::var("LYNX_SDK_TAG")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_SDK_TAG.to_owned())
}

/// Returns the root directory storing `<TAG>/<slot>/...` SDK artifacts.
///
/// Uses `$LYNX_CACHE_DIR/lynx-sdk` when `LYNX_CACHE_DIR` is set (automatically set to
/// `<repo>/.deps` inside the `lynx-rust` repository via `.cargo/config.toml`), otherwise falls
/// back to Cargo's `$OUT_DIR/lynx-sdk` (or temp dir outside Cargo build scripts).
pub fn sdk_cache_root() -> PathBuf {
    if let Ok(dir) = env::var("LYNX_CACHE_DIR")
        && !dir.is_empty()
    {
        return PathBuf::from(dir).join("lynx-sdk");
    }
    env::var_os("OUT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir)
        .join("lynx-sdk")
}

fn desktop_runtime_spec(
    target_os: &str,
    target_arch: &str,
) -> Result<(AssetSpec, &'static str, &'static str), String> {
    match (target_os, target_arch) {
        ("macos", "aarch64") => Ok((
            AssetSpec {
                slot: "macos",
                asset_name: "lynx-sdk-macos-arm64.tar.gz",
                marker_file: "libLynx.dylib",
                pinned_sha256: Some(
                    "ee4d38fa71a79f5540fa937d233c4c666ac74bf4e761c1cffd1e7e025ff15966",
                ),
            },
            "third_party/lynx/out/clay_macos/libLynx.dylib",
            "third_party/lynx/third_party/icu/flutter/icudtl.dat",
        )),
        ("macos", "x86_64") => Ok((
            AssetSpec {
                slot: "macos-x86_64",
                asset_name: "lynx-sdk-macos-x86_64.tar.gz",
                marker_file: "libLynx.dylib",
                pinned_sha256: Some(
                    "5ff18a06102411b1b6189fe4afd8d215322478a19ab67835139f5ff64a4d0cee",
                ),
            },
            "third_party/lynx/out/clay_macos/libLynx.dylib",
            "third_party/lynx/third_party/icu/flutter/icudtl.dat",
        )),
        ("linux", "x86_64") => Ok((
            AssetSpec {
                slot: "linux",
                asset_name: "lynx-sdk-linux-x86_64.tar.gz",
                marker_file: "liblynx.so",
                pinned_sha256: Some(
                    "13cf99d03a52926d1683c7dd724a1a04cfd9f53f45a470bf2eb44018a8fd2b37",
                ),
            },
            "third_party/lynx/out/clay_linux/liblynx.so",
            "third_party/lynx/third_party/icu/flutter/icudtl.dat",
        )),
        ("linux", "aarch64") => Ok((
            AssetSpec {
                slot: "linux-arm64",
                asset_name: "lynx-sdk-linux-arm64.tar.gz",
                marker_file: "liblynx.so",
                pinned_sha256: Some(
                    "c717f8b095b1fa0bd7259ef890068749bd29e25589904421a5facb892865c779",
                ),
            },
            "third_party/lynx/out/clay_linux/liblynx.so",
            "third_party/lynx/third_party/icu/flutter/icudtl.dat",
        )),
        ("windows", "x86_64") => Ok((
            AssetSpec {
                slot: "windows",
                asset_name: "lynx-sdk-windows-x64.tar.gz",
                marker_file: "lynx.dll",
                pinned_sha256: Some(
                    "f30a73f1845e869319aa657241e26d69c78016e29c73ccb176a14246a47b48af",
                ),
            },
            "third_party/lynx/out/clay_windows/lynx.dll",
            "third_party/lynx/third_party/icu/flutter/icudtl.dat",
        )),
        _ => Err(format!(
            "unsupported desktop Lynx SDK target `{target_os}-{target_arch}`; set LYNX_DYLIB_PATH to provide a custom Lynx library"
        )),
    }
}

fn host_cssc_spec(host_os: &str, host_arch: &str) -> Result<AssetSpec, String> {
    match (host_os, host_arch) {
        ("macos", "aarch64") => Ok(AssetSpec {
            slot: "host-macos-arm64",
            asset_name: "lynx-cssc-macos-arm64.tar.gz",
            marker_file: "lynx-cssc",
            pinned_sha256: Some("8bd4029dc224d437587326e3b2150dd30178e2df4bffadc80de26dd2485fc7a4"),
        }),
        ("macos", "x86_64") => Ok(AssetSpec {
            slot: "host-macos-x86_64",
            asset_name: "lynx-cssc-macos-x86_64.tar.gz",
            marker_file: "lynx-cssc",
            pinned_sha256: Some("17af287c219e750d270a7dcab66fc57f1eba4709bf2a7be979953102ecbe2efb"),
        }),
        ("linux", "x86_64") => Ok(AssetSpec {
            slot: "host-linux-x86_64",
            asset_name: "lynx-cssc-linux-x86_64.tar.gz",
            marker_file: "lynx-cssc",
            pinned_sha256: Some("1897ba28b06ec755dd64e635ed6c5dfbb1aac914aee4054eba593c16818dcf1a"),
        }),
        ("linux", "aarch64") => Ok(AssetSpec {
            slot: "host-linux-arm64",
            asset_name: "lynx-cssc-linux-arm64.tar.gz",
            marker_file: "lynx-cssc",
            pinned_sha256: Some("c0a149d1c41f01439f8f4e74b4b72546c5ba798954d650be31f650ef51b7c0eb"),
        }),
        ("windows", "x86_64") => Ok(AssetSpec {
            slot: "host-windows-x64",
            asset_name: "lynx-cssc-windows-x64.tar.gz",
            marker_file: "lynx-cssc.exe",
            pinned_sha256: Some("7cf3fdd1634d6d406d3f909f44d8d08d5caf2bff81d51b099b13ede2955b20c4"),
        }),
        _ => Err(format!(
            "unsupported host platform `{host_os}-{host_arch}` for prebuilt lynx-cssc; set LYNX_CSSC to a locally built compiler"
        )),
    }
}

fn android_runtime_spec() -> AssetSpec {
    AssetSpec {
        slot: "android",
        asset_name: "lynx-sdk-android-arm64.tar.gz",
        marker_file: "manifest.json",
        pinned_sha256: Some("553b475204dccca04cb9068f3e1287348b606e1cc8d45fa75328bf0a1be0be2f"),
    }
}

fn non_empty_env_path(var: &str) -> Option<PathBuf> {
    env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Resolves or fetches the desktop LynxEngine runtime library (`libLynx.dylib` / `liblynx.so` /
/// `lynx.dll`) and `icudtl.dat` for `(target_os, target_arch)`.
pub fn ensure_desktop_runtime(
    manifest_dir: &Path,
    target_os: &str,
    target_arch: &str,
    opts: FetchOptions,
) -> Result<DesktopRuntimePaths, String> {
    if let Some(dylib) = non_empty_env_path("LYNX_DYLIB_PATH") {
        let icu_data = non_empty_env_path("LYNX_ICU_DATA_PATH").or_else(|| {
            let sibling = dylib.parent()?.join("icudtl.dat");
            sibling.is_file().then_some(sibling)
        });
        return Ok(DesktopRuntimePaths { dylib, icu_data });
    }

    let (spec, local_dylib_rel, local_icu_rel) = desktop_runtime_spec(target_os, target_arch)?;

    if let Some(root) = workspace_root(manifest_dir) {
        let local_dylib = root.join(local_dylib_rel);
        if local_dylib.is_file() {
            let icu_data = non_empty_env_path("LYNX_ICU_DATA_PATH").or_else(|| {
                let candidate = root.join(local_icu_rel);
                candidate.is_file().then_some(candidate)
            });
            return Ok(DesktopRuntimePaths {
                dylib: local_dylib,
                icu_data,
            });
        }
    }

    let slot_dir = ensure_cached_asset(spec, opts)?;
    let dylib = slot_dir.join(spec.marker_file);
    let icu_data = non_empty_env_path("LYNX_ICU_DATA_PATH").or_else(|| {
        let candidate = slot_dir.join("icudtl.dat");
        candidate.is_file().then_some(candidate)
    });
    Ok(DesktopRuntimePaths { dylib, icu_data })
}

/// Resolves or fetches the host `lynx-cssc` compiler binary for the current build host.
pub fn ensure_host_cssc(manifest_dir: &Path, opts: FetchOptions) -> Result<PathBuf, String> {
    if let Some(explicit) = non_empty_env_path("LYNX_CSSC") {
        return Ok(explicit);
    }

    if let Some(root) = workspace_root(manifest_dir) {
        for rel in [
            "third_party/lynx/out/clay_macos/lynx-cssc",
            "third_party/lynx/out/clay_linux/lynx-cssc",
            "third_party/lynx/out/lynx-cssc/lynx-cssc",
            "third_party/lynx/out/lynx-cssc/lynx-cssc.exe",
        ] {
            let candidate = root.join(rel);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }

    let spec = host_cssc_spec(env::consts::OS, env::consts::ARCH)?;
    let slot_dir = ensure_cached_asset(spec, opts)?;
    Ok(slot_dir.join(spec.marker_file))
}

/// Resolves or fetches the Android LynxEngine runtime archive (`maven/` + `jniLibs/`).
pub fn ensure_android_runtime(opts: FetchOptions) -> Result<AndroidRuntimePaths, String> {
    let spec = android_runtime_spec();
    let root = ensure_cached_asset(spec, opts)?;
    Ok(AndroidRuntimePaths {
        maven_dir: root.join("maven"),
        jni_libs_dir: root.join("jniLibs/arm64-v8a"),
        root,
    })
}

fn ensure_cached_asset(spec: AssetSpec, opts: FetchOptions) -> Result<PathBuf, String> {
    let repo = sdk_repo();
    let tag = sdk_tag();
    let cache_root = sdk_cache_root();
    let tag_dir = cache_root.join(&tag);
    let slot_dir = tag_dir.join(spec.slot);
    let marker = slot_dir.join(spec.marker_file);

    if marker.is_file() {
        return Ok(slot_dir);
    }

    if env::var_os("DOCS_RS").is_some() {
        return Err(format!(
            "DOCS_RS is set and {} is not cached at {}",
            spec.asset_name,
            marker.display()
        ));
    }
    if !opts.allow_download || is_truthy_env("LYNX_SDK_NO_AUTO_FETCH") {
        return Err(format!(
            "{} is not cached at {} and auto-fetch is disabled",
            spec.asset_name,
            marker.display()
        ));
    }
    if offline() {
        return Err(format!(
            "LYNX_OFFLINE/CARGO_NET_OFFLINE is set and {} is not cached at {}; populate LYNX_CACHE_DIR online once or provide an explicit path",
            spec.asset_name,
            marker.display()
        ));
    }

    fs::create_dir_all(&tag_dir)
        .map_err(|e| format!("failed to create SDK cache dir {}: {e}", tag_dir.display()))?;

    let _lock = DirLock::acquire(&tag_dir.join(format!(".{}.lock", spec.slot)))?;
    // Re-check after acquiring lock in case a parallel build script already populated this slot.
    if marker.is_file() {
        return Ok(slot_dir);
    }

    fetch_and_extract(&tag_dir, &slot_dir, &repo, &tag, spec)?;
    if !marker.is_file() {
        return Err(format!(
            "extracted {} into {} but expected `{}` was not found",
            spec.asset_name,
            slot_dir.display(),
            spec.marker_file
        ));
    }
    update_current_symlink_best_effort(&cache_root, &tag);
    Ok(slot_dir)
}

fn fetch_and_extract(
    tag_dir: &Path,
    slot_dir: &Path,
    repo: &str,
    tag: &str,
    spec: AssetSpec,
) -> Result<(), String> {
    let base_url = format!("https://github.com/{repo}/releases/download/{tag}");
    let archive_url = format!("{base_url}/{}", spec.asset_name);
    let pid = std::process::id();
    let archive_path = tag_dir.join(format!("{}.{pid}.part", spec.asset_name));

    download_file(&archive_url, &archive_path)?;

    let expected_sha = if let (true, Some(pinned)) = (
        repo == DEFAULT_SDK_REPO && tag == DEFAULT_SDK_TAG,
        spec.pinned_sha256,
    ) {
        pinned.to_owned()
    } else {
        let sums_url = format!("{base_url}/SHA256SUMS.txt");
        let sums_path = tag_dir.join(format!("SHA256SUMS.{pid}.part"));
        download_file(&sums_url, &sums_path)?;
        let sums = fs::read_to_string(&sums_path)
            .map_err(|e| format!("failed to read SHA256SUMS.txt: {e}"))?;
        let _ = fs::remove_file(&sums_path);
        parse_sha256_entry(&sums, spec.asset_name).ok_or_else(|| {
            format!(
                "no checksum entry for {} in SHA256SUMS.txt for {tag}",
                spec.asset_name
            )
        })?
    };

    let actual_sha = sha256_file(&archive_path)?;
    if actual_sha != expected_sha {
        let _ = fs::remove_file(&archive_path);
        return Err(format!(
            "checksum mismatch for {}: expected {expected_sha}, got {actual_sha}",
            spec.asset_name
        ));
    }

    let stage_dir = tag_dir.join(format!(".{}-stage-{pid}", spec.slot));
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

    if slot_dir.exists() {
        let _ = fs::remove_dir_all(slot_dir);
    }
    fs::rename(&stage_dir, slot_dir).map_err(|e| {
        let _ = fs::remove_dir_all(&stage_dir);
        format!(
            "failed to move {} to {}: {e}",
            stage_dir.display(),
            slot_dir.display()
        )
    })?;

    Ok(())
}

fn update_current_symlink_best_effort(cache_root: &Path, tag: &str) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let current = cache_root.join("current");
        let tmp = cache_root.join(format!(".current-{}", std::process::id()));
        let _ = fs::remove_file(&tmp);
        if symlink(tag, &tmp).is_ok() && fs::rename(&tmp, &current).is_err() {
            let _ = fs::remove_file(&tmp);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (cache_root, tag);
    }
}

struct DirLock {
    path: PathBuf,
}

impl DirLock {
    fn acquire(path: &Path) -> Result<Self, String> {
        let start = Instant::now();
        loop {
            match OpenOptions::new().write(true).create_new(true).open(path) {
                Ok(_) => {
                    return Ok(Self {
                        path: path.to_path_buf(),
                    });
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    if let Ok(meta) = fs::metadata(path)
                        && let Ok(modified) = meta.modified()
                        && SystemTime::now()
                            .duration_since(modified)
                            .is_ok_and(|age| age > STALE_LOCK_AGE)
                    {
                        let _ = fs::remove_file(path);
                        continue;
                    }
                    if start.elapsed() > LOCK_TIMEOUT {
                        return Err(format!(
                            "timed out waiting for SDK cache lock {}",
                            path.display()
                        ));
                    }
                    thread::sleep(Duration::from_millis(100));
                }
                Err(err) => {
                    return Err(format!(
                        "failed to acquire SDK cache lock {}: {err}",
                        path.display()
                    ));
                }
            }
        }
    }
}

impl Drop for DirLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_specs_cover_all_supported_platforms() {
        for (os, arch, expected_asset) in [
            ("macos", "aarch64", "lynx-sdk-macos-arm64.tar.gz"),
            ("macos", "x86_64", "lynx-sdk-macos-x86_64.tar.gz"),
            ("linux", "x86_64", "lynx-sdk-linux-x86_64.tar.gz"),
            ("linux", "aarch64", "lynx-sdk-linux-arm64.tar.gz"),
            ("windows", "x86_64", "lynx-sdk-windows-x64.tar.gz"),
        ] {
            let (spec, _, _) = desktop_runtime_spec(os, arch).unwrap();
            assert_eq!(spec.asset_name, expected_asset);
        }
    }

    #[test]
    fn host_cssc_specs_cover_all_supported_hosts() {
        for (os, arch, expected_asset, expected_bin) in [
            (
                "macos",
                "aarch64",
                "lynx-cssc-macos-arm64.tar.gz",
                "lynx-cssc",
            ),
            (
                "macos",
                "x86_64",
                "lynx-cssc-macos-x86_64.tar.gz",
                "lynx-cssc",
            ),
            (
                "linux",
                "x86_64",
                "lynx-cssc-linux-x86_64.tar.gz",
                "lynx-cssc",
            ),
            (
                "linux",
                "aarch64",
                "lynx-cssc-linux-arm64.tar.gz",
                "lynx-cssc",
            ),
            (
                "windows",
                "x86_64",
                "lynx-cssc-windows-x64.tar.gz",
                "lynx-cssc.exe",
            ),
        ] {
            let spec = host_cssc_spec(os, arch).unwrap();
            assert_eq!(spec.asset_name, expected_asset);
            assert_eq!(spec.marker_file, expected_bin);
        }
    }

    #[test]
    fn dir_lock_prevents_concurrent_creation_and_cleans_up_on_drop() {
        let lock_path =
            env::temp_dir().join(format!("lynx-sdk-lock-test-{}.lock", std::process::id()));
        let _ = fs::remove_file(&lock_path);
        {
            let _guard = DirLock::acquire(&lock_path).unwrap();
            assert!(lock_path.is_file());
            assert!(
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&lock_path)
                    .is_err()
            );
        }
        assert!(!lock_path.exists());
    }
}
