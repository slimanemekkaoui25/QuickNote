//! A passage chosen with the pointer in a text the window draws itself (an answer, a course, a
//! note), word by word, and the small bar that floats over it: copy it, have it explained, make
//! cards of it, or ask about it in the chat.

use cpui::{Align, CursorIcon, Frame, Key, Place, Rect, Response, Side, Ui};

use crate::controls::{self, Look};
use crate::look;
use crate::prose::Spot;

/// What is wanted of the chosen passage, beyond copying it.
#[derive(Debug, Clone, PartialEq)]
pub enum Use {
    Explain(String),
    Cards(String),
    Ask(String),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Held {
    /// Which text of the window it is in.
    owner: u32,
    anchor: usize,
    focus: usize,
    dragging: bool,
    /// Whether more than a click: a click alone chooses nothing.
    moved: bool,
}

#[derive(Debug, Default)]
pub struct Selection {
    held: Option<Held>,
    /// Where the bar was last drawn: a press there is not a press in the text.
    bar: Option<Rect>,
}

impl Selection {
    /// Changes whenever what is shown chosen in that text does: to draw it again.
    pub fn revision(&self, owner: u32) -> u64 {
        match self.held.filter(|held| held.owner == owner) {
            Some(held) => 1 + ((held.anchor as u64) << 20) + ((held.focus as u64) << 40) + held.moved as u64,
            None => 0,
        }
    }

    pub fn clear(&mut self) {
        (self.held, self.bar) = (None, None);
    }

    /// Follows the pointer over a text, laid out as `spots` in `area`.
    pub fn follow(&mut self, ui: &mut Ui<'_>, owner: u32, area: &Response, spots: &[Spot]) {
        if spots.is_empty() {
            return;
        }
        let rect = area.rect();
        let point = ui.pointer().map(|(x, y)| (x - rect.x, y - rect.y));
        let input = ui.input();
        let (pressed, down, released) = (input.pressed, input.down, input.released);
        let on_bar = ui.pointer().zip(self.bar).is_some_and(|((x, y), bar)| bar.contains(x, y));
        let before = self.held;
        let mine = self.held.is_some_and(|held| held.owner == owner);
        if area.double_clicked()
            && let Some(at) = point.and_then(|point| nearest(spots, point))
        {
            self.held = Some(Held { owner, anchor: at, focus: at, dragging: false, moved: true });
        } else if pressed && !on_bar {
            match point.filter(|_| area.hovered()).and_then(|point| nearest(spots, point)) {
                Some(at) => {
                    self.held = Some(Held { owner, anchor: at, focus: at, dragging: true, moved: false });
                }
                None if mine => self.clear(),
                None => {}
            }
        } else if let Some(held) = self.held.as_mut().filter(|held| held.owner == owner && held.dragging) {
            if down && let Some(at) = point.and_then(|point| nearest(spots, point)) {
                held.focus = at;
                held.moved |= at != held.anchor;
            }
            if released || !down {
                held.dragging = false;
                if !held.moved {
                    self.clear();
                }
            }
        }
        if self.held.is_some_and(|held| held.owner == owner && held.anchor.max(held.focus) >= spots.len()) {
            // The text changed under it.
            self.clear();
        }
        if mine && ui.key_pressed(Key::Escape) {
            self.clear();
        }
        // Ctrl+C copies it as « Copier » does, and leaves it chosen.
        if let Some(text) = self.text(owner, spots).filter(|_| ui.key_pressed(Key::Copy)) {
            ui.copy_text(&text);
            ui.toast("Passage copié");
        }
        if area.hovered() || self.held.is_some_and(|held| held.dragging) {
            ui.set_cursor(CursorIcon::Text);
        }
        if self.held != before {
            ui.request_repaint();
        }
    }

    /// The chosen words of that text, line by line, from its top left.
    pub fn marks(&self, owner: u32, spots: &[Spot]) -> Vec<Rect> {
        match self.chosen(owner, spots) {
            Some((from, to)) => marks(&spots[from..=to]),
            None => Vec::new(),
        }
    }

