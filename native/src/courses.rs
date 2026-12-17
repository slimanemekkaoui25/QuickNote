//! « Mes cours »: every document, by folder, by name and by format.

use std::time::{Duration, Instant};

use cpui::accesskit::Role;
use cpui::{Color, CursorIcon, FileDialog, FileDialogOutcome, Key, Rect, Sizing, Ui};

use crate::api::{Ask, Change, Document, Documents, Folder, PAGE, Query, Trouble};
use crate::controls::{self, ASIDE, Look, RAIL};
use crate::deck::{description, display_name, extension};
use crate::icons::Icon;
use crate::look;
use crate::student;
use crate::works::{self, State, Task, Works};

const ROW: f32 = 77.0;
/// The title, the search and the lines under them, over the documents.
const HEAD: f32 = 60.0 + 8.0 + 26.0 + 32.0 + 52.0 + 1.0;
/// What is said when there is no document, or none to show.
const EMPTY: f32 = 180.0;
/// What the buttons under the folders take once one is chosen.
const ACTIONS: f32 = 44.0 + 2.0 * (36.0 + 8.0);
/// Typing settles before the search runs.
const PAUSE: Duration = Duration::from_millis(220);
/// What the server calls the documents that are in no folder.
const LOOSE: &str = "none";

/// What a name is asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Naming {
    NewFolder,
    Folder(String),
    /// The document, and the format its name keeps.
    Document(String, String),
}

/// What is about to be deleted: shown by name, then sent.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Doomed {
    title: String,
    text: &'static str,
    change: Change,
}

#[derive(Default)]
pub struct Courses {
    query: Query,
    typed: String,
    typed_at: Option<Instant>,
    /// Numbers the questions, so that only the answer to the last one counts.
    serial: u64,
    loading: bool,
    library: Option<Documents>,
    folders: Vec<Folder>,
    trouble: Option<String>,
    /// The course about to be written.
    title: String,
    subject: String,
    creating: bool,
    naming: Option<Naming>,
    name: String,
    doomed: Option<Doomed>,
    /// The row whose buttons have the keyboard.
    focused: Option<String>,
    asks: Vec<Ask>,
}

impl Courses {
    /// Reads the lists again from the start.
    pub fn refresh(&mut self) {
        self.serial += 1;
        self.loading = true;
        self.asks.push(Ask::Library { serial: self.serial, query: self.query.clone(), cursor: None });
    }

    /// A document can be found by the chat now. Someone far down the list is not brought back up.
    pub fn prepared(&mut self) {
        if self.documents().len() <= PAGE {
            self.refresh();
        }
    }

    fn more(&mut self) {
        let cursor = self.library.as_ref().and_then(|library| library.page_info.next_cursor.clone());
        if cursor.is_some() && !self.loading {
            self.loading = true;
            self.asks.push(Ask::Library { serial: self.serial, query: self.query.clone(), cursor });
        }
    }

    pub fn take_asks(&mut self) -> Vec<Ask> {
        std::mem::take(&mut self.asks)
    }

    pub fn filled(&mut self, serial: u64, more: bool, answer: Result<(Documents, Vec<Folder>), Trouble>) {
        if serial != self.serial {
            return;
        }
        self.loading = false;
        match answer {
            Ok((page, folders)) => {
                self.trouble = None;
                self.folders = folders;
                match &mut self.library {
                    Some(library) if more => {
                        library.items.extend(page.items);
                        (library.page_info, library.count, library.library) =
                            (page.page_info, page.count, page.library);
                    }
                    library => *library = Some(page),
                }
            }
            Err(trouble) => self.trouble = Some(trouble.text),
        }
    }

    /// A change was made, or refused. Either way the lists are read again.
    pub fn changed(&mut self, change: &Change, answer: Result<(), Trouble>, ui: &mut Ui<'_>) {
        if let Err(trouble) = answer {
            ui.toast(trouble.text).danger();
        } else if matches!(change, Change::DeleteFolder(id) if *id == self.query.folder) {
            self.query.folder.clear();
        }
        self.refresh();
    }

    pub fn documents(&self) -> &[Document] {
        self.library.as_ref().map_or(&[], |library| &library.items)
    }

    /// Why the lists could not be read.
    pub fn trouble(&self) -> Option<&str> {
        self.trouble.as_deref()
    }

    pub fn folders(&self) -> &[Folder] {
        &self.folders
    }

    fn change(&mut self, change: Change) {
        self.asks.push(Ask::Change(change));
    }

