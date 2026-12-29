use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::PathBuf;
use std::sync::OnceLock;

const BYTES: &[u8] = include_bytes!(env!("LYNX_HOST_OUT_ICU"));

/// Materializes the embedded `icudtl.dat` bytes at a private temporary path.
///
/// We never write through an existing path: a same-length pre-existing file is
/// only reused after verifying its full contents, and new files are created
/// with `create_new` (0600 on Unix) under a process-specific name so a
/// predictable symlink in a shared temp directory cannot redirect the write.
pub(crate) fn data_path() -> Option<PathBuf> {
    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    PATH.get_or_init(materialize).clone()
}

fn content_hash() -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &byte in BYTES {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn has_matching_contents(path: &std::path::Path) -> bool {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if !metadata.file_type().is_file() || metadata.len() != BYTES.len() as u64 {
        return false;
    }
    std::fs::read(path).is_ok_and(|contents| contents == BYTES)
}

fn create_new_file(path: &std::path::Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn materialize() -> Option<PathBuf> {
    let temp_dir = std::env::temp_dir();
    let hash = content_hash();
    let shared = temp_dir.join(format!("lynx-icudtl-{hash:016x}.dat"));
    match create_new_file(&shared) {
        Ok(mut file) => {
            if let Err(err) = file.write_all(BYTES).and_then(|()| file.sync_all()) {
                let _ = std::fs::remove_file(&shared);
                eprintln!(
                    "warning: failed to write embedded ICU data to {}: {err}",
                    shared.display()
                );
                return None;
            }
            return Some(shared);
        }
        Err(err) if err.kind() == ErrorKind::AlreadyExists => {
            if has_matching_contents(&shared) {
                return Some(shared);
            }
        }
        Err(err) => {
            eprintln!(
                "warning: failed to create embedded ICU data file {}: {err}",
                shared.display()
            );
            return None;
        }
    }

    // The deterministic path is occupied by different contents or a symlink;
    // never overwrite it. Fall back to a process-specific create_new path.
    let pid = std::process::id();
    for attempt in 0..64u32 {
        let candidate = temp_dir.join(format!("lynx-icudtl-{hash:016x}-{pid}-{attempt}.dat"));
        match create_new_file(&candidate) {
            Ok(mut file) => {
                if let Err(err) = file.write_all(BYTES).and_then(|()| file.sync_all()) {
                    let _ = std::fs::remove_file(&candidate);
                    eprintln!(
                        "warning: failed to write embedded ICU data to {}: {err}",
                        candidate.display()
                    );
                    return None;
                }
                return Some(candidate);
            }
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => {
                eprintln!(
                    "warning: failed to create embedded ICU data file {}: {err}",
                    candidate.display()
                );
                return None;
            }
        }
    }
    eprintln!(
        "warning: could not allocate a private temporary path for embedded ICU data in {}",
        temp_dir.display()
    );
    None
}
