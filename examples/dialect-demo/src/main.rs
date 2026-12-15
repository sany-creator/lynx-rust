#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod components;

use components::{
    ButtonVariant, DialectButton, DialectCheckbox, DialectProgress, DialectRadio,
    DialectSegmentedControl, DialectSwitch, DialectTabs, DialectTextField,
};
use lynx_dioxus::prelude::*;
use lynx_dioxus::{DioxusApp, WindowConfig};

const DIALECT_CSS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/dialect.lynx.css"));

#[derive(Clone, Copy, PartialEq, Eq)]
enum Platform {
    MacOS26,
    MacOS15,
    Win11,
    Win10,
    WinXP,
    Gnome,
}

impl Platform {
    const ALL: &[Platform] = &[
        Platform::MacOS26,
        Platform::MacOS15,
        Platform::Win11,
        Platform::Win10,
        Platform::WinXP,
        Platform::Gnome,
    ];

    fn label(self) -> &'static str {
        match self {
            Platform::MacOS26 => "macOS 26",
            Platform::MacOS15 => "macOS 15",
            Platform::Win11 => "Win 11",
            Platform::Win10 => "Win 10",
            Platform::WinXP => "Win XP",
            Platform::Gnome => "GNOME",
        }
    }

    fn theme_class(self) -> &'static str {
        match self {
            Platform::MacOS26 => "theme-macos",
            Platform::MacOS15 => "theme-macos15",
            Platform::Win11 => "theme-win11",
            Platform::Win10 => "theme-win10",
            Platform::WinXP => "theme-winxp",
            Platform::Gnome => "theme-gnome",
        }
    }

    fn supports_dark(self) -> bool {
        !matches!(self, Platform::WinXP)
    }
}

#[derive(Clone, Copy)]
struct InitialTheme {
    platform: Platform,
    dark: bool,
}

