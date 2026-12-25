//! Workspace tasks exposed through Cargo aliases.
//!
//! Run `cargo package-macos --help` or `cargo xtask package-macos --help`.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use lynx_build_support::is_truthy_env;
use lynx_build_support::sdk::{
    FetchOptions, ensure_android_runtime, ensure_desktop_runtime, ensure_host_cssc,
};

const USAGE: &str = "\
Usage: cargo package-macos [options] [-- <extra cargo build args>]
       cargo xtask package-macos [options] [-- <extra cargo build args>]
       cargo xtask fetch-sdk [--platform <macos|linux|windows|android|all>] [--print-dir]

Tasks:
  package-macos           Builds a self-contained macOS `.app` bundle containing the executable,
                          `libLynx.dylib`, and `icudtl.dat`.
  fetch-sdk               Fetches prebuilt Lynx SDK runtime artifacts and host `lynx-cssc` into
                          the configured SDK cache (`LYNX_CACHE_DIR`, default `.deps` in this repo).

package-macos options:
  --package <name>        Cargo package to build (default: lynx-dioxus-calculator)
  --bin <name>            Binary name (default: package name)
  --app-name <name>       Bundle name (default: binary name)
  --bundle-id <id>        CFBundleIdentifier (default: com.lynx.rust.<app-slug>)
  --version <ver>         CFBundleShortVersionString (default: workspace version)
  --profile <name>        Cargo profile: release or debug (default: release)
  --output-dir <dir>      Output directory (default: <target>/macos-package)
  --features <list>       Forwarded as `--features <list>` to cargo build
  --dylib <path>          Explicit libLynx.dylib (default: LYNX_DYLIB_PATH or SDK cache)
  --icu <path>            Explicit icudtl.dat (default: LYNX_ICU_DATA_PATH or SDK cache)
  --icon <path>           Optional .icns file copied into Contents/Resources
  --sign-identity <id>    codesign identity (default: \"-\" ad-hoc)
  --skip-build            Reuse an already built executable
  --skip-sign             Do not run codesign
  --run                   Launch the packaged executable after building
  -h, --help              Show this help

fetch-sdk options:
  --platform <name>       macos | linux | windows | android | all (default: host OS)
  --print-dir             Print the resolved artifact root directory to stdout (single platform)

Environment:
  LYNX_CACHE_DIR, LYNX_DYLIB_PATH, LYNX_ICU_DATA_PATH, LYNX_CSSC, LYNX_OFFLINE,
  LYNX_SDK_NO_AUTO_FETCH, LYNX_SDK_REPO, LYNX_SDK_TAG, CARGO_TARGET_DIR.

Examples:
  cargo package-macos
  cargo package-macos --package lynx-dialect-demo --app-name \"Lynx Dialect Demo\"
  cargo xtask fetch-sdk --platform android --print-dir
";

#[derive(Debug, Clone, PartialEq, Eq)]
struct Config {
    package: String,
    bin_name: Option<String>,
    app_name: Option<String>,
    bundle_id: Option<String>,
    version: Option<String>,
    profile: String,
    output_dir: Option<PathBuf>,
    features: Option<String>,
    dylib: Option<PathBuf>,
    icu: Option<PathBuf>,
    icon: Option<PathBuf>,
    sign_identity: String,
    skip_build: bool,
    skip_sign: bool,
    run_after: bool,
    extra_cargo_args: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            package: "lynx-dioxus-calculator".to_owned(),
            bin_name: None,
            app_name: None,
            bundle_id: None,
            version: None,
            profile: "release".to_owned(),
            output_dir: None,
            features: None,
            dylib: None,
            icu: None,
            icon: None,
            sign_identity: "-".to_owned(),
            skip_build: false,
            skip_sign: false,
            run_after: false,
            extra_cargo_args: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FetchSdkConfig {
    platform: String,
    print_dir: bool,
}

enum ParsedArgs {
    Help,
    Run(Box<Config>),
    FetchSdk(FetchSdkConfig),
}

fn main() {
    if let Err(err) = run() {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = env::args().skip(1).collect();
    match parse_args(&args)? {
        ParsedArgs::Help => {
            print!("{USAGE}");
            Ok(())
        }
        ParsedArgs::Run(config) => package_macos(&config),
        ParsedArgs::FetchSdk(config) => fetch_sdk(&config),
    }
}

fn parse_args(args: &[String]) -> Result<ParsedArgs, String> {
    let Some(task) = args.first() else {
        return Err(
            "missing task name (expected `package-macos` or `fetch-sdk`; try `cargo xtask --help`)"
                .into(),
        );
    };
    match task.as_str() {
        "-h" | "--help" | "help" => return Ok(ParsedArgs::Help),
        "package-macos" => {}
        "fetch-sdk" => return parse_fetch_sdk_args(&args[1..]),
        other => {
            return Err(format!(
                "unknown task `{other}` (expected `package-macos` or `fetch-sdk`)"
            ));
        }
    }

    let mut config = Config::default();
    let mut index = 1;
    while index < args.len() {
        let arg = &args[index];
        match arg.as_str() {
            "--package" => config.package = take_value(args, &mut index, arg)?,
            "--bin" => config.bin_name = Some(take_value(args, &mut index, arg)?),
            "--app-name" => config.app_name = Some(take_value(args, &mut index, arg)?),
            "--bundle-id" => config.bundle_id = Some(take_value(args, &mut index, arg)?),
            "--version" => config.version = Some(take_value(args, &mut index, arg)?),
            "--profile" => config.profile = take_value(args, &mut index, arg)?,
            "--output-dir" => {
                config.output_dir = Some(PathBuf::from(take_value(args, &mut index, arg)?));
            }
            "--features" => config.features = Some(take_value(args, &mut index, arg)?),
            "--dylib" => config.dylib = Some(PathBuf::from(take_value(args, &mut index, arg)?)),
            "--icu" => config.icu = Some(PathBuf::from(take_value(args, &mut index, arg)?)),
            "--icon" => config.icon = Some(PathBuf::from(take_value(args, &mut index, arg)?)),
            "--sign-identity" => config.sign_identity = take_value(args, &mut index, arg)?,
            "--skip-build" => config.skip_build = true,
            "--skip-sign" => config.skip_sign = true,
            "--run" => config.run_after = true,
            "-h" | "--help" => return Ok(ParsedArgs::Help),
            "--" => {
                config.extra_cargo_args = args[index + 1..].to_vec();
                break;
            }
            other => {
                return Err(format!(
                    "unknown argument: {other} (try `cargo package-macos --help`)"
                ));
            }
        }
        index += 1;
    }

    Ok(ParsedArgs::Run(Box::new(config)))
}

fn parse_fetch_sdk_args(args: &[String]) -> Result<ParsedArgs, String> {
    let mut platform = match env::consts::OS {
        "macos" => "macos",
        "windows" => "windows",
        _ => "linux",
    }
    .to_owned();
    let mut print_dir = false;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        match arg.as_str() {
            "--platform" => platform = take_value(args, &mut index, arg)?,
            "--print-dir" => print_dir = true,
            "-h" | "--help" => return Ok(ParsedArgs::Help),
            other => {
                return Err(format!(
                    "unknown argument for fetch-sdk: {other} (try `cargo xtask fetch-sdk --help`)"
                ));
            }
        }
        index += 1;
    }
    if print_dir && platform == "all" {
        return Err("--print-dir cannot be used with --platform all".into());
    }
    Ok(ParsedArgs::FetchSdk(FetchSdkConfig {
        platform,
        print_dir,
    }))
}

fn fetch_sdk(config: &FetchSdkConfig) -> Result<(), String> {
    let root = workspace_root();
    let opts = FetchOptions::default();

    let resolved_dir: Option<PathBuf> = match config.platform.as_str() {
        "macos" => {
            let paths = ensure_desktop_runtime(&root, "macos", env::consts::ARCH, opts)?;
            let _ = ensure_host_cssc(&root, opts);
            paths.dylib.parent().map(Path::to_path_buf)
        }
        "macos-arm64" => {
            let paths = ensure_desktop_runtime(&root, "macos", "aarch64", opts)?;
            paths.dylib.parent().map(Path::to_path_buf)
        }
        "macos-x86_64" => {
            let paths = ensure_desktop_runtime(&root, "macos", "x86_64", opts)?;
            paths.dylib.parent().map(Path::to_path_buf)
        }
        "linux" => {
            let paths = ensure_desktop_runtime(&root, "linux", env::consts::ARCH, opts)?;
            let _ = ensure_host_cssc(&root, opts);
            paths.dylib.parent().map(Path::to_path_buf)
        }
        "linux-x86_64" => {
            let paths = ensure_desktop_runtime(&root, "linux", "x86_64", opts)?;
            paths.dylib.parent().map(Path::to_path_buf)
        }
        "linux-arm64" => {
            let paths = ensure_desktop_runtime(&root, "linux", "aarch64", opts)?;
            paths.dylib.parent().map(Path::to_path_buf)
        }
        "windows" => {
            let paths = ensure_desktop_runtime(&root, "windows", "x86_64", opts)?;
            let _ = ensure_host_cssc(&root, opts);
            paths.dylib.parent().map(Path::to_path_buf)
        }
        "android" => {
            let paths = ensure_android_runtime(opts)?;
            Some(paths.root)
        }
        "all" => {
            let _ = ensure_desktop_runtime(&root, "macos", "aarch64", opts)?;
            let _ = ensure_desktop_runtime(&root, "linux", "x86_64", opts)?;
            let _ = ensure_desktop_runtime(&root, "windows", "x86_64", opts)?;
            let _ = ensure_android_runtime(opts)?;
            let _ = ensure_host_cssc(&root, opts);
            None
        }
        other => {
            return Err(format!(
                "invalid --platform `{other}` (expected macos, linux, windows, android, or all)"
            ));
        }
    };

    if config.print_dir {
        if let Some(dir) = resolved_dir {
            println!("{}", dir.display());
        }
    } else if let Some(dir) = resolved_dir {
        eprintln!("==> Lynx SDK ready at {}", dir.display());
    }
    Ok(())
}

fn take_value(args: &[String], index: &mut usize, flag: &str) -> Result<String, String> {
    *index += 1;
    args.get(*index)
        .cloned()
        .ok_or_else(|| format!("{flag} requires a value"))
}

fn package_macos(config: &Config) -> Result<(), String> {
    if env::consts::OS != "macos" {
        return Err("macOS packaging must run on macOS (codesign, .app bundle)".into());
    }

    let root = workspace_root();
    if !root.join("Cargo.toml").is_file() {
        return Err(format!("Cargo.toml not found under {}", root.display()));
    }

    let bin_name = config
        .bin_name
        .clone()
        .unwrap_or_else(|| config.package.clone());
    validate_path_component(&bin_name, "binary name")?;
    let app_name = config.app_name.clone().unwrap_or_else(|| bin_name.clone());
    validate_path_component(&app_name, "app name")?;
    if config.profile.is_empty() {
        return Err("profile must not be empty".into());
    }

    let version = match config.version.clone() {
        Some(version) => version,
        None => read_workspace_version(&root)?.unwrap_or_else(|| "1.0.0".to_owned()),
    };
    let bundle_id = config
        .bundle_id
        .clone()
        .unwrap_or_else(|| format!("com.lynx.rust.{}", slugify(&app_name)));

    let target_dir = resolve_target_dir(&root);
    let resolved_dylib =
        resolve_dylib(&root, &target_dir, &config.profile, config.dylib.as_deref())?;
    let resolved_icu = resolve_icu(
        &root,
        &target_dir,
        &config.profile,
        &resolved_dylib,
        config.icu.as_deref(),
    )?;
    if let Some(icon) = &config.icon {
        ensure_file(icon, "icon")?;
    }

    if !config.skip_build {
        build_package(&root, config)?;
    }

    let bin_src = target_dir.join(&config.profile).join(&bin_name);
    if !bin_src.is_file() {
        return Err(format!(
            "built binary not found: {} (check --package/--bin or run without --skip-build)",
            bin_src.display()
        ));
    }
    if !is_executable(&bin_src) {
        return Err(format!(
            "built binary is not executable: {}",
            bin_src.display()
        ));
    }

    let output_dir = match &config.output_dir {
        Some(dir) if dir.is_absolute() => dir.clone(),
        Some(dir) => env::current_dir()
            .map_err(|err| format!("failed to resolve current directory: {err}"))?
            .join(dir),
        None => target_dir.join("macos-package"),
    };
    fs::create_dir_all(&output_dir)
        .map_err(|err| format!("failed to create {}: {err}", output_dir.display()))?;
    let output_dir = output_dir
        .canonicalize()
        .map_err(|err| format!("failed to resolve {}: {err}", output_dir.display()))?;

    let app_bundle = output_dir.join(format!("{app_name}.app"));
    if app_bundle.exists() {
        fs::remove_dir_all(&app_bundle)
            .map_err(|err| format!("failed to remove {}: {err}", app_bundle.display()))?;
    }

    let contents = app_bundle.join("Contents");
    let macos_dir = contents.join("MacOS");
    let frameworks_dir = contents.join("Frameworks");
    let resources_dir = contents.join("Resources");
    for dir in [&macos_dir, &frameworks_dir, &resources_dir] {
        fs::create_dir_all(dir)
            .map_err(|err| format!("failed to create {}: {err}", dir.display()))?;
    }

    let exe_dst = macos_dir.join(&bin_name);
    let dylib_dst = frameworks_dir.join("libLynx.dylib");
    let icu_dst = resources_dir.join("icudtl.dat");
    copy_with_mode(&bin_src, &exe_dst, 0o755)?;
    copy_with_mode(&resolved_dylib, &dylib_dst, 0o755)?;
    copy_with_mode(&resolved_icu, &icu_dst, 0o644)?;

    let icon_entry = if let Some(icon) = &config.icon {
        copy_with_mode(icon, &resources_dir.join("AppIcon.icns"), 0o644)?;
        true
    } else {
        false
    };

    let plist_path = contents.join("Info.plist");
    let plist = render_info_plist(&app_name, &bin_name, &bundle_id, &version, icon_entry);
    fs::write(&plist_path, plist)
        .map_err(|err| format!("failed to write {}: {err}", plist_path.display()))?;

    let mut lint = Command::new("plutil");
    lint.arg("-lint").arg(&plist_path);
    run_checked(lint, "plutil -lint Info.plist")?;

    if !config.skip_sign {
        println!(
            "==> Signing {app_name}.app (identity: {})",
            config.sign_identity
        );
        for target in [&dylib_dst, &exe_dst, &app_bundle] {
            let mut sign = Command::new("codesign");
            sign.arg("--force")
                .arg("--sign")
                .arg(&config.sign_identity)
                .arg(target);
            run_checked(sign, &format!("codesign {}", target.display()))?;
        }
        let mut verify = Command::new("codesign");
        verify
            .arg("--verify")
            .arg("--deep")
            .arg("--strict")
            .arg(&app_bundle);
        run_checked(verify, "codesign --verify")?;
    }

    println!("==> Packaged {}", app_bundle.display());
    println!("    executable: {}", exe_dst.display());
    println!("    runtime:    {}", dylib_dst.display());
    println!("    icu data:   {}", icu_dst.display());

    if config.run_after {
        let status = Command::new(&exe_dst)
            .status()
            .map_err(|err| format!("failed to launch {}: {err}", exe_dst.display()))?;
        if !status.success() {
            return Err(format!("packaged app exited with {status}"));
        }
    }

    Ok(())
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask crate must live under the workspace root")
        .to_path_buf()
}

fn validate_path_component(value: &str, label: &str) -> Result<(), String> {
    if value.is_empty()
        || value == "."
        || value == ".."
        || value.contains('/')
        || value.contains('\\')
        || value.contains('\0')
    {
        return Err(format!(
            "{label} must be a single path component: {value:?}"
        ));
    }
    Ok(())
}

fn resolve_target_dir(root: &Path) -> PathBuf {
    match env::var_os("CARGO_TARGET_DIR").filter(|value| !value.is_empty()) {
        Some(value) => {
            let path = PathBuf::from(value);
            if path.is_absolute() {
                path
            } else {
                root.join(path)
            }
        }
        None => root.join("target"),
    }
}

fn read_workspace_version(root: &Path) -> Result<Option<String>, String> {
    let text = fs::read_to_string(root.join("Cargo.toml"))
        .map_err(|err| format!("failed to read workspace Cargo.toml: {err}"))?;
    Ok(parse_workspace_version(&text))
}

fn parse_workspace_version(text: &str) -> Option<String> {
    let mut in_section = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_section = trimmed == "[workspace.package]";
            continue;
        }
        if !in_section {
            continue;
        }
        let Some(rest) = trimmed.strip_prefix("version") else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix('=') else {
            continue;
        };
        let value = rest.trim();
        let Some(value) = value.strip_prefix('"') else {
            continue;
        };
        if let Some(value) = value.split('"').next() {
            return Some(value.to_owned());
        }
    }
    None
}

