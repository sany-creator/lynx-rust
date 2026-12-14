//! Explorer Home page: brand header, Wasm URL bar, quick presets, and session history.

use lynx_dioxus::prelude::*;

use crate::ui::{Badge, Button, ButtonKind, SectionLabel};
use crate::{GuestLauncher, LaunchArgs, ThemeMode};

pub const DEFAULT_LOCAL_SAMPLE: &str =
    "target/wasm32-unknown-unknown/release/lynx_dioxus_calculator.wasm";
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub const MAX_HISTORY: usize = 8;

/// WebAssembly binary magic header (`\0asm`).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub const WASM_MAGIC: &[u8; 4] = b"\0asm";

/// Returns true when `bytes` begins with the WebAssembly magic header and is long enough to be a
/// real module (a 4-byte magic plus a 4-byte version).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn is_wasm_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 8 && &bytes[..4] == WASM_MAGIC
}

/// Human-friendly file name for a URL or local path (used for titles and history labels).
pub fn file_label(source: &str) -> &str {
    let trimmed = source.trim();
    let without_query = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
    without_query
        .rsplit('/')
        .find(|seg| !seg.is_empty())
        .or_else(|| {
            std::path::Path::new(without_query)
                .file_name()
                .and_then(|s| s.to_str())
        })
        .unwrap_or("guest.wasm")
}

pub fn format_bytes(bytes: usize) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.2} MiB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

/// Desktop-only guest fetching and window launching.
#[cfg(not(target_arch = "wasm32"))]
mod desktop {
    use std::process::Command;
    use std::time::Instant;

    use lynx_host::{HostApp, WindowConfig};
    use lynx_wasm::WasmApp;

    use super::{file_label, is_wasm_magic};

    pub struct Opened {
        pub bytes: usize,
        pub elapsed_ms: u128,
    }

