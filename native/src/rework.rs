//! The questions of a quiz, or the cards of a deck, written one by one: the list on the left, the one
//! at hand beside it.

use cpui::accesskit::Role;
use cpui::{Color, Font, FontWeight, Rect, Shortcut, Ui};

use crate::api::{Choice, Item, Trouble};
use crate::controls::{self, ASIDE, ENTRY, GAP, Look, MARGIN, RAIL, STEP};
use crate::icons::Icon;
use crate::look;
use crate::prose;

/// What the server takes.
const MOST: usize = 40;
const SHORT: usize = 1200;
const LONG: usize = 2500;
const CHOICE: usize = 700;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Done {
    /// Asks for it to be written down.
    Save,
    /// Nothing is being written any more, and whether it was to go somewhere else.
    Left(bool),
}

pub struct Rework {
    quiz: bool,
    items: Vec<Item>,
    before: Vec<Item>,
    at: usize,
    pub version: u64,
    saving: bool,
    trouble: Option<String>,
    leaving: bool,
    /// Whether that was to go somewhere else, rather than with « Annuler ».
    called: bool,
    /// How many were added, so that each has a name of its own.
    added: usize,
}

impl Rework {
    pub fn new(quiz: bool, items: &[Item], version: u64) -> Rework {
        let items = items.to_vec();
        Rework {
            quiz,
            before: items.clone(),
            items,
            at: 0,
            version,
            saving: false,
            trouble: None,
            leaving: false,
            called: false,
            added: 0,
        }
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn saving(&self) -> bool {
        self.saving
    }

    /// Whether leaving would lose something.
    pub fn busy(&self) -> bool {
        self.items != self.before
    }

    /// Asks whether to give it up, the next time it is drawn.
    pub fn leave(&mut self) {
        (self.leaving, self.called) = (true, true);
    }

    pub fn refused(&mut self, trouble: &Trouble) {
        self.saving = false;
        self.trouble = Some(match trouble.code.contains("VERSION_CONFLICT") {
            true => "Ce document a changé entre-temps. Annule pour voir la dernière version.".into(),
            false => trouble.text.clone(),
        });
    }

    fn what(&self) -> &'static str {
        if self.quiz { "question" } else { "carte" }
    }

    /// The first one that cannot be kept as it is, and why.
    fn unfinished(&self) -> Option<(usize, &'static str)> {
        self.items.iter().enumerate().find_map(|(i, item)| Some((i, missing(self.quiz, item)?)))
    }

    fn add(&mut self) {
        let known = |id: &str| self.items.iter().chain(&self.before).any(|item| item.id == id);
        let id = loop {
            self.added += 1;
            let id = format!("ajout:{}:{}", self.version, self.added);
            if !known(&id) {
                break id;
            }
        };
        let choice = |n: usize| Choice { id: format!("{id}:choice:{n}"), text: String::new() };
        let choices = if self.quiz { (1..=4).map(choice).collect() } else { Vec::new() };
        self.at = (self.at + 1).min(self.items.len());
        self.items.insert(self.at, Item { id, choices, ..Item::default() });
    }

    fn remove(&mut self) {
        if self.items.len() > 1 {
            self.items.remove(self.at);
            self.at = self.at.min(self.items.len() - 1);
        }
    }

    fn shift(&mut self, to: usize) {
        self.items.swap(self.at, to);
        self.at = to;
    }

