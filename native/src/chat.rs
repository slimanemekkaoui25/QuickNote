//! « Chat »: the conversations, the one that goes on, and the answer being written.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use cpui::accesskit::Role;
use cpui::{CursorIcon, Font, FontKind, FontWeight, Frame, Key, Rect, Side, Sizing, Ui};

use crate::api::{Ask, Document, Trouble};
use crate::blur;
use crate::cite;
use crate::controls::{self, ENTRY, Look, MARGIN, RAIL, STEP, plural};
use crate::deck::display_name;
use crate::icons::Icon;
use crate::look;
use crate::preview::{self, Preview, Wish};
use crate::prose::{self, Prose};
use crate::rich::{Paragraph, Press, Setting, spoken};
use crate::sources::Picker;
use crate::talk::{
    self, Choice, Discovery, Failure, LONGEST, Message, Sources, Speech, Talk, Tool, Turn, Usage, Word,
};

/// The widest a text gets, to be read without losing the line.
const MEASURE: f32 = 800.0;
/// The same list whatever there is in it: one more conversation moves nothing.
const LISTED: f32 = 9.0 * (ENTRY + STEP);
/// The list of conversations: narrower than elsewhere, the conversation needs the room.
const ASIDE: f32 = 220.0;
/// Between that list and the conversation.
const APART: f32 = 48.0;
/// The conversation, wider than a page of text elsewhere.
const WIDE: f32 = 920.0;
/// After that long, the time an answer takes is said.
const SLOW: Duration = Duration::from_secs(4);

/// Where the chat leads.
#[derive(Debug, Clone, PartialEq)]
pub enum Errand {
    Deck(Document),
    /// A document to be read, from a page of it.
    Read(Document, Option<u32>),
    /// The settings of the AI.
    Mind,
}

#[derive(Debug, Clone, PartialEq)]
enum State {
    Going,
    /// Kept by the server: the conversation is being read again.
    Done(Box<Message>),
    Failed(Failure),
}

/// A message sent from this window, until the conversation is read with its answer in it.
struct Live {
    id: u64,
    speech: Speech,
    /// The message as the server keeps it, on one line: the thread must not move once it is kept.
    asked: String,
    /// Opens what is made as soon as it is there.
    play: bool,
    since: Instant,
    phase: String,
    words: String,
    choice: Option<Choice>,
    state: State,
}

/// A text laid out, kept for as long as it is the same.
struct Sheet {
    text: String,
    asked: bool,
    /// The message it is, once kept.
    id: Option<String>,
    width: f32,
    /// Another number each time it is laid out again.
    made: u64,
    words: Words,
}

enum Words {
    Asked(Paragraph),
    Answer(Prose),
}

impl Sheet {
    fn height(&self) -> f32 {
        match &self.words {
            Words::Asked(words) => words.height,
            Words::Answer(prose) => prose.height,
        }
    }
}

#[derive(Default)]
pub struct Chat {
    talk: Option<Talk>,
    trouble: Option<String>,
    /// The last time the conversations were asked for, and whether something was done to them.
    serial: u64,
    turning: bool,
    /// What is being written to QuickNote.
    pub draft: String,
    live: Option<Live>,
    /// The sources chosen since the conversation was opened. The server only knows them once a
    /// message was sent.
    chosen: Option<Sources>,
    pub picker: Picker,
    /// How many messages were sent from this window.
    said: u64,
    hushed: Option<u64>,
    /// What cannot wait for the next frame to be said.
    notice: Option<String>,
    /// Answers being kept among the documents.
    keeping: HashSet<String>,
    /// Whose sources, or whose failure, are shown whole.
    unfolded: HashSet<String>,
    doomed: Option<Turn>,
    /// What was asked for that could be played at once.
    study: Option<(String, Tool)>,
    errand: Option<Errand>,
    writing: bool,
    /// What comes next is written: the keyboard goes back there.
    back: bool,

    press: Option<(Press, f32)>,
    /// A passage chosen in an answer.
    selection: crate::selection::Selection,
    sheets: Vec<Sheet>,
    made: u64,
    /// Where the conversation starts, once something was said in it: centred before that.
    pinned: Option<f32>,
    /// Another number for each conversation opened: it is shown from its end.
    view: u64,
    /// A message was just sent: it is brought in view.
    follow: bool,
    asks: Vec<Ask>,
    /// The course beside an answer.
    preview: Preview,
}

impl Chat {
    pub fn refresh(&mut self) {
        self.turn(Turn::Read);
    }

    /// Other files are here now. What was sent before is not waited for.
    pub fn reset(&mut self) {
        let live = self.live.take().filter(|live| live.state == State::Going);
        *self = Chat {
            said: self.said,
            serial: self.serial,
            view: self.view + 1,
            hushed: live.map(|live| live.id),
            ..Chat::default()
        };
    }

    pub fn take_asks(&mut self) -> Vec<Ask> {
        let mut asks = std::mem::take(&mut self.asks);
        asks.extend(self.picker.take_asks());
        asks.extend(self.preview.take_asks());
        asks
    }

    /// The message whose answer is not wanted any more.
    pub fn take_hushed(&mut self) -> Option<u64> {
        self.hushed.take()
    }

    pub fn preview(&self) -> &Preview {
        &self.preview
    }

    pub fn talk(&self) -> Option<&Talk> {
        self.talk.as_ref()
    }

    pub fn trouble(&self) -> Option<&str> {
        self.trouble.as_deref()
    }

    /// Whether an answer is on its way.
    pub fn answering(&self) -> bool {
        self.live.as_ref().is_some_and(|live| live.state == State::Going)
    }

    /// What was written so far of the answer on its way.
    pub fn written(&self) -> &str {
        self.live.as_ref().map_or("", |live| &live.words)
    }

    pub fn failure(&self) -> Option<&Failure> {
        match &self.live.as_ref()?.state {
            State::Failed(failure) => Some(failure),
            _ => None,
        }
    }

    /// Whether the conversations can change: the server puts an answer in the one that is open
    /// when it ends.
    fn free(&self) -> bool {
        !self.answering() && !self.turning
    }

    fn turn(&mut self, turn: Turn) {
        self.serial += 1;
        self.turning |= turn != Turn::Read;
        self.trouble = None;
        self.asks.push(Ask::Talk(self.serial, turn));
    }

    pub fn read(&mut self, serial: u64, answer: Result<Talk, Trouble>) {
        if serial != self.serial {
            return;
        }
        let turned = std::mem::take(&mut self.turning);
        self.back |= turned;
        match answer {
            Ok(talk) => {
                let done = matches!(&self.live, Some(Live { state: State::Done(_), .. }));
                let same = self.talk.as_ref().is_some_and(|before| before.id == talk.id);
                if !same {
                    self.preview.close();
                }
                if done {
                    self.live = None;
                } else if turned || !same {
                    // Not while something is on screen under it, as when a message just failed.
                    if turned || self.live.is_none() {
                        (self.pinned, self.live, self.chosen) = (None, None, None);
                        self.view += 1;
                    }
                }
                self.talk = Some(talk);
            }
            Err(trouble) if self.talk.is_none() => self.trouble = Some(trouble.text),
            Err(trouble) => self.notice = Some(trouble.text),
        }
    }

