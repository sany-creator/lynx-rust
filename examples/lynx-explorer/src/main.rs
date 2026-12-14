#![deny(unsafe_code)]

#[cfg(not(target_arch = "wasm32"))]
use lynx_explorer::{LaunchArgs, ShowcaseId, Tab};

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    use lynx_host::WindowConfig;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let launch = parse_launch_args(&args);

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

/// Maps the optional CLI arguments to initial [`LaunchArgs`]:
/// - `settings` / `showcases` → the matching root tab.
/// - `view` / `layout` / `text` / `scroll` / `css` / `animation` / `image` → the matching
///   showcase page; `image` also accepts an optional second argument as the initial image URL.
/// - anything else → treated as a `.wasm` path/URL and prefilled on the Home URL bar.
#[cfg(not(target_arch = "wasm32"))]
fn parse_launch_args(args: &[String]) -> LaunchArgs {
    let mut launch = LaunchArgs::default();
    let Some(first) = args.first() else {
        return launch;
    };

    match first.as_str() {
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
        other => launch.home_url = Some(other.to_owned()),
    }

    if launch.showcase.is_some() {
        launch.tab = Tab::Showcases;
    }

    launch
}

#[cfg(target_arch = "wasm32")]
fn main() {}
