//! A question on screen: its words, its four choices, and the correction that opens under them.
//! The quiz and the marathon show theirs with it, and decide what each answer leads to.

use std::time::Instant;

use cpui::accesskit::Role;
use cpui::{
    Color, CursorIcon, Easing, Font, FontKind, FontWeight, Frame, Key, Motion, Painter, Rect, Sizing, Ui,
};

use crate::api::Item;
use crate::controls::{self, Look, RAIL, outline};
use crate::icons::Icon;
use crate::look;
use crate::rich::{Paragraph, Setting, lay, spoken};
use crate::session::{Tide, segments};

/// The areas this screen paints: the question, the explanation, then each choice.
const QUESTION: u32 = 1;
const EXPLANATION: u32 = 2;
const CHOICE: u32 = 10;

/// What is not the text of a choice on its line: the number before it, the verdict after it.
const BEFORE: f32 = 62.0;
const AFTER: f32 = 152.0;
/// The verdict: its edges, its seal and the space after it.
const PAD: f32 = 22.0;
const SEAL: f32 = 52.0;
const BESIDE: f32 = 20.0;
/// The line of a source.
const SOURCE: f32 = 24.0;
const ACTIONS: f32 = 48.0;
const BAR: f32 = 6.0;
/// Kept free on the left of the page, where the shake and the next question would be cut.
const SWAY: f32 = 20.0;

/// The right answer lights up a moment after a wrong one.
const LATE: f32 = 0.38;
const RUN: f32 = 0.5;
const SHAKE: f32 = 0.42;
const SLIDE: f32 = 0.34;
/// How long the correction moves at most.
const CORRECTION: f32 = LATE + RUN;
/// A second click this soon was meant for the same button.
const HASTY: f32 = 0.35;

/// The spaces of the page, tighter in a low window.
#[derive(Clone, Copy, PartialEq)]
struct Spaces {
    above: f32,
    choices: f32,
    row: f32,
    between: f32,
    actions: f32,
}

fn spaces(height: f32) -> Spaces {
    if height < 760.0 {
        Spaces { above: 26.0, choices: 24.0, row: 56.0, between: 8.0, actions: 18.0 }
    } else {
        Spaces { above: 36.0, choices: 34.0, row: 68.0, between: 10.0, actions: 24.0 }
    }
}

/// The question on screen, laid out for this window.
struct Laid {
    made_for: (usize, f32, f32, bool),
    /// Names these words to the areas that show them.
    id: u64,
    question: Paragraph,
    choices: Vec<Paragraph>,
    explanation: Paragraph,
}

#[derive(Clone, Copy, PartialEq)]
enum Face {
    Idle,
    Selected,
    Right,
    Wrong,
    Dim,
}

/// The question to show, and where the person is with it.
pub struct Asked<'q> {
    pub item: &'q Item,
    /// Its place among the others: another one is another question.
    pub index: usize,
    pub selected: Option<usize>,
    /// Whether the answer was right, once corrected.
    pub mark: Option<bool>,
    /// Right answers in a row, this one included.
    pub streak: usize,
    /// Whether it can still be answered.
    pub open: bool,
    /// The bars over the question, and the one in view.
    pub bars: Option<(Vec<Option<Color>>, Option<usize>)>,
    pub previous: bool,
    /// What the main button says, and whether it can be pressed.
    pub label: &'static str,
    pub ready: bool,
    /// Something to know, beside that button.
    pub notice: Option<(&'q str, Color)>,
}

/// What the person did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Did {
    Select(usize),
    /// Corrects the answer, or goes on once it is.
    Go,
    Previous,
}

/// How the question on screen is drawn and moves.
pub struct Board {
    laid: Option<Laid>,
    /// Since when the question is on screen, and the side it came from.
    arrived: (Instant, f32),
    /// Since when the answer on screen is chosen, and corrected. `None` if it already was.
    picked: Option<Instant>,
    judged: Option<Instant>,
    /// Where the page goes to show the verdict: since when, from and to.
    glide: Option<(Instant, f32, f32)>,
    pub tide: Tide,
}

