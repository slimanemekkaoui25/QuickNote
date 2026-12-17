//! The two faces of a flashcard, drawn once into memory and then moved as pictures. The front is
//! clear where the sea shows through it: [`crate::ocean`] lays it over the waves.

use cpui::{
    App, Color, ColorStop, Context, Error, FillRule, Font, FontKind, Frame, GradientShape, Offscreen, Rect,
    Sizing, TextAntialias, Ui,
};

use crate::icons::Icon;
use crate::look;
use crate::ocean::round;
use crate::rich::{Paragraph, Setting};
use crate::warp::Picture;

pub const RADIUS: f32 = 16.0;

/// The same fields as a flashcard in QuickNote's database.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Flashcard {
    pub front: String,
    pub back: String,
    pub takeaway: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Front,
    Back,
}

/// One face, and how much of its text does not fit. `read` is how far down it was scrolled.
pub fn face(
    card: &Flashcard,
    number: usize,
    side: Side,
    size: (f32, f32),
    scale: f32,
    read: f32,
) -> Result<(Picture, f32), Error> {
    let mut face = Face { card: card.clone(), number, side, read, hidden: 0.0 };
    let mut picture = draw(&mut face, size, scale)?;
    if side == Side::Back {
        round(&mut picture.pixels, (picture.width, picture.height), RADIUS * scale);
    }
    Ok((picture, face.hidden))
}

/// The size of a card in the fan of a deck's first screen.
pub const SMALL: (f32, f32) = (132.0, 188.0);

/// A card of the fan. Only the one in the middle shows its question, on paper: the others are
/// clear, for the sea.
pub fn small(card: &Flashcard, number: usize, middle: bool, scale: f32) -> Result<Picture, Error> {
    let mut picture = draw(&mut Small { text: middle.then(|| card.front.clone()), number }, SMALL, scale)?;
    if middle {
        round(&mut picture.pixels, (picture.width, picture.height), SMALL_RADIUS * scale);
    }
    Ok(picture)
}

pub const SMALL_RADIUS: f32 = 12.0;

fn draw(app: &mut impl App, (width, height): (f32, f32), scale: f32) -> Result<Picture, Error> {
    let mut target = Offscreen::with_fonts(width, height, scale, &look::fonts())?.transparent(true);
    let mut context = Context::new(look::theme(false));
    context.set_text_antialias(TextAntialias::Grayscale);
    context.frame(&mut target, app);
    Ok(Picture::from(target.snapshot()))
}

struct Small {
    text: Option<String>,
    number: usize,
}

impl App for Small {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.custom_area(0, Sizing::FILL, Sizing::FILL);
    }

    fn paint(&mut self, _: u32, frame: &mut Frame<'_>, rect: Rect) {
        let ink = if self.text.is_some() { look::INK } else { look::CREAM };
        if let Some(text) = &self.text {
            frame.rect(rect, look::PAPER);
            let setting = Setting { kind: look::display(), size: 15.0, line_height: 20.0, balance: false };
            let body = Rect::new(rect.x + 14.0, rect.y + 40.0, rect.w - 28.0, rect.h - 54.0);
            let question = Paragraph::layout(frame, text, setting, body.w);
            let body = Rect { h: question.whole_lines(body.h), ..body };
            question.draw(frame, (body.x, body.y), ink, body);
        } else {
            let veil =
                [ColorStop::new(look::SEA.alpha(0.35), 0.0), ColorStop::new(look::SEA.alpha(0.75), 1.0)];
            frame.fill_gradient(rect, 0.0, GradientShape::Linear(180.0), &veil, rect);
            let edge = Rect::new(rect.x + 0.5, rect.y + 0.5, rect.w - 1.0, rect.h - 1.0);
            frame.stroke_rounded(
                edge,
                SMALL_RADIUS,
                cpui::StrokeStyle::new(1.0),
                look::CREAM.alpha(0.3),
                rect,
            );
        }
        let at = (rect.x + 14.0, rect.y + 25.0);
        frame.text(Font::mono(13.0), at, &self.number.to_string(), ink.alpha(0.8), rect);
    }
}

struct Face {
    card: Flashcard,
    number: usize,
    side: Side,
    read: f32,
    /// The height of the text that is out of sight.
    hidden: f32,
}

impl App for Face {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.custom_area(0, Sizing::FILL, Sizing::FILL);
    }

    fn paint(&mut self, _: u32, frame: &mut Frame<'_>, rect: Rect) {
        match self.side {
            Side::Front => self.front(frame, rect),
            Side::Back => self.back(frame, rect),
        }
    }
}

const PAD: (f32, f32) = (36.0, 28.0);