    /// The passages an answer rests on, read from their courses.
    pub fn quoted(&mut self, message: &str, answer: Result<talk::Quotes, Trouble>) {
        let messages = self.talk.iter().flat_map(|talk| &talk.messages);
        if let Some(message) = messages.into_iter().find(|kept| kept.id == message) {
            self.preview.quoted(message, answer);
        }
    }

    /// Sends a message. Nothing happens while another one is being answered.
    pub fn say(&mut self, speech: Speech, play: bool) {
        if !self.free() || speech.message.trim().is_empty() {
            return;
        }
        if speech.fresh {
            self.talk.get_or_insert_default().messages.clear();
            (self.pinned, self.view) = (None, self.view + 1);
        }
        self.said += 1;
        self.back = true;
        self.follow = true;
        self.asks.push(Ask::Say(self.said, Box::new(speech.clone())));
        self.live = Some(Live {
            id: self.said,
            asked: speech.message.split_whitespace().collect::<Vec<_>>().join(" "),
            speech,
            play,
            since: Instant::now(),
            phase: String::new(),
            words: String::new(),
            choice: None,
            state: State::Going,
        });
    }

    fn speech(&self, message: &str) -> Speech {
        let sources = self.sources();
        Speech { message: message.trim().into(), sources, ..Speech::default() }
    }

    fn sources(&self) -> Sources {
        let known = || self.talk.as_ref().map(|talk| talk.sources.clone()).unwrap_or_default();
        self.chosen.clone().unwrap_or_else(known)
    }

    /// Sends what was written, unless it asks for what can be played: then it is asked how.
    pub fn send(&mut self, ui: &mut Ui<'_>) {
        let text = self.draft.trim().to_string();
        if !self.free() || text.is_empty() || length(&text) > LONGEST {
            return;
        }
        // An answer to the judge's questions goes to it, whatever it names.
        if let Some(tool) = wanted(&text).filter(|_| !self.judging()) {
            self.ask_how(ui, text, tool);
        } else {
            self.draft.clear();
            self.say(self.speech(&text), false);
        }
    }

    /// Whether the judge of revision methods waits for an answer to its questions.
    fn judging(&self) -> bool {
        let Some(talk) = &self.talk else { return false };
        let said = |message: &Message| serde_json::json!({ "role": message.role, "mode": message.mode, "text": message.text });
        let said: Vec<_> = talk.messages.iter().map(said).collect();
        crate::answer::method::wanted(None, &said)
    }

    fn ask_how(&mut self, ui: &mut Ui<'_>, text: String, tool: Tool) {
        self.study = Some((text, tool));
        ui.open_dialog("study");
    }

    pub fn heard(&mut self, message: u64, word: Word) {
        let Some(live) = self.live.as_mut().filter(|live| live.id == message && live.state == State::Going)
        else {
            return;
        };
        match word {
            Word::Phase(phase) => live.phase = phase,
            Word::Choice(choice) => live.choice = Some(*choice),
            Word::More(words) => live.words.push_str(&words),
            Word::Instead(words) => live.words = words,
            Word::Done(message) => {
                live.words = message.text.clone();
                let made = message.saved_documents.iter().find(|document| document.playable());
                if let Some(document) = made.filter(|_| live.play) {
                    self.errand = Some(Errand::Deck(document.clone()));
                }
                live.state = State::Done(message);
                self.refresh();
            }
            Word::Failed(failure) => live.state = State::Failed(failure),
            Word::Hushed => {}
        }
    }

    /// Gives up on the answer, and gives the message back.
    pub fn stop(&mut self) {
        if self.answering() {
            self.hushed = self.live.as_ref().map(|live| live.id);
            self.take_back();
            // It may have been kept just before.
            self.refresh();
        }
    }

    /// Puts what was sent back where it was written, before what was written since.
    fn take_back(&mut self) {
        let Some(live) = self.live.take() else { return };
        self.back = true;
        if live.speech.discovery.is_none() {
            let since = std::mem::replace(&mut self.draft, live.speech.message);
            if !since.trim().is_empty() {
                self.draft.push('\n');
                self.draft.push_str(&since);
            }
        }
    }

    fn retry(&mut self) {
        if let Some(live) = self.live.take() {
            // The conversation it was to start is there already, or is asked for again.
            self.say(live.speech, live.play);
        }
    }

    pub fn kept(&mut self, message: &str, answer: Result<Document, Trouble>) {
        self.keeping.remove(message);
        match answer {
            Ok(document) => {
                let messages = self.talk.iter_mut().flat_map(|talk| &mut talk.messages);
                for kept in messages.filter(|kept| kept.id == message) {
                    kept.saved_documents.push(document.clone());
                }
            }
            Err(trouble) => self.notice = Some(trouble.text),
        }
    }

    // ------------------------------------------------------------------------------ Screen --

    pub fn show(&mut self, ui: &mut Ui<'_>, animations: bool) -> Option<Errand> {
        if let Some(notice) = self.notice.take() {
            ui.toast(notice).danger();
        }
        // The course comes in from the right: the conversations step aside for it.
        let shown = self.preview.shown(ui);
        let panel = preview::panel_width(ui.window_size().0) * shown;
        let right = 40.0 - RAIL + if shown > 0.0 { panel - 16.0 * shown } else { 0.0 };
        ui.row().fill().pl(40).pr(right.max(0.0)).gap(APART).justify_center().children(|ui| {
            if shown < 0.5 {
                let aside = ui.column().h_fill().justify_center().opacity(1.0 - 2.0 * shown);
                aside.children(|ui| self.aside(ui));
            }
            ui.column().w_fill().h_fill().max_w(WIDE + RAIL).children(|ui| {
                ui.key(("conversation", self.view), |ui| self.thread(ui));
                self.composer(ui);
            });
        });
        if let Some((press, _)) = &mut self.press
            && let Some(Wish::Read(document, page)) = self.preview.panel(ui, press, animations)
        {
            self.errand = Some(Errand::Read(document, page));
        }
        self.delete_dialog(ui);
        self.study_dialog(ui);
        let mut sources = self.sources();
        self.back |= self.picker.left(ui);
        if self.picker.show(ui, &mut sources) {
            self.chosen = Some(sources);
            ui.request_repaint();
        }
        self.errand.take()
    }

