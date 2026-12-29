//! Unified prebuilt Lynx SDK and `lynx-cssc` resolution, caching, and verification.
//!
//! Resolution order for every artifact:
//! 1. Explicit single-file environment override (`LYNX_DYLIB_PATH` / `LYNX_ICU_DATA_PATH` / `LYNX_CSSC`)
//! 2. Local LynxEngine C++ build output under `third_party/lynx/out/...` (when present; dynamic
//!    runtime only — static archives require `LYNX_STATIC_LIB` or a cached/downloaded SDK slot)
//! 3. Cache directory: `$LYNX_CACHE_DIR/lynx-sdk/<TAG>/` (set to `<repo>/.deps` inside the
//!    `lynx-rust` repository via `.cargo/config.toml`, or explicitly configured by users for
//!    cross-project sharing), otherwise Cargo's `$OUT_DIR/lynx-sdk/<TAG>/`.
//! 4. On cache miss (when downloads are permitted), download from GitHub Releases, verify SHA-256
//!    in-process, validate tar entry paths/types, and extract atomically into the cache slot under
//!    a cross-platform lock file.
//!
//! Static SDK inputs always contain the archive, `manifest.json`, and `icudtl.dat`; explicit
//! `LYNX_STATIC_LIB` paths and cached/downloaded slots follow the same contract.

use std::env;
use std::fs::{self, OpenOptions};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use serde::Deserialize;

use crate::{
    download_file, is_truthy_env, offline, parse_sha256_entry, sha256_file, workspace_root,
};

pub const DEFAULT_SDK_REPO: &str = "sany-creator/lynx-rust";
pub const DEFAULT_SDK_TAG: &str = "lynx-sdk-fb3beae2-6602d17b";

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

/// Resolved static LynxEngine archive, ICU data file, and link metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct StaticDesktopRuntimePaths {
    pub archive: PathBuf,
    pub icu_data: PathBuf,
    pub manifest: StaticSdkManifest,
}

/// Link metadata emitted by `scripts/collect-static-link-info.py`.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct StaticSdkManifest {
    pub schema: u32,
    pub tag: String,
    pub platform: String,
    pub variant: String,
    pub engine: String,
    pub link: StaticLinkInfo,
    pub requirements: StaticRequirements,
}