    /// Declares the screen.
    pub fn show(&mut self, ui: &mut Ui<'_>, name: &str) -> Option<Done> {
        let unfinished = self.unfinished();
        let ready = self.busy() && !self.saving && unfinished.is_none();
        let mut save = ui.shortcut_pressed(Shortcut::command('s'));
        ui.column().fill().pl(40).pr(40.0 - RAIL).pt(32).children(|ui| {
            ui.row().w_fill().pr(RAIL).gap(12).items_center().children(|ui| {
                ui.column().w_fill().gap(2).children(|ui| {
                    let title = ui.text(name).font(look::display()).aria_role(Role::Heading);
                    title.text_size(30).line_height(38).truncate();
                    let (note, ink) = match (&self.trouble, unfinished) {
                        (Some(text), _) => (text.clone(), look::BAD),
                        (None, Some((i, why))) => {
                            let what = if self.quiz { "Question" } else { "Carte" };
                            (format!("{what} {} : {why}", i + 1), look::SOFT)
                        }
                        (None, None) => ("Une session commencée repartira du début".to_string(), look::SOFT),
                    };
                    ui.text(&note).text_size(14).line_height(20).text_color(ink);
                });
                if controls::press(ui, "Annuler", None, Look::Outlined).clicked() && !self.saving {
                    (self.leaving, self.called) = (true, false);
                }
                let label = if self.saving { "Enregistrement…" } else { "Enregistrer" };
                save |= controls::go(ui, label, None, ready);
            });
            let room = (ui.window_size().1 - 92.0).max(0.0);
            ui.row().w_fill().h_fill().gap(GAP - RAIL).justify_center().items_start().children(|ui| {
                self.list(ui, room);
                ui.key(("one", self.items[self.at].id.clone()), |ui| {
                    let shift = crate::elastic::shift(ui);
                    let page = ui.scroll().w_fill().max_w(controls::COLUMN + RAIL).h_fill().pr(RAIL);
                    let ((_, held), area) = page.children_with_response(|ui| {
                        let page = ui.column().w_fill().min_h(room).pt(24).pb(MARGIN);
                        page.justify_center().offset(0.0, shift).children_with_response(|ui| self.one(ui))
                    });
                    crate::elastic::after(ui, &area, &held);
                });
            });
        });
        if save && ready {
            (self.saving, self.trouble) = (true, None);
            ui.request_repaint();
            return Some(Done::Save);
        }
        self.question(ui)
    }

    fn question(&mut self, ui: &mut Ui<'_>) -> Option<Done> {
        if std::mem::take(&mut self.leaving) {
            if !self.busy() {
                return Some(Done::Left(self.called));
            }
            ui.open_dialog("abandon");
        }
        let dialog = ui.alert_dialog("abandon", "Abandonner les modifications ?");
        let dialog = dialog.description("Ce que tu as changé depuis le dernier enregistrement sera perdu.");
        let dialog = dialog.cancel("Continuer d'écrire").confirm("Abandonner").danger();
        dialog.confirmed().then_some(Done::Left(self.called))
    }

    fn list(&mut self, ui: &mut Ui<'_>, room: f32) {
        let (mut chosen, mut add) = (None, false);
        ui.scroll().w(ASIDE + RAIL).h_fill().pr(RAIL).children(|ui| {
            let column = ui.column().w_fill().min_h(room).pt(24).pb(MARGIN);
            column.justify_center().children(|ui| {
                ui.column().w_fill().gap(STEP).children(|ui| {
                    controls::mark(ui, self.at, (ASIDE, ENTRY));
                    for (i, item) in self.items.iter().enumerate() {
                        let text = if self.quiz { &item.question } else { &item.front };
                        let wrong = missing(self.quiz, item).is_some();
                        if ui.key(&item.id, |ui| entry(ui, i + 1, text, i == self.at, wrong)) {
                            chosen = Some(i);
                        }
                    }
                });
                if self.items.len() < MOST {
                    ui.column().w_fill().pt(20).children(|ui| {
                        let label = format!("Ajouter une {}", self.what());
                        add = controls::button(ui, &label, Icon::Plus, Look::Outlined);
                    });
                }
            });
        });
        if self.saving {
            return;
        }
        if add {
            self.add();
            ui.clear_focus();
            ui.request_repaint();
        } else if let Some(chosen) = chosen {
            self.at = chosen;
            ui.request_repaint();
        }
    }

    fn one(&mut self, ui: &mut Ui<'_>) {
        let (at, count, saving) = (self.at, self.items.len(), self.saving);
        let what = if self.quiz { "Question" } else { "Carte" };
        let (mut to, mut remove) = (None, false);
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            let title = ui.text(format_args!("{what} {} sur {count}", at + 1)).font(look::display());
            title.text_size(26).line_height(34);
            ui.spacer();
            if at > 0 && controls::press(ui, "Monter", None, Look::Small).clicked() {
                to = Some(at - 1);
            }
            if at + 1 < count && controls::press(ui, "Descendre", None, Look::Small).clicked() {
                to = Some(at + 1);
            }
            remove = count > 1 && controls::press(ui, "Supprimer", None, Look::Danger).clicked();
        });
        let item = &mut self.items[at];
        ui.column().w_fill().pt(24).gap(22).children(|ui| {
            if self.quiz {
                area(ui, "Question", "Ce que tu veux vérifier", &mut item.question, SHORT, (saving, true));
                choices(ui, item, saving);
                let empty = "Ce qui s'affiche après la correction";
                area(ui, "Explication", empty, &mut item.explanation, LONG, (saving, false));
            } else {
                area(ui, "Recto", "La question", &mut item.front, SHORT, (saving, true));
                area(ui, "Verso", "La réponse", &mut item.back, LONG, (saving, false));
                area(ui, "À retenir", "Facultatif", &mut item.takeaway, SHORT, (saving, false));
            }
        });
        if saving {
            return;
        }
        if let Some(to) = to {
            self.shift(to);
            ui.request_repaint();
        } else if remove {
            self.remove();
            ui.clear_focus();
            ui.request_repaint();
        }
    }
}

