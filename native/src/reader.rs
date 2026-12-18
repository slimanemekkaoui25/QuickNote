//! A document opened: its pages as they are, its text, what it rests on, what it said before, and
//! what can be made of it. A course is written here too.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use cpui::accesskit::Role;
use cpui::{Bitmap, CursorIcon, FileDialog, FileDialogOutcome, Frame, Rect, Shortcut, Sizing, Ui};

use crate::api::{Ask, Document, Kind, Trouble, Wanted};
use crate::controls::{self, ASIDE, Look, RAIL, many};
use crate::deck::{Origin, description, display_name, local_date};
use crate::icons::Icon;
use crate::look;
use crate::making;
use crate::prose::{self, Prose};
use crate::reading::{Page, Reading, Version, Work};
use crate::rich::Press;
use crate::scans::Scans;
use crate::selection::{Selection, Use};
use crate::works::{self, State, Task, Works};

/// The widest a text gets, to be read without losing the line.
const MEASURE: f32 = 720.0;
/// The height of the column on the left, and of most of what is beside it.
const USUAL: f32 = 480.0;
/// The title and what is under it, over the text.
const HEAD: f32 = 60.0 + 12.0 + 26.0 + 40.0;
/// Most documents are there before that: what is said meanwhile would only flash.
const SOON: Duration = Duration::from_millis(200);
/// As long as the server lets a text be.
const LONGEST: usize = 120_000;

const TEXT: u32 = 1;
const PREVIEW: u32 = 2;
/// The text read off each page of a file, from its first.
const PAGE: u32 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum View {
    /// The pages of the file as they are.
    Pages,
    Text,
    Train,
    Sources,
    Versions,
    Tools,
}

/// What leads out of the document.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Back,
    /// What was made of it.
    Deck(Document),
    /// The passages of it that were hard to read.
    Correct(Document),
    /// What was being written is given up, and whether it was to go somewhere else.
    Free(bool),
    /// Something to write to the chat about a passage of it, and whether to send it at once.
    Chat(String, bool),
}

/// A text being written, page by page for a file.
struct Draft {
    pages: Vec<Page>,
    before: Vec<Page>,
    at: usize,
    version: u64,
    saving: bool,
    trouble: Option<String>,
}

impl Draft {
    fn of(reading: &Reading) -> Draft {
        let whole = Page { page_number: 1, text: reading.extracted_text.clone() };
        let pages = match reading.written() {
            true => vec![whole],
            false => reading.sheets.iter().map(|sheet| sheet.page.clone()).collect(),
        };
        let (before, version) = (pages.clone(), reading.content_version);
        Draft { pages, before, at: 0, version, saving: false, trouble: None }
    }

    fn changed(&self) -> bool {
        self.pages != self.before
    }
}

/// A text laid out, and from what.
#[derive(Default)]
struct Laid {
    source: String,
    width: f32,
    prose: Prose,
    made: u64,
}

impl Laid {
    /// Text read off a page, laid out as it is.
    fn set_plain(&mut self, press: &mut Press, text: &str, width: f32) {
        if self.made == 0 || self.source != text || self.width != width {
            (self.source, self.width) = (text.into(), width);
            self.prose.set_plain(press, text, width);
            self.made += 1;
        }
    }

    fn set(&mut self, press: &mut Press, source: &str, width: f32) {
        if self.made == 0 || self.source != source || self.width != width {
            (self.source, self.width) = (source.into(), width);
            self.prose.set(press, source, width);
            self.made += 1;
        }
    }

    /// Shows it, a passage of it being chosen with the pointer: what is wanted of it.
    fn show(&self, ui: &mut Ui<'_>, tag: u32, selection: &mut Selection) -> Option<Use> {
        let revision = self.made ^ selection.revision(tag).rotate_left(17);
        let area = ui.custom_area(tag, Sizing::FILL, self.prose.height).revision(revision);
        let area = area.aria_role(Role::Paragraph).aria_label(prose::heard(&self.source)).response();
        let mut used = None;
        if area.hovered() || selection.holds(tag) {
            let spots = self.prose.spots();
            selection.follow(ui, tag, &area, &spots);
            used = selection.bar(ui, tag, &area, &spots);
        }
        let over = ui.pointer().filter(|_| area.hovered() && !selection.chose(tag));
        let link = over.and_then(|(x, y)| self.prose.link((x - area.rect().x, y - area.rect().y)));
        if let Some(link) = link {
            ui.set_cursor(CursorIcon::Pointer);
            // Its words may say something else than where it leads.
            ui.tooltip_with(&area, link);
            if area.clicked() {
                controls::browse(link);
            }
        }
        used
    }

    fn paint(&self, tag: u32, selection: &Selection, frame: &mut Frame<'_>, rect: Rect, room: f32) {
        if selection.holds(tag) {
            selection.paint(tag, &self.prose.spots(), frame, rect);
        }
        self.prose.draw(frame, rect, room);
    }
}

pub struct Reader {
    /// Where it was opened from, and the way out leads back.
    pub origin: Origin,
    document: Document,
    /// The ones it was opened from, as a source of theirs.
    path: Vec<Document>,
    reading: Option<Result<Box<Reading>, Trouble>>,
    versions: Option<Result<Vec<Version>, Trouble>>,
    view: Option<View>,
    draft: Option<Draft>,
    /// Written as soon as it is read: it was just created.
    write: bool,
    /// What it said at that moment is coming back.
    bringing: Option<String>,
    /// Asked for while something was being written.
    leaving: bool,
    /// Whether that was to go somewhere else, rather than with « Annuler ».
    called: bool,
    press: Option<(Press, f32)>,
    text: Laid,
    preview: Laid,
    /// The text read off each page of a file.
    sheets: Vec<Laid>,
    scans: Scans,
    /// The page to come to, until it is there.
    goal: Option<u32>,
    /// When it was asked for.
    since: Instant,
    asks: Vec<Ask>,
    /// Questions or cards being made of it, followed on a page of their own.
    making: Option<Making>,
    /// A passage chosen in its text, and what is wanted of it.
    selection: Selection,
    used: Option<Use>,
}