fn main() {
    if let Ok(out_dir) = std::env::var("DIALECT_SNAPSHOT_DIR") {
        capture_snapshots(&out_dir);
        return;
    }

    lynx_host::run_window(
        WindowConfig::default()
            .with_title("Dialect UI × lynx-rust")
            .with_size(640.0, 760.0)
            .with_min_size(480.0, 560.0),
        DioxusApp::new(Gallery).with_compiled_css(DIALECT_CSS),
    );
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn capture_snapshots(out_dir: &str) {
    let dir = std::path::Path::new(out_dir);
    std::fs::create_dir_all(dir).expect("create snapshot dir");

    let cases = [
        ("macos26-light.png", Platform::MacOS26, false),
        ("macos26-dark.png", Platform::MacOS26, true),
        ("win11-light.png", Platform::Win11, false),
        ("winxp-light.png", Platform::WinXP, false),
        ("gnome-dark.png", Platform::Gnome, true),
    ];

    for (filename, platform, dark) in cases {
        let app = DioxusApp::new(Gallery)
            .with_compiled_css(DIALECT_CSS)
            .with_context(InitialTheme { platform, dark });
        let frame = lynx_host::render_headless(640, 760, 2.0, app)
            .unwrap_or_else(|e| panic!("headless render failed for {filename}: {e}"));
        let path = dir.join(filename);
        write_rgba_png(&path, frame.width, frame.height, &frame.rgba);
        println!(
            "saved {} ({}x{})",
            path.display(),
            frame.width,
            frame.height
        );
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn write_rgba_png(path: &std::path::Path, width: u32, height: u32, rgba: &[u8]) {
    // Write a minimal uncompressed zlib PNG (zero extra crate dependencies).
    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= b as u32;
            for _ in 0..8 {
                crc = if (crc & 1) != 0 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }
    fn adler32(data: &[u8]) -> u32 {
        let (mut a, mut b) = (1u32, 0u32);
        for &byte in data {
            a = (a + byte as u32) % 65521;
            b = (b + a) % 65521;
        }
        (b << 16) | a
    }
    fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(tag);
        out.extend_from_slice(data);
        let mut crc_in = Vec::with_capacity(4 + data.len());
        crc_in.extend_from_slice(tag);
        crc_in.extend_from_slice(data);
        out.extend_from_slice(&crc32(&crc_in).to_be_bytes());
    }

    let stride = (width as usize) * 4;
    let mut raw = Vec::with_capacity((stride + 1) * (height as usize));
    for y in 0..height as usize {
        raw.push(0); // filter: None
        raw.extend_from_slice(&rgba[y * stride..(y + 1) * stride]);
    }
    let mut zlib = Vec::with_capacity(raw.len() + (raw.len() / 65535 + 1) * 5 + 6);
    zlib.extend_from_slice(&[0x78, 0x01]);
    let mut pos = 0;
    while pos < raw.len() {
        let len = (raw.len() - pos).min(65535);
        let is_last = pos + len == raw.len();
        zlib.push(if is_last { 0x01 } else { 0x00 });
        zlib.extend_from_slice(&(len as u16).to_le_bytes());
        zlib.extend_from_slice(&(!(len as u16)).to_le_bytes());
        zlib.extend_from_slice(&raw[pos..pos + len]);
        pos += len;
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = Vec::new();
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut png, b"IHDR", &ihdr);
    chunk(&mut png, b"IDAT", &zlib);
    chunk(&mut png, b"IEND", &[]);
    std::fs::write(path, png).expect("write png");
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn capture_snapshots(_out_dir: &str) {
    panic!(
        "DIALECT_SNAPSHOT_DIR headless rendering is currently supported on macOS and Windows only"
    );
}

#[component]
fn Gallery() -> Element {
    let initial = try_use_context::<InitialTheme>();
    let mut platform = use_signal(|| initial.map(|t| t.platform).unwrap_or(Platform::MacOS26));
    let mut dark = use_signal(|| initial.map(|t| t.dark).unwrap_or(false));
    let mut clicks = use_signal(|| 0u32);
    let mut switch_on = use_signal(|| true);
    let mut check_a = use_signal(|| true);
    let mut check_b = use_signal(|| false);
    let mut radio_idx = use_signal(|| 0usize);
    let mut seg_idx = use_signal(|| 1usize);
    let mut tab_idx = use_signal(|| 0usize);
    let mut progress = use_signal(|| 62.0f64);
    let mut field_focused = use_signal(|| false);

    let current_platform = platform();
    let is_dark = dark() && current_platform.supports_dark();
    let root_class = if is_dark {
        format!("dialect-root {} mode-dark", current_platform.theme_class())
    } else {
        format!("dialect-root {}", current_platform.theme_class())
    };

    rsx! {
        div {
            class: "{root_class}",
            div {
                class: "gallery-header",
                div {
                    class: "gallery-header-col",
                    p {
                        class: "gallery-title",
                        "Dialect UI × lynx-rust"
                    }
                    p {
                        class: "gallery-subtitle",
                        "{current_platform.label()} · "
                        if is_dark { "Dark" } else { "Light" }
                    }
                }
                if current_platform.supports_dark() {
                    DialectSwitch {
                        checked: is_dark,
                        label: "Dark".to_string(),
                        onchange: move |v| dark.set(v),
                    }
                }
            }

            div {
                class: "gallery-bar",
                for p in Platform::ALL.iter().copied() {
                    div {
                        key: "{p.label()}",
                        class: "gallery-gap-sm",
                        DialectButton {
                            variant: if p == current_platform {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Default
                            },
                            label: p.label().to_string(),
                            onclick: move |_| platform.set(p),
                        }
                    }
                }
            }

            div {
                class: "gallery-section",
                p { class: "gallery-section-title", "BUTTONS" }
                div {
                    class: "gallery-row",
                    div {
                        class: "gallery-gap",
                        DialectButton {
                            variant: ButtonVariant::Primary,
                            label: format!("Primary ({})", clicks()),
                            onclick: move |_| clicks += 1,
                        }
                    }
                    div {
                        class: "gallery-gap",
                        DialectButton {
                            label: "Default".to_string(),
                            onclick: move |_| clicks += 1,
                        }
                    }
                    div {
                        class: "gallery-gap",
                        DialectButton {
                            disabled: true,
                            label: "Disabled".to_string(),
                        }
                    }
                }
            }

            div {
                class: "gallery-section",
                p { class: "gallery-section-title", "SELECTION CONTROLS" }
                div {
                    class: "gallery-row",
                    div {
                        class: "gallery-gap",
                        DialectSwitch {
                            checked: switch_on(),
                            label: "Notifications".to_string(),
                            onchange: move |v| switch_on.set(v),
                        }
                    }
                    div {
                        class: "gallery-gap",
                        DialectCheckbox {
                            checked: check_a(),
                            label: "Auto-save".to_string(),
                            onchange: move |v| check_a.set(v),
                        }
                    }
                    div {
                        class: "gallery-gap",
                        DialectCheckbox {
                            checked: check_b(),
                            label: "Beta channel".to_string(),
                            onchange: move |v| check_b.set(v),
                        }
                    }
                }
                div {
                    class: "gallery-row",
                    for (idx, label) in ["Compact", "Standard", "Comfortable"].into_iter().enumerate() {
                        div {
                            key: "{idx}",
                            class: "gallery-gap",
                            DialectRadio {
                                selected: radio_idx() == idx,
                                label: label.to_string(),
                                onselect: move |_| radio_idx.set(idx),
                            }
                        }
                    }
                }
            }

            div {
                class: "gallery-section",
                p { class: "gallery-section-title", "SEGMENTED CONTROL & PROGRESS" }
                div {
                    class: "gallery-row",
                    div {
                        class: "gallery-gap",
                        DialectSegmentedControl {
                            items: vec!["Day".into(), "Week".into(), "Month".into()],
                            selected: seg_idx(),
                            onchange: move |idx| seg_idx.set(idx),
                        }
                    }
                    div {
                        class: "gallery-gap",
                        DialectButton {
                            label: "-10%".to_string(),
                            onclick: move |_| progress.set((progress() - 10.0).max(0.0)),
                        }
                    }
                    div {
                        class: "gallery-gap",
                        DialectButton {
                            label: "+10%".to_string(),
                            onclick: move |_| progress.set((progress() + 10.0).min(100.0)),
                        }
                    }
                }
                div {
                    class: "gallery-row",
                    div {
                        class: "gallery-gap",
                        flex: "1",
                        DialectProgress { value: progress() }
                    }
                    p {
                        class: "gallery-caption",
                        "{progress():.0}%"
                    }
                }
            }

            div {
                class: "gallery-section",
                p { class: "gallery-section-title", "TEXT FIELD" }
                DialectTextField {
                    label: "Workspace name".to_string(),
                    value: if field_focused() { "lynx-rust".to_string() } else { String::new() },
                    placeholder: "Click to toggle focus state".to_string(),
                    focused: field_focused(),
                    onclick: move |_| field_focused.toggle(),
                }
            }

            div {
                class: "gallery-section",
                p { class: "gallery-section-title", "TABS" }
                DialectTabs {
                    tabs: vec![
                        (
                            "Overview".into(),
                            "Compiled CSS variables from ykai55/dialect-ui running natively in LynxEngine.".into(),
                        ),
                        (
                            "Tokens".into(),
                            "All 6 platforms x Light/Dark themes compiled directly via lynx-css-build.".into(),
                        ),
                        (
                            "Rendering".into(),
                            "Native :hover, :active, box-shadow, and CSS transitions in Clay.".into(),
                        ),
                    ],
                    selected: tab_idx(),
                    onchange: move |idx| tab_idx.set(idx),
                }
            }
        }
    }
}
