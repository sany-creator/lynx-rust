//! Image Rendering showcase: real `<image>` elements (data:, remote, custom) with `mode` switching.

use lynx_dioxus::prelude::*;

use crate::LaunchArgs;
use crate::theme::ThemeMode;
use crate::ui::{Button, ButtonKind, SectionLabel};

/// A crisp 64×64 RGBA sample PNG (four colored quadrants around a white center) as a `data:` URI.
pub const SAMPLE_PNG_DATA_URI: &str = concat!(
    "data:image/png;base64,",
    "iVBORw0KGgoAAAANSUhEUgAAAEAAAABACAYAAACqaXHeAAAAwUlEQVR42u3QoRHC",
    "UBRE0XgMTdBJOqESGqEPakKg0MEgMZC3L/nMuTNbwJ7pdL4vW+55PWy6CQAAAAAA",
    "AAAAAAAAAAAAAAAAAACA3L7prwDWNDxARcMCVDYcQKJhAJLtHqAjAHsF6AwAAAAA",
    "SgCOt8tStc4e81wyAAAAAAAwGkLVeQAJgDRC5fkYQAqh+nwUoBohcT4OUIWQOt8C",
    "sBYheb4N4BeI9PFNAD6t6ygAAAAAAAAAAAAAAAAAAAAAAACA914ftN/5x8IuJAAA",
    "AABJRU5ErkJggg==",
);

/// An example remote HTTPS image URL (rendered as soon as the host resource fetcher is wired).
pub const REMOTE_IMAGE_URL: &str = "https://picsum.photos/seed/lynx-explorer/320/200";

/// Labels for the three selectable image sources.
const SOURCE_LABELS: [&str; 3] = ["Embedded PNG", "Remote HTTPS", "Custom URL"];

/// Lynx `<image>` content mode.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImageMode {
    ScaleToFill,
    AspectFit,
    AspectFill,
}

impl ImageMode {
    pub const ALL: [ImageMode; 3] = [
        ImageMode::ScaleToFill,
        ImageMode::AspectFit,
        ImageMode::AspectFill,
    ];

    pub const fn lynx_mode(self) -> &'static str {
        match self {
            ImageMode::ScaleToFill => "scaleToFill",
            ImageMode::AspectFit => "aspectFit",
            ImageMode::AspectFill => "aspectFill",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            ImageMode::ScaleToFill => "scaleToFill",
            ImageMode::AspectFit => "aspectFit",
            ImageMode::AspectFill => "aspectFill",
        }
    }
}

