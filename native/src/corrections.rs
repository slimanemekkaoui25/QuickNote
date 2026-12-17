//! « Textes à relire »: the passages the automatic reading was not sure of, each beside its place
//! on the page.

use std::time::{Duration, Instant};

use cpui::accesskit::Role;
use cpui::{Bitmap, Color, CursorIcon, Key, Rect, Shortcut, Ui};

use crate::api::{Ask, Document, Trouble, Wanted};
use crate::controls::{self, ASIDE, Look, RAIL, many};
use crate::deck::{Origin, display_name};
use crate::doubt::{Bench, Doubt, Verdict, Zone};
use crate::icons::Icon;
use crate::look;
use crate::reader::sheet;
use crate::scans::Scans;

/// How wide what is said of a passage is.
const PANEL: f32 = 380.0;
/// What it usually takes in height: it stays in the middle without moving from one to the next.
const USUAL: f32 = 350.0;
/// What is above and below the page.
const AROUND: f32 = 112.0;
/// A page is kept finer than it is drawn: its passages are looked at closely.
const FINE: f32 = 1500.0;
/// What is written is kept once the hand stops.
const PAUSE: Duration = Duration::from_millis(700);
const LONGEST: usize = 20_000;
/// The server finds the passages a moment after it starts: until then the list is read again.
const AGAIN: Duration = Duration::from_secs(2);
const SETTLED: Duration = Duration::from_secs(8);

/// What leads out of the screen.
#[derive(Debug, Clone, PartialEq)]
pub enum Way {
    /// To its whole text, to be written.
    Read(Box<Document>),
    /// To the document it was opened from.
    Back,
}

#[derive(Default)]
pub struct Corrections {
    queue: Option<Result<Vec<Doubt>, Trouble>>,
    /// When the list last came, and first did.
    read: Option<Instant>,
    begun: Option<Instant>,
    /// Shows what was already read again.
    done: bool,
    sitting: Option<Sitting>,
    /// The passages whose decisions the server has not answered, once for each.
    awaited: Vec<String>,
    asks: Vec<Ask>,
}

/// A document being read again.
struct Sitting {
    document: Document,
    origin: Origin,
    bench: Option<Result<Box<Bench>, Trouble>>,
    at: usize,
    /// What is being written for the passage at hand, and since when it is not kept.
    text: String,
    typed: Option<Instant>,
    writing: bool,
    /// The passage has to come into view.
    seek: bool,
    scans: Scans,
    /// The passage seen closely, and which one it is.
    close: Option<((String, u32), Bitmap)>,
}

impl Sitting {
    fn zones(&self) -> &[Zone] {
        match &self.bench {
            Some(Ok(bench)) => &bench.zones,
            _ => &[],
        }
    }

    fn zone(&self) -> Option<&Zone> {
        self.zones().get(self.at)
    }

    /// What is written and not kept yet.
    fn flush(&mut self) -> Option<Ask> {
        self.typed.take()?;
        let zone = self.zone()?.id.clone();
        if let Some(Ok(bench)) = &mut self.bench {
            bench.zones[self.at].correction_text = self.text.clone();
        }
        Some(Ask::Jot { zone, text: self.text.clone() })
    }

    fn turn(&mut self, at: usize) {
        self.at = at;
        self.text = self.zone().map(|zone| zone.text().to_string()).unwrap_or_default();
        self.seek = true;
    }

    /// The next passage to decide, after this one or else from the start.
    fn next(&self) -> Option<usize> {
        let zones = self.zones();
        let mut order = (self.at + 1..zones.len()).chain(0..self.at.min(zones.len()));
        order.find(|at| !zones[*at].decided())
    }
}

impl Corrections {
    pub fn take_asks(&mut self) -> Vec<Ask> {
        std::mem::take(&mut self.asks)
    }

    /// Reads the list again, and the document on the bench.
    pub fn refresh(&mut self) {
        self.asks.push(Ask::Doubts);
        if let Some(sitting) = &self.sitting {
            self.asks.push(Ask::Bench(sitting.document.id.clone()));
        }
    }