impl Default for Board {
    fn default() -> Board {
        Board {
            laid: None,
            arrived: (Instant::now(), 1.0),
            picked: None,
            judged: None,
            glide: None,
            tide: Tide::default(),
        }
    }
}

impl Board {
    pub fn picked(&mut self) {
        self.picked = Some(Instant::now());
    }

    pub fn judged(&mut self, right: bool) {
        self.tide.pour(color(right));
        self.judged = Some(Instant::now());
    }

    /// Another question comes in, from the right with 1 and from the left with -1.
    pub fn turned(&mut self, side: f32) {
        self.arrived = (Instant::now(), side);
        (self.picked, self.judged, self.glide) = (None, None, None);
    }

    /// Asks for the next frame while something moves.
    pub fn stir(&mut self, ui: &mut Ui<'_>, animations: bool) {
        let tide = self.tide.ebb(animations);
        let moving = |since: Instant, long: f32| animations && since.elapsed().as_secs_f32() < long;
        if tide
            || moving(self.arrived.0, SLIDE)
            || self.picked.is_some_and(|since| moving(since, 0.3))
            || self.judged.is_some_and(|since| moving(since, CORRECTION))
        {
            ui.request_repaint();
        }
    }

    /// What was asked from the keyboard.
    pub fn keys(ui: &mut Ui<'_>) -> Option<Did> {
        if ui.key_pressed(Key::Enter) {
            return Some(Did::Go);
        }
        // The digits, and what the same keys type on a French keyboard without Shift.
        match ui.input().text.chars().next()? {
            '1' | '&' => Some(Did::Select(0)),
            '2' | 'é' => Some(Did::Select(1)),
            '3' | '"' => Some(Did::Select(2)),
            '4' | '\'' => Some(Did::Select(3)),
            _ => None,
        }
    }

    /// Lays the question out, unless it already is for this window.
    fn arrange(&mut self, ui: &Ui<'_>, asked: &Asked<'_>) {
        let low = ui.window_size().1 < 760.0;
        let (width, scale) = (controls::column_width(ui), ui.scale_factor());
        let made_for = (asked.index, width, scale, low);
        if self.laid.as_ref().is_some_and(|laid| laid.made_for == made_for) {
            return;
        }
        let item = asked.item;
        let serif = |size, line_height| Setting { kind: look::display(), size, line_height, balance: true };
        let plain = |size, line_height| Setting { kind: FontKind::Ui, size, line_height, balance: false };
        let setting = match item.question.chars().count() {
            0..=140 if low => serif(28.0, 37.0),
            0..=140 => serif(36.0, 46.0),
            141..=420 if low => serif(21.0, 29.0),
            141..=420 => serif(24.0, 34.0),
            _ => plain(17.0, 27.0),
        };
        let mut texts = vec![(&*item.question, setting, width)];
        let room = width - BEFORE - AFTER;
        texts.extend(item.choices.iter().map(|choice| (&*choice.text, plain(17.0, 24.0), room)));
        let room = width - 2.0 * PAD - SEAL - BESIDE;
        texts.push((&item.explanation, plain(16.0, 26.0), room));
        let mut words = lay(&texts, scale).unwrap_or_default();
        let explanation = words.pop().unwrap_or_default();
        let question = if words.is_empty() { Paragraph::default() } else { words.remove(0) };
        words.resize(item.choices.len(), Paragraph::default());
        let id = self.laid.as_ref().map_or(1, |laid| laid.id + 1);
        self.laid = Some(Laid { made_for, id, question, choices: words, explanation });
    }

    /// How long ago the answer was corrected, for what moves then.
    fn since_judged(&self, animations: bool) -> f32 {
        self.judged.filter(|_| animations).map_or(f32::INFINITY, |since| since.elapsed().as_secs_f32())
    }