    fn aside(&mut self, ui: &mut Ui<'_>) {
        let room = (ui.window_size().1 - 260.0).clamp(150.0, LISTED);
        let free = self.free();
        let mut turn = None;
        ui.column().w(ASIDE).children(|ui| {
            ui.column().w_fill().px(14).pb(16).children(|ui| {
                let title = ui.text("Conversations").font(look::display()).aria_role(Role::Heading);
                title.text_size(24).line_height(32);
            });
            let empty = self.talk.as_ref().is_none_or(|talk| talk.messages.is_empty()) && self.live.is_none();
            ui.row().disabled(!free || empty).opacity(if empty { 0.4 } else { 1.0 }).children(|ui| {
                if controls::button(ui, "Nouvelle conversation", Icon::Plus, Look::Outlined) {
                    turn = Some(Turn::New);
                }
            });
            ui.scroll().w_fill().h(room).mt(20).children(|ui| {
                let Some(talk) = &self.talk else {
                    crate::skeleton::entries(ui, ASIDE, 5, "Chargement de tes conversations…");
                    return;
                };
                if talk.conversations.is_empty() {
                    ui.column().w_fill().px(14).children(|ui| {
                        ui.text("Tes conversations apparaîtront ici").muted().text_size(14).line_height(20);
                    });
                    return;
                }
                ui.column().w_fill().gap(STEP).children(|ui| {
                    let here = |id: &str| talk.id.as_deref() == Some(id);
                    if let Some(at) = talk.conversations.iter().position(|kept| here(&kept.id)) {
                        controls::mark(ui, at, (ASIDE, ENTRY));
                    }
                    for kept in &talk.conversations {
                        ui.key(&kept.id, |ui| {
                            let (open, delete) = entry(ui, talk::asked(&kept.title), here(&kept.id), free);
                            if open && !here(&kept.id) {
                                turn = Some(Turn::Open(kept.id.clone()));
                            }
                            if delete {
                                self.doomed = Some(Turn::Delete(kept.id.clone()));
                                ui.open_dialog("forget");
                            }
                        });
                    }
                });
                ui.row().pt(16).px(14).disabled(!free).children(|ui| {
                    if controls::link(ui, "Effacer l'historique") {
                        self.doomed = Some(Turn::DeleteAll);
                        ui.open_dialog("forget");
                    }
                });
            });
        });
        if let Some(turn) = turn.filter(|_| free) {
            self.turn(turn);
            ui.request_repaint();
        }
    }

    fn delete_dialog(&mut self, ui: &mut Ui<'_>) {
        let Some(doomed) = self.doomed.clone() else { return };
        let (title, text) = match &doomed {
            Turn::Delete(id) => {
                let kept = self.talk.iter().flat_map(|talk| &talk.conversations).find(|kept| kept.id == *id);
                let title = kept.map_or("", |kept| talk::asked(&kept.title));
                let text = format!("La conversation « {title} » et ses messages seront supprimés.");
                ("Supprimer cette conversation ?", text)
            }
            _ => {
                let text = "Toutes tes conversations et leurs messages seront supprimés.";
                ("Supprimer tout l'historique ?", text.into())
            }
        };
        let dialog = ui.alert_dialog("forget", title).description(text);
        if dialog.cancel("Annuler").confirm("Supprimer").danger().confirmed() {
            self.doomed = None;
            if self.free() {
                self.turn(doomed);
            }
        }
    }

    fn study_dialog(&mut self, ui: &mut Ui<'_>) {
        let Some((text, tool)) = self.study.clone() else { return };
        let what = if tool == Tool::Quiz { "de quiz" } else { "de flashcards" };
        let mut play = None;
        ui.dialog("study").title("Comment veux-tu utiliser ce support ?").children(|ui| {
            let words = format!(
                "QuickNote peut l'écrire dans la conversation, ou ouvrir une session {what} dès qu'il est prêt."
            );
            ui.text(words).muted().line_height(22);
            ui.row().w_fill().pt(8).gap(10).justify_end().children(|ui| {
                if controls::press(ui, "Rester dans le chat", None, Look::Outlined).clicked() {
                    play = Some(false);
                }
                if controls::press(ui, "Lancer la session", None, Look::Filled).clicked() {
                    play = Some(true);
                }
            });
        });
        if let Some(play) = play {
            ui.close_dialog("study");
            self.study = None;
            if self.draft.trim() == text {
                self.draft.clear();
            }
            self.say(Speech { tool: Some(tool), ..self.speech(&text) }, play);
            ui.request_repaint();
        }
    }

    // ------------------------------------------------------------------------------ Thread --

    /// Lays out what is to be shown, all but what was already: the messages, then what was just
    /// sent and its answer.
    fn arrange(&mut self, ui: &Ui<'_>) {
        // The room beside the list of conversations, which is narrower here than elsewhere.
        let room = (ui.window_size().0 - 2.0 * 40.0 - APART - ASIDE).floor();
        let (scale, mut width) = (ui.scale_factor(), room.min(MEASURE));
        if self.preview.is_open() {
            // What the course leaves of the window, laid out once rather than while it comes in.
            let panel = preview::panel_width(ui.window_size().0);
            width = width.min((ui.window_size().0 - controls::BAR - 44.0 - panel - RAIL).floor());
        }
        if self.press.as_ref().is_none_or(|(_, made_for)| *made_for != scale) {
            self.press = Press::new(scale).ok().map(|press| (press, scale));
            self.sheets.clear();
        }
        let Some((press, _)) = &mut self.press else { return };
        let messages: Vec<&Message> = self.talk.iter().flat_map(|talk| &talk.messages).collect();
        for message in &messages {
            self.preview.want(message);
        }
        let mut texts: Vec<(String, bool, Option<String>)> = messages
            .iter()
            .map(|message| match message.asked() {
                true => (talk::asked(&message.text).to_string(), true, Some(message.id.clone())),
                false => (self.preview.text(message), false, Some(message.id.clone())),
            })
            .collect();
        if let Some(live) = &self.live {
            texts.extend([(live.asked.clone(), true, None), (cite::clean(&live.words), false, None)]);
        }
        let mut before = std::mem::take(&mut self.sheets);
        for (text, asked, id) in texts {
            let text = text.as_str();
            let like = |sheet: &Sheet| sheet.asked == asked && sheet.width == width;
            let same = before.iter().position(|sheet| like(sheet) && sheet.text == text);
            if let Some(at) = same {
                let mut sheet = before.remove(at);
                sheet.id = id;
                self.sheets.push(sheet);
                continue;
            }
            self.made += 1;
            // What it was a moment ago, when it is being written.
            let start = before.iter().position(|sheet| {
                like(sheet) && !sheet.text.is_empty() && !asked && text.starts_with(&sheet.text)
            });
            let words = match start.map(|at| before.remove(at).words) {
                Some(Words::Answer(mut prose)) => {
                    prose.set(press, text, width);
                    Words::Answer(prose)
                }
                _ if asked => Words::Asked(quoted(press, text, width)),
                _ => {
                    let mut prose = Prose::default();
                    prose.set(press, text, width);
                    Words::Answer(prose)
                }
            };
            self.sheets.push(Sheet { text: text.into(), asked, id, width, made: self.made, words });
        }
    }

    fn thread(&mut self, ui: &mut Ui<'_>) {
        self.arrange(ui);
        let room = ui.window_size().1 - COMPOSER;
        let empty = self.sheets.is_empty();
        if self.live.is_some() && self.pinned.is_none() {
            // Where the conversation is already, or a little over the middle for a first message.
            let first = self.talk.as_ref().is_none_or(|talk| talk.messages.is_empty());
            let there = ui.local_mut("top", || None, |top| *top);
            self.pinned = Some(if first { room * 0.3 } else { there.unwrap_or(MARGIN) });
        }
        let shift = crate::elastic::shift(ui);
        let page = ui.scroll().w_fill().h_fill().pr(RAIL);
        let page = if empty { page } else { page.stick_to_end() };
        let (top, page) = page.children_with_response(|ui| {
            let column = ui.column().w_fill().pb(MARGIN).offset(0.0, shift);
            let column = match self.pinned {
                Some(top) => column.pt(top.max(MARGIN)),
                None => column.pt(MARGIN).min_h(room).justify_center(),
            };
            column.children_with_response(|ui| {
                let (_, words) = ui.column().w_fill().children_with_response(|ui| match empty {
                    true => self.welcome(ui),
                    false => self.messages(ui),
                });
                // Where it is at rest, not where the page gives.
                words.rect().y - shift
            })
        });
        let (top, held) = top;
        crate::elastic::after(ui, &page, &held);
        if self.pinned.is_none() && !empty {
            let top = top - page.rect().y + ui.scroll_offset(&page);
            ui.local_mut("top", || None, |slot| *slot = Some(top));
        }
        if std::mem::take(&mut self.follow) {
            ui.scroll_to_end(&page);
        }
    }