    /// Keeps at once what is being written: the person goes elsewhere.
    pub fn flush(&mut self) {
        self.asks.extend(self.sitting.as_mut().and_then(Sitting::flush));
    }

    /// Back to the list.
    pub fn close(&mut self) {
        self.flush();
        self.sitting = None;
    }

    pub fn open(&mut self, document: Document, origin: Origin) {
        self.close();
        self.asks.push(Ask::Bench(document.id.clone()));
        self.sitting = Some(Sitting {
            document,
            origin,
            bench: None,
            at: 0,
            text: String::new(),
            typed: None,
            writing: false,
            seek: false,
            scans: Scans::default(),
            close: None,
        });
    }

    /// Where the document on the bench was opened from.
    pub fn origin(&self) -> Option<Origin> {
        Some(self.sitting.as_ref()?.origin)
    }

    pub fn queue(&self) -> Option<&[Doubt]> {
        self.queue.as_ref()?.as_deref().ok()
    }

    pub fn bench(&self) -> Option<&Bench> {
        self.sitting.as_ref()?.bench.as_ref()?.as_deref().ok()
    }

    /// The passage at hand, and what is written for it.
    pub fn zone(&self) -> Option<(&Zone, &str)> {
        let sitting = self.sitting.as_ref()?;
        Some((sitting.zone()?, &sitting.text))
    }

    pub fn scans(&self) -> Option<&Scans> {
        Some(&self.sitting.as_ref()?.scans)
    }

    pub fn filled(&mut self, answer: Result<Vec<Doubt>, Trouble>) {
        self.read = Some(Instant::now());
        self.begun = self.begun.or(self.read);
        if answer.is_ok() || self.queue().is_none() {
            self.queue = Some(answer);
        }
    }

    pub fn benched(&mut self, document: &str, answer: Result<Box<Bench>, Trouble>) {
        let Some(sitting) = self.sitting.as_mut().filter(|sitting| sitting.document.id == document) else {
            return;
        };
        let here = sitting.zone().map(|zone| zone.id.clone());
        if answer.is_err() && here.is_some() {
            return;
        }
        sitting.bench = Some(answer);
        let zones = sitting.zones();
        let same = here.and_then(|id| zones.iter().position(|zone| zone.id == id));
        match same {
            // What is being written stays, over what the server knew of it.
            Some(at) if sitting.typed.is_some() => sitting.at = at,
            Some(at) => {
                sitting.turn(at);
                sitting.seek = false;
            }
            None => {
                let first = zones.iter().position(|zone| !zone.decided()).unwrap_or(0);
                sitting.typed = None;
                sitting.turn(first);
            }
        }
    }

    pub fn judged(&mut self, zone: &str, answer: Result<Box<Zone>, Trouble>, ui: &mut Ui<'_>) {
        if let Some(at) = self.awaited.iter().position(|awaited| awaited == zone) {
            self.awaited.remove(at);
        }
        match answer {
            // Decided otherwise since: what comes next says it.
            Ok(_) if self.awaited.iter().any(|awaited| awaited == zone) => {}
            Ok(known) => {
                let Some(Sitting { bench: Some(Ok(bench)), .. }) = &mut self.sitting else { return };
                if let Some(slot) = bench.zones.iter_mut().find(|held| held.id == zone) {
                    *slot = *known;
                }
            }
            Err(trouble) => {
                ui.toast(trouble.text).danger();
                // What was shown as done is not.
                self.refresh();
            }
        }
    }

    pub fn pictured(&mut self, wanted: &Wanted, answer: Result<Bitmap, Trouble>) {
        if let Some(sitting) = &mut self.sitting {
            sitting.scans.got(wanted, answer);
        }
    }

    pub fn show(&mut self, ui: &mut Ui<'_>) -> Option<Way> {
        if self.sitting.is_some() {
            return ui.key("bench", |ui| self.sit(ui));
        }
        if let Some(document) = ui.key("doubts", |ui| self.list(ui)) {
            self.open(document, Origin::Corrections);
            ui.request_repaint();
        }
        None
    }

