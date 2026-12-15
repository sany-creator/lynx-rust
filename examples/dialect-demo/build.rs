use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::PathBuf;

const PLATFORMS: &[&str] = &["macos", "macos15", "win11", "win10", "winxp", "gnome"];

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());

    let read = |rel: &str| {
        let path = manifest_dir.join(rel);
        println!("cargo:rerun-if-changed={}", path.display());
        fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
    };

    let base_vars = parse_block_vars(&read("themes/tokens.css"), ":root");

    // Collect every theme's variable table first so we can compute the union of all keys.
    let mut theme_tables: Vec<(String, BTreeMap<String, String>)> = Vec::new();
    theme_tables.push((".dialect-root".into(), resolve_all(&base_vars)));

    for &platform in PLATFORMS {
        let css = read(&format!("themes/{platform}.css"));
        let light_sel = format!("[data-theme=\"{platform}\"]");
        let dark_sel = format!("[data-theme=\"{platform}\"][data-mode=\"dark\"]");

        let mut light_vars = base_vars.clone();
        light_vars.extend(parse_block_vars(&css, &light_sel));
        theme_tables.push((
            format!(".dialect-root.theme-{platform}"),
            resolve_all(&light_vars),
        ));

        let dark_overrides = parse_block_vars(&css, &dark_sel);
        if !dark_overrides.is_empty() {
            let mut dark_vars = light_vars;
            dark_vars.extend(dark_overrides);
            theme_tables.push((
                format!(".dialect-root.theme-{platform}.mode-dark"),
                resolve_all(&dark_vars),
            ));
        }
    }

    // LynxEngine's legacy CSS variable update path does not delete variables when an old
    // theme class is removed. Emit the full union of keys on every theme class so switching
    // themes at runtime overwrites 100% of variables with zero stale leakage.
    let all_keys: BTreeSet<String> = theme_tables
        .iter()
        .flat_map(|(_, map)| map.keys().cloned())
        .collect();

    let mut combined = String::new();
    for (selector, mut vars) in theme_tables {
        for key in &all_keys {
            vars.entry(key.clone())
                .or_insert_with(|| reset_default_for_key(key).to_owned());
        }
        emit_var_rule(&mut combined, &selector, &vars);
    }

    combined.push_str(&read("themes/components.css"));
    combined.push('\n');
    combined.push_str(&read("themes/window.css"));
    combined.push('\n');
    combined.push_str(&read("themes/corridor.css"));
    combined.push('\n');

    let combined_path = out_dir.join("dialect.css");
    fs::write(&combined_path, &combined).expect("failed to write combined dialect.css");

    let prebuilt = manifest_dir.join("themes/dialect.lynx.css");
    println!("cargo:rerun-if-changed={}", prebuilt.display());
    if let Err(err) = lynx_css_build::compile_global(&combined_path, "dialect.lynx.css") {
        println!(
            "cargo:warning=lynx-cssc compilation failed, using prebuilt dialect.lynx.css: {err}"
        );
        let out = out_dir.join("dialect.lynx.css");
        fs::copy(&prebuilt, &out).expect("copy prebuilt themes/dialect.lynx.css");
    }
}

fn reset_default_for_key(key: &str) -> &'static str {
    if key.contains("shadow") || key.contains("image") || key.contains("mask") {
        "none"
    } else if key == "--switch-radius" || key == "--switch-knob-radius" {
        "999px"
    } else if key.contains("color")
        || key.contains("-bg")
        || key.contains("-fg")
        || key.contains("-border")
        || key.contains("stroke")
    {
        "transparent"
    } else if key.contains("duration") {
        "0ms"
    } else if key.contains("opacity") {
        "1"
    } else if key.contains("weight") {
        "400"
    } else if key.contains("justify") {
        "flex-start"
    } else if key.contains("width") && key.contains("tabs-list") {
        "100%"
    } else {
        "0px"
    }
}

fn emit_var_rule(out: &mut String, selector: &str, vars: &BTreeMap<String, String>) {
    out.push_str(selector);
    out.push_str(" {\n");
    for (k, v) in vars {
        out.push_str("  ");
        out.push_str(k);
        out.push_str(": ");
        out.push_str(v);
        out.push_str(";\n");
    }
    out.push_str("}\n\n");
}

fn parse_block_vars(css: &str, target: &str) -> BTreeMap<String, String> {
    let clean = strip_comments(css);
    let mut vars = BTreeMap::new();
    let mut rest = clean.as_str();

    while let Some(open) = rest.find('{') {
        let sel = rest[..open].trim();
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find('}') else {
            break;
        };
        let body = &after_open[..close];
        rest = &after_open[close + 1..];

        if sel.split(',').any(|s| s.trim() == target) {
            for decl in body.split(';') {
                let decl = decl.trim();
                if decl.is_empty() {
                    continue;
                }
                if let Some((name, val)) = decl.split_once(':') {
                    let name = name.trim();
                    let val = collapse_ws(val.trim());
                    if name.starts_with("--") && !val.is_empty() {
                        vars.insert(name.to_owned(), val);
                    }
                }
            }
        }
    }
    vars
}