    fn welcome(&mut self, ui: &mut Ui<'_>) {
        if let Some(text) = self.trouble.clone() {
            let mut again = false;
            ui.column().w_fill().gap(18).children(|ui| {
                ui.text("Tes conversations n'ont pas pu être chargées.").text_size(17);
                ui.text(text).text_color(look::BAD).line_height(22);
                again = controls::button(ui, "Réessayer", Icon::Play, Look::Outlined);
            });
            if again {
                self.refresh();
            }
            return;
        }
        if self.talk.is_none() {
            let room = (ui.window_size().0 - 2.0 * 40.0 - APART - ASIDE).min(MEASURE);
            crate::skeleton::text(ui, room, 6, "Chargement de tes conversations…");
            return;
        }
        let title = ui.text("Que veux-tu réviser ?").font(look::display()).aria_role(Role::Heading);
        title.text_size(52).line_height(60);
        ui.column().w_fill().pt(8).pb(28).children(|ui| {
            let words = "Pose ta question : QuickNote s'appuie sur tes cours quand ils peuvent aider";
            ui.text(words).muted().text_size(17).line_height(26);
        });
        for (icon, text, tool) in STARTERS {
            if controls::idea(ui, icon, &format!("« {text} »"), "") {
                match tool {
                    Some(Tool::Method) => self.say(Speech { tool, ..self.speech(text) }, false),
                    Some(tool) => self.ask_how(ui, text.into(), tool),
                    None => self.say(self.speech(text), false),
                }
            }
        }
    }

    fn messages(&mut self, ui: &mut Ui<'_>) {
        let messages = self.talk.as_ref().map(|talk| talk.messages.clone()).unwrap_or_default();
        let live = self.live.is_some();
        for (at, message) in messages.iter().enumerate() {
            ui.key(("message", &message.id, at), |ui| {
                self.sheet(ui, at);
                if !message.asked() {
                    self.foot(ui, message, !live && at + 1 == messages.len());
                }
            });
        }
        let Some(live) = &self.live else { return };
        let (at, state, words) = (messages.len(), live.state.clone(), live.words.clone());
        ui.key(("live", live.id), |ui| {
            self.sheet(ui, at);
            if !words.is_empty() {
                self.sheet(ui, at + 1);
            }
            match state {
                State::Going => self.progress(ui),
                State::Done(message) => self.foot(ui, &message, true),
                State::Failed(failure) => self.failed(ui, &failure),
            }
        });
    }

    /// One text of the thread.
    fn sheet(&mut self, ui: &mut Ui<'_>, at: usize) {
        let Some(sheet) = self.sheets.get(at) else { return };
        let (mut open, mut used) = (None, None);
        let owner = at as u32 + 1;
        let gap = match (at, sheet.asked) {
            (0, _) => 0.0,
            (_, true) => 60.0,
            (_, false) => 26.0,
        };
        ui.column().w_fill().pt(gap).children(|ui| {
            let revision = sheet.made.wrapping_mul(0x9e37_79b9) ^ self.preview.revision(sheet.id.as_deref());
            let revision = revision ^ self.selection.revision(owner).rotate_left(17);
            let area = ui.custom_area(at as u32 + 1, Sizing::FILL, sheet.height()).revision(revision);
            let area = match sheet.asked {
                true => area.aria_role(Role::Heading).aria_label(spoken(&sheet.text)).pointer_events_none(),
                false => area
                    .aria_role(Role::Paragraph)
                    .aria_label(prose::heard(&cite::unmarked_text(&sheet.text))),
            };
            let area = area.response();
            let Words::Answer(prose) = &sheet.words else { return };
            if area.hovered() || self.selection.holds(owner) {
                let spots = prose.spots();
                self.selection.follow(ui, owner, &area, &spots);
                used = self.selection.bar(ui, owner, &area, &spots);
            }
            // A passage was chosen: the press that ends it opens nothing.
            let chose = self.selection.chose(owner);
            let over = ui.pointer().filter(|_| area.hovered() && !chose);
            let inside = over.map(|(x, y)| (x - area.rect().x, y - area.rect().y));
            let passage = sheet.id.as_deref().zip(inside).and_then(|(id, point)| {
                self.preview.hit(id, prose, point).map(|number| (id.to_string(), number))
            });
            if let Some((id, number)) = passage {
                ui.set_cursor(CursorIcon::Pointer);
                if area.clicked() {
                    open = Some((id, number));
                }
            }
            let link = over.and_then(|(x, y)| prose.link((x - area.rect().x, y - area.rect().y)));
            if let Some(link) = link {
                ui.set_cursor(CursorIcon::Pointer);
                // Its words may say something else than where it leads.
                ui.tooltip_with(&area, link);
                if area.clicked() {
                    controls::browse(link);
                }
            }
        });
        if let Some((id, number)) = open {
            self.preview.open(&id, number);
            ui.request_repaint();
        }
        if let Some(used) = used {
            self.draft = used.message(None);
            if used.sent() {
                self.send(ui);
            }
            ui.request_repaint();
        }
    }

    fn progress(&self, ui: &mut Ui<'_>) {
        let Some(live) = &self.live else { return };
        let since = live.since.elapsed();
        let phase = phase(&live.phase);
        let words = match since >= SLOW {
            true => format!("{phase}, {} s", since.as_secs()),
            false => format!("{phase}…"),
        };
        ui.column().w_fill().pt(20).children(|ui| {
            let words = ui.text(words).muted().text_size(15).line_height(22);
            words.aria_role(Role::Status);
        });
        ui.request_repaint_after(Duration::from_millis(1000 - u64::from(since.subsec_millis())));
    }