/// What is being made, and since when it is followed.
struct Making {
    work: Work,
    kind: Kind,
    since: Instant,
}

impl Reader {
    pub fn new(document: Document, origin: Origin) -> Reader {
        let asks = vec![Ask::Read(document.id.clone())];
        Reader {
            origin,
            document,
            path: Vec::new(),
            reading: None,
            versions: None,
            view: None,
            draft: None,
            write: false,
            bringing: None,
            leaving: false,
            called: false,
            press: None,
            text: Laid::default(),
            preview: Laid::default(),
            sheets: Vec::new(),
            scans: Scans::default(),
            goal: None,
            since: Instant::now(),
            asks,
            making: None,
            selection: Selection::default(),
            used: None,
        }
    }

    /// Opens it to be written at once.
    pub fn writing(mut self) -> Reader {
        self.write = true;
        self
    }

    /// Opens it at that page.
    pub fn at(&mut self, page: Option<u32>) {
        self.goal = page.filter(|page| *page > 1);
    }

    pub fn take_asks(&mut self) -> Vec<Ask> {
        std::mem::take(&mut self.asks)
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    pub fn reading(&self) -> Option<&Reading> {
        self.reading.as_ref()?.as_ref().ok().map(|reading| &**reading)
    }

    pub fn trouble(&self) -> Option<&str> {
        self.reading.as_ref()?.as_ref().err().map(|trouble| trouble.text.as_str())
    }

    pub fn scans(&self) -> &Scans {
        &self.scans
    }

    /// What is being written, on the page at hand.
    pub fn written(&self) -> Option<&str> {
        self.draft.as_ref().map(|draft| draft.pages[draft.at].text.as_str())
    }

    /// Whether leaving would lose something.
    pub fn busy(&self) -> bool {
        self.draft.as_ref().is_some_and(Draft::changed)
    }

    /// Asks whether to give up what is being written, the next time it is drawn.
    pub fn leave(&mut self) {
        (self.leaving, self.called) = (true, true);
    }

    /// Reads it again: something changed it. What is being written stays as it is.
    pub fn refresh(&mut self) {
        self.asks.push(Ask::Read(self.document.id.clone()));
        if self.versions.is_some() {
            self.asks.push(Ask::Versions(self.document.id.clone()));
        }
    }

    fn open(&mut self, document: Document) {
        let mut next = Reader::new(document, self.origin);
        next.path = std::mem::take(&mut self.path);
        next.asks.splice(0..0, self.take_asks());
        *self = next;
    }

    pub fn read(&mut self, document: &str, answer: Result<Box<Reading>, Trouble>) {
        if document != self.document.id {
            return;
        }
        // What was read stays on screen rather than nothing.
        if answer.is_err() && self.reading().is_some() {
            return;
        }
        if let Ok(reading) = &answer {
            self.document = reading.document.clone();
            if std::mem::take(&mut self.write) && editable(reading) {
                self.draft = Some(Draft::of(reading));
            }
        }
        self.reading = Some(answer);
    }

    pub fn versioned(&mut self, document: &str, answer: Result<Vec<Version>, Trouble>) {
        if document == self.document.id {
            self.versions = Some(answer);
        }
    }

    /// The text was changed, or not.
    pub fn rewritten(&mut self, document: &str, answer: Result<(), Trouble>, ui: &mut Ui<'_>) {
        let here = document == self.document.id;
        let Some(draft) = self.draft.as_mut().filter(|draft| here && draft.saving) else {
            let back = self.bringing.take_if(|_| here).is_some();
            match answer {
                Ok(()) if back => {
                    ui.toast("Version restaurée, sans rien supprimer de l'historique");
                }
                Ok(()) => {}
                Err(trouble) => {
                    ui.toast(said(&trouble)).danger();
                }
            }
            if here {
                self.refresh();
            }
            return;
        };
        draft.saving = false;
        match answer {
            Ok(()) => {
                self.draft = None;
                ui.toast("Modifications enregistrées");
                self.refresh();
            }
            Err(trouble) => draft.trouble = Some(said(&trouble)),
        }
    }

    pub fn pictured(&mut self, wanted: &Wanted, answer: Result<Bitmap, Trouble>) {
        self.scans.got(wanted, answer);
    }

    fn view(&self, reading: &Reading) -> View {
        let first = if reading.pictured() { View::Pages } else { View::Text };
        self.view.unwrap_or(first)
    }

    /// Shows one part of it.
    pub fn enter(&mut self, view: View) {
        self.view = Some(view);
        if view == View::Versions {
            self.asks.push(Ask::Versions(self.document.id.clone()));
        }
    }

    /// Writes its text.
    pub fn edit(&mut self) {
        let draft = self.reading().filter(|reading| editable(reading)).map(Draft::of);
        match draft {
            Some(draft) => self.draft = Some(draft),
            None => self.write = self.reading.is_none(),
        }
    }

    /// Declares the screen.
    pub fn show(&mut self, ui: &mut Ui<'_>, works: &mut Works, animations: bool) -> Option<Step> {
        self.saved_as(ui);
        let scale = ui.scale_factor();
        if self.press.as_ref().is_none_or(|(_, made_for)| *made_for != scale) {
            self.press = Press::new(scale).ok().map(|press| (press, scale));
            (self.text, self.preview) = (Laid::default(), Laid::default());
        }
        let mut step = None;
        if self.draft.is_some() {
            ui.key("draft", |ui| self.desk(ui));
        } else if self.making.is_some() {
            step = ui.key("making", |ui| self.making(ui, works, animations));
        } else {
            step = ui.key("reading", |ui| self.page(ui, works));
        }
        if let Some(used) = self.used.take() {
            let name = display_name(&self.document.name).to_string();
            return Some(Step::Chat(used.message(Some(&name)), used.sent()));
        }
        self.question(ui).or(step)
    }

    fn question(&mut self, ui: &mut Ui<'_>) -> Option<Step> {
        if std::mem::take(&mut self.leaving) {
            if !self.busy() {
                self.draft = None;
                return Some(Step::Free(self.called));
            }
            ui.open_dialog("abandon");
        }
        let dialog = ui.alert_dialog("abandon", "Abandonner les modifications ?");
        let dialog = dialog.description("Ce que tu as écrit depuis le dernier enregistrement sera perdu.");
        if dialog.cancel("Continuer d'écrire").confirm("Abandonner").danger().confirmed() {
            self.draft = None;
            // Someone else may have changed it meanwhile.
            self.refresh();
            return Some(Step::Free(self.called));
        }
        None
    }

    // ----------------------------------------------------------------------------- Reading --

    fn page(&mut self, ui: &mut Ui<'_>, works: &mut Works) -> Option<Step> {
        let reading = self.reading.take();
        if reading.is_none() && self.since.elapsed() < SOON {
            ui.request_repaint_after(SOON.saturating_sub(self.since.elapsed()));
            return None;
        }
        let known = reading.as_ref().and_then(|reading| reading.as_deref().ok());
        // In the middle for its text, and the same for the other views: going from one to another
        // moves neither the title nor the column beside it.
        let tall = known.map_or(0.0, |reading| self.height(ui, reading)).max(USUAL);
        let top = ((ui.window_size().1 - tall) / 2.0).max(controls::MARGIN).floor();
        let mut step = None;
        ui.row().fill().pl(40).pr(40.0 - RAIL).gap(controls::GAP).justify_center().items_start().children(
            |ui| {
                ui.column().pt(top + 8.0).children(|ui| {
                    step = self.aside(ui, reading.as_ref().and_then(|reading| reading.as_deref().ok()));
                });
                ui.column().w_fill().h_fill().max_w(controls::COLUMN + RAIL).children(|ui| {
                    let view = match &reading {
                        Some(Ok(reading)) => self.view(reading),
                        _ => View::Text,
                    };
                    let key = (self.document.id.clone(), view);
                    let body = |ui: &mut Ui<'_>| {
                        let shift = crate::elastic::shift(ui);
                        let page = ui.scroll().w_fill().h_fill().pr(RAIL).pt(top).pb(controls::MARGIN);
                        let ((step, held), area) = page.children_with_response(|ui| {
                            ui.column().w_fill().offset(0.0, shift).children_with_response(|ui| {
                                self.heading(ui);
                                match &reading {
                                    None => {
                                        let width = controls::column_width(ui);
                                        ui.column().pt(40).children(|ui| {
                                            crate::skeleton::text(ui, width, 12, "Ouverture…")
                                        });
                                        None
                                    }
                                    Some(Err(trouble)) => {
                                        self.failed(ui, trouble);
                                        None
                                    }
                                    Some(Ok(reading)) => self.body(ui, reading, view, works),
                                }
                            })
                        });
                        crate::elastic::after(ui, &area, &held);
                        step
                    };
                    step = ui.key(key, body).or(step.take());
                });
            },
        );
        // It may have been asked again from its failure, or another one opened.
        if self.reading.is_none() && !matches!(&reading, Some(Err(_)) if !self.asks.is_empty()) {
            let same = match &reading {
                Some(Ok(reading)) => reading.document.id == self.document.id,
                _ => true,
            };
            self.reading = reading.filter(|_| same);
        }
        step
    }