fn resolve_all(raw: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (k, v) in raw {
        out.insert(k.clone(), resolve_value(v, raw, 0));
    }

    // Explicit defaults for optional alias tokens consumed by components.css.
    let defaults: &[(&str, &str)] = &[
        ("--btn-bg-disabled", "--disabled-bg"),
        ("--btn-border-disabled", "--disabled-border"),
        ("--btn-fg-disabled", "--disabled-fg"),
        ("--btn-fg-active", "--btn-fg"),
        ("--btn-border-active", "--btn-border"),
        ("--btn-shadow-active", "--btn-shadow"),
        ("--primary-border-active", "--primary-border"),
        ("--primary-shadow-active", "--primary-shadow"),
        ("--check-bg-hover", "--check-bg"),
        ("--check-bg-active", "--check-bg"),
        ("--check-bg-checked-hover", "--check-bg-checked"),
        ("--check-border-hover", "--check-border"),
        ("--check-border-active", "--check-border"),
        ("--check-border-checked-hover", "--check-border-checked"),
        ("--check-shadow-checked", "--check-shadow"),
        ("--check-bg-disabled", "--disabled-bg"),
        ("--check-border-disabled", "--disabled-border"),
        ("--check-mark-disabled", "--ui-text-disabled"),
        ("--radio-border-color", "--radio-border"),
        ("--radio-border-hover", "--radio-border"),
        ("--radio-border-active", "--radio-border"),
        ("--radio-bg-active", "--radio-bg"),
        ("--radio-shadow-checked", "--radio-shadow"),
        ("--switch-knob-w", "--switch-knob"),
        ("--switch-bg-active", "--switch-bg"),
        ("--switch-bg-checked-active", "--switch-bg-on"),
        ("--seg-hover-fg", "--seg-fg"),
        ("--seg-active-bg", "--seg-hover-bg"),
        ("--seg-selected-hover-bg", "--seg-selected-bg"),
        ("--seg-selected-active-bg", "--seg-selected-bg"),
        ("--tabs-selected-hover-bg", "--tabs-selected-bg"),
        ("--tabs-selected-active-bg", "--tabs-selected-bg"),
    ];
    for &(alias, fallback_key) in defaults {
        if !out.contains_key(alias) {
            if let Some(val) = out.get(fallback_key).cloned() {
                out.insert(alias.to_owned(), val);
            }
        }
    }

    // Explicit literal defaults so switching away from WinXP never leaves 0px/bevel values behind.
    let literals: &[(&str, &str)] = &[
        ("--choice-gap", "8px"),
        ("--btn-shadow-disabled", "none"),
        ("--switch-radius", "999px"),
        ("--switch-knob-radius", "999px"),
        ("--switch-track-shadow", "none"),
        ("--switch-mark-color", "transparent"),
        ("--radio-shadow", "none"),
        ("--tabs-list-width", "100%"),
        ("--tabs-list-justify", "flex-start"),
        ("--tabs-list-pad-top", "0px"),
        ("--tabs-list-pad-x", "0px"),
        ("--tabs-list-pad-bottom", "0px"),
        ("--tabs-list-radius", "0px"),
        ("--tabs-list-overlap", "0px"),
        ("--tabs-selected-lift", "0px"),
        ("--tabs-panel-inset-x", "0px"),
        ("--tabs-panel-radius-top", "0px"),
        ("--seg-pad", "0px"),
        ("--seg-border-w", "0px"),
        ("--seg-border", "transparent"),
        ("--seg-shadow", "none"),
        ("--seg-item-radius", "0px"),
        ("--seg-selected-shadow", "none"),
    ];
    for &(key, lit) in literals {
        out.entry(key.to_owned()).or_insert_with(|| lit.to_owned());
    }

    // Compose button box-shadow with optional bottom stroke (valid CSS even when base shadow is `none`).
    let compose_shadow = |base: &str, stroke: &str| -> String {
        let has_base = !base.is_empty() && base != "none";
        let has_stroke = !stroke.is_empty() && stroke != "transparent" && stroke != "none";
        match (has_base, has_stroke) {
            (true, true) => format!("{base}, inset 0 -1px 0 {stroke}"),
            (true, false) => base.to_owned(),
            (false, true) => format!("inset 0 -1px 0 {stroke}"),
            (false, false) => "none".to_owned(),
        }
    };
    let btn_stroke = out
        .get("--btn-bottom-stroke")
        .cloned()
        .unwrap_or_else(|| "transparent".into());
    let primary_stroke = out
        .get("--primary-bottom-stroke")
        .cloned()
        .unwrap_or_else(|| "transparent".into());
    let btn_sh = out
        .get("--btn-shadow")
        .cloned()
        .unwrap_or_else(|| "none".into());
    let btn_sh_act = out
        .get("--btn-shadow-active")
        .cloned()
        .unwrap_or_else(|| btn_sh.clone());
    let pri_sh = out
        .get("--primary-shadow")
        .cloned()
        .unwrap_or_else(|| "none".into());
    let pri_sh_act = out
        .get("--primary-shadow-active")
        .cloned()
        .unwrap_or_else(|| pri_sh.clone());

    out.insert(
        "--btn-box-shadow".into(),
        compose_shadow(&btn_sh, &btn_stroke),
    );
    out.insert(
        "--btn-box-shadow-active".into(),
        compose_shadow(&btn_sh_act, &btn_stroke),
    );
    out.insert(
        "--primary-box-shadow".into(),
        compose_shadow(&pri_sh, &primary_stroke),
    );
    out.insert(
        "--primary-box-shadow-active".into(),
        compose_shadow(&pri_sh_act, &primary_stroke),
    );

    // LynxEngine does not support `calc()` inside gradient color stops (Win11 progress track)
    // or `repeating-linear-gradient` (WinXP progress fill). Provide clean solid fallbacks.
    if let Some(img) = out.get("--progress-track-image") {
        if img.contains("calc(") {
            let is_dark = out
                .get("--ui-surface")
                .is_some_and(|s| s.starts_with("#1") || s.starts_with("#2"));
            out.insert(
                "--progress-track".into(),
                if is_dark {
                    "rgba(255, 255, 255, 0.28)".into()
                } else {
                    "rgba(0, 0, 0, 0.25)".into()
                },
            );
            out.insert("--progress-track-image".into(), "none".into());
        }
    }
    if let Some(img) = out.get("--progress-fill-image") {
        if img.contains("repeating-linear-gradient") {
            let accent = out
                .get("--ui-accent")
                .cloned()
                .unwrap_or_else(|| "#0a246a".into());
            out.insert("--progress-fill".into(), accent);
            out.insert("--progress-fill-image".into(), "none".into());
        }
    }

    // Precompute px expressions so LynxEngine doesn't need nested var() inside calc().
    let px = |key: &str| -> f64 {
        out.get(key)
            .and_then(|s| s.trim().strip_suffix("px"))
            .and_then(|n| n.parse::<f64>().ok())
            .unwrap_or(0.0)
    };
    let travel = (px("--switch-w")
        - px("--switch-knob-w")
        - 2.0 * px("--switch-pad")
        - 2.0 * px("--switch-border-w"))
    .max(0.0);
    let tabs_selected_h = px("--tabs-h") + px("--tabs-selected-lift");
    let overlap = px("--tabs-list-overlap");
    let panel_pad = px("--tabs-panel-pad");
    let panel_pad_top = if overlap < -2.0 {
        panel_pad + (-overlap)
    } else {
        panel_pad
    };
    out.insert("--switch-travel".into(), format!("{travel}px"));
    out.insert("--tabs-selected-h".into(), format!("{tabs_selected_h}px"));
    out.insert("--tabs-panel-pad-top".into(), format!("{panel_pad_top}px"));

    // macOS uses `fit-content` for centered capsule tab strip; Lynx supports `auto` on flex row
    // with `align-self: center`, while other platforms stretch `100%`.
    let tabs_align = if out
        .get("--tabs-list-width")
        .is_some_and(|w| w == "fit-content")
    {
        out.insert("--tabs-list-width".into(), "auto".into());
        "center"
    } else {
        "stretch"
    };
    out.insert("--tabs-list-align".into(), tabs_align.into());

    out
}

