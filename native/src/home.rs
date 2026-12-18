//! The first screen: the one thing to do today, as the server sees it, and the other places to go.

use std::time::Duration;

use cpui::Ui;
use cpui::accesskit::Role;
use jiff::Zoned;
use jiff::civil::Date;

use crate::api::{Ask, Document, Notion, Today, Trouble};
use crate::controls::{self, Look, RAIL, many};
use crate::deck::display_name;
use crate::icons::Icon;
use crate::look;
use crate::talk::Discovery;

/// What is under the greeting, whatever it is: nothing moves when the server answers.
const BODY: f32 = 560.0;
/// The same in a window less tall than [`SHORT`]: the ideas lose their notes, and the courses, which
/// the bar on the left leads to, their line.
const SMALL: f32 = 436.0;
const SHORT: f32 = 760.0;

/// Where a click leads.
#[derive(Debug, Clone, PartialEq)]
pub enum Goal {
    /// The session left unfinished on this document.
    Resume(Document),
    /// Its cards that come back today.
    Due(Document),
    Deck(Document),
    /// The marathon left unfinished.
    TakeUp,
    /// A marathon on what is not known well yet.
    Strengthen(Notion),
    Marathon,
    Courses,
    /// Something to ask in the chat, or something QuickNote tells by itself.
    Say(String, Option<Discovery>),
    /// A new conversation, for what the student has to ask.
    Chat,
}

#[derive(Default)]
pub struct Home {
    today: Option<Today>,
    trouble: Option<String>,
    /// The day it was read for the last time.
    read_on: Option<Date>,
    asks: Vec<Ask>,
}

impl Home {
    pub fn refresh(&mut self) {
        self.read_on = Some(Zoned::now().date());
        self.asks.push(Ask::ReadToday);
    }

    pub fn take_asks(&mut self) -> Vec<Ask> {
        std::mem::take(&mut self.asks)
    }

    pub fn read(&mut self, answer: Result<Today, Trouble>) {
        match answer {
            Ok(today) => (self.today, self.trouble) = (Some(today), None),
            Err(trouble) => self.trouble = Some(trouble.text),
        }
    }

    pub fn today(&self) -> Option<&Today> {
        self.today.as_ref()
    }

    pub fn trouble(&self) -> Option<&str> {
        self.trouble.as_deref()
    }

    pub fn show(&mut self, ui: &mut Ui<'_>) -> Option<Goal> {
        let now = Zoned::now();
        if self.read_on.is_some_and(|day| day != now.date()) {
            // Left open overnight: other cards come back today.
            self.refresh();
            ui.request_repaint();
        }
        // The greeting changes with the hour at the soonest.
        let into = Duration::from_secs(now.minute() as u64 * 60 + now.second() as u64);
        ui.request_repaint_after(Duration::from_secs(3601) - into);
        let mut goal = None;
        let short = ui.window_size().1 < SHORT;
        ui.row().fill().pl(40).pr(40.0 - RAIL).children(|ui| {
            controls::centered(ui, |ui| {
                ui.row().w_fill().justify_center().children(|ui| {
                    ui.column().w_fill().max_w(controls::COLUMN).children(|ui| {
                        let title = ui.text(greeting(&now)).font(look::display()).aria_role(Role::Heading);
                        title.text_size(52).line_height(60);
                        ui.column().w_fill().pt(8).children(|ui| {
                            ui.text(self.lead()).muted().text_size(17).line_height(26);
                        });
                        let body = ui.column().w_fill().min_h(if short { SMALL } else { BODY });
                        body.children(|ui| goal = self.body(ui, short));
                    });
                });
            });
        });
        goal
    }

    fn lead(&self) -> String {
        match self.today.as_ref().map_or(0, |today| today.streak) {
            0 | 1 => "Voici par où commencer aujourd'hui".into(),
            days => format!("Tu révises depuis {days} jours d'affilée"),
        }
    }

