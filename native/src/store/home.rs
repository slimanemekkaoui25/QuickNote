//! Where to begin today.

use std::collections::{HashMap, HashSet};

use jiff::Zoned;
use serde_json::{Value, json};

use super::discoveries::of_the_day;
use super::loose::clean;
use super::reviews::Due;
use super::{Kept, Store, streak};
use crate::api::{Step, Today, escape};

/// How many of the last answers count for the days in a row.
const RECENT: usize = 500;

/// A document, as the home and the reminders see it.
pub struct Held {
    pub id: String,
    pub name: String,
    pub subject: Option<String>,
    pub readable: bool,
    /// By an AI, rather than brought in or written by the student.
    pub made: bool,
    /// How many questions or cards it has, if it is one to practise with.
    items: Option<usize>,
}

/// What is there today.
pub struct Day {
    pub today: Today,
    /// Whether nothing comes before the step proposed. Otherwise, a notion that resists would.
    pub sure: bool,
}

impl Store {
    pub fn today(&self) -> Kept<Day> {
        self.today_at(&self.here())
    }

    pub fn today_at(&self, now: &Zoned) -> Kept<Day> {
        let documents = self.documents()?;
        let due = self.due_documents(&documents, now)?;
        let held: HashMap<&str, &Held> = documents.iter().map(|held| (held.id.as_str(), held)).collect();
        let step = match self.begun(&held)? {
            Some(step) => Some(step),
            None => due.first().map(|first| review(first, &due)),
        };
        Ok(Day {
            sure: step.is_some(),
            today: Today {
                step: step.unwrap_or_else(|| practise(&documents)),
                document: None,
                discovery: Some(of_the_day(now.date(), &documents)),
                streak: self.days_in_a_row(now)?,
                documents: documents.len(),
            },
        })
    }

    /// All of them, the first ones first, but for those whose file is gone.
    pub fn documents(&self) -> Kept<Vec<Held>> {
        let find = "SELECT id, name, stored_name, extracted_text <> '',
                json_extract(payload_json, '$.subject', '$.source', '$.generatedByAi', '$.textLength'),
                json_type(payload_json, '$.learningContent') = 'object',
                json_array_length(payload_json, '$.learningContent.items')
            FROM documents ORDER BY created_at, id";
        let mut find = self.database.prepare_cached(find)?;
        let mut rows = find.query([])?;
        let mut documents = Vec::new();
        while let Some(row) = rows.next()? {
            if self.file(&row.get::<_, String>(2)?).is_none() {
                continue;
            }
            let fields: Value = serde_json::from_str(&row.get::<_, String>(4)?).unwrap_or_default();
            let text = |at: usize| fields[at].as_str().filter(|text| !text.is_empty());
            let playable = row.get::<_, Option<bool>>(5)? == Some(true);
            let count: Option<usize> = row.get(6)?;
            documents.push(Held {
                id: row.get(0)?,
                name: row.get(1)?,
                subject: text(0).map(String::from),
                readable: row.get(3)? || fields[3].as_f64().is_some_and(|length| length > 0.0),
                made: fields[2] == true || text(1).is_some_and(|source| source.eq_ignore_ascii_case("ai")),
                items: playable.then_some(count.unwrap_or_default()),
            });
        }
        Ok(documents)
    }

    /// What was left half way: a marathon, or the cards or the questions of a document.
    fn begun(&self, documents: &HashMap<&str, &Held>) -> Kept<Option<Step>> {
        let find = "SELECT document_id, updated_at FROM study_sessions WHERE status = 'active'
            ORDER BY updated_at DESC LIMIT 8";
        let mut find = self.database.prepare_cached(find)?;
        let sessions = find.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let sessions = sessions.collect::<Result<Vec<(String, String)>, _>>()?;
        let study = sessions.iter().find_map(|(id, at)| Some((*documents.get(id.as_str())?, at)));
        let marathon = self.unfinished_marathon()?;
        let last = |marathon: &Value| marathon["updatedAt"].as_str().unwrap_or_default().to_string();
        Ok(match (study, marathon) {
            (Some((held, at)), marathon) if marathon.as_ref().is_none_or(|one| *at >= last(one)) => {
                let detail = "Une session interactive est déjà en cours sur ce support.";
                Some(on(&held.id, "", step("resume-study", &format!("Reprendre {}", held.name), detail)))
            }
            (_, Some(marathon)) => {
                let label = format!("Reprendre {}", marathon["topic"].as_str().unwrap_or_default());
                let kind = if marathon["kind"] == "quiz" { "QCM" } else { "flashcards" };
                let detail = format!("Le Marathon {kind} est prêt à continuer.");
                let step = step("resume-marathon", &label, &detail);
                Some(Step { href: "/marathon".into(), ..step })
            }
            _ => None,
        })
    }