fn build_package(root: &Path, config: &Config) -> Result<(), String> {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
    let mut command = Command::new(cargo);
    command
        .current_dir(root)
        .arg("build")
        .arg("--manifest-path")
        .arg(root.join("Cargo.toml"))
        .arg("-p")
        .arg(&config.package);
    match config.profile.as_str() {
        "release" => {
            command.arg("--release");
        }
        "debug" => {}
        profile => {
            command.arg("--profile").arg(profile);
        }
    }
    if let Some(features) = &config.features {
        command.arg("--features").arg(features);
    }
    command.args(&config.extra_cargo_args);

    println!("==> Building {} ({})", config.package, config.profile);
    let status = command
        .status()
        .map_err(|err| format!("failed to run cargo build: {err}"))?;
    if !status.success() {
        return Err(format!("cargo build failed with {status}"));
    }
    Ok(())
}

fn resolve_dylib(
    root: &Path,
    target_dir: &Path,
    profile: &str,
    explicit: Option<&Path>,
) -> Result<PathBuf, String> {
    if let Some(path) = explicit {
        return ensure_file(path, "libLynx.dylib");
    }
    let opts = FetchOptions {
        allow_download: !is_truthy_env("CI"),
    };
    match ensure_desktop_runtime(root, "macos", env::consts::ARCH, opts) {
        Ok(paths) if paths.dylib.is_file() => Ok(paths.dylib),
        Ok(_) | Err(_) => find_out_dir_artifact(target_dir, profile, "libLynx.dylib")
            .ok_or_else(|| {
                "no macOS libLynx.dylib found; set LYNX_DYLIB_PATH or run `cargo xtask fetch-sdk --platform macos`"
                    .to_owned()
            }),
    }
}

