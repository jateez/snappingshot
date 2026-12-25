//! UI themes and fonts (the toolbar and panels only — never the exported image), plus the
//! tiny persisted settings file.
//!
//! Settings live in `%APPDATA%\Snappingshot\config` as `key = value` lines:
//!
//! ```text
//! theme = gruvbox-dark
//! font = IBM Plex Sans
//! mode = region
//! ```
//!
//! `font` accepts any installed font family; the cycle list is just a curated shortlist.

use std::path::PathBuf;

use crate::model::SnipMode;

#[derive(Debug, PartialEq, Eq)]
pub struct Theme {
    pub id: &'static str,
    pub name: &'static str,
    /// Panel background (`0xRRGGBB`).
    pub surface: u32,
    /// Hover / raised background.
    pub raised: u32,
    pub border: u32,
    pub text: u32,
    pub muted: u32,
    /// Active tool, selection border, focus.
    pub accent: u32,
    /// Text on top of `accent`.
    pub on_accent: u32,
    pub danger: u32,
}

impl Theme {
    /// Crisp zero-blur offset shadow for floating toolbar and panels.
    pub fn hard_shadow(&self, offset: f32) -> Vec<gpui::BoxShadow> {
        let is_light = ((self.surface >> 16) & 0xFF) > 0x80;
        let color = if is_light { self.border } else { 0x000000 };
        vec![gpui::BoxShadow {
            color: gpui::Hsla::from(gpui::rgb(color)),
            offset: gpui::point(gpui::px(offset), gpui::px(offset)),
            blur_radius: gpui::px(0.),
            spread_radius: gpui::px(0.),
            inset: false,
        }]
    }
}

pub const THEMES: &[Theme] = &[
    Theme {
        id: "geist-dark",
        name: "Geist Dark",
        surface: 0x0A0A0A,
        raised: 0x1F1F24,
        border: 0x3F3F46,
        text: 0xFAFAFA,
        muted: 0xA1A1AA,
        accent: 0xFAFAFA,
        on_accent: 0x0A0A0A,
        danger: 0xFF5555,
    },
    Theme {
        id: "geist-light",
        name: "Geist Light",
        surface: 0xFFFFFF,
        raised: 0xF4F4F5,
        border: 0x111111,
        text: 0x0A0A0A,
        muted: 0x52525B,
        accent: 0x0A0A0A,
        on_accent: 0xFFFFFF,
        danger: 0xDC2626,
    },
    Theme {
        id: "gruvbox-dark",
        name: "Gruvbox Dark",
        surface: 0x282828,
        raised: 0x3C3836,
        border: 0x504945,
        text: 0xEBDBB2,
        muted: 0xA89984,
        accent: 0xFABD2F,
        on_accent: 0x282828,
        danger: 0xFB4934,
    },
    Theme {
        id: "gruvbox-light",
        name: "Gruvbox Light",
        surface: 0xFBF1C7,
        raised: 0xEBDBB2,
        border: 0xD5C4A1,
        text: 0x3C3836,
        muted: 0x7C6F64,
        accent: 0xAF3A03,
        on_accent: 0xFBF1C7,
        danger: 0x9D0006,
    },
    Theme {
        id: "gruvbox-material",
        name: "Gruvbox Material",
        surface: 0x292828,
        raised: 0x32302F,
        border: 0x45403D,
        text: 0xD4BE98,
        muted: 0x928374,
        accent: 0xD8A657,
        on_accent: 0x292828,
        danger: 0xEA6962,
    },
    Theme {
        id: "everforest-dark",
        name: "Everforest Dark",
        surface: 0x2D353B,
        raised: 0x343F44,
        border: 0x475258,
        text: 0xD3C6AA,
        muted: 0x859289,
        accent: 0xA7C080,
        on_accent: 0x2D353B,
        danger: 0xE67E80,
    },
    Theme {
        id: "everforest-light",
        name: "Everforest Light",
        surface: 0xFDF6E3,
        raised: 0xF4F0D9,
        border: 0xE6E2CC,
        text: 0x5C6A72,
        muted: 0x939F91,
        accent: 0x8DA101,
        on_accent: 0xFDF6E3,
        danger: 0xF85552,
    },
    Theme {
        id: "catppuccin-mocha",
        name: "Catppuccin Mocha",
        surface: 0x1E1E2E,
        raised: 0x313244,
        border: 0x45475A,
        text: 0xCDD6F4,
        muted: 0x9399B2,
        accent: 0xCBA6F7,
        on_accent: 0x1E1E2E,
        danger: 0xF38BA8,
    },
    Theme {
        id: "tokyo-night",
        name: "Tokyo Night",
        surface: 0x1A1B26,
        raised: 0x292E42,
        border: 0x3B4261,
        text: 0xC0CAF5,
        muted: 0x737AA2,
        accent: 0x7AA2F7,
        on_accent: 0x1A1B26,
        danger: 0xF7768E,
    },
    Theme {
        id: "slate",
        name: "Slate",
        surface: 0x111827,
        raised: 0x1F2937,
        border: 0x374151,
        text: 0xE5E7EB,
        muted: 0x9CA3AF,
        accent: 0x3B82F6,
        on_accent: 0xFFFFFF,
        danger: 0xF87171,
    },
];