    /// Declares the screen. Returns the document to open, if one was chosen.
    pub fn show(&mut self, ui: &mut Ui<'_>, works: &mut Works) -> Option<Document> {
        self.files_given(ui, works);
        let imports = works.imports();
        if self.typed_at.is_some_and(|at| at.elapsed() >= PAUSE) {
            self.typed_at = None;
            if self.query.text != self.typed.trim() {
                self.query.text = self.typed.trim().into();
                self.refresh();
            }
        }
        if let Some(at) = self.typed_at {
            ui.request_repaint_after(PAUSE.saturating_sub(at.elapsed()));
        }
        let mut opened = None;
        ui.row().fill().pl(40).pr(40.0 - RAIL).gap(controls::GAP).justify_center().items_center().children(
            |ui| {
                // As tall as with every document listed: a search moves nothing.
                let counts = self.library.as_ref().map_or(0, |library| library.library.total);
                let rows = self.library.as_ref().map_or(0, |library| library.items.len()).max(counts)
                    + imports.len();
                let room = ui.window_size().1 - 2.0 * controls::MARGIN - HEAD;
                let listed = ((rows + 1) as f32 * ROW).max(EMPTY).min(room);
                let height = (HEAD + listed).max(8.0 + 44.0 + self.folders_height(ui) + 20.0 + ACTIONS);
                ui.column().h(height).children(|ui| self.aside(ui));
                ui.column().w_fill().h(height).max_w(controls::COLUMN + RAIL).children(|ui| {
                    ui.row().w_fill().h(60).pr(RAIL).gap(12).items_center().children(|ui| {
                        let title = ui.text("Mes cours").font(look::display()).aria_role(Role::Heading);
                        title.text_size(52).line_height(60);
                        ui.spacer();
                        if controls::press(ui, "Écrire", Some(Icon::Pen), Look::Outlined).clicked() {
                            (self.title, self.creating) = (String::new(), false);
                            ui.open_dialog("course");
                        }
                        if controls::press(ui, "Importer", Some(Icon::Upload), Look::Outlined).clicked() {
                            choose(ui);
                        }
                    });
                    ui.column().w_fill().pt(8).children(|ui| {
                        ui.text("Tes documents et les supports créés avec QuickNote")
                            .muted()
                            .text_size(17)
                            .line_height(26);
                    });
                    self.tools(ui);
                    opened = self.list(ui, works, &imports);
                });
            },
        );
        self.name_dialog(ui);
        self.delete_dialog(ui);
        self.course_dialog(ui);
        if ui.files_hovering() {
            drop_hint(ui);
        }
        opened
    }

    /// The files chosen, or dropped on the window.
    fn files_given(&mut self, ui: &mut Ui<'_>, works: &mut Works) {
        let dropped = ui.dropped_files().to_vec();
        if !dropped.is_empty() {
            works.import(&dropped);
        }
        match ui.file_dialog_outcome("import") {
            Some(FileDialogOutcome::Chosen(files)) => works.import(files),
            Some(FileDialogOutcome::Unavailable) => {
                ui.toast("Windows n'a pas pu ouvrir le choix de fichier").danger();
            }
            _ => {}
        }
    }

    /// The course that was to be created is there, or was refused.
    pub fn created(&mut self) {
        self.creating = false;
    }

    /// A course written from nothing: its title and its subject first.
    fn course_dialog(&mut self, ui: &mut Ui<'_>) {
        let mut subjects = vec![(String::new(), "Choisir une matière".to_string())];
        subjects.extend(student::subjects().iter().map(|subject| (subject.to_string(), subject.to_string())));
        let mut done = false;
        ui.dialog("course").title("Écrire un cours").children(|ui| {
            let input = ui.text_input(&mut self.title).autofocus().placeholder("Titre").max_length(180);
            let input = input.aria_label("Titre du cours").response();
            done = input.submitted() || (input.focused() && ui.key_pressed(Key::Enter));
            ui.select(&mut self.subject, &subjects).w_fill().aria_label("Matière");
            ui.row().w_fill().pt(8).gap(10).justify_end().children(|ui| {
                if controls::press(ui, "Annuler", None, Look::Outlined).clicked() {
                    ui.close_dialog("course");
                }
                let ready = !self.title.trim().is_empty() && !self.subject.is_empty();
                done |= controls::go(ui, "Créer et écrire", None, ready);
                done &= ready && !self.creating;
            });
        });
        if done {
            self.creating = true;
            ui.close_dialog("course");
            self.asks.push(Ask::Create { title: self.title.trim().into(), subject: self.subject.clone() });
        }
    }

