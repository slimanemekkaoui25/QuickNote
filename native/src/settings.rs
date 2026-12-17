//! « Paramètres »: the student, the files on this computer, how the window looks, and what it is.
//! Only what this version really follows is here.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use cpui::accesskit::Role;
use cpui::{CursorIcon, FileDialog, FileDialogOutcome, Font, Rect, Ui};
use serde_json::Value;

use crate::api::{Ask, Done, Health, Interface, Lens, Lenses, Setting, Trouble, Upkeep};
use crate::controls::{self, ASIDE, FIELD, Look, RAIL, Switches, field, line, many, outline, plural};
use crate::icons::Icon;
use crate::look;
use crate::provider;
use crate::reminder;
use crate::structure::{self, Progress};
use crate::student::{self, Draft};

const PROJECT: &str = "https://github.com/slimanemekkaoui25/QuickNote";
const ISSUES: &str = "https://github.com/slimanemekkaoui25/QuickNote/issues";
/// The height of most pages.
const USUAL: f32 = 720.0;
/// The height of the bar that saves the profile.
const SAVE_BAR: f32 = 77.0;
/// How long « Enregistré » stays.
const SAID: Duration = Duration::from_millis(1800);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Category {
    #[default]
    Student,
    Mind,
    Lens,
    Files,
    Look,
    About,
}

impl Category {
    const ALL: [Category; 6] =
        [Category::Student, Category::Mind, Category::Lens, Category::Files, Category::Look, Category::About];

    fn name(self) -> &'static str {
        match self {
            Category::Student => "Profil élève",
            Category::Mind => "Intelligence artificielle",
            Category::Lens => "Lecture des images",
            Category::Files => "Données locales",
            Category::Look => "Apparence",
            Category::About => "À propos",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Category::Student => Icon::Hat,
            Category::Mind => Icon::Bolt,
            Category::Lens => Icon::Gallery,
            Category::Files => Icon::Box,
            Category::Look => Icon::Palette,
            Category::About => Icon::Info,
        }
    }

    fn lead(self) -> &'static str {
        match self {
            Category::Student => "Ce que QuickNote sait de toi pour adapter ses réponses et tes révisions",
            Category::Mind => "Le moteur qui te répond et qui écrit tes questions",
            Category::Lens => "Le moteur qui lit tes photos de cours et tes PDF scannés",
            Category::Files => "Tes documents et tes révisions restent sur cet appareil",
            Category::Look => "Chaque changement s'applique et s'enregistre aussitôt",
            Category::About => {
                "Un assistant de révision qui transforme tes cours en explications et en entraînements"
            }
        }
    }
}

#[derive(Default)]
pub struct Settings {
    category: Category,
    /// As shown, ahead of the server while something is being saved.
    interface: Option<Interface>,
    /// As the server last said.
    saved: Interface,
    /// One entry for each change on its way.
    pending: Vec<Setting>,
    unread: Option<String>,

    /// The whole profile as the server has it, once it was read.
    profile: Option<Option<Value>>,
    draft: Draft,
    /// What was sent and not answered yet.
    sent: Option<Draft>,
    student_trouble: Option<String>,
    profile_unread: Option<String>,
    saved_at: Option<Instant>,

    health: Option<Health>,
    busy: Option<Upkeep>,
    /// What came of the last thing done to the files, and whether it went well.
    notice: Option<(String, bool)>,
    chosen: Option<PathBuf>,
    pub reminders: reminder::Panel,
    /// The looks for a newer version: only the app installed has them.
    pub updates: Option<crate::update::Updates>,
    /// The page about the AI.
    pub mind: provider::Page,

    /// How pictures are read, once it was read.
    lenses: Option<Lenses>,
    lenses_unread: Option<String>,
    /// How far PP-StructureV3 is installed, while it is.
    installing: Option<Progress>,
    /// A choice or a removal on its way.
    lens_busy: bool,
    /// What came of the last thing done to the engines, and whether it went well.
    lens_notice: Option<(String, bool)>,
    asks: Vec<Ask>,
}

impl Settings {
    /// Reads everything again: another window may have changed it.
    pub fn refresh(&mut self) {
        self.asks.extend([Ask::ReadInterface, Ask::ReadProfile]);
        self.reminders.refresh();
        self.enter(self.category);
    }

    /// Opens one of the pages, and reads what only it shows.
    pub fn enter(&mut self, category: Category) {
        self.category = category;
        match category {
            Category::Files => self.check(),
            Category::Mind => self.mind.refresh(),
            Category::Lens => self.asks.push(Ask::ReadLens),
            _ => {}
        }
    }

    pub fn take_asks(&mut self) -> Vec<Ask> {
        let mut asks = std::mem::take(&mut self.asks);
        asks.extend(self.mind.take_asks());
        asks.extend(self.reminders.take_asks());
        asks
    }

    /// The settings to follow now.
    pub fn interface(&self) -> Interface {
        self.interface.unwrap_or_default()
    }

    pub fn category(&self) -> Category {
        self.category
    }

    pub fn profile(&self) -> Option<&Value> {
        self.profile.as_ref().and_then(Option::as_ref)
    }

    pub fn health(&self) -> Option<&Health> {
        self.health.as_ref()
    }

    pub fn notice(&self) -> Option<&str> {
        self.notice.as_ref().map(|(text, _)| text.as_str())
    }