    fn days_in_a_row(&self, now: &Zoned) -> Kept<usize> {
        let find = format!(
            "SELECT event_type, occurred_at FROM learning_events
                ORDER BY occurred_at DESC, recorded_at DESC, id DESC LIMIT {RECENT}"
        );
        let mut find = self.database.prepare_cached(&find)?;
        let mut events = find.query([])?;
        let mut days = HashSet::new();
        while let Some(event) = events.next()? {
            let kind: String = event.get(0)?;
            let counts =
                ["practice.quiz.answered", "practice.flashcard.revealed", "practice.session.completed"];
            if counts.contains(&kind.as_str()) {
                days.extend(self.day(&event.get::<_, String>(1)?));
            }
        }
        Ok(streak(&days, now.date()))
    }
}

fn review(first: &Due, due: &[Due]) -> Step {
    let total: usize = due.iter().map(|due| due.count).sum();
    let label = if total > 1 { format!("Réviser {total} cartes") } else { "Réviser 1 carte".into() };
    let scope = match total - first.count {
        _ if due.len() == 1 => format!("dans {}", first.name),
        others => format!("{} dans {} et {others} dans d'autres supports", first.count, first.name),
    };
    let detail = format!("La répétition espacée les a planifiées pour aujourd'hui ({scope}).");
    on(&first.document, "&review=due", step("review", &label, &detail))
}

/// What to propose when nothing waits.
fn practise(documents: &[Held]) -> Step {
    if let Some((held, count)) = documents.iter().find_map(|held| Some((held, held.items?))) {
        let detail = format!("{count} item(s) interactif(s) sont disponibles.");
        return on(&held.id, "", step("practice", &format!("Réviser {}", held.name), &detail));
    }
    if let Some(held) = documents.iter().find(|held| held.readable) {
        let detail = "Le document est lisible et peut maintenant servir à une révision ciblée.";
        let prompt = format!("Aide-moi à réviser {} à partir de mes documents.", held.name);
        return ask("practice", &format!("Travailler {}", held.name), detail, &prompt);
    }
    let detail = "QuickNote a besoin d'un support pour construire une révision réellement personnelle.";
    Step { href: "/mes-cours".into(), ..step("import", "Ajouter un premier cours", detail) }
}

/// What the server found hard for the student, if anything, from what it says of what they know.
pub fn resisting(known: &Value) -> Option<Step> {
    let missed = &known["misconceptions"][0];
    if let Some(label) = missed["targetLabel"].as_str() {
        let detail = "Cette confusion est revenue plusieurs fois; QuickNote peut la reprendre sans refaire \
                      tout le chapitre.";
        let prompt =
            format!("Aide-moi à corriger ma confusion sur {label}. Commence par un diagnostic court.");
        return Some(ask("remediate", &format!("Clarifier {label}"), detail, &prompt));
    }
    let weak = &known["weakTargets"][0];
    let label = weak["label"].as_str()?;
    let subject = weak["subject"].as_str().filter(|subject| !subject.is_empty());
    let subject = subject.map(|subject| format!(" en {subject}")).unwrap_or_default();
    let detail = "Cette notion manque encore de réponses correctes et régulières.";
    let prompt = format!("Fais-moi travailler {label}{subject}. Commence par une question diagnostique.");
    Some(ask("review", &format!("Consolider {label}"), detail, &prompt))
}

fn step(kind: &str, label: &str, description: &str) -> Step {
    let line = |text: &str, most: usize| clean(&json!(text), most);
    let (label, description) = (line(label, 120), line(description, 260));
    Step { kind: kind.into(), label, description, ..Step::default() }
}

/// Something to do with a document.
fn on(document: &str, more: &str, step: Step) -> Step {
    let href = format!("/mes-cours?document={}{more}", escape(document));
    Step { href, document: Some(document.into()), ..step }
}

/// Something to ask in the chat.
fn ask(kind: &str, label: &str, description: &str, prompt: &str) -> Step {
    let prompt = Some(clean(&json!(prompt), 320));
    Step { href: "/chat".into(), prompt, ..step(kind, label, description) }
}
