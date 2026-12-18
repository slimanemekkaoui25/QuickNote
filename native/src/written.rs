//! Questions answered in writing: the student writes on a sheet, the AI compares it with the course,
//! and the last word is the student's. Like the quiz it moves first, and lists in order what the
//! store has to record.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use cpui::accesskit::Role;
use cpui::{
    Color, CursorIcon, Easing, Font, FontKind, FontWeight, Frame, Key, Motion, Painter, Rect, Sizing, Ui,
};

use crate::api::{Action, Answered, Ask, Essay, Item, Judge, Mark, Session, Trouble, Worth};
use crate::controls::{self, Look, RAIL, outline, plural};
use crate::icons::Icon;
use crate::look;
use crate::results::{Line, Results};
use crate::rich::{Paragraph, Setting, lay, spoken};
use crate::session::{self, Exit, Tide, segments};
use crate::sheet::{self, Sheet};
use crate::store::{LONGEST_ANSWER, loose};
use crate::writing::essays::spelled;

/// The areas this screen paints: the question, the course, why, then each point expected.
const QUESTION: u32 = 1;
const COURSE: u32 = 2;
const REASON: u32 = 3;
const POINT: u32 = 10;

const ACTIONS: f32 = 48.0;
const PAD: f32 = 20.0;
/// The height of the title over the points.
const HEAD: f32 = 44.0;
/// The part of the course beside the points.
const SIDE: f32 = 312.0;
const COURSE_PAD: (f32, f32) = (18.0, 16.0);
/// The line of a point, its mark, and the room of what became of it.
const ROW: f32 = 40.0;
const TILE: f32 = 22.0;
const SAYS: f32 = 98.0;
/// Kept free on the left of the page, where the next question would be cut.
const SWAY: f32 = 20.0;

const SLIDE: f32 = 0.34;
const GLIDE: f32 = 0.5;
/// When the points come, after the first marks on the sheet.
const PANEL: f32 = 0.5;
/// How long the light takes to go down the sheet while the AI reads.
const READING: f32 = 1.5;
/// A second click this soon was meant for the same button.
const HASTY: f32 = 0.35;
/// How long after the last letter it is kept.
const KEPT: Duration = Duration::from_millis(900);

/// What is sent to be corrected, under numbers that are never used twice.
static TICKETS: AtomicU64 = AtomicU64::new(1);

struct Asking {
    ticket: u64,
    since: Instant,
}

/// What the question says around the sheet, laid out for this window.
struct Laid {
    made_for: (usize, bool, f32, f32, bool),
    /// Names these words to the areas that show them.
    id: u64,
    question: Paragraph,
    points: Vec<Paragraph>,
    passages: Vec<Paragraph>,
    reasons: Vec<Paragraph>,
}

pub struct Written {
    title: String,
    questions: Vec<Item>,
    /// The session as this screen has it, a moment ahead of the store.
    session: Session,
    finishing: bool,
    outbox: Vec<Action>,
    asks: Vec<Ask>,
    /// The correction nobody waits for any more.
    stopped: Option<u64>,
    /// Why a correction was not saved. Nothing more is accepted until the session is reloaded.
    trouble: Option<String>,
    results: Option<Results>,

    /// What is written on the sheet, what was sent to be kept, and since when it is not the same.
    draft: String,
    kept: String,
    changed: Option<Instant>,
    /// Why it could not be kept.
    unkept: Option<String>,
    asking: Option<Asking>,
    /// Why the AI did not correct it.
    failed: Option<String>,
    /// The point whose place in the course is shown, and since when.
    chosen: (usize, Instant),

    laid: Option<Laid>,
    sheet: Option<(f32, Sheet)>,
    /// How tall the sheet being written on is, and the whole page, as last seen.
    page: f32,
    tall: Option<f32>,
    /// Since when the question is on screen, and the side it came from.
    arrived: (Instant, f32),
    /// Since when it is corrected. `None` if it already was.
    judged: Option<Instant>,
    glide: Option<(Instant, f32)>,
    /// The sheet has to take the keyboard.
    focus: bool,
    tide: Tide,
}

/// What the person did.
enum Did {
    Correct,
    Stop,
    Pass,
    Alone,
    Rewrite,
    Next,
    Choose(usize),
    Claim,
}

impl Written {
    /// `None` when there is no question, or one that expects nothing.
    pub fn new(title: &str, session: Session) -> Option<Written> {
        let question = |id: &String| {
            let item = session.snapshot.items.iter().find(|item| item.id == *id)?;
            (!item.question.is_empty() && !item.points.is_empty()).then(|| item.clone())
        };
        let questions: Vec<Item> = session.item_order.iter().map(question).collect::<Option<_>>()?;
        if session.state.current_index >= questions.len() {
            return None;
        }
        let now = Instant::now();
        let mut written = Written {
            title: title.into(),
            questions,
            session,
            finishing: false,
            outbox: Vec::new(),
            asks: Vec::new(),
            stopped: None,
            trouble: None,
            results: None,
            draft: String::new(),
            kept: String::new(),
            changed: None,
            unkept: None,
            asking: None,
            failed: None,
            chosen: (0, now),
            laid: None,
            sheet: None,
            page: sheet::LOWEST,
            tall: None,
            arrived: (now, 1.0),
            judged: None,
            glide: None,
            focus: true,
            tide: Tide::default(),
        };
        written.take_up();
        Some(written)
    }

    /// Puts what was written for the question on screen back on the sheet.
    fn take_up(&mut self) {
        let answer = self.session.state.answers.get(&self.question().id);
        let essay = answer.and_then(|answer| answer.essay.as_ref());
        let text = essay.map(|essay| essay.text.clone()).unwrap_or_default();
        (self.kept, self.draft) = (text.clone(), text);
        self.chosen = (self.first(), Instant::now());
        self.sheet = None;
    }

    fn index(&self) -> usize {
        self.session.state.current_index
    }

    fn question(&self) -> &Item {
        &self.questions[self.index()]
    }

    fn last(&self) -> bool {
        self.index() + 1 == self.questions.len()
    }

    /// The answer on screen, once corrected.
    pub fn corrected(&self) -> Option<&Essay> {
        self.corrected_at(self.index())
    }