    /// Under an answer: its sources, what can be done of it, and, under the last one, a yes to the
    /// offer it ends with.
    fn foot(&mut self, ui: &mut Ui<'_>, message: &Message, last: bool) {
        let (mut next, mut advised, mut yes) = (None, None, false);
        ui.column().w_fill().max_w(MEASURE).pt(18).gap(8).children(|ui| {
            if !message.sources.is_empty() {
                ui.row().w_fill().gap_x(14).gap_y(4).flex_wrap().children(|ui| {
                    ui.text("D'après").muted().text_size(14).line_height(22);
                    for (i, source) in message.sources.iter().take(6).enumerate() {
                        ui.key(i, |ui| match source.document() {
                            Some((document, page)) => {
                                if controls::link(ui, &source.label()) {
                                    if self.preview.open_source(&message.id, source) {
                                        ui.request_repaint();
                                    } else {
                                        self.errand = Some(Errand::Read(document, page));
                                    }
                                }
                            }
                            None => {
                                ui.text(source.label()).muted().text_size(14).line_height(22);
                            }
                        });
                    }
                });
            }
            ui.row().w_fill().gap(22).flex_wrap().children(|ui| {
                if controls::link(ui, "Copier") {
                    ui.copy_text(cite::clean(&message.text));
                    ui.toast("Réponse copiée");
                }
                let made = message.saved_documents.iter().find(|document| document.playable());
                if let Some(document) = made {
                    if controls::link(ui, &format!("Réviser {}", display_name(&document.name))) {
                        self.errand = Some(Errand::Deck(document.clone()));
                    }
                } else if message.mode.as_deref() != Some("method") {
                    // A verdict on how one revises is not a course.
                    self.keep(ui, message);
                }
                if let Some(choice) = message.choice.as_ref().filter(|choice| choice.selected_passages > 0) {
                    let (read, kept) = (choice.analyzed_documents, choice.selected_passages);
                    let label = format!(
                        "{read} document{0} analysé{0}, {kept} passage{1} retenu{1}",
                        plural(read),
                        plural(kept)
                    );
                    if controls::link(ui, &label) && !self.unfolded.remove(&message.id) {
                        self.unfolded.insert(message.id.clone());
                    }
                }
            });
            if let Some(choice) = message.choice.as_ref().filter(|_| self.unfolded.contains(&message.id)) {
                passages(ui, choice);
            }
            if last && !message.discovery() && message.verdict().is_none() && offers(&message.text) {
                ui.row().w_fill().pt(10).disabled(!self.free()).children(|ui| {
                    if controls::press(ui, YES, None, Look::Small).clicked() {
                        yes = true;
                    }
                });
            }
            if message.discovery() {
                ui.row().w_fill().pt(10).gap(8).flex_wrap().disabled(!self.free()).children(|ui| {
                    for (label, what) in MORE {
                        if controls::press(ui, label, None, Look::Small).clicked() {
                            next = Some(what);
                        }
                    }
                });
            }
            if let Some(tool) = message.verdict() {
                ui.row().w_fill().pt(10).disabled(!self.free()).children(|ui| {
                    let label = match tool {
                        Tool::Flashcards => "Créer les flashcards conseillées",
                        _ => "Créer le quiz conseillé",
                    };
                    if controls::press(ui, label, None, Look::Small).clicked() {
                        advised = Some(tool);
                    }
                });
            }
        });
        if let Some(tool) = advised {
            self.ask_how(ui, advice(tool, message.subject.as_deref()), tool);
        }
        if yes {
            self.say(self.speech(&format!("{YES}.")), false);
        }
        match next {
            Some(More::Deeper(text)) => self.say(self.speech(text), false),
            Some(More::Again) => self.surprise(Discovery::Next),
            Some(More::Quiz(text)) => self.ask_how(ui, text.into(), Tool::Quiz),
            None => {}
        }
    }

    fn keep(&mut self, ui: &mut Ui<'_>, message: &Message) {
        let discovery = message.discovery();
        if !message.saved_documents.is_empty() {
            let words = if discovery { "Ajouté à mes connaissances" } else { "Enregistré dans Mes cours" };
            ui.text(words).text_size(14).line_height(22).text_color(look::GOOD).aria_role(Role::Status);
            if controls::link(ui, "Ouvrir") {
                self.errand = Some(Errand::Read(message.saved_documents[0].clone(), None));
            }
        } else if self.keeping.contains(&message.id) {
            ui.text("Enregistrement…").muted().text_size(14).line_height(22);
        } else if !message.id.is_empty() {
            let label = if discovery { "Ajouter à mes connaissances" } else { "Enregistrer dans Mes cours" };
            if controls::link(ui, label) {
                self.keeping.insert(message.id.clone());
                self.asks.push(Ask::Keep(message.id.clone()));
            }
        }
    }

    /// Asks something from another screen, in a conversation of its own. While an answer is on its
    /// way, it waits where messages are written.
    pub fn begin(&mut self, message: &str, discovery: Option<Discovery>) {
        if !self.free() {
            if discovery.is_none() {
                self.draft = message.into();
            }
            return;
        }
        self.chosen = None;
        let speech = Speech { message: message.into(), discovery, fresh: true, ..Speech::default() };
        self.say(speech, false);
    }

    /// Opens an empty conversation, unless an answer is on its way.
    pub fn fresh(&mut self) {
        let said = self.talk.as_ref().is_none_or(|talk| !talk.messages.is_empty());
        match self.free() && said {
            true => self.turn(Turn::New),
            false => self.refresh(),
        }
    }

    /// Asks for something to discover, whatever it is.
    pub fn surprise(&mut self, discovery: Discovery) {
        let speech = self.speech("Surprends-moi !");
        self.say(Speech { discovery: Some(discovery), ..speech }, false);
    }

    fn failed(&mut self, ui: &mut Ui<'_>, failure: &Failure) {
        let said = explain(failure);
        let (mut edit, mut again) = (false, false);
        ui.column().w_fill().max_w(MEASURE).pt(26).gap(6).children(|ui| {
            let title = ui.text(said.title).font(look::display()).text_size(24).line_height(32);
            title.text_color(look::BAD).aria_role(Role::Alert);
            ui.text(format!("{} Le message n'a pas été sauvegardé.", said.text)).muted().line_height(24);
            ui.row().pt(14).gap(10).children(|ui| {
                if said.settings {
                    if controls::button(ui, "Ouvrir les paramètres", Icon::Gear, Look::Outlined) {
                        (edit, self.errand) = (true, Some(Errand::Mind));
                    }
                } else {
                    again = controls::button(ui, "Réessayer", Icon::Play, Look::Outlined);
                }
                edit |= controls::press(ui, "Modifier", None, Look::Outlined).clicked();
            });
            if !failure.text.is_empty() {
                ui.row().pt(10).children(|ui| {
                    if controls::link(ui, "Détails techniques") && !self.unfolded.remove("failure") {
                        self.unfolded.insert("failure".into());
                    }
                });
                if self.unfolded.contains("failure") {
                    let words = format!("{} ({}, {})", failure.text, failure.code, failure.status);
                    ui.text(words).muted().text_size(13).line_height(20);
                }
            }
        });
        if edit {
            self.take_back();
        } else if again {
            self.retry();
        }
    }

    // ---------------------------------------------------------------------------- Composer --