    /// Nothing is on its way to the server.
    pub fn quiet(&self) -> bool {
        let saved = self.pending.is_empty() && self.sent.is_none() && self.reminders.quiet();
        saved && self.busy.is_none() && self.mind.quiet() && !self.lens_busy
    }

    /// PP-StructureV3 is being installed.
    pub fn lens_installing(&self) -> bool {
        self.installing.is_some()
    }

    /// How far it is installed, from 0 to 1.
    pub fn lens_progress(&self) -> Option<f32> {
        self.installing.map(|progress| progress.share)
    }

    pub fn lenses_read(&mut self, answer: Result<Lenses, Trouble>) {
        self.lens_busy = false;
        match answer {
            Ok(lenses) => {
                if !lenses.installing {
                    self.installing = None;
                } else if self.installing.is_none() {
                    // Going on since another visit of the page.
                    self.installing = Some(Progress { step: structure::Step::Python, share: 0.0 });
                }
                (self.lenses, self.lenses_unread) = (Some(lenses), None);
            }
            Err(trouble) if self.lenses.is_none() => self.lenses_unread = Some(trouble.text),
            Err(trouble) => self.lens_notice = Some((trouble.text, false)),
        }
    }

    pub fn installing(&mut self, progress: Progress) {
        // An answer late after the end says nothing more.
        if self.lenses.is_some_and(|lenses| lenses.installed.is_none()) {
            self.installing = Some(progress);
        }
    }

    /// Once installed, it is what reads: that is what it was installed for.
    pub fn installed(&mut self, answer: Result<Lenses, Trouble>) {
        self.installing = None;
        match answer {
            Ok(lenses) => {
                self.lenses = Some(lenses);
                let size = lenses.installed.map(structure::gigabytes).unwrap_or_default();
                self.lens_notice = Some((format!("PP-StructureV3 est installé ({size})."), true));
                self.lens_busy = true;
                self.asks.push(Ask::ChooseLens(Lens::Structure));
            }
            Err(trouble) => {
                let given_up = trouble.code == "STOPPED";
                self.lens_notice = Some((trouble.text, given_up));
                self.asks.push(Ask::ReadLens);
            }
        }
    }

    pub fn interface_read(&mut self, answer: Result<Interface, Trouble>) {
        match answer {
            Ok(read) => {
                self.unread = None;
                self.saved = read;
                let mut shown = read;
                for setting in &self.pending {
                    shown.set(*setting, self.interface().get(*setting));
                }
                self.interface = Some(shown);
            }
            Err(trouble) => self.unread = Some(trouble.text),
        }
    }

    pub fn interface_saved(&mut self, setting: Setting, answer: Result<Interface, Trouble>, ui: &mut Ui<'_>) {
        if let Some(trouble) = self.settle(setting, answer) {
            ui.toast(trouble).danger();
        }
    }

    /// Takes the answer to one change, unless a later one to the same setting is still on its way.
    fn settle(&mut self, setting: Setting, answer: Result<Interface, Trouble>) -> Option<String> {
        if let Some(at) = self.pending.iter().position(|pending| *pending == setting) {
            self.pending.remove(at);
        }
        let trouble = match answer {
            Ok(saved) => {
                self.saved = saved;
                None
            }
            Err(trouble) => Some(trouble.text),
        };
        if !self.pending.contains(&setting)
            && let Some(shown) = &mut self.interface
        {
            shown.set(setting, self.saved.get(setting));
        }
        trouble
    }

    fn change(&mut self, setting: Setting, on: bool) {
        let Some(shown) = &mut self.interface else { return };
        shown.set(setting, on);
        self.pending.push(setting);
        self.asks.push(Ask::SaveInterface(setting, on));
    }

    fn dirty(&self) -> bool {
        self.profile.as_ref().is_some_and(|profile| self.draft != Draft::read(profile.as_ref()))
    }

    pub fn profile_read(&mut self, answer: Result<Option<Value>, Trouble>) {
        match answer {
            Ok(profile) => {
                // What is being written is not replaced under the person's hands.
                let keep = self.dirty() || self.sent.is_some();
                if !keep {
                    self.draft = Draft::read(profile.as_ref());
                }
                (self.profile, self.profile_unread) = (Some(profile), None);
            }
            Err(trouble) => self.profile_unread = Some(trouble.text),
        }
    }

    pub fn profile_saved(&mut self, answer: Result<Option<Value>, Trouble>) {
        let sent = self.sent.take();
        match answer {
            Ok(profile) => {
                if sent.as_ref() == Some(&self.draft) {
                    self.draft = Draft::read(profile.as_ref());
                    self.saved_at = Some(Instant::now());
                }
                self.profile = Some(profile);
            }
            Err(trouble) => self.student_trouble = Some(trouble.text),
        }
    }

    fn save_profile(&mut self) {
        self.student_trouble = self.draft.missing().map(String::from);
        if self.student_trouble.is_none()
            && self.sent.is_none()
            && let Some(profile) = &self.profile
        {
            self.asks.push(Ask::SaveProfile(self.draft.write(profile.as_ref())));
            self.sent = Some(self.draft.clone());
        }
    }

    fn check(&mut self) {
        if self.busy.is_none() {
            self.upkeep(Upkeep::Check);
        }
    }

    fn upkeep(&mut self, upkeep: Upkeep) {
        self.busy = Some(upkeep.clone());
        self.asks.push(Ask::Upkeep(upkeep));
    }