    /// How tall its first view is.
    fn height(&mut self, ui: &Ui<'_>, reading: &Reading) -> f32 {
        if reading.pictured() {
            return f32::INFINITY;
        }
        let width = controls::column_width(ui).min(MEASURE);
        if !reading.written() && !marked(reading) {
            let lines = |text: &str| text.lines().map(|line| 1 + line.len() / 90).sum::<usize>();
            let lines = reading.sheets.iter().map(|sheet| lines(&sheet.page.text) + 2).sum::<usize>();
            return HEAD + lines as f32 * 27.0;
        }
        self.lay(reading, width);
        HEAD + self.text.prose.height
    }

    fn lay(&mut self, reading: &Reading, width: f32) {
        let source = untitled(&reading.extracted_text, display_name(&reading.document.name));
        if let Some((press, _)) = &mut self.press {
            self.text.set(press, source, width);
        }
    }

    fn aside(&mut self, ui: &mut Ui<'_>, reading: Option<&Reading>) -> Option<Step> {
        let mut step = None;
        ui.column().w(ASIDE).children(|ui| {
            let back = if self.path.is_empty() { self.origin.name() } else { "Cours précédent" };
            if controls::button(ui, back, Icon::ArrowLeft, Look::Outlined) {
                match self.path.pop() {
                    Some(before) => {
                        self.open(before);
                        ui.request_repaint();
                    }
                    None => step = Some(Step::Back),
                }
            }
            let Some(reading) = reading.filter(|reading| reading.document.id == self.document.id) else {
                return;
            };
            let mut views = Vec::new();
            if reading.pictured() {
                views.push((View::Pages, "Document", Icon::Gallery, None));
            }
            let text = if reading.written() { "Cours" } else { "Texte" };
            views.push((View::Text, text, Icon::Paper, None));
            views.push((View::Train, "S'entraîner", Icon::Hat, None));
            if reading.written() {
                views.push((View::Sources, "Sources", Icon::Link, Some(reading.citations.len())));
                let versions = reading.version_count.max(1);
                views.push((View::Versions, "Versions", Icon::Clock, Some(versions)));
            }
            views.push((View::Tools, "Outils", Icon::Gear, None));
            let here = self.view(reading);
            let mut chosen = None;
            ui.column().w_fill().pt(28).children(|ui| {
                ui.column().w_fill().gap(controls::STEP).children(|ui| {
                    let at = views.iter().position(|(view, ..)| *view == here).unwrap_or(0);
                    controls::mark(ui, at, (ASIDE, controls::ENTRY));
                    for (view, name, icon, count) in views {
                        if controls::entry(ui, name, icon, count, view == here) && view != here {
                            chosen = Some(view);
                        }
                    }
                });
            });
            if let Some(view) = chosen {
                self.enter(view);
                ui.request_repaint();
            }
            ui.column().w_fill().pt(20).gap(8).children(|ui| {
                let label = if reading.written() { "Modifier" } else { "Corriger le texte" };
                if editable(reading) && controls::button(ui, label, Icon::Pen, Look::Outlined) {
                    self.draft = Some(Draft::of(reading));
                    ui.request_repaint();
                }
                let doubtful =
                    matches!(reading.document.extraction_status.as_deref(), Some("failed" | "weak"));
                if doubtful && !reading.written() {
                    let label = "Revoir les passages douteux";
                    if controls::press(ui, label, None, Look::Small).clicked() {
                        step = Some(Step::Correct(reading.document.clone()));
                    }
                }
            });
        });
        step
    }