    /// Draws the chosen words of that text under it, the text being drawn in `rect`.
    pub fn paint(&self, owner: u32, spots: &[Spot], frame: &mut Frame<'_>, rect: Rect) {
        for mark in self.marks(owner, spots) {
            let mark = Rect::new(rect.x + mark.x - 2.0, rect.y + mark.y, mark.w + 4.0, mark.h);
            frame.rounded(mark, 4.0, look::CREAM.alpha(0.16));
        }
    }

    /// What is chosen in that text, as it would be copied.
    pub fn text(&self, owner: u32, spots: &[Spot]) -> Option<String> {
        let (from, to) = self.chosen(owner, spots)?;
        Some(passage(&spots[from..=to]))
    }

    fn chosen(&self, owner: u32, spots: &[Spot]) -> Option<(usize, usize)> {
        let held = self.held.filter(|held| held.owner == owner && held.moved)?;
        let (from, to) = (held.anchor.min(held.focus), held.anchor.max(held.focus));
        (to < spots.len()).then_some((from, to))
    }

    /// The bar over what is chosen in that text, once the pointer let it go.
    pub fn bar(&mut self, ui: &mut Ui<'_>, owner: u32, area: &Response, spots: &[Spot]) -> Option<Use> {
        let held = self.held.filter(|held| held.owner == owner && held.moved && !held.dragging)?;
        let text = self.text(owner, spots)?;
        let marks = self.marks(owner, spots);
        let first = marks.first()?;
        let left = marks.iter().map(|mark| mark.x).fold(f32::INFINITY, f32::min);
        let right = marks.iter().map(|mark| mark.x + mark.w).fold(0.0, f32::max);
        let at = area.rect();
        let anchor = Rect::new(at.x + left, at.y + first.y, right - left, first.h);
        let mut chosen = None;
        let place = Place::Anchored { anchor, side: Side::Top, align: Align::Center };
        let ((_, response), _) = ui.overlay(place).children_with_response(|ui| {
            let bar = ui.row().items_center().gap(4).p(4).rounded(12).bg(look::SEA);
            bar.border(1, look::CREAM.alpha(0.12)).children_with_response(|ui| {
                for (label, made) in [
                    ("Copier", None),
                    ("Expliquer", Some(Use::Explain(text.clone()))),
                    ("En flashcards", Some(Use::Cards(text.clone()))),
                    ("Demander au Chat", Some(Use::Ask(text.clone()))),
                ] {
                    if controls::press(ui, label, None, Look::Small).clicked() {
                        chosen = Some(made);
                    }
                }
            })
        });
        self.bar = Some(response.rect());
        let chosen = chosen?;
        if chosen.is_none() {
            ui.copy_text(&text);
            ui.toast("Passage copié");
        }
        let _ = held;
        self.clear();
        ui.request_repaint();
        chosen
    }
}

impl Use {
    /// What is written to the chat for it, the passage coming from `course` when it is one.
    pub fn message(&self, course: Option<&str>) -> String {
        let from = course.map(|name| format!(" de mon cours « {name} »")).unwrap_or_default();
        match self {
            Use::Explain(text) => format!("Explique-moi plus simplement ce passage{from} : « {text} »"),
            Use::Cards(text) => format!("Crée-moi des flashcards sur ce passage{from} : « {text} »"),
            Use::Ask(text) => format!("À propos de ce passage{from} : « {text} »\n\n"),
        }
    }

    /// Whether it is sent at once, rather than left to be finished.
    pub fn sent(&self) -> bool {
        !matches!(self, Use::Ask(_))
    }
}

impl Selection {
    /// Whether something is being chosen, or was, in that text.
    pub fn holds(&self, owner: u32) -> bool {
        self.held.is_some_and(|held| held.owner == owner)
    }