    /// The question and its choices in the middle of the window. The verdict opens under them, so
    /// that nothing above it moves.
    pub fn show(&mut self, ui: &mut Ui<'_>, asked: &Asked<'_>, animations: bool) -> Option<Did> {
        self.arrange(ui, asked);
        let laid = self.laid.as_ref()?;
        let room = ui.window_size().1;
        let spaces = spaces(room);
        let rows: f32 = laid.choices.iter().map(|choice| row_height(choice, spaces)).sum();
        let gaps = spaces.between * laid.choices.len().saturating_sub(1) as f32;
        let over = if asked.bars.is_some() { BAR + spaces.above } else { 0.0 };
        let height = over + laid.question.height + spaces.choices + rows + gaps + spaces.actions + ACTIONS;
        let sources = sources(&asked.item.source_refs).len() as f32;
        let words =
            40.0 + laid.explanation.height + if sources > 0.0 { 12.0 + sources * SOURCE } else { 0.0 };
        let verdict = spaces.actions + words.max(SEAL) + 2.0 * PAD;
        // A little above the middle when that is enough to show the verdict whole.
        let middle = (room - height) / 2.0;
        let top = (room - height - verdict - 24.0).clamp(middle - 56.0, middle).max(32.0);
        let slow = Motion::new(SLIDE).easing(Easing::CubicBezier(0.2, 0.0, 0.0, 1.0));
        let shown = ui.animate_with("top", top, slow);

        let judged = asked.mark.is_some();
        let fresh = judged && self.judged.is_some() && self.glide.is_none();
        let mut did = None;
        ui.key(("question", asked.index), |ui| {
            let page = ui.scroll().w_fill().max_w(SWAY + controls::COLUMN + RAIL).h_fill();
            let page = page.ml(-SWAY).pl(SWAY).pr(RAIL);
            let (_, page) = page.children_with_response(|ui| {
                ui.column().w_fill().pt(shown).pb(24).children(|ui| {
                    if let Some((bars, current)) = &asked.bars {
                        segments(ui, bars, *current);
                    }
                    let (since, side) = self.arrived;
                    let t = if animations { since.elapsed().as_secs_f32() / SLIDE } else { 1.0 };
                    let left = (1.0 - t.min(1.0)).powi(3);
                    let words = ui.column().w_fill().offset(SWAY * side * left, 0).opacity(1.0 - left);
                    words.children(|ui| did = self.words(ui, asked, spaces, animations));
                });
            });
            let offset = ui.scroll_offset(&page);
            if fresh {
                let last = (top + height + verdict + 24.0 - room).max(0.0);
                // A long explanation is read from its start, with the button that goes on over it.
                let to = last.min(top + height - ACTIONS - 24.0).max(offset);
                self.glide = Some((Instant::now(), offset, to));
            }
            self.scroll(ui, &page, offset, animations);
        });
        did
    }

    /// Brings the verdict in view, then lets the arrows move the page.
    fn scroll(&mut self, ui: &mut Ui<'_>, page: &cpui::Response, offset: f32, animations: bool) {
        if let Some((since, from, to)) = self.glide
            && from != to
        {
            let t = if animations { since.elapsed().as_secs_f32() / SLIDE } else { 1.0 };
            let left = (1.0 - t.min(1.0)).powi(3);
            ui.set_scroll_offset(page, to + (from - to) * left);
            let touched = ui.input().scroll != 0.0;
            if t >= 1.0 || touched {
                self.glide = Some((since, to, to));
            } else {
                ui.request_repaint();
            }
        }
        for (key, step) in [(Key::Up, -48.0), (Key::Down, 48.0)] {
            if ui.key_pressed(key) {
                ui.set_scroll_offset(page, offset + step);
            }
        }
    }