    // -------------------------------------------------------------------------------- List --

    fn list(&mut self, ui: &mut Ui<'_>) -> Option<Document> {
        if let Some(read) = self.read.filter(|_| self.begun.is_some_and(|at| at.elapsed() < SETTLED)) {
            match AGAIN.checked_sub(read.elapsed()) {
                Some(left) => ui.request_repaint_after(left),
                None => {
                    self.read = None;
                    self.asks.push(Ask::Doubts);
                    ui.request_repaint();
                }
            }
        }
        let mut opened = None;
        ui.row().fill().pl(40).pr(40.0 - RAIL).children(|ui| {
            controls::centered(ui, |ui| {
                ui.row().w_fill().gap(controls::GAP).justify_center().items_start().children(|ui| {
                    ui.column().w(ASIDE).pt(8).children(|ui| self.aside(ui));
                    ui.column().w_fill().max_w(controls::COLUMN).children(|ui| {
                        let title = ui.text("Textes à relire").font(look::display());
                        title.text_size(52).line_height(60).aria_role(Role::Heading);
                        ui.column().w_fill().pt(8).pb(24).children(|ui| {
                            let lead = "Les passages que la lecture automatique a mal déchiffrés";
                            ui.text(lead).muted().text_size(17).line_height(26);
                        });
                        opened = self.rows(ui);
                    });
                });
            });
        });
        opened
    }

    fn aside(&mut self, ui: &mut Ui<'_>) {
        let doubts = self.queue().unwrap_or_default();
        let left = doubts.iter().filter(|doubt| doubt.unresolved_count > 0).count();
        let read = doubts.len() - left;
        let mut done = self.done;
        ui.column().w_fill().gap(controls::STEP).children(|ui| {
            controls::mark(ui, usize::from(self.done), (ASIDE, controls::ENTRY));
            if controls::entry(ui, "À relire", Icon::Pen, Some(left), !self.done) {
                done = false;
            }
            if controls::entry(ui, "Terminés", Icon::Check, Some(read), self.done) {
                done = true;
            }
        });
        self.done = done;
    }

    fn rows(&mut self, ui: &mut Ui<'_>) -> Option<Document> {
        let doubts = match &self.queue {
            None => {
                let width = controls::column_width(ui);
                crate::skeleton::list(ui, width, 4, "Chargement des textes à relire…");
                return None;
            }
            Some(Err(trouble)) => {
                let text = trouble.text.clone();
                ui.text(text).text_color(look::BAD).line_height(22);
                ui.column().pt(18).children(|ui| {
                    if controls::button(ui, "Réessayer", Icon::Play, Look::Outlined) {
                        self.refresh();
                    }
                });
                return None;
            }
            Some(Ok(doubts)) => doubts,
        };
        let shown = || doubts.iter().filter(|doubt| (doubt.unresolved_count == 0) == self.done);
        if shown().next().is_none() {
            let (title, note) = match self.done {
                true => ("Rien de terminé pour l'instant", "Les textes relus en entier arrivent ici."),
                false => ("Rien à relire", "Un scan mal lu apparaît ici, avec les passages à vérifier."),
            };
            ui.column().w_fill().pt(12).gap(8).children(|ui| {
                ui.text(title).text_size(17);
                ui.text(note).muted();
            });
            return None;
        }
        let mut opened = None;
        for doubt in shown() {
            let name = display_name(&doubt.document_name);
            if ui.key(&doubt.document_id, |ui| controls::idea(ui, Icon::Paper, name, &doubt.says())) {
                opened = Some(Document {
                    id: doubt.document_id.clone(),
                    name: doubt.document_name.clone(),
                    subject: doubt.subject.clone(),
                    ..Document::default()
                });
            }
        }
        opened
    }

    // ------------------------------------------------------------------------------- Bench --

