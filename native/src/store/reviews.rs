//! The cards that come back, worked out from every answer ever given.

use jiff::{Timestamp, ToSpan, Zoned};
use rusqlite::OptionalExtension;
use serde_json::{Value, json};

use super::home::Held;
use super::loose::clean;
use super::{Kept, Store, now, number, stamp};
use crate::fsrs::{Card, Grade, review};

/// How many answers are gone through at most at once.
const MOST: usize = 10_000;
/// How many cards are told of at most.
const MANY: usize = 5_000;

/// What comes back today in a document.
pub struct Due {
    pub document: String,
    pub name: String,
    pub count: usize,
}

impl Store {
    /// Which of these documents are to review today, the fullest first.
    pub fn due_documents(&self, held: &[Held], now: &Zoned) -> Kept<Vec<Due>> {
        self.writing(|| self.catch_up())?;
        let find = format!(
            "SELECT document_id, item_id FROM review_cards
                WHERE due_at < ? ORDER BY due_at, document_id, item_id LIMIT {MANY}"
        );
        let mut find = self.database.prepare_cached(&find)?;
        let cards = find.query_map([tonight(now)], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let mut documents: Vec<(Due, Vec<String>)> = Vec::new();
        for card in cards {
            let (document, item): (String, String) = card?;
            if let Some((_, items)) = documents.iter_mut().find(|(due, _)| due.document == document) {
                items.push(item);
            } else if let Some(held) = held.iter().find(|held| held.id == document) {
                documents.push((Due { document, name: held.name.clone(), count: 0 }, vec![item]));
            }
        }
        for (due, items) in &mut documents {
            let support = self.support(&due.document)?;
            due.count = match support.content() {
                // Some may have been taken away since.
                Ok(content) => {
                    let there = content["items"].as_array().map_or(&[][..], Vec::as_slice);
                    items.iter().filter(|id| there.iter().any(|item| item["id"] == id.as_str())).count()
                }
                // A deck of the first versions is as it always was: edited, it could be read.
                Err(_) if support.deck => items.len(),
                Err(_) => 0,
            };
        }
        let mut due: Vec<Due> = documents.into_iter().map(|(due, _)| due).collect();
        due.retain(|due| due.count > 0);
        // The one waiting for the longest comes first among equals: it did already.
        due.sort_by_key(|due| std::cmp::Reverse(due.count));
        Ok(due)
    }

    /// What comes back before the end of the day, in no order.
    pub fn due(&self, document: &str) -> Kept<Vec<String>> {
        self.catch_up()?;
        let find = "SELECT item_id FROM review_cards WHERE due_at < ? AND document_id = ?";
        let mut find = self.database.prepare_cached(find)?;
        Ok(find.query_map([&tonight(&self.here()), document], |row| row.get(0))?.collect::<Result<_, _>>()?)
    }

    /// Takes in the answers given since the last time.
    pub(super) fn catch_up(&self) -> Kept<()> {
        let find = "SELECT last_recorded_at, last_event_id, applied_events FROM review_schedule_state
            WHERE id = 'default'";
        let state = self.database.query_row(find, [], |row| {
            let text = |at: usize| row.get::<_, Option<String>>(at).map(Option::unwrap_or_default);
            Ok((text(0)?, text(1)?, row.get::<_, i64>(2)?))
        });
        let (at, id, mut applied) = state.optional()?.unwrap_or_default();
        let find = format!(
            "SELECT recorded_at, id, event_type, document_id, payload_json, occurred_at FROM learning_events
                WHERE event_type IN ('practice.quiz.answered', 'practice.flashcard.rated')
                    AND (recorded_at > ?1 OR (recorded_at = ?1 AND id > ?2))
                ORDER BY recorded_at ASC, id ASC LIMIT {MOST}"
        );
        let mut find = self.database.prepare_cached(&find)?;
        let mut events = find.query([&at, &id])?;
        let mut last: Option<(String, String)> = None;
        while let Some(row) = events.next()? {
            last = Some((row.get(0)?, row.get(1)?));
            applied += 1;
            let quiz = row.get::<_, String>(2)? == "practice.quiz.answered";
            let document: Option<String> = row.get(3)?;
            let payload: Value = serde_json::from_str(&row.get::<_, String>(4)?).unwrap_or_default();
            let at = row.get::<_, String>(5)?.parse::<Timestamp>();
            if let (Some(document), Some(grade), Ok(at)) = (document, grade(&payload, quiz), at) {
                self.schedule(&document, &payload, quiz, at, grade)?;
            }
        }
        let Some((at, id)) = last else { return Ok(()) };
        let keep = "INSERT INTO review_schedule_state(id, last_recorded_at, last_event_id, applied_events,
                updated_at)
            VALUES ('default', ?, ?, ?, ?)
            ON CONFLICT(id) DO UPDATE SET last_recorded_at = excluded.last_recorded_at,
                last_event_id = excluded.last_event_id, applied_events = excluded.applied_events,
                updated_at = excluded.updated_at";
        self.database.execute(keep, (at, id, applied, now()))?;
        Ok(())
    }

