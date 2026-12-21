//! Under an answer, the course it rests on: a sheet of paper beside the conversation, where the
//! passage the search found is highlighted, after the sentence of the answer that rests on it.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use cpui::accesskit::Role;
use cpui::{Color, ColorStop, Font, FontWeight, Frame, GradientShape, Key, Place, Rect, Sizing, Ui};

use crate::api::{Ask, Document, Trouble};
use crate::cite::{self, Cited};
use crate::controls::{self, Look};
use crate::deck::display_name;
use crate::icons::Icon;
use crate::look;
use crate::prose::{Inks, Prose};
use crate::rich::Press;
use crate::spot;
use crate::talk::{Message, Passage, Quotes, Source};

/// The tag of the sheet of paper, far from those of the texts of the conversation.
pub const SHEET: u32 = u32::MAX - 7;
/// The most of a course laid out at once: the pages around its passages beyond that.
const MOST: usize = 40_000;
/// Around the words of the sheet.
const MARGIN: (f32, f32) = (40.0, 36.0);

/// Ink on paper.
const PAPER: Color = Color::hex(0xf1ebe0);
const INK: Color = Color::hex(0x26211c);
const INK_SOFT: Color = Color::hex(0x6b6158);
/// The highlighter: a fill that runs through the lines, led by a lighter, wet tip.
const MARKER: Color = Color::hex(0xe2b04a);
const TIP_DARK: Color = Color::hex(0xffce78);
const TIP_PAPER: Color = Color::hex(0xd69224);
const STAMP: Color = Color::hex(0xc48c28);

/// How long things take.
const LINE: u64 = 240;
const LONGEST: u64 = 1400;
const OPENING: u64 = 380;
const GLIDE: u64 = 750;
const DRY: u64 = 800;
const ERASE: u64 = 450;
const FOCUS: u64 = 600;
const LAND: u64 = 500;

/// The passages of an answer, read from their courses.
struct Read {
    /// The text they were matched with: another means the message changed.
    text: String,
    passages: Vec<Passage>,
    quotes: Quotes,
    cited: Cited,
}

/// What the panel shows: the passage numbered `at + 1` of an answer.
struct Seen {
    message: String,
    at: usize,
    opened: Instant,
    since: Instant,
    /// The passage shown before, being erased.
    before: Option<usize>,
    /// Where the course was when it started to glide to the passage.
    from: Option<f32>,
    /// How many lines its sentence takes in the answer, once the answer was drawn: none for a
    /// passage no sentence rests on.
    said: Option<usize>,
    /// The course is where it glided to: it is left to the student from then on.
    landed: bool,
}

/// A course laid out on its sheet, its passages marked.
struct Sheet {
    message: String,
    course: usize,
    width: f32,
    /// The passage it was laid out for.
    first: usize,
    prose: Prose,
    /// The passages it shows, by number: those it could not find are not marked.
    found: Vec<usize>,
    /// Its words, as they are read aloud.
    heard: String,
}

#[derive(Default)]
pub struct Preview {
    /// `None` while they are asked for.
    reads: HashMap<String, Option<Read>>,
    seen: Option<Seen>,
    sheet: Option<Sheet>,
    asks: Vec<Ask>,
    /// The last time it was drawn, with or without animations.
    animations: bool,
}

/// What can be asked from the panel.
pub enum Wish {
    Read(Document, Option<u32>),
}

impl Preview {
    pub fn take_asks(&mut self) -> Vec<Ask> {
        std::mem::take(&mut self.asks)
    }

    /// Asks for the passages of an answer, once.
    pub fn want(&mut self, message: &Message) {
        let Some(choice) = message.choice.as_ref().filter(|choice| !choice.passages.is_empty()) else {
            return;
        };
        if message.asked() || self.reads.contains_key(&message.id) {
            return;
        }
        let wanted = choice.passages.iter().map(|passage| passage.wanted().unwrap_or_default()).collect();
        self.asks.push(Ask::Quotes(message.id.clone(), wanted));
        self.reads.insert(message.id.clone(), None);
    }

    pub fn quoted(&mut self, message: &Message, answer: Result<Quotes, Trouble>) {
        let passages = message.choice.as_ref().map(|choice| choice.passages.clone()).unwrap_or_default();
        let quotes = answer.unwrap_or_default();
        let texts: Vec<Option<&str>> = (0..passages.len())
            .map(|at| quotes.passages.get(at).and_then(Option::as_ref).map(|quote| quote.text.as_str()))
            .map(|text| text.filter(|text| !text.trim().is_empty()))
            .collect();
        let sources: Vec<Option<cite::Source>> = (0..passages.len())
            .map(|at| {
                let quote = quotes.passages.get(at)?.as_ref()?;
                let course = quotes.courses.get(quote.course)?;
                Some(cite::Source { name: course.document.name.clone(), page: quote.page })
            })
            .collect();
        let mut cited = cite::cite_from(&message.text, &texts, &sources, &message.spots);
        // A passage whose words are lost is still shown at its page.
        for (at, quote) in quotes.passages.iter().enumerate() {
            if quote.is_some() && !cited.order.contains(&at) {
                cited.order.push(at);
                cited.places.push(None);
            }
        }
        let read = Read { text: message.text.clone(), passages, quotes, cited };
        self.reads.insert(message.id.clone(), Some(read));
    }