    fn sit(&mut self, ui: &mut Ui<'_>) -> Option<Way> {
        let mut sitting = self.sitting.take()?;
        let way = self.desk(ui, &mut sitting);
        if way.is_some() || sitting.typed.is_some_and(|at| at.elapsed() >= PAUSE) {
            self.asks.extend(sitting.flush());
        }
        if let Some(at) = sitting.typed {
            ui.request_repaint_after(PAUSE.saturating_sub(at.elapsed()));
        }
        if way != Some(Way::Back) {
            self.sitting = Some(sitting);
            return way;
        }
        self.asks.push(Ask::Doubts);
        ui.request_repaint();
        way.filter(|_| sitting.origin == Origin::Reader)
    }

    fn desk(&mut self, ui: &mut Ui<'_>, sitting: &mut Sitting) -> Option<Way> {
        let mut way = ui.take_key(Key::Escape).then_some(Way::Back);
        ui.column().fill().px(40).pt(24).pb(24).gap(20).children(|ui| {
            ui.row().w_fill().h(44).gap(20).items_center().children(|ui| {
                if controls::button(ui, sitting.origin.name(), Icon::ArrowLeft, Look::Outlined) {
                    way = Some(Way::Back);
                }
                ui.column().w_fill().children(|ui| {
                    let name = display_name(&sitting.document.name).to_string();
                    let title = ui.text(&name).font(look::display()).aria_role(Role::Heading);
                    title.text_size(28).line_height(36).truncate();
                });
                let known = matches!(sitting.bench, Some(Ok(_)));
                if known && controls::press(ui, "Relire tout le texte", None, Look::Outlined).clicked() {
                    way = Some(Way::Read(Box::new(sitting.document.clone())));
                }
            });
            match &sitting.bench {
                None => {
                    ui.text("Ouverture…").muted();
                }
                Some(Err(trouble)) => {
                    let text = trouble.text.clone();
                    ui.text(text).text_color(look::BAD).line_height(22);
                    if controls::button(ui, "Réessayer", Icon::Play, Look::Outlined) {
                        self.asks.push(Ask::Bench(sitting.document.id.clone()));
                    }
                }
                Some(Ok(bench)) if bench.zones.is_empty() => {
                    ui.text("Aucun passage douteux dans ce document").text_size(17);
                }
                Some(Ok(_)) => {
                    ui.row().w_fill().h_fill().gap(32).items_start().children(|ui| {
                        self.page(ui, sitting);
                        ui.column().w(PANEL + RAIL).h_fill().children(|ui| {
                            ui.scroll().w_fill().h_fill().pr(RAIL).children(|ui| self.panel(ui, sitting));
                        });
                    });
                }
            }
        });
        way
    }

    /// The page the passage is on, each of its passages outlined.
    fn page(&mut self, ui: &mut Ui<'_>, sitting: &mut Sitting) {
        let Some(Ok(bench)) = &sitting.bench else { return };
        let Some(zone) = bench.zones.get(sitting.at) else { return };
        let (page, place) = (zone.page_number.max(1), zone.place());
        let (room, tall) = ui.window_size();
        let width = (room - controls::BAR - 80.0 - 32.0 - PANEL - RAIL - RAIL).min(900.0).floor();
        let height = (width * sitting.scans.shape(page)).round();
        let there = matches!(sitting.scans.page(page), Some(Ok(_)));
        let (mut again, mut chosen) = (false, None);
        let scroll = ui.scroll().w_fill().h_fill().pr(RAIL);
        let (_, area) = scroll.children_with_response(|ui| {
            ui.column().w(width).h(height).children(|ui| {
                again = sheet(ui, &sitting.scans, page, (width, height));
                let zones = bench.zones.iter().enumerate();
                for (i, zone) in zones.filter(|(_, zone)| there && zone.page_number.max(1) == page) {
                    let place = zone.place();
                    let size = ((place.width * width).max(12.0), (place.height * height).max(12.0));
                    let frame = ui.column().absolute().left(place.x * width).top(place.y * height);
                    let outlined = |ui: &mut Ui<'_>| outline(ui, zone, i, i == sitting.at, size);
                    if frame.children(|ui| ui.key(&zone.id, outlined)) && i != sitting.at {
                        chosen = Some(i);
                    }
                }
            });
        });
        if sitting.seek && there {
            let view = tall - AROUND;
            let middle = (place.y + place.height / 2.0) * height;
            ui.set_scroll_offset(&area, (middle - view / 2.0).clamp(0.0, (height - view).max(0.0)));
            sitting.seek = false;
            ui.request_repaint();
        }
        let pages = &bench.document.pages;
        let turned = |page: u32| pages.get(page as usize - 1).map_or(0, |page| page.rotation.round() as i32);
        let dots = (width * ui.scale_factor()).max(FINE);
        let last = (pages.len() as u32).max(page);
        self.asks.extend(sitting.scans.look(&sitting.document.id, dots, page..=page, last, turned));
        if again {
            sitting.scans.again(page);
            ui.request_repaint();
        }
        if let Some(at) = chosen {
            self.asks.extend(sitting.flush());
            sitting.turn(at);
            // It is already under the eyes.
            sitting.seek = false;
            ui.request_repaint();
        }
    }