    fn corrected_at(&self, index: usize) -> Option<&Essay> {
        let answer = self.session.state.answers.get(&self.questions[index].id)?;
        answer.essay.as_ref().filter(|_| answer.validated)
    }

    /// The points said and those expected, over the questions corrected so far.
    pub fn points(&self) -> (usize, usize) {
        (0..self.questions.len()).fold((0, 0), |(found, total), i| {
            let points = &self.questions[i].points;
            let essay = self.corrected_at(i);
            essay.map_or((found, total), |essay| (found + essay.found(points), total + points.len()))
        })
    }

    /// The point to look at first: one that is not there.
    fn first(&self) -> usize {
        let Some(essay) = self.corrected() else { return 0 };
        self.question().points.iter().position(|point| !essay.has(&point.id)).unwrap_or(0)
    }

    fn bars(&self) -> Vec<Option<Color>> {
        let color = |i: usize| {
            let (essay, points) = (self.corrected_at(i)?, &self.questions[i].points);
            Some(if essay.found(points) == points.len() { look::GOOD } else { look::UNSURE })
        };
        (0..self.questions.len()).map(color).collect()
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    pub fn draft(&self) -> &str {
        &self.draft
    }

    /// Whether the AI is reading the answer.
    pub fn reading(&self) -> bool {
        self.asking.is_some()
    }

    pub fn failed(&self) -> Option<&str> {
        self.failed.as_deref()
    }

    pub fn finished(&self) -> bool {
        self.session.status == "completed"
    }

    fn still(&self) -> bool {
        self.finished() || self.finishing || self.trouble.is_some()
    }

    pub fn take_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.outbox)
    }

    pub fn take_asks(&mut self) -> Vec<Ask> {
        std::mem::take(&mut self.asks)
    }

    /// The correction to stop.
    pub fn take_stopped(&mut self) -> Option<u64> {
        self.stopped.take()
    }

    pub fn saved(&mut self, action: &Action, answer: Result<Session, Trouble>) {
        match (action, answer) {
            // The session is over: what it says now is the store's.
            (Action::Finish, Ok(session)) => {
                (self.session, self.finishing, self.results) = (session, false, None);
                let (found, total) = self.points();
                self.tide.pour(if found * 2 >= total { look::GOOD } else { look::UNSURE });
            }
            (Action::Write(_), Ok(_)) => self.unkept = None,
            (_, Ok(_)) => {}
            // What is written stays on the sheet, to be sent again with the next letter.
            (Action::Write(_), Err(trouble)) if self.corrected().is_none() => {
                self.kept.clear();
                self.unkept = Some(trouble.text);
            }
            (_, Err(trouble)) => {
                self.finishing = false;
                self.trouble.get_or_insert(trouble.text);
            }
        }
    }

    pub fn light(&self) -> Option<(Color, f32)> {
        self.tide.light()
    }

    /// Has what is on the sheet kept, when it is not yet.
    fn keep(&mut self) {
        self.changed = None;
        if !self.still() && self.corrected().is_none() && self.draft != self.kept {
            self.kept.clone_from(&self.draft);
            self.outbox.push(Action::Write(self.draft.clone()));
        }
    }

    /// The person goes away: what is written stays, and nobody waits for the AI.
    pub fn leave(&mut self) {
        self.keep();
        self.stop();
    }

    pub fn write(&mut self, text: &str) {
        self.draft = loose::cut(text, LONGEST_ANSWER).into();
        self.changed = Some(Instant::now());
        self.sheet = None;
    }

    fn blank(&self) -> bool {
        loose::trim(&self.draft).is_empty()
    }

    /// Whether the sheet can be corrected now.
    fn ready(&self) -> bool {
        !self.still() && self.corrected().is_none() && self.asking.is_none()
    }

    /// Has the AI compare the sheet with the course.
    pub fn correct(&mut self) {
        if !self.ready() || self.blank() {
            return;
        }
        self.keep();
        let ticket = TICKETS.fetch_add(1, Ordering::SeqCst);
        self.asks.push(Ask::Correct(ticket, Box::new(self.question().clone()), self.draft.clone()));
        self.asking = Some(Asking { ticket, since: Instant::now() });
        (self.failed, self.sheet) = (None, None);
    }

    pub fn stop(&mut self) {
        if let Some(asking) = self.asking.take() {
            (self.stopped, self.focus) = (Some(asking.ticket), true);
        }
    }

    /// What the AI found, if it is still waited for.
    pub fn heard(&mut self, ticket: u64, answer: Result<Vec<Mark>, Trouble>) {
        if self.asking.take_if(|asking| asking.ticket == ticket).is_none() {
            return;
        }
        match answer {
            Ok(marks) => self.judge(Judge::Ai, marks),
            Err(trouble) => (self.failed, self.focus) = (Some(trouble.text), true),
        }
    }

    /// Nothing to say: what was expected is shown, to be learnt.
    pub fn pass(&mut self) {
        if self.ready() {
            self.keep();
            self.judge(Judge::Nobody, Vec::new());
        }
    }

    /// The student says which points were there, with the course beside.
    pub fn alone(&mut self) {
        if self.ready() && !self.blank() {
            self.keep();
            self.judge(Judge::Student, Vec::new());
        }
    }

    fn judge(&mut self, judge: Judge, marks: Vec<Mark>) {
        // As the store keeps it: one mark for each point.
        let question = self.question();
        let mark = |point: &crate::api::Point| {
            let given = marks.iter().find(|mark| mark.point == point.id).cloned();
            given.unwrap_or(Mark { point: point.id.clone(), ..Mark::default() })
        };
        let marks: Vec<Mark> = question.points.iter().map(mark).collect();
        let essay = Essay { text: self.draft.clone(), marks, judge, ..Essay::default() };
        let (found, all, id) = (essay.found(&question.points), question.points.len(), question.id.clone());
        let correct = found == all;
        let answer = Answered { validated: true, correct, essay: Some(essay.clone()), ..Answered::default() };
        self.session.state.answers.insert(id, answer);
        self.outbox.push(Action::Correct(essay));
        (self.failed, self.unkept, self.changed, self.sheet) = (None, None, None, None);
        (self.judged, self.glide) = (Some(Instant::now()), Some((Instant::now(), f32::NAN)));
        self.chosen = (self.first(), Instant::now());
        if judge == Judge::Ai {
            self.tide.pour(match found {
                0 => look::BAD,
                _ if correct => look::GOOD,
                _ => look::UNSURE,
            });
        }
    }

    /// Counts the point shown as said, or not any more.
    pub fn claim(&mut self) {
        let at = self.chosen.0;
        if self.still() || !self.open(at) {
            return;
        }
        let question = self.question();
        let (id, all) = (question.id.clone(), question.points.clone());
        let Some(point) = all.get(at).map(|point| point.id.clone()) else { return };
        let Some(answer) = self.session.state.answers.get_mut(&id) else { return };
        let Some(essay) = &mut answer.essay else { return };
        match essay.claimed.iter().position(|claimed| *claimed == point) {
            Some(at) => drop(essay.claimed.remove(at)),
            None => essay.claimed.push(point.clone()),
        }
        answer.correct = essay.found(&all) == all.len();
        self.sheet = None;
        self.outbox.push(Action::Claim(point));
    }

    /// Whether the student has a say about that point.
    fn open(&self, at: usize) -> bool {
        self.corrected().is_some_and(|essay| {
            let right = essay.marks.get(at).is_none_or(|mark| mark.verdict == Worth::Right);
            !right && !essay.counted && essay.judge != Judge::Nobody
        })
    }

    pub fn rewrite(&mut self) {
        if self.still() || self.corrected().is_none_or(|essay| essay.counted) {
            return;
        }
        let id = self.question().id.clone();
        let essay = Essay { text: self.draft.clone(), ..Essay::default() };
        self.session.state.answers.insert(id, Answered { essay: Some(essay), ..Answered::default() });
        self.kept.clone_from(&self.draft);
        self.outbox.push(Action::Rewrite);
        (self.judged, self.glide, self.sheet, self.focus) = (None, None, None, true);
    }

    /// The next question, or the results after the last one.
    pub fn next(&mut self) {
        if self.still() || self.corrected().is_none() {
            return;
        }
        if self.last() {
            if (0..self.questions.len()).all(|i| self.corrected_at(i).is_some()) {
                self.outbox.push(Action::Finish);
                self.finishing = true;
            }
            return;
        }
        let id = self.question().id.clone();
        let answer = self.session.state.answers.get_mut(&id);
        if let Some(essay) = answer.and_then(|answer| answer.essay.as_mut()) {
            essay.counted = true;
        }
        self.outbox.push(Action::Next);
        self.session.state.current_index += 1;
        self.arrived = (Instant::now(), 1.0);
        (self.judged, self.glide, self.failed, self.tall) = (None, None, None, None);
        (self.page, self.focus) = (sheet::LOWEST, true);
        self.take_up();
    }

    fn act(&mut self, did: Did) {
        match did {
            Did::Correct => self.correct(),
            Did::Stop => self.stop(),
            Did::Pass => self.pass(),
            Did::Alone => self.alone(),
            Did::Rewrite => self.rewrite(),
            Did::Next => self.next(),
            Did::Choose(at) => self.chosen = (at, Instant::now()),
            Did::Claim => self.claim(),
        }
    }

    /// Asks for the next frame while something moves, and has the sheet kept once it rests.
    fn stir(&mut self, ui: &mut Ui<'_>, animations: bool) {
        let moving = |since: Instant, long: f32| animations && since.elapsed().as_secs_f32() < long;
        let written = sheet::length(self.question().points.len()).max(PANEL + 0.3);
        if self.tide.ebb(animations)
            || moving(self.arrived.0, SLIDE)
            || moving(self.chosen.1, 0.3)
            || self.judged.is_some_and(|since| moving(since, written))
            || (animations && self.asking.is_some())
        {
            ui.request_repaint();
        }
        if let Some(changed) = self.changed {
            match KEPT.checked_sub(changed.elapsed()) {
                Some(left) => ui.request_repaint_after(left),
                None => self.keep(),
            }
        }
    }

    fn since_judged(&self, animations: bool) -> f32 {
        self.judged.filter(|_| animations).map_or(f32::INFINITY, |since| since.elapsed().as_secs_f32())
    }

    /// Declares the whole screen, over the sea.
    pub fn show(&mut self, ui: &mut Ui<'_>, animations: bool) -> Option<Exit> {
        if self.corrected().is_some() && ui.key_pressed(Key::Enter) {
            self.next();
        }
        let sends = ui.input().command && self.corrected().is_none() && !self.blank();
        if sends && ui.take_key(Key::Enter) {
            self.correct();
        }
        self.stir(ui, animations);

        let mut exit = None;
        let whole = ui.row().fill().pl(40).pr(40.0 - RAIL).gap(controls::GAP);
        whole.justify_center().items_center().children(|ui| {
            let (found, total) = self.points();
            let tally =
                [("Points trouvés", look::GOOD, found), ("Points à revoir", look::UNSURE, total - found)];
            let leave = if self.finished() { "Retour" } else { "Quitter" };
            let place = (self.index() + 1, self.questions.len());
            if session::aside(ui, leave, &self.title, place, &tally) {
                exit = Some(Exit::Leave);
            }
            exit = exit.or(match &self.trouble {
                _ if self.finished() => self.show_results(ui),
                Some(text) => self.show_stopped(ui, text),
                None => {
                    self.show_page(ui, animations);
                    None
                }
            });
        });
        if exit.is_some() {
            self.leave();
        }
        exit
    }

    fn show_results(&mut self, ui: &mut Ui<'_>) -> Option<Exit> {
        let bars = self.bars();
        if self.results.is_none() {
            let line = |(i, item): (usize, &Item)| {
                let essay = self.corrected_at(i).cloned().unwrap_or_default();
                let (found, all) = (essay.found(&item.points), item.points.len());
                let good = found == all;
                let color = if good { look::GOOD } else { look::UNSURE };
                let mut answers = vec![("Résultat", score(found, all), color)];
                let missing = item.points.iter().filter(|point| !essay.has(&point.id));
                for (at, point) in missing.enumerate() {
                    answers.push((if at == 0 { "Il manquait" } else { "" }, point.text.clone(), look::PALE));
                }
                Line { good, color, question: item.question.clone(), answers }
            };
            let lines = self.questions.iter().enumerate().map(line).collect();
            self.results = Some(Results::new(&self.session, lines));
        }
        self.results.as_mut()?.show(ui, &bars)
    }

    fn show_stopped(&self, ui: &mut Ui<'_>, text: &str) -> Option<Exit> {
        let mut again = false;
        ui.column().w_fill().max_w(controls::COLUMN + RAIL).pr(RAIL).gap(28).children(|ui| {
            segments(ui, &self.bars(), None);
            again = session::lost(ui, text, "Recharger la question");
        });
        again.then_some(Exit::Reload)
    }

    /// Lays the question and its points out, unless they already are for this window.
    fn arrange(&mut self, ui: &Ui<'_>) {
        let low = ui.window_size().1 < 760.0;
        let (width, scale) = (controls::column_width(ui), ui.scale_factor());
        let made_for = (self.index(), self.corrected().is_some(), width, scale, low);
        if self.laid.as_ref().is_some_and(|laid| laid.made_for == made_for) {
            return;
        }
        let serif = |size, line_height| Setting { kind: look::display(), size, line_height, balance: true };
        let plain = |size, line_height| Setting { kind: FontKind::Ui, size, line_height, balance: false };
        let item = self.question();
        let setting = match item.question.chars().count() {
            0..=140 if low => serif(28.0, 37.0),
            0..=140 => serif(36.0, 46.0),
            _ if low => serif(21.0, 29.0),
            _ => serif(24.0, 34.0),
        };
        let (list, side) = widths(width);
        let (essay, count) = (self.corrected(), item.points.len());
        let passages: Vec<String> =
            item.points.iter().map(|point| shown(&point.passage, &point.quote)).collect();
        let mut texts = vec![(&*item.question, setting, width)];
        let room = list - 2.0 * 8.0 - TILE - 12.0 - SAYS;
        texts.extend(item.points.iter().map(|point| (&*point.text, plain(15.0, 22.0), room)));
        let inside = side - 2.0 * COURSE_PAD.0;
        texts.extend(passages.iter().map(|text| (&**text, plain(15.0, 25.0), inside)));
        let why = |at| essay.map_or("", |essay| reason(essay, at));
        texts.extend((0..count).map(|at| (why(at), plain(14.0, 20.0), side)));
        let mut words = lay(&texts, scale).unwrap_or_default().into_iter();
        let question = words.next().unwrap_or_default();
        let mut take = || words.by_ref().take(count).collect::<Vec<_>>();
        let (points, passages, reasons) = (take(), take(), take());
        let id = self.laid.as_ref().map_or(1, |laid| laid.id + 1);
        self.laid = Some(Laid { made_for, id, question, points, passages, reasons });
    }

    /// The question and its sheet in the middle of the window. The points open under them.
    fn show_page(&mut self, ui: &mut Ui<'_>, animations: bool) {
        self.arrange(ui);
        let room = ui.window_size().1;
        let slow = Motion::new(SLIDE).easing(Easing::CubicBezier(0.2, 0.0, 0.0, 1.0));
        let mut did = None;
        ui.key(("written", self.index()), |ui| {
            let top = self.tall.map(|tall| ((room - tall) / 2.0).max(32.0));
            let shown = top.map_or(32.0, |top| ui.animate_with("top", top, slow));
            let page = ui.scroll().w_fill().max_w(SWAY + controls::COLUMN + RAIL).h_fill();
            let page = page.ml(-SWAY).pl(SWAY).pr(RAIL);
            let (inside, page) = page.children_with_response(|ui| {
                ui.column().w_fill().pt(shown).pb(24).children(|ui| {
                    let (since, side) = self.arrived;
                    let t = if animations { since.elapsed().as_secs_f32() / SLIDE } else { 1.0 };
                    let left = (1.0 - t.min(1.0)).powi(3);
                    // Nothing before it is known how tall it is.
                    let there = if self.tall.is_some() { 1.0 - left } else { 0.0 };
                    let words = ui.column().w_fill().offset(SWAY * side * left, 0).opacity(there);
                    words.children_with_response(|ui| did = self.words(ui, animations)).1
                })
            });
            let tall = inside.rect().h;
            if tall > 0.0 && self.tall != Some(tall) {
                self.tall = Some(tall);
                ui.request_repaint();
            }
            self.scroll(ui, &page, (room, tall), animations);
        });
        if let Some(did) = did {
            self.act(did);
            ui.request_repaint();
        }
    }

    /// Brings the points in view, then lets the arrows move the page.
    fn scroll(&mut self, ui: &mut Ui<'_>, page: &cpui::Response, (room, tall): (f32, f32), animations: bool) {
        let offset = ui.scroll_offset(page);
        if let Some((since, from)) = &mut self.glide {
            if from.is_nan() {
                *from = offset;
            }
            let width = controls::column_width(ui);
            let panel = self.laid.as_ref().map_or(0.0, |laid| panel_height(laid, width));
            // The button that goes on stays over them.
            let most = (32.0 + tall - panel - PAD - ACTIONS - 24.0).max(0.0);
            let to = (32.0 + tall + 24.0 - room).clamp(0.0, most);
            let t = since.elapsed().as_secs_f32() / GLIDE;
            let left = if animations { (1.0 - t.min(1.0)).powi(3) } else { 0.0 };
            ui.set_scroll_offset(page, to + (*from - to) * left);
            if t >= 1.0 || ui.input().scroll != 0.0 {
                self.glide = None;
            }
            ui.request_repaint();
        }
        if self.corrected().is_some() {
            for (key, step) in [(Key::Up, -48.0), (Key::Down, 48.0)] {
                if ui.key_pressed(key) {
                    ui.set_scroll_offset(page, offset + step);
                }
            }
        }
    }

    fn words(&mut self, ui: &mut Ui<'_>, animations: bool) -> Option<Did> {
        segments(ui, &self.bars(), (!self.finishing).then_some(self.index()));
        let laid = self.laid.as_ref()?;
        let (id, height, low) = (laid.id, laid.question.height, laid.made_for.4);
        ui.column().w_fill().pt(if low { 22 } else { 32 }).children(|ui| {
            let label = format!("Question {} : {}", self.index() + 1, spoken(&self.question().question));
            let words = ui.custom_area(QUESTION, Sizing::FILL, height);
            words.revision(id).aria_role(Role::Heading).aria_label(label).pointer_events_none();
        });
        let mut did = None;
        ui.column().w_fill().pt(if low { 18 } else { 24 }).children(|ui| {
            match self.corrected().is_none() && self.asking.is_none() {
                true => self.writing(ui, low),
                false => did = self.copy(ui, animations),
            }
        });
        ui.column().w_fill().pt(20).children(|ui| did = did.take().or(self.actions(ui)));
        if self.corrected().is_some() {
            ui.column().w_fill().pt(PAD).children(|ui| did = did.take().or(self.verdict(ui, animations)));
        }
        did
    }

    /// The sheet to write on.
    fn writing(&mut self, ui: &mut Ui<'_>, low: bool) {
        // The letters of a text area are in the middle of their line.
        let top = sheet::FIRST - 1.5;
        let around = ui.column().w_fill().min_h(sheet::LOWEST).pt(top).pb(14);
        let mut pressed = false;
        let (text, whole) = around.pl(sheet::LEFT).pr(sheet::RIGHT).children_with_response(|ui| {
            ui.column().absolute().left(0).right(0).top(0).h(self.page).children(|ui| {
                let paper = ui.canvas(Sizing::FILL, self.page).paint(|p| sheet::paper(p, -1.0, None));
                pressed = paper.clicked();
                if paper.hovered() {
                    ui.set_cursor(CursorIcon::Text);
                }
            });
            let mut paper = ui.theme().with_font_size(sheet::SIZE);
            (paper.foreground, paper.muted_foreground) = (look::INK, sheet::HINT);
            (paper.accent, paper.selection) = (look::INK, Color::hex(0xe8c374).alpha(0.6));
            ui.with_theme(paper, |ui| {
                let text = ui.textarea(&mut self.draft).multiline(4).max_rows(if low { 6 } else { 10 });
                let text = text.unframed().placeholder("Réponds avec tes mots, sans regarder le cours");
                text.max_length(LONGEST_ANSWER).aria_label("Ta réponse").w_fill().response()
            })
        });
        self.page = whole.rect().h.max(sheet::LOWEST);
        if text.changed() {
            let draft = std::mem::take(&mut self.draft);
            self.write(&draft);
            ui.request_repaint();
        }
        if std::mem::take(&mut self.focus) || pressed {
            ui.focus(&text);
            let end = self.draft.len();
            ui.select_text(&text, end..end);
            ui.request_repaint();
        }
    }

    /// The sheet while it is read, then with its correction.
    fn copy(&mut self, ui: &mut Ui<'_>, animations: bool) -> Option<Did> {
        let width = controls::column_width(ui);
        if self.sheet.as_ref().is_none_or(|(made_for, _)| *made_for != width) {
            // A sheet the AI did not read stays as it is.
            let essay = self.corrected().filter(|essay| essay.judge == Judge::Ai);
            let (marks, claimed): (&[Mark], &[String]) =
                essay.map_or((&[], &[]), |essay| (&essay.marks, &essay.claimed));
            self.sheet = Some((width, Sheet::lay(ui, &self.draft, marks, claimed, width)));
        }
        let (_, sheet) = self.sheet.as_ref()?;
        let since = match self.corrected() {
            Some(essay) if essay.judge == Judge::Ai => self.since_judged(animations),
            _ => -1.0,
        };
        let reading = self.asking.as_ref().filter(|_| animations);
        let reading = reading.map(|asking| (asking.since.elapsed().as_secs_f32() / READING).fract());
        let passed = self.blank() && self.asking.is_none();
        let empty = "Tu as passé cette question";
        let label = if passed { empty.into() } else { format!("Ta réponse : {}", self.draft) };
        let chosen = self.corrected().map(|_| self.chosen.0);
        let canvas = ui.canvas(Sizing::FILL, sheet.height(since)).aria_role(Role::Document);
        let paper = canvas.aria_label(label).paint(|p| {
            sheet::paper(p, since, reading);
            if passed {
                p.text(Font::ui(sheet::SIZE), (sheet::LEFT, sheet::FIRST), empty, sheet::HINT);
            }
            sheet.paint(p, since, chosen);
        });
        let (x, y) = ui.pointer().filter(|_| paper.hovered())?;
        let mark = sheet.mark_at((x - paper.rect().x, y - paper.rect().y), since)?;
        ui.set_cursor(CursorIcon::Pointer);
        paper.clicked().then_some(Did::Choose(mark))
    }

    fn actions(&self, ui: &mut Ui<'_>) -> Option<Did> {
        let mut did = None;
        let blank = self.blank();
        let says = |ui: &mut Ui<'_>, text: &str, color: Color| {
            ui.column().w_fill().children(|ui| {
                ui.text(text).text_color(color).text_size(14).line_height(20).line_clamp(2);
            });
        };
        let outlined =
            |ui: &mut Ui<'_>, label: &str| controls::press(ui, label, None, Look::Outlined).clicked();
        ui.row().w_fill().h(ACTIONS).gap(20).items_center().children(|ui| {
            if let Some(asking) = &self.asking {
                says(ui, "L'IA compare ta réponse à ton cours", look::PALE);
                let hasty = asking.since.elapsed().as_secs_f32() < HASTY;
                did = (outlined(ui, "Arrêter") && !hasty).then_some(Did::Stop);
            } else if let Some(essay) = self.corrected() {
                let hasty = self.judged.is_some_and(|since| since.elapsed().as_secs_f32() < HASTY);
                let label = if essay.judge == Judge::Nobody { "Essayer quand même" } else { "Réécrire" };
                if !essay.counted && outlined(ui, label) {
                    did = Some(Did::Rewrite);
                }
                ui.spacer();
                let label = if self.last() { "Voir mes résultats" } else { "Question suivante" };
                if controls::go(ui, label, Some(Icon::ArrowRight), !self.finishing) {
                    did = Some(Did::Next);
                }
                did = did.take().filter(|_| !hasty);
            } else if let Some(failed) = &self.failed {
                says(ui, &format!("{} Ta réponse est gardée.", sentence(failed)), look::UNSURE);
                if !blank && outlined(ui, "Me corriger avec le cours") {
                    did = Some(Did::Alone);
                }
                if controls::go(ui, "Réessayer", None, !blank) {
                    did = Some(Did::Correct);
                }
            } else {
                if outlined(ui, "Je ne sais pas") {
                    did = Some(Did::Pass);
                }
                let left = LONGEST_ANSWER.saturating_sub(self.draft.encode_utf16().count());
                match &self.unkept {
                    Some(text) => {
                        let text = format!("Ta réponse n'est pas encore enregistrée. {text}");
                        says(ui, &text, look::UNSURE);
                    }
                    None if blank => says(ui, "Deux ou trois phrases suffisent", look::SOFT),
                    None if left == 0 => says(ui, "Ta copie est pleine", look::SOFT),
                    None if left < 200 => {
                        says(ui, &format!("Encore {left} caractère{} au plus", plural(left)), look::SOFT);
                    }
                    None => ui.spacer(),
                }
                if controls::go(ui, "Corriger", None, !blank) {
                    did = Some(Did::Correct);
                }
            }
        });
        did
    }

    /// The points expected, and where the course says the one chosen.
    fn verdict(&self, ui: &mut Ui<'_>, animations: bool) -> Option<Did> {
        let (laid, essay) = (self.laid.as_ref()?, self.corrected()?);
        let item = self.question();
        let (found, all) = (essay.found(&item.points), item.points.len());
        let (tone, title) = match essay.judge {
            Judge::Nobody => (look::PALE, "Voilà ce qu'il fallait dire".into()),
            Judge::Student if found == 0 => (look::PALE, "Qu'est-ce que tu avais dit ?".into()),
            _ if found == all => (look::GOOD, score(found, all)),
            _ if found > 0 => (look::UNSURE, score(found, all)),
            _ => (look::BAD, score(found, all)),
        };
        let wait = if essay.judge == Judge::Ai { PANEL } else { 0.0 };
        let t = ((self.since_judged(animations) - wait) / 0.28).clamp(0.0, 1.0);
        let width = controls::column_width(ui);
        let (list, side) = widths(width);
        let fill = look::VOID.mix(tone, 0.14).alpha(0.72);
        let panel = ui.column().w_fill().h(panel_height(laid, width)).p(PAD).rounded(12).bg(fill);
        let panel = panel.border(1, tone.alpha(0.5)).opacity(t).offset(0, 10.0 * (1.0 - t).powi(3));
        let (mut chosen, mut claimed) = (None, false);
        let mut points = |ui: &mut Ui<'_>| {
            ui.column().w(list).children(|ui| {
                ui.row().w_fill().h(HEAD).pl(8).items_center().children(|ui| {
                    let title = ui.text(&title).font(look::display()).aria_role(Role::Heading);
                    title.text_size(24).line_height(32);
                });
                for at in 0..all {
                    if self.point(ui, laid, essay, at) {
                        chosen = Some(Did::Choose(at));
                    }
                }
            });
        };
        let mut course = |ui: &mut Ui<'_>| {
            ui.column().w(side).children(|ui| claimed = self.course(ui, laid, essay, animations));
        };
        panel.children(|ui| {
            if list == side {
                points(ui);
                ui.column().w_fill().pt(PAD).children(&mut course);
            } else {
                ui.row().w_fill().items_start().children(|ui| {
                    points(ui);
                    ui.spacer();
                    course(ui);
                });
            }
        });
        chosen.or(claimed.then_some(Did::Claim))
    }

    /// A point expected, and what became of it. Returns whether it is chosen.
    fn point(&self, ui: &mut Ui<'_>, laid: &Laid, essay: &Essay, at: usize) -> bool {
        let (Some(words), Some(point)) = (laid.points.get(at), self.question().points.get(at)) else {
            return false;
        };
        let (color, says, icon) = says(essay, at);
        let (height, chosen) = (row_height(words), self.chosen.0 == at);
        let label = match says {
            "" => spoken(&point.text),
            says => format!("{} : {says}", spoken(&point.text)),
        };
        let mut row = None;
        ui.column().w_fill().h(height).children(|ui| {
            let canvas = ui.canvas(Sizing::FILL, height).focusable().rounded(8).aria_role(Role::Button);
            let canvas = canvas.aria_label(label).aria_description(if chosen { "Choisi" } else { "" });
            row = Some(canvas.paint(|p| draw_point(p, chosen, color, says, icon)));
            let text = ui.column().absolute().left(8.0 + TILE + 12.0).right(8.0 + SAYS);
            text.top((height - words.height) / 2.0).h(words.height).children(|ui| {
                let words = ui.custom_area(POINT + at as u32, Sizing::FILL, words.height);
                words.revision(laid.id).pointer_events_none();
            });
        });
        let row = row.expect("declared above");
        controls::feel(ui, &row);
        row.clicked()
    }

    /// Where the course says the point chosen, and why. Returns whether the student counts it.
    fn course(&self, ui: &mut Ui<'_>, laid: &Laid, essay: &Essay, animations: bool) -> bool {
        let (item, at) = (self.question(), self.chosen.0);
        let (Some(passage), Some(why)) = (laid.passages.get(at), laid.reasons.get(at)) else { return false };
        let Some(point) = item.points.get(at) else { return false };
        let course = item.source_refs.first().map_or("Ton cours", String::as_str);
        let from = match point.page {
            Some(page) => format!("{course}, page {page}"),
            None => course.to_string(),
        };
        ui.text(from).muted().text_size(13).line_height(18).line_clamp(1);
        ui.column().w_fill().pt(12).children(|ui| {
            let t = if animations { (self.chosen.1.elapsed().as_secs_f32() / 0.3).min(1.0) } else { 1.0 };
            let sheet = ui.custom_area(COURSE, Sizing::FILL, passage.height + 2.0 * COURSE_PAD.1);
            let sheet = sheet.revision((laid.id << 32) ^ ((at as u64) << 16) ^ (t * 255.0) as u64);
            sheet.aria_role(Role::Paragraph).aria_label(spoken(&point.passage)).pointer_events_none();
        });
        let claimed = essay.claimed.contains(&point.id);
        let mut clicked = false;
        ui.column().w_fill().pt(12).gap(12).children(|ui| {
            if claimed && essay.judge == Judge::Ai {
                let text = ui.text("Tu as compté ce point toi-même.").text_color(look::PALE);
                text.text_size(14).line_height(20);
            } else {
                let words = ui.custom_area(REASON, Sizing::FILL, why.height);
                let words = words.revision((laid.id << 8) ^ at as u64).aria_role(Role::Paragraph);
                words.aria_label(spoken(reason(essay, at))).pointer_events_none();
            }
            if self.open(at) {
                let label = if claimed { "Annuler" } else { "Je l'avais dit, compter ce point" };
                clicked = controls::link(ui, label);
            }
        });
        clicked
    }

    pub fn paint(&mut self, tag: u32, frame: &mut Frame<'_>, rect: Rect, animations: bool) {
        if let Some(results) = &self.results
            && self.finished()
        {
            return results.paint(tag, frame, rect);
        }
        let clip = frame.bounds();
        let Some(laid) = &self.laid else { return };
        match tag {
            QUESTION => laid.question.draw(frame, (rect.x, rect.y), look::CREAM, clip),
            REASON => {
                if let Some(words) = laid.reasons.get(self.chosen.0) {
                    words.draw(frame, (rect.x, rect.y), look::PALE, clip);
                }
            }
            COURSE => {
                let Some(words) = laid.passages.get(self.chosen.0) else { return };
                frame.rounded(rect, 5.0, sheet::PAPER);
                let at = (rect.x + COURSE_PAD.0, rect.y + COURSE_PAD.1);
                let cited = words.cited();
                let t = if animations { (self.chosen.1.elapsed().as_secs_f32() / 0.3).min(1.0) } else { 1.0 };
                let mut reach = t * cited.iter().map(|(_, line)| line.w).sum::<f32>();
                for (_, line) in cited {
                    let wide = line.w.min(reach);
                    reach -= wide;
                    if wide > 0.0 {
                        let band =
                            Rect::new(at.0 + line.x - 2.0, at.1 + line.y + 2.0, wide + 4.0, line.h - 4.0);
                        frame.rounded(band, 2.0, Color::hex(0xe8c374));
                    }
                }
                let ink = |cite: u8, _| if cite > 0 { look::INK } else { look::INK.alpha(0.6) };
                words.draw_tinted(frame, at, &ink, clip);
            }
            _ => {
                let point = tag.checked_sub(POINT).and_then(|at| laid.points.get(at as usize));
                if let Some(words) = point {
                    words.draw(frame, (rect.x, rect.y), look::CREAM, clip);
                }
            }
        }
    }
}