    /// Forgets what was read: another conversation, or other files.
    pub fn forget(&mut self) {
        *self = Preview::default();
    }

    fn read(&self, message: &str) -> Option<&Read> {
        self.reads.get(message)?.as_ref()
    }

    /// The text of an answer as it is laid out: its sentences marked once its passages are known.
    pub fn text(&self, message: &Message) -> String {
        match self.read(&message.id).filter(|read| read.text == message.text) {
            Some(read) => read.cited.text.clone(),
            None => cite::clean(&message.text),
        }
    }

    pub fn is_open(&self) -> bool {
        self.seen.is_some()
    }

    /// How many sentences of an answer rest on a passage, once its passages are read.
    pub fn cited(&self, message: &str) -> Option<usize> {
        self.read(message).map(|read| read.cited.cited)
    }

    /// How many passages of an answer can be shown.
    pub fn count(&self, message: &str) -> usize {
        self.read(message).map_or(0, |read| read.cited.order.len())
    }

    /// Shows the passage numbered `number` of an answer.
    pub fn open(&mut self, message: &str, number: usize) {
        let Some(read) = self.read(message) else { return };
        if number == 0 || number > read.cited.order.len() {
            return;
        }
        let now = Instant::now();
        let at = number - 1;
        match &mut self.seen {
            Some(seen) if seen.message == message => {
                if seen.at != at {
                    seen.before = Some(seen.at);
                    (seen.at, seen.since, seen.from, seen.said, seen.landed) = (at, now, None, None, false);
                }
            }
            _ => {
                let message = message.into();
                let seen = Seen {
                    message,
                    at,
                    opened: now,
                    since: now,
                    before: None,
                    from: None,
                    said: None,
                    landed: false,
                };
                self.seen = Some(seen);
            }
        }
    }

    /// Shows the first passage of an answer that comes from `source`. Returns whether there was
    /// one.
    pub fn open_source(&mut self, message: &str, source: &Source) -> bool {
        let Some(read) = self.read(message) else { return false };
        let same = |passage: &Passage| {
            let document = passage.document_id.is_some() && passage.document_id == source.id;
            let page = source.page_number.is_none() || passage.page_number == source.page_number;
            document && page
        };
        // One with a place to look at, rather than the whole of it.
        let mut all = read.cited.order.iter().zip(&read.cited.places);
        let number = all.position(|(&at, place)| place.is_some() && read.passages.get(at).is_some_and(same));
        let number = number
            .or_else(|| read.cited.order.iter().position(|&at| read.passages.get(at).is_some_and(same)));
        let number = number.or_else(|| {
            let document =
                |passage: &Passage| passage.document_id.is_some() && passage.document_id == source.id;
            read.cited.order.iter().position(|&at| read.passages.get(at).is_some_and(document))
        });
        match number {
            Some(at) => {
                self.open(message, at + 1);
                true
            }
            None => false,
        }
    }

    pub fn close(&mut self) {
        self.seen = None;
    }

    /// How far the panel is in, from 0 to 1.
    pub fn shown(&self, ui: &mut Ui<'_>) -> f32 {
        ui.animate("preview", if self.seen.is_some() { 1.0 } else { 0.0 })
    }

    /// The number of the passage under `point` of an answer, if its sentence or its number is.
    pub fn hit(&self, message: &str, prose: &Prose, (x, y): (f32, f32)) -> Option<usize> {
        self.read(message)?;
        let inside = |rect: &Rect| rect.contains(x, y);
        let found = prose.badges().into_iter().find(|(_, rect)| inside(&rect.inset(-4.0, -4.0)));
        let found = found.or_else(|| prose.cited().into_iter().find(|(_, rect)| inside(rect)));
        found.map(|(number, _)| number as usize)
    }