    /// Returns whether everything else has to be read again.
    pub fn kept(&mut self, upkeep: &Upkeep, answer: Result<Done, Trouble>) -> bool {
        self.busy = None;
        let outcome = match answer {
            Ok(outcome) => outcome,
            Err(trouble) => {
                self.notice = Some((trouble.text, false));
                return matches!(upkeep, Upkeep::Restore(_) | Upkeep::Erase);
            }
        };
        let (text, again) = match outcome {
            Done::Checked(health) => {
                self.health = Some(health);
                return false;
            }
            Done::Cleaned { files, jobs, health } => {
                self.health = Some(health);
                let text = format!(
                    "{} mis de côté et {} supprimé{}.",
                    many(files, "fichier"),
                    many(jobs, "ancien traitement"),
                    plural(jobs)
                );
                (text, false)
            }
            Done::BackedUp => {
                let name = match upkeep {
                    Upkeep::BackUp(to) => to.file_name().unwrap_or_default().to_string_lossy(),
                    _ => "Sauvegarde".into(),
                };
                (format!("{name} est enregistré."), false)
            }
            Done::Restored { documents } => {
                (format!("Sauvegarde restaurée, avec {}.", many(documents, "document")), true)
            }
            Done::Erased => ("Toutes les données sont effacées.".into(), true),
        };
        self.notice = Some((text, true));
        if again {
            // None of it is true any more.
            (self.draft, self.profile, self.sent) = (Draft::default(), None, None);
            self.health = None;
            self.mind = provider::Page::default();
        }
        again
    }

    pub fn show(&mut self, ui: &mut Ui<'_>, held: &Switches, folder: Option<&Path>) {
        self.files_chosen(ui);
        // In the middle for a page of the usual height, and the same for all: going from one to
        // another moves neither the title nor the column beside it.
        let top = ((ui.window_size().1 - USUAL) / 2.0).max(controls::MARGIN).floor();
        ui.row().fill().pl(40).pr(40.0 - RAIL).gap(controls::GAP).justify_center().items_start().children(
            |ui| {
                ui.column().pt(top + 8.0).children(|ui| self.aside(ui));
                ui.column().w_fill().h_fill().max_w(controls::COLUMN + RAIL).children(|ui| {
                    let category = self.category;
                    ui.key(category, |ui| {
                        let shift = crate::elastic::shift(ui);
                        let page = ui.scroll().w_fill().h_fill().pr(RAIL).pt(top).pb(controls::MARGIN);
                        let ((_, held), area) = page.children_with_response(|ui| {
                            ui.column().w_fill().offset(0.0, shift).children_with_response(|ui| {
                                let title = ui.text(category.name()).font(look::display());
                                title.text_size(52).line_height(60).aria_role(Role::Heading);
                                ui.column().w_fill().pt(8).children(|ui| {
                                    ui.text(category.lead()).muted().text_size(17).line_height(26);
                                });
                                match category {
                                    Category::Student => self.student(ui),
                                    Category::Mind => self.mind.show(ui),
                                    Category::Lens => self.lens(ui),
                                    Category::Files => self.files(ui, folder),
                                    Category::Look => self.appearance(ui, held),
                                    Category::About => about(ui, self.updates.as_ref()),
                                }
                            })
                        });
                        crate::elastic::after(ui, &area, &held);
                    });
                    match category {
                        Category::Student => self.save_bar(ui),
                        Category::Mind => self.mind.save_bar(ui),
                        _ => {}
                    }
                });
            },
        );
        self.questions(ui);
    }

    fn aside(&mut self, ui: &mut Ui<'_>) {
        ui.column().w(ASIDE).children(|ui| {
            ui.column().w_fill().px(14).pb(12).children(|ui| {
                let title = ui.text("Paramètres").font(look::display()).aria_role(Role::Heading);
                title.text_size(24).line_height(32);
            });
            let mut chosen = None;
            ui.column().w_fill().gap(controls::STEP).children(|ui| {
                let at = Category::ALL.iter().position(|category| *category == self.category);
                controls::mark(ui, at.unwrap_or(0), (ASIDE, controls::ENTRY));
                for category in Category::ALL {
                    let current = category == self.category;
                    if controls::entry(ui, category.name(), category.icon(), None, current) && !current {
                        chosen = Some(category);
                    }
                }
            });
            if let Some(category) = chosen {
                self.notice = None;
                self.enter(category);
                ui.request_repaint();
            }
        });
    }