/// What the correction says of a point: its colour, its words, and the mark before it.
fn says(essay: &Essay, at: usize) -> (Color, &'static str, Option<Icon>) {
    let Some(mark) = essay.marks.get(at) else { return (look::SOFT, "", None) };
    let claimed = essay.claimed.contains(&mark.point);
    match (essay.judge, mark.verdict) {
        (Judge::Student, _) if claimed => (look::GOOD, "Je l'avais dit", Some(Icon::Yes)),
        (Judge::Student, _) => (look::SOFT, "", None),
        (Judge::Nobody, _) => (look::UNSURE, "À apprendre", None),
        _ if claimed => (look::GOOD, "Compté par toi", Some(Icon::Yes)),
        (_, Worth::Right) => (look::GOOD, "Juste", Some(Icon::Yes)),
        (_, Worth::Unsure) => (look::UNSURE, "À préciser", Some(Icon::Minus)),
        (_, Worth::Wrong) => (look::BAD, "Faux", Some(Icon::No)),
        (_, Worth::Missed) => (look::UNSURE, "Oublié", None),
    }
}

/// Why, in a sentence.
fn reason(essay: &Essay, at: usize) -> &str {
    match (essay.judge, essay.marks.get(at)) {
        (Judge::Student, _) => "Compare avec ta copie.",
        (Judge::Nobody, _) => "Cette question reviendra plus tard.",
        (Judge::Ai, Some(mark)) if mark.reason.is_empty() && mark.verdict == Worth::Missed => {
            "Ta réponse n'en parle pas."
        }
        (Judge::Ai, Some(mark)) if mark.reason.is_empty() && mark.verdict == Worth::Right => {
            "C'est bien ce que dit ton cours."
        }
        (Judge::Ai, mark) => mark.map_or("", |mark| &mark.reason),
    }
}

