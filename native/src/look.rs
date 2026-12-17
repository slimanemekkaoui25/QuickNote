//! Colours, fonts and icons shared by every screen.

use std::sync::OnceLock;

use cpui::{Color, FontKind, FontSet, FontSpec, FontStack, Theme};

pub const CREAM: Color = Color::hex(0xf4efe6);
pub const PAPER: Color = Color::hex(0xeee7d8);
pub const INK: Color = Color::hex(0x1b1916);
/// Between the two: what is read after the rest.
pub const PALE: Color = Color::hex(0xdcd3c4);
pub const SOFT: Color = Color::hex(0xb8afa3);
pub const VOID: Color = Color::hex(0x020202);
pub const SEA: Color = Color::hex(0x0c0d0d);

pub const GOOD: Color = Color::hex(0xa9c9a4);
pub const UNSURE: Color = Color::hex(0xddc08a);
pub const BAD: Color = Color::hex(0xe39a8b);

static DISPLAY: OnceLock<FontKind> = OnceLock::new();

/// The serif of titles and cards.
pub fn display() -> FontKind {
    DISPLAY.get().copied().unwrap_or(FontKind::Ui)
}

/// Installed fonts for now: the app's own Playfair Display and Inter exist here only as WOFF2,
/// which cpui does not read.
pub fn fonts() -> FontSet {
    let mut fonts = FontSet::default();
    let serif = ["Playfair Display", "Georgia"].map(|name| FontSpec::Name(name.into()));
    let kind = fonts.add(FontStack::proportional(serif.into()));
    let _ = DISPLAY.set(kind);
    fonts
}

pub fn theme(animations: bool) -> Theme {
    let mut theme = Theme::dark().with_accent(CREAM).with_font_size(15.0).with_radius(8.0);
    theme.background = VOID;
    theme.foreground = CREAM;
    theme.muted_foreground = SOFT;
    theme.surface = Color::hex(0x0e0e0d);
    theme.border = CREAM.alpha(0.18);
    theme.border_strong = CREAM.alpha(0.34);
    theme.accent_foreground = Color::hex(0x111111);
    (theme.danger, theme.danger_foreground) = (BAD, theme.accent_foreground);
    (theme.danger_hover, theme.danger_active) = (Color::hex(0xecaea2), Color::hex(0xcf8778));
    theme.control_height = 44.0;
    theme.control_height_lg = 48.0;
    if !animations {
        theme.motion = 0.0;
    }
    theme
}

/// The window everything is drawn for.
pub const WINDOW: (f32, f32) = (1320.0, 830.0);

/// How much larger everything is in a larger window: a part of the room it gains, and the rest is
/// room. From `now`, it only moves when it is worth drawing everything again.
pub fn zoom((width, height): (f32, f32), now: f32) -> f32 {
    let gained = (width / WINDOW.0).min(height / WINDOW.1) - 1.0;
    let wanted = (1.0 + gained * 0.7).clamp(1.0, 1.35);
    if (wanted - now).abs() < 0.04 && wanted > 1.0 { now } else { (wanted * 20.0).round() / 20.0 }
}

#[cfg(test)]
mod tests {
    use super::zoom;

    #[test]
    fn a_larger_window_shows_larger_things() {
        assert_eq!(zoom((1320.0, 830.0), 1.0), 1.0);
        assert_eq!(zoom((980.0, 640.0), 1.0), 1.0, "never smaller");
        assert_eq!(zoom((1920.0, 1009.0), 1.0), 1.15, "a whole screen");
        assert_eq!(zoom((2560.0, 1400.0), 1.0), 1.35);
        assert_eq!(zoom((1920.0, 830.0), 1.0), 1.0, "wide is not enough");
        assert_eq!(zoom((1320.0, 830.0), 1.15), 1.0, "and back");
    }

    #[test]
    fn it_does_not_waver() {
        for height in 830..1500 {
            let size = (4000.0, height as f32);
            let first = zoom(size, 1.0);
            assert_eq!(zoom(size, first), first, "{height}");
        }
    }
}