impl StaticSdkManifest {
    /// Validates schema, target identity, safe link fields, bundled libraries, and CRT metadata.
    pub fn validate(
        &self,
        target_os: &str,
        target_arch: &str,
        archive_file_name: &str,
        sdk_root: &Path,
    ) -> Result<(), String> {
        if self.schema != 1 {
            return Err(format!(
                "unsupported static SDK manifest schema {} (expected 1)",
                self.schema
            ));
        }
        if self.tag.trim().is_empty() {
            return Err("static SDK manifest is missing a non-empty `tag`".into());
        }
        let expected_platform = static_platform_id(target_os, target_arch)?;
        if self.platform != expected_platform {
            return Err(format!(
                "static SDK manifest platform `{}` does not match target `{expected_platform}`",
                self.platform
            ));
        }
        if self.variant != "static" {
            return Err(format!(
                "static SDK manifest variant `{}` is not `static`",
                self.variant
            ));
        }
        if self.engine != archive_file_name {
            return Err(format!(
                "static SDK manifest engine `{}` does not match archive file `{archive_file_name}`",
                self.engine
            ));
        }
        if !self.link.linker_args.is_empty() {
            return Err(format!(
                "static SDK manifest requires linker args that cannot be propagated from a dependency crate: {:?}",
                self.link.linker_args
            ));
        }
        if let Some(framework) = self.link.weak_frameworks.first() {
            return Err(format!(
                "static SDK manifest declares weak framework `{framework}` which cannot be propagated by build.rs"
            ));
        }
        for dir in self
            .link
            .library_dirs
            .iter()
            .chain(self.link.framework_dirs.iter())
        {
            validate_relative_subpath("link directory", dir)?;
        }
        for lib in self
            .link
            .libraries
            .iter()
            .chain(self.link.whole_archive_libraries.iter())
        {
            validate_manifest_name("library", lib)?;
        }
        for framework in &self.link.frameworks {
            validate_manifest_name("framework", framework)?;
            if framework.ends_with(".framework") {
                return Err(format!(
                    "static SDK manifest framework `{framework}` must not include the `.framework` suffix"
                ));
            }
        }
        for lib in &self.requirements.bundled_libs {
            validate_manifest_name("bundled_lib", lib)?;
            let candidates: Vec<PathBuf> = if target_os == "windows" {
                vec![
                    sdk_root.join(format!("{lib}.lib")),
                    sdk_root.join(format!("lib{lib}.lib")),
                ]
            } else {
                vec![sdk_root.join(format!("lib{lib}.a"))]
            };
            if !candidates.iter().any(|candidate| candidate.is_file()) {
                return Err(format!(
                    "static SDK manifest declares bundled library `{lib}`, but none of {} exist next to the archive",
                    candidates
                        .iter()
                        .map(|candidate| candidate.display().to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
        for feature in &self.requirements.rust_target_features {
            validate_manifest_name("rust_target_feature", feature.trim_start_matches('+'))?;
        }
        if target_os == "windows" {
            match self.requirements.crt_mode.as_deref() {
                Some("md" | "mt") => {}
                Some(other) => {
                    return Err(format!(
                        "unsupported static SDK CRT mode `{other}` (expected `md` or `mt`)"
                    ));
                }
                None => {
                    return Err(
                        "Windows static SDK manifest must declare `requirements.crt_mode` (`md` or `mt`)"
                            .into(),
                    );
                }
            }
            let Some(runtime) = self.requirements.cpp_runtime.as_deref() else {
                return Err(
                    "Windows static SDK manifest must declare `requirements.cpp_runtime`".into(),
                );
            };
            validate_manifest_name("cpp_runtime", runtime)?;
            match (self.requirements.crt_mode.as_deref(), runtime) {
                (Some("md"), "msvcprt") | (Some("mt"), "libcpmt") => {}
                (Some("md"), other) => {
                    return Err(format!(
                        "Windows static SDK CRT mode `md` requires `cpp_runtime = msvcprt`, got `{other}`"
                    ));
                }
                (Some("mt"), other) => {
                    return Err(format!(
                        "Windows static SDK CRT mode `mt` requires `cpp_runtime = libcpmt`, got `{other}`"
                    ));
                }
                _ => unreachable!("crt_mode was validated above"),
            }
        } else {
            if self.requirements.crt_mode.is_some() {
                return Err(format!(
                    "unexpected `requirements.crt_mode` in {target_os} static SDK manifest"
                ));
            }
            if self.requirements.cpp_runtime.is_some() {
                return Err(format!(
                    "unexpected `requirements.cpp_runtime` in {target_os} static SDK manifest"
                ));
            }
        }
        Ok(())
    }
}

fn static_platform_id(target_os: &str, target_arch: &str) -> Result<&'static str, String> {
    match (target_os, target_arch) {
        ("macos", "aarch64") => Ok("macos-arm64"),
        ("macos", "x86_64") => Ok("macos-x86_64"),
        ("linux", "x86_64") => Ok("linux-x86_64"),
        ("linux", "aarch64") => Ok("linux-arm64"),
        ("windows", "x86_64") => Ok("windows-x64"),
        _ => Err(format!(
            "unsupported static Lynx SDK target `{target_os}-{target_arch}`; set LYNX_STATIC_LIB to provide a custom static archive"
        )),
    }
}

fn validate_relative_subpath(kind: &str, value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.starts_with('/')
        || value.starts_with('\\')
        || value.contains('\\')
        || value.contains(':')
        || value.bytes().any(|byte| byte.is_ascii_control())
        || Path::new(value).is_absolute()
        || !Path::new(value)
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
    {
        return Err(format!(
            "static SDK manifest {kind} `{value}` must be a relative path inside the SDK root"
        ));
    }
    Ok(())
}

fn validate_manifest_name(kind: &str, value: &str) -> Result<(), String> {
    let mut bytes = value.bytes();
    let valid_first = bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    let valid_rest =
        bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'+' | b'.'));
    if !valid_first || !valid_rest || matches!(value, "." | "..") {
        return Err(format!(
            "static SDK manifest {kind} `{value}` contains unsupported characters"
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct StaticLinkInfo {
    #[serde(default)]
    pub libraries: Vec<String>,
    #[serde(default)]
    pub library_dirs: Vec<String>,
    #[serde(default)]
    pub frameworks: Vec<String>,
    #[serde(default)]
    pub weak_frameworks: Vec<String>,
    #[serde(default)]
    pub framework_dirs: Vec<String>,
    #[serde(default)]
    pub linker_args: Vec<String>,
    #[serde(default)]
    pub whole_archive_libraries: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct StaticRequirements {
    #[serde(default)]
    pub crt_mode: Option<String>,
    #[serde(default)]
    pub cpp_runtime: Option<String>,
    #[serde(default)]
    pub bundled_libs: Vec<String>,
    #[serde(default)]
    pub rust_target_features: Vec<String>,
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
        "LYNX_STATIC_LIB",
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
                    "3df91cf72064eaf579dcc9454982a673a2db3f271c4122d345e6033a23dbfca8",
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
                    "6f4688d7f34640d86cf5a30850efc0353805c67bec020c75dc04b29f31cebd8f",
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
                    "946db10474ec22bb6a12cee0eb876dadfeffc31de81e81eaddb0e492e0db1bd9",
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
                    "e35d9c83959900e5feb474afa87a586392439b40a24429ae12eb8d35c044b411",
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
                    "4570c93192b3f84d08c9c35c54069fe94037e982bb63bfa9941ccd6a620d9138",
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

fn static_desktop_runtime_spec(target_os: &str, target_arch: &str) -> Result<AssetSpec, String> {
    match (target_os, target_arch) {
        ("macos", "aarch64") => Ok(AssetSpec {
            slot: "macos-static",
            asset_name: "lynx-sdk-static-macos-arm64.tar.gz",
            marker_file: "libLynx.a",
            pinned_sha256: None,
        }),
        ("macos", "x86_64") => Ok(AssetSpec {
            slot: "macos-x86_64-static",
            asset_name: "lynx-sdk-static-macos-x86_64.tar.gz",
            marker_file: "libLynx.a",
            pinned_sha256: None,
        }),
        ("linux", "x86_64") => Ok(AssetSpec {
            slot: "linux-static",
            asset_name: "lynx-sdk-static-linux-x86_64.tar.gz",
            marker_file: "libLynx.a",
            pinned_sha256: None,
        }),
        ("linux", "aarch64") => Ok(AssetSpec {
            slot: "linux-arm64-static",
            asset_name: "lynx-sdk-static-linux-arm64.tar.gz",
            marker_file: "libLynx.a",
            pinned_sha256: None,
        }),
        ("windows", "x86_64") => Ok(AssetSpec {
            slot: "windows-static",
            asset_name: "lynx-sdk-static-windows-x64.tar.gz",
            marker_file: "Lynx.lib",
            pinned_sha256: None,
        }),
        _ => Err(format!(
            "unsupported static Lynx SDK target `{target_os}-{target_arch}`; set LYNX_STATIC_LIB to provide a custom static archive"
        )),
    }
}

fn host_cssc_spec(host_os: &str, host_arch: &str) -> Result<AssetSpec, String> {
    match (host_os, host_arch) {
        ("macos", "aarch64") => Ok(AssetSpec {
            slot: "host-macos-arm64",
            asset_name: "lynx-cssc-macos-arm64.tar.gz",
            marker_file: "lynx-cssc",
            pinned_sha256: Some("8a853f136400c716ea25b7ebfbfd91b8a79019175a4bad105c2c4093a17a44b8"),
        }),
        ("macos", "x86_64") => Ok(AssetSpec {
            slot: "host-macos-x86_64",
            asset_name: "lynx-cssc-macos-x86_64.tar.gz",
            marker_file: "lynx-cssc",
            pinned_sha256: Some("c0939d3d2d45836ad7456b984052679244071c2a4f65e25205c56c2f637703f8"),
        }),
        ("linux", "x86_64") => Ok(AssetSpec {
            slot: "host-linux-x86_64",
            asset_name: "lynx-cssc-linux-x86_64.tar.gz",
            marker_file: "lynx-cssc",
            pinned_sha256: Some("7b8db3501c12b6ecc9e0709db455f746d17bf415b847c3937fef1e411dfc83c4"),
        }),
        ("linux", "aarch64") => Ok(AssetSpec {
            slot: "host-linux-arm64",
            asset_name: "lynx-cssc-linux-arm64.tar.gz",
            marker_file: "lynx-cssc",
            pinned_sha256: Some("376a62c392ff2b9f903fef8ab9e36b0b17916edd93bac219b843482f482dcbc4"),
        }),
        ("windows", "x86_64") => Ok(AssetSpec {
            slot: "host-windows-x64",
            asset_name: "lynx-cssc-windows-x64.tar.gz",
            marker_file: "lynx-cssc.exe",
            pinned_sha256: Some("259cb47edad9b55cb204738202fbe4b83b8b9f92cff91afce947b5f875ccf9d7"),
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
        pinned_sha256: Some("2ec9aea611ba7f49ee52c3a52d5ab9fbe8a0a97456c12e3a48d94405d5eaff49"),
    }
}

fn non_empty_env_path(var: &str) -> Option<PathBuf> {
    env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn explicit_icu_data_path() -> Result<Option<PathBuf>, String> {
    let Some(path) = non_empty_env_path("LYNX_ICU_DATA_PATH") else {
        return Ok(None);
    };
    let path = if path.is_absolute() {
        path
    } else {
        env::current_dir()
            .map_err(|e| {
                format!(
                    "failed to resolve current directory for LYNX_ICU_DATA_PATH {}: {e}",
                    path.display()
                )
            })?
            .join(path)
    };
    if !path.is_file() {
        return Err(format!(
            "LYNX_ICU_DATA_PATH points to a missing file: {}",
            path.display()
        ));
    }
    Ok(Some(path))
}

/// Resolves or fetches the desktop LynxEngine runtime library (`libLynx.dylib` / `liblynx.so` /
/// `lynx.dll`) and `icudtl.dat` for `(target_os, target_arch)`.
pub fn ensure_desktop_runtime(
    manifest_dir: &Path,
    target_os: &str,
    target_arch: &str,
    opts: FetchOptions,
) -> Result<DesktopRuntimePaths, String> {
    let explicit_icu = explicit_icu_data_path()?;
    if let Some(dylib) = non_empty_env_path("LYNX_DYLIB_PATH") {
        let icu_data = explicit_icu.or_else(|| {
            let sibling = dylib.parent()?.join("icudtl.dat");
            sibling.is_file().then_some(sibling)
        });
        return Ok(DesktopRuntimePaths { dylib, icu_data });
    }

    let (spec, local_dylib_rel, local_icu_rel) = desktop_runtime_spec(target_os, target_arch)?;

    if let Some(root) = workspace_root(manifest_dir) {
        let local_dylib = root.join(local_dylib_rel);
        if local_dylib.is_file() {
            let icu_data = explicit_icu.or_else(|| {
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
    let icu_data = explicit_icu.or_else(|| {
        let candidate = slot_dir.join("icudtl.dat");
        candidate.is_file().then_some(candidate)
    });
    Ok(DesktopRuntimePaths { dylib, icu_data })
}

fn read_static_manifest(path: &Path) -> Result<StaticSdkManifest, String> {
    let contents = fs::read_to_string(path)
        .map_err(|e| format!("failed to read static SDK manifest {}: {e}", path.display()))?;
    serde_json::from_str(&contents).map_err(|e| {
        format!(
            "failed to parse static SDK manifest {}: {e}",
            path.display()
        )
    })
}

fn static_runtime_paths(archive: PathBuf) -> Result<StaticDesktopRuntimePaths, String> {
    let archive = if archive.is_absolute() {
        archive
    } else {
        env::current_dir()
            .map_err(|e| {
                format!(
                    "failed to resolve current directory for {}: {e}",
                    archive.display()
                )
            })?
            .join(archive)
    };
    if !archive.is_file() {
        return Err(format!(
            "static Lynx archive does not exist: {}",
            archive.display()
        ));
    }
    let parent = archive
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| format!("{} has no parent directory", archive.display()))?;
    let manifest_path = parent.join("manifest.json");
    if !manifest_path.is_file() {
        return Err(format!(
            "static Lynx SDK directory {} is missing manifest.json",
            parent.display()
        ));
    }
    let manifest = read_static_manifest(&manifest_path)?;
    let icu_data = match explicit_icu_data_path()? {
        Some(path) => path,
        None => {
            let candidate = parent.join("icudtl.dat");
            if !candidate.is_file() {
                return Err(format!(
                    "static Lynx SDK directory {} is missing icudtl.dat; place it next to `{}` or set LYNX_ICU_DATA_PATH",
                    parent.display(),
                    archive
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("the archive")
                ));
            }
            candidate
        }
    };
    Ok(StaticDesktopRuntimePaths {
        archive,
        icu_data,
        manifest,
    })
}

/// Resolves or fetches the static desktop LynxEngine archive, manifest, and ICU data file.
///
/// `LYNX_STATIC_LIB` must point to an archive with sibling `manifest.json` (and `icudtl.dat`, or
/// `LYNX_ICU_DATA_PATH`); cached/downloaded SDK slots require the same files.
pub fn ensure_static_desktop_runtime(
    target_os: &str,
    target_arch: &str,
    opts: FetchOptions,
) -> Result<StaticDesktopRuntimePaths, String> {
    if let Some(archive) = non_empty_env_path("LYNX_STATIC_LIB") {
        return static_runtime_paths(archive);
    }

    let spec = static_desktop_runtime_spec(target_os, target_arch)?;
    let slot_dir = ensure_cached_asset_with_files(
        spec,
        &[spec.marker_file, "manifest.json", "icudtl.dat"],
        opts,
    )?;
    static_runtime_paths(slot_dir.join(spec.marker_file))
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
    ensure_cached_asset_with_files(spec, &[spec.marker_file], opts)
}

fn ensure_cached_asset_with_files(
    spec: AssetSpec,
    required_files: &[&str],
    opts: FetchOptions,
) -> Result<PathBuf, String> {
    let repo = sdk_repo();
    let tag = sdk_tag();
    let cache_root = sdk_cache_root();
    let tag_dir = cache_root.join(&tag);
    let slot_dir = tag_dir.join(spec.slot);
    let all_present = || {
        required_files
            .iter()
            .all(|file| slot_dir.join(file).is_file())
    };

    if all_present() {
        return Ok(slot_dir);
    }

    let missing_description = required_files
        .iter()
        .map(|file| format!("`{file}`"))
        .collect::<Vec<_>>()
        .join(", ");

    if env::var_os("DOCS_RS").is_some() {
        return Err(format!(
            "DOCS_RS is set and {} is not cached at {} (requires {missing_description})",
            spec.asset_name,
            slot_dir.display()
        ));
    }
    if !opts.allow_download || is_truthy_env("LYNX_SDK_NO_AUTO_FETCH") {
        return Err(format!(
            "{} is not cached at {} (requires {missing_description}) and auto-fetch is disabled",
            spec.asset_name,
            slot_dir.display()
        ));
    }
    if offline() {
        return Err(format!(
            "LYNX_OFFLINE/CARGO_NET_OFFLINE is set and {} is not cached at {} (requires {missing_description}); populate LYNX_CACHE_DIR online once or provide an explicit path",
            spec.asset_name,
            slot_dir.display()
        ));
    }

    fs::create_dir_all(&tag_dir)
        .map_err(|e| format!("failed to create SDK cache dir {}: {e}", tag_dir.display()))?;

    let _lock = DirLock::acquire(&tag_dir.join(format!(".{}.lock", spec.slot)))?;
    // Re-check after acquiring lock in case a parallel build script already populated this slot.
    if all_present() {
        return Ok(slot_dir);
    }

    fetch_and_extract(&tag_dir, &slot_dir, &repo, &tag, spec)?;
    for file in required_files {
        if !slot_dir.join(file).is_file() {
            return Err(format!(
                "extracted {} into {} but expected `{file}` was not found",
                spec.asset_name,
                slot_dir.display()
            ));
        }
    }
    update_current_symlink_best_effort(&cache_root, &tag);
    Ok(slot_dir)
}

struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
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
    let _archive_guard = RemoveOnDrop(archive_path.clone());

    download_file(&archive_url, &archive_path)?;

    let expected_sha = if let (true, Some(pinned)) = (
        repo == DEFAULT_SDK_REPO && tag == DEFAULT_SDK_TAG,
        spec.pinned_sha256,
    ) {
        pinned.to_owned()
    } else {
        let sums_url = format!("{base_url}/SHA256SUMS.txt");
        let sums_path = tag_dir.join(format!("SHA256SUMS.{pid}.part"));
        let _sums_guard = RemoveOnDrop(sums_path.clone());
        download_file(&sums_url, &sums_path)?;
        let sums = fs::read_to_string(&sums_path)
            .map_err(|e| format!("failed to read SHA256SUMS.txt: {e}"))?;
        parse_sha256_entry(&sums, spec.asset_name).ok_or_else(|| {
            format!(
                "no checksum entry for {} in SHA256SUMS.txt for {tag}",
                spec.asset_name
            )
        })?
    };

    let actual_sha = sha256_file(&archive_path)?;
    if actual_sha != expected_sha {
        return Err(format!(
            "checksum mismatch for {}: expected {expected_sha}, got {actual_sha}",
            spec.asset_name
        ));
    }

    validate_tar_archive(&archive_path)?;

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

fn validate_tar_entry_path(entry: &str) -> Result<(), String> {
    let normalized = entry.strip_suffix('/').unwrap_or(entry);
    if normalized.is_empty()
        || normalized.starts_with('/')
        || normalized.starts_with('\\')
        || normalized.contains('\\')
        || normalized.contains(':')
        || normalized
            .split('/')
            .any(|component| component.is_empty() || component == "." || component == "..")
        || Path::new(normalized)
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(format!("refusing unsafe tar entry path `{entry}`"));
    }
    Ok(())
}

fn validate_tar_archive(archive_path: &Path) -> Result<(), String> {
    let list = Command::new("tar")
        .arg("-tzf")
        .arg(archive_path)
        .output()
        .map_err(|e| {
            format!(
                "failed to inspect tar archive {}: {e}",
                archive_path.display()
            )
        })?;
    if !list.status.success() {
        return Err(format!(
            "tar listing failed for {}: {}",
            archive_path.display(),
            String::from_utf8_lossy(&list.stderr).trim()
        ));
    }
    for entry in String::from_utf8_lossy(&list.stdout).lines() {
        validate_tar_entry_path(entry)?;
    }

    let verbose = Command::new("tar")
        .arg("-tvzf")
        .arg(archive_path)
        .output()
        .map_err(|e| {
            format!(
                "failed to inspect tar entry types in {}: {e}",
                archive_path.display()
            )
        })?;
    if !verbose.status.success() {
        return Err(format!(
            "tar verbose listing failed for {}: {}",
            archive_path.display(),
            String::from_utf8_lossy(&verbose.stderr).trim()
        ));
    }
    for line in String::from_utf8_lossy(&verbose.stdout).lines() {
        if let Some(kind) = line.chars().next()
            && !matches!(kind, '-' | 'd')
        {
            return Err(format!(
                "refusing non-regular tar entry (type `{kind}`) in {}: {line}",
                archive_path.display()
            ));
        }
    }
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
    fn static_desktop_specs_cover_all_supported_platforms() {
        for (os, arch, expected_slot, expected_asset, expected_marker) in [
            (
                "macos",
                "aarch64",
                "macos-static",
                "lynx-sdk-static-macos-arm64.tar.gz",
                "libLynx.a",
            ),
            (
                "macos",
                "x86_64",
                "macos-x86_64-static",
                "lynx-sdk-static-macos-x86_64.tar.gz",
                "libLynx.a",
            ),
            (
                "linux",
                "x86_64",
                "linux-static",
                "lynx-sdk-static-linux-x86_64.tar.gz",
                "libLynx.a",
            ),
            (
                "linux",
                "aarch64",
                "linux-arm64-static",
                "lynx-sdk-static-linux-arm64.tar.gz",
                "libLynx.a",
            ),
            (
                "windows",
                "x86_64",
                "windows-static",
                "lynx-sdk-static-windows-x64.tar.gz",
                "Lynx.lib",
            ),
        ] {
            let spec = static_desktop_runtime_spec(os, arch).unwrap();
            assert_eq!(spec.slot, expected_slot);
            assert_eq!(spec.asset_name, expected_asset);
            assert_eq!(spec.marker_file, expected_marker);
        }
    }

    fn sample_manifest_json() -> &'static str {
        r#"{
            "schema": 1,
            "tag": "test-tag",
            "platform": "linux-arm64",
            "variant": "static",
            "engine": "libLynx.a",
            "link": {
                "libraries": ["epoxy", "fontconfig"],
                "library_dirs": [],
                "frameworks": [],
                "weak_frameworks": [],
                "framework_dirs": [],
                "linker_args": [],
                "whole_archive_libraries": []
            },
            "requirements": {
                "crt_mode": null,
                "cpp_runtime": null,
                "bundled_libs": [],
                "rust_target_features": []
            },
            "unknown_field": true
        }"#
    }

    #[test]
    fn static_manifest_parses_and_validates_link_metadata() {
        let manifest: StaticSdkManifest = serde_json::from_str(sample_manifest_json()).unwrap();
        assert_eq!(manifest.engine, "libLynx.a");
        assert_eq!(manifest.link.libraries, vec!["epoxy", "fontconfig"]);
        assert!(manifest.link.linker_args.is_empty());
        assert_eq!(manifest.requirements.crt_mode, None);
        manifest
            .validate("linux", "aarch64", "libLynx.a", Path::new("/tmp"))
            .unwrap();
    }

    #[test]
    fn static_manifest_rejects_mismatched_identity() {
        let mut manifest: StaticSdkManifest = serde_json::from_str(sample_manifest_json()).unwrap();
        manifest.schema = 2;
        assert!(
            manifest
                .validate("linux", "aarch64", "libLynx.a", Path::new("/tmp"))
                .unwrap_err()
                .contains("schema")
        );
        manifest.schema = 1;
        manifest.platform = "linux-x86_64".into();
        assert!(
            manifest
                .validate("linux", "aarch64", "libLynx.a", Path::new("/tmp"))
                .unwrap_err()
                .contains("does not match target")
        );
        manifest.platform = "linux-arm64".into();
        manifest.engine = "other.a".into();
        assert!(
            manifest
                .validate("linux", "aarch64", "libLynx.a", Path::new("/tmp"))
                .unwrap_err()
                .contains("does not match archive")
        );
    }

    #[test]
    fn static_manifest_rejects_unsafe_link_fields() {
        let mut manifest: StaticSdkManifest = serde_json::from_str(sample_manifest_json()).unwrap();
        manifest.link.library_dirs = vec!["../outside".into()];
        assert!(
            manifest
                .validate("linux", "aarch64", "libLynx.a", Path::new("/tmp"))
                .unwrap_err()
                .contains("relative path")
        );
        manifest.link.library_dirs = vec!["/absolute".into()];
        assert!(
            manifest
                .validate("linux", "aarch64", "libLynx.a", Path::new("/tmp"))
                .unwrap_err()
                .contains("relative path")
        );
        manifest.link.library_dirs.clear();
        manifest.link.libraries = vec!["bad lib".into()];
        assert!(
            manifest
                .validate("linux", "aarch64", "libLynx.a", Path::new("/tmp"))
                .unwrap_err()
                .contains("unsupported characters")
        );
        manifest.link.libraries.clear();
        manifest.requirements.bundled_libs = vec!["c++".into()];
        assert!(
            manifest
                .validate("linux", "aarch64", "libLynx.a", Path::new("/tmp"))
                .unwrap_err()
                .contains("bundled library")
        );
    }

    #[test]
    fn static_manifest_requires_windows_crt_mode_and_validates_bundle() {
        let mut manifest: StaticSdkManifest = serde_json::from_str(sample_manifest_json()).unwrap();
        manifest.platform = "windows-x64".into();
        manifest.engine = "Lynx.lib".into();
        let missing_crt = manifest
            .validate("windows", "x86_64", "Lynx.lib", Path::new("/tmp"))
            .unwrap_err();
        assert!(missing_crt.contains("crt_mode"));
        manifest.requirements.crt_mode = Some("bad".into());
        manifest.requirements.cpp_runtime = Some("msvcprt".into());
        assert!(
            manifest
                .validate("windows", "x86_64", "Lynx.lib", Path::new("/tmp"))
                .unwrap_err()
                .contains("unsupported static SDK CRT mode")
        );
        manifest.requirements.crt_mode = Some("md".into());
        manifest.requirements.cpp_runtime = None;
        assert!(
            manifest
                .validate("windows", "x86_64", "Lynx.lib", Path::new("/tmp"))
                .unwrap_err()
                .contains("cpp_runtime")
        );
        manifest.requirements.cpp_runtime = Some("libcpmt".into());
        assert!(
            manifest
                .validate("windows", "x86_64", "Lynx.lib", Path::new("/tmp"))
                .unwrap_err()
                .contains("requires `cpp_runtime = msvcprt`")
        );
        manifest.requirements.cpp_runtime = Some("msvcprt".into());
        manifest.requirements.bundled_libs = vec!["c++".into()];
        let bundle_dir =
            env::temp_dir().join(format!("lynx-sdk-bundle-test-{}", std::process::id()));
        fs::create_dir_all(&bundle_dir).unwrap();
        fs::write(bundle_dir.join("c++.lib"), b"test").unwrap();
        manifest
            .validate("windows", "x86_64", "Lynx.lib", &bundle_dir)
            .unwrap();
        let _ = fs::remove_dir_all(&bundle_dir);
    }

    #[test]
    fn tar_entry_validation_rejects_traversal() {
        for bad in [
            "/abs",
            "../escape",
            "dir/../../x",
            "a\\b",
            "C:drive",
            "./x",
            "",
        ] {
            assert!(validate_tar_entry_path(bad).is_err(), "accepted {bad:?}");
        }
        for good in ["libLynx.a", "dir/manifest.json", "dir/", "a-b_c.dat"] {
            assert!(validate_tar_entry_path(good).is_ok(), "rejected {good:?}");
        }
    }

    #[test]
    fn tar_archive_validation_accepts_regular_files() {
        let dir = env::temp_dir().join(format!("lynx-sdk-tar-test-{}", std::process::id()));
        let payload = dir.join("payload");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&payload).unwrap();
        fs::write(payload.join("libLynx.a"), b"test").unwrap();
        let archive = dir.join("valid.tar.gz");
        let status = Command::new("tar")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(&payload)
            .arg("libLynx.a")
            .status()
            .unwrap();
        assert!(status.success());
        validate_tar_archive(&archive).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink("libLynx.a", payload.join("escape")).unwrap();
            let symlink_archive = dir.join("symlink.tar.gz");
            let status = Command::new("tar")
                .arg("-czf")
                .arg(&symlink_archive)
                .arg("-C")
                .arg(&payload)
                .arg("escape")
                .status()
                .unwrap();
            assert!(status.success());
            let err = validate_tar_archive(&symlink_archive).unwrap_err();
            assert!(err.contains("non-regular"), "unexpected error: {err}");
        }
        let _ = fs::remove_dir_all(&dir);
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
