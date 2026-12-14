//! Minimal Wasm browser built with `lynx-dioxus`, `lynx-host`, and `lynx-wasm`.
//!
//! Enter any `http://`, `https://`, `file://`, or local `.wasm` path in the address bar to
//! download/read the module on a background thread and open (or hot-replace) it inside a native
//! Lynx viewer window via embedded WAMR.

#![forbid(unsafe_code)]

use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use lynx_dioxus::prelude::*;
use lynx_host::{HostApp, WindowConfig, WindowHandle};
use lynx_wasm::WasmApp;

const WASM_MAGIC: &[u8; 4] = b"\0asm";
const DEFAULT_LOCAL_SAMPLE: &str =
    "target/wasm32-unknown-unknown/release/lynx_dioxus_calculator.wasm";
const MAX_HISTORY: usize = 8;

#[derive(Clone)]
struct InitialUrl(Option<String>);

#[derive(Clone, Debug, PartialEq, Eq)]
enum BrowserStatus {
    Idle,
    Loading(String),
    Loaded {
        source: String,
        bytes: usize,
        elapsed_ms: u128,
        replaced: bool,
    },
    Error(String),
}

/// Result of downloading or reading a `.wasm` guest module.
#[derive(Debug)]
pub struct FetchedWasm {
    pub bytes: Vec<u8>,
    pub elapsed: Duration,
}

/// Builds the root [`DioxusApp`] for the Wasm browser window.
pub fn browser_app(app: &HostApp, initial_url: Option<String>) -> DioxusApp {
    DioxusApp::new(WasmBrowserPage)
        .with_context(app.clone())
        .with_context(InitialUrl(initial_url))
}

/// Fetches a `.wasm` module from an `http://` / `https://` URL, `file://` URL, or local path,
/// validating the WebAssembly binary magic header (`\0asm`).
pub fn fetch_wasm(source: &str) -> Result<FetchedWasm, String> {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return Err("Please enter a .wasm URL or local file path.".to_owned());
    }

    let started = Instant::now();
    let bytes = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        download_http(trimmed)?
    } else {
        let local_path = trimmed.strip_prefix("file://").unwrap_or(trimmed);
        std::fs::read(local_path).map_err(|err| format!("Failed to read `{local_path}`: {err}"))?
    };

    if bytes.len() < 8 || &bytes[..4] != WASM_MAGIC {
        let preview = String::from_utf8_lossy(&bytes[..bytes.len().min(64)]);
        return Err(format!(
            "Invalid Wasm binary ({} bytes, missing \\0asm header): {}",
            bytes.len(),
            preview.trim()
        ));
    }

    Ok(FetchedWasm {
        bytes,
        elapsed: started.elapsed(),
    })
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
        .map_err(|err| format!("Failed to run `curl` for `{url}`: {err}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        return Err(if detail.is_empty() {
            format!("Download failed for `{url}` ({})", output.status)
        } else {
            format!("Download failed: {detail}")
        });
    }

    Ok(output.stdout)
}

fn file_label(source: &str) -> &str {
    let trimmed = source.trim();
    let without_query = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
    without_query
        .rsplit('/')
        .find(|seg| !seg.is_empty())
        .or_else(|| {
            Path::new(without_query)
                .file_name()
                .and_then(|s| s.to_str())
        })
        .unwrap_or("guest.wasm")
}

/// Derives a short window title from a URL or file path.
pub fn title_from_source(source: &str) -> String {
    format!("Wasm · {}", file_label(source))
}

fn format_bytes(bytes: usize) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.2} MiB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

const MAX_CLIPBOARD_BYTES: usize = 4096;

fn parse_clipboard_text(bytes: &[u8]) -> Result<String, String> {
    if bytes.is_empty() {
        return Err("Clipboard is empty.".to_owned());
    }
    if bytes.len() > MAX_CLIPBOARD_BYTES {
        return Err("Clipboard content is too large or binary; paste ignored.".to_owned());
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| "Clipboard contains binary/non-UTF-8 data; paste ignored.".to_owned())?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("Clipboard is empty.".to_owned());
    }
    if trimmed.chars().any(char::is_control) {
        return Err(
            "Clipboard contains binary/control characters or multiple lines; paste ignored."
                .to_owned(),
        );
    }
    Ok(trimmed.to_owned())
}