    fn composer(&mut self, ui: &mut Ui<'_>) {
        let (free, going) = (self.free(), self.answering());
        let long = length(self.draft.trim());
        let ready = free && long > 0 && long <= LONGEST;
        let (mut send, mut stop, mut surprise) = (false, false, false);
        // A new line goes in the text, « Entrée » alone never does.
        // A letter being composed takes it too.
        let typing = !ui.input().shift && ui.input().preedit.is_empty();
        if self.writing && typing && ui.take_key(Key::Enter) {
            send = true;
        }
        let edge = look::CREAM.alpha(if self.writing { 0.4 } else { 0.2 });
        ui.column().w_fill().pr(RAIL).pb(24).children(|ui| {
            let frame = ui.column().w_fill().rounded(14).border(1, edge).bg(look::SEA.alpha(0.86));
            frame.px(16).pt(12).pb(10).gap(6).children(|ui| {
                let empty = "Dis à QuickNote ce que tu veux réviser…";
                let text = ui.textarea(&mut self.draft).multiline(1).max_rows(6).unframed();
                let text = text.placeholder(empty).autofocus().aria_label("Message à QuickNote").w_fill();
                let text = text.response();
                if std::mem::take(&mut self.back) {
                    ui.focus(&text);
                    let end = self.draft.len();
                    ui.select_text(&text, end..end);
                    ui.request_repaint();
                }
                let focused = text.focused();
                if std::mem::replace(&mut self.writing, focused) != focused {
                    ui.request_repaint();
                }
                ui.row().w_fill().h(40).gap(20).items_center().children(|ui| {
                    ui.row().gap(20).disabled(!free).children(|ui| {
                        let set = self.sources();
                        let label = match set.pinned.len() + set.excluded.len() {
                            0 => "Sources".into(),
                            count => format!("Sources, {count} réglée{}", plural(count)),
                        };
                        if controls::link(ui, &label) {
                            self.picker.open(ui);
                        }
                        surprise = controls::link(ui, "Surprends-moi");
                    });
                    let messages = self.talk.iter().flat_map(|talk| talk.messages.iter().rev());
                    if let Some(usage) = messages.filter_map(|message| message.usage.as_ref()).next() {
                        memory(ui, usage);
                    }
                    ui.spacer();
                    if long > LONGEST {
                        let words = format!("{long} caractères sur {LONGEST} au plus");
                        ui.text(words).text_size(14).text_color(look::BAD).aria_role(Role::Status);
                    }
                    if going {
                        stop = round(ui, "Arrêter la réponse", None, true);
                    } else {
                        send |= round(ui, "Envoyer", Some(Icon::ArrowUp), ready);
                    }
                });
            });
        });
        if stop {
            self.stop();
        } else if surprise {
            self.surprise(Discovery::Next);
        } else if send {
            self.send(ui);
        }
        if stop || send || surprise {
            ui.request_repaint();
        }
    }

    pub fn paint(&mut self, tag: u32, frame: &mut Frame<'_>, rect: Rect, room: f32) {
        if tag == preview::SHEET {
            self.preview.paint_course(frame, rect, room);
            return;
        }
        let Some(sheet) = (tag as usize).checked_sub(1).and_then(|at| self.sheets.get(at)) else { return };
        match &sheet.words {
            Words::Asked(words) => {
                let ink = if sheet.text.chars().count() > LONG { look::PALE } else { look::CREAM };
                words.draw(frame, (rect.x, rect.y), ink, rect);
            }
            Words::Answer(prose) => {
                if self.selection.holds(tag) {
                    self.selection.paint(tag, &prose.spots(), frame, rect);
                }
                self.preview.paint_answer(sheet.id.as_deref(), prose, frame, rect, room)
            }
        }
    }
}

/// What the composer takes of the height of the window, with one line in it.
const COMPOSER: f32 = 118.0;

const STARTERS: [(Icon, &str, Option<Tool>); 5] = [
    (Icon::Clock, "J'ai un contrôle demain, aide-moi à réviser efficacement.", None),
    (Icon::Paper, "Résume mes derniers cours et dis-moi quoi travailler.", None),
    (Icon::Cards, "Crée-moi des flashcards à partir de mes documents.", Some(Tool::Flashcards)),
    (Icon::Hat, "Interroge-moi sur les chapitres les plus urgents.", Some(Tool::Quiz)),
    (Icon::Eye, "Dis-moi si ma façon de réviser est efficace.", Some(Tool::Method)),
];

/// What can be done of a discovery.
#[derive(Clone, Copy)]
enum More {
    Deeper(&'static str),
    Again,
    Quiz(&'static str),
}

const MORE: [(&str, More); 3] = [
    (
        "Explorer davantage",
        More::Deeper("Explore cette découverte davantage, avec un exemple concret et un nouveau lien utile."),
    ),
    ("Surprends-moi encore", More::Again),
    ("Créer un quiz sur ce sujet", More::Quiz("Crée un QCM sur le sujet de la découverte précédente.")),
];

/// The answer to an offer the AI ends with, in one click.
const YES: &str = "Oui, vas-y";

/// How an offer the student answers by yes begins: « Veux-tu que je te donne un exemple ? ».
const OFFERS: [&str; 26] = [
    "veux-tu",
    "voulez-vous",
    "tu veux",
    "souhaites-tu",
    "souhaitez-vous",
    "tu souhaites",
    "aimerais-tu",
    "aimeriez-vous",
    "tu aimerais",
    "est-ce que tu veux",
    "est-ce que tu souhaites",
    "est-ce que tu aimerais",
    "est-ce que je",
    "je peux",
    "puis-je",
    "dois-je",
    "on continue",
    "on passe",
    "on enchaîne",
    "on fait",
    "on s'entraîne",
    "ça te dit",
    "ça te va",
    "tu es prêt",
    "tu es prête",
    "prêt à",
];

/// Whether an answer ends by offering something more, to be answered by yes: not by a question
/// that checks what was understood, whose answer is the student's to write.
fn offers(text: &str) -> bool {
    let text = cite::clean(text);
    let Some(line) = text.lines().map(str::trim).rfind(|line| !line.is_empty()) else { return false };
    let line = line.trim_end_matches(['*', '_', ' ']);
    let Some(asked) = line.strip_suffix('?') else { return false };
    // Its last sentence only.
    let sentence = asked.rsplit(['.', '!', '?', ':']).next().unwrap_or(asked);
    let sentence = sentence.trim_start_matches(|c: char| c.is_whitespace() || "-*_>«\"".contains(c));
    let sentence = sentence.to_lowercase().replace('’', "'");
    OFFERS.iter().any(|offer| sentence.starts_with(offer))
}

/// As the server counts it.
fn length(text: &str) -> usize {
    text.encode_utf16().count()
}

/// More letters than that, and what was asked is a text: it was pasted.
const LONG: usize = 420;

/// What the student asked, between « ».
fn quoted(press: &mut Press, text: &str, width: f32) -> Paragraph {
    let serif = |size, line_height| Setting { kind: look::display(), size, line_height, balance: true };
    let setting = match text.chars().count() {
        0..=140 => serif(28.0, 38.0),
        141..=LONG => serif(21.0, 31.0),
        _ => Setting { kind: FontKind::Ui, size: 16.0, line_height: 26.0, balance: false },
    };
    let text = format!("«\u{a0}{}\u{a0}»", text.trim());
    press.run(move |frame| Paragraph::layout(frame, &text, setting, width))
}

/// A conversation in the list. Returns whether it was chosen, and whether it is to be deleted.
fn entry(ui: &mut Ui<'_>, title: &str, here: bool, free: bool) -> (bool, bool) {
    const SIDE: f32 = 32.0;
    let font = Font::ui(15.0).weight(FontWeight(if here { 500 } else { 400 }));
    let shown = ui.local_mut("over", || false, |over| *over);
    let name = controls::shorten(ui, title, font, ASIDE - 28.0 - if shown { SIDE } else { 0.0 });
    let ((open, delete, focus), row) = ui.row().w(ASIDE).h(ENTRY).children_with_response(|ui| {
        let line = ui.canvas(ASIDE, ENTRY).focusable().rounded(8).aria_role(Role::Button);
        let line = line.aria_label(title).paint(|p| {
            let lit = here || shown;
            if shown {
                p.rounded(Rect::new(0.0, 0.0, ASIDE, ENTRY), 8.0, look::CREAM.alpha(0.045));
            }
            p.text(font, (14.0, 12.0), &name, if lit { look::CREAM } else { look::SOFT });
        });
        let mut delete = None;
        let side = ui.column().absolute().top((ENTRY - SIDE) / 2.0).right(6.0);
        side.opacity(if shown { 1.0 } else { 0.0 }).children(|ui| {
            let cross = ui.canvas(SIDE, SIDE).focusable().rounded(8).aria_role(Role::Button);
            delete = Some(cross.aria_label(format_args!("Supprimer la conversation {title}")).paint(|p| {
                let ink = if p.response().hovered() { look::CREAM } else { look::SOFT };
                Icon::No.paint(p, Rect::new(8.0, 8.0, 16.0, 16.0), ink);
            }));
        });
        let cross = delete.expect("just declared");
        if free {
            [&line, &cross].into_iter().for_each(blur::felt);
        }
        (line.clicked(), cross.clicked(), cross.focused() || line.focused())
    });
    let over = focus || ui.pointer().is_some_and(|at| row.rect().contains(at.0, at.1));
    if ui.local_mut("over", || false, |slot| std::mem::replace(slot, over) != over) {
        ui.request_repaint();
    }
    if over && !focus && free {
        ui.set_cursor(CursorIcon::Pointer);
    }
    (open && !delete && free, delete && free)
}

/// The button at the end of the composer. Without an icon, it stops.
fn round(ui: &mut Ui<'_>, label: &str, icon: Option<Icon>, ready: bool) -> bool {
    const SIDE: f32 = 40.0;
    let button = ui.row().disabled(!ready).opacity(if ready { 1.0 } else { 0.35 }).children(|ui| {
        let button = ui.canvas(SIDE, SIDE).focusable().rounded(8).aria_role(Role::Button);
        button.aria_label(label).paint(|p| {
            let shade = if p.response().hovered() { 0.08 } else { 0.0 };
            p.rounded(Rect::new(0.0, 0.0, SIDE, SIDE), 8.0, look::CREAM.mix(look::INK, shade));
            match icon {
                Some(icon) => icon.paint(p, Rect::new(10.0, 10.0, 20.0, 20.0), look::INK),
                None => p.rounded(Rect::new(14.0, 14.0, 12.0, 12.0), 2.0, look::INK),
            }
        })
    });
    if ready {
        controls::feel(ui, &button);
    }
    button.clicked() && ready
}

/// How full the memory of the model is, and what it means.
fn memory(ui: &mut Ui<'_>, usage: &Usage) {
    if usage.limit_tokens == 0 {
        return;
    }
    let share = (usage.used_tokens as f32 / usage.limit_tokens as f32).min(1.0);
    let trigger = controls::words(ui, &format!("Mémoire {:.0} %", share * 100.0));
    ui.popover(&trigger).side(Side::Top).w(300).children(|ui| {
        ui.column().w_fill().gap(6).children(|ui| {
            ui.text("Mémoire du modèle").text_size(15);
            let counts = format!("{} jetons sur {}", grouped(usage.used_tokens), grouped(usage.limit_tokens));
            ui.text(counts).muted().text_size(14);
            ui.text(&usage.model).muted().text_size(14).truncate();
            let words = match share >= 0.8 {
                false => "La place prise par ta dernière question, tes cours et les échanges précédents.",
                true => {
                    "Elle est presque pleine. Au-delà, le modèle oublie une partie des échanges : ouvre une \
                     nouvelle conversation pour repartir à neuf."
                }
            };
            let words = ui.text(words).text_size(14).line_height(20);
            words.text_color(if share >= 0.8 { look::UNSURE } else { look::SOFT });
        });
    });
}

/// « 16 384 ».
fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('\u{202f}');
        }
        out.push(c);
    }
    out
}