    fn body(&mut self, ui: &mut Ui<'_>, short: bool) -> Option<Goal> {
        if let Some(text) = self.trouble.clone() {
            let mut again = false;
            ui.column().w_fill().pt(44).gap(18).children(|ui| {
                ui.text(text).text_color(look::BAD).line_height(22);
                again = controls::button(ui, "Réessayer", Icon::Play, Look::Outlined);
            });
            if again {
                self.trouble = None;
                self.refresh();
                ui.request_repaint();
            }
            return None;
        }
        let Some(today) = &self.today else {
            let width = controls::column_width(ui);
            ui.column().w_fill().pt(44).children(|ui| {
                crate::skeleton::list(ui, width, 4, "Chargement de ta journée…");
            });
            return None;
        };
        let (title, detail, main) = proposal(today);
        let mut goal = controls::resume(ui, &title, &detail, |_| {}).then(|| main.clone());
        controls::group(ui, "Quelques idées");
        let mut idea =
            |icon, title: &str, note: &str| controls::idea(ui, icon, title, if short { "" } else { note });
        let note = "QuickNote répond en s'appuyant sur tes cours";
        if idea(Icon::Bubble, "Poser une question", note) {
            goal = Some(Goal::Chat);
        }
        if let Some(told) = &today.discovery {
            // A formula would show its signs.
            let plain = |text: &str| !text.contains(['$', '\\']);
            let title = match plain(&told.title) {
                true => format!("Découverte du jour : {}", told.title),
                false => "Découverte du jour".into(),
            };
            let note = told.description.replace(".md", "");
            if idea(Icon::Lightbulb, &title, if plain(&note) { &note } else { "" }) {
                goal = Some(Goal::Say("Surprends-moi !".into(), Some(Discovery::Daily)));
            }
        }
        if main != Goal::Marathon {
            let note = "Des questions sans fin, sur le sujet de ton choix";
            if idea(Icon::Clock, "Faire un marathon", note) {
                goal = Some(Goal::Marathon);
            }
        }
        let note = match today.documents {
            0 => "Aucun pour l'instant : importe ton premier".into(),
            count => many(count, "document"),
        };
        let told = short && today.documents > 0;
        if !told && idea(Icon::Folder, "Parcourir tes cours", &note) {
            goal = Some(Goal::Courses);
        }
        goal
    }
}

/// The one thing to do: its name, a word about it, and where it leads. What this version cannot do
/// yet becomes a marathon.
fn proposal(today: &Today) -> (String, String, Goal) {
    let step = &today.step;
    if step.href == "/marathon" {
        let detail = "Ton marathon t'attend là où tu l'as laissé";
        return (step.label.clone(), detail.into(), Goal::TakeUp);
    }
    if let Some(prompt) = &step.prompt {
        // A formula would show its signs.
        let plain = |text: &str| !text.contains(['$', '\\']);
        let title = if plain(&step.label) { &step.label } else { "Revoir une notion qui te résiste" };
        let detail =
            if plain(&step.description) { &step.description } else { "QuickNote te l'explique autrement" };
        return (title.into(), detail.into(), Goal::Say(prompt.clone(), None));
    }
    if let Some(document) = &today.document {
        // The format of a file says nothing here.
        let clean = |text: &str| text.replace(&document.name, display_name(&document.name));
        if step.href.contains("review=due") {
            let detail = clean(&step.description);
            // The server says how many and where between brackets, after words that suit several.
            let place = detail.split_once('(').and_then(|(_, rest)| rest.rsplit_once(')'));
            let detail = match place {
                Some((place, _)) if place.starts_with("dans ") => format!("À revoir aujourd'hui {place}"),
                Some((place, _)) => format!("À revoir aujourd'hui : {place}"),
                None => detail,
            };
            return (clean(&step.label), detail, Goal::Due(document.clone()));
        }
        if step.kind == "resume-study" {
            let detail = "Ta session t'attend là où tu l'as laissée";
            return (clean(&step.label), detail.into(), Goal::Resume(document.clone()));
        }
    }
    if let Some(document) = &today.document {
        let title = format!("Réviser {}", display_name(&document.name));
        let asks = matches!(document.artifact_type.as_deref(), Some("quiz" | "written"));
        let what = if asks { "question" } else { "carte" };
        let detail = format!("{} pour vérifier tes acquis", many(document.learning_item_count, what));
        return (title, detail, Goal::Deck(document.clone()));
    }
    let detail = "Choisis un sujet : les questions s'écrivent au fur et à mesure";
    ("Commencer un marathon".into(), detail.into(), Goal::Marathon)
}

