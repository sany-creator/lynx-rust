#![deny(unsafe_code)]
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
#[cfg(not(target_arch = "wasm32"))]
use lynx_explorer::{LaunchArgs, ShowcaseId, Tab};

#[cfg(not(target_arch = "wasm32"))]
enum CliAction {
    Explorer(LaunchArgs),
    RunWasm(String),
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    use lynx_host::WindowConfig;
    use lynx_wasm::WasmApp;

    let args: Vec<String> = std::env::args().skip(1).collect();
    match parse_cli_args(&args) {
        CliAction::RunWasm(source) => {
            let wasm_bytes = lynx_explorer::fetch_wasm(&source).unwrap_or_else(|err| {
                eprintln!("{err}");
                std::process::exit(1);
            });
            let title = format!("Wasm · {}", lynx_explorer::file_label(&source));
            lynx_host::run_window(
                WindowConfig::default()
                    .with_title(title)
                    .with_size(400.0, 620.0)
                    .with_min_size(320.0, 480.0),
                WasmApp::new(wasm_bytes),
            );
        }
        CliAction::Explorer(launch) => {
            lynx_host::run(move |app| {
                app.open(
                    WindowConfig::default()
                        .with_title("Lynx Explorer")
                        .with_size(460.0, 780.0)
                        .with_min_size(380.0, 600.0)
                        .with_background_color(0xFF0F_1117),
                    lynx_explorer::explorer_app(app, launch.clone()),
                )
                .expect("open Lynx Explorer");
            });
        }
    }
}

/// Maps the optional CLI arguments to a [`CliAction`]:
/// - No arguments or `home` / `settings` / `showcases` → opens Explorer on that root tab.
/// - `view` / `layout` / `text` / `scroll` / `css` / `animation` / `image` → opens Explorer on
///   that showcase page; `image` also accepts an optional second argument as the initial image URL.
/// - Any other argument → treated as a `.wasm` file path or `http(s)://` / `file://` URL and
///   launched directly in a standalone WAMR window.
#[cfg(not(target_arch = "wasm32"))]
fn parse_cli_args(args: &[String]) -> CliAction {
    let Some(first) = args.first() else {
        return CliAction::Explorer(LaunchArgs::default());
    };

    let mut launch = LaunchArgs::default();
    match first.as_str() {
        "home" => launch.tab = Tab::Home,
        "settings" => launch.tab = Tab::Settings,
        "showcases" => launch.tab = Tab::Showcases,
        "view" => launch.showcase = Some(ShowcaseId::View),
        "layout" => launch.showcase = Some(ShowcaseId::Layout),
        "text" => launch.showcase = Some(ShowcaseId::Text),
        "scroll" => launch.showcase = Some(ShowcaseId::Scroll),
        "css" => launch.showcase = Some(ShowcaseId::Css),
        "animation" => launch.showcase = Some(ShowcaseId::Animation),
        "image" => {
            launch.showcase = Some(ShowcaseId::Image);
            if let Some(url) = args.get(1) {
                launch.image_url = Some(url.clone());
            }
        }
        other => return CliAction::RunWasm(other.to_owned()),
    }

    if launch.showcase.is_some() {
        launch.tab = Tab::Showcases;
    }

    CliAction::Explorer(launch)
}

#[cfg(target_arch = "wasm32")]
fn main() {}