    fn panel(&mut self, ui: &mut Ui<'_>, sitting: &mut Sitting) {
        let Some(zone) = sitting.zone().cloned() else { return };
        let count = sitting.zones().len();
        let left = sitting.zones().iter().filter(|zone| !zone.decided()).count();
        let typing = sitting.writing && ui.input().preedit.is_empty();
        // A new line goes in the text with « Maj ».
        let entered = typing && !ui.input().shift && ui.take_key(Key::Enter);
        let mut go = entered || ui.shortcut_pressed(Shortcut::command(Key::Enter));
        let (mut verdict, mut to, mut reopen) = (None, None, false);
        let above = ((ui.window_size().1 - AROUND - USUAL) / 2.0).max(0.0).floor();
        ui.column().w_fill().pt(above).gap(18).children(|ui| {
            ui.row().w_fill().gap(4).items_center().children(|ui| {
                let state = match left {
                    0 => "Tout est relu".into(),
                    left => format!("{} à relire", many(left, "passage")),
                };
                ui.column().w_fill().children(|ui| {
                    let place = format!("Passage {} sur {count}, page {}", sitting.at + 1, zone.page_number);
                    ui.text(place).text_size(14).line_height(20);
                    let ink = if left == 0 { look::GOOD } else { look::SOFT };
                    ui.text(state).text_size(14).line_height(20).text_color(ink).aria_role(Role::Status);
                });
                if controls::arrow(ui, "Passage précédent", Icon::ArrowLeft, sitting.at > 0) {
                    to = Some(sitting.at - 1);
                }
                if controls::arrow(ui, "Passage suivant", Icon::ArrowRight, sitting.at + 1 < count) {
                    to = Some(sitting.at + 1);
                }
            });
            let why = ui.text(zone.why()).font(look::display()).aria_role(Role::Heading);
            why.text_size(26).line_height(34);
            closely(ui, sitting, &zone);
            if let Some(said) = zone.verdict() {
                ui.column().w_fill().gap(10).children(|ui| {
                    let ignored = zone.status == "ignored";
                    ui.text(said).text_color(if ignored { look::SOFT } else { look::GOOD });
                    let text = if ignored { &zone.latest_ocr_text } else { zone.text() };
                    ui.text(format_args!("« {} »", text.trim())).text_size(16).line_height(25);
                });
                reopen = controls::press(ui, "Reprendre ce passage", None, Look::Small).clicked();
                return;
            }
            ui.key(&zone.id, |ui| write(ui, sitting, &zone));
            ui.column().w_fill().gap(12).children(|ui| {
                let label = if left > 1 { "Valider et continuer" } else { "Valider" };
                go |= controls::go(ui, label, Some(Icon::Check), !sitting.text.trim().is_empty());
                ui.row().w_fill().gap(8).children(|ui| {
                    for (label, choice) in [
                        ("C'était juste", Verdict::MarkCorrect),
                        ("Illisible", Verdict::MarkIllegible),
                        ("Ignorer", Verdict::Ignore),
                    ] {
                        let free = choice != Verdict::MarkCorrect || !zone.latest_ocr_text.trim().is_empty();
                        if free && controls::press(ui, label, None, Look::Small).clicked() {
                            verdict = Some(choice);
                        }
                    }
                });
            });
        });
        if go && !zone.decided() && !sitting.text.trim().is_empty() {
            verdict = Some(Verdict::Validate);
        }
        if let Some(verdict) = verdict {
            // Said as a correction, so that what was read takes the place of an older correction.
            let (verdict, text) = match verdict {
                Verdict::MarkCorrect => (Verdict::Validate, zone.latest_ocr_text.clone()),
                verdict => (verdict, sitting.text.clone()),
            };
            (sitting.typed, sitting.writing) = (None, false);
            if let Some(Ok(bench)) = &mut sitting.bench {
                bench.zones[sitting.at].decide(verdict, &text);
            }
            self.awaited.push(zone.id.clone());
            self.asks.push(Ask::Judge { zone: zone.id, verdict, text });
            sitting.turn(sitting.next().unwrap_or(sitting.at));
        } else if reopen {
            if let Some(Ok(bench)) = &mut sitting.bench {
                let zone = &mut bench.zones[sitting.at];
                (zone.status, zone.correction_text) = ("pending".into(), zone.latest_ocr_text.clone());
            }
            self.awaited.push(zone.id.clone());
            self.asks.push(Ask::Reopen(zone.id));
            sitting.turn(sitting.at);
        } else if let Some(at) = to {
            self.asks.extend(sitting.flush());
            sitting.turn(at);
        } else {
            return;
        }
        ui.request_repaint();
    }
}