    /// The panel, over the right of the window.
    pub fn panel(&mut self, ui: &mut Ui<'_>, press: &mut Press, animations: bool) -> Option<Wish> {
        self.animations = animations;
        let shown = self.shown(ui);
        let (width, height) = ui.window_size();
        let wide = panel_width(width);
        if shown <= 0.0 {
            return None;
        }
        let mut wish = None;
        let mut glide = None;
        // The course of the passage shown, laid out before the panel is.
        let course = self.seen.as_ref().and_then(|seen| {
            let read = self.read(&seen.message)?;
            let passage = *read.cited.order.get(seen.at)?;
            read.quotes.passages.get(passage)?.as_ref().map(|quote| quote.course)
        });
        if let Some(course) = course {
            self.lay(press, course, wide - 64.0 - 2.0 * MARGIN.0);
        }
        let mut close = ui.key_pressed(Key::Escape);
        let mut step = None;
        let place = Place::At(width - wide * ease(shown), 0.0);
        ui.overlay(place).w(wide).h(height).bg(look::SEA.alpha(0.96)).children(|ui| {
            let edge = ui.row().absolute().top(0).left(0).w(1).h_fill().bg(look::CREAM.alpha(0.08));
            edge.bottom(0).children(|_| {});
            let Some(seen) = &self.seen else { return };
            let Some(read) = self.read(&seen.message) else { return };
            let count = read.cited.order.len();
            let passage = read.cited.order.get(seen.at).copied();
            let quote = passage.and_then(|at| read.quotes.passages.get(at)).and_then(Option::as_ref);
            let course = quote.and_then(|quote| read.quotes.courses.get(quote.course));
            // The head: the course, and what can be done of it.
            ui.row().w_fill().px(32).pt(24).pb(18).gap(16).items_start().children(|ui| {
                ui.column().w_fill().gap(2).children(|ui| {
                    ui.text("D'après").muted().text_size(13).line_height(18);
                    let name = course
                        .map_or("Ton cours".into(), |course| display_name(&course.document.name).to_string());
                    let title = ui.text(name).font(look::display()).text_size(22).line_height(30);
                    title.aria_role(Role::Heading);
                    if let Some(course) = course {
                        ui.text(about(course)).muted().text_size(13).line_height(18);
                    }
                });
                ui.row().gap(8).items_center().children(|ui| {
                    if let Some((course, quote)) = course.zip(quote)
                        && controls::press(ui, "Ouvrir le cours", None, Look::Small).clicked()
                    {
                        wish = Some(Wish::Read(course.document.clone(), quote.page));
                    }
                    close |= controls::arrow(ui, "Fermer l'aperçu", Icon::Cross, true);
                });
            });
            ui.row().w_fill().h(1).bg(look::CREAM.alpha(0.08)).children(|_| {});
            // Which passage, and why it was found.
            ui.row().w_fill().px(32).py(8).gap(16).items_center().children(|ui| {
                let why = passage.and_then(|at| read.passages.get(at)).map_or("", Passage::why);
                let why = match self.sheet.as_ref().filter(|sheet| !sheet.found.contains(&(seen.at + 1))) {
                    Some(_) if quote.is_some_and(|quote| !quote.text.is_empty()) => {
                        "Ce passage a changé depuis dans le cours : il n'est pas surligné."
                    }
                    _ if seen.at < read.cited.cited && self.broad(seen) => {
                        "Cette phrase parle de tout ce passage, pas d'un endroit précis."
                    }
                    _ => why,
                };
                ui.column().w_fill().children(|ui| {
                    ui.text(why).muted().text_size(13).line_height(18).aria_role(Role::Status);
                });
                ui.row().gap(4).items_center().children(|ui| {
                    if controls::arrow(ui, "Passage précédent", Icon::ArrowLeft, seen.at > 0) {
                        step = Some(seen.at);
                    }
                    let words = format!("Passage {} sur {count}", seen.at + 1);
                    ui.text(words).muted().text_size(13).line_height(18).tabular_nums(true);
                    if controls::arrow(ui, "Passage suivant", Icon::ArrowRight, seen.at + 1 < count) {
                        step = Some(seen.at + 2);
                    }
                });
            });
            ui.row().w_fill().h(1).bg(look::CREAM.alpha(0.08)).children(|_| {});
            if quote.is_none() {
                ui.column().w_fill().p(32).children(|ui| {
                    ui.text("Ce cours n'est plus dans tes documents.").muted().text_size(15).line_height(22);
                });
                return;
            };
            let Some(sheet) = &self.sheet else { return };
            let tall = sheet.prose.height + 2.0 * MARGIN.1;
            let (_, scroll) = ui.scroll().w_fill().h_fill().children_with_response(|ui| {
                ui.column().w_fill().px(32).pt(28).pb(64).children(|ui| {
                    let area = ui.custom_area(SHEET, Sizing::FILL, tall).aria_role(Role::Document);
                    let area = area.aria_label(sheet.heard.as_str());
                    area.revision(self.revision(None) ^ sheet.prose.height.to_bits() as u64);
                });
            });
            // The passage comes to a third of the view.
            let target = sheet.prose.cited().into_iter().find(|(number, _)| *number as usize == seen.at + 1);
            if let Some((_, rect)) = target {
                let to = (28.0 + MARGIN.1 + rect.y - scroll.rect().h * 0.3).max(0.0);
                glide = Some((scroll, to));
            }
        });
        // Gliding there.
        if let (Some((scroll, to)), Some(seen)) = (glide, &mut self.seen) {
            let fresh = seen.since == seen.opened;
            let begin = if fresh && animations { OPENING } else { 0 };
            let elapsed = elapsed(seen.since, animations);
            let from = *seen.from.get_or_insert_with(|| if fresh { 0.0 } else { ui.scroll_offset(&scroll) });
            if elapsed < begin + GLIDE {
                let t = (elapsed.saturating_sub(begin) as f32 / GLIDE as f32).clamp(0.0, 1.0);
                let quart = 1.0 - (1.0 - t).powi(4);
                ui.set_scroll_offset(&scroll, from + (to - from) * quart);
            } else if !seen.landed {
                // Right where it goes, once: at once without animations, or a frame late.
                seen.landed = true;
                ui.set_scroll_offset(&scroll, to);
                ui.request_repaint();
            }
        }
        if let Some(number) = step {
            let message = self.seen.as_ref().map(|seen| seen.message.clone()).unwrap_or_default();
            self.open(&message, number);
        }
        if close {
            self.close();
        }
        if self.moving() {
            ui.request_repaint_after(Duration::from_millis(16));
        }
        wish
    }