    fn heading(&self, ui: &mut Ui<'_>) {
        let name = display_name(&self.document.name).to_string();
        let title = ui.text(&name).font(look::display()).aria_role(Role::Heading);
        let (size, line) = if name.chars().count() > 34 { (38, 46) } else { (52, 60) };
        title.text_size(size).line_height(line);
        ui.column().w_fill().pt(12).children(|ui| {
            ui.text(description(&self.document)).muted().text_size(17).line_height(26);
        });
    }

    fn failed(&mut self, ui: &mut Ui<'_>, trouble: &Trouble) {
        ui.column().w_fill().pt(40).gap(18).children(|ui| {
            ui.text(&trouble.text).text_color(look::BAD).line_height(22);
            if controls::button(ui, "Réessayer", Icon::Play, Look::Outlined) {
                self.asks.push(Ask::Read(self.document.id.clone()));
                self.since = Instant::now();
                ui.request_repaint();
            }
        });
    }

    fn body(&mut self, ui: &mut Ui<'_>, reading: &Reading, view: View, works: &mut Works) -> Option<Step> {
        match view {
            View::Pages => self.pages(ui, reading),
            View::Text => self.words(ui, reading),
            View::Train => return self.train(ui, works),
            View::Sources => self.sources(ui, reading),
            View::Versions => self.history(ui, reading),
            View::Tools => self.tools(ui, reading, works),
        }
        None
    }

    fn words(&mut self, ui: &mut Ui<'_>, reading: &Reading) {
        let width = controls::column_width(ui).min(MEASURE);
        let empty = match reading.written() {
            true => untitled(&reading.extracted_text, display_name(&reading.document.name)).trim().is_empty(),
            false => reading.sheets.iter().all(|sheet| sheet.page.text.trim().is_empty()),
        };
        ui.column().w_fill().max_w(MEASURE).pt(40).children(|ui| {
            if empty {
                let (title, note) = match reading.written() {
                    true => ("Ce cours est encore vide", "Écris-le avec « Modifier »."),
                    false => (
                        "Aucun texte n'a été lu",
                        "Relance la lecture depuis « Outils », ou écris-le toi-même avec « Corriger le texte ».",
                    ),
                };
                ui.text(title).text_size(17);
                ui.column().pt(8).children(|ui| ui.text(note).muted().line_height(22).response());
                return;
            }
            if reading.written() || marked(reading) {
                self.lay(reading, width);
                self.used = self.text.show(ui, TEXT, &mut self.selection).or(self.used.take());
                return;
            }
            let pages = reading.sheets.len();
            self.sheets.resize_with(pages, Laid::default);
            for (at, sheet) in reading.sheets.iter().enumerate() {
                let text = sheet.page.text.trim();
                if let Some((press, _)) = &mut self.press
                    && !text.is_empty()
                {
                    self.sheets[at].set_plain(press, text, width);
                }
                let (laid, selection) = (&self.sheets[at], &mut self.selection);
                let mut used = None;
                ui.key(sheet.page.page_number, |ui| {
                    ui.column().w_fill().pb(40).gap(14).children(|ui| {
                        if pages > 1 {
                            folio(ui, sheet.page.page_number, pages);
                        }
                        match text {
                            "" => {
                                ui.text("Rien n'a été lu sur cette page.").muted();
                            }
                            _ => used = laid.show(ui, PAGE + at as u32, selection),
                        }
                    });
                });
                self.used = used.or(self.used.take());
            }
        });
    }

    fn pages(&mut self, ui: &mut Ui<'_>, reading: &Reading) {
        let count = reading.document.page_count.unwrap_or(0).max(reading.sheets.len() as u32).max(1);
        let (width, room) = (controls::column_width(ui), ui.window_size().1);
        let (mut shown, mut again) = (Vec::new(), None);
        ui.column().w_fill().pt(40).gap(32).children(|ui| {
            for page in 1..=count {
                let height = (width * self.scans.shape(page)).round();
                let (_, place) = ui.column().w(width).children_with_response(|ui| {
                    if count > 1 {
                        ui.column().w_fill().pb(12).children(|ui| folio(ui, page, count as usize));
                    }
                    if sheet(ui, &self.scans, page, (width, height)) {
                        again = Some(page);
                    }
                });
                if self.goal == Some(page) {
                    ui.scroll_into_view(&place);
                    // The heights are sure once it is drawn.
                    self.goal = self.goal.filter(|page| self.scans.page(*page).is_none());
                }
                let rect = place.rect();
                if rect.h > 0.0 && rect.y < room && rect.y + rect.h > 0.0 {
                    shown.push(page);
                }
            }
        });
        if let Some(page) = again {
            self.scans.again(page);
            ui.request_repaint();
        }
        let first = shown.first().copied().unwrap_or(1);
        let shown = first..=shown.last().copied().unwrap_or(first);
        let dots = width * ui.scale_factor();
        let turned = |page: u32| reading.sheets.get(page as usize - 1).map_or(0, |sheet| sheet.turned);
        self.asks.extend(self.scans.look(&reading.document.id, dots, shown, count, turned));
    }