/// What it lacks to be kept, as the server sees it.
fn missing(quiz: bool, item: &Item) -> Option<&'static str> {
    let empty = |text: &str| text.trim().is_empty();
    if !quiz {
        return match (empty(&item.front), empty(&item.back)) {
            (true, _) => Some("il manque le recto"),
            (_, true) => Some("il manque le verso"),
            _ => None,
        };
    }
    let plain = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let texts: Vec<String> = item.choices.iter().map(|choice| plain(&choice.text)).collect();
    if empty(&item.question) {
        Some("il manque l'énoncé")
    } else if texts.len() != 4 || texts.iter().any(String::is_empty) {
        Some("il faut quatre réponses")
    } else if texts.iter().enumerate().any(|(i, text)| texts[..i].contains(text)) {
        Some("deux réponses sont identiques")
    } else if !item.choices.iter().any(|choice| choice.id == item.correct_choice_id) {
        Some("coche la bonne réponse")
    } else if empty(&item.explanation) {
        Some("il manque l'explication")
    } else {
        None
    }
}

/// One of the list: its number, and how it begins.
fn entry(ui: &mut Ui<'_>, number: usize, text: &str, chosen: bool, wrong: bool) -> bool {
    let (font, mono) = (Font::ui(15.0).weight(FontWeight(if chosen { 500 } else { 400 })), Font::mono(13.0));
    let begins = prose::heard(text).split_whitespace().take(12).collect::<Vec<_>>().join(" ");
    let begins = if begins.is_empty() { "À écrire" } else { &begins };
    let name = controls::shorten(ui, begins, font, ASIDE - 44.0 - 28.0);
    let line = ui.canvas(ASIDE, ENTRY).focusable().rounded(8).aria_role(Role::Button);
    let line = line.aria_label(format_args!("{number}. {begins}")).paint(|p| {
        let over = p.response().hovered();
        if over {
            p.rounded(Rect::new(0.0, 0.0, ASIDE, ENTRY), 8.0, look::CREAM.alpha(0.045));
        }
        let ink = if chosen || over { look::CREAM } else { look::SOFT };
        p.text(mono, (14.0, 14.0), number.to_string(), look::SOFT);
        p.text(font, (44.0, 12.0), &name, ink);
        if wrong {
            p.rounded(Rect::new(ASIDE - 20.0, ENTRY / 2.0 - 3.0, 6.0, 6.0), 3.0, look::BAD);
        }
    });
    controls::feel(ui, &line);
    line.clicked()
}

/// A text under its name, that grows with what is written.
fn area(ui: &mut Ui<'_>, name: &str, empty: &str, text: &mut String, longest: usize, how: (bool, bool)) {
    let (still, first) = how;
    ui.column().w_fill().gap(8).children(|ui| {
        ui.text(name).muted().text_size(14).line_height(20);
        framed(ui, name, |ui| {
            let input = ui.textarea(text).multiline(1).max_rows(8).unframed().max_length(longest);
            let input = if still { input.read_only() } else { input };
            let input = if first { input.autofocus() } else { input };
            input.placeholder(empty).aria_label(name).w_fill().response().focused()
        });
    });
}

fn framed(ui: &mut Ui<'_>, name: &str, field: impl FnOnce(&mut Ui<'_>) -> bool) {
    ui.key(("frame", name.to_string()), |ui| {
        let lit = ui.local_mut("lit", || false, |lit| *lit);
        let frame = ui.column().w_fill().px(14).py(11).rounded(10).bg(look::CREAM.alpha(0.045));
        let now = frame.border(1, look::CREAM.alpha(if lit { 0.4 } else { 0.16 })).children(field);
        if now != lit {
            ui.local_mut("lit", || false, |lit| *lit = now);
            ui.request_repaint();
        }
    });
}