    fn appearance(&mut self, ui: &mut Ui<'_>, held: &Switches) {
        let Some(shown) = self.interface else {
            if waiting(ui, self.unread.as_deref(), "Chargement des réglages…") {
                self.unread = None;
                self.asks.push(Ask::ReadInterface);
            }
            return;
        };
        let animated = shown.get(Setting::Animations);
        let mut changes = Vec::new();
        let mut line = |ui: &mut Ui<'_>, title: &str, note: &str, setting: Setting, enabled: bool| {
            if let Some(on) = switch(ui, title, note, shown.get(setting), enabled) {
                changes.push((setting, on));
            }
        };
        controls::group(ui, "Fond");
        let sea = if !held.sea {
            "Resté fixe à l'ouverture de cette fenêtre"
        } else if !animated {
            "Les animations sont coupées : l'océan reste fixe"
        } else {
            "Les vagues bougent derrière les pages et sur les cartes"
        };
        line(ui, "Océan animé", sea, Setting::Sea, animated);
        controls::group(ui, "Animations et effets");
        let animations = if held.animations {
            "Cartes qui se retournent, transitions et océan"
        } else {
            "Coupées à l'ouverture de cette fenêtre"
        };
        line(ui, "Animations", animations, Setting::Animations, true);
        line(
            ui,
            "Lumière des réponses",
            "La mer s'éclaire en vert, orange ou rouge selon ta réponse",
            Setting::Light,
            true,
        );
        controls::group(ui, "Performance");
        line(
            ui,
            "Économie de ressources",
            "Fige l'océan après 45 secondes sans rien toucher",
            Setting::Saver,
            true,
        );
        for (setting, on) in changes {
            self.change(setting, on);
        }
    }

    fn student(&mut self, ui: &mut Ui<'_>) {
        if self.profile.is_none() {
            if waiting(ui, self.profile_unread.as_deref(), "Chargement de ton profil…") {
                self.profile_unread = None;
                self.asks.push(Ask::ReadProfile);
            }
            return;
        }
        let before = self.draft.clone();
        let draft = &mut self.draft;
        controls::group(ui, "Identité scolaire");
        field(ui, "Prénom", "", &mut draft.first_name, "Ton prénom", 140);
        field(ui, "Établissement", "", &mut draft.school, "Facultatif", 140);
        let note = "Règle le vocabulaire et la difficulté";
        choice(ui, "Niveau scolaire", note, &mut draft.level, &student::LEVELS);
        if draft.branches() {
            choice(ui, "Voie", "", &mut draft.pathway, &student::PATHWAYS);
        }

        controls::group(ui, "Apprentissage");
        choice(ui, "Objectif principal", "", &mut draft.goal, &student::GOALS);
        let offered = draft.offered();
        let note = if offered.is_empty() { "Choisis d'abord ton niveau" } else { "Celles que tu étudies" };
        if let Some(subject) = chips(ui, "Matières", note, &offered, &draft.subjects) {
            draft.choose(&subject);
        }
        if !draft.subjects.is_empty() {
            let note = format!("{} sur {} au maximum", draft.priorities.len(), student::PRIORITIES);
            let subjects = draft.subjects.clone();
            if let Some(subject) = chips(ui, "Matières prioritaires", &note, &subjects, &draft.priorities)
                && !draft.prefer(&subject)
            {
                ui.toast("Trois matières prioritaires au maximum : retires-en une d'abord.");
            }
        }
        if *draft != before {
            (self.student_trouble, self.saved_at) = (None, None);
            ui.request_repaint();
        }
        self.reminders.show(ui, !self.draft.priorities.is_empty());
    }

    /// What is not saved yet, under the page.
    fn save_bar(&mut self, ui: &mut Ui<'_>) {
        let (dirty, saving) = (self.dirty(), self.sent.is_some());
        let did = save_bar(ui, dirty, saving, self.saved_at, self.student_trouble.as_deref());
        if did.cancel {
            self.draft = Draft::read(self.profile());
            self.student_trouble = None;
            ui.clear_focus();
            ui.request_repaint();
        }
        if did.save {
            self.save_profile();
            ui.request_repaint();
        }
    }

    fn lens(&mut self, ui: &mut Ui<'_>) {
        let Some(lenses) = self.lenses else {
            if waiting(ui, self.lenses_unread.as_deref(), "Chargement des moteurs…") {
                self.lenses_unread = None;
                self.asks.push(Ask::ReadLens);
            }
            return;
        };
        if let Some((text, well)) = &self.lens_notice {
            ui.column().w_fill().pt(20).children(|ui| {
                ui.text(text).text_color(if *well { look::GOOD } else { look::BAD }).line_height(22);
            });
        }

        controls::group(ui, "Moteur");
        let mut chosen = lenses.chosen;
        let note = match chosen {
            Lens::Windows => "Rapide et déjà sur ton PC. Lit les lignes, pas les tableaux ni les formules",
            Lens::Structure => "Garde les tableaux et les formules. Environ 20 secondes par page",
        };
        let all = [(Lens::Windows, "OCR de Windows"), (Lens::Structure, "PP-StructureV3")];
        let (changed, _) = line(ui, "Moteur de lecture", note, |ui| {
            ui.column()
                .disabled(self.lens_busy)
                .children(|ui| controls::choices(ui, "Moteur de lecture", &mut chosen, &all))
        });
        if changed {
            if chosen == Lens::Structure && lenses.installed.is_none() {
                ui.toast("Installe d'abord PP-StructureV3, juste en dessous.");
            } else {
                self.lens_notice = None;
                self.lens_busy = true;
                if let Some(shown) = &mut self.lenses {
                    shown.chosen = chosen;
                }
                self.asks.push(Ask::ChooseLens(chosen));
            }
        }

        controls::group(ui, "PP-StructureV3");
        if let Some(progress) = self.installing {
            let note = format!("{} · {} %", progress.step.said(), (progress.share * 100.0).floor());
            if act(ui, "Installation en cours", &note, "Annuler", Look::Outlined, true) {
                self.asks.push(Ask::StopInstall);
            }
            meter(ui, progress.share);
            ui.column().w_fill().pt(12).children(|ui| {
                let text = "Tu peux continuer à utiliser QuickNote. Fermer la fenêtre annule l'installation.";
                ui.text(text).muted().text_size(14).line_height(20);
            });
            return;
        }
        match lenses.installed {
            None => {
                let note = format!(
                    "Environ {} à télécharger, {} sur le disque",
                    structure::gigabytes(structure::DOWNLOAD),
                    structure::gigabytes(structure::DISK)
                );
                if act(ui, "Installer PP-StructureV3", &note, "Installer", Look::Small, !self.lens_busy) {
                    ui.open_dialog("install");
                }
                if structure::short_of_memory(structure::memory()) {
                    shortage(ui);
                }
            }
            Some(bytes) => {
                value(ui, "Espace utilisé", &size(bytes));
                if structure::short_of_memory(structure::memory()) {
                    shortage(ui);
                }
                let note = "L'OCR de Windows reprend la lecture";
                if act(ui, "Supprimer PP-StructureV3", note, "Supprimer", Look::Danger, !self.lens_busy) {
                    ui.open_dialog("uninstall");
                }
            }
        }
        ui.column().w_fill().pt(18).children(|ui| {
            ui.text(format!(
                "Pendant la lecture, il prend environ {} de mémoire. Sur un petit PC, compte une \
                 minute ou plus par page. L'OCR de Windows reste le plus rapide pour du texte simple.",
                structure::gigabytes(structure::MEMORY)
            ))
            .muted()
            .text_size(14)
            .line_height(20);
        });
    }

    fn files(&mut self, ui: &mut Ui<'_>, folder: Option<&Path>) {
        let busy = self.busy.clone();
        let free = busy.as_ref().is_none_or(|busy| *busy == Upkeep::Check);
        let mut wanted = None;
        if let Some((text, well)) = &self.notice {
            ui.column().w_fill().pt(20).children(|ui| {
                ui.text(text).text_color(if *well { look::GOOD } else { look::BAD }).line_height(22);
            });
        }

        controls::group(ui, "Sauvegarde");
        let making = matches!(busy, Some(Upkeep::BackUp(_)));
        let label = if making { "Création…" } else { "Créer l'archive" };
        let note = "Documents, conversations, profil et progression, sans les clés API";
        if act(ui, "Créer une sauvegarde", note, label, Look::Small, free) {
            let name = jiff::Zoned::now().strftime("QuickNote-%Y-%m-%d.quicknote").to_string();
            let dialog = FileDialog::save_file().title("Enregistrer la sauvegarde").file_name(name);
            ui.show_file_dialog("backup", dialog.filter("Sauvegarde QuickNote", &["quicknote"]));
        }
        let restoring = matches!(busy, Some(Upkeep::Restore(_)));
        let label = if restoring { "Restauration…" } else { "Choisir un fichier" };
        let note = "Remplace les données actuelles, garde les clés API";
        if act(ui, "Restaurer une sauvegarde", note, label, Look::Small, free) {
            let dialog = FileDialog::open_file().title("Choisir une sauvegarde");
            ui.show_file_dialog("restore", dialog.filter("Sauvegarde QuickNote", &["quicknote"]));
        }

        controls::group(ui, "Stockage");
        let repairable = self.health.as_ref().is_some_and(|health| health.repairable);
        let label = match &busy {
            Some(Upkeep::Clean) => "Nettoyage…",
            Some(Upkeep::Check) => "Vérification…",
            _ if repairable => "Nettoyer",
            _ => "Vérifier",
        };
        let state = self.health.as_ref().map_or("Pas encore vérifiée".into(), condition);
        if act(ui, "Intégrité locale", &state, label, Look::Small, busy.is_none()) {
            if repairable {
                ui.open_dialog("clean");
            } else {
                wanted = Some(Upkeep::Check);
            }
        }
        if let Some(health) = &self.health {
            value(ui, "Espace utilisé", &size(health.storage.total_bytes));
            value(ui, "Documents", &health.documents.total.to_string());
        }
        if let Some(folder) = folder {
            let place = folder.display().to_string();
            if act(ui, "Dossier des données", &place, "Ouvrir", Look::Small, true) {
                open(&place);
            }
        }

        controls::group(ui, "Réinitialisation");
        let erasing = busy == Some(Upkeep::Erase);
        let label = if erasing { "Suppression…" } else { "Tout effacer" };
        let note = "Supprime documents, conversations, profil et réglages. Irréversible.";
        if act(ui, "Effacer toutes les données", note, label, Look::Danger, free) {
            ui.open_dialog("erase");
        }
        if let Some(upkeep) = wanted {
            self.notice = None;
            self.upkeep(upkeep);
        }
    }

    /// The files named in the system's own dialogs.
    fn files_chosen(&mut self, ui: &mut Ui<'_>) {
        let chosen = |key: &str| match ui.file_dialog_outcome(key) {
            Some(FileDialogOutcome::Chosen([path, ..])) => Some(Ok(path.clone())),
            Some(FileDialogOutcome::Unavailable) => Some(Err(())),
            _ => None,
        };
        let (backup, restore) = (chosen("backup"), chosen("restore"));
        let unavailable = matches!(backup, Some(Err(()))) || matches!(restore, Some(Err(())));
        if unavailable {
            self.notice = Some(("Windows n'a pas pu ouvrir le choix de fichier.".into(), false));
        }
        if let Some(Ok(mut path)) = backup {
            if path.extension().is_none_or(|end| !end.eq_ignore_ascii_case("quicknote")) {
                let mut name = path.into_os_string();
                name.push(".quicknote");
                path = name.into();
            }
            self.notice = None;
            self.upkeep(Upkeep::BackUp(path));
        }
        if let Some(Ok(path)) = restore {
            self.chosen = Some(path);
            ui.open_dialog("restore");
        }
    }

    fn questions(&mut self, ui: &mut Ui<'_>) {
        let mut wanted = None;
        if let Some(health) = &self.health {
            let text = format!(
                "{} inutilisés : QuickNote les garde 30 jours de côté. {} terminés seront supprimés. Tes \
                 documents restent intacts.",
                many(health.files.quarantine_candidates, "fichier"),
                many(health.jobs.expired_terminal, "ancien traitement"),
            );
            let dialog = ui.alert_dialog("clean", "Nettoyer les fichiers temporaires ?").description(text);
            if dialog.cancel("Annuler").confirm("Nettoyer").confirmed() {
                wanted = Some(Upkeep::Clean);
            }
        }
        if let Some(path) = self.chosen.clone() {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let dialog = ui.alert_dialog("restore", "Restaurer cette sauvegarde ?").description(format!(
                "« {name} » remplacera les documents, les conversations, le profil et la progression \
                 actuels. Les clés API de cet appareil sont conservées."
            ));
            if dialog.cancel("Annuler").confirm("Restaurer").danger().confirmed() {
                self.chosen = None;
                wanted = Some(Upkeep::Restore(path));
            }
        }
        let dialog = ui.alert_dialog("erase", "Effacer toutes les données QuickNote ?").description(
            "Les documents, les supports, les conversations, le profil et les réglages de cet appareil \
             seront supprimés, clés API comprises. Tu ne pourras pas revenir en arrière.",
        );
        if dialog.cancel("Annuler").confirm("Effacer définitivement").danger().confirmed() {
            wanted = Some(Upkeep::Erase);
        }
        if let Some(upkeep) = wanted {
            self.notice = None;
            self.upkeep(upkeep);
        }
        let dialog = ui.alert_dialog("install", "Installer PP-StructureV3 ?").description(format!(
            "QuickNote va télécharger environ {} : Python depuis python.org, Paddle depuis PyPI et les \
             modèles depuis les serveurs de PaddlePaddle. Chaque fichier est vérifié. Il faut ensuite {} \
             sur le disque.",
            structure::gigabytes(structure::DOWNLOAD),
            structure::gigabytes(structure::DISK)
        ));
        if dialog.cancel("Annuler").confirm("Installer").confirmed() {
            self.lens_notice = None;
            self.installing = Some(Progress { step: structure::Step::Python, share: 0.0 });
            self.asks.push(Ask::Install);
        }
        let dialog = ui.alert_dialog("uninstall", "Supprimer PP-StructureV3 ?").description(
            "Ses fichiers seront effacés de cet appareil. Tes documents déjà lus ne changent pas, et l'OCR \
             de Windows lira les prochains. Tu pourras le réinstaller.",
        );
        if dialog.cancel("Annuler").confirm("Supprimer").danger().confirmed() {
            self.lens_notice = None;
            self.lens_busy = true;
            self.asks.push(Ask::Uninstall);
        }
    }
}