    /// Lays out the course of the passage shown, its passages marked, unless it already is.
    fn lay(&mut self, press: &mut Press, course: usize, width: f32) {
        let Some(seen) = &self.seen else { return };
        let number = seen.at + 1;
        let same = self.sheet.as_ref().is_some_and(|sheet| {
            let kept = sheet.message == seen.message && sheet.course == course && sheet.width == width;
            kept && (sheet.first == number || sheet.found.contains(&number))
        });
        if same {
            return;
        }
        let Some(read) = self.read(&seen.message) else { return };
        let Some(pages) = read.quotes.courses.get(course).map(|course| &course.pages) else { return };
        // Its passages, by number, on their pages: the one shown first, as those that share some of
        // its words give way to it.
        let mut ours: Vec<Ours> = read
            .cited
            .order
            .iter()
            .enumerate()
            .filter_map(|(at, &passage)| {
                let quote = read.quotes.passages.get(passage)?.as_ref()?;
                let place = read.cited.places.get(at)?.as_ref();
                (quote.course == course).then_some(Ours { number: at + 1, quote, place })
            })
            .collect();
        ours.sort_by_key(|ours| (ours.number != number, ours.place.is_none(), ours.number));
        let (text, runs) = course_text(pages, &ours);
        let found = runs.iter().map(|(_, number)| *number).collect();
        let marked = cite::mark(&text, &runs);
        let mut prose = Prose::default();
        prose.set(press, &marked, width);
        let message = seen.message.clone();
        let heard = crate::prose::heard(&text);
        self.sheet = Some(Sheet { message, course, width, first: number, prose, found, heard });
    }

    /// Whether what is shown is a whole passage, without a place in it to look at.
    fn broad(&self, seen: &Seen) -> bool {
        let read = self.read(&seen.message);
        read.is_some_and(|read| read.cited.places.get(seen.at).is_some_and(Option::is_none))
    }

    /// Whether something still moves: the frames that follow are drawn.
    pub fn moving(&self) -> bool {
        let Some(seen) = &self.seen else { return false };
        if !self.animations {
            return false;
        }
        let times = self.times(seen, self.sheet.as_ref().map(|sheet| &sheet.prose));
        let glide = if seen.since == seen.opened { OPENING } else { 0 } + GLIDE;
        let end = (times.course + times.course_length + DRY).max(times.answer + LAND).max(glide).max(ERASE);
        seen.since.elapsed() < Duration::from_millis(end + 32)
    }

    /// Another number whenever what the highlighter shows of an answer, or of the course, changes.
    pub fn revision(&self, message: Option<&str>) -> u64 {
        let Some(seen) =
            self.seen.as_ref().filter(|seen| message.is_none_or(|message| message == seen.message))
        else {
            return 0;
        };
        let moment = match self.moving() {
            true => seen.since.elapsed().as_millis() as u64 + 1,
            false => 0,
        };
        let at = seen.at as u64 + 1;
        let before = seen.before.map_or(0, |before| before as u64 + 1);
        (at << 48) ^ (before << 40) ^ moment ^ (1 << 63)
    }

