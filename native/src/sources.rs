//! The documents an answer may rest on: QuickNote chooses, unless the student puts some first or
//! sets some aside.

use std::time::{Duration, Instant};

use cpui::{Rect, Side, Ui};

use crate::api::{Ask, Document, Documents, Trouble};
use crate::controls::{self, RAIL, plural};
use crate::deck::display_name;
use crate::icons::Icon;
use crate::look;
use crate::talk::Sources;

/// The most documents the server takes first.
const MOST: usize = 8;
const ROW: f32 = 64.0;
const PAUSE: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Use {
    Auto,
    First,
    Never,
}

const USES: [(Use, &str); 3] = [(Use::Auto, "Auto"), (Use::First, "Prioriser"), (Use::Never, "Ignorer")];

#[derive(Default)]
pub struct Picker {
    typed: String,
    /// What the list shows, behind what is being typed.
    text: String,
    typed_at: Option<Instant>,
    serial: u64,
    documents: Option<Result<Documents, Trouble>>,
    full: bool,
    shown: bool,
    asks: Vec<Ask>,
}

impl Picker {
    pub fn open(&mut self, ui: &mut Ui<'_>) {
        (self.typed, self.text, self.typed_at, self.full) = (String::new(), String::new(), None, false);
        self.look_up();
        ui.open_dialog("sources");
    }

    fn look_up(&mut self) {
        self.serial += 1;
        self.asks.push(Ask::Sources(self.serial, self.text.clone()));
    }

    pub fn take_asks(&mut self) -> Vec<Ask> {
        std::mem::take(&mut self.asks)
    }

    pub fn found(&mut self, serial: u64, answer: Result<Documents, Trouble>) {
        if serial == self.serial {
            self.documents = Some(answer);
        }
    }

    pub fn listed(&self) -> &[Document] {
        self.documents.as_ref().and_then(|found| found.as_ref().ok()).map_or(&[], |found| &found.items)
    }

    /// Whether the panel was just closed.
    pub fn left(&mut self, ui: &Ui<'_>) -> bool {
        let shown = ui.is_dialog_open("sources");
        std::mem::replace(&mut self.shown, shown) && !shown
    }

    /// Declares the panel. Returns whether the choice changed.
    pub fn show(&mut self, ui: &mut Ui<'_>, sources: &mut Sources) -> bool {
        if self.typed_at.is_some_and(|at| at.elapsed() >= PAUSE) {
            self.typed_at = None;
            if self.text != self.typed.trim() {
                self.text = self.typed.trim().into();
                self.look_up();
            }
        }
        if let Some(at) = self.typed_at {
            ui.request_repaint_after(PAUSE.saturating_sub(at.elapsed()));
        }
        let before = sources.clone();
        let height = ui.window_size().1;
        ui.sheet("sources").side(Side::Right).size(560).title("Sources de la conversation").children(|ui| {
            ui.column().w_fill().h(height - 110.0).children(|ui| {
                let words = "QuickNote choisit lui-même les passages utiles. Tu peux faire passer un document \
                             avant les autres, ou l'écarter.";
                ui.text(words).muted().line_height(22);
                ui.row().w_fill().h(52).gap(12).mt(12).items_center().children(|ui| {
                    ui.canvas(20.0, 20.0).pointer_events_none().paint(|p| {
                        Icon::Search.paint(p, Rect::new(0.0, 0.0, 20.0, 20.0), look::SOFT);
                    });
                    let input = ui.text_input(&mut self.typed).placeholder("Rechercher un document").unframed();
                    if input.aria_label("Rechercher une source").autofocus().w_fill().changed() {
                        self.typed_at = Some(Instant::now());
                    }
                });
                ui.row().w_fill().h(1).bg(look::CREAM.alpha(0.2)).children(|_| {});
                self.list(ui, sources);
                ui.row().w_fill().h(52).gap(16).items_center().children(|ui| {
                    let (first, never) = (sources.pinned.len(), sources.excluded.len());
                    let (words, tone) = match (self.full, first + never) {
                        (true, _) => (format!("{MOST} documents prioritaires au plus"), look::BAD),
                        (_, 0) => ("Aucun réglage".into(), look::SOFT),
                        _ => {
                            let (a, b) = (plural(first), plural(never));
                            (format!("{first} prioritaire{a}, {never} ignoré{b}"), look::SOFT)
                        }
                    };
                    ui.text(words).text_size(14).text_color(tone);
                    ui.spacer();
                    if first + never > 0 && controls::link(ui, "Tout remettre sur Auto") {
                        (*sources, self.full) = (Sources::default(), false);
                    }
                });
            });
        });
        *sources != before
    }

    fn list(&mut self, ui: &mut Ui<'_>, sources: &mut Sources) {
        let found =
            match &self.documents {
                Some(Ok(found)) => found,
                Some(Err(trouble)) => {
                    ui.column().w_fill().h_fill().pt(20).children(|ui| {
                        ui.text(&trouble.text).text_color(look::BAD).line_height(22).response()
                    });
                    return;
                }
                None => {
                    ui.column().w_fill().h_fill().pt(20).children(|ui| {
                        ui.text("Chargement des documents…").muted().response() //
                    });
                    return;
                }
            };
        ui.scroll().w_fill().h_fill().pr(RAIL).children(|ui| {
            if found.items.is_empty() {
                let words = match self.text.is_empty() {
                    true => "Aucun document pour l'instant",
                    false => "Aucun document ne correspond",
                };
                ui.column().pt(20).children(|ui| ui.text(words).muted().response());
            }
            for document in &found.items {
                let id = &document.id;
                let now = match (sources.pinned.contains(id), sources.excluded.contains(id)) {
                    (true, _) => Use::First,
                    (_, true) => Use::Never,
                    _ => Use::Auto,
                };
                let mut chosen = now;
                ui.key(id, |ui| {
                    ui.row().w_fill().h(ROW).gap(16).items_center().children(|ui| {
                        let edge = ui.row().absolute().left(0).right(0).h(1).bg(look::CREAM.alpha(0.08));
                        edge.bottom(0).children(|_| {});
                        ui.column().w_fill().gap(2).children(|ui| {
                            ui.text(display_name(&document.name)).text_size(15).line_height(22).truncate();
                            let subject = document.subject.as_deref().unwrap_or("Sans matière");
                            ui.text(subject).muted().text_size(13).line_height(18).truncate();
                        });
                        controls::choices(ui, display_name(&document.name), &mut chosen, &USES);
                    });
                });
                if chosen == now {
                    continue;
                }
                self.full = chosen == Use::First && sources.pinned.len() >= MOST;
                if self.full {
                    continue;
                }
                sources.pinned.retain(|kept| kept != id);
                sources.excluded.retain(|kept| kept != id);
                match chosen {
                    Use::First => sources.pinned.push(id.clone()),
                    Use::Never => sources.excluded.push(id.clone()),
                    Use::Auto => {}
                }
            }
            if found.page_info.next_cursor.is_some() {
                ui.column().pt(16).pb(16).children(|ui| {
                    ui.text("Cherche par nom pour voir les autres").muted().text_size(14).response()
                });
            }
        });
    }
}