    /// Fetches a `.wasm` module from an `http(s)://` URL, `file://` URL, or local path.
    pub fn fetch_wasm(source: &str) -> Result<Vec<u8>, String> {
        let trimmed = source.trim();
        if trimmed.is_empty() {
            return Err("Please enter a .wasm URL or local file path.".to_owned());
        }
        let bytes = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            download_http(trimmed)?
        } else {
            let local = trimmed.strip_prefix("file://").unwrap_or(trimmed);
            std::fs::read(local).map_err(|e| format!("Failed to read `{local}`: {e}"))?
        };
        if !is_wasm_magic(&bytes) {
            let preview = String::from_utf8_lossy(&bytes[..bytes.len().min(64)]);
            return Err(format!(
                "Invalid Wasm binary ({} bytes, missing \\0asm header): {}",
                bytes.len(),
                preview.trim()
            ));
        }
        Ok(bytes)
    }

    fn download_http(url: &str) -> Result<Vec<u8>, String> {
        let output = Command::new("curl")
            .args([
                "--fail",
                "--location",
                "--silent",
                "--show-error",
                "--max-time",
                "30",
            ])
            .arg(url)
            .output()
            .map_err(|e| format!("Failed to run `curl` for `{url}`: {e}"))?;
        if !output.status.success() {
            let detail = String::from_utf8_lossy(&output.stderr);
            return Err(if detail.trim().is_empty() {
                format!("Download failed for `{url}` ({})", output.status)
            } else {
                format!("Download failed: {}", detail.trim())
            });
        }
        Ok(output.stdout)
    }

    /// Downloads/reads the guest module, then opens it in a fresh native window via WAMR.
    pub fn open_wasm(host: &HostApp, source: &str) -> Result<Opened, String> {
        let started = Instant::now();
        let bytes = fetch_wasm(source)?;
        let byte_len = bytes.len();
        let title = format!("Wasm · {}", file_label(source));
        host.open(
            WindowConfig::default()
                .with_title(title)
                .with_size(400.0, 620.0)
                .with_min_size(320.0, 480.0),
            WasmApp::new(bytes),
        )
        .map_err(|e| format!("Failed to open Wasm page: {e}"))?;
        Ok(Opened {
            bytes: byte_len,
            elapsed_ms: started.elapsed().as_millis(),
        })
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
enum HomeStatus {
    Idle,
    Loading(String),
    Loaded {
        source: String,
        bytes: usize,
        elapsed_ms: u128,
    },
    Error(String),
    Note(String),
}

#[component]
pub fn Home(on_explore: EventHandler<()>) -> Element {
    let mut theme = use_context::<Signal<ThemeMode>>();
    let launcher = use_context::<GuestLauncher>();
    let history = use_context::<SyncSignal<Vec<String>>>();
    let launch = use_context::<LaunchArgs>();
    #[cfg(not(target_arch = "wasm32"))]
    let bridge = use_lynx_bridge();

    let p = theme().palette();
    let mut url_input = use_signal(|| {
        launch
            .home_url
            .clone()
            .unwrap_or_else(|| DEFAULT_LOCAL_SAMPLE.to_owned())
    });
    let status = use_signal_sync(|| HomeStatus::Idle);
    let loading = use_signal_sync(|| false);

    let launch = {
        let launcher = launcher.clone();
        #[cfg(not(target_arch = "wasm32"))]
        let bridge = bridge.clone();
        let mut status = status;
        #[cfg(not(target_arch = "wasm32"))]
        let mut loading = loading;
        #[cfg(not(target_arch = "wasm32"))]
        let mut history = history;
        move |raw: String| {
            let source = raw.trim().to_owned();
            if source.is_empty() {
                status.set(HomeStatus::Error(
                    "Please enter a .wasm URL or local file path.".to_owned(),
                ));
                return;
            }
            if !launcher.available() {
                status.set(HomeStatus::Note(
                    "Running as a WebAssembly guest — opening remote .wasm pages needs the native \
                     desktop build (`cargo run -p lynx-explorer`)."
                        .to_owned(),
                ));
                return;
            }

            #[cfg(not(target_arch = "wasm32"))]
            {
                let Some(host) = launcher.host().cloned() else {
                    status.set(HomeStatus::Note(
                        "Guest launcher unavailable in this build.".to_owned(),
                    ));
                    return;
                };

                loading.set(true);
                status.set(HomeStatus::Loading(source.clone()));

                let bridge = bridge.clone();
                std::thread::spawn(move || {
                    let result = desktop::open_wasm(&host, &source);
                    match result {
                        Ok(opened) => {
                            if let Ok(mut entries) = history.try_write() {
                                entries.retain(|item| item != &source);
                                entries.insert(0, source.clone());
                                entries.truncate(MAX_HISTORY);
                            }
                            status.set(HomeStatus::Loaded {
                                source,
                                bytes: opened.bytes,
                                elapsed_ms: opened.elapsed_ms,
                            });
                        }
                        Err(err) => status.set(HomeStatus::Error(err)),
                    }
                    loading.set(false);
                    let _ = bridge.schedule_render();
                });
            }
        }
    };

    let mut launch_open = launch.clone();
    let mut launch_preset = launch.clone();

    let (dot, status_title, status_detail, status_fg) = match status() {
        HomeStatus::Idle => (
            p.muted,
            "Ready".to_owned(),
            "Enter a .wasm URL or launch a preset below.".to_owned(),
            p.muted,
        ),
        HomeStatus::Loading(src) => ("#F59E0B", "Downloading".to_owned(), src, "#F59E0B"),
        HomeStatus::Loaded {
            source,
            bytes,
            elapsed_ms,
        } => (
            "#22C55E",
            format!("Opened · {}", file_label(&source)),
            format!("{} · {} ms", format_bytes(bytes), elapsed_ms),
            "#22C55E",
        ),
        HomeStatus::Error(err) => ("#EF4444", "Load failed".to_owned(), err, "#EF4444"),
        HomeStatus::Note(note) => (p.accent, "Note".to_owned(), note, p.accent),
    };

    let history_entries = history.read().clone();
    let history_count = history_entries.len();
    let history_label = if history_count == 1 {
        "1 page".to_owned()
    } else {
        format!("{history_count} pages")
    };

    rsx! {
        div {
            width: "100%",
            height: "100%",
            display: "flex",
            flex_direction: "column",

            div {
                flex: "1",
                overflow_y: "scroll",
                padding_left: "18px",
                padding_right: "18px",
                padding_top: "18px",
                padding_bottom: "18px",
                display: "flex",
                flex_direction: "column",

                // Brand header card
                div {
                    background_color: "{p.surface}",
                    border_width: "1px",
                    border_style: "solid",
                    border_color: "{p.border}",
                    border_radius: "14px",
                    padding_left: "16px",
                    padding_right: "16px",
                    padding_top: "16px",
                    padding_bottom: "16px",
                    margin_bottom: "16px",
                    display: "flex",
                    flex_direction: "row",
                    align_items: "center",

                    div {
                        width: "46px",
                        height: "46px",
                        border_radius: "12px",
                        background_color: "{p.primary}",
                        margin_right: "14px",
                        display: "flex",
                        align_items: "center",
                        justify_content: "center",
                        span { font_size: "20px", font_weight: "bold", color: "#FFFFFF", "L" }
                    }

                    div {
                        flex: "1",
                        display: "flex",
                        flex_direction: "column",
                        span {
                            font_size: "18px",
                            font_weight: "bold",
                            color: "{p.text}",
                            margin_bottom: "4px",
                            "Lynx Explorer"
                        }
                        Badge {
                            label: "Rust · Dioxus 0.7 · WAMR".to_owned(),
                            bg: p.elevated,
                            fg: p.accent,
                        }
                    }
                }

                SectionLabel { label: "OPEN WASM PAGE".to_owned() }

                // URL bar card
                div {
                    background_color: "{p.surface}",
                    border_width: "1px",
                    border_style: "solid",
                    border_color: "{p.border}",
                    border_radius: "14px",
                    padding: "12px",
                    margin_bottom: "14px",
                    display: "flex",
                    flex_direction: "column",

                    div {
                        display: "flex",
                        flex_direction: "row",
                        align_items: "center",
                        margin_bottom: "10px",

                        div {
                            flex: "1",
                            height: "40px",
                            background_color: "{p.canvas}",
                            border_width: "1px",
                            border_style: "solid",
                            border_color: "{p.border}",
                            border_radius: "10px",
                            padding_left: "12px",
                            padding_right: "12px",
                            margin_right: "8px",
                            display: "flex",
                            align_items: "center",

                            input {
                                flex: "1",
                                height: "24px",
                                font_size: "13px",
                                color: "{p.text}",
                                placeholder: "https://…/page.wasm or ./local.wasm",
                                value: "{url_input}",
                                oninput: move |e| url_input.set(e.value()),
                            }
                        }

                        Button {
                            label: if loading() { "Opening…".to_owned() } else { "Open".to_owned() },
                            kind: ButtonKind::Primary,
                            onclick: move |_| launch_open(url_input()),
                        }
                    }

                    // Status line
                    div {
                        display: "flex",
                        flex_direction: "row",
                        align_items: "center",
                        div {
                            width: "7px",
                            height: "7px",
                            border_radius: "4px",
                            background_color: "{dot}",
                            margin_right: "8px",
                        }
                        div {
                            flex: "1",
                            display: "flex",
                            flex_direction: "column",
                            span {
                                font_size: "12px",
                                font_weight: "bold",
                                color: "{status_fg}",
                                margin_bottom: "2px",
                                "{status_title}"
                            }
                            span { font_size: "11px", color: "{p.muted}", "{status_detail}" }
                        }
                    }
                }

                SectionLabel { label: "QUICK PRESETS".to_owned() }

                // Calculator preset card
                button {
                    background_color: "{p.surface}",
                    border_width: "1px",
                    border_style: "solid",
                    border_color: "{p.border}",
                    border_radius: "12px",
                    padding_left: "14px",
                    padding_right: "14px",
                    padding_top: "12px",
                    padding_bottom: "12px",
                    margin_bottom: "14px",
                    display: "flex",
                    flex_direction: "row",
                    align_items: "center",
                    onclick: move |_| {
                        let sample = DEFAULT_LOCAL_SAMPLE.to_owned();
                        url_input.set(sample.clone());
                        launch_preset(sample);
                    },

                    div {
                        width: "34px",
                        height: "34px",
                        border_radius: "9px",
                        background_color: "{p.elevated}",
                        margin_right: "12px",
                        display: "flex",
                        align_items: "center",
                        justify_content: "center",
                        span { font_size: "15px", font_weight: "bold", color: "{p.accent}", "W" }
                    }
                    div {
                        flex: "1",
                        display: "flex",
                        flex_direction: "column",
                        span {
                            font_size: "13px",
                            font_weight: "bold",
                            color: "{p.text}",
                            margin_bottom: "2px",
                            "Calculator Demo"
                        }
                        span {
                            font_size: "11px",
                            color: "{p.muted}",
                            "lynx_dioxus_calculator.wasm · local release build"
                        }
                    }
                    span { font_size: "18px", color: "{p.muted}", "→" }
                }

                SectionLabel { label: "EXPLORE".to_owned() }

                // Featured showcase launcher
                button {
                    background_color: "{p.primary}",
                    border_radius: "12px",
                    padding_left: "14px",
                    padding_right: "14px",
                    padding_top: "14px",
                    padding_bottom: "14px",
                    margin_bottom: "16px",
                    display: "flex",
                    flex_direction: "row",
                    align_items: "center",
                    onclick: move |_| on_explore.call(()),

                    div {
                        flex: "1",
                        display: "flex",
                        flex_direction: "column",
                        span {
                            font_size: "14px",
                            font_weight: "bold",
                            color: "#FFFFFF",
                            margin_bottom: "2px",
                            "Explore Showcases"
                        }
                        span {
                            font_size: "12px",
                            color: "#DBEAFE",
                            "7 interactive rendering demos"
                        }
                    }
                    span { font_size: "18px", color: "#FFFFFF", "→" }
                }

                // Quick theme toggle
                div {
                    display: "flex",
                    flex_direction: "row",
                    align_items: "center",
                    justify_content: "space-between",
                    background_color: "{p.surface}",
                    border_width: "1px",
                    border_style: "solid",
                    border_color: "{p.border}",
                    border_radius: "12px",
                    padding_left: "14px",
                    padding_right: "14px",
                    padding_top: "12px",
                    padding_bottom: "12px",
                    margin_bottom: "16px",

                    span { font_size: "13px", font_weight: "bold", color: "{p.text}", "Theme" }
                    button {
                        height: "28px",
                        padding_left: "12px",
                        padding_right: "12px",
                        background_color: "{p.elevated}",
                        border_width: "1px",
                        border_style: "solid",
                        border_color: "{p.border}",
                        border_radius: "8px",
                        display: "flex",
                        align_items: "center",
                        justify_content: "center",
                        onclick: move |_| theme.set(theme().toggle()),
                        span {
                            font_size: "12px",
                            font_weight: "bold",
                            color: "{p.accent}",
                            "{theme().label()}"
                        }
                    }
                }

                SectionLabel { label: "SESSION HISTORY".to_owned() }

                if history_entries.is_empty() {
                    div {
                        background_color: "{p.surface}",
                        border_width: "1px",
                        border_style: "solid",
                        border_color: "{p.border}",
                        border_radius: "12px",
                        padding_left: "16px",
                        padding_right: "16px",
                        padding_top: "16px",
                        padding_bottom: "16px",
                        display: "flex",
                        flex_direction: "column",
                        span {
                            font_size: "13px",
                            font_weight: "bold",
                            color: "{p.muted}",
                            margin_bottom: "4px",
                            "No pages opened yet"
                        }
                        span {
                            font_size: "12px",
                            color: "{p.muted}",
                            "Launch a preset or paste any http(s)://…wasm address above."
                        }
                    }
                } else {
                    div {
                        display: "flex",
                        flex_direction: "row",
                        align_items: "center",
                        justify_content: "space-between",
                        margin_bottom: "8px",
                        span { font_size: "11px", color: "{p.muted}", "{history_label}" }
                    }

                    for entry in history_entries {
                        {
                            let label = file_label(&entry).to_owned();
                            let launch_entry = {
                                let entry = entry.clone();
                                let mut url_input = url_input;
                                let mut launch = launch.clone();
                                move |_| {
                                    url_input.set(entry.clone());
                                    launch(entry.clone());
                                }
                            };
                            rsx! {
                                button {
                                    key: "{entry}",
                                    background_color: "{p.surface}",
                                    border_width: "1px",
                                    border_style: "solid",
                                    border_color: "{p.border}",
                                    border_radius: "10px",
                                    padding_left: "13px",
                                    padding_right: "13px",
                                    padding_top: "10px",
                                    padding_bottom: "10px",
                                    margin_bottom: "8px",
                                    display: "flex",
                                    flex_direction: "column",
                                    align_items: "flex-start",
                                    onclick: launch_entry,
                                    span {
                                        font_size: "13px",
                                        font_weight: "bold",
                                        color: "{p.text}",
                                        margin_bottom: "2px",
                                        "{label}"
                                    }
                                    span { font_size: "11px", color: "{p.muted}", "{entry}" }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wasm_magic_detection() {
        let valid = [0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
        assert!(is_wasm_magic(&valid));
        assert!(!is_wasm_magic(b""));
        assert!(!is_wasm_magic(b"\0asm"));
        assert!(!is_wasm_magic(b"<html>404 not found</html>"));
        assert!(!is_wasm_magic(&[0x00, 0x61, 0x73, 0x6d, 0x01]));
    }

    #[test]
    fn file_label_extracts_names_from_urls_paths_and_queries() {
        assert_eq!(
            file_label("https://example.com/demos/calculator.wasm?v=2#top"),
            "calculator.wasm"
        );
        assert_eq!(
            file_label("target/wasm32-unknown-unknown/release/app.wasm"),
            "app.wasm"
        );
        assert_eq!(file_label("plain.wasm"), "plain.wasm");
    }

    #[test]
    fn format_bytes_scales() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1023), "1023 B");
        assert_eq!(format_bytes(2048), "2.0 KiB");
        assert!(format_bytes(3 * 1024 * 1024).contains("MiB"));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn fetch_wasm_rejects_empty_and_non_wasm_files() {
        assert!(desktop::fetch_wasm("   ").is_err());

        let tmp = std::env::temp_dir().join("lynx_explorer_invalid_test.wasm");
        std::fs::write(&tmp, b"<html>404 not found</html>").unwrap();
        let err = desktop::fetch_wasm(tmp.to_str().unwrap()).unwrap_err();
        let _ = std::fs::remove_file(&tmp);
        assert!(err.contains("Invalid Wasm binary"), "unexpected err: {err}");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn fetch_wasm_reads_local_and_file_urls() {
        let tmp = std::env::temp_dir().join("lynx_explorer_valid_test.wasm");
        let valid = [0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
        std::fs::write(&tmp, valid).unwrap();

        let fetched = desktop::fetch_wasm(tmp.to_str().unwrap()).unwrap();
        assert_eq!(fetched, valid);

        let file_url = format!("file://{}", tmp.display());
        let fetched_url = desktop::fetch_wasm(&file_url).unwrap();
        assert_eq!(fetched_url, valid);

        let _ = std::fs::remove_file(&tmp);
    }
}