/// The font cycle. `.SystemUIFont` is GPUI's alias for the platform UI font (Segoe UI).
pub const FONTS: &[&str] =
    &["IBM Plex Sans", "Lilex Nerd Font Mono", "Inter", "Cascadia Code", ".SystemUIFont"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    theme: usize,
    pub font: String,
    /// The capture mode to start in (the last one used).
    pub mode: SnipMode,
    /// Also save a PNG every time a capture is copied.
    pub auto_save: bool,
    /// Black out emails and phone numbers as soon as an area is picked (removable with D).
    pub auto_redact: bool,
    /// Where PNGs go; `None` means `Pictures\Screenshots`.
    pub save_dir: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: 0,
            font: FONTS[0].to_owned(),
            mode: SnipMode::default(),
            auto_save: false,
            auto_redact: false,
            save_dir: None,
        }
    }
}

impl Settings {
    pub fn theme(&self) -> &'static Theme {
        &THEMES[self.theme.min(THEMES.len() - 1)]
    }

    pub fn cycle_theme(&mut self) {
        self.theme = (self.theme + 1) % THEMES.len();
    }

    pub fn cycle_theme_back(&mut self) {
        self.theme = (self.theme + THEMES.len() - 1) % THEMES.len();
    }

    pub fn cycle_font(&mut self) {
        let next = FONTS.iter().position(|f| *f == self.font).map_or(0, |i| (i + 1) % FONTS.len());
        self.font = FONTS[next].to_owned();
    }

    pub fn cycle_font_back(&mut self) {
        let prev = FONTS
            .iter()
            .position(|f| *f == self.font)
            .map_or(FONTS.len() - 1, |i| (i + FONTS.len() - 1) % FONTS.len());
        self.font = FONTS[prev].to_owned();
    }

    /// Display name for the current font.
    pub fn font_label(&self) -> &str {
        if self.font == ".SystemUIFont" { "System UI" } else { &self.font }
    }

    pub fn parse(text: &str) -> Self {
        let mut s = Self::default();
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            let value = value.trim().trim_matches('"');
            match key.trim() {
                "theme" => {
                    if let Some(i) = THEMES.iter().position(|t| t.id.eq_ignore_ascii_case(value)) {
                        s.theme = i;
                    }
                }
                "font" if !value.is_empty() => s.font = value.to_owned(),
                "mode" => s.mode = SnipMode::parse(value).unwrap_or_default(),
                "auto_save" => s.auto_save = value == "true",
                "auto_redact" => s.auto_redact = value == "true",
                "save_dir" if !value.is_empty() => s.save_dir = Some(PathBuf::from(value)),
                _ => {}
            }
        }
        s
    }

    pub fn serialize(&self) -> String {
        format!(
            "# Snappingshot settings\n# themes: {}\n# modes: region, freeform, window, screen\n\
             theme = {}\nfont = {}\nmode = {}\nauto_save = {}\nauto_redact = {}\nsave_dir = {}\n",
            THEMES.iter().map(|t| t.id).collect::<Vec<_>>().join(", "),
            self.theme().id,
            self.font,
            self.mode.id(),
            self.auto_save,
            self.auto_redact,
            self.save_dir.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
        )
    }

    /// The folder PNGs are saved to.
    pub fn save_dir(&self) -> PathBuf {
        self.save_dir.clone().unwrap_or_else(crate::export::default_save_dir)
    }

    fn path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join(crate::platform::APP_NAME).join("config"))
    }

    /// Missing or unreadable settings silently fall back to the defaults.
    pub fn load() -> Self {
        Self::path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|t| Self::parse(&t))
            .unwrap_or_default()
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let path = Self::path().ok_or_else(|| anyhow::anyhow!("no config directory"))?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, self.serialize())?;
        std::fs::rename(&tmp, &path).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let mut s = Settings::default();
        s.cycle_theme();
        s.font = "Comic Mono".into();
        s.mode = SnipMode::Window;
        s.auto_save = true;
        s.auto_redact = true;
        s.save_dir = Some(PathBuf::from(r"D:\Shots"));
        assert_eq!(Settings::parse(&s.serialize()), s);
    }

    #[test]
    fn unknown_values_fall_back() {
        let s = Settings::parse("theme = nope\nfont =\n# comment\ngarbage");
        assert_eq!(s, Settings::default());
    }

    #[test]
    fn font_cycle_recovers_from_custom_font() {
        let mut s = Settings { font: "Custom".into(), ..Settings::default() };
        s.cycle_font();
        assert_eq!(s.font, FONTS[0]);
        s.cycle_font_back();
        assert_eq!(s.font, *FONTS.last().unwrap());
    }

    #[test]
    fn theme_cycle_wraps_both_ways() {
        let mut s = Settings::default();
        s.cycle_theme_back();
        assert_eq!(s.theme().id, THEMES.last().unwrap().id);
        s.cycle_theme();
        assert_eq!(s.theme().id, THEMES[0].id);
    }
}