/// What the passage says, to be put right.
fn write(ui: &mut Ui<'_>, sitting: &mut Sitting, zone: &Zone) {
    let edge = look::CREAM.alpha(if sitting.writing { 0.4 } else { 0.2 });
    let frame = ui.column().w_fill().px(14).py(12).rounded(12).border(1, edge);
    frame.bg(look::CREAM.alpha(0.045)).children(|ui| {
        let empty = "Écris ce que tu lis sur la page";
        let text = ui.textarea(&mut sitting.text).multiline(2).max_rows(7).unframed().autofocus();
        let text = text.placeholder(empty).max_length(LONGEST).aria_label("Ta correction").w_fill();
        let text = text.response();
        if text.changed() {
            sitting.typed = Some(Instant::now());
        }
        if std::mem::replace(&mut sitting.writing, text.focused()) != text.focused() {
            ui.request_repaint();
        }
    });
    let others = zone.others();
    if others.is_empty() {
        return;
    }
    ui.column().w_fill().gap(4).children(|ui| {
        ui.text("Autres lectures").muted().text_size(14).line_height(20);
        for (i, other) in others.into_iter().enumerate() {
            if ui.key(i, |ui| reading(ui, other)) {
                (sitting.text, sitting.typed) = (other.into(), Some(Instant::now()));
                ui.request_repaint();
            }
        }
    });
}

/// Another reading of the passage, that can take the place of the first. Returns whether it does.
fn reading(ui: &mut Ui<'_>, text: &str) -> bool {
    const ICON: f32 = 16.0;
    let row = ui.row().w_fill().px(10).py(8).gap(10).rounded(8).items_center();
    let row = row.hover(|s| s.bg(look::CREAM.alpha(0.06)));
    let (take, row) = row.children_with_response(|ui| {
        ui.column().w_fill().children(|ui| {
            ui.text(text).text_size(15).line_height(22).line_clamp(3);
        });
        let take = ui.canvas(ICON, ICON).focusable().aria_role(Role::Button);
        take.aria_label(format_args!("Prendre « {text} »")).paint(|p| {
            Icon::ArrowUp.paint(p, Rect::new(0.0, 0.0, ICON, ICON), look::SOFT);
        })
    });
    if row.hovered() || take.hovered() {
        ui.set_cursor(CursorIcon::Pointer);
    }
    row.clicked() || take.clicked()
}

