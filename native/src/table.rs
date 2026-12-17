//! A card on the table: it turns, leans toward the pointer, lets the sea show through its front, and
//! flies away over the next one. The flashcards and the marathon put theirs on it.

use std::sync::Arc;
use std::time::Instant;

use cpui::accesskit::Role;
use cpui::{Color, CursorIcon, Easing, FillRule, Frame, Key, Motion, Path, Rect, Sizing, StrokeStyle, Ui};

use crate::card::{self, Flashcard, RADIUS, Side};
use crate::look;
use crate::ocean::Ocean;
use crate::rich::spoken;
use crate::warp::{Picture, Pose, Warp};

/// The areas it paints, numbered apart from the other areas of a screen.
const DECK: u32 = 1;
const FLIGHT: u32 = 2;

/// How far around the card its turning reaches.
const REACH: (f32, f32) = (36.0, 76.0);

struct Faces {
    index: usize,
    /// How far down each side was scrolled, for the few cards longer than their frame.
    read: (f32, f32),
    hidden: (f32, f32),
    size: (f32, f32),
    scale: f32,
    /// Names this front to the sea thread.
    id: u64,
    /// The words of the question, clear around them.
    words: Arc<Picture>,
    /// The question over a still sea.
    front: Arc<Picture>,
    back: Arc<Picture>,
}

/// Where a card goes when it leaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Left,
    Up,
    Right,
}

/// The card just left, flying away over the next one.
struct Departure {
    picture: Arc<Picture>,
    way: Way,
    since: Instant,
    center: (f32, f32),
}

const FLIGHT_SECONDS: f32 = 0.62;

/// The card in view: which one, and how many wait underneath.
pub struct Shown<'c> {
    pub card: &'c Flashcard,
    pub index: usize,
    pub flipped: bool,
    pub left: usize,
}

#[derive(Default)]
pub struct Table {
    faces: Option<Faces>,
    warp: Warp,
    flight_warp: Warp,
    read: (f32, f32),
    turn: f32,
    tilt: (f32, f32),
    tilted_at: Option<Instant>,
    deck: Rect,
    departure: Option<Departure>,
    left: usize,
}

/// The height of the card in this window.
pub fn height(ui: &Ui<'_>) -> f32 {
    (ui.window_size().1 * 0.52).clamp(328.0, 460.0)
}

impl Table {
    /// Another card comes up, straight and from its start.
    pub fn renew(&mut self) {
        self.tilt = (0.0, 0.0);
        self.read = (0.0, 0.0);
    }

    /// The card in view goes away, showing the side it shows now.
    pub fn leave(&mut self, flipped: bool, way: Way) {
        if let Some(faces) = &self.faces {
            let center = (self.deck.x + self.deck.w / 2.0, self.deck.y + self.deck.h / 2.0);
            let picture = if flipped { faces.back.clone() } else { faces.front.clone() };
            self.departure = Some(Departure { picture, way, since: Instant::now(), center });
        }
    }

    pub fn leaving(&self) -> bool {
        self.departure.is_some()
    }

    /// Forgets the card that is gone, and asks for the next frame while one is going.
    pub fn stir(&mut self, ui: &mut Ui<'_>, animations: bool) {
        let gone = |d: &Departure| !animations || d.since.elapsed().as_secs_f32() >= FLIGHT_SECONDS;
        self.departure = self.departure.take().filter(|departure| !gone(departure));
        if self.departure.is_some() {
            ui.request_repaint();
        }
    }

    /// The arrows move through a text too long for its card.
    pub fn keys(&mut self, ui: &mut Ui<'_>, flipped: bool) {
        for (key, step) in [(Key::Up, -48.0), (Key::Down, 48.0)] {
            if ui.key_pressed(key) {
                self.scroll(flipped, step);
            }
        }
    }

    fn scroll(&mut self, flipped: bool, by: f32) {
        let Some(faces) = &self.faces else { return };
        let (read, hidden) = match flipped {
            false => (&mut self.read.0, faces.hidden.0),
            true => (&mut self.read.1, faces.hidden.1),
        };
        *read = (*read + by).clamp(0.0, hidden);
    }

    /// How much of the question and of the answer does not fit on the card.
    pub fn hidden(&self) -> (f32, f32) {
        self.faces.as_ref().map_or((0.0, 0.0), |faces| faces.hidden)
    }