    /// Whether more than a click was made in that text: then it opens nothing.
    pub fn chose(&self, owner: u32) -> bool {
        self.held.is_some_and(|held| held.owner == owner && held.moved)
    }
}

/// The word nearest to a point: on its line first, then along it.
pub fn nearest(spots: &[Spot], (x, y): (f32, f32)) -> Option<usize> {
    let away = |low: f32, high: f32, at: f32| {
        if at < low {
            low - at
        } else if at > high {
            at - high
        } else {
            0.0
        }
    };
    let distance = |spot: &Spot| {
        let rect = spot.rect;
        (away(rect.y, rect.y + rect.h, y), away(rect.x, rect.x + rect.w, x))
    };
    (0..spots.len()).min_by(|a, b| distance(&spots[*a]).partial_cmp(&distance(&spots[*b])).expect("numbers"))
}

/// The words of one line together, from the first to the last.
fn marks(spots: &[Spot]) -> Vec<Rect> {
    let mut found: Vec<(Rect, (usize, usize, usize))> = Vec::new();
    for spot in spots {
        match found.last_mut() {
            Some((rect, row)) if *row == spot.row => {
                let right = (rect.x + rect.w).max(spot.rect.x + spot.rect.w);
                rect.x = rect.x.min(spot.rect.x);
                rect.w = right - rect.x;
            }
            _ => found.push((spot.rect, spot.row)),
        }
    }
    found.into_iter().map(|(rect, _)| rect).collect()
}

/// The words as they would be copied: spaced where they were, a new line between parts.
pub fn passage(spots: &[Spot]) -> String {
    let mut said = String::new();
    let mut last: Option<&Spot> = None;
    for spot in spots {
        if let Some(last) = last {
            let between = match (last.row, spot.row) {
                ((block, ..), (other, ..)) if block != other => "\n\n",
                ((_, part, _), (_, other, _)) if part != other => "\n",
                ((.., line), (.., other)) if line != other => " ",
                _ if spot.rect.x > last.rect.x + last.rect.w + 0.5 => " ",
                _ => "",
            };
            said.push_str(between);
        }
        said.push_str(spot.text.trim_end());
        last = Some(spot);
    }
    said.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(x: f32, w: f32, line: usize, text: &str) -> Spot {
        Spot { rect: Rect::new(x, line as f32 * 20.0, w, 20.0), text: text.into(), row: (0, 0, line) }
    }

    #[test]
    fn the_passage_keeps_its_spaces_and_its_lines() {
        let spots = [
            spot(0.0, 30.0, 0, "La"),
            spot(34.0, 60.0, 0, "chlorophylle"),
            spot(94.0, 4.0, 0, ","),
            spot(0.0, 40.0, 1, "capte"),
        ];
        assert_eq!(passage(&spots), "La chlorophylle, capte");
        let mut parted = spots.clone();
        parted[3].row = (1, 0, 0);
        assert_eq!(passage(&parted), "La chlorophylle,\n\ncapte");
    }

    #[test]
    fn the_nearest_word_is_on_the_line_under_the_pointer() {
        let spots = [spot(0.0, 30.0, 0, "un"), spot(40.0, 30.0, 0, "deux"), spot(0.0, 30.0, 1, "trois")];
        assert_eq!(nearest(&spots, (45.0, 5.0)), Some(1));
        assert_eq!(nearest(&spots, (200.0, 5.0)), Some(1), "past the end of the line");
        assert_eq!(nearest(&spots, (200.0, 25.0)), Some(2));
        assert_eq!(nearest(&spots, (10.0, -40.0)), Some(0), "above the text");
    }

    #[test]
    fn a_line_is_marked_once() {
        let spots = [spot(0.0, 30.0, 0, "un"), spot(40.0, 30.0, 0, "deux"), spot(0.0, 30.0, 1, "trois")];
        let marks = marks(&spots);
        assert_eq!(marks.len(), 2);
        assert_eq!((marks[0].x, marks[0].w), (0.0, 70.0));
    }
}