impl Face {
    fn front(&mut self, frame: &mut Frame<'_>, rect: Rect) {
        // The veil that lets the words stand out from the waves.
        let veil = [(0.5, 0.0), (0.2, 0.45), (0.82, 1.0)];
        let veil = veil.map(|(alpha, at)| ColorStop::new(look::SEA.alpha(alpha), at));
        frame.fill_gradient(rect, 0.0, GradientShape::Linear(180.0), &veil, rect);
        let edge = Rect::new(rect.x + 0.5, rect.y + 0.5, rect.w - 1.0, rect.h - 1.0);
        let hairline = cpui::StrokeStyle::new(1.0);
        frame.stroke_rounded(edge, RADIUS, hairline, look::CREAM.alpha(0.2), rect);
        self.heading(frame, rect, "Question", look::CREAM, Color::hex(0x111111));
        let body = Rect::new(rect.x + PAD.0, rect.y + 70.0, rect.w - 2.0 * PAD.0, rect.h - 130.0);
        self.words(frame, &self.card.front.clone(), body, look::CREAM);

        let (font, tip) = (Font::ui(14.0), Color::hex(0xdcd3c4));
        let baseline = rect.bottom() - 35.0;
        let x = frame.text(font, (rect.x + PAD.0, baseline), "Clique ou appuie sur", tip, rect) + 10.0;
        let key = Rect::new(x, baseline - 18.0, frame.measure(font, "Espace") + 18.0, 25.0);
        frame.rounded(key, 6.0, look::VOID.alpha(0.4));
        frame.stroke_rounded(key, 6.0, hairline, look::CREAM.alpha(0.4), rect);
        frame.text(font, (x + 9.0, baseline), "Espace", look::CREAM, rect);
        frame.text(font, (key.right() + 10.0, baseline), "pour retourner la carte", tip, rect);
    }

    fn back(&mut self, frame: &mut Frame<'_>, rect: Rect) {
        frame.rect(rect, look::PAPER);
        self.heading(frame, rect, "Réponse", look::INK, look::PAPER);
        let mut bottom = rect.bottom() - PAD.1;
        if !self.card.takeaway.is_empty() {
            let ink = Color::hex(0x3b362e);
            let setting = Setting { kind: FontKind::Ui, size: 15.0, line_height: 22.0, balance: false };
            let label = Font::ui(13.0).weight(cpui::FontWeight(600));
            let indent = 32.0 + frame.measure(label, "À retenir") + 14.0;
            let width = rect.w - 2.0 * PAD.0 - 32.0 - indent;
            let note = Paragraph::layout(frame, &self.card.takeaway, setting, width);
            let height = note.height + 26.0;
            let plate = Rect::new(rect.x + PAD.0, bottom - height, rect.w - 2.0 * PAD.0, height);
            frame.rounded(plate, 10.0, look::INK.alpha(0.08));
            let bulb = Icon::Lightbulb.path((plate.x + 15.0, plate.y + 13.0), 22.0);
            frame.fill_path(&bulb, FillRule::EvenOdd, ink, rect);
            frame.text(label, (plate.x + 48.0, plate.y + 28.5), "À retenir", ink, rect);
            note.draw(frame, (plate.x + 16.0 + indent, plate.y + 13.0), ink, rect);
            bottom = plate.y - 12.0;
        }
        let top = rect.y + 70.0;
        let body = Rect::new(rect.x + PAD.0, top, rect.w - 2.0 * PAD.0, bottom - top);
        self.words(frame, &self.card.back.clone(), body, look::INK);
    }

    fn heading(&self, frame: &mut Frame<'_>, rect: Rect, name: &str, plate: Color, ink: Color) {
        let tile = Rect::new(rect.x + PAD.0, rect.y + PAD.1, 34.0, 34.0);
        frame.rounded(tile, 8.0, plate);
        let (number, font) = (self.number.to_string(), Font::mono(15.0));
        let x = tile.x + (tile.w - frame.measure(font, &number)) / 2.0;
        frame.text(font, (x, tile.y + 22.5), &number, ink, rect);
        let font = Font::ui(15.0).weight(cpui::FontWeight(500));
        frame.text(font, (tile.right() + 12.0, tile.y + 22.5), name, plate, rect);
    }

    /// The text at the largest size that shows it whole. One that never fits is scrolled.
    fn words(&mut self, frame: &mut Frame<'_>, text: &str, body: Rect, color: Color) {
        let serif = |size, line_height| Setting { kind: look::display(), size, line_height, balance: true };
        let plain = |size, line_height| Setting { kind: FontKind::Ui, size, line_height, balance: false };
        let steps =
            [serif(44.0, 56.0), serif(34.0, 44.0), serif(24.0, 34.0), plain(17.0, 27.0), plain(14.0, 21.0)];
        let length = text.chars().count();
        let first = [52, 120, 260].iter().position(|&most| length <= most).unwrap_or(3);
        let mut laid = Paragraph::default();
        for setting in &steps[first..] {
            laid = Paragraph::layout(frame, text, *setting, body.w);
            if laid.height <= body.h {
                break;
            }
        }
        self.hidden = (laid.height - body.h).max(0.0);
        let read = self.read.clamp(0.0, self.hidden);
        let y = body.y + ((body.h - laid.height) / 2.0).max(0.0) - read;
        if self.hidden > 0.0 {
            let long = body.h * body.h / laid.height;
            let top = body.y + (body.h - long) * read / self.hidden;
            frame.rounded(Rect::new(body.right() + 16.0, body.y, 4.0, body.h), 2.0, color.alpha(0.12));
            frame.rounded(Rect::new(body.right() + 16.0, top, 4.0, long), 2.0, color.alpha(0.5));
        }
        laid.draw(frame, (body.x, y), color, body);
    }
}
