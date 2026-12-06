//! Palette shared by every view: one of seven [`Theme`]s (reference palettes in
//! `rust/design/table-layouts/common.css`), switched live by [`set_theme`]; plus
//! the UI font scale, applied through the window's rem size.

use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};

use gpui::{px, rgb, Pixels, Rgba};

pub use crate::settings::Theme;

static THEME: AtomicU8 = AtomicU8::new(0);
/// `f32` bits of the font scale.
static SCALE: AtomicU32 = AtomicU32::new(0x3f80_0000); // 1.0

/// The base colours of a theme (CSS `--bg`, `--panel`, `--panel2`, `--line`,
/// `--text`, `--muted`, `--accent`, `--on-accent`); everything else is derived.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub bg: u32,
    pub panel: u32,
    pub panel2: u32,
    pub line: u32,
    pub text: u32,
    pub muted: u32,
    pub accent: u32,
    pub on_accent: u32,
    /// Light background: status colours and card tints use their light variants.
    pub light: bool,
}

impl Theme {
    pub const ALL: [Theme; 7] = [Theme::Dark, Theme::Light, Theme::Midnight, Theme::Forest, Theme::HighContrast, Theme::Arena, Theme::Parchment];

    pub fn label(self) -> &'static str {
        match self {
            Theme::Dark => "Dark",
            Theme::Light => "Light",
            Theme::Midnight => "Midnight",
            Theme::Forest => "Forest",
            Theme::HighContrast => "High contrast",
            Theme::Arena => "Arena",
            Theme::Parchment => "Parchment",
        }
    }

    pub fn palette(self) -> Palette {
        let p = |bg, panel, panel2, line, text, muted, accent, on_accent, light| Palette { bg, panel, panel2, line, text, muted, accent, on_accent, light };
        match self {
            Theme::Dark => p(0x0f1117, 0x171a23, 0x1e2230, 0x2b3042, 0xe6e8ef, 0x8a90a6, 0x5b8cff, 0xffffff, false),
            Theme::Light => p(0xf3f4f8, 0xffffff, 0xeef0f6, 0xd5d9e4, 0x1a1d27, 0x626a80, 0x2f62e6, 0xffffff, true),
            Theme::Midnight => p(0x0a0f24, 0x101834, 0x16204a, 0x24305e, 0xe3e8ff, 0x8792c4, 0x7c9cff, 0xffffff, false),
            Theme::Forest => p(0x0d1510, 0x132018, 0x1a2c21, 0x29412f, 0xe4f1e7, 0x88a490, 0x3fbf6f, 0xffffff, false),
            Theme::HighContrast => p(0x000000, 0x000000, 0x111111, 0xffffff, 0xffffff, 0xdddddd, 0xffde00, 0x000000, false),
            Theme::Arena => p(0x0e0c0a, 0x1a1612, 0x241e17, 0x3a2f22, 0xf2e9da, 0xa8977c, 0xd4a548, 0x1a1206, false),
            Theme::Parchment => p(0xefe6d2, 0xf8f1e1, 0xebdfc6, 0xcdbb98, 0x3b2f1e, 0x7a6a50, 0x9b4a1c, 0xffffff, true),
        }
    }

    fn index(self) -> u8 {
        Theme::ALL.iter().position(|t| *t == self).unwrap_or(0) as u8
    }
}

pub fn set_theme(t: Theme) {
    THEME.store(t.index(), Ordering::Relaxed);
}

pub fn current() -> Theme {
    Theme::ALL.get(THEME.load(Ordering::Relaxed) as usize).copied().unwrap_or_default()
}

fn pal() -> Palette {
    current().palette()
}

pub fn is_light() -> bool {
    pal().light
}

pub fn is_high_contrast() -> bool {
    current() == Theme::HighContrast
}

pub fn set_font_scale(scale: f32) {
    SCALE.store(scale.to_bits(), Ordering::Relaxed);
}

pub fn font_scale() -> f32 {
    f32::from_bits(SCALE.load(Ordering::Relaxed))
}

/// Root rem size: 16px times the font scale. Every `text_*`, padding and gap scales with it.
pub fn rem_size() -> Pixels {
    px(16.0 * font_scale())
}