    fn words(&mut self, ui: &mut Ui<'_>, asked: &Asked<'_>, spaces: Spaces, animations: bool) -> Option<Did> {
        let laid = self.laid.as_ref()?;
        let (id, height, count) = (laid.id, laid.question.height, laid.choices.len());
        let mut did = None;
        ui.column().w_fill().pt(if asked.bars.is_some() { spaces.above } else { 0.0 }).children(|ui| {
            let label = format!("Question {} : {}", asked.index + 1, spoken(&asked.item.question));
            let words = ui.custom_area(QUESTION, Sizing::FILL, height);
            words.revision(id).aria_role(Role::Heading).aria_label(label).pointer_events_none();
        });
        ui.column().w_fill().pt(spaces.choices).gap(spaces.between).children(|ui| {
            for i in 0..count {
                did = did.or(self.choice(ui, asked, i, spaces, animations));
            }
        });
        ui.column().w_fill().pt(spaces.actions).children(|ui| did = did.or(self.actions(ui, asked)));
        if let Some(right) = asked.mark {
            ui.column().w_fill().pt(spaces.actions).children(|ui| self.verdict(ui, asked, right, animations));
        }
        did
    }

    fn face(asked: &Asked<'_>, i: usize) -> Face {
        let selected = asked.selected == Some(i);
        match (asked.mark, asked.item.choices[i].id == asked.item.correct_choice_id) {
            (None, _) if selected => Face::Selected,
            (None, _) => Face::Idle,
            (Some(_), true) => Face::Right,
            (Some(_), false) if selected => Face::Wrong,
            (Some(_), false) => Face::Dim,
        }
    }

    fn choice(
        &self,
        ui: &mut Ui<'_>,
        asked: &Asked<'_>,
        i: usize,
        spaces: Spaces,
        animations: bool,
    ) -> Option<Did> {
        let laid = self.laid.as_ref()?;
        let (words, id) = (&laid.choices[i], laid.id);
        let (height, tall) = (row_height(words, spaces), words.height);
        let right = asked.mark == Some(true);
        let face = Self::face(asked, i);
        let since = self.since_judged(animations);
        // How far the colour of the result has run across the line.
        let late = if face == Face::Right && !right { LATE } else { 0.0 };
        let run = Easing::CubicBezier(0.2, 0.0, 0.0, 1.0).at(((since - late) / RUN).clamp(0.0, 1.0));
        let face = if face == Face::Right && since < late { Face::Idle } else { face };
        let shake = if face == Face::Wrong { shake(since / SHAKE) } else { 0.0 };
        let faded = if face == Face::Dim { 1.0 - 0.55 * (since / 0.3).min(1.0) } else { 1.0 };
        let pop = match face {
            Face::Selected => self.picked.filter(|_| animations).map_or(1.0, |at| at.elapsed().as_secs_f32()),
            Face::Right => since - late,
            _ => 1.0,
        };
        let verdict = match face {
            Face::Right if right => "Bonne réponse",
            Face::Right => "La bonne réponse",
            Face::Wrong => "Ta réponse",
            Face::Selected => "Choisie",
            _ => "",
        };
        let label = format!("{}. {}", i + 1, spoken(&asked.item.choices[i].text));
        let open = asked.mark.is_none() && asked.open;
        let mut row = None;
        let line = ui.column().w_fill().h(height).offset(shake, 0).opacity(faded);
        line.children(|ui| {
            let canvas = ui.canvas(Sizing::FILL, height).rounded(10).aria_role(Role::Button);
            let canvas = canvas.aria_label(label).aria_description(verdict);
            let canvas = if open { canvas.focusable() } else { canvas };
            row = Some(canvas.paint(|p| draw_row(p, i, face, run, pop_size(pop), verdict, open)));
            let text = ui.column().absolute().left(BEFORE).right(AFTER).top((height - tall) / 2.0).h(tall);
            text.children(|ui| {
                let words = ui.custom_area(CHOICE + i as u32, Sizing::FILL, tall);
                words.revision(id).pointer_events_none();
            });
        });
        let row = row.expect("declared above");
        if !open {
            return None;
        }
        controls::feel(ui, &row);
        // Enter on the choice already taken goes on, as it does anywhere else.
        if face == Face::Selected && ui.key_pressed_on(&row, Key::Enter) {
            return Some(Did::Go);
        }
        row.clicked().then_some(Did::Select(i))
    }