/// The passage on the page: dark on paper, whatever the colours of the window.
fn outline(ui: &mut Ui<'_>, zone: &Zone, at: usize, here: bool, (w, h): (f32, f32)) -> bool {
    let ink = if zone.decided() { Color::hex(0x47733f) } else { Color::hex(0xb3641a) };
    let area = ui.canvas(w, h).focusable().rounded(4).aria_role(Role::Button);
    let area = area.aria_label(format_args!("Passage {}", at + 1)).aria_description(zone.why());
    let area = area.paint(|p| {
        let whole = Rect::new(0.0, 0.0, w, h);
        let lit = p.response().hovered() || here;
        p.rounded(whole, 4.0, ink.alpha(if lit { 0.16 } else { 0.07 }));
        controls::outline(p, whole, 4.0, ink.alpha(if here { 1.0 } else { 0.5 }));
        if here {
            controls::outline(p, Rect::new(1.0, 1.0, w - 2.0, h - 2.0), 3.0, ink);
        }
    });
    if area.hovered() {
        ui.set_cursor(CursorIcon::Pointer);
    }
    area.clicked()
}

/// The passage alone, as large as the panel lets it be.
fn closely(ui: &mut Ui<'_>, sitting: &mut Sitting, zone: &Zone) {
    /// Taller, it would push the text out of the window.
    const TALL: f32 = 220.0;
    let Some(Ok(page)) = sitting.scans.page(zone.page_number.max(1)) else { return };
    let dots = (PANEL * ui.scale_factor()).round() as u32;
    let key = (zone.id.clone(), dots);
    if sitting.close.as_ref().is_none_or(|(held, _)| *held != key) {
        let place = zone.place();
        // With a little of what is around it.
        let (x, y) = ((place.x - 0.012).max(0.0), (place.y - 0.008).max(0.0));
        let (w, h) = (place.x + place.width + 0.012 - x, place.y + place.height + 0.008 - y);
        sitting.close = crate::picture::part(page, (x, y, w, h), dots).map(|part| (key, part));
    }
    let Some((_, part)) = &sitting.close else { return };
    let (w, h) = part.size();
    let height = PANEL * h as f32 / w as f32;
    let (wide, tall) = if height > TALL { (PANEL * TALL / height, TALL) } else { (PANEL, height) };
    ui.image(part).w(wide).h(tall).alt("Le passage de près");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zone(id: &str, status: &str) -> Zone {
        Zone { id: id.into(), status: status.into(), latest_ocr_text: format!("lu {id}"), ..Zone::default() }
    }

    fn bench() -> Box<Bench> {
        let zones = vec![zone("a", "corrected"), zone("b", "pending"), zone("c", "pending")];
        Box::new(Bench { zones, ..Bench::default() })
    }

    fn open() -> Corrections {
        let mut corrections = Corrections::default();
        corrections.open(Document { id: "d".into(), ..Document::default() }, Origin::Corrections);
        corrections.benched("d", Ok(bench()));
        corrections.take_asks();
        corrections
    }

    #[test]
    fn it_begins_where_there_is_something_to_do() {
        let corrections = open();
        assert_eq!(corrections.zone().map(|(zone, text)| (zone.id.as_str(), text)), Some(("b", "lu b")));
        assert_eq!(corrections.sitting.as_ref().unwrap().next(), Some(2));
    }

    #[test]
    fn what_is_written_is_kept_when_leaving() {
        let mut corrections = open();
        let sitting = corrections.sitting.as_mut().unwrap();
        (sitting.text, sitting.typed) = ("bon".into(), Some(Instant::now()));
        // Read again meanwhile: what is written stays.
        corrections.benched("d", Ok(bench()));
        assert_eq!(corrections.zone().unwrap().1, "bon");
        corrections.close();
        assert_eq!(corrections.take_asks(), [Ask::Jot { zone: "b".into(), text: "bon".into() }]);
        corrections.flush();
        assert!(corrections.take_asks().is_empty(), "once");
    }
}