    /// Draws an answer of the conversation, its sentence highlighted when its passage is shown.
    pub fn paint_answer(
        &mut self,
        message: Option<&str>,
        prose: &Prose,
        frame: &mut Frame<'_>,
        rect: Rect,
        room: f32,
    ) {
        let number = self.seen.as_ref().map_or(0, |seen| seen.at + 1);
        let said = prose.cited().iter().filter(|(cite, _)| *cite as usize == number).count();
        if let Some(seen) = self.seen.as_mut().filter(|seen| message == Some(seen.message.as_str())) {
            seen.said = Some(said);
        }
        // A passage no sentence rests on leaves the answer as it is.
        let seen = self.seen.as_ref().filter(|seen| message == Some(seen.message.as_str()) && said > 0);
        // The numbers rest on a faint chip: a mark that opens something, not a footnote.
        let chips = |frame: &mut Frame<'_>, skip: usize| {
            for (cite, badge) in prose.badges() {
                if cite > 0 && cite as usize != skip {
                    let chip = Rect::new(rect.x + badge.x, rect.y + badge.y, badge.w, badge.h);
                    frame.rounded(chip, 3.0, look::CREAM.alpha(0.1));
                }
            }
        };
        let Some(seen) = seen else {
            chips(frame, 0);
            prose.draw_tinted(frame, rect, room, Inks::screen(), &|cite, badge, own| {
                if badge && cite > 0 { look::SOFT } else { own }
            });
            return;
        };
        let times = self.times(seen, self.sheet.as_ref().map(|sheet| &sheet.prose));
        let runs = |wanted: usize| -> Vec<Rect> {
            let all = prose.cited().into_iter().filter(|(cite, _)| *cite as usize == wanted);
            all.map(|(_, line)| Rect::new(rect.x + line.x, rect.y + line.y, line.w, line.h)).collect()
        };
        if let Some(before) = seen.before.filter(|before| *before != seen.at) {
            let left = 1.0 - progress(times.elapsed, 0, ERASE);
            sweep(frame, &runs(before + 1), left, 0.0, (MARKER.alpha(0.26), TIP_DARK.alpha(0.75)), rect);
        }
        let done = progress(times.elapsed, 0, times.answer);
        let wet = wetness(times.elapsed, 0, times.answer);
        sweep(frame, &runs(number), done, wet, (MARKER.alpha(0.26), TIP_DARK.alpha(0.75)), rect);
        let landed = times.elapsed >= times.answer;
        let pop = if landed {
            1.0 + 0.3 * bump(progress(times.elapsed, times.answer, times.answer + LAND))
        } else {
            1.0
        };
        chips(frame, if landed { number } else { 0 });
        for (cite, badge) in prose.badges() {
            if cite as usize != number || !landed {
                continue;
            }
            let chip = Rect::new(rect.x + badge.x, rect.y + badge.y, badge.w, badge.h);
            let grown = chip.inset(-chip.w * (pop - 1.0) / 2.0, -chip.h * (pop - 1.0) / 2.0);
            frame.rounded(grown, 3.0, MARKER.alpha(0.85));
        }
        let focus = progress(times.elapsed, 0, FOCUS);
        prose.draw_tinted(frame, rect, room, Inks::screen(), &|cite, badge, own| {
            let ours = cite as usize == number;
            match (badge, ours) {
                (true, true) if landed => Color::hex(0x111111),
                (true, _) => look::SOFT,
                (false, true) => look::CREAM,
                (false, false) => dim(own, focus),
            }
        });
    }

    /// Draws the sheet of paper of the panel.
    pub fn paint_course(&self, frame: &mut Frame<'_>, rect: Rect, room: f32) {
        let (Some(seen), Some(sheet)) = (&self.seen, &self.sheet) else { return };
        let shadow = Rect::new(rect.x, rect.y + 2.0, rect.w, rect.h);
        frame.rounded(shadow, 4.0, Color::hex(0x000000).alpha(0.4));
        frame.rounded(rect, 4.0, PAPER);
        let at = Rect::new(rect.x + MARGIN.0, rect.y + MARGIN.1, rect.w - 2.0 * MARGIN.0, sheet.prose.height);
        let times = self.times(seen, Some(&sheet.prose));
        let number = seen.at + 1;
        let cited = sheet.prose.cited();
        let runs = |wanted: usize| -> Vec<Rect> {
            let all = cited.iter().filter(|(cite, _)| *cite as usize == wanted);
            all.map(|(_, line)| Rect::new(at.x + line.x, at.y + line.y, line.w, line.h)).collect()
        };
        // The other passages of the answer, lightly.
        let broad = |number: usize| {
            let places = self.read(&seen.message).map(|read| &read.cited.places);
            places.and_then(|places| places.get(number - 1)).is_some_and(Option::is_none)
        };
        for number in sheet.found.iter().filter(|number| !broad(**number)) {
            let soft = runs(*number);
            sweep(frame, &soft, 1.0, 0.0, (MARKER.alpha(0.17), MARKER.alpha(0.0)), rect);
        }
        if let Some(before) = seen.before.filter(|before| *before != seen.at && !broad(before + 1)) {
            let left = 1.0 - progress(times.elapsed, 0, ERASE);
            sweep(frame, &runs(before + 1), left, 0.0, (MARKER.alpha(0.5), TIP_PAPER.alpha(0.6)), rect);
        }
        let done = progress(times.elapsed, times.course, times.course + times.course_length);
        let wet = wetness(times.elapsed, times.course, times.course + times.course_length);
        if !broad(number) {
            sweep(frame, &runs(number), done, wet, (MARKER.alpha(0.5), TIP_PAPER.alpha(0.6)), rect);
        } else if let Some((first, last)) = runs(number).first().zip(runs(number).last()) {
            // A whole passage has a line along it: highlighted, it would not say where to look.
            let tall = (last.y + last.h - first.y) * smooth(done);
            frame.rounded(Rect::new(at.x - 7.0, first.y, 3.0, tall), 1.5, STAMP.alpha(0.7));
        }
        // Each passage numbered in the margin.
        let started = times.elapsed >= times.course;
        let font = Font::mono(10.0).weight(FontWeight(560));
        for found in &sheet.found {
            let Some(first) = runs(*found).into_iter().next() else { continue };
            let stamp = Rect::new(at.x - 26.0, first.y + (first.h - 16.0) / 2.0, 16.0, 16.0);
            let on = *found == number && started;
            frame.rounded(stamp, 3.0, if on { STAMP } else { INK.alpha(0.08) });
            let label = found.to_string();
            let wide = frame.measure(font, &label);
            let ink = if on { Color::hex(0xffffff) } else { INK_SOFT };
            frame.text(font, (stamp.x + (16.0 - wide) / 2.0, stamp.y + 11.5), &label, ink, rect);
        }
        let focus = progress(times.elapsed, times.course, times.course + FOCUS);
        let inks = Inks { ink: INK, soft: INK_SOFT, base: INK };
        sheet.prose.draw_tinted(frame, at, room, inks, &|cite, _, own| {
            if cite as usize == number { INK } else { dim_paper(own, focus) }
        });
    }

    fn times(&self, seen: &Seen, course: Option<&Prose>) -> Times {
        let number = seen.at + 1;
        let lines = |prose: &Prose| prose.cited().iter().filter(|(cite, _)| *cite as usize == number).count();
        let answer_length = match seen.said {
            Some(0) => 0,
            said => length(said.unwrap_or(1).max(1)),
        };
        let course_length = length(course.map_or(1, lines).max(1));
        let fresh = seen.since == seen.opened;
        let glide = if fresh { OPENING } else { 0 };
        Times {
            elapsed: elapsed(seen.since, self.animations),
            answer: answer_length,
            course: (answer_length + 150).max(glide + 700),
            course_length,
        }
    }
}