    fn schedule(&self, document: &str, payload: &Value, quiz: bool, at: Timestamp, grade: Grade) -> Kept<()> {
        let item = clean(&payload["itemId"], usize::MAX);
        if item.is_empty() {
            return Ok(());
        }
        let find = "SELECT card_json FROM review_cards WHERE document_id = ? AND item_id = ?";
        let mut find = self.database.prepare_cached(find)?;
        let kept: Option<String> = find.query_row([document, &item], |row| row.get(0)).optional()?;
        // One that cannot be read stays as it is, and the others go on.
        let former = match kept.map(|card| read(&card)) {
            None => None,
            Some(Some(card)) => Some(card),
            Some(None) => return Ok(()),
        };
        let Some(card) = review(former.as_ref(), at, grade) else { return Ok(()) };
        let kind = match payload["kind"].as_str() {
            Some(kind @ ("quiz" | "flashcards")) => kind,
            _ if quiz => "quiz",
            _ => "flashcards",
        };
        let (due, reviewed) = (stamp(card.due), stamp(card.last_review));
        let written = json!({
            "due": due,
            "stability": number(card.stability),
            "difficulty": number(card.difficulty),
            "elapsed_days": card.elapsed_days,
            "scheduled_days": card.scheduled_days,
            "reps": card.reps,
            "lapses": card.lapses,
            "learning_steps": 0,
            "state": 2,
            "last_review": reviewed,
        });
        // The answers to a document that is gone stay, but bring no card back.
        let keep = "INSERT INTO review_cards(document_id, item_id, item_kind, content_version, due_at,
                last_review_at, reps, lapses, card_json, updated_at)
            SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?6 WHERE EXISTS (SELECT 1 FROM documents WHERE id = ?1)
            ON CONFLICT(document_id, item_id) DO UPDATE SET
                item_kind = excluded.item_kind, content_version = excluded.content_version,
                due_at = excluded.due_at, last_review_at = excluded.last_review_at, reps = excluded.reps,
                lapses = excluded.lapses, card_json = excluded.card_json, updated_at = excluded.updated_at";
        self.database.prepare_cached(keep)?.execute((
            document,
            &item,
            kind,
            payload["contentVersion"].as_i64().unwrap_or(1).max(1),
            due,
            reviewed,
            card.reps,
            card.lapses,
            written.to_string(),
        ))?;
        Ok(())
    }
}

/// The midnight to come, as it is written in the database.
fn tonight(now: &Zoned) -> String {
    let tomorrow = now.date().saturating_add(1.day()).to_zoned(now.time_zone().clone());
    stamp(tomorrow.map_or_else(|_| now.timestamp(), |start| start.timestamp()))
}

/// A right answer counts as known, a wrong one as forgotten.
fn grade(payload: &Value, quiz: bool) -> Option<Grade> {
    if quiz {
        // Most of what a written answer was expected to say, not all of it.
        let points = &payload["points"];
        if let (Some(found), Some(total)) = (points["found"].as_u64(), points["total"].as_u64())
            && found < total
            && found * 2 > total
        {
            return Some(Grade::Hard);
        }
        return payload["correct"].as_bool().map(|right| if right { Grade::Good } else { Grade::Again });
    }
    match payload["rating"].as_str()? {
        "again" => Some(Grade::Again),
        "hard" => Some(Grade::Hard),
        "known" => Some(Grade::Good),
        _ => None,
    }
}

fn read(card: &str) -> Option<Card> {
    let card: Value = serde_json::from_str(card).ok()?;
    let moment = |name: &str| card[name].as_str()?.parse::<Timestamp>().ok();
    Some(Card {
        due: moment("due")?,
        stability: card["stability"].as_f64()?,
        difficulty: card["difficulty"].as_f64()?,
        elapsed_days: card["elapsed_days"].as_i64().unwrap_or_default(),
        scheduled_days: card["scheduled_days"].as_i64().unwrap_or_default(),
        reps: card["reps"].as_u64()?,
        lapses: card["lapses"].as_u64()?,
        last_review: moment("last_review")?,
    })
}