/// Says this PC has too little memory for PP-StructureV3.
fn shortage(ui: &mut Ui<'_>) {
    let Some(memory) = structure::memory() else { return };
    ui.column().w_fill().pt(12).children(|ui| {
        let text = format!(
            "Ce PC a {} de mémoire : PP-StructureV3 en prendrait presque tout, et la lecture \
             serait très lente, voire impossible. L'OCR de Windows y convient mieux.",
            structure::gigabytes(memory)
        );
        ui.text(text).text_color(look::BAD).text_size(14).line_height(20);
    });
}

/// How far something long is, in a thin line.
fn meter(ui: &mut Ui<'_>, share: f32) {
    ui.column().w_fill().pt(4).children(|ui| {
        ui.row().w_fill().h(3).rounded(2).bg(look::CREAM.alpha(0.12)).children(|ui| {
            let filled = ui.row().h(3).rounded(2).w(cpui::Sizing::Percent(share.clamp(0.0, 1.0)));
            filled.bg(look::CREAM).children(|_| {});
        });
    });
}

/// What was chosen in the bar under a page.
#[derive(Default)]
pub(crate) struct Did {
    pub save: bool,
    pub cancel: bool,
}

/// The bar under a page whose changes wait for « Enregistrer ». It is there only when there is
/// something to save, or to say about it.
pub(crate) fn save_bar(
    ui: &mut Ui<'_>,
    dirty: bool,
    saving: bool,
    saved_at: Option<Instant>,
    trouble: Option<&str>,
) -> Did {
    let mut did = Did::default();
    let said = saved_at.map(|at| SAID.saturating_sub(at.elapsed())).filter(|left| !left.is_zero());
    if let Some(left) = said {
        ui.request_repaint_after(left);
    }
    if !dirty && !saving && said.is_none() && trouble.is_none() {
        return did;
    }
    ui.column().w_fill().pr(RAIL).children(|ui| {
        ui.row().w_fill().h(1).bg(look::CREAM.alpha(0.2)).children(|_| {});
        ui.row().w_fill().h(SAVE_BAR - 1.0).gap(10).children(|ui| {
            ui.column().w_fill().children(|ui| match trouble {
                Some(text) => ui.text(text).text_size(14).text_color(look::BAD).response(),
                None if saving => ui.text("Enregistrement…").text_size(14).muted().response(),
                None if !dirty => ui.text("Enregistré").text_size(14).text_color(look::GOOD).response(),
                None => ui.text("Modifications non enregistrées").text_size(14).muted().response(),
            });
            if dirty && !saving {
                did.cancel = controls::press(ui, "Annuler", None, Look::Outlined).clicked();
                did.save = controls::press(ui, "Enregistrer", None, Look::Filled).clicked();
            }
        });
    });
    if did.save || did.cancel {
        ui.request_repaint();
    }
    did
}