    fn actions(&self, ui: &mut Ui<'_>, asked: &Asked<'_>) -> Option<Did> {
        let mut did = None;
        ui.row().w_fill().h(ACTIONS).gap(24).items_center().children(|ui| {
            if asked.previous && controls::button(ui, "Précédente", Icon::ArrowLeft, Look::Outlined) {
                did = Some(Did::Previous);
            }
            ui.column().w_fill().children(|ui| {
                if let Some((text, color)) = asked.notice {
                    ui.text(text).text_color(color).text_size(14).line_height(20).line_clamp(2);
                }
            });
            let judged = asked.mark.is_some();
            let icon = judged.then_some(Icon::ArrowRight);
            // The second half of a double click would skip the correction.
            let hasty = judged && self.judged.is_some_and(|since| since.elapsed().as_secs_f32() < HASTY);
            if controls::go(ui, asked.label, icon, asked.ready) && !hasty {
                did = Some(Did::Go);
            }
        });
        did
    }

    fn verdict(&self, ui: &mut Ui<'_>, asked: &Asked<'_>, right: bool, animations: bool) {
        let Some(laid) = &self.laid else { return };
        let (color, streak) = (color(right), asked.streak);
        let since = self.since_judged(animations);
        let t = (since / 0.28).min(1.0);
        // Growing into its place, which it never leaves.
        let seal = 0.7 + 0.3 * (1.0 - (1.0 - ((since - 0.1) / 0.3).clamp(0.0, 1.0)).powi(3));
        let fill = look::VOID.mix(color, 0.14).alpha(0.72);
        let panel = ui.row().w_fill().p(PAD).gap(BESIDE).items_start().rounded(12).bg(fill);
        let panel = panel.border(1, color.alpha(0.5)).opacity(t).offset(0, 10.0 * (1.0 - t).powi(3));
        panel.children(|ui| {
            ui.canvas(SEAL, SEAL).pointer_events_none().paint(|p| {
                let size = SEAL * seal;
                let whole = Rect::new((SEAL - size) / 2.0, (SEAL - size) / 2.0, size, size);
                p.rounded(whole, size / 2.0, color);
                let icon = if right { Icon::Yes } else { Icon::No };
                icon.paint(p, Rect::new(14.0, 14.0, 24.0, 24.0), Color::hex(0x111111));
            });
            ui.column().w_fill().children(|ui| {
                ui.row().h(36).gap(14).items_center().children(|ui| {
                    let title = if right { "C'est juste" } else { "Pas tout à fait" };
                    ui.text(title).font(look::display()).text_size(27).line_height(36);
                    if streak > 1 {
                        in_a_row(ui, streak);
                    }
                });
                ui.column().w_fill().pt(4).children(|ui| {
                    let label = spoken(&asked.item.explanation);
                    let words = ui.custom_area(EXPLANATION, Sizing::FILL, laid.explanation.height);
                    words
                        .revision(laid.id)
                        .aria_role(Role::Paragraph)
                        .aria_label(label)
                        .pointer_events_none();
                });
                let sources = sources(&asked.item.source_refs);
                let room = controls::column_width(ui) - 2.0 * PAD - SEAL - BESIDE;
                if !sources.is_empty() {
                    ui.column().w_fill().pt(12).children(|ui| {
                        for source in &sources {
                            show_source(ui, source, room);
                        }
                    });
                }
            });
        });
    }

    pub fn paint(&self, tag: u32, frame: &mut Frame<'_>, rect: Rect) {
        let clip = frame.bounds();
        let Some(laid) = &self.laid else { return };
        match tag {
            QUESTION => laid.question.draw(frame, (rect.x, rect.y), look::CREAM, clip),
            EXPLANATION => laid.explanation.draw(frame, (rect.x, rect.y), look::PALE, clip),
            _ => {
                let choice = tag.checked_sub(CHOICE).and_then(|i| laid.choices.get(i as usize));
                if let Some(words) = choice {
                    words.draw(frame, (rect.x, rect.y), look::CREAM, clip);
                }
            }
        }
    }
}

pub fn color(right: bool) -> Color {
    if right { look::GOOD } else { look::BAD }
}

fn row_height(words: &Paragraph, spaces: Spaces) -> f32 {
    (words.height + 28.0).max(spaces.row).ceil()
}