fn resolve_value(val: &str, vars: &BTreeMap<String, String>, depth: usize) -> String {
    if depth > 8 || !val.contains("var(") {
        return val.to_owned();
    }
    let bytes = val.as_bytes();
    let mut out = String::with_capacity(val.len());
    let mut i = 0;
    while i < bytes.len() {
        if val[i..].starts_with("var(") {
            let start = i + 4;
            let mut paren = 1usize;
            let mut j = start;
            while j < bytes.len() && paren > 0 {
                match bytes[j] {
                    b'(' => paren += 1,
                    b')' => paren -= 1,
                    _ => {}
                }
                j += 1;
            }
            if paren == 0 {
                let inner = val[start..j - 1].trim();
                let (name, fallback) = split_top_comma(inner);
                let replacement = if let Some(target) = vars.get(name) {
                    resolve_value(target, vars, depth + 1)
                } else if let Some(fb) = fallback {
                    resolve_value(fb, vars, depth + 1)
                } else {
                    String::new()
                };
                out.push_str(&replacement);
                i = j;
                continue;
            }
        }
        let ch = val[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn split_top_comma(s: &str) -> (&str, Option<&str>) {
    let mut depth = 0usize;
    for (idx, b) in s.bytes().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => return (s[..idx].trim(), Some(s[idx + 1..].trim())),
            _ => {}
        }
    }
    (s.trim(), None)
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        if let Some(end) = rest[start + 2..].find("*/") {
            rest = &rest[start + 2 + end + 2..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