/// When each part of the animation starts and ends, in milliseconds since the passage was shown.
struct Times {
    elapsed: u64,
    /// The sentence of the answer is highlighted until then.
    answer: u64,
    /// Then that of the course, from then on, that long.
    course: u64,
    course_length: u64,
}

fn elapsed(since: Instant, animations: bool) -> u64 {
    match animations {
        true => since.elapsed().as_millis() as u64,
        false => u64::MAX / 4,
    }
}

/// How long the highlighter takes to run through so many lines.
fn length(lines: usize) -> u64 {
    (LINE * lines as u64 + LINE).min(LONGEST)
}

/// From 0 before `start` to 1 after `end`.
fn progress(elapsed: u64, start: u64, end: u64) -> f32 {
    if elapsed <= start {
        return 0.0;
    }
    if end <= start || elapsed >= end {
        return 1.0;
    }
    (elapsed - start) as f32 / (end - start) as f32
}

/// How wet the tip is: all along the run, then drying.
fn wetness(elapsed: u64, start: u64, end: u64) -> f32 {
    if elapsed < start {
        0.0
    } else if elapsed < end {
        1.0
    } else {
        1.0 - progress(elapsed, end, end + DRY)
    }
}

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Slow, fast, slow.
fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Up and back down.
fn bump(t: f32) -> f32 {
    if t < 0.35 { t / 0.35 } else { 1.0 - (t - 0.35) / 0.65 }
}

fn dim(color: Color, focus: f32) -> Color {
    color.alpha(color.a * (1.0 - 0.54 * focus))
}

fn dim_paper(color: Color, focus: f32) -> Color {
    color.alpha(color.a * (1.0 - 0.58 * focus))
}

/// Runs the highlighter through `lines` up to `done`, from 0 to 1 of their whole length, its tip as
/// wet as `wet`.
fn sweep(
    frame: &mut Frame<'_>,
    lines: &[Rect],
    done: f32,
    wet: f32,
    (fill, tip): (Color, Color),
    clip: Rect,
) {
    let total: f32 = lines.iter().map(|line| line.w).sum();
    let mut reach = total * smooth(done);
    if reach <= 0.0 {
        return;
    }
    for line in lines {
        let inset = (line.h * 0.14).round();
        let band = Rect::new(line.x - 2.0, line.y + inset, 0.0, line.h - 2.0 * inset);
        let width = reach.min(line.w + 4.0);
        reach -= line.w;
        frame.rounded(Rect { w: width, ..band }, 2.0, fill);
        if reach <= 0.0 {
            if wet > 0.0 && tip.a > 0.0 {
                let head = width.min(72.0);
                let tip_band = Rect { x: band.x + width - head, w: head, ..band };
                let stops =
                    [ColorStop::new(tip.alpha(0.0), 0.0), ColorStop::new(tip.alpha(tip.a * wet), 1.0)];
                frame.fill_gradient(tip_band, 2.0, GradientShape::Linear(90.0), &stops, clip);
            }
            return;
        }
    }
}

/// How wide the panel is in a window that wide.
pub fn panel_width(window: f32) -> f32 {
    (window * 0.44).min(560.0).round()
}

/// « PDF · 3 pages ».
fn about(course: &crate::talk::Quoted) -> String {
    let kind = match course.mime.as_deref() {
        Some("application/pdf") => "PDF",
        Some(mime) if mime.starts_with("image/") => "Image",
        _ if course.document.written() => "Écrit dans QuickNote",
        _ => "Document",
    };
    match course.pages.len() {
        0 | 1 => kind.into(),
        pages => format!("{kind} · {pages} pages"),
    }
}

/// A passage of an answer in its course: its number, and the place of it the answer speaks of.
struct Ours<'q> {
    number: usize,
    quote: &'q crate::talk::Quote,
    place: Option<&'q std::ops::Range<usize>>,
}