fn resolve_icu(
    root: &Path,
    target_dir: &Path,
    profile: &str,
    dylib: &Path,
    explicit: Option<&Path>,
) -> Result<PathBuf, String> {
    if let Some(path) = explicit {
        return ensure_file(path, "icudtl.dat");
    }
    if let Some(path) = non_empty_env_path("LYNX_ICU_DATA_PATH") {
        return ensure_file(&path, "LYNX_ICU_DATA_PATH");
    }

    let mut candidates = Vec::new();
    if let Some(parent) = dylib.parent() {
        candidates.push(parent.join("icudtl.dat"));
    }
    candidates.push(root.join(".deps/lynx-sdk/current/macos/icudtl.dat"));
    candidates.push(root.join("third_party/lynx/third_party/icu/flutter/icudtl.dat"));
    if let Some(found) = first_existing(&candidates) {
        return Ok(found);
    }
    if let Some(found) = find_out_dir_artifact(target_dir, profile, "icudtl.dat") {
        return Ok(found);
    }
    Err("no icudtl.dat found next to libLynx.dylib or in SDK cache; set LYNX_ICU_DATA_PATH".into())
}

fn find_out_dir_artifact(target_dir: &Path, profile: &str, name: &str) -> Option<PathBuf> {
    for build_dir in [
        target_dir.join(profile).join("build"),
        target_dir.join("build"),
    ] {
        let entries = match fs::read_dir(&build_dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        let mut host_dirs: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|file_name| file_name.to_str())
                    .is_some_and(|file_name| file_name.starts_with("lynx-host-"))
            })
            .collect();
        host_dirs.sort();
        for host_dir in host_dirs {
            let sdk_dir = host_dir.join("out").join("lynx-sdk");
            let entries = match fs::read_dir(&sdk_dir) {
                Ok(entries) => entries,
                Err(_) => continue,
            };
            let mut sdk_versions: Vec<PathBuf> =
                entries.flatten().map(|entry| entry.path()).collect();
            sdk_versions.sort();
            for sdk_version in sdk_versions {
                let candidate = sdk_version.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn ensure_file(path: &Path, label: &str) -> Result<PathBuf, String> {
    if path.is_file() {
        Ok(path.to_path_buf())
    } else {
        Err(format!("{label} not found: {}", path.display()))
    }
}

fn first_existing(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates.iter().find(|path| path.is_file()).cloned()
}

fn non_empty_env_path(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path)
            .map(|metadata| metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

fn copy_with_mode(src: &Path, dst: &Path, mode: u32) -> Result<(), String> {
    fs::copy(src, dst).map_err(|err| {
        format!(
            "failed to copy {} to {}: {err}",
            src.display(),
            dst.display()
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dst, fs::Permissions::from_mode(mode))
            .map_err(|err| format!("failed to set permissions on {}: {err}", dst.display()))?;
    }
    #[cfg(not(unix))]
    {
        let _ = mode;
    }
    Ok(())
}

fn run_checked(mut command: Command, label: &str) -> Result<(), String> {
    let output = command
        .output()
        .map_err(|err| format!("failed to run {label}: {err}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let detail = if stderr.trim().is_empty() {
        stdout.trim().to_owned()
    } else {
        stderr.trim().to_owned()
    };
    Err(format!("{label} failed ({}): {detail}", output.status))
}

fn slugify(name: &str) -> String {
    let mut slug = String::new();
    let mut pending_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            if pending_dash && !slug.is_empty() {
                slug.push('-');
            }
            pending_dash = false;
            slug.push(ch.to_ascii_lowercase());
        } else {
            pending_dash = true;
        }
    }
    if slug.is_empty() {
        "app".to_owned()
    } else {
        slug
    }
}

fn xml_escape(input: &str) -> String {
    let mut escaped = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

fn render_info_plist(
    app_name: &str,
    bin_name: &str,
    bundle_id: &str,
    version: &str,
    has_icon: bool,
) -> String {
    let app_name = xml_escape(app_name);
    let bin_name = xml_escape(bin_name);
    let bundle_id = xml_escape(bundle_id);
    let version = xml_escape(version);
    let icon_entry = if has_icon {
        "  <key>CFBundleIconFile</key>\n  <string>AppIcon</string>\n"
    } else {
        ""
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n\
<dict>\n\
  <key>CFBundleDevelopmentRegion</key>\n\
  <string>en</string>\n\
  <key>CFBundleExecutable</key>\n\
  <string>{bin_name}</string>\n\
  <key>CFBundleIdentifier</key>\n\
  <string>{bundle_id}</string>\n\
  <key>CFBundleInfoDictionaryVersion</key>\n\
  <string>6.0</string>\n\
  <key>CFBundleName</key>\n\
  <string>{app_name}</string>\n\
  <key>CFBundleDisplayName</key>\n\
  <string>{app_name}</string>\n\
  <key>CFBundlePackageType</key>\n\
  <string>APPL</string>\n\
  <key>CFBundleShortVersionString</key>\n\
  <string>{version}</string>\n\
  <key>CFBundleVersion</key>\n\
  <string>{version}</string>\n\
  <key>LSMinimumSystemVersion</key>\n\
  <string>11.0</string>\n\
  <key>NSHighResolutionCapable</key>\n\
  <true/>\n\
{icon_entry}\
</dict>\n\
</plist>\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn parses_package_macos_options_and_extra_cargo_args() {
        let parsed = parse_args(&strings(&[
            "package-macos",
            "--package",
            "lynx-dialect-demo",
            "--app-name",
            "Lynx Dialect Demo",
            "--profile",
            "debug",
            "--skip-sign",
            "--",
            "--locked",
            "--features",
            "extra",
        ]))
        .unwrap();
        let ParsedArgs::Run(config) = parsed else {
            panic!("expected run config");
        };
        assert_eq!(config.package, "lynx-dialect-demo");
        assert_eq!(config.app_name.as_deref(), Some("Lynx Dialect Demo"));
        assert_eq!(config.profile, "debug");
        assert!(config.skip_sign);
        assert_eq!(
            config.extra_cargo_args,
            strings(&["--locked", "--features", "extra"])
        );
    }

    #[test]
    fn parses_fetch_sdk_options() {
        let parsed = parse_args(&strings(&[
            "fetch-sdk",
            "--platform",
            "android",
            "--print-dir",
        ]))
        .unwrap();
        let ParsedArgs::FetchSdk(cfg) = parsed else {
            panic!("expected fetch-sdk config");
        };
        assert_eq!(cfg.platform, "android");
        assert!(cfg.print_dir);
        assert!(parse_args(&strings(&["fetch-sdk", "--platform", "all", "--print-dir"])).is_err());
    }

    #[test]
    fn rejects_unknown_task_and_missing_values() {
        assert!(parse_args(&strings(&["nope"])).is_err());
        assert!(parse_args(&strings(&["package-macos", "--package"])).is_err());
        assert!(parse_args(&strings(&["package-macos", "--bogus"])).is_err());
    }

    #[test]
    fn supports_help_forms() {
        assert!(matches!(
            parse_args(&strings(&["--help"])).unwrap(),
            ParsedArgs::Help
        ));
        assert!(matches!(
            parse_args(&strings(&["package-macos", "--help"])).unwrap(),
            ParsedArgs::Help
        ));
    }

    #[test]
    fn slugifies_app_names() {
        assert_eq!(slugify("Lynx Dialect Demo"), "lynx-dialect-demo");
        assert_eq!(slugify("Test & <App>"), "test-app");
        assert_eq!(slugify("???"), "app");
    }

    #[test]
    fn escapes_xml_and_renders_info_plist() {
        assert_eq!(xml_escape("Test & <App>"), "Test &amp; &lt;App&gt;");
        let plist = render_info_plist(
            "Test & <App>",
            "lynx-demo",
            "com.lynx.rust.test-app",
            "0.1.7",
            true,
        );
        assert!(plist.contains("<string>Test &amp; &lt;App&gt;</string>"));
        assert!(plist.contains("<string>com.lynx.rust.test-app</string>"));
        assert!(plist.contains("<key>CFBundleIconFile</key>"));
        let no_icon = render_info_plist("Demo", "demo", "com.lynx.rust.demo", "1.0.0", false);
        assert!(!no_icon.contains("CFBundleIconFile"));
    }

    #[test]
    fn parses_workspace_version() {
        let manifest = "[package]\nname = \"x\"\n\n[workspace.package]\nversion = \"0.1.7\"\n\n[workspace.dependencies]\n";
        assert_eq!(parse_workspace_version(manifest).as_deref(), Some("0.1.7"));
        assert_eq!(
            parse_workspace_version("[package]\nversion = \"9.9.9\"\n"),
            None
        );
    }

    #[test]
    fn validates_single_path_components() {
        assert!(validate_path_component("Lynx Calculator", "app name").is_ok());
        assert!(validate_path_component("../escape", "app name").is_err());
        assert!(validate_path_component("a/b", "app name").is_err());
        assert!(validate_path_component("", "app name").is_err());
    }
}