/// How far the wrong choice is from its place, `t` of the way through its shake.
fn shake(t: f32) -> f32 {
    const PATH: [f32; 6] = [0.0, -10.0, 8.0, -6.0, 4.0, 0.0];
    if !(0.0..1.0).contains(&t) {
        return 0.0;
    }
    let along = t * (PATH.len() - 1) as f32;
    let i = along as usize;
    PATH[i] + (PATH[i + 1] - PATH[i]) * along.fract()
}

/// A tile that swells for an instant, `since` seconds after it changed.
fn pop_size(since: f32) -> f32 {
    let t = (since / 0.26).clamp(0.0, 1.0);
    1.0 + 0.14 * (t * std::f32::consts::PI).sin()
}

/// The line of a choice, without its words.
fn draw_row(p: &mut Painter<'_>, i: usize, face: Face, run: f32, pop: f32, verdict: &str, open: bool) {
    let (w, h) = p.size();
    let whole = Rect::new(0.0, 0.0, w, h);
    let (lit, down) = (open && p.response().hovered(), open && p.response().pressed());
    let dark = Color::hex(0x111111);
    let (fill, edge, result) = match face {
        Face::Right | Face::Wrong => {
            let result = color(face == Face::Right);
            (look::VOID.alpha(0.4), look::CREAM.alpha(0.16).mix(result, run), Some(result))
        }
        Face::Selected => (look::CREAM.alpha(0.1), look::CREAM, None),
        _ if down => (look::CREAM.alpha(0.13), look::CREAM.alpha(0.36), None),
        _ if lit => (look::CREAM.alpha(0.1), look::CREAM.alpha(0.36), None),
        _ => (look::CREAM.alpha(0.045), look::CREAM.alpha(0.16), None),
    };
    p.rounded(whole, 10.0, fill);
    if let Some(result) = result
        && run > 0.0
    {
        p.rounded(Rect::new(0.0, 0.0, w * run, h), 10.0, result.alpha(0.2));
    }
    outline(p, whole, 10.0, edge);

    let side = 32.0 * pop;
    let (x, y) = (14.0 + 16.0, h / 2.0);
    let tile = Rect::new(x - side / 2.0, y - side / 2.0, side, side);
    match (result, face) {
        (Some(result), _) => {
            p.rounded(tile, 6.0, result);
            let icon = if face == Face::Right { Icon::Yes } else { Icon::No };
            icon.paint(p, Rect::new(x - 9.0, y - 9.0, 18.0, 18.0), dark);
        }
        (None, face) => {
            let taken = face == Face::Selected;
            p.rounded(tile, 6.0, if taken { look::CREAM } else { look::VOID.alpha(0.5) });
            if !taken {
                outline(p, tile, 6.0, look::CREAM.alpha(0.16));
            }
            let (font, number) = (Font::mono(14.0), (i + 1).to_string());
            let at = (x - p.measure(font, &number) / 2.0, y - 9.5);
            p.text(font, at, &number, if taken { dark } else { look::CREAM });
        }
    }
    if let Some(result) = result {
        let font = Font::ui(14.0).weight(FontWeight(500));
        let at = (w - 20.0 - p.measure(font, verdict), h / 2.0 - 9.5);
        p.text(font, at, verdict, result.alpha(run));
    }
}

/// « 3 d'affilée »
fn in_a_row(ui: &mut Ui<'_>, streak: usize) {
    let font = Font::ui(14.0).weight(FontWeight(500));
    let label = format!("{streak} d'affilée");
    let width = (ui.font_system().measure(font, &label) + 38.0).ceil();
    ui.canvas(width, 28).aria_role(Role::Label).aria_label(&label).paint(|p| {
        p.rounded(Rect::new(0.0, 0.0, width, 28.0), 7.0, look::CREAM.alpha(0.12));
        Icon::Bolt.paint(p, Rect::new(8.0, 5.5, 17.0, 17.0), look::UNSURE);
        p.text(font, (28.0, 4.5), &label, look::CREAM);
    });
}