    fn train(&mut self, ui: &mut Ui<'_>, works: &mut Works) -> Option<Step> {
        let mut step = None;
        part(ui, "S'entraîner sur ce cours", "QuickNote n'utilise que ce document pour écrire les questions");
        for (kind, name, what) in [
            (Kind::Quiz, "Un QCM", "4 questions, corrigées et expliquées"),
            (Kind::Written, "Des questions écrites", "4 questions où tu réponds avec tes mots"),
            (Kind::Flashcards, "Des flashcards", "8 cartes à retenir"),
        ] {
            let work = works::derive(&self.document.id, kind);
            let task = works.find(&work).cloned();
            let made = match task.as_ref().map(|task| &task.state) {
                Some(State::Done(Some(document))) => Some(document.clone()),
                _ => None,
            };
            let note = match (&task, &made) {
                (_, Some(document)) => format!("Prêt : {}", display_name(&document.name)),
                (Some(task), _) => task.says(),
                _ => what.into(),
            };
            ui.key(name, |ui| match made {
                Some(document) => {
                    let (opened, _) = controls::line(ui, name, &note, |ui| {
                        controls::press(ui, "Ouvrir", None, Look::Small).clicked()
                    });
                    if opened {
                        step = Some(Step::Deck(document));
                    }
                }
                None => {
                    let label = match &task {
                        Some(task) if task.active() => "Suivre",
                        Some(task) if task.retries() => "Réessayer",
                        _ => "Créer",
                    };
                    let (clicked, _) = controls::line(ui, name, &note, |ui| {
                        controls::press(ui, label, None, Look::Small).clicked()
                    });
                    if clicked {
                        match &task {
                            Some(task) if task.active() => {}
                            Some(task) if task.retries() => works.retry(task.ticket),
                            _ => works.ask(work.clone()),
                        }
                        self.making = Some(Making { work, kind, since: Instant::now() });
                        ui.request_repaint();
                    }
                }
            });
        }
        step
    }

    /// The page of questions or cards being made: it opens them once they are ready.
    fn making(&mut self, ui: &mut Ui<'_>, works: &mut Works, animations: bool) -> Option<Step> {
        let making = self.making.as_ref()?;
        let Some(task) = works.find(&making.work).cloned() else {
            // Stopped: back to the course.
            self.making = None;
            ui.request_repaint();
            return None;
        };
        match &task.state {
            State::Done(Some(document)) => {
                self.making = None;
                return Some(Step::Deck(document.clone()));
            }
            State::Done(None) => {
                self.making = None;
                ui.request_repaint();
                return None;
            }
            _ => {}
        }
        let (kind, since) = (making.kind, making.since);
        let failed = match &task.state {
            State::Failed(trouble) => Some(trouble.text.clone()),
            _ => None,
        };
        let (title, what) = match (kind, failed.is_some()) {
            (Kind::Quiz, false) => ("Ton QCM s'écrit", "4 questions, corrigées et expliquées"),
            (Kind::Written, false) => ("Tes questions s'écrivent", "4 questions où tu réponds avec tes mots"),
            (Kind::Flashcards, false) => ("Tes flashcards s'écrivent", "8 cartes à retenir"),
            (Kind::Quiz, true) => ("Le QCM n'a pas pu être écrit", ""),
            (Kind::Written, true) => ("Les questions n'ont pas pu être écrites", ""),
            (Kind::Flashcards, true) => ("Les flashcards n'ont pas pu être écrites", ""),
        };
        let name = display_name(&self.document.name).to_string();
        let (mut back, mut stop, mut again) = (false, false, false);
        controls::centered(ui, |ui| {
            ui.column().w_fill().items_center().children(|ui| {
                if failed.is_none() {
                    ui.column().pb(44).children(|ui| making::drawing(ui, kind, since, animations));
                }
                let heading = ui.text(title).font(look::display()).aria_role(Role::Heading);
                heading.text_size(44).line_height(52);
                ui.column().pt(14).max_w(560).items_center().children(|ui| {
                    ui.text(format_args!("À partir de « {name} »")).muted().text_size(17).line_height(26);
                    if !what.is_empty() {
                        ui.text(what).muted().text_size(15).line_height(24);
                    }
                });
                ui.column().pt(18).max_w(560).items_center().children(|ui| match &failed {
                    Some(trouble) => {
                        ui.text(trouble).text_color(look::BAD).line_height(22);
                    }
                    None => {
                        let said = match task.stopping() {
                            true => "Arrêt en cours…".to_string(),
                            false => format!("Depuis {}", making::lasted(since)),
                        };
                        ui.text(said).text_color(look::SOFT).text_size(14).line_height(20);
                    }
                });
                ui.row().pt(32).gap(12).children(|ui| match failed.is_some() {
                    true => {
                        again = controls::press(ui, "Réessayer", None, Look::Filled).clicked();
                        back = controls::press(ui, "Revenir au cours", None, Look::Outlined).clicked();
                    }
                    false => {
                        back = controls::press(ui, "Revenir au cours", None, Look::Outlined).clicked();
                        ui.row().disabled(task.stopping()).children(|ui| {
                            stop = controls::press(ui, "Arrêter", None, Look::Outlined).clicked();
                        });
                    }
                });
            });
        });
        if failed.is_none() && !animations {
            // The time it has taken, second by second.
            ui.request_repaint_after(Duration::from_secs(1));
        }
        if again {
            works.retry(task.ticket);
            if let Some(making) = &mut self.making {
                making.since = Instant::now();
            }
        } else if stop {
            works.leave(task.ticket);
        } else if back {
            // It goes on meanwhile, and the line of the course says so; a failure is put away.
            if failed.is_some() {
                works.leave(task.ticket);
            }
            self.making = None;
        } else if ui.key_pressed(cpui::Key::Escape) {
            self.making = None;
        }
        if again || stop || back {
            ui.request_repaint();
        }
        None
    }

    fn sources(&mut self, ui: &mut Ui<'_>, reading: &Reading) {
        part(ui, "Sources utilisées", "Ce sur quoi ce cours s'appuie");
        if reading.citations.is_empty() {
            ui.column().pt(20).children(|ui| ui.text("Aucune source liée à ce cours.").muted().response());
        }
        let (mut opened, mut page) = (None, None);
        for (i, source) in reading.citations.iter().enumerate() {
            let local = source.document_id.as_ref().filter(|_| source.available);
            let (icon, note) = match (local, &source.url) {
                (Some(_), _) => (Icon::Paper, "Dans tes cours"),
                (None, Some(url)) => (Icon::Link, url.as_str()),
                (None, None) => (Icon::Search, "À chercher sur Internet"),
            };
            if ui.key(i, |ui| controls::idea(ui, icon, &source.name(), note)) {
                match local {
                    Some(id) => {
                        page = source.page_number;
                        let name = source.document_name.clone().unwrap_or_else(|| source.name());
                        opened = Some(Document { id: id.clone(), name, ..Document::default() });
                    }
                    None => source.address().iter().for_each(|address| controls::browse(address)),
                }
            }
        }
        if let Some(document) = opened.filter(|document| document.id != self.document.id) {
            let here = self.document.clone();
            self.open(document);
            self.path.push(here);
            self.at(page);
            ui.request_repaint();
        }
    }