fn run_clipboard_tool(cmd: &str, arg_variants: &[&[&str]]) -> Option<Result<String, String>> {
    let mut found = false;
    let mut last_err = None;
    for args in arg_variants {
        match Command::new(cmd).args(*args).output() {
            Ok(output) => {
                found = true;
                if output.status.success() {
                    return Some(parse_clipboard_text(&output.stdout));
                }
                let stderr = String::from_utf8_lossy(&output.stderr);
                if !stderr.trim().is_empty() {
                    last_err = Some(stderr.trim().to_owned());
                }
            }
            Err(_) => return None,
        }
    }
    found.then(|| {
        Err(match last_err {
            Some(detail) => format!("Clipboard does not contain plain text ({detail})."),
            None => "Clipboard is empty or does not contain plain text.".to_owned(),
        })
    })
}

fn read_clipboard_text() -> Result<String, String> {
    if cfg!(target_os = "macos") {
        return run_clipboard_tool("pbpaste", &[&[]])
            .unwrap_or_else(|| Err("`pbpaste` clipboard utility not found.".to_owned()));
    }

    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        if let Some(res) = run_clipboard_tool(
            "wl-paste",
            &[
                &["--no-newline", "--type", "text/plain;charset=utf-8"],
                &["--no-newline", "--type", "text/plain"],
            ],
        ) {
            return res;
        }
    }

    if let Some(res) = run_clipboard_tool(
        "xclip",
        &[
            &["-o", "-selection", "clipboard", "-t", "UTF8_STRING"],
            &["-o", "-selection", "clipboard", "-t", "text/plain"],
        ],
    ) {
        return res;
    }

    if let Some(res) = run_clipboard_tool("xsel", &[&["--clipboard", "--output"]]) {
        return res;
    }

    Err("No clipboard utility (wl-paste/xclip/xsel/pbpaste) found.".to_owned())
}