/// The text of a course as the sheet shows it, and where each passage is in it, by number. The
/// first ones go before those that share some of their words. A long course keeps the pages around
/// its passages.
fn course_text(
    pages: &[crate::reading::Page],
    quotes: &[Ours],
) -> (String, Vec<(std::ops::Range<usize>, usize)>) {
    let total: usize = pages.iter().map(|page| page.text.len()).sum();
    let wanted: Vec<u32> = quotes.iter().filter_map(|ours| ours.quote.page).collect();
    let near = |number: u32| wanted.is_empty() || wanted.iter().any(|page| page.abs_diff(number) <= 1);
    let kept: Vec<&crate::reading::Page> =
        pages.iter().filter(|page| total <= MOST || near(page.page_number)).collect();
    let mut text = String::new();
    let mut starts = Vec::new();
    let mut last = None;
    for page in kept {
        if !text.is_empty() {
            let skipped = last.is_some_and(|last: u32| page.page_number > last + 1);
            text.push_str(if skipped { "\n\n---\n\n…\n\n---\n\n" } else { "\n\n---\n\n" });
        }
        starts.push((page.page_number, text.len(), page.text.trim_end().len()));
        text.push_str(page.text.trim_end());
        last = Some(page.page_number);
    }
    // A single page too long: the part around the passages.
    let mut runs: Vec<(std::ops::Range<usize>, usize)> = Vec::new();
    for Ours { number, quote, place } in quotes {
        if quote.text.trim().is_empty() {
            continue;
        }
        let on_page =
            starts.iter().find(|(page, ..)| Some(*page) == quote.page).and_then(|&(_, start, length)| {
                cite::locate(&text[start..start + length], &quote.text)
                    .map(|run| run.start + start..run.end + start)
            });
        let Some(run) = on_page.or_else(|| cite::locate(&text, &quote.text)) else { continue };
        let run = match place {
            Some(place) => {
                let Some(place) = cite::within(&text, &run, &quote.text, place) else { continue };
                spot::whole(&text, place)
            }
            None => run,
        };
        if runs.iter().all(|(other, _)| run.end <= other.start || run.start >= other.end) {
            runs.push((run, *number));
        }
    }
    runs.sort_by_key(|(run, _)| run.start);
    if text.len() > MOST * 3 / 2 {
        let first = runs.first().map_or(0, |(run, _)| run.start);
        let from = text[..first.saturating_sub(MOST / 4)].rfind('\n').map_or(0, |at| at + 1);
        let to = (from + MOST).min(text.len());
        let to = text[..to].rfind('\n').filter(|&at| at > from).unwrap_or(to);
        let to = (to..=text.len()).find(|&at| text.is_char_boundary(at)).unwrap_or(text.len());
        let cut: Vec<_> = runs
            .into_iter()
            .filter(|(run, _)| run.start >= from && run.end <= to)
            .map(|(run, number)| (run.start - from..run.end - from, number))
            .collect();
        return (text[from..to].to_string(), cut);
    }
    (text, runs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reading::Page;
    use crate::talk::Quote;

    fn page(number: u32, text: &str) -> Page {
        Page { page_number: number, text: text.into() }
    }

    fn whole(number: usize, quote: &Quote) -> Ours<'_> {
        Ours { number, quote, place: None }
    }

    #[test]
    fn a_course_shows_its_passages_on_their_pages() {
        let pages = [
            page(1, "Une plante verte ne mange pas."),
            page(2, "La plante absorbe du dioxyde de carbone.\nFin"),
        ];
        let quote = Quote { course: 0, page: Some(2), text: "absorbe du dioxyde de carbone.".into() };
        let lost = Quote { course: 0, page: Some(1), text: "Rien de tout cela ici".into() };
        let (text, runs) = course_text(&pages, &[whole(1, &quote), whole(2, &lost)]);
        assert_eq!(
            text,
            "Une plante verte ne mange pas.\n\n---\n\nLa plante absorbe du dioxyde de carbone.\nFin"
        );
        assert_eq!(runs.len(), 1);
        assert_eq!(&text[runs[0].0.clone()], "absorbe du dioxyde de carbone.");
        assert_eq!(runs[0].1, 1);
    }

    /// What is highlighted in a course of one page for an answer that shows places of it: for each
    /// number, its words, or nothing when it speaks of the whole page.
    fn highlighted(course: &str, says: &str) -> Vec<Option<String>> {
        let mut places = Vec::new();
        let (said, spots) = spot::settle(&spot::lift(says, &mut places), &places);
        let quote = Quote { course: 0, page: Some(1), text: course.into() };
        let document = Document { name: "Rappel.pdf".into(), ..Document::default() };
        let quoted = crate::talk::Quoted { document, mime: None, pages: vec![page(1, course)] };
        let quotes = Quotes { courses: vec![quoted], passages: vec![Some(quote.clone())] };
        let choice = crate::talk::Choice { passages: vec![Passage::default()], ..Default::default() };
        let message =
            Message { id: "m".into(), text: said, spots, choice: Some(choice), ..Message::default() };
        let mut preview = Preview::default();
        preview.quoted(&message, Ok(quotes));
        let cited = &preview.read("m").unwrap().cited;
        let words = |(at, place): (usize, &Option<std::ops::Range<usize>>)| {
            let ours = Ours { number: at + 1, quote: &quote, place: Some(place.as_ref()?) };
            let (text, runs) = course_text(&[page(1, course)], &[ours]);
            // Marked, the course still reads the same.
            assert_eq!(cite::unmarked_text(&cite::mark(&text, &runs)), text);
            Some(text[runs.first()?.0.clone()].to_string())
        };
        cited.places.iter().enumerate().map(words).collect()
    }

    /// Three sentences about one page of formulas without a stop: each shows its own place, and
    /// the one about the whole page has no number beside them.
    #[test]
    fn each_sentence_highlights_the_place_it_speaks_of() {
        let says = "**Tout est correct, sauf deux points [Rappel.pdf, p.1].**\n\n\
            * La dérivée de l'inverse est fausse [Rappel.pdf, p.1]⟪(1/V)'⟫⟪-U'/U²⟫.\n\
            * Le mot « Probabilité » est coupé en deux [Rappel.pdf, p.1]⟪P(B) = Probabi⟫⟪lité de B⟫.";
        let plain = "Rappel de première\n(U + V)' = U' + V'\n(U/V)' = (U'V - UV')/V²\n(1/V)' = -U'/U²\n\
            Probabilités totales\nP(B) = Probabi\nlité de B sachant A\nSuites arithmétiques";
        assert_eq!(
            highlighted(plain, says),
            [Some("1/V)' = -U'/U²".into()), Some("P(B) = Probabi\nlité de B".into())]
        );
        // The same page written with formulas set apart, then in a table.
        let apart = "# Rappel\n\n$$(U/V)' = \\frac{U'V - UV'}{V^2}$$\n\n$$(1/V)' = -\\frac{U'}{U^2}$$\n\n\
            P(B) = Probabi\nlité de B sachant A";
        assert_eq!(highlighted(apart, says)[0].as_deref(), Some("$$(1/V)' = -\\frac{U'}{U^2}$$"));
        let table = "| Fonction | Dérivée |\n|---|---|\n| $U/V$ | $(U'V - UV')/V^2$ |\n\
            | $(1/V)'$ | $-U'/U^2$ |\n\nP(B) = Probabi\nlité de B sachant A";
        assert_eq!(highlighted(table, says)[0].as_deref().map(str::trim), Some("$(1/V)'$ | $-U'/U^2$"));
    }

    /// « Il faut lire… » goes on about the mistake: it keeps its place, whether the AI shows none or
    /// writes its own correction, and never takes the whole page.
    #[test]
    fn what_follows_a_place_keeps_it() {
        let table = "# Second degré\n\n- Factorisée : $f(x) = a(x - x_1)(x - x_2)$\n\n# Formules d'opérations :\n\n\
            | | |\n|---|---|\n| $(UV)'$ | $U'V + UV'$ |\n\
            | $\\left(\\frac{1}{V}\\right)'$ | $-\\frac{U'}{U^2}$ [illisible] |\n\
            | $\\left(\\frac{U}{V}\\right)'$ | $\\frac{U'V - UV'}{V^2}$ |\n";
        let row = "$\\left(\\frac{1}{V}\\right)'$ | $-\\frac{U'}{U^2}$ [illisible]";
        for mark in ["", "⟪-V'/V^2 de la bonne formule⟫"] {
            let says = format!(
                "**Tes fiches ont une coquille [Rappel.pdf, p.1].**\n\n\
                La dernière formule a un $U$ au lieu d'un $V$ \
                [Rappel.pdf, p.1]⟪\\left(\\frac{{1}}{{V}}\\right)'⟫⟪-\\frac{{U'}}{{U^2}}$ [illisible]⟫. \
                Il faut lire $\\left(\\frac{{1}}{{V}}\\right)' = -\\frac{{V'}}{{V^2}}$ [Rappel.pdf, p.1]{mark}.\n\n\
                Le reste est correct [Rappel.pdf, p.1]."
            );
            let found = highlighted(table, &says);
            assert_eq!(found.len(), 1, "{found:?}");
            assert_eq!(found[0].as_deref().map(str::trim), Some(row));
        }
        // Without any precise place, the whole passage is still said to be what it rests on.
        assert_eq!(highlighted(table, "Le reste est correct [Rappel.pdf, p.1]⟪rien de tel ici⟫.").len(), 1);
    }

    /// A place the AI made up highlights nothing false, and never the whole page.
    #[test]
    fn a_place_that_is_not_there_is_not_highlighted() {
        let course = "Rappel de première\n(U/V)' = (U'V - UV')/V²\n(1/V)' = -U'/U²\n".repeat(6);
        let says = "Une phrase inventée [Rappel.pdf, p.1]⟪le théorème de Thalès⟫⟪proportionnelles⟫.";
        assert_eq!(highlighted(&course, says), [None]);
        // An answer from before, without any place: found by its words.
        let filler = "Une plante verte ne mange pas. Le soleil se couche tard en été. ".repeat(4);
        let prose = format!("{filler}La photosynthèse des feuilles fabrique du glucose. {filler}");
        let says = "La photosynthèse des feuilles fabrique du glucose [Rappel.pdf, p.1].";
        let found = highlighted(&prose, says);
        assert_eq!(found, [Some("La photosynthèse des feuilles fabrique du glucose.".into())]);
    }

    #[test]
    fn a_long_course_keeps_the_pages_around_its_passages() {
        let long = "mot ".repeat(4000);
        let pages: Vec<Page> =
            (1..=8).map(|number| page(number, &format!("Page {number}. {long}"))).collect();
        let quote = Quote { course: 0, page: Some(5), text: "Page 5. mot mot mot".into() };
        let (text, runs) = course_text(&pages, &[whole(1, &quote)]);
        assert!(text.starts_with("Page 4."), "{}", &text[..20]);
        assert!(text.contains("Page 6.") && !text.contains("Page 7.") && !text.contains("Page 3."));
        assert_eq!(&text[runs[0].0.clone()], "Page 5. mot mot mot");
    }

    #[test]
    fn the_highlighter_slows_down_at_both_ends() {
        assert_eq!(length(1), 480);
        assert_eq!(length(12), LONGEST);
        assert_eq!(progress(100, 200, 300), 0.0);
        assert_eq!(progress(250, 200, 300), 0.5);
        assert_eq!(progress(400, 200, 300), 1.0);
        assert_eq!(wetness(250, 200, 300), 1.0);
        assert_eq!(wetness(300 + DRY, 200, 300), 0.0);
        assert!(smooth(0.1) < 0.1 && smooth(0.9) > 0.9);
        // Without animations, everything is where it ends.
        assert!(elapsed(Instant::now(), false) > 100_000);
    }
}
