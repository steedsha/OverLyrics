//! Explicit UI theme value object for reusable multi-window components.

use gpui_kit::{Hsla, rgb};

use crate::chrome::{ACCENT_HEX, LIGHT_TEXT_HEX, TEXT_HEX};

/// Three-state visual theme matching OverLyrics's `"light" | "dark" | "glass"` modes:
/// - `Light`: bright translucent frosted surfaces with dark slate ink.
/// - `Dark`: smoked charcoal glass surfaces with crisp light ink.
/// - `Clear`: pure transparent Liquid Glass surfaces with bright white ink and hairline specular rims.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ThemeMode {
    #[default]
    Light,
    Dark,
    Clear,
}

impl ThemeMode {
    /// Cycles through `Light -> Dark -> Clear -> Light`.
    pub const fn next(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Clear,
            Self::Clear => Self::Light,
        }
    }

    /// Whether foreground typography uses dark slate ink (only `Light` uses dark ink;
    /// `Dark` and `Clear` use crisp white ink for dark immersive / wallpaper backdrops).
    pub const fn uses_dark_ink(self) -> bool {
        matches!(self, Self::Light)
    }

    /// Whether surfaces render in Pure Liquid Glass mode.
    pub const fn is_clear_glass(self) -> bool {
        matches!(self, Self::Clear)
    }

    /// Parses OverLyrics's config string (`"light"`, `"dark"`, `"glass"` / `"clear"`).
    pub fn from_config_str(s: &str) -> Self {
        match s {
            "dark" => Self::Dark,
            "glass" | "clear" => Self::Clear,
            _ => Self::Light,
        }
    }

    /// Config string matching OverLyrics's `themeMode` schema.
    pub const fn as_config_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::Clear => "glass",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub light: bool,
    pub clear_glass: bool,
    pub accent_hex: u32,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            light: false,
            clear_glass: false,
            accent_hex: ACCENT_HEX,
        }
    }
}

impl Theme {
    pub const fn dark() -> Self {
        Self {
            light: false,
            clear_glass: false,
            accent_hex: ACCENT_HEX,
        }
    }

    pub const fn light() -> Self {
        Self {
            light: true,
            clear_glass: false,
            accent_hex: ACCENT_HEX,
        }
    }

    pub const fn clear() -> Self {
        Self {
            light: false,
            clear_glass: true,
            accent_hex: ACCENT_HEX,
        }
    }

    pub const fn from_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Light => Self::light(),
            ThemeMode::Dark => Self::dark(),
            ThemeMode::Clear => Self::clear(),
        }
    }

    pub const fn mode(self) -> ThemeMode {
        if self.clear_glass {
            ThemeMode::Clear
        } else if self.light {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        }
    }

    pub const fn with_accent(mut self, accent_hex: u32) -> Self {
        self.accent_hex = accent_hex & 0x00FF_FFFF;
        self
    }

    pub fn text_rgb(self) -> u32 {
        if self.light { LIGHT_TEXT_HEX } else { TEXT_HEX }
    }

    pub fn text(self, alpha: f32) -> Hsla {
        Hsla::from(rgb(self.text_rgb())).opacity(alpha)
    }

    pub fn surface(self, alpha: f32) -> Hsla {
        let hex = if self.light { 0xFA_FC_FF } else { 0x16_18_1D };
        Hsla::from(rgb(hex)).opacity(alpha)
    }

    pub fn border(self, alpha: f32) -> Hsla {
        let hex = if self.clear_glass {
            0xFF_FF_FF
        } else if self.light {
            0x00_00_00
        } else {
            TEXT_HEX
        };
        Hsla::from(rgb(hex)).opacity(alpha)
    }

    pub fn accent(self, alpha: f32) -> Hsla {
        Hsla::from(rgb(self.accent_hex)).opacity(alpha)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_mode_cycles_and_maps_overlyrics_config_strings() {
        assert_eq!(ThemeMode::Light.next(), ThemeMode::Dark);
        assert_eq!(ThemeMode::Dark.next(), ThemeMode::Clear);
        assert_eq!(ThemeMode::Clear.next(), ThemeMode::Light);

        assert_eq!(ThemeMode::from_config_str("light"), ThemeMode::Light);
        assert_eq!(ThemeMode::from_config_str("dark"), ThemeMode::Dark);
        assert_eq!(ThemeMode::from_config_str("glass"), ThemeMode::Clear);
        assert_eq!(ThemeMode::from_config_str("clear"), ThemeMode::Clear);
        assert_eq!(ThemeMode::Clear.as_config_str(), "glass");

        let t = Theme::from_mode(ThemeMode::Clear);
        assert_eq!(t.mode(), ThemeMode::Clear);
        assert!(!t.light && t.clear_glass);
        assert!(!ThemeMode::Clear.uses_dark_ink());
        assert!(ThemeMode::Light.uses_dark_ink());
    }
}
