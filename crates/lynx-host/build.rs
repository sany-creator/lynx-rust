use std::env;
use std::path::PathBuf;

use lynx_build_support::is_truthy_env;
use lynx_build_support::sdk::{FetchOptions, emit_sdk_env_directives, ensure_desktop_runtime};

fn main() {
    emit_sdk_env_directives();

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if !matches!(target_os.as_str(), "macos" | "linux" | "windows") {
        return;
    }
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_default());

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
