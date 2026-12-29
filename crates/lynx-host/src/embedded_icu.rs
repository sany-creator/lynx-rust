use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const BYTES: &[u8] = include_bytes!(env!("LYNX_HOST_OUT_ICU"));

/// Materializes the embedded `icudtl.dat` bytes in a per-user private directory.
///
/// The file is written to a unique `.tmp` via `create_new` (0600 on Unix),
/// synced, and atomically renamed to its content-addressed final name. Existing
/// final files are reused only after verifying their full contents; shared
/// temp paths are never written through, so symlinks cannot redirect the write.
/// The cached path is revalidated so temp-directory cleanup does not leave a
/// deleted path cached forever; materialization failures are retried on demand.
/// On docs.rs (`DOCS_RS`), build.rs supplies an empty placeholder payload because
/// rustdoc does not link or run the binary.
pub(crate) fn data_path() -> Option<PathBuf> {
    static PATH: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
    let mut cached = PATH
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(path) = cached.as_ref()
        && path.is_file()
    {
        return Some(path.clone());
    }
    let path = materialize();
    *cached = path.clone();
    path
}

fn content_hash() -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &byte in BYTES {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(unix)]
fn current_uid() -> u32 {
    unsafe extern "C" {
        fn geteuid() -> u32;
    }
    // SAFETY: `geteuid` has no preconditions and only reads process credentials.
    unsafe { geteuid() }
}

#[cfg(unix)]
fn is_private_directory(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return false;
    };
    metadata.file_type().is_dir() && metadata.uid() == current_uid() && metadata.mode() & 0o077 == 0
}

#[cfg(unix)]
fn create_private_directory(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o700).create(path)
}

#[cfg(unix)]
fn private_directory_in(base: &Path) -> Option<PathBuf> {
    let uid = current_uid();
    let stable = base.join(format!("lynx-host-{uid}"));
    if is_private_directory(&stable) {
        return Some(stable);
    }
    match create_private_directory(&stable) {
        Ok(()) if is_private_directory(&stable) => return Some(stable),
        Ok(()) => {}
        Err(err) if err.kind() == ErrorKind::AlreadyExists => {}
        Err(err) => {
            eprintln!(
                "warning: failed to create private ICU directory {}: {err}",
                stable.display()
            );
        }
    }
    // The stable per-user path is occupied by a foreign directory or
    // symlink; fall back to a process-specific private directory.
    let fallback = base.join(format!("lynx-host-{uid}-{}", std::process::id()));
    if is_private_directory(&fallback) {
        return Some(fallback);
    }
    match create_private_directory(&fallback) {
        Ok(()) if is_private_directory(&fallback) => Some(fallback),
        Ok(()) => None,
        Err(err) if err.kind() == ErrorKind::AlreadyExists => {
            is_private_directory(&fallback).then_some(fallback)
        }
        Err(err) => {
            eprintln!(
                "warning: failed to create private ICU directory {}: {err}",
                fallback.display()
            );
            None
        }
    }
}

#[cfg(not(unix))]
fn is_plain_directory(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|metadata| metadata.file_type().is_dir())
        .unwrap_or(false)
}

fn private_directory() -> Option<PathBuf> {
    #[cfg(unix)]
    {
        let mut bases = Vec::new();
        if let Some(xdg) = std::env::var_os("XDG_RUNTIME_DIR").filter(|value| !value.is_empty()) {
            bases.push(PathBuf::from(xdg));
        }
        let temp = std::env::temp_dir();
        if !bases.iter().any(|base| base == &temp) {
            bases.push(temp);
        }
        bases.iter().find_map(|base| private_directory_in(base))
    }
    #[cfg(not(unix))]
    {
        let dir = std::env::temp_dir().join("lynx-host");
        if is_plain_directory(&dir) {
            return Some(dir);
        }
        match fs::create_dir(&dir) {
            Ok(()) if is_plain_directory(&dir) => Some(dir),
            Ok(()) => None,
            Err(err) if err.kind() == ErrorKind::AlreadyExists && is_plain_directory(&dir) => {
                Some(dir)
            }
            Err(err) => {
                eprintln!(
                    "warning: failed to create private ICU directory {}: {err}",
                    dir.display()
                );
                None
            }
        }
    }
}

fn has_matching_contents(path: &Path) -> bool {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return false;
    };
    if !metadata.file_type().is_file() || metadata.len() != BYTES.len() as u64 {
        return false;
    }
    fs::read(path).is_ok_and(|contents| contents == BYTES)
}

fn create_new_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn write_temporary_file(dir: &Path, hash: u64) -> io::Result<PathBuf> {
    let pid = std::process::id();
    for attempt in 0..64u32 {
        let candidate = dir.join(format!(".icudtl-{hash:016x}-{pid}-{attempt}.tmp"));
        match create_new_file(&candidate) {
            Ok(mut file) => {
                if let Err(err) = file.write_all(BYTES).and_then(|()| file.sync_all()) {
                    drop(file);
                    let _ = fs::remove_file(&candidate);
                    return Err(err);
                }
                return Ok(candidate);
            }
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(
        ErrorKind::AlreadyExists,
        "could not allocate a unique temporary ICU file",
    ))
}

fn materialize() -> Option<PathBuf> {
    let dir = private_directory()?;
    let hash = content_hash();
    let target = dir.join(format!("icudtl-{hash:016x}.dat"));
    if has_matching_contents(&target) {
        return Some(target);
    }

    let mut last_err = None;
    for _ in 0..4 {
        let temp = match write_temporary_file(&dir, hash) {
            Ok(temp) => temp,
            Err(err) => {
                eprintln!(
                    "warning: failed to write embedded ICU data in {}: {err}",
                    dir.display()
                );
                return None;
            }
        };
        match fs::rename(&temp, &target) {
            Ok(()) => return Some(target),
            Err(err) => {
                let _ = fs::remove_file(&temp);
                // Another process may have installed a valid file concurrently.
                if has_matching_contents(&target) {
                    return Some(target);
                }
                // On Windows rename cannot replace an existing file; remove the
                // invalid private file and retry. On Unix this is also safe
                // because the directory is private and the path is not a symlink
                // target being followed by rename.
                let _ = fs::remove_file(&target);
                last_err = Some(err);
            }
        }
    }
    eprintln!(
        "warning: failed to materialize embedded ICU data at {}: {}",
        target.display(),
        last_err
            .map(|err| err.to_string())
            .unwrap_or_else(|| "unknown error".to_string())
    );
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn materializes_payload_and_reuses_verified_file() {
        let first = data_path().expect("embedded ICU data should materialize");
        assert!(first.is_file());
        assert_eq!(fs::read(&first).unwrap(), BYTES);
        let second = data_path().expect("embedded ICU data should be cached");
        assert_eq!(first, second);
    }

    #[cfg(unix)]
    #[test]
    fn private_directory_check_enforces_owner_only_mode() {
        use std::os::unix::fs::PermissionsExt;

        let dir =
            std::env::temp_dir().join(format!("lynx-icu-private-dir-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!is_private_directory(&dir));
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(is_private_directory(&dir));
        let _ = fs::remove_dir_all(&dir);
    }
}