    /// Draws the faces of the card in view if they changed, and lends it the waves. To be called
    /// before the screen is declared; `None` when there is no card to see.
    pub fn prepare(&mut self, ui: &mut Ui<'_>, ocean: &Ocean, shown: Option<&Shown<'_>>) {
        let Some(shown) = shown else { return ocean.set_card(None) };
        self.left = shown.left;
        // Each card has its own movement, so the next one does not inherit the turn of the last.
        let smooth = Motion::new(0.62).easing(Easing::CubicBezier(0.3, 0.0, 0.1, 1.0));
        let target = if shown.flipped { 1.0 } else { 0.0 };
        self.turn = ui.key(("turn", shown.index), |ui| ui.animate_with("turn", target, smooth));
        self.draw_faces(shown, ui.scale_factor(), ocean);
        // The waves of a card stop with its back in view: there is nothing of them to see.
        let front = self.faces.as_ref().filter(|_| self.turn < 0.5);
        ocean.set_card(front.map(|f| (f.id, &f.words, RADIUS * f.scale)));
    }

    /// Both faces at the size the deck has now.
    fn draw_faces(&mut self, shown: &Shown<'_>, scale: f32, ocean: &Ocean) {
        let (index, size, read) = (shown.index, (self.deck.w, self.deck.h), self.read);
        if size.0 < 1.0 || size.1 < 1.0 {
            return;
        }
        let current = |f: &Faces| f.index == index && f.size == size && f.scale == scale && f.read == read;
        if self.faces.as_ref().is_some_and(current) {
            return;
        }
        let card = shown.card;
        let front = card::face(card, index + 1, Side::Front, size, scale, read.0);
        let back = card::face(card, index + 1, Side::Back, size, scale, read.1);
        if let (Ok((words, above)), Ok((back, below))) = (front, back) {
            let front = Arc::new(ocean.compose(&words, RADIUS * scale));
            let id = self.faces.as_ref().map_or(1, |faces| faces.id + 1);
            let (words, back, hidden) = (Arc::new(words), Arc::new(back), (above, below));
            self.faces = Some(Faces { index, read, hidden, size, scale, id, words, front, back });
        }
    }

    /// Leans the card toward the pointer, a little more each frame.
    fn lean(&mut self, ui: &mut Ui<'_>, hovered: bool, animations: bool) {
        let target = match ui.pointer() {
            Some((x, y)) if hovered && animations => {
                let across = (x - self.deck.x) / self.deck.w * 2.0 - 1.0;
                let down = (y - self.deck.y) / self.deck.h * 2.0 - 1.0;
                (-down.clamp(-1.0, 1.0) * 5.0, across.clamp(-1.0, 1.0) * 6.0)
            }
            _ => (0.0, 0.0),
        };
        let now = Instant::now();
        let elapsed = self.tilted_at.replace(now).map_or(0.0, |t| (now - t).as_secs_f32().min(0.05));
        let share = if animations { 1.0 - (-elapsed * 11.0).exp() } else { 1.0 };
        let (dx, dy) = (target.0 - self.tilt.0, target.1 - self.tilt.1);
        if dx.abs() + dy.abs() < 0.04 {
            self.tilt = target;
            self.tilted_at = None;
        } else {
            self.tilt = (self.tilt.0 + dx * share, self.tilt.1 + dy * share);
            ui.request_repaint();
        }
    }

    /// Declares the card. Returns whether it was clicked.
    pub fn show(&mut self, ui: &mut Ui<'_>, ocean: &Ocean, shown: &Shown<'_>, animations: bool) -> bool {
        let (height, card) = (height(ui), shown.card);
        let label = match shown.flipped {
            false => format!("Question : {}. Afficher la réponse", spoken(&card.front)),
            true => format!("Réponse : {}. Afficher la question", spoken(&card.back)),
        };
        let mut hit = None;
        ui.column().w_fill().h(height).children(|ui| {
            let area = ui.canvas(Sizing::FILL, Sizing::FILL).focusable().rounded(RADIUS);
            hit = Some(area.aria_role(Role::Button).aria_label(label).paint(|_| {}));
            let art = ui.column().absolute().inset_x(-REACH.0).inset_y(-REACH.1);
            art.children(|ui| {
                let art = ui.custom_area(DECK, Sizing::FILL, Sizing::FILL);
                art.revision(self.deck_revision(ocean)).pointer_events_none();
            });
        });
        let hit = hit.expect("declared above");
        self.deck = hit.rect();
        if hit.hovered() {
            ui.set_cursor(CursorIcon::Pointer);
        }
        let wheel = ui.input().scroll;
        if hit.hovered() && wheel != 0.0 {
            self.scroll(shown.flipped, wheel);
        }
        self.lean(ui, hit.hovered(), animations);
        hit.clicked()
    }

    fn deck_revision(&self, ocean: &Ocean) -> u64 {
        let mut picture = self.faces.as_ref().map_or(0, |f| f.id << 40);
        if self.turn < 0.5 {
            picture |= ocean.revision();
        }
        let pose = [self.turn, self.tilt.0, self.tilt.1].map(|v| u64::from(v.to_bits()));
        pose.iter().fold(picture, |hash, v| (hash ^ v).wrapping_mul(0x100_0000_01b3).rotate_left(17))
    }