fn about(ui: &mut Ui<'_>, updates: Option<&crate::update::Updates>) {
    use crate::update::State;
    controls::group(ui, "Cette installation");
    value(ui, "Version", env!("CARGO_PKG_VERSION"));
    value(ui, "Affichage", "Rust, dessiné par le processeur");
    value(ui, "Stockage", "SQLite, sur cet appareil");
    controls::group(ui, "Mises à jour");
    match updates {
        None => value(ui, "Mises à jour", "Seulement pour l'application installée"),
        Some(updates) => {
            let note = "Télécharge les nouvelles versions et propose de redémarrer";
            if let Some(on) = switch(ui, "Mises à jour automatiques", note, updates.automatic(), true) {
                updates.set_automatic(on);
                ui.request_repaint();
            }
            let state = updates.state();
            let said = match &state {
                State::Unknown => "Pas encore vérifié".to_string(),
                State::Looking => "Recherche en cours…".to_string(),
                State::Current => "QuickNote est à jour".to_string(),
                State::Newer(version) => format!("La version {version} est disponible"),
                State::Fetching(version) => format!("Téléchargement de la version {version}…"),
                State::Ready(version) => format!("La version {version} est prête"),
                State::Unreached => "Le serveur des mises à jour ne répond pas".to_string(),
                State::Refused => {
                    "Une mise à jour trouvée n'était pas signée par QuickNote : ignorée".to_string()
                }
            };
            let busy = matches!(state, State::Looking | State::Fetching(_));
            let (label, wanted) = match state {
                State::Newer(_) => ("Télécharger", 1),
                State::Ready(_) => ("Redémarrer", 2),
                _ => ("Rechercher maintenant", 0),
            };
            if act(ui, "État", &said, label, Look::Small, !busy) {
                match wanted {
                    1 => updates.fetch_now(),
                    2 => updates.restart(),
                    _ => updates.look_now(),
                }
                ui.request_repaint();
            }
        }
    }
    controls::group(ui, "Ressources");
    let note = "Dépôt et documentation, dans ton navigateur";
    if act(ui, "Projet QuickNote", note, "Ouvrir le projet", Look::Small, true) {
        controls::browse(PROJECT);
    }
    let note = "Décrire un bug ou proposer une amélioration";
    if act(ui, "Signaler un problème", note, "Ouvrir le suivi", Look::Small, true) {
        controls::browse(ISSUES);
    }
    controls::group(ui, "Confidentialité");
    ui.column().w_fill().pt(18).children(|ui| {
        ui.text(
            "Tes documents et conversations restent enregistrés sur cet appareil. Les diagnostics \
             techniques ne sont jamais envoyés. Lorsqu'un fournisseur IA en ligne est actif, QuickNote ne \
             lui transmet que la demande et les extraits nécessaires à la réponse.",
        )
        .muted()
        .line_height(24);
    });
}