/// Apply the appearance part of the settings.
pub fn apply(a: &crate::settings::Appearance) {
    set_theme(a.theme);
    set_font_scale(a.font_scale);
}

/// `a` blended toward `b` by `t` (0..=1), per channel.
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 0xff) as f32, ((b >> s) & 0xff) as f32);
        ((x + (y - x) * t).round().clamp(0., 255.) as u32) << s
    };
    ch(16) | ch(8) | ch(0)
}

fn pick(dark: u32, light: u32) -> Rgba {
    rgb(if is_light() { light } else { dark })
}

pub fn bg() -> Rgba {
    rgb(pal().bg)
}
pub fn panel() -> Rgba {
    rgb(pal().panel)
}
pub fn panel_alt() -> Rgba {
    rgb(pal().panel2)
}
pub fn row_hover() -> Rgba {
    let p = pal();
    rgb(mix(p.panel2, p.accent, if p.light { 0.12 } else { 0.18 }))
}
pub fn border() -> Rgba {
    rgb(pal().line)
}
pub fn field() -> Rgba {
    let p = pal();
    rgb(if p.light { mix(p.panel, 0xffffff, 0.5) } else { mix(p.bg, p.panel, 0.4) })
}
pub fn text() -> Rgba {
    rgb(pal().text)
}
pub fn muted() -> Rgba {
    rgb(pal().muted)
}
pub fn faint() -> Rgba {
    let p = pal();
    rgb(if is_high_contrast() { p.muted } else { mix(p.muted, p.bg, 0.35) })
}
pub fn accent() -> Rgba {
    rgb(pal().accent)
}
pub fn accent_hover() -> Rgba {
    let p = pal();
    rgb(mix(p.accent, if p.light { 0x000000 } else { 0xffffff }, 0.18))
}
/// Text drawn on an accent background.
pub fn on_accent() -> Rgba {
    rgb(pal().on_accent)
}
/// The update banner's strip: the panel tinted toward the accent.
pub fn update_strip() -> Rgba {
    let p = pal();
    rgb(mix(p.panel, p.accent, if p.light { 0.14 } else { 0.22 }))
}
pub fn good() -> Rgba {
    pick(0x4ade80, 0x16a34a)
}
pub fn warn() -> Rgba {
    pick(0xfbbf24, 0xb45309)
}
pub fn error() -> Rgba {
    pick(0xf87171, 0xdc2626)
}
pub fn whisper() -> Rgba {
    pick(0xc084fc, 0x9333ea)
}
/// Windows' close-button red.
pub fn close_hover() -> Rgba {
    rgb(0xe81123)
}

/// A stable colour per username so speakers are easy to tell apart.
pub fn user_colour(name: &str) -> Rgba {
    const DARK: [u32; 8] = [0x60a5fa, 0x34d399, 0xfbbf24, 0xf472b6, 0xa78bfa, 0x22d3ee, 0xfb923c, 0xa3e635];
    const LIGHT: [u32; 8] = [0x2563eb, 0x059669, 0xb45309, 0xdb2777, 0x7c3aed, 0x0891b2, 0xc2410c, 0x4d7c0f];
    let h = name.bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    let i = (h as usize) % DARK.len();
    rgb(if is_light() { LIGHT[i] } else { DARK[i] })
}

/// The XMage logo (from Mage.Client's `icon-mage.png`), decoded once.
pub fn logo() -> std::sync::Arc<gpui::Image> {
    static LOGO: std::sync::OnceLock<std::sync::Arc<gpui::Image>> = std::sync::OnceLock::new();
    LOGO.get_or_init(|| std::sync::Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, include_bytes!("../assets/icon-mage.png").to_vec())))
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_theme_round_trips_and_mix_blends() {
        for t in Theme::ALL {
            set_theme(t);
            assert_eq!(current(), t);
        }
        set_theme(Theme::Dark);
        assert_eq!(mix(0x000000, 0xffffff, 0.5), 0x808080);
        assert_eq!(mix(0x123456, 0xabcdef, 0.0), 0x123456);
        assert_eq!(Theme::Arena.palette().accent, 0xd4a548);
    }
}