    /// Declares the card that flies away, over the whole screen and after everything else.
    pub fn sky(&self, ui: &mut Ui<'_>) {
        if let Some(departure) = &self.departure {
            let step = (departure.since.elapsed().as_secs_f32() * 1000.0) as u64;
            ui.column().absolute().inset(0).children(|ui| {
                let sky = ui.custom_area(FLIGHT, Sizing::FILL, Sizing::FILL).revision(step);
                sky.pointer_events_none();
            });
        }
    }

    pub fn paint(&mut self, tag: u32, frame: &mut Frame<'_>, rect: Rect, ocean: &Ocean) {
        match tag {
            DECK => {
                let inside = Rect::new(
                    rect.x + REACH.0,
                    rect.y + REACH.1,
                    rect.w - 2.0 * REACH.0,
                    rect.h - 2.0 * REACH.1,
                );
                for depth in (1..=self.left.min(3)).rev() {
                    sheet(frame, inside, depth as f32);
                }
                let Some(faces) = &self.faces else { return };
                let angle = self.turn * 180.0;
                let back = angle > 90.0;
                let waves = ocean.card(faces.id);
                let front = waves.as_ref().unwrap_or(&faces.front);
                let picture = if back { &faces.back } else { front };
                let lifted = (self.turn * std::f32::consts::PI).sin();
                let pose = Pose {
                    turn_x: self.tilt.0,
                    turn_y: self.tilt.1 + if back { angle - 180.0 } else { angle },
                    zoom: 1.0 - lifted * 0.06,
                    light: 1.0 - lifted * 0.35,
                    ..Pose::FLAT
                };
                let center = (inside.x + inside.w / 2.0, inside.y + inside.h / 2.0);
                self.warp.draw(frame, picture, center, pose);
            }
            FLIGHT => {
                let Some(departure) = &self.departure else { return };
                let t = (departure.since.elapsed().as_secs_f32() / FLIGHT_SECONDS).min(1.0);
                let pose = flight(departure.way, t, self.deck);
                self.flight_warp.draw(frame, &departure.picture, departure.center, pose);
            }
            _ => {}
        }
    }
}

/// A short hesitation, then away: to a side, or up.
fn flight(way: Way, t: f32, card: Rect) -> Pose {
    let side = match way {
        Way::Left => -1.0,
        Way::Up => 0.0,
        Way::Right => 1.0,
    };
    let still = side == 0.0;
    let nudge = (side * 14.0, if still { 8.0 } else { 0.0 });
    let t = Easing::CubicBezier(0.5, 0.0, 0.75, 0.4).at(t);
    if t < 0.4 {
        let t = t / 0.4;
        return Pose { shift: (nudge.0 * t, nudge.1 * t), roll: side * t, ..Pose::FLAT };
    }
    let t = (t - 0.4) / 0.6;
    let end = (side * card.w * 1.15, card.h * if still { -0.7 } else { 0.06 });
    Pose {
        shift: (nudge.0 + (end.0 - nudge.0) * t, nudge.1 + (end.1 - nudge.1) * t),
        roll: side * (1.0 + 15.0 * t),
        opacity: 1.0 - t,
        ..Pose::FLAT
    }
}

/// One of the cards waiting underneath, a little lower, smaller and crooked.
fn sheet(frame: &mut Frame<'_>, card: Rect, depth: f32) {
    let angle = (depth * depth * 0.5 - depth * 1.1).to_radians();
    let zoom = 1.0 - depth * 0.03;
    let (cx, cy) = (card.x + card.w / 2.0, card.y + card.h / 2.0 + depth * 17.0);
    let (w, h, r) = (card.w * zoom / 2.0, card.h * zoom / 2.0, RADIUS * zoom);
    let (sin, cos) = angle.sin_cos();
    let at = |x: f32, y: f32| (cx + x * cos - y * sin, cy + x * sin + y * cos);
    let mut path = Path::new();
    let start = at(-w + r, -h);
    path.move_to(start.0, start.1);
    for (line, corner, end) in [
        ((w - r, -h), (w, -h), (w, -h + r)),
        ((w, h - r), (w, h), (w - r, h)),
        ((-w + r, h), (-w, h), (-w, h - r)),
        ((-w, -h + r), (-w, -h), (-w + r, -h)),
    ] {
        let (line, corner, end) = (at(line.0, line.1), at(corner.0, corner.1), at(end.0, end.1));
        path.line_to(line.0, line.1).quad_to(corner.0, corner.1, end.0, end.1);
    }
    path.close();
    let clip = frame.bounds();
    let water = Color::hex(0x0d1418).mix(look::VOID, depth * 0.2);
    frame.fill_path(&path, FillRule::NonZero, water, clip);
    let edge = look::CREAM.alpha(0.34 - depth * 0.05);
    frame.stroke_path(&path, StrokeStyle::new(1.0), edge, clip);
}
