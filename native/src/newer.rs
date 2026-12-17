//! The card that says a newer version is ready: a photograph of the sky over the sea at the top,
//! then the blue of its sky, light under the photograph and darkening towards the foot, where the
//! words and the two things to do are. It rises once from the foot of the window.
//!
//! The photograph is « Wispy white clouds stretch across a blue sky… » by CHiSA, from the
//! WordPress Photo Directory, under CC0 (see LICENCES-TIERS.md).

use std::sync::OnceLock;

use cpui::{Bitmap, Color, ColorStop, Frame, GradientShape, Rect, Sizing, StrokeStyle, Ui};

use crate::controls::{self, Look};
use crate::look;

/// The tag of the painting behind the card.
pub const WATER: u32 = u32::MAX - 9;
const RADIUS: f32 = 20.0;
const WIDTH: f32 = 392.0;
/// The height of the photograph.
const SKY: f32 = 150.0;
/// The blue of the photograph's sky, dimmed: light where the photograph ends, dark at the foot.
const LIGHT: Color = Color::hex(0x364b5c);
const FLOOR: Color = Color::hex(0x0b1014);
const SKY_BLUE: Color = Color::hex(0xb3c7d6);

fn sky() -> Option<&'static Bitmap> {
    static SKY: OnceLock<Option<Bitmap>> = OnceLock::new();
    SKY.get_or_init(|| Bitmap::from_jpeg(include_bytes!("../ciel.jpg")).ok()).as_ref()
}

/// What the person chose.
pub enum Choice {
    Restart,
    Later,
}

/// The card, at the foot of the window beside the bar. `shown` goes from 0 to 1 as it rises.
pub fn show(ui: &mut Ui<'_>, version: &str, shown: f32) -> Option<Choice> {
    let mut chosen = None;
    let rise = (1.0 - shown) * 18.0;
    let card = ui.column().absolute().bottom(24.0 - rise).left(controls::BAR + 24.0).w(WIDTH);
    card.opacity(shown).children(|ui| {
        ui.column().absolute().top(0).left(0).right(0).bottom(0).children(|ui| {
            ui.custom_area(WATER, Sizing::FILL, Sizing::FILL).pointer_events_none();
        });
        ui.column().w_fill().pt(SKY - 6.0).px(24).pb(24).gap(20).children(|ui| {
            ui.column().w_fill().gap(6).children(|ui| {
                ui.text("Nouvelle version").text_size(13).text_color(SKY_BLUE.alpha(0.9));
                let title = ui.text(format!("QuickNote {version} est prêt")).font(look::display());
                title.text_size(24).line_height(30).text_color(look::CREAM);
                let note = "Redémarre pour l'installer. Tes cours et tes réglages restent où ils sont.";
                ui.text(note).muted().text_size(14).line_height(21);
            });
            ui.row().w_fill().justify_end().items_center().gap(8).children(|ui| {
                if controls::press(ui, "Plus tard", None, Look::Outlined).clicked() {
                    chosen = Some(Choice::Later);
                }
                if controls::press(ui, "Redémarrer", None, Look::Filled).clicked() {
                    chosen = Some(Choice::Restart);
                }
            });
        });
    });
    chosen
}

/// The sky, its foot sinking into the blue of the card, and a hairline round it.
pub fn paint(frame: &mut Frame<'_>, rect: Rect) {
    let all = (i32::MIN, i32::MIN, i32::MAX, i32::MAX);
    frame.within_rounded(rect, RADIUS, (0, 0), all, |frame| {
        // From dark at the foot up to light under the photograph, which meets it without a seam.
        let body =
            [ColorStop::new(LIGHT, 0.0), ColorStop::new(LIGHT, SKY / rect.h), ColorStop::new(FLOOR, 1.0)];
        frame.fill_gradient(rect, 0.0, GradientShape::Linear(180.0), &body, rect);
        let band = Rect::new(rect.x, rect.y, rect.w, SKY);
        if let Some(sky) = sky() {
            let (w, h) = sky.size();
            frame.pixels_scaled(band, w, h, sky.rgba(), band);
        }
        // A light veil: the photograph as it is, its sea melting into the card.
        let veil = [
            ColorStop::new(LIGHT.alpha(0.0), 0.0),
            ColorStop::new(LIGHT.alpha(0.0), 0.55),
            ColorStop::new(LIGHT.alpha(0.75), 0.85),
            ColorStop::new(LIGHT, 1.0),
        ];
        frame.fill_gradient(band, 0.0, GradientShape::Linear(180.0), &veil, band);
    });
    let edge = Rect::new(rect.x + 0.5, rect.y + 0.5, rect.w - 1.0, rect.h - 1.0);
    frame.stroke_rounded(edge, RADIUS - 0.5, StrokeStyle::new(1.0), SKY_BLUE.alpha(0.16), rect);
}