fn passages(ui: &mut Ui<'_>, choice: &Choice) {
    ui.column().w_fill().pt(4).gap(4).children(|ui| {
        for passage in &choice.passages {
            let name = passage.source_ref.as_deref().unwrap_or("Source locale");
            let words = match passage.reasons.is_empty() {
                true => name.to_string(),
                false => format!("{name} : {}", passage.reasons.join(", ")),
            };
            ui.text(words).muted().text_size(14).line_height(20);
        }
        if choice.truncated {
            let words = "Une partie des passages n'a pas été envoyée au modèle, faute de place.";
            ui.text(words).muted().text_size(14).line_height(20);
        }
    });
}

fn phase(name: &str) -> &'static str {
    match name {
        "" | "accepted" => "Démarrage",
        "analysis" => "Analyse de la demande",
        "ocr" => "Lecture des sources",
        "selection" => "Sélection des passages",
        "generation" => "Rédaction en cours",
        "validation" => "Vérification du contenu",
        "saving" => "Enregistrement du support",
        _ => "Traitement en cours",
    }
}

struct Said {
    title: &'static str,
    text: String,
    /// It is in the settings that something can be done.
    settings: bool,
}

/// Why there is no answer, and what to do about it.
fn explain(failure: &Failure) -> Said {
    let said = |title, text: &str| Said { title, text: text.into(), settings: false };
    let settings = || Said {
        title: "Réglages de l'IA à revoir",
        text: "Le service d'IA refuse la clé ou le modèle choisi.".into(),
        settings: true,
    };
    match failure.code.as_str() {
        "BACKEND_UNREACHABLE" => {
            let text = "Réessaie dans un instant. Si rien ne change, relance l'application.";
            return said("QuickNote a perdu son moteur local", text);
        }
        "AI_PROVIDER_UNREACHABLE" if failure.provider == "ollama" => {
            return said("Ollama ne répond pas", "Vérifie qu'Ollama est lancé, puis réessaie.");
        }
        "AI_PROVIDER_UNREACHABLE" => {
            let text = "Vérifie ta connexion internet, puis réessaie.";
            return said("Le service d'IA est injoignable", text);
        }
        code if code.ends_with("_REQUEST_TIMEOUT") => {
            let text = "Réessaie, ou choisis un modèle plus rapide dans Paramètres.";
            return said("Le modèle a mis trop de temps", text);
        }
        // A key missing or unreadable here: what is said of it says which.
        code if code == "SECRET_DECRYPTION_FAILED"
            || (code.starts_with("MISSING_") && code.ends_with("_API_KEY")) =>
        {
            return Said { text: failure.text.clone(), ..settings() };
        }
        "AI_SECRETS_REQUIRE_RECONFIGURATION"
        | "GEMINI_API_KEY_INVALID"
        | "MISSING_AI_CONFIG"
        | "UNKNOWN_AI_PROVIDER" => return settings(),
        _ => {}
    }
    let hosted = !failure.provider.is_empty();
    match failure.status {
        429 if hosted => {
            let text =
                "Le service d'IA refuse d'autres demandes pour l'instant. Attends un peu, puis réessaie.";
            said("Limite d'utilisation atteinte", text)
        }
        401 | 403 | 404 if hosted => settings(),
        status => {
            // What QuickNote itself refuses, it says why.
            let own = failure.code == "AI_RESPONSE_REJECTED" || (!hosted && (400..500).contains(&status));
            let text = match own && !failure.text.is_empty() {
                true => failure.text.as_str(),
                false => "Le modèle n'a pas pu finir sa réponse.",
            };
            said("Génération interrompue", text)
        }
    }
}