/// As the app of today says it.
fn greeting(now: &Zoned) -> String {
    const DAYS: [&str; 7] = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"];
    let day = DAYS[now.weekday().to_monday_zero_offset() as usize];
    match now.hour() {
        ..12 => format!("Bonjour, bon {day} matin"),
        12..18 => format!("Bon après-midi, c'est {day}"),
        _ => format!("Bonsoir en ce {day}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Step;

    fn cards() -> Document {
        Document {
            name: "Dérivées.md".into(),
            artifact_type: Some("flashcards".into()),
            learning_interactive: true,
            learning_item_count: 3,
            ..Document::default()
        }
    }

    fn today(kind: &str, label: &str, href: &str) -> Today {
        let step = Step { kind: kind.into(), label: label.into(), href: href.into(), ..Step::default() };
        Today { step, ..Today::default() }
    }

    #[test]
    fn it_greets_with_the_hour_and_the_day() {
        let at = |text: &str| greeting(&text.parse().unwrap());
        assert_eq!(at("2026-12-12T11:59[Europe/Paris]"), "Bonjour, bon samedi matin");
        assert_eq!(at("2026-12-13T12:00[Europe/Paris]"), "Bon après-midi, c'est dimanche");
        assert_eq!(at("2026-12-14T18:00[Europe/Paris]"), "Bonsoir en ce lundi");
    }

    /// Each thing the server may propose leads to something this version can do.
    #[test]
    fn every_proposal_leads_somewhere() {
        assert_eq!(proposal(&today("resume-marathon", "Reprendre Candide", "/marathon")).2, Goal::TakeUp);

        let page = "/mes-cours?document=d";
        let mut due = today("review", "Réviser 2 cartes", "/mes-cours?document=d&review=due");
        due.step.description =
            "La répétition espacée (2 dans Dérivées.md et 1 dans d'autres supports).".into();
        due.document = Some(cards());
        let expected = (
            "Réviser 2 cartes".into(),
            "À revoir aujourd'hui : 2 dans Dérivées et 1 dans d'autres supports".into(),
        );
        let (label, detail, goal) = proposal(&due);
        assert_eq!(((label, detail), goal), (expected, Goal::Due(cards())));

        let mut left = today("resume-study", "Reprendre Dérivées.md", page);
        left.document = Some(cards());
        let (label, _, goal) = proposal(&left);
        assert_eq!((label.as_str(), goal), ("Reprendre Dérivées", Goal::Resume(cards())));

        let mut fresh = today("practice", "Réviser Dérivées.md", page);
        fresh.document = Some(cards());
        let (_, detail, goal) = proposal(&fresh);
        assert_eq!((detail.as_str(), goal), ("3 cartes pour vérifier tes acquis", Goal::Deck(cards())));

        let mut weak = today("review", "Consolider Limites", "/chat");
        weak.step.prompt = Some("Aide-moi à consolider Limites.".into());
        let (label, _, goal) = proposal(&weak);
        assert_eq!(label, "Consolider Limites");
        assert_eq!(goal, Goal::Say("Aide-moi à consolider Limites.".into(), None));
        weak.step.label = "Consolider $x^2$".into();
        assert_eq!(proposal(&weak).0, "Revoir une notion qui te résiste");
    }

    /// The import comes later: without a document, there is still a marathon.
    #[test]
    fn what_this_version_cannot_do_becomes_something_else() {
        let (title, _, goal) = proposal(&today("import", "Ajouter un premier cours", "/mes-cours"));
        assert_eq!((title.as_str(), goal), ("Commencer un marathon", Goal::Marathon));
    }
}
