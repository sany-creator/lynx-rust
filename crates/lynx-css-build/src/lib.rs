use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

fn host_platform() -> Option<(&'static str, &'static str)> {
    match (env::consts::OS, env::consts::ARCH) {
        ("macos", "aarch64") => Some(("macos-arm64", "lynx-cssc")),
        ("macos", "x86_64") => Some(("macos-x86_64", "lynx-cssc")),
        ("linux", "x86_64") => Some(("linux-x86_64", "lynx-cssc")),
        ("linux", "aarch64") => Some(("linux-arm64", "lynx-cssc")),
        ("windows", "x86_64") => Some(("windows-x64", "lynx-cssc.exe")),
        _ => None,
    }
}

fn cached_compiler(cache_root: &Path) -> Option<PathBuf> {
    let (platform, binary) = host_platform()?;
    let candidate = cache_root
        .join("lynx-sdk")
        .join("current")
        .join(format!("host-{platform}"))
        .join(binary);
    candidate.is_file().then_some(candidate)
}

fn emit_compiler_env_directives() {
    println!("cargo:rerun-if-env-changed=LYNX_CSSC");
    println!("cargo:rerun-if-env-changed=LYNX_CACHE_DIR");
}

fn resolve_workspace_compiler(manifest_dir: &Path) -> Result<PathBuf, String> {
    let mut dir = Some(manifest_dir);
    while let Some(cur) = dir {
        if let Some(candidate) = cached_compiler(&cur.join(".deps")) {
            return Ok(candidate);
        }
        for rel in [
            "third_party/lynx/out/clay_macos/lynx-cssc",
            "third_party/lynx/out/clay_linux/lynx-cssc",
            "third_party/lynx/out/lynx-cssc/lynx-cssc",
            "third_party/lynx/out/lynx-cssc/lynx-cssc.exe",
        ] {
            let candidate = cur.join(rel);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
        dir = cur.parent();
    }
    Err(
        "lynx-cssc host compiler not found: set LYNX_CSSC to a lynx-cssc executable, run ./scripts/fetch-lynx-sdk.sh to fetch the prebuilt SDK host tool, or build third_party/lynx/out/lynx-cssc/lynx-cssc"
            .into(),
    )
}

fn resolve_compiler(manifest_dir: &Path) -> Result<PathBuf, String> {
    if let Some(env_path) = env::var_os("LYNX_CSSC")
        && !env_path.is_empty()
    {
        return Ok(PathBuf::from(env_path));
    }
    if let Some(cache_dir) = env::var_os("LYNX_CACHE_DIR")
        && !cache_dir.is_empty()
        && let Some(candidate) = cached_compiler(Path::new(&cache_dir))
    {
        return Ok(candidate);
    }
    resolve_workspace_compiler(manifest_dir)
}

pub fn compile(
    input: impl AsRef<Path>,
    class: &str,
    output: impl AsRef<Path>,
) -> Result<PathBuf, String> {
    emit_compiler_env_directives();
    let manifest_dir = env::var_os("CARGO_MANIFEST_DIR")
        .ok_or("CARGO_MANIFEST_DIR is unavailable outside a Cargo build script")?;
    let out_dir =
        env::var_os("OUT_DIR").ok_or("OUT_DIR is unavailable outside a Cargo build script")?;
    let compiler = resolve_compiler(Path::new(&manifest_dir))?;

    compile_with(
        compiler,
        manifest_dir,
        out_dir,
        input.as_ref(),
        class,
        output.as_ref(),
    )
}

/// Compiles a standard unscoped CSS file into a Lynx binary CSS fragment
/// (`application/vnd.lynx.css-fragment+v1`) inside Cargo's `OUT_DIR`.
pub fn compile_global(
    input: impl AsRef<Path>,
    output: impl AsRef<Path>,
) -> Result<PathBuf, String> {
    emit_compiler_env_directives();
    let manifest_dir = env::var_os("CARGO_MANIFEST_DIR")
        .ok_or("CARGO_MANIFEST_DIR is unavailable outside a Cargo build script")?;
    let out_dir =
        env::var_os("OUT_DIR").ok_or("OUT_DIR is unavailable outside a Cargo build script")?;
    let compiler = resolve_compiler(Path::new(&manifest_dir))?;

    compile_inner(
        compiler,
        manifest_dir,
        out_dir,
        input.as_ref(),
        None,
        output.as_ref(),
    )
}

pub fn compile_with(
    compiler: impl AsRef<Path>,
    manifest_dir: impl AsRef<Path>,
    out_dir: impl AsRef<Path>,
    input: impl AsRef<Path>,
    class: &str,
    output: impl AsRef<Path>,
) -> Result<PathBuf, String> {
    compile_inner(compiler, manifest_dir, out_dir, input, Some(class), output)
}

fn compile_inner(
    compiler: impl AsRef<Path>,
    manifest_dir: impl AsRef<Path>,
    out_dir: impl AsRef<Path>,
    input: impl AsRef<Path>,
    class: Option<&str>,
    output: impl AsRef<Path>,
) -> Result<PathBuf, String> {
    let manifest_dir = manifest_dir.as_ref();
    let input = input.as_ref();
    let input = if input.is_absolute() {
        input.to_owned()
    } else {
        manifest_dir.join(input)
    };
    let output = output.as_ref();
    if output.components().count() != 1
        || !matches!(output.components().next(), Some(Component::Normal(_)))
    {
        return Err("output must be a file name without directory components".into());
    }
    let compiler = compiler.as_ref();
    if !compiler.is_absolute() {
        return Err("LYNX_CSSC must be an absolute path".into());
    }

    println!("cargo:rerun-if-changed={}", input.display());
    println!("cargo:rerun-if-changed={}", compiler.display());

    let css = fs::read_to_string(&input)
        .map_err(|error| format!("failed to read {}: {error}", input.display()))?;
    let rules = match class {
        Some(c) => stylist_lynx_cssc::convert(&css, c)?,
        None => stylist_lynx_cssc::convert_global(&css)?,
    };
    let out_dir = out_dir.as_ref();
    fs::create_dir_all(out_dir)
        .map_err(|error| format!("failed to create {}: {error}", out_dir.display()))?;
    let output = out_dir.join(output);
    let temporary_output = with_suffix(&output, ".tmp");
    let rules_path = with_suffix(&output, ".rules.json");
    let mut json = serde_json::to_string_pretty(&rules)
        .map_err(|error| format!("failed to serialize ruleList: {error}"))?;
    json.push('\n');
    fs::write(&rules_path, json)
        .map_err(|error| format!("failed to write {}: {error}", rules_path.display()))?;
    for stale in [&output, &temporary_output] {
        if let Err(error) = fs::remove_file(stale)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            return Err(format!("failed to remove {}: {error}", stale.display()));
        }
    }

    let status = Command::new(compiler)
        .arg("--input")
        .arg(&rules_path)
        .arg("--output")
        .arg(&temporary_output)
        .status()
        .map_err(|error| format!("failed to run {}: {error}", compiler.display()))?;
    if !status.success() {
        return Err(format!("{} failed with {status}", compiler.display()));
    }
    if !temporary_output.is_file()
        || fs::metadata(&temporary_output)
            .map_err(|error| format!("failed to inspect {}: {error}", temporary_output.display()))?
            .len()
            == 0
    {
        return Err(format!(
            "{} did not produce a non-empty fragment",
            compiler.display()
        ));
    }
    fs::rename(&temporary_output, &output).map_err(|error| {
        format!(
            "failed to move {} to {}: {error}",
            temporary_output.display(),
            output.display()
        )
    })?;

    Ok(output)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut file_name = path
        .file_name()
        .expect("validated output has a file name")
        .to_os_string();
    file_name.push(suffix);
    path.with_file_name(file_name)
}