/// What is asked to follow the judge's advice, on the subject it was about if one was found.
fn advice(tool: Tool, subject: Option<&str>) -> String {
    let made = if tool == Tool::Flashcards { "Crée-moi des flashcards" } else { "Fais-moi un quiz" };
    match subject.map(str::trim).filter(|subject| !subject.is_empty()) {
        Some(subject) => format!("{made} en {subject} pour appliquer ce conseil."),
        None => format!("{made} pour appliquer ce conseil."),
    }
}

/// Whether a message asks for questions or cards, which can be played at once.
fn wanted(text: &str) -> Option<Tool> {
    let plain = |c: char| match c {
        'à' | 'â' | 'ä' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'î' | 'ï' => 'i',
        'ô' | 'ö' => 'o',
        'ù' | 'û' | 'ü' => 'u',
        c if c.is_alphanumeric() => c,
        _ => ' ',
    };
    let text: String = text.to_lowercase().chars().map(plain).collect();
    let words = format!(" {} ", text.split_whitespace().collect::<Vec<_>>().join(" "));
    let any = |names: &[&str]| names.iter().any(|name| words.contains(&format!(" {name} ")));
    if any(&[
        "qcm",
        "quiz",
        "quizz",
        "questionnaire",
        "question a choix multiple",
        "questions a choix multiple",
    ]) {
        return Some(Tool::Quiz);
    }
    let cards = ["flashcard", "flashcards", "flash card", "flash cards", "carte de revision"];
    let more = ["cartes de revision", "carte memoire", "cartes memoire"];
    (any(&cards) || any(&more)).then_some(Tool::Flashcards)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speech(message: &str) -> Speech {
        Speech { message: message.into(), ..Speech::default() }
    }

    fn message(id: &str, role: &str, text: &str) -> Message {
        Message { id: id.into(), role: role.into(), text: text.into(), ..Message::default() }
    }

    #[test]
    fn an_offer_is_answered_by_yes_and_a_check_is_not() {
        assert!(offers("La photosynthèse fait du glucose.\n\nVeux-tu que je te montre un schéma ?"));
        assert!(offers("C'est tout. **Tu veux qu'on fasse un exercice ensemble ?**"));
        assert!(offers("Bien vu [E1]. Souhaites-tu un quiz sur ce chapitre ? [E2]"));
        assert!(offers("Ça te dit de continuer avec la respiration ?"));
        assert!(
            !offers("Quelle est la différence entre la mitose et la méiose ?"),
            "a check is answered in words"
        );
        assert!(!offers("Veux-tu un exemple ? Voici déjà le premier."), "not at the end");
        assert!(!offers("Tu veux un exemple ? Alors, pourquoi les feuilles sont-elles vertes ?"));
        assert!(!offers(""));
    }

    /// An answer stays on screen until the conversation holds it.
    #[test]
    fn an_answer_is_replaced_by_the_one_that_is_kept() {
        let mut chat = Chat::default();
        chat.refresh();
        chat.read(1, Ok(Talk { id: Some("a".into()), ..Talk::default() }));
        chat.say(speech("Pourquoi ?"), false);
        chat.say(speech("Et alors ?"), false);
        assert_eq!(chat.said, 1, "one at a time");
        chat.heard(1, Word::More("Par".into()));
        chat.heard(7, Word::More("autre".into()));
        chat.heard(1, Word::More("ce que".into()));
        assert_eq!(chat.written(), "Parce que");
        let answer = message("m2", "assistant", "Parce que.");
        chat.heard(1, Word::Done(Box::new(answer.clone())));
        assert!(!chat.answering() && chat.written() == "Parce que.");
        let messages = vec![message("m1", "user", "Pourquoi ?"), answer];
        let view = chat.view;
        chat.read(1, Ok(Talk::default()));
        assert!(chat.live.is_some(), "an older answer");
        chat.read(2, Ok(Talk { id: Some("a".into()), messages, ..Talk::default() }));
        assert!(chat.live.is_none() && chat.view == view);
    }

    #[test]
    fn what_was_sent_comes_back_when_stopped() {
        let mut chat = Chat::default();
        chat.say(speech("Pourquoi ?"), false);
        chat.draft = "la suite".into();
        chat.stop();
        assert_eq!(chat.take_hushed(), Some(1));
        assert_eq!(chat.draft, "Pourquoi ?\nla suite");
        // What was already on its way is not heard any more.
        chat.heard(1, Word::More("Par".into()));
        assert!(chat.live.is_none());
        chat.surprise(Discovery::Next);
        chat.draft.clear();
        chat.stop();
        assert_eq!(chat.draft, "", "the student did not write it");
    }

    #[test]
    fn a_failure_keeps_the_message() {
        let mut chat = Chat::default();
        chat.say(Speech { tool: Some(Tool::Quiz), ..speech("Un quiz") }, true);
        chat.heard(1, Word::Failed(Failure::default()));
        assert!(chat.failure().is_some() && chat.free());
        chat.retry();
        let live = chat.live.as_ref().unwrap();
        assert!(chat.answering() && live.play && live.speech.tool == Some(Tool::Quiz));
    }

    #[test]
    fn numbers_are_read_in_french() {
        assert_eq!([7, 16_384, 1_000_000].map(grouped), ["7", "16\u{202f}384", "1\u{202f}000\u{202f}000"]);
    }

    #[test]
    fn each_failure_says_what_to_do() {
        let title = |code: &str, status, provider: &str| {
            let failure = Failure { code: code.into(), status, provider: provider.into(), text: "x".into() };
            let said = explain(&failure);
            (said.title, said.settings)
        };
        assert_eq!(title("BACKEND_UNREACHABLE", 0, ""), ("QuickNote a perdu son moteur local", false));
        assert_eq!(title("AI_PROVIDER_UNREACHABLE", 502, "ollama"), ("Ollama ne répond pas", false));
        assert_eq!(title("AI_PROVIDER_UNREACHABLE", 502, "gemini").0, "Le service d'IA est injoignable");
        assert_eq!(title("OLLAMA_REQUEST_TIMEOUT", 504, "ollama").0, "Le modèle a mis trop de temps");
        assert_eq!(title("X", 429, "gemini").0, "Limite d'utilisation atteinte");
        assert_eq!(title("X", 401, "gemini"), ("Réglages de l'IA à revoir", true));
        assert_eq!(title("MISSING_AI_CONFIG", 400, ""), ("Réglages de l'IA à revoir", true));
        assert_eq!(title("X", 500, ""), ("Génération interrompue", false));
        let refused = Failure { status: 413, text: "Trop long.".into(), ..Failure::default() };
        assert_eq!(explain(&refused).text, "Trop long.");
    }

    #[test]
    fn what_can_be_played_is_recognised() {
        for text in ["Fais-moi un QCM", "un quiz ?", "Des questions à choix multiple", "Questionnaire"] {
            assert_eq!(wanted(text), Some(Tool::Quiz), "{text}");
        }
        for text in ["Crée des flash-cards", "trois Flashcards !", "cartes de révision", "carte mémoire"] {
            assert_eq!(wanted(text), Some(Tool::Flashcards), "{text}");
        }
        for text in ["Explique la carte de l'Europe", "Une question", "requizzer"] {
            assert_eq!(wanted(text), None, "{text}");
        }
    }
}