/// How wide the points and the course beside them are. In a narrow window, one is under the other.
fn widths(width: f32) -> (f32, f32) {
    let room = width - 2.0 * PAD;
    if width < 700.0 { (room, room) } else { (room - SIDE - 20.0, SIDE) }
}

fn row_height(words: &Paragraph) -> f32 {
    (words.height + 14.0).max(ROW).ceil()
}

/// The same for every point, so that choosing another one moves nothing.
fn panel_height(laid: &Laid, width: f32) -> f32 {
    let list = HEAD + laid.points.iter().map(row_height).sum::<f32>();
    let course = |(passage, why): (&Paragraph, &Paragraph)| {
        18.0 + 12.0 + passage.height + 2.0 * COURSE_PAD.1 + 12.0 + why.height.max(20.0) + 12.0 + 22.0
    };
    let side = laid.passages.iter().zip(&laid.reasons).map(course).fold(0.0, f32::max);
    let (one, other) = widths(width);
    2.0 * PAD + if one == other { list + PAD + side } else { list.max(side) }
}

/// « 2 points sur 5 »
pub fn score(found: usize, all: usize) -> String {
    format!("{found} point{} sur {all}", plural(found))
}

/// What the AI's failure says, ended like a sentence.
fn sentence(text: &str) -> String {
    let text = text.trim();
    if text.ends_with(['.', '!', '?', '…']) { text.into() } else { format!("{text}.") }
}

