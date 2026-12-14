//! Shared native-artifact build helpers used by `lynx-host` and `lynx-wasm` build scripts.
//!
//! Centralizes environment flags (`LYNX_OFFLINE`, `LYNX_CACHE_DIR`), workspace cache discovery,
//! checksum verification, and GitHub release downloads so both native dependencies follow the
//! same resolution and offline behavior.

#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Returns true when environment variable `name` is set to a truthy value (`1`, `true`, `yes`).
pub fn is_truthy_env(name: &str) -> bool {
    matches!(
        env::var(name).ok().as_deref(),
        Some("1" | "true" | "TRUE" | "yes" | "YES")
    )
}

/// True when build scripts must not access the network.
pub fn offline() -> bool {
    is_truthy_env("LYNX_OFFLINE") || is_truthy_env("CARGO_NET_OFFLINE")
}

/// Walks up from `manifest_dir` to locate the Cargo workspace root.
pub fn workspace_root(manifest_dir: &Path) -> Option<PathBuf> {
    for ancestor in manifest_dir.ancestors() {
        let manifest = ancestor.join("Cargo.toml");
        let Ok(contents) = fs::read_to_string(&manifest) else {
            continue;
        };
        if contents.lines().any(|line| line.trim() == "[workspace]") {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

/// Returns the shared native-artifact cache directory.
///
/// Resolution order: `LYNX_CACHE_DIR`, then `<workspace>/.deps`, then `$OUT_DIR/native-deps`
/// for standalone crate builds.
pub fn cache_dir(manifest_dir: &Path) -> PathBuf {
    if let Ok(dir) = env::var("LYNX_CACHE_DIR")
        && !dir.is_empty()
    {
        return PathBuf::from(dir);
    }
    if let Some(root) = workspace_root(manifest_dir) {
        return root.join(".deps");
    }
    env::var_os("OUT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir)
        .join("native-deps")
}

/// Computes the lowercase SHA-256 hex digest of a file.
pub fn sha256_file(path: &Path) -> Result<String, String> {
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

/// Extracts the checksum entry for `asset_name` from a `SHA256SUMS.txt` file body.
pub fn parse_sha256_entry(contents: &str, asset_name: &str) -> Option<String> {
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

/// Downloads `url` to `dest` with `curl`, retrying transient failures.
pub fn download_file(url: &str, dest: &Path) -> Result<(), String> {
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
    if let Ok(token) = env::var("GITHUB_TOKEN")
        && !token.is_empty()
    {
        cmd.arg("-H").arg(format!("Authorization: Bearer {token}"));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sha256sum_entries() {
        let body = "abc123  foo.tar.gz\ndef456 *bar.zip\n";
        assert_eq!(
            parse_sha256_entry(body, "foo.tar.gz"),
            Some("abc123".into())
        );
        assert_eq!(parse_sha256_entry(body, "bar.zip"), Some("def456".into()));
        assert_eq!(parse_sha256_entry(body, "missing"), None);
    }
}