    fn history(&mut self, ui: &mut Ui<'_>, reading: &Reading) {
        part(ui, "Historique", "Revenir à une version en crée une nouvelle : rien n'est supprimé");
        let versions = match &self.versions {
            None => {
                let width = controls::column_width(ui);
                ui.column()
                    .pt(20)
                    .children(|ui| crate::skeleton::list(ui, width, 3, "Chargement de l'historique…"));
                return;
            }
            Some(Err(trouble)) => {
                let text = trouble.text.clone();
                ui.column().pt(20).children(|ui| ui.text(text).text_color(look::BAD).response());
                return;
            }
            Some(Ok(versions)) => versions,
        };
        let mut asked = None;
        for version in versions {
            let reason = match version.reason.as_str() {
                _ if version.current => "Version actuelle",
                "restore" => "Version restaurée",
                "original" => "Version initiale",
                _ => "Modification",
            };
            let length = many(version.character_count, "caractère");
            let note = [reason, &local_date(&version.created_at), &length].join(", ");
            let title = format!("Version {}", version.version);
            ui.key(&version.id, |ui| {
                let (back, _) = controls::line(ui, &title, &note, |ui| {
                    let free = self.bringing.is_none() && !version.current;
                    free && controls::press(ui, "Restaurer", None, Look::Small).clicked()
                });
                if back {
                    ui.open_dialog("restore");
                    asked = Some(version.id.clone());
                }
            });
        }
        let chosen = ui.local_mut("restored", String::new, |slot| {
            if let Some(id) = asked {
                *slot = id;
            }
            slot.clone()
        });
        let dialog = ui.alert_dialog("restore", "Restaurer cette version ?");
        let dialog = dialog.description("Le texte actuel reste dans l'historique : tu pourras y revenir.");
        if dialog.cancel("Annuler").confirm("Restaurer").confirmed() {
            let (document, version) = (self.document.id.clone(), reading.content_version);
            self.bringing = Some(chosen.clone());
            self.asks.push(Ask::Bring { document, back: chosen, version });
        }
    }

    fn tools(&mut self, ui: &mut Ui<'_>, reading: &Reading, works: &mut Works) {
        let written = reading.written();
        part(ui, "Outils", if written { "Ce cours sur ton ordinateur" } else { "Le fichier et sa lecture" });
        let (title, note) = match written {
            true => ("Enregistrer une copie", "Le texte du cours, en Markdown"),
            false => ("Enregistrer une copie", "Le fichier tel que tu l'as importé"),
        };
        let (save, _) = controls::line(ui, title, note, |ui| {
            controls::press(ui, "Enregistrer", None, Look::Small).clicked()
        });
        if save {
            let dialog =
                FileDialog::save_file().title("Enregistrer une copie").file_name(&reading.document.name);
            ui.show_file_dialog("copy", dialog);
        }
        if written {
            let note = "Des pages A4 prêtes à imprimer";
            let (save, _) = controls::line(ui, "Enregistrer en PDF", note, |ui| {
                controls::press(ui, "Créer le PDF", None, Look::Small).clicked()
            });
            if save {
                ask_paper(ui, &reading.document);
            }
        }
        if !written {
            let work = Work::Reextract(self.document.id.clone());
            let task = works.find(&work).cloned();
            let note = match &task {
                Some(task) => task.says(),
                None => "Utile si le texte est incomplet. Tes corrections sont gardées".into(),
            };
            let labels = ("Relancer la lecture", note.as_str(), "Relancer");
            ui.key("reextract", |ui| run(ui, works, &work, task.as_ref(), labels));
        }
        if reading.pictured() {
            let work = Work::Vision(self.document.id.clone());
            let task = works.find(&work).cloned();
            let note = match &task {
                Some(task) => task.says(),
                None => "Google Gemini reçoit le fichier et réécrit le texte, schémas compris".into(),
            };
            let labels = ("Analyse visuelle", note.as_str(), "Analyser");
            ui.key("vision", |ui| run(ui, works, &work, task.as_ref(), labels));
        }
        let work = Work::Reindex(self.document.id.clone());
        let task = works.find(&work).cloned();
        let note = match (&task, &reading.rag_last_error, reading.rag_chunk_count.unwrap_or(0)) {
            (Some(task), ..) => task.says(),
            (None, Some(error), _) if !error.is_empty() => error.clone(),
            (_, _, 0) => "Aucun passage prêt pour le Chat".into(),
            (_, _, 1) => "1 passage prêt pour le Chat".into(),
            (_, _, count) => format!("{count} passages prêts pour le Chat"),
        };
        let labels = ("Actualiser la recherche", note.as_str(), "Actualiser");
        ui.key("reindex", |ui| run(ui, works, &work, task.as_ref(), labels));
    }

    /// The place chosen for a copy.
    fn saved_as(&mut self, ui: &mut Ui<'_>) {
        if let Some(to) = paper_place(ui)
            && let Some(reading) = self.reading()
        {
            let name = display_name(&reading.document.name);
            let text = untitled(&reading.extracted_text, name).into();
            let (title, note) = (name.into(), description(&reading.document));
            self.asks.push(Ask::Paper { title, note, text, to });
        }
        match ui.file_dialog_outcome("copy") {
            Some(FileDialogOutcome::Chosen([path, ..])) => {
                let to = with_format(path.clone(), &self.document.name);
                let text = self.reading().filter(|reading| reading.written());
                let text = text.map(|reading| reading.extracted_text.clone());
                self.asks.push(match text {
                    Some(text) => Ask::Export(text, to),
                    None => Ask::Copy(self.document.id.clone(), to),
                });
            }
            Some(FileDialogOutcome::Unavailable) => {
                ui.toast("Windows n'a pas pu ouvrir le choix de fichier").danger();
            }
            _ => {}
        }
    }

