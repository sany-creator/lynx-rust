//! Theme mode and resolved color tokens for the Explorer shell.

/// Light or dark Explorer appearance.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ThemeMode {
    /// Dark theme (the default).
    #[default]
    Dark,
    /// Light theme.
    Light,
}

impl ThemeMode {
    /// Human-readable label for the mode.
    pub const fn label(self) -> &'static str {
        match self {
            ThemeMode::Dark => "Dark",
            ThemeMode::Light => "Light",
        }
    }

    /// Resolved color tokens for this mode.
    pub const fn palette(self) -> Palette {
        match self {
            ThemeMode::Dark => Palette {
                canvas: "#0F1117",
                surface: "#161922",
                elevated: "#1E2332",
                border: "#262D3F",
                text: "#F1F5F9",
                muted: "#8B949E",
                primary: "#2563EB",
                accent: "#60A5FA",
                is_dark: true,
            },
            ThemeMode::Light => Palette {
                canvas: "#F5F7FA",
                surface: "#FFFFFF",
                elevated: "#EEF2F6",
                border: "#DCE2EC",
                text: "#0F172A",
                muted: "#64748B",
                primary: "#2563EB",
                accent: "#1D4ED8",
                is_dark: false,
            },
        }
    }

    /// The opposite mode.
    pub const fn toggle(self) -> Self {
        match self {
            ThemeMode::Dark => ThemeMode::Light,
            ThemeMode::Light => ThemeMode::Dark,
        }
    }
}

/// Resolved color tokens for the active [`ThemeMode`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Palette {
    pub canvas: &'static str,
    pub surface: &'static str,
    pub elevated: &'static str,
    pub border: &'static str,
    pub text: &'static str,
    pub muted: &'static str,
    pub primary: &'static str,
    pub accent: &'static str,
    pub is_dark: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palettes_define_every_token_as_hex_colors() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let p = mode.palette();
            for token in [
                p.canvas, p.surface, p.elevated, p.border, p.text, p.muted, p.primary, p.accent,
            ] {
                assert!(token.starts_with('#'), "token must be a hex color: {token}");
                assert_eq!(token.len(), 7, "token must be #RRGGBB: {token}");
            }
        }
    }

    #[test]
    fn dark_and_light_palettes_are_distinct() {
        let dark = ThemeMode::Dark.palette();
        let light = ThemeMode::Light.palette();
        assert!(dark.is_dark);
        assert!(!light.is_dark);
        assert_ne!(dark.canvas, light.canvas);
        assert_ne!(dark.surface, light.surface);
        assert_ne!(dark.text, light.text);
        assert_ne!(dark.muted, light.muted);
        assert_ne!(dark.accent, light.accent);
        // Both themes share the same primary brand hue.
        assert_eq!(dark.primary, light.primary);
    }

    #[test]
    fn toggle_round_trips() {
        assert_eq!(ThemeMode::Dark.toggle(), ThemeMode::Light);
        assert_eq!(ThemeMode::Light.toggle(), ThemeMode::Dark);
    }

    #[test]
    fn labels_are_stable() {
        assert_eq!(ThemeMode::Dark.label(), "Dark");
        assert_eq!(ThemeMode::Light.label(), "Light");
    }
}