/// The four answers. The good one is the one ticked.
fn choices(ui: &mut Ui<'_>, item: &mut Item, still: bool) {
    const SIDE: f32 = 24.0;
    ui.column().w_fill().gap(8).children(|ui| {
        ui.text("Réponses, la bonne est cochée").muted().text_size(14).line_height(20);
        for (i, choice) in item.choices.iter_mut().enumerate() {
            let letter = char::from(b'A' + i as u8);
            let good = choice.id == item.correct_choice_id;
            ui.row().w_fill().gap(12).items_center().children(|ui| {
                let tick = ui.canvas(SIDE, SIDE).focusable().rounded(12).aria_role(Role::RadioButton);
                let tick = tick.aria_label(format_args!("{letter} est la bonne réponse"));
                let tick = tick.aria_value(if good { "coché" } else { "" }).paint(|p| {
                    let whole = Rect::new(0.0, 0.0, SIDE, SIDE);
                    let ink: Color = if good { look::GOOD } else { look::CREAM };
                    let faint = if good || p.response().hovered() { 0.9 } else { 0.35 };
                    controls::outline(p, whole, SIDE / 2.0, ink.alpha(faint));
                    if good {
                        p.rounded(Rect::new(7.0, 7.0, 10.0, 10.0), 5.0, ink);
                    }
                });
                controls::feel(ui, &tick);
                if tick.clicked() && !still {
                    item.correct_choice_id = choice.id.clone();
                    ui.request_repaint();
                }
                let name = format!("Réponse {letter}");
                framed(ui, &name, |ui| {
                    let input = ui.textarea(&mut choice.text).multiline(1).max_rows(4).unframed();
                    let input = if still { input.read_only() } else { input };
                    let input = input.placeholder(&name).max_length(CHOICE).aria_label(&name);
                    input.w_fill().response().focused()
                });
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question() -> Item {
        let choice = |n: &str| Choice { id: n.into(), text: format!("Réponse {n}") };
        Item {
            id: "q1".into(),
            question: "Combien ?".into(),
            choices: ["1", "2", "3", "4"].map(choice).to_vec(),
            correct_choice_id: "2".into(),
            explanation: "Parce que.".into(),
            ..Item::default()
        }
    }

    #[test]
    fn a_question_says_what_it_lacks() {
        let lacks = |change: fn(&mut Item)| {
            let mut item = question();
            change(&mut item);
            missing(true, &item)
        };
        assert_eq!(lacks(|_| {}), None);
        assert_eq!(lacks(|q| q.question = "  ".into()), Some("il manque l'énoncé"));
        assert_eq!(lacks(|q| q.choices[3].text.clear()), Some("il faut quatre réponses"));
        assert_eq!(lacks(|q| q.choices[3].text = "réponse  1".into()), Some("deux réponses sont identiques"));
        assert_eq!(lacks(|q| q.correct_choice_id.clear()), Some("coche la bonne réponse"));
        assert_eq!(lacks(|q| q.explanation.clear()), Some("il manque l'explication"));
    }

    #[test]
    fn cards_are_added_moved_and_taken_away() {
        let card = |id: &str| Item { id: id.into(), front: id.into(), back: "v".into(), ..Item::default() };
        let mut work = Rework::new(false, &[card("a"), card("b")], 3);
        assert!(!work.busy());
        work.add();
        work.add();
        assert_eq!((work.at, work.items.len(), work.unfinished().map(|(i, _)| i)), (2, 4, Some(1)));
        assert_ne!(work.items[1].id, work.items[2].id);
        work.remove();
        work.at = 1;
        work.remove();
        work.shift(0);
        assert_eq!(work.items.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(), ["b", "a"]);
        assert!(work.busy());
        work.remove();
        work.remove();
        assert_eq!(work.items.len(), 1, "the last one stays");
    }

    #[test]
    fn a_new_question_never_takes_the_name_of_another() {
        let mut work = Rework::new(true, &[Item { id: "ajout:3:1".into(), ..question() }], 3);
        work.add();
        assert_eq!(work.items[1].id, "ajout:3:2");
        assert_eq!(work.items[1].choices.len(), 4);
    }
}