    // ----------------------------------------------------------------------------- Writing --

    /// The text on the left; on the right what it gives, or the page it was read from.
    fn desk(&mut self, ui: &mut Ui<'_>) {
        let Some(mut draft) = self.draft.take() else { return };
        let reading = self.reading.take();
        let known = reading.as_ref().and_then(|reading| reading.as_deref().ok());
        let (pictured, written) = known.map_or((false, true), |r| (r.pictured(), r.written()));
        let (mut cancel, mut save) = (false, ui.shortcut_pressed(Shortcut::command('s')));
        let ready = draft.changed() && !draft.saving;
        ui.column().fill().px(40).pt(32).pb(32).gap(20).children(|ui| {
            ui.row().w_fill().gap(12).items_center().children(|ui| {
                ui.column().w_fill().gap(2).children(|ui| {
                    let name = display_name(&self.document.name).to_string();
                    let title = ui.text(&name).font(look::display()).aria_role(Role::Heading);
                    title.text_size(30).line_height(38).truncate();
                    let (note, ink) = match &draft.trouble {
                        Some(text) => (text.as_str(), look::BAD),
                        None if written => ("Markdown : # titre, **gras**, - liste, $formule$", look::SOFT),
                        None => ("Corrige ce qui a été mal lu", look::SOFT),
                    };
                    ui.text(note).text_size(14).line_height(20).text_color(ink);
                });
                if draft.pages.len() > 1 {
                    turn_pages(ui, &mut draft);
                }
                cancel = controls::press(ui, "Annuler", None, Look::Outlined).clicked();
                let label = if draft.saving { "Enregistrement…" } else { "Enregistrer" };
                save |= controls::go(ui, label, None, ready);
            });
            ui.row().w_fill().h_fill().gap(40).items_start().children(|ui| {
                let (at, number) = (draft.at, draft.pages[draft.at].page_number);
                let pane = (ui.window_size().0 - controls::BAR - 80.0 - 40.0) / 2.0;
                let panel = ui.column().w(pane).h_fill().px(20).py(16).rounded(12);
                panel.bg(look::CREAM.alpha(0.045)).border(1, look::CREAM.alpha(0.16)).children(|ui| {
                    ui.key(number, |ui| {
                        let saving = draft.saving;
                        let text = ui.textarea(&mut draft.pages[at].text).unframed().max_length(LONGEST);
                        let text = if saving { text.read_only() } else { text };
                        let label = if written { "Texte du cours" } else { "Texte de la page" };
                        text.w_fill().h_fill().aria_label(label).autofocus().response();
                    });
                });
                ui.key(("beside", number), |ui| {
                    let wide = (pane - RAIL).floor();
                    ui.scroll().w(pane).h_fill().pr(RAIL).children(|ui| match pictured {
                        true => self.beside(ui, known, number, wide),
                        false => {
                            if let Some((press, _)) = &mut self.press {
                                self.preview.set(press, &draft.pages[at].text, wide);
                            }
                            self.used =
                                self.preview.show(ui, PREVIEW, &mut self.selection).or(self.used.take());
                        }
                    });
                });
            });
        });
        if save && ready {
            draft.saving = true;
            draft.trouble = None;
            let (document, version) = (self.document.id.clone(), draft.version);
            self.asks.push(match written {
                true => Ask::SaveText { document, text: draft.pages[0].text.clone(), version },
                false => Ask::SavePages { document, pages: draft.pages.clone(), version },
            });
            ui.request_repaint();
        }
        if cancel && !draft.saving {
            (self.leaving, self.called) = (true, false);
        }
        (self.draft, self.reading) = (Some(draft), self.reading.take().or(reading));
    }

    fn beside(&mut self, ui: &mut Ui<'_>, reading: Option<&Reading>, page: u32, width: f32) {
        let Some(reading) = reading else { return };
        let height = (width * self.scans.shape(page)).round();
        if sheet(ui, &self.scans, page, (width, height)) {
            self.scans.again(page);
            ui.request_repaint();
        }
        let count = reading.sheets.len() as u32;
        let turned = |page: u32| reading.sheets.get(page as usize - 1).map_or(0, |sheet| sheet.turned);
        let dots = width * ui.scale_factor();
        self.asks.extend(self.scans.look(&reading.document.id, dots, page..=page, count, turned));
    }

    pub fn paint(&mut self, tag: u32, frame: &mut Frame<'_>, rect: Rect, room: f32) {
        match tag {
            TEXT => self.text.paint(TEXT, &self.selection, frame, rect, room),
            PREVIEW => self.preview.paint(PREVIEW, &self.selection, frame, rect, room),
            PAGE.. => {
                if let Some(laid) = self.sheets.get((tag - PAGE) as usize) {
                    laid.paint(tag, &self.selection, frame, rect, room);
                }
            }
            _ => {}
        }
    }
}

/// A page as it is, or what is known of it. Returns whether to ask for it again.
pub fn sheet(ui: &mut Ui<'_>, scans: &Scans, page: u32, (width, height): (f32, f32)) -> bool {
    let mut again = false;
    match scans.page(page) {
        Some(Ok(picture)) => {
            ui.image(picture).w(width).h(height).alt(format_args!("Page {page}"));
        }
        held => {
            let plate = ui.column().w(width).h(height).rounded(4).bg(look::CREAM.alpha(0.05));
            plate.items_center().justify_center().gap(14).children(|ui| match held {
                Some(Err(trouble)) => {
                    ui.text(&trouble.text).text_color(look::BAD).line_height(22);
                    again = controls::press(ui, "Réessayer", None, Look::Small).clicked();
                }
                _ => {
                    ui.text("Ouverture de la page…").muted();
                }
            });
        }
    }
    again
}