#[component]
pub fn WasmBrowserPage() -> Element {
    let host_app = use_context::<HostApp>();
    let initial_url = use_context::<InitialUrl>().0;
    let bridge = use_lynx_bridge();

    let mut url_input = use_signal(|| {
        initial_url
            .clone()
            .unwrap_or_else(|| DEFAULT_LOCAL_SAMPLE.to_owned())
    });
    let status = use_signal_sync(|| BrowserStatus::Idle);
    let loading = use_signal_sync(|| false);
    let viewer_open = use_signal_sync(|| false);
    let active_source = use_signal_sync(|| Option::<String>::None);
    let history = use_signal_sync(Vec::<String>::new);

    let viewer_slot = use_hook(|| Arc::new(Mutex::new(Option::<WindowHandle>::None)));
    let next_req_id = use_hook(|| Arc::new(AtomicU64::new(0)));
    let auto_opened = use_hook(|| Arc::new(AtomicBool::new(false)));
    let alive_guard = use_hook(|| {
        struct AliveGuard(Arc<AtomicBool>);
        impl Drop for AliveGuard {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        std::rc::Rc::new(AliveGuard(Arc::new(AtomicBool::new(true))))
    });
    let alive = Arc::clone(&alive_guard.0);

    let launch_source = {
        let host_app = host_app.clone();
        let bridge = bridge.clone();
        let viewer_slot = Arc::clone(&viewer_slot);
        let next_req_id = Arc::clone(&next_req_id);
        let alive = Arc::clone(&alive);
        move |raw_source: String, force_new_window: bool| {
            let source = raw_source.trim().to_owned();
            if source.is_empty() {
                let mut status_sig = status;
                status_sig.set(BrowserStatus::Error(
                    "Please enter a .wasm URL or local file path.".to_owned(),
                ));
                return;
            }

            let req_id = next_req_id.fetch_add(1, Ordering::AcqRel) + 1;
            let mut loading_sig = loading;
            loading_sig.set(true);
            let mut status_sig = status;
            status_sig.set(BrowserStatus::Loading(source.clone()));

            let app = host_app.clone();
            let bridge = bridge.clone();
            let viewer_slot = Arc::clone(&viewer_slot);
            let req_counter = Arc::clone(&next_req_id);
            let alive = Arc::clone(&alive);

            thread::spawn(move || {
                let result = fetch_wasm(&source);
                if !alive.load(Ordering::Acquire) || req_counter.load(Ordering::Acquire) != req_id {
                    return;
                }

                match result {
                    Ok(fetched) => {
                        let byte_len = fetched.bytes.len();
                        let elapsed_ms = fetched.elapsed.as_millis();
                        let wasm_app = WasmApp::new(fetched.bytes);

                        let existing = if force_new_window {
                            None
                        } else {
                            viewer_slot.lock().ok().and_then(|g| g.clone())
                        };

                        let open_result = if let Some(handle) = existing {
                            handle.replace(wasm_app).map(|()| true)
                        } else {
                            let slot_for_close = Arc::clone(&viewer_slot);
                            let bridge_for_close = bridge.clone();
                            let alive_for_close = Arc::clone(&alive);
                            let win_id_holder = Arc::new(AtomicU64::new(0));
                            let win_id_for_close = Arc::clone(&win_id_holder);

                            let cfg = WindowConfig::default()
                                .with_title(title_from_source(&source))
                                .with_size(400.0, 620.0)
                                .with_min_size(320.0, 480.0)
                                .with_on_close(move || {
                                    let closed_id = win_id_for_close.load(Ordering::Acquire);
                                    if let Ok(mut guard) = slot_for_close.lock() {
                                        if guard.as_ref().is_some_and(|h| h.id() == closed_id) {
                                            *guard = None;
                                            if alive_for_close.load(Ordering::Acquire) {
                                                let mut open_sig = viewer_open;
                                                if let Ok(mut w) = open_sig.try_write() {
                                                    *w = false;
                                                }
                                                let _ = bridge_for_close.schedule_render();
                                            }
                                        }
                                    }
                                });

                            app.open(cfg, wasm_app).map(|handle| {
                                win_id_holder.store(handle.id(), Ordering::Release);
                                if !force_new_window {
                                    if let Ok(mut guard) = viewer_slot.lock() {
                                        *guard = Some(handle);
                                    }
                                    if alive.load(Ordering::Acquire) {
                                        let mut open_sig = viewer_open;
                                        if let Ok(mut w) = open_sig.try_write() {
                                            *w = true;
                                        }
                                    }
                                }
                                false
                            })
                        };

                        if !alive.load(Ordering::Acquire) {
                            return;
                        }

                        match open_result {
                            Ok(replaced) => {
                                let mut active_sig = active_source;
                                if let Ok(mut w) = active_sig.try_write() {
                                    *w = Some(source.clone());
                                }

                                let mut hist_sig = history;
                                if let Ok(mut entries) = hist_sig.try_write() {
                                    entries.retain(|item| item != &source);
                                    entries.insert(0, source.clone());
                                    entries.truncate(MAX_HISTORY);
                                }

                                let mut status_sig = status;
                                if let Ok(mut w) = status_sig.try_write() {
                                    *w = BrowserStatus::Loaded {
                                        source,
                                        bytes: byte_len,
                                        elapsed_ms,
                                        replaced,
                                    };
                                }
                            }
                            Err(err) => {
                                let mut status_sig = status;
                                if let Ok(mut w) = status_sig.try_write() {
                                    *w = BrowserStatus::Error(format!(
                                        "Failed to open Wasm page: {err}"
                                    ));
                                }
                            }
                        }
                    }
                    Err(err) => {
                        if !alive.load(Ordering::Acquire) {
                            return;
                        }
                        let mut status_sig = status;
                        if let Ok(mut w) = status_sig.try_write() {
                            *w = BrowserStatus::Error(err);
                        }
                    }
                }

                if alive.load(Ordering::Acquire) {
                    let mut loading_sig = loading;
                    if let Ok(mut w) = loading_sig.try_write() {
                        *w = false;
                    }
                    let _ = bridge.schedule_render();
                }
            });
        }
    };

    if !auto_opened.swap(true, Ordering::AcqRel) {
        if let Some(url) = initial_url {
            launch_source(url, false);
        }
    }

    let (status_bg, status_border, status_dot, status_fg, status_title, status_detail) =
        match status() {
            BrowserStatus::Idle => (
                "#151924",
                "#242B3D",
                "#60A5FA",
                "#CBD5E1",
                "Ready".to_owned(),
                "Enter an http(s):// .wasm URL or pick a bookmark below.".to_owned(),
            ),
            BrowserStatus::Loading(src) => (
                "#1E1B12",
                "#4A3A16",
                "#F59E0B",
                "#FDE68A",
                "Downloading".to_owned(),
                src,
            ),
            BrowserStatus::Loaded {
                source,
                bytes,
                elapsed_ms,
                replaced,
            } => {
                let verb = if replaced { "Reloaded" } else { "Opened" };
                (
                    "#102119",
                    "#1D4D35",
                    "#22C55E",
                    "#BBF7D0",
                    format!("{verb} · {}", file_label(&source)),
                    format!("{} · {} ms", format_bytes(bytes), elapsed_ms),
                )
            }
            BrowserStatus::Error(err) => (
                "#251317",
                "#5C232D",
                "#F87171",
                "#FECACA",
                "Load failed".to_owned(),
                err,
            ),
        };

    let history_items = history();
    let active_url = active_source();
    let is_loading = loading();
    let has_viewer = viewer_open();

    let history_count_label = if history_items.len() == 1 {
        "1 item".to_owned()
    } else {
        format!("{} items", history_items.len())
    };

    let launch_go = launch_source.clone();
    let launch_new_win = launch_source.clone();
    let launch_reload = launch_source.clone();
    let launch_sample = launch_source.clone();
    let viewer_slot_close = Arc::clone(&viewer_slot);

    rsx! {
        div {
            width: "100%",
            height: "100%",
            background_color: "#0F1117",
            display: "flex",
            flex_direction: "column",

            // Top browser toolbar
            div {
                background_color: "#161922",
                border_bottom_width: "1px",
                border_bottom_style: "solid",
                border_bottom_color: "#252B3B",
                padding_left: "16px",
                padding_right: "16px",
                padding_top: "12px",
                padding_bottom: "12px",
                display: "flex",
                flex_direction: "column",

                // Omnibox row: badge + input container + primary Go button
                div {
                    display: "flex",
                    flex_direction: "row",
                    align_items: "center",
                    margin_bottom: "10px",

                    div {
                        flex: "1",
                        height: "40px",
                        background_color: "#0C0E14",
                        border_width: "1px",
                        border_style: "solid",
                        border_color: "#2C3447",
                        border_radius: "10px",
                        padding_left: "10px",
                        padding_right: "12px",
                        margin_right: "8px",
                        display: "flex",
                        flex_direction: "row",
                        align_items: "center",

                        div {
                            background_color: "#1B2538",
                            border_radius: "6px",
                            padding_left: "7px",
                            padding_right: "7px",
                            padding_top: "3px",
                            padding_bottom: "3px",
                            margin_right: "10px",
                            p {
                                font_size: "10px",
                                font_weight: "bold",
                                color: "#60A5FA",
                                "WASM"
                            }
                        }

                        input {
                            id: "wasm-url-input",
                            flex: "1",
                            height: "24px",
                            background_color: "#0C0E14",
                            font_size: "13px",
                            color: "#F1F5F9",
                            placeholder: "https://example.com/page.wasm",
                            value: "{url_input}",
                            oninput: move |e| url_input.set(e.value()),
                        }
                    }

                    button {
                        height: "40px",
                        padding_left: "18px",
                        padding_right: "18px",
                        background_color: "#2563EB",
                        border_radius: "10px",
                        display: "flex",
                        align_items: "center",
                        justify_content: "center",
                        onclick: move |_| launch_go(url_input(), false),
                        p {
                            color: "#FFFFFF",
                            font_size: "13px",
                            font_weight: "bold",
                            if is_loading { "Loading..." } else { "Open" }
                        }
                    }
                }

                // Compact action strip
                div {
                    display: "flex",
                    flex_direction: "row",
                    align_items: "center",
                    flex_wrap: "wrap",

                    button {
                        height: "28px",
                        padding_left: "11px",
                        padding_right: "11px",
                        margin_right: "8px",
                        background_color: "#1D2230",
                        border_width: "1px",
                        border_style: "solid",
                        border_color: "#2B3245",
                        border_radius: "7px",
                        display: "flex",
                        align_items: "center",
                        justify_content: "center",
                        onclick: move |_| launch_new_win(url_input(), true),
                        p {
                            color: "#CBD5E1",
                            font_size: "12px",
                            "+ New Window"
                        }
                    }

                    button {
                        height: "28px",
                        padding_left: "11px",
                        padding_right: "11px",
                        margin_right: "8px",
                        background_color: "#1D2230",
                        border_width: "1px",
                        border_style: "solid",
                        border_color: "#2B3245",
                        border_radius: "7px",
                        display: "flex",
                        align_items: "center",
                        justify_content: "center",
                        onclick: move |_| {
                            match read_clipboard_text() {
                                Ok(text) => url_input.set(text),
                                Err(err) => {
                                    let mut status_sig = status;
                                    status_sig.set(BrowserStatus::Error(err));
                                }
                            }
                        },
                        p {
                            color: "#CBD5E1",
                            font_size: "12px",
                            "Paste URL"
                        }
                    }

                    if let Some(current) = active_url.clone() {
                        button {
                            height: "28px",
                            padding_left: "11px",
                            padding_right: "11px",
                            margin_right: "8px",
                            background_color: "#162A2C",
                            border_width: "1px",
                            border_style: "solid",
                            border_color: "#244C50",
                            border_radius: "7px",
                            display: "flex",
                            align_items: "center",
                            justify_content: "center",
                            onclick: move |_| launch_reload(current.clone(), false),
                            p {
                                color: "#5EEAD4",
                                font_size: "12px",
                                "Reload"
                            }
                        }
                    }

                    if has_viewer {
                        button {
                            height: "28px",
                            padding_left: "11px",
                            padding_right: "11px",
                            background_color: "#2A161B",
                            border_width: "1px",
                            border_style: "solid",
                            border_color: "#572530",
                            border_radius: "7px",
                            display: "flex",
                            align_items: "center",
                            justify_content: "center",
                            onclick: move |_| {
                                if let Ok(mut guard) = viewer_slot_close.lock() {
                                    if let Some(handle) = guard.take() {
                                        handle.close();
                                    }
                                }
                                let mut open_sig = viewer_open;
                                open_sig.set(false);
                                let mut status_sig = status;
                                status_sig.set(BrowserStatus::Idle);
                            },
                            p {
                                color: "#FDA4AF",
                                font_size: "12px",
                                "Close Viewer"
                            }
                        }
                    }
                }
            }

            // Main scrollable start-page body
            div {
                flex: "1",
                overflow_y: "scroll",
                padding_left: "18px",
                padding_right: "18px",
                padding_top: "18px",
                padding_bottom: "18px",
                display: "flex",
                flex_direction: "column",

                // Compact header
                div {
                    margin_bottom: "16px",
                    display: "flex",
                    flex_direction: "column",

                    p {
                        font_size: "10px",
                        font_weight: "bold",
                        color: "#60A5FA",
                        margin_bottom: "4px",
                        "LYNX · WAMR RUNTIME"
                    }
                    p {
                        font_size: "22px",
                        font_weight: "bold",
                        color: "#F8FAFC",
                        margin_bottom: "4px",
                        "Wasm Browser"
                    }
                    p {
                        font_size: "12px",
                        color: "#8B949E",
                        "Fetch remote http(s):// or local .wasm pages and render natively without JS."
                    }
                }

                // Status bar card
                div {
                    background_color: "{status_bg}",
                    border_width: "1px",
                    border_style: "solid",
                    border_color: "{status_border}",
                    border_radius: "10px",
                    padding_left: "14px",
                    padding_right: "14px",
                    padding_top: "11px",
                    padding_bottom: "11px",
                    margin_bottom: "20px",
                    display: "flex",
                    flex_direction: "row",
                    align_items: "center",

                    div {
                        width: "8px",
                        height: "8px",
                        border_radius: "4px",
                        background_color: "{status_dot}",
                        margin_right: "10px",
                    }

                    div {
                        flex: "1",
                        display: "flex",
                        flex_direction: "column",

                        p {
                            font_size: "12px",
                            font_weight: "bold",
                            color: "{status_fg}",
                            margin_bottom: "2px",
                            "{status_title}"
                        }
                        p {
                            font_size: "12px",
                            color: "#94A3B8",
                            "{status_detail}"
                        }
                    }
                }

                // Quick Launch section
                p {
                    font_size: "11px",
                    font_weight: "bold",
                    color: "#64748B",
                    margin_bottom: "8px",
                    "QUICK LAUNCH"
                }

                button {
                    background_color: "#161922",
                    border_width: "1px",
                    border_style: "solid",
                    border_color: "#252B3B",
                    border_radius: "12px",
                    padding_left: "14px",
                    padding_right: "14px",
                    padding_top: "12px",
                    padding_bottom: "12px",
                    margin_bottom: "20px",
                    display: "flex",
                    flex_direction: "row",
                    align_items: "center",
                    justify_content: "space-between",
                    onclick: move |_| {
                        let sample = DEFAULT_LOCAL_SAMPLE.to_owned();
                        url_input.set(sample.clone());
                        launch_sample(sample, false);
                    },

                    div {
                        display: "flex",
                        flex_direction: "row",
                        align_items: "center",
                        flex: "1",

                        div {
                            width: "34px",
                            height: "34px",
                            background_color: "#1D283A",
                            border_radius: "9px",
                            margin_right: "12px",
                            display: "flex",
                            align_items: "center",
                            justify_content: "center",
                            p {
                                font_size: "15px",
                                font_weight: "bold",
                                color: "#60A5FA",
                                "W"
                            }
                        }

                        div {
                            display: "flex",
                            flex_direction: "column",
                            flex: "1",

                            p {
                                font_size: "13px",
                                font_weight: "bold",
                                color: "#F1F5F9",
                                margin_bottom: "2px",
                                "Calculator Demo"
                            }
                            p {
                                font_size: "11px",
                                color: "#8B949E",
                                "lynx_dioxus_calculator.wasm · Local release build"
                            }
                        }
                    }

                    div {
                        background_color: "#1E293B",
                        border_radius: "6px",
                        padding_left: "9px",
                        padding_right: "9px",
                        padding_top: "5px",
                        padding_bottom: "5px",
                        p {
                            font_size: "11px",
                            font_weight: "bold",
                            color: "#60A5FA",
                            "Launch"
                        }
                    }
                }

                // Recent History section
                div {
                    display: "flex",
                    flex_direction: "row",
                    align_items: "center",
                    justify_content: "space-between",
                    margin_bottom: "8px",

                    p {
                        font_size: "11px",
                        font_weight: "bold",
                        color: "#64748B",
                        "RECENT HISTORY"
                    }
                    p {
                        font_size: "11px",
                        color: "#475569",
                        "{history_count_label}"
                    }
                }

                if history_items.is_empty() {
                    div {
                        background_color: "#13161F",
                        border_width: "1px",
                        border_style: "solid",
                        border_color: "#202534",
                        border_radius: "12px",
                        padding_left: "16px",
                        padding_right: "16px",
                        padding_top: "18px",
                        padding_bottom: "18px",
                        display: "flex",
                        flex_direction: "column",

                        p {
                            font_size: "13px",
                            font_weight: "bold",
                            color: "#94A3B8",
                            margin_bottom: "4px",
                            "No pages opened yet"
                        }
                        p {
                            font_size: "12px",
                            color: "#64748B",
                            "Type or paste any http(s)://...wasm address above, or launch the local demo."
                        }
                    }
                } else {
                    div {
                        display: "flex",
                        flex_direction: "column",
                        for entry in history_items {
                            {
                                let entry_click = entry.clone();
                                let label = file_label(&entry);
                                let launch_entry = launch_source.clone();
                                rsx! {
                                    button {
                                        key: "{entry}",
                                        background_color: "#161922",
                                        border_width: "1px",
                                        border_style: "solid",
                                        border_color: "#242A3A",
                                        border_radius: "10px",
                                        padding_left: "13px",
                                        padding_right: "13px",
                                        padding_top: "10px",
                                        padding_bottom: "10px",
                                        margin_bottom: "8px",
                                        display: "flex",
                                        flex_direction: "column",
                                        onclick: move |_| {
                                            url_input.set(entry_click.clone());
                                            launch_entry(entry_click.clone(), false);
                                        },
                                        p {
                                            font_size: "13px",
                                            font_weight: "bold",
                                            color: "#E2E8F0",
                                            margin_bottom: "2px",
                                            "{label}"
                                        }
                                        p {
                                            font_size: "11px",
                                            color: "#64748B",
                                            "{entry}"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Bottom browser status footer
            div {
                background_color: "#13161E",
                border_top_width: "1px",
                border_top_style: "solid",
                border_top_color: "#222736",
                padding_left: "16px",
                padding_right: "16px",
                padding_top: "8px",
                padding_bottom: "8px",
                display: "flex",
                flex_direction: "row",
                align_items: "center",
                justify_content: "space-between",

                div {
                    display: "flex",
                    flex_direction: "row",
                    align_items: "center",

                    div {
                        width: "7px",
                        height: "7px",
                        border_radius: "4px",
                        background_color: if has_viewer { "#22C55E" } else { "#475569" },
                        margin_right: "7px",
                    }
                    p {
                        font_size: "11px",
                        color: "#94A3B8",
                        if has_viewer { "Viewer window active" } else { "No active viewer" }
                    }
                }

                p {
                    font_size: "11px",
                    color: "#64748B",
                    "WAMR Fast-Interp · Zero JS"
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_from_source_handles_urls_queries_and_paths() {
        assert_eq!(
            title_from_source("https://example.com/demos/calculator.wasm?v=2#top"),
            "Wasm · calculator.wasm"
        );
        assert_eq!(
            title_from_source("target/wasm32-unknown-unknown/release/app.wasm"),
            "Wasm · app.wasm"
        );
    }

    #[test]
    fn fetch_wasm_rejects_empty_and_non_wasm_files() {
        assert!(fetch_wasm("   ").is_err());

        let tmp = std::env::temp_dir().join("lynx_wasm_browser_invalid_test.wasm");
        std::fs::write(&tmp, b"<html>404 not found</html>").unwrap();
        let err = fetch_wasm(tmp.to_str().unwrap()).unwrap_err();
        let _ = std::fs::remove_file(&tmp);
        assert!(err.contains("Invalid Wasm binary"), "unexpected err: {err}");
    }

    #[test]
    fn fetch_wasm_reads_local_and_file_urls() {
        let tmp = std::env::temp_dir().join("lynx_wasm_browser_valid_test.wasm");
        let valid_module = [0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];
        std::fs::write(&tmp, valid_module).unwrap();

        let fetched = fetch_wasm(tmp.to_str().unwrap()).unwrap();
        assert_eq!(fetched.bytes, valid_module);

        let file_url = format!("file://{}", tmp.display());
        let fetched_url = fetch_wasm(&file_url).unwrap();
        assert_eq!(fetched_url.bytes, valid_module);

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn parse_clipboard_text_accepts_urls_and_rejects_binary() {
        assert_eq!(
            parse_clipboard_text(b"  https://example.com/app.wasm\n").unwrap(),
            "https://example.com/app.wasm"
        );
        assert!(parse_clipboard_text(b"").is_err());
        assert!(parse_clipboard_text(b"   \n\t ").is_err());
        assert!(parse_clipboard_text(b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR").is_err());
        assert!(parse_clipboard_text(b"\0asm\x01\x00\x00\x00").is_err());
        assert!(parse_clipboard_text(b"line1\nline2").is_err());
        assert!(parse_clipboard_text(&vec![b'a'; MAX_CLIPBOARD_BYTES + 1]).is_err());
    }
}