/// The whole line turns it on or off. Returns what it was turned to.
pub(crate) fn switch(ui: &mut Ui<'_>, title: &str, note: &str, on: bool, enabled: bool) -> Option<bool> {
    let mut next = on;
    let (_, line) = line(ui, title, note, |ui| {
        // As wide as what is drawn: the room for a label would push it off the edge of the line.
        ui.row().w(36).children(|ui| {
            ui.switch(&mut next, "").aria_label(title).aria_description(note).disabled(!enabled).response()
        })
    });
    if enabled && line.hovered() {
        ui.set_cursor(CursorIcon::Pointer);
    }
    if enabled && line.clicked() {
        next = !on;
    }
    (next != on).then_some(next)
}

pub(crate) fn act(ui: &mut Ui<'_>, title: &str, note: &str, label: &str, look: Look, enabled: bool) -> bool {
    let (clicked, _) = line(ui, title, note, |ui| {
        ui.column()
            .disabled(!enabled)
            .opacity(if enabled { 1.0 } else { 0.5 })
            .children(|ui| controls::press(ui, label, None, look).clicked())
    });
    clicked && enabled
}

fn value(ui: &mut Ui<'_>, title: &str, value: &str) {
    line(ui, title, "", |ui| ui.text(value).muted().text_size(14).response());
}

fn choice(ui: &mut Ui<'_>, title: &str, note: &str, chosen: &mut String, options: &[(&str, &str)]) {
    let mut listed = Vec::with_capacity(options.len() + 1);
    if options.iter().all(|(id, _)| id != chosen) {
        listed.push((chosen.clone(), "À sélectionner".to_string()));
    }
    listed.extend(options.iter().map(|(id, name)| (id.to_string(), name.to_string())));
    line(ui, title, note, |ui| ui.select(chosen, &listed).w(FIELD).aria_label(title).response());
}

/// Words to pick among. Returns the one that was clicked.
fn chips(ui: &mut Ui<'_>, title: &str, note: &str, offered: &[String], chosen: &[String]) -> Option<String> {
    let mut picked = None;
    ui.column().w_fill().pt(16).pb(18).gap(14).children(|ui| {
        let edge = ui.row().absolute().left(0).right(0).h(1).bg(look::CREAM.alpha(0.08));
        edge.bottom(0).children(|_| {});
        ui.column().w_fill().gap(2).children(|ui| {
            ui.text(title).text_size(16).line_height(24);
            ui.text(note).muted().text_size(14).line_height(20);
        });
        if !offered.is_empty() {
            ui.key(title, |ui| {
                ui.flow().w_fill().gap(8).children(|ui| {
                    for subject in offered {
                        let on = chosen.contains(subject);
                        if ui.key(subject, |ui| chip(ui, title, subject, on)) {
                            picked = Some(subject.clone());
                        }
                    }
                });
            });
        }
    });
    picked
}

