//! The reminder of the day: the subject that matters and was left aside the longest.

use std::collections::HashMap;

use jiff::{Timestamp, Zoned};
use serde_json::{Map, Value, json};

use super::discoveries::bare;
use super::notions::plain;
use super::{Kept, Store, stamp};

const STATE: &str = "review-reminder-state";
/// Nothing is said from this hour on: what was missed in the evening waits for the next day.
const NIGHT: i8 = 22;
/// How many of the last answers of each kind are looked at.
const RECENT: usize = 500;
const KINDS: [&str; 4] = [
    "practice.quiz.answered",
    "practice.flashcard.revealed",
    "practice.flashcard.rated",
    "practice.session.completed",
];

/// What to say, and what it opens: the cards of the day of a document, or else a subject.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nudge {
    pub title: String,
    pub body: String,
    pub document: Option<String>,
    pub subject: Option<String>,
}

impl Store {
    /// The reminder of today, if it is time. Once, then nothing until tomorrow.
    pub fn next_reminder(&self) -> Kept<Option<Nudge>> {
        self.reminder_at(&self.here())
    }

    pub fn reminder_at(&self, now: &Zoned) -> Kept<Option<Nudge>> {
        let settings = self.reminders()?;
        let hour = i64::from(now.hour());
        if settings["enabled"] != true || settings["hour"].as_i64() > Some(hour) || now.hour() >= NIGHT {
            return Ok(None);
        }
        let state = self.setting(STATE)?.unwrap_or_default();
        let today = now.date().to_string();
        if state["lastDateKey"] == today.as_str() {
            return Ok(None);
        }
        let profile = self.profile()?;
        let subjects = profile["education"]["prioritySubjects"].as_array().into_iter().flatten();
        let subjects: Vec<&str> = subjects.filter_map(Value::as_str).collect();
        if subjects.is_empty() {
            return Ok(None);
        }
        let Some(practised) = self.practised(&subjects, now)? else { return Ok(None) };

        let documents = self.documents()?;
        let due = self.due_documents(&documents, now)?;
        let about = |subject: &str| {
            due.iter().find(|due| {
                let held = documents.iter().find(|held| held.id == due.document);
                let of = held.and_then(|held| held.subject.as_deref()).unwrap_or_default();
                belongs(subject, of) || contains(&due.name, subject)
            })
        };
        // Every one gets its turn: one that was reminded of is left aside for a while too.
        let last = |subject: &str| {
            let practised = practised.get(subject).copied().map(stamp).unwrap_or_default();
            practised.max(state["bySubject"][subject].as_str().unwrap_or_default().into())
        };
        let today_already = |subject: &&str| {
            practised.get(*subject).is_some_and(|at| at.to_zoned(self.zone.clone()).date() == now.date())
        };
        let order =
            |subject: &&str| (last(subject), std::cmp::Reverse(about(subject).map_or(0, |due| due.count)));
        let Some(subject) = subjects.iter().copied().filter(|one| !today_already(one)).min_by_key(order)
        else {
            return Ok(None);
        };

        let mut reminded: Map<String, Value> = state["bySubject"].as_object().cloned().unwrap_or_default();
        reminded.insert(subject.into(), json!(stamp(now.timestamp())));
        self.set(STATE, &json!({ "lastDateKey": today, "bySubject": reminded }))?;
        Ok(Some(match about(subject) {
            Some(due) => {
                let cards = if due.count > 1 { "cartes" } else { "carte" };
                Nudge {
                    title: format!("{subject} : {} {cards} à revoir", due.count),
                    body: format!("Dans « {} »", bare(&due.name, 5)),
                    document: Some(due.document.clone()),
                    subject: None,
                }
            }
            None => {
                let day = |at: &Timestamp| at.to_zoned(self.zone.clone()).date();
                let days = practised.get(subject).map(|at| (now.date() - day(at)).get_days());
                let body = match days {
                    Some(1) => "Dernière révision hier".into(),
                    Some(days) if days > 1 => format!("Dernière révision il y a {days} jours"),
                    _ => "Choisis un sujet, QuickNote prépare les questions".into(),
                };
                let title = format!("{subject} : c'est le moment de réviser");
                Nudge { title, body, document: None, subject: Some(subject.into()) }
            }
        }))
    }

    /// When each subject was last practised. Nothing if something was today that may be any of them:
    /// better silent than wrong.
    fn practised<'s>(&self, subjects: &[&'s str], now: &Zoned) -> Kept<Option<HashMap<&'s str, Timestamp>>> {
        let find = format!(
            "SELECT occurred_at, json_extract(learning_events.payload_json, '$.target.subject'), name,
                    json_extract(documents.payload_json, '$.subject')
                FROM learning_events LEFT JOIN documents ON documents.id = document_id
                WHERE event_type = ? ORDER BY occurred_at DESC, recorded_at DESC, learning_events.id DESC
                LIMIT {RECENT}"
        );
        let mut find = self.database.prepare_cached(&find)?;
        let mut practised: HashMap<&str, Timestamp> = HashMap::new();
        for kind in KINDS {
            let mut events = find.query([kind])?;
            while let Some(event) = events.next()? {
                let text = |at: usize| event.get::<_, Option<String>>(at).map(Option::unwrap_or_default);
                let (target, name, of) = (text(1)?, text(2)?, text(3)?);
                let Ok(at) = text(0)?.parse::<Timestamp>() else { continue };
                let mut known = !target.is_empty() || !of.is_empty();
                for subject in subjects {
                    if belongs(subject, &target) || belongs(subject, &of) || contains(&name, subject) {
                        known = true;
                        let last = practised.entry(subject).or_insert(at);
                        *last = at.max(*last);
                    }
                }
                if !known && at.to_zoned(self.zone.clone()).date() == now.date() {
                    return Ok(None);
                }
            }
        }
        Ok(Some(practised))
    }
}

/// Whether one of these subjects names the other.
fn belongs(subject: &str, of: &str) -> bool {
    contains(of, subject) || contains(subject, of)
}

/// Whether `part` is said in `text`, by whole words: « SES » is not in « exercises ».
pub fn contains(text: &str, part: &str) -> bool {
    let words = |text: &str| {
        let plain = plain(text);
        let words = plain.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty());
        format!(" {} ", words.collect::<Vec<_>>().join(" "))
    };
    let part = words(part);
    !part.trim().is_empty() && words(text).contains(&part)
}