#[component]
pub fn ImageShowcase() -> Element {
    let theme = use_context::<Signal<ThemeMode>>();
    let p = theme().palette();
    let launch = use_context::<LaunchArgs>();

    let mut mode = use_signal(|| 0usize);
    let mut source = use_signal(|| {
        if launch.image_url.is_some() {
            2usize
        } else {
            0usize
        }
    });
    let mut custom_url = use_signal(|| {
        launch
            .image_url
            .clone()
            .unwrap_or_else(|| REMOTE_IMAGE_URL.to_owned())
    });

    let src = match source() {
        0 => SAMPLE_PNG_DATA_URI.to_owned(),
        1 => REMOTE_IMAGE_URL.to_owned(),
        _ => custom_url(),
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

                // The <image> element
                div {
                    background_color: "{p.surface}",
                    border_width: "1px",
                    border_style: "solid",
                    border_color: "{p.border}",
                    border_radius: "14px",
                    padding: "12px",
                    margin_bottom: "16px",
                    display: "flex",
                    flex_direction: "column",

                    img {
                        src: "{src}",
                        "mode": "{ImageMode::ALL[mode()].lynx_mode()}",
                        style: "width: 100%; height: 200px; border-radius: 10px;",
                    }
                }

                SectionLabel { label: "SOURCE".to_owned() }

                div {
                    display: "flex",
                    flex_direction: "row",
                    flex_wrap: "wrap",
                    margin_bottom: "16px",

                    for (i, label) in SOURCE_LABELS.iter().enumerate() {
                        {
                            let active = source() == i;
                            rsx! {
                                button {
                                    key: "{label}",
                                    height: "32px",
                                    padding_left: "12px",
                                    padding_right: "12px",
                                    background_color: if active { "{p.elevated}" } else { "{p.surface}" },
                                    border_width: "1px",
                                    border_style: "solid",
                                    border_color: if active { "{p.accent}" } else { "{p.border}" },
                                    border_radius: "8px",
                                    margin_right: "8px",
                                    margin_bottom: "6px",
                                    display: "flex",
                                    align_items: "center",
                                    justify_content: "center",
                                    onclick: move |_| source.set(i),
                                    span {
                                        font_size: "12px",
                                        font_weight: "bold",
                                        color: if active { "{p.accent}" } else { "{p.muted}" },
                                        "{label}"
                                    }
                                }
                            }
                        }
                    }
                }

                SectionLabel { label: "CONTENT MODE".to_owned() }

                div {
                    display: "flex",
                    flex_direction: "row",
                    flex_wrap: "wrap",
                    margin_bottom: "16px",

                    for (i, m) in ImageMode::ALL.iter().enumerate() {
                        {
                            let active = mode() == i;
                            rsx! {
                                button {
                                    key: "{m.label()}",
                                    height: "32px",
                                    padding_left: "12px",
                                    padding_right: "12px",
                                    background_color: if active { "{p.elevated}" } else { "{p.surface}" },
                                    border_width: "1px",
                                    border_style: "solid",
                                    border_color: if active { "{p.accent}" } else { "{p.border}" },
                                    border_radius: "8px",
                                    margin_right: "8px",
                                    margin_bottom: "6px",
                                    display: "flex",
                                    align_items: "center",
                                    justify_content: "center",
                                    onclick: move |_| mode.set(i),
                                    span {
                                        font_size: "12px",
                                        font_weight: "bold",
                                        color: if active { "{p.accent}" } else { "{p.muted}" },
                                        "{m.label()}"
                                    }
                                }
                            }
                        }
                    }
                }

                SectionLabel { label: "CUSTOM URL".to_owned() }

                div {
                    display: "flex",
                    flex_direction: "row",
                    align_items: "center",
                    margin_bottom: "16px",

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
                            placeholder: "https://…/image.png",
                            value: "{custom_url}",
                            oninput: move |e| custom_url.set(e.value()),
                        }
                    }

                    Button {
                        label: "Load".to_owned(),
                        kind: ButtonKind::Primary,
                        onclick: move |_| source.set(2),
                    }
                }

                span {
                    font_size: "12px",
                    color: "{p.muted}",
                    "Supports embedded data: URIs, remote http(s):// URLs, and file:// local paths via lynx-host's native resource fetcher."
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
        const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

        fn value(c: u8) -> Result<u8, String> {
            TABLE
                .iter()
                .position(|&t| t == c)
                .map(|i| i as u8)
                .ok_or_else(|| format!("invalid base64 character: {}", c as char))
        }

        let mut out = Vec::with_capacity(input.len() * 3 / 4);
        let mut buf = 0u32;
        let mut bits = 0u32;
        for &c in input.as_bytes() {
            if c == b'=' {
                break;
            }
            buf = (buf << 6) | u32::from(value(c)?);
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((buf >> bits) as u8);
            }
        }
        Ok(out)
    }

    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn png_is_valid(bytes: &[u8]) -> bool {
        const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
        if bytes.len() < 8 || &bytes[..8] != SIGNATURE {
            return false;
        }
        let mut offset = 8usize;
        let mut seen_ihdr = false;
        while offset + 12 <= bytes.len() {
            let len = u32::from_be_bytes([
                bytes[offset],
                bytes[offset + 1],
                bytes[offset + 2],
                bytes[offset + 3],
            ]) as usize;
            let chunk = &bytes[offset + 4..offset + 8];
            let body_end = offset + 8 + len;
            if body_end + 4 > bytes.len() {
                return false;
            }
            let expected = u32::from_be_bytes([
                bytes[body_end],
                bytes[body_end + 1],
                bytes[body_end + 2],
                bytes[body_end + 3],
            ]);
            if crc32(&bytes[offset + 4..body_end]) != expected {
                return false;
            }
            if chunk == b"IHDR" {
                seen_ihdr = true;
            }
            if chunk == b"IEND" {
                return seen_ihdr && len == 0;
            }
            offset = body_end + 4;
        }
        false
    }

    fn ihdr(bytes: &[u8]) -> Option<(u32, u32, u8, u8)> {
        let mut offset = 8usize;
        while offset + 12 <= bytes.len() {
            let len = u32::from_be_bytes([
                bytes[offset],
                bytes[offset + 1],
                bytes[offset + 2],
                bytes[offset + 3],
            ]) as usize;
            if &bytes[offset + 4..offset + 8] == b"IHDR" && len >= 13 {
                let body = &bytes[offset + 8..offset + 21];
                let w = u32::from_be_bytes([body[0], body[1], body[2], body[3]]);
                let h = u32::from_be_bytes([body[4], body[5], body[6], body[7]]);
                return Some((w, h, body[8], body[9]));
            }
            offset += 12 + len;
        }
        None
    }

    #[test]
    fn sample_png_data_uri_decodes_to_valid_png_with_correct_crc() {
        let payload = SAMPLE_PNG_DATA_URI
            .strip_prefix("data:image/png;base64,")
            .expect("data URI prefix");
        let bytes = base64_decode(payload).expect("valid base64");
        assert!(
            png_is_valid(&bytes),
            "PNG signature + chunk CRCs must validate"
        );
    }

    #[test]
    fn sample_png_is_64x64_rgba() {
        let payload = SAMPLE_PNG_DATA_URI
            .strip_prefix("data:image/png;base64,")
            .expect("data URI prefix");
        let bytes = base64_decode(payload).expect("valid base64");
        let (w, h, bit_depth, color_type) = ihdr(&bytes).expect("IHDR chunk");
        assert_eq!((w, h), (64, 64));
        assert_eq!(bit_depth, 8);
        assert_eq!(color_type, 6, "RGBA color type");
    }

    #[test]
    fn base64_decoder_rejects_invalid_characters() {
        assert!(base64_decode("####").is_err());
        assert!(base64_decode("ab=c").is_ok());
    }

    #[test]
    fn image_modes_map_to_lynx_values() {
        assert_eq!(ImageMode::ScaleToFill.lynx_mode(), "scaleToFill");
        assert_eq!(ImageMode::AspectFit.lynx_mode(), "aspectFit");
        assert_eq!(ImageMode::AspectFill.lynx_mode(), "aspectFill");
        assert_eq!(ImageMode::ALL.len(), 3);
    }
}