fn chip(ui: &mut Ui<'_>, group: &str, text: &str, on: bool) -> bool {
    const HEIGHT: f32 = 34.0;
    let font = Font::ui(14.0);
    let width = (ui.font_system().measure(font, text) + 26.0).ceil();
    let chip = ui.canvas(width, HEIGHT).focusable().rounded(8).aria_role(Role::CheckBox);
    let chip = chip.aria_label(format_args!("{group} : {text}"));
    let chip = chip.aria_value(if on { "choisie" } else { "non choisie" }).paint(|p| {
        let whole = Rect::new(0.0, 0.0, width, HEIGHT);
        let over = p.response().hovered();
        p.rounded(whole, 8.0, look::CREAM.alpha(if over { 0.09 } else { 0.035 }));
        if on {
            outline(p, whole, 8.0, look::CREAM.alpha(0.6));
        }
        p.text(font, (13.0, 7.5), text, if on || over { look::CREAM } else { look::SOFT });
    });
    controls::feel(ui, &chip);
    chip.clicked()
}

/// In place of what is not there yet. Returns whether to ask again.
pub(crate) fn waiting(ui: &mut Ui<'_>, trouble: Option<&str>, text: &str) -> bool {
    let mut again = false;
    ui.column().w_fill().pt(40).gap(18).children(|ui| match trouble {
        Some(trouble) => {
            ui.text("Tes réglages n'ont pas pu être chargés.").text_size(17);
            ui.text(trouble).text_color(look::BAD).line_height(22);
            again = controls::button(ui, "Réessayer", Icon::Play, Look::Outlined);
        }
        None => {
            let width = controls::column_width(ui);
            crate::skeleton::list(ui, width, 4, text);
        }
    });
    again
}

fn condition(health: &Health) -> String {
    let missing = health.documents.missing;
    if missing > 0 {
        format!("{} ne sont plus sur le disque", many(missing, "document"))
    } else if health.status == "degraded" {
        "La base a un problème : crée une sauvegarde, puis restaure une ancienne".into()
    } else if health.repairable {
        "Des fichiers temporaires peuvent être nettoyés".into()
    } else {
        "Base, documents et fichiers vérifiés".into()
    }
}

fn size(bytes: u64) -> String {
    let (value, unit) = match bytes {
        0..1024 => return format!("{bytes} o"),
        1024..1_048_576 => return format!("{} Ko", (bytes as f64 / 1024.0).round()),
        1_048_576..1_073_741_824 => (bytes as f64 / 1_048_576.0, "Mo"),
        _ => (bytes as f64 / 1_073_741_824.0, "Go"),
    };
    format!("{value:.1} {unit}").replace('.', ",")
}

/// Shows the person's own folder outside of the window.
fn open(target: &str) {
    let program = if cfg!(windows) { "explorer.exe" } else { "xdg-open" };
    let _ = std::process::Command::new(program).arg(target).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trouble() -> Trouble {
        Trouble { code: String::new(), text: "non".into() }
    }

    #[test]
    fn a_late_answer_does_not_undo_a_newer_click() {
        let mut settings = Settings::default();
        settings.interface_read(Ok(Interface::default()));
        settings.change(Setting::Sea, false);
        settings.change(Setting::Sea, true);
        let mut first = Interface::default();
        first.set(Setting::Sea, false);
        assert_eq!(settings.settle(Setting::Sea, Ok(first)), None);
        assert!(settings.interface().get(Setting::Sea), "the second click is still on its way");
        settings.settle(Setting::Sea, Ok(Interface::default()));
        assert!(settings.interface().get(Setting::Sea) && settings.quiet());
    }

    #[test]
    fn a_refused_change_is_taken_back() {
        let mut settings = Settings::default();
        settings.interface_read(Ok(Interface::default()));
        settings.change(Setting::Animations, false);
        settings.change(Setting::Light, false);
        assert!(!settings.interface().get(Setting::Animations));
        assert!(settings.settle(Setting::Animations, Err(trouble())).is_some());
        assert!(settings.interface().get(Setting::Animations));
        assert!(!settings.interface().get(Setting::Light), "the other one is not concerned");
    }

    #[test]
    fn reading_again_keeps_what_is_being_written() {
        let mut settings = Settings::default();
        settings.profile_read(Ok(None));
        settings.draft.first_name = "Léa".into();
        settings.profile_read(Ok(None));
        assert_eq!(settings.draft.first_name, "Léa");
        settings.save_profile();
        assert!(settings.student_trouble.is_some() && settings.asks.is_empty(), "incomplete");
    }

    #[test]
    fn counts_and_sizes_read_well() {
        assert_eq!(many(1, "ancien traitement"), "1 ancien traitement");
        assert_eq!(many(2, "ancien traitement"), "2 anciens traitements");
        assert_eq!(
            [size(12), size(2048), size(1_572_864), size(3 << 30)],
            ["12 o", "2 Ko", "1,5 Mo", "3,0 Go"]
        );
    }
}