#[cfg(test)]
mod tests {
    use std::fs;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    use super::{compile_with, host_platform, resolve_workspace_compiler};

    #[cfg(unix)]
    #[test]
    fn compiles_css_into_the_requested_out_dir() {
        let temp = std::env::temp_dir().join(format!(
            "lynx-css-build-{}-{}",
            std::process::id(),
            std::thread::current().name().unwrap_or("test")
        ));
        let _ = fs::remove_dir_all(&temp);
        fs::create_dir_all(temp.join("styles")).unwrap();
        fs::write(temp.join("styles/app.css"), "width: 123px;\n").unwrap();
        let compiler = temp.join("lynx-cssc");
        fs::write(
            &compiler,
            "#!/bin/sh\nwhile [ $# -gt 0 ]; do\n  case \"$1\" in\n    --input) input=$2; shift 2 ;;\n    --output) output=$2; shift 2 ;;\n    *) exit 2 ;;\n  esac\ndone\ncp \"$input\" \"$output\"\n",
        )
        .unwrap();
        fs::set_permissions(&compiler, fs::Permissions::from_mode(0o755)).unwrap();

        let output = compile_with(
            &compiler,
            &temp,
            temp.join("out"),
            "styles/app.css",
            "app",
            "app.lynxcss",
        )
        .unwrap();

        let fragment = fs::read_to_string(output).unwrap();
        assert!(fragment.contains("\"value\": \".app\""));
        assert!(fragment.contains("\"name\": \"width\""));
        fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn rejects_output_paths_outside_out_dir() {
        let error = compile_with(
            "lynx-cssc",
            ".",
            "out",
            "style.css",
            "app",
            "../app.lynxcss",
        )
        .unwrap_err();
        assert!(error.contains("file name"));
    }

    #[test]
    fn resolves_prebuilt_sdk_host_compiler() {
        let Some((platform, binary)) = host_platform() else {
            return;
        };
        let temp = std::env::temp_dir().join(format!(
            "lynx-css-build-sdk-{}-{}",
            std::process::id(),
            std::thread::current().name().unwrap_or("test")
        ));
        let _ = fs::remove_dir_all(&temp);
        let manifest_dir = temp.join("examples/app");
        fs::create_dir_all(&manifest_dir).unwrap();
        let compiler = temp
            .join(".deps/lynx-sdk/current")
            .join(format!("host-{platform}"))
            .join(binary);
        fs::create_dir_all(compiler.parent().unwrap()).unwrap();
        fs::write(&compiler, "host tool").unwrap();

        assert_eq!(resolve_workspace_compiler(&manifest_dir).unwrap(), compiler);
        fs::remove_dir_all(temp).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn rejects_success_without_a_fresh_fragment() {
        let temp =
            std::env::temp_dir().join(format!("lynx-css-build-stale-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        fs::create_dir_all(temp.join("out")).unwrap();
        fs::write(temp.join("style.css"), "width: 123px;\n").unwrap();
        fs::write(temp.join("out/app.lynxcss"), "stale").unwrap();
        let compiler = temp.join("lynx-cssc");
        fs::write(&compiler, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&compiler, fs::Permissions::from_mode(0o755)).unwrap();

        let error = compile_with(
            &compiler,
            &temp,
            temp.join("out"),
            "style.css",
            "app",
            "app.lynxcss",
        )
        .unwrap_err();

        assert!(error.contains("did not produce"));
        assert!(!temp.join("out/app.lynxcss").exists());
        fs::remove_dir_all(temp).unwrap();
    }
}