/// Whether its text can be written: a deck has its own questions, a file needs its pages.
fn editable(reading: &Reading) -> bool {
    match reading.written() {
        true => !matches!(reading.document.artifact_type.as_deref(), Some("flashcards" | "quiz" | "written")),
        false => !reading.sheets.is_empty(),
    }
}

/// Whether its text is written in Markdown.
fn marked(reading: &Reading) -> bool {
    reading.document.name.to_lowercase().ends_with(".md")
}

/// A text without its first title, when it only says the name that is already above it.
pub fn untitled<'t>(text: &'t str, name: &str) -> &'t str {
    let start = text.trim_start();
    let (first, rest) = start.split_once('\n').unwrap_or((start, ""));
    let title = first.strip_prefix("# ").map(str::trim);
    if title.is_some_and(|title| title.to_lowercase() == name.trim().to_lowercase()) { rest } else { text }
}

/// Why it was not changed, in words that say what to do.
fn said(trouble: &Trouble) -> String {
    if trouble.code.contains("VERSION_CONFLICT") {
        return "Ce document a changé entre-temps. Copie ton texte, puis annule pour voir la dernière version."
            .into();
    }
    trouble.text.clone()
}

/// Asks where to put a document on paper.
pub fn ask_paper(ui: &mut Ui<'_>, document: &Document) {
    let name = format!("{}.pdf", display_name(&document.name));
    let dialog = FileDialog::save_file().title("Enregistrer en PDF").file_name(&name);
    ui.show_file_dialog("paper", dialog.filter("Document PDF", &["pdf"]));
}

/// The place chosen for it, once.
pub fn paper_place(ui: &mut Ui<'_>) -> Option<PathBuf> {
    match ui.file_dialog_outcome("paper")? {
        FileDialogOutcome::Chosen([path, ..]) => Some(with_format(path.clone(), "cours.pdf")),
        FileDialogOutcome::Unavailable => {
            ui.toast("Windows n'a pas pu ouvrir le choix de fichier").danger();
            None
        }
        _ => None,
    }
}

/// The format of the document, when the name given to its copy has none.
fn with_format(to: PathBuf, name: &str) -> PathBuf {
    match (to.extension(), name.strip_prefix(display_name(name))) {
        (None, Some(format)) if !format.is_empty() => {
            let mut whole = to.into_os_string();
            whole.push(format);
            whole.into()
        }
        _ => to,
    }
}

fn folio(ui: &mut Ui<'_>, page: u32, pages: usize) {
    ui.text(format_args!("Page {page} sur {pages}")).muted().text_size(14).line_height(20);
}

/// The name of a part of the document, and a word about it.
fn part(ui: &mut Ui<'_>, name: &str, note: &str) {
    controls::group(ui, name);
    ui.column().w_fill().pt(14).pb(6).children(|ui| ui.text(note).muted().line_height(22).response());
}

/// A line about something the server does: begins it, stops it, or tries again.
fn run(
    ui: &mut Ui<'_>,
    works: &mut Works,
    work: &Work,
    task: Option<&Task>,
    (title, note, begin): (&str, &str, &str),
) {
    let label = match task {
        Some(task) if task.active() => "Arrêter",
        Some(task) if task.retries() => "Réessayer",
        _ => begin,
    };
    let (clicked, _) =
        controls::line(ui, title, note, |ui| controls::press(ui, label, None, Look::Small).clicked());
    if !clicked {
        return;
    }
    match task {
        Some(task) if task.active() => works.leave(task.ticket),
        Some(task) if task.retries() => works.retry(task.ticket),
        _ => works.ask(work.clone()),
    }
    ui.request_repaint();
}

fn turn_pages(ui: &mut Ui<'_>, draft: &mut Draft) {
    let last = draft.pages.len() - 1;
    ui.row().gap(8).items_center().children(|ui| {
        if controls::arrow(ui, "Page précédente", Icon::ArrowLeft, draft.at > 0) {
            draft.at -= 1;
            ui.request_repaint();
        }
        ui.text(format_args!("Page {} sur {}", draft.pages[draft.at].page_number, last + 1)).text_size(14);
        if controls::arrow(ui, "Page suivante", Icon::ArrowRight, draft.at < last) {
            draft.at += 1;
            ui.request_repaint();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_is_not_said_twice() {
        let text = "\n# Les figures de style\n\nLa métaphore.";
        assert_eq!(untitled(text, "Les figures de style").trim(), "La métaphore.");
        assert_eq!(untitled(text, "Autre chose"), text);
        assert_eq!(untitled("# Seul", "Seul"), "");
    }

    #[test]
    fn a_copy_keeps_its_format() {
        let copy = |to: &str, name: &str| with_format(PathBuf::from(to), name);
        assert_eq!(copy("a/Copie", "Cours.pdf"), PathBuf::from("a/Copie.pdf"));
        assert_eq!(copy("a/Copie.pdf", "Cours.pdf"), PathBuf::from("a/Copie.pdf"));
        assert_eq!(copy("a/Copie", "Sans format"), PathBuf::from("a/Copie"));
    }

    #[test]
    fn what_is_written_is_not_lost_in_silence() {
        let document = Document { id: "d".into(), ..Document::default() };
        let mut reader = Reader::new(document.clone(), Origin::Courses).writing();
        let reading = Reading {
            document: Document { artifact_type: Some("manual-course".into()), ..document },
            extracted_text: "# Titre".into(),
            content_version: 3,
            ..Reading::default()
        };
        reader.read("autre", Ok(Box::new(reading.clone())));
        assert!(reader.reading().is_none(), "not this document");
        reader.read("d", Ok(Box::new(reading.clone())));
        assert_eq!((reader.written(), reader.busy()), (Some("# Titre"), false));
        reader.draft.as_mut().unwrap().pages[0].text.push_str(" changé");
        assert!(reader.busy());
        // Read again meanwhile: what is written stays, over the version it was written from.
        reader.read("d", Ok(Box::new(Reading { content_version: 4, ..reading })));
        assert_eq!(reader.written(), Some("# Titre changé"));
        assert_eq!(reader.draft.as_ref().unwrap().version, 3);
    }
}