/// Where an explanation comes from: what to call it, and its page on the web if it has one.
#[derive(Debug, Clone, PartialEq)]
struct Source {
    name: String,
    page: Option<String>,
}

/// The sources a model gave, each once. They are only text: nothing but a web address is opened.
fn sources(refs: &[String]) -> Vec<Source> {
    let mut sources: Vec<Source> = Vec::new();
    for given in refs {
        let given = given.trim();
        let start = given.find("https://").or_else(|| given.find("http://"));
        let page = start.map(|start| {
            let end = given[start..].find(|c: char| !c.is_ascii_graphic() || "<>\"'`)]\\^{}|".contains(c));
            let page = &given[start..end.map_or(given.len(), |end| start + end)];
            page.trim_end_matches(['.', ',', ';', ':', '!', '?']).to_string()
        });
        let host = |page: &String| {
            let host = page.split("//").nth(1)?.split(['/', '?', '#']).next()?.trim_start_matches("www.");
            (!host.is_empty()).then(|| host.to_string())
        };
        let host = page.as_ref().and_then(host);
        let page = page.filter(|_| host.is_some());
        let name = match &page {
            Some(page) => given.replace(page.as_str(), ""),
            None => given.to_string(),
        };
        // What is left around an address: « Wikipédia : . »
        let left = |c: char| c.is_whitespace() || ".,;:-–—|".contains(c);
        let name = if page.is_some() { name.trim_matches(left).to_string() } else { name };
        let name = if name.is_empty() { host.unwrap_or_default() } else { name };
        let source = Source { name, page };
        if !source.name.is_empty() && !sources.contains(&source) {
            sources.push(source);
        }
    }
    sources
}

fn show_source(ui: &mut Ui<'_>, source: &Source, room: f32) {
    let font = Font::ui(14.0);
    let name = controls::shorten(ui, &source.name, font, room - 24.0);
    let width = (24.0 + ui.font_system().measure(font, &name)).ceil();
    let line = ui.canvas(width, SOURCE).rounded(4).aria_label(&source.name);
    let line = match source.page {
        Some(_) => line.focusable().aria_role(Role::Link),
        None => line.aria_role(Role::Label),
    };
    let line = line.paint(|p| {
        let ink = match source.page {
            Some(_) if p.response().hovered() => look::CREAM,
            Some(_) => look::PALE,
            None => look::SOFT,
        };
        Icon::Paper.paint(p, Rect::new(0.0, 4.0, 16.0, 16.0), ink);
        p.text(font, (24.0, 2.5), &name, ink);
        if source.page.is_some() {
            p.rect(Rect::new(24.0, SOURCE - 2.0, width - 24.0, 1.0), ink.alpha(0.4));
        }
    });
    let Some(page) = &source.page else { return };
    if line.hovered() {
        ui.set_cursor(CursorIcon::Pointer);
    }
    if line.clicked() {
        controls::browse(page);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_are_named_and_only_web_pages_open() {
        let refs = [
            "Cours de maths.pdf, p. 4",
            "Wikipédia : https://fr.wikipedia.org/wiki/Bastille.",
            "https://www.lumni.fr/a?b=c d",
            "Wikipédia : https://fr.wikipedia.org/wiki/Bastille.",
            "file:///C:/Windows/notepad.exe",
            "https://",
            " ",
        ];
        let found = sources(&refs.map(String::from));
        let expected = [
            ("Cours de maths.pdf, p. 4", None),
            ("Wikipédia", Some("https://fr.wikipedia.org/wiki/Bastille")),
            ("d", Some("https://www.lumni.fr/a?b=c")),
            ("file:///C:/Windows/notepad.exe", None),
            ("https://", None),
        ];
        let expected =
            expected.map(|(name, page)| Source { name: name.into(), page: page.map(String::from) });
        assert_eq!(found, expected);
    }

    #[test]
    fn the_shake_starts_and_ends_in_place() {
        assert_eq!([shake(0.0), shake(1.0), shake(f32::INFINITY)], [0.0; 3]);
        assert!(shake(0.2) < -9.0 && shake(0.4) > 7.0);
    }
}