/// The passage of the course without what lays it out, what proves the point marked in it.
fn shown(passage: &str, quote: &str) -> String {
    let bare = |line: &str| line.trim_start_matches(['#', '>', ' ']).trim_end().to_string();
    let lines: Vec<String> = passage.lines().map(bare).filter(|line| !line.is_empty()).collect();
    let passage = lines.join("\n");
    let quoted: Vec<_> = spelled(&passage, quote).map(|run| (run, 1)).into_iter().collect();
    crate::cite::mark(&passage, &quoted)
}

/// The line of a point, without its words.
fn draw_point(p: &mut Painter<'_>, chosen: bool, color: Color, says: &str, icon: Option<Icon>) {
    let (w, h) = p.size();
    let state = p.response();
    let fill = match (chosen, state.pressed(), state.hovered()) {
        (true, ..) => 0.1,
        (_, true, _) => 0.13,
        (_, _, true) => 0.06,
        _ => 0.0,
    };
    p.rounded(Rect::new(0.0, 0.0, w, h), 8.0, look::CREAM.alpha(fill));
    let tile = Rect::new(8.0, (h - TILE) / 2.0, TILE, TILE);
    match icon {
        Some(icon) => {
            p.rounded(tile, 6.0, color);
            if icon == Icon::Minus {
                // The icon of that name is in a circle.
                return p.rounded(
                    Rect::new(tile.x + 6.0, tile.y + 10.0, 10.0, 2.0),
                    1.0,
                    Color::hex(0x111111),
                );
            }
            icon.paint(p, Rect::new(tile.x + 4.0, tile.y + 4.0, 14.0, 14.0), Color::hex(0x111111));
        }
        None => outline(p, tile, 6.0, color),
    }
    let font = Font::ui(13.0).weight(FontWeight(500));
    p.text(font, (w - 8.0 - p.measure(font, says), h / 2.0 - 9.0), says, color);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Point, Snapshot, State};

    fn session(order: &[&str]) -> Session {
        let point = |id: &str| Point { id: id.into(), text: id.to_uppercase(), ..Point::default() };
        let item = |id: &&str| Item {
            id: id.to_string(),
            question: "Pourquoi ?".into(),
            points: ["p1", "p2"].map(point).into(),
            ..Item::default()
        };
        Session {
            id: "s".into(),
            kind: "written".into(),
            status: "active".into(),
            item_order: order.iter().map(|id| id.to_string()).collect(),
            snapshot: Snapshot { items: order.iter().map(item).collect() },
            state: State::default(),
            ..Session::default()
        }
    }

    fn right(point: &str) -> Mark {
        Mark { point: point.into(), verdict: Worth::Right, ..Mark::default() }
    }

    fn ticket(written: &mut Written) -> u64 {
        let asks = written.take_asks();
        let [Ask::Correct(ticket, item, text)] = &asks[..] else { panic!("one correction") };
        assert_eq!((&item.question[..], &text[..]), ("Pourquoi ?", written.draft()));
        *ticket
    }

    #[test]
    fn an_answer_is_kept_corrected_and_discussed() {
        let mut written = Written::new("", session(&["w1", "w2"])).unwrap();
        written.correct();
        written.next();
        assert!(written.take_actions().is_empty() && written.take_asks().is_empty(), "nothing is written");
        written.write("Parce que.");
        written.correct();
        written.correct();
        assert_eq!(written.take_actions(), [Action::Write("Parce que.".into())], "kept before it is read");
        let asked = ticket(&mut written);
        written.heard(asked + 1000, Ok(vec![right("p1"), right("p2")]));
        assert!(written.corrected().is_none(), "that is the correction of something else");
        written.heard(asked, Ok(vec![right("p1")]));
        assert_eq!((written.points(), written.chosen.0), ((1, 2), 1), "what is missing is shown first");
        written.claim();
        assert_eq!(written.points(), (2, 2));
        written.claim();
        written.act(Did::Choose(0));
        written.claim();
        assert_eq!(written.points(), (1, 2), "a point already right has nothing to claim");
        written.next();
        let actions = written.take_actions();
        assert!(
            matches!(&actions[..], [Action::Correct(essay), Action::Claim(_), Action::Claim(_), Action::Next]
            if essay.text == "Parce que." && essay.marks.len() == 2)
        );
        assert_eq!((written.index(), written.draft()), (1, ""));
        written.pass();
        written.next();
        assert!(matches!(&written.take_actions()[..], [Action::Correct(essay), Action::Finish]
            if essay.judge == Judge::Nobody));
        written.write("Trop tard.");
        written.leave();
        assert!(written.take_actions().is_empty());
    }

    #[test]
    fn a_correction_that_does_not_come_loses_nothing() {
        let mut written = Written::new("", session(&["w1"])).unwrap();
        written.write("Parce que.");
        written.correct();
        let first = ticket(&mut written);
        written.stop();
        assert_eq!(written.take_stopped(), Some(first));
        written.heard(first, Ok(vec![right("p1")]));
        assert!(written.corrected().is_none(), "nobody waits for it");
        written.correct();
        let second = ticket(&mut written);
        let trouble = Trouble { code: String::new(), text: "Panne".into() };
        written.heard(second, Err(trouble.clone()));
        assert_eq!((written.failed(), written.draft()), (Some("Panne"), "Parce que."));
        written.alone();
        assert_eq!(written.points(), (0, 2));
        written.claim();
        assert_eq!(written.points(), (1, 2));
        written.rewrite();
        assert_eq!((written.draft(), written.corrected()), ("Parce que.", None));

        // Not kept: it is sent again, and nothing is taken away.
        written.take_actions();
        written.write("Parce que oui.");
        written.keep();
        let action = written.take_actions().remove(0);
        written.saved(&action, Err(trouble));
        written.keep();
        assert_eq!(written.take_actions(), [action]);
        assert!(written.trouble.is_none());
    }

    #[test]
    fn only_complete_questions_open() {
        assert!(Written::new("", session(&[])).is_none());
        let mut lame = session(&["w1"]);
        lame.snapshot.items[0].points.clear();
        assert!(Written::new("", lame).is_none(), "nothing to find in its answer");
    }

    #[test]
    fn the_passage_is_shown_without_its_marks() {
        let text = shown("## La feuille\n\nElle respire **la nuit**.", "Elle respire");
        assert!(text.starts_with("La feuille\n"), "{text}");
        assert_eq!(shown("Elle respire.", "autre chose"), "Elle respire.");
    }
}