    fn folders_height(&self, ui: &Ui<'_>) -> f32 {
        let room = (ui.window_size().1 - 320.0).max(150.0);
        ((self.folders.len() + 2) as f32 * (controls::ENTRY + controls::STEP)).min(room)
    }

    fn aside(&mut self, ui: &mut Ui<'_>) {
        let counts = self.library.as_ref().map(|library| library.library.clone()).unwrap_or_default();
        let listed = self.folders_height(ui);
        let count = |id: &str| counts.folders.iter().find(|c| c.value == id).map_or(0, |c| c.count);
        ui.column().w(ASIDE).pt(8).children(|ui| {
            ui.column().w_fill().px(14).pb(12).children(|ui| {
                let title = ui.text("Dossiers").font(look::display()).aria_role(Role::Heading);
                title.text_size(24).line_height(32);
            });
            let mut chosen = None;
            let current = match self.query.folder.as_str() {
                "" => 0,
                LOOSE => self.folders.len() + 1,
                id => self.folders.iter().position(|folder| folder.id == id).map_or(0, |at| at + 1),
            };
            ui.scroll().w_fill().h(listed).gap(controls::STEP).children(|ui| {
                controls::mark(ui, current, (ASIDE, controls::ENTRY));
                if controls::entry(ui, "Tous", Icon::Cards, Some(counts.total), self.query.folder.is_empty())
                {
                    chosen = Some(String::new());
                }
                for folder in &self.folders {
                    let current = self.query.folder == folder.id;
                    let entry = |ui: &mut Ui<'_>| {
                        controls::entry(ui, &folder.name, Icon::Folder, Some(count(&folder.id)), current)
                    };
                    if ui.key(&folder.id, entry) {
                        chosen = Some(folder.id.clone());
                    }
                }
                let loose = self.query.folder == LOOSE;
                if controls::entry(ui, "Sans dossier", Icon::Paper, Some(count(LOOSE)), loose) {
                    chosen = Some(LOOSE.into());
                }
            });
            if let Some(folder) = chosen.filter(|folder| *folder != self.query.folder) {
                self.query.folder = folder;
                self.refresh();
            }
            ui.column().w_fill().pt(20).min_h(20.0 + ACTIONS).gap(8).children(|ui| self.folder_actions(ui));
        });
    }

    fn folder_actions(&mut self, ui: &mut Ui<'_>) {
        if controls::button(ui, "Nouveau dossier", Icon::Folder, Look::Outlined) {
            self.ask_name(ui, Naming::NewFolder, "");
        }
        let current = self.folders.iter().find(|folder| folder.id == self.query.folder).cloned();
        let Some(folder) = current else { return };
        if controls::press(ui, "Renommer ce dossier", None, Look::Small).clicked() {
            self.ask_name(ui, Naming::Folder(folder.id.clone()), &folder.name);
        }
        if controls::press(ui, "Supprimer ce dossier", None, Look::Small).clicked() {
            self.doomed = Some(Doomed {
                title: format!("Supprimer « {} » ?", folder.name),
                text: "Les documents resteront disponibles sans dossier.",
                change: Change::DeleteFolder(folder.id),
            });
            ui.open_dialog("delete");
        }
    }

    fn tools(&mut self, ui: &mut Ui<'_>) {
        let formats =
            self.library.as_ref().map(|library| library.library.formats.clone()).unwrap_or_default();
        let mut options = vec![(String::new(), "Tous les formats".to_string())];
        options.extend(formats.iter().map(|format| {
            (format.value.clone(), format!("{} ({})", format_label(&format.value), format.count))
        }));
        ui.row().w_fill().pt(32).pr(RAIL).gap(24).children(|ui| {
            ui.row().w_fill().h(52).gap(12).children(|ui| {
                ui.canvas(20.0, 20.0).pointer_events_none().paint(|p| {
                    Icon::Search.paint(p, Rect::new(0.0, 0.0, 20.0, 20.0), look::SOFT);
                });
                let input = ui.text_input(&mut self.typed).placeholder("Rechercher un document").unframed();
                if input.aria_label("Rechercher dans les documents").w_fill().changed() {
                    self.typed_at = Some(Instant::now());
                }
            });
            let before = self.query.format.clone();
            ui.select(&mut self.query.format, &options).w(190).aria_label("Format");
            if self.query.format != before {
                self.refresh();
            }
        });
        ui.row().w_fill().pr(RAIL).children(|ui| {
            ui.row().w_fill().h(1).bg(look::CREAM.alpha(0.2)).children(|_| {});
        });
    }

    fn list(&mut self, ui: &mut Ui<'_>, works: &mut Works, imports: &[Task]) -> Option<Document> {
        if let Some(text) = self.trouble.clone() {
            let mut again = false;
            ui.column().w_fill().pt(36).gap(8).children(|ui| {
                ui.text("Tes documents n'ont pas pu être chargés.").text_size(17);
                ui.text(text).text_color(look::BAD).line_height(22);
                ui.column().pt(12).children(|ui| {
                    again = controls::button(ui, "Réessayer", Icon::Play, Look::Outlined);
                });
            });
            if again {
                self.trouble = None;
                self.refresh();
            }
            return None;
        }
        let Some(library) = self.library.take() else {
            let width = controls::column_width(ui);
            ui.column().w_fill().pt(36).children(|ui| {
                crate::skeleton::list(ui, width, 6, "Chargement des documents…");
            });
            return None;
        };
        let mut opened = None;
        if library.items.is_empty() && imports.is_empty() {
            self.empty(ui);
        } else {
            let more = library.page_info.next_cursor.is_some();
            let (rows, count) = (library.items.len(), library.count.max(library.items.len()));
            let mut focused = None;
            ui.list(imports.len() + rows + 1).row_height(ROW).fill().show(|ui, i| {
                if let Some(task) = imports.get(i) {
                    return ui.key(task.ticket, |ui| opened = import(ui, works, task).or(opened.take()));
                }
                match library.items.get(i - imports.len()) {
                    Some(document) => ui.key(&document.id, |ui| {
                        let (open, focus) = self.row(ui, document);
                        if open {
                            opened = Some(document.clone());
                        }
                        if focus {
                            focused = Some(document.id.clone());
                        }
                    }),
                    None => {
                        ui.row().w_fill().h(ROW).pr(RAIL).gap(20).children(|ui| {
                            if rows == 0 {
                                return;
                            }
                            let plural = if rows > 1 { "s" } else { "" };
                            let shown = match rows < count {
                                true => format!("{rows} documents affichés sur {count}"),
                                false => format!("{rows} document{plural} affiché{plural}"),
                            };
                            ui.text(shown).muted().text_size(14);
                            ui.spacer();
                            if more && controls::press(ui, "Afficher plus", None, Look::Small).clicked() {
                                self.more();
                            }
                        });
                    }
                }
            });
            self.focused = focused;
        }
        self.library = Some(library);
        opened
    }

    fn empty(&mut self, ui: &mut Ui<'_>) {
        let filtered = !self.query.text.is_empty() || !self.query.format.is_empty();
        let mut clear = false;
        ui.column().w_fill().pt(36).gap(8).children(|ui| {
            if filtered {
                ui.text("Aucun document ne correspond").text_size(17);
                ui.text("Essaie avec un autre mot ou un autre format.").muted();
                ui.column().pt(12).children(|ui| {
                    clear = controls::button(ui, "Effacer la recherche", Icon::Search, Look::Outlined);
                });
            } else if self.query.folder.is_empty() {
                ui.text("Aucun document ici").text_size(17);
                ui.text("Dépose tes cours ici, ou choisis-les : PDF, photos, textes et fichiers Office.")
                    .muted();
                ui.column().pt(12).children(|ui| {
                    if controls::button(ui, "Choisir des fichiers", Icon::Upload, Look::Filled) {
                        choose(ui);
                    }
                });
            } else {
                ui.text("Aucun document ici").text_size(17);
                ui.text("Range un document dans ce dossier avec « Déplacer ».").muted();
            }
        });
        if clear {
            self.typed.clear();
            self.typed_at = None;
            (self.query.text, self.query.format) = (String::new(), String::new());
            self.refresh();
        }
    }

    /// One document. Returns whether it was chosen, and whether one of its buttons has the keyboard.
    fn row(&mut self, ui: &mut Ui<'_>, document: &Document) -> (bool, bool) {
        let name = display_name(&document.name).to_string();
        let (status, tone) = status(document);
        let kept = self.focused.as_deref() == Some(&document.id);
        let mut focus = false;
        // The same place for the notice and the buttons, which take it when the row is pointed at.
        // The buttons are always there for the keyboard.
        let shown = kept || ui.local_mut("over", || false, |over| *over);
        let (opened, row) = ui.row().w_fill().h(ROW).pr(RAIL).children_with_response(|ui| {
            let opened = ui.column().w_fill().gap(2).children(|ui| {
                let title = ui.text(&name).text_size(16).line_height(24).truncate().response();
                ui.text(description(document)).muted().text_size(14).line_height(20).truncate();
                title
            });
            ui.stack().h_fill().items_center().justify_end().children(|ui| {
                ui.row().opacity(if shown { 0.0 } else { 1.0 }).children(|ui| {
                    ui.text(status).text_size(14).text_color(tone);
                });
                ui.row().gap(8).opacity(if shown { 1.0 } else { 0.0 }).children(|ui| {
                    focus = self.row_actions(ui, document, &name);
                });
            });
            opened
        });
        // The buttons sit on the row: pointing at them is still pointing at it.
        let over = row.hovered() || ui.pointer().is_some_and(|at| row.rect().contains(at.0, at.1));
        if ui.local_mut("over", || false, |slot| std::mem::replace(slot, over) != over) {
            ui.request_repaint();
        }
        if over {
            ui.set_cursor(CursorIcon::Pointer);
        }
        let line = ui.row().absolute().left(0).right(RAIL).h(1).bg(look::CREAM.alpha(0.08));
        line.bottom(0).children(|_| {});
        (row.clicked() || opened.clicked(), focus)
    }

    /// Returns whether one of them has the keyboard.
    fn row_actions(&mut self, ui: &mut Ui<'_>, document: &Document, name: &str) -> bool {
        let play = document.playable().then(|| controls::press(ui, "Réviser", None, Look::Small));
        let shift = controls::press(ui, "Déplacer", None, Look::Small);
        let place = document.folder_id.as_deref();
        let mut target = None;
        ui.dropdown_menu(&shift).children(|ui| {
            for folder in &self.folders {
                let here = place == Some(&folder.id);
                if ui.menu_item(&folder.name).checked(here).clicked() && !here {
                    target = Some(Some(folder.id.clone()));
                }
            }
            if !self.folders.is_empty() {
                ui.menu_separator();
            }
            if ui.menu_item("Sans dossier").checked(place.is_none()).clicked() && place.is_some() {
                target = Some(None);
            }
        });
        if let Some(folder) = target {
            self.change(Change::Move(document.id.clone(), folder));
        }
        let rename = controls::press(ui, "Renommer", None, Look::Small);
        if rename.clicked() {
            let format = document.name.strip_prefix(name).unwrap_or_default().to_string();
            self.ask_name(ui, Naming::Document(document.id.clone(), format), name);
        }
        let delete = controls::press(ui, "Supprimer", None, Look::Small);
        if delete.clicked() {
            self.doomed = Some(Doomed {
                title: format!("Supprimer « {name} » ?"),
                text: "Le document et ses sessions de révision seront supprimés définitivement.",
                change: Change::Delete(document.id.clone()),
            });
            ui.open_dialog("delete");
        }
        [play, Some(shift), Some(rename), Some(delete)].iter().flatten().any(|button| button.focused())
    }

    fn ask_name(&mut self, ui: &mut Ui<'_>, naming: Naming, name: &str) {
        self.naming = Some(naming);
        self.name = name.into();
        ui.open_dialog("name");
    }

    fn name_dialog(&mut self, ui: &mut Ui<'_>) {
        let Some(naming) = self.naming.clone() else { return };
        let (title, label, confirm) = match naming {
            Naming::NewFolder => ("Nouveau dossier", "Nom du dossier", "Créer"),
            Naming::Folder(_) => ("Renommer le dossier", "Nouveau nom", "Renommer"),
            Naming::Document(..) => ("Renommer le document", "Nouveau nom", "Renommer"),
        };
        let mut done = false;
        ui.dialog("name").title(title).children(|ui| {
            let input =
                ui.text_input(&mut self.name).autofocus().aria_label(label).placeholder(label).response();
            done = input.submitted() || (input.focused() && ui.key_pressed(Key::Enter));
            ui.row().w_fill().pt(8).gap(10).justify_end().children(|ui| {
                if controls::press(ui, "Annuler", None, Look::Outlined).clicked() {
                    ui.close_dialog("name");
                }
                done |= controls::press(ui, confirm, None, Look::Outlined).clicked();
            });
        });
        let name = self.name.trim().to_string();
        if done && !name.is_empty() {
            ui.close_dialog("name");
            self.naming = None;
            self.change(match naming {
                Naming::NewFolder => Change::NewFolder(name),
                Naming::Folder(id) => Change::RenameFolder(id, name),
                Naming::Document(id, format) => Change::Rename(id, name + &format),
            });
        }
    }

    fn delete_dialog(&mut self, ui: &mut Ui<'_>) {
        let Some(doomed) = self.doomed.clone() else { return };
        let dialog = ui.alert_dialog("delete", &doomed.title).description(doomed.text);
        if dialog.cancel("Annuler").confirm("Supprimer").danger().confirmed() {
            self.doomed = None;
            self.change(doomed.change);
        }
    }
}

/// Has the system ask for files to bring in.
fn choose(ui: &mut Ui<'_>) {
    let dialog = FileDialog::open_files().title("Importer des cours");
    ui.show_file_dialog("import", dialog.filter("Cours, images et fichiers Office", &works::FORMATS));
}

/// Over the whole window, while files are held above it.
fn drop_hint(ui: &mut Ui<'_>) {
    let over = ui.column().absolute().inset(0).bg(look::VOID.alpha(0.92)).items_center().justify_center();
    over.children(|ui| {
        let (w, h) = ui.window_size();
        let frame = ui.column().w(w - controls::BAR - 64.0).h(h - 64.0).rounded(16).gap(8);
        let frame = frame.border(1, look::CREAM.alpha(0.5)).items_center().justify_center();
        frame.children(|ui| {
            let title = ui.text("Dépose tes cours ici").font(look::display());
            title.text_size(38).line_height(46);
            let note =
                format!("PDF, images, textes et Office : {} fichiers à la fois, 10 Mo chacun", works::MOST);
            ui.text(note).muted().text_size(16);
        });
    });
}

/// A file being brought in. Returns the document to open once it is there.
fn import(ui: &mut Ui<'_>, works: &mut Works, task: &Task) -> Option<Document> {
    let mut opened = None;
    ui.row().w_fill().h(ROW).pr(RAIL).gap(20).items_center().children(|ui| {
        ui.column().w_fill().gap(2).children(|ui| {
            let failed = matches!(task.state, State::Failed(_));
            let name = if failed { &task.name } else { display_name(&task.name) };
            ui.text(name).text_size(16).line_height(24).truncate();
            let ink = if failed { look::BAD } else { look::SOFT };
            ui.text(task.says()).text_size(14).line_height(20).text_color(ink).truncate();
        });
        match &task.state {
            State::Done(Some(document)) => {
                if controls::press(ui, "Ouvrir", None, Look::Small).clicked() {
                    opened = Some(document.clone());
                }
            }
            State::Done(None) => {}
            State::Failed(_) => {
                if task.retries() && controls::press(ui, "Réessayer", None, Look::Small).clicked() {
                    works.retry(task.ticket);
                }
                if controls::press(ui, "Retirer", None, Look::Small).clicked() {
                    works.leave(task.ticket);
                }
            }
            _ => {
                if controls::press(ui, "Arrêter", None, Look::Small).clicked() {
                    works.leave(task.ticket);
                }
            }
        }
    });
    let line = ui.row().absolute().left(0).right(RAIL).h(1).bg(look::CREAM.alpha(0.08));
    line.bottom(0).children(|ui| {
        let share = task.share().unwrap_or(0.0);
        ui.row().w(Sizing::Percent(share)).h(1).bg(look::CREAM.alpha(0.8)).children(|_| {});
    });
    opened
}

/// What to know about a document, or else its format.
fn status(document: &Document) -> (String, Color) {
    let warning = Color::hex(0xe4c988);
    match document.extraction_status.as_deref() {
        Some("processing") => return ("Analyse en cours".into(), look::SOFT),
        Some("ready" | "") | None => {}
        Some(_) => return ("Texte à relire".into(), warning),
    }
    match document.rag_status.as_deref() {
        Some("failed") => ("Recherche à relancer".into(), warning),
        Some("indexed") if document.rag_stale => ("Recherche à actualiser".into(), warning),
        Some("pending") => ("Recherche en préparation".into(), look::SOFT),
        _ => {
            let format = document.name.rsplit_once('.').map(|(_, end)| end).filter(|end| extension(end));
            (format.map_or("Sans extension".into(), str::to_uppercase), look::SOFT)
        }
    }
}

fn format_label(value: &str) -> String {
    value.strip_prefix('.').map_or("Sans extension".into(), str::to_uppercase)
}
