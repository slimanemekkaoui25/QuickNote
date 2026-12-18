//! What each answer teaches of the student. Only added to here: the server works out what is known
//! from it, when it is asked next.

use rusqlite::params;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::loose::{clean, cut, round};
use super::{Kept, Store, number, stamp};
use crate::api::Rating;

/// What was just done in a session.
pub enum Fact {
    Answered {
        correct: bool,
        chosen: String,
    },
    /// In writing: how many of the points expected were said, and whether the student had a say in it.
    Written {
        found: usize,
        points: usize,
        own: bool,
    },
    Revealed,
    Rated(Rating),
    Finished,
}

/// How much a correction the student had a say in is worth, of one they had none in.
const OWN_WORD: f64 = 0.7;

/// The session it was done in, as it is after it.
pub struct Practice<'p> {
    pub session: &'p str,
    pub kind: &'p str,
    pub version: i64,
    pub strategy: &'p str,
    pub revision: u64,
    /// How many are right, out of how many.
    pub score: (usize, usize),
    /// The document it is about, if it is about one.
    pub document: Option<&'p str>,
    pub subject: Option<&'p str>,
    /// How much an answer says of what is known.
    pub quality: f64,
}

/// What a question is about, when no notion of the courses is named in it.
pub struct Alone {
    /// The document or the marathon it belongs to.
    pub origin: String,
    pub label: String,
}

impl Store {
    /// What a message of the chat was taken to ask, noted once for each request.
    pub fn intent_seen(
        &self,
        intent: &Value,
        chat: Option<&str>,
        subject: Option<&str>,
        request: &str,
    ) -> Kept<()> {
        let at = jiff::Timestamp::now();
        let payload = json!({
            "intentSchemaVersion": intent["schemaVersion"],
            "kind": intent["kind"],
            "legacyIntent": intent["legacyIntent"],
            "confidence": intent["confidence"],
            "explicit": intent["explicit"],
            "requiresClarification": intent["requiresClarification"],
            "signals": intent["signals"],
            "subject": subject.map(|subject| clean(&json!(subject), 120)).filter(|subject| !subject.is_empty()),
        });
        let add = "INSERT INTO learning_events(id, schema_version, event_type, actor, session_id, conversation_id,
                document_id, concept_id, dedupe_key, payload_json, evidence_json, occurred_at, recorded_at)
            VALUES (?, 'learning-event.v1', 'tutor.intent.classified', 'system', NULL, ?, NULL, NULL, ?, ?, '[]', ?, ?)
            ON CONFLICT(dedupe_key) DO NOTHING";
        self.database.prepare_cached(add)?.execute(params![
            event_name(at),
            chat,
            format!("intent:{request}"),
            payload.to_string(),
            stamp(at),
            stamp(at),
        ])?;
        Ok(())
    }

    /// `said` is where a notion is looked for.
    pub fn record(
        &self,
        practice: &Practice<'_>,
        item: &Value,
        fact: &Fact,
        said: &[&str],
        alone: Alone,
    ) -> Kept<()> {
        let id = clean(&item["id"], 100);
        let revision = practice.revision;
        let (kind, suffix, mut payload) = match fact {
            Fact::Answered { correct, chosen } => (
                "practice.quiz.answered",
                format!("quiz:{id}:answered"),
                json!({
                    "kind": "quiz",
                    "action": "validate",
                    "correct": correct,
                    "selectedChoiceId": chosen,
                    "correctChoiceId": item["correctChoiceId"],
                }),
            ),
            // Counted with the questions of a quiz: it is one too, without its choices.
            Fact::Written { found, points, .. } => (
                "practice.quiz.answered",
                format!("quiz:{id}:answered"),
                json!({
                    "kind": "quiz",
                    "format": "written",
                    "action": "validate",
                    "correct": found == points,
                    "points": { "found": found, "total": points },
                }),
            ),
            Fact::Revealed => (
                "practice.flashcard.revealed",
                format!("flashcard:{id}:revealed"),
                json!({ "kind": "flashcards", "action": "reveal" }),
            ),
            Fact::Rated(rating) => (
                "practice.flashcard.rated",
                format!("flashcard:{id}:rated:{revision}"),
                json!({
                    "kind": "flashcards",
                    "action": "rate",
                    "rating": rating,
                    "correct": *rating == Rating::Known,
                }),
            ),
            Fact::Finished => (
                "practice.session.completed",
                "completed".into(),
                json!({
                    "kind": practice.kind,
                    "action": "finish",
                    "score": { "correct": practice.score.0, "total": practice.score.1 },
                }),
            ),
        };
        let (about, target) = match fact {
            Fact::Finished => (Value::Null, Value::Null),
            _ => (json!(id), self.target(practice, item, said, alone)),
        };
        payload["itemId"] = about.clone();
        payload["contentVersion"] = json!(practice.version);
        payload["strategy"] = json!(practice.strategy);
        payload["sessionRevision"] = json!(revision);
        // One's own word says less than a correction.
        let own = matches!(fact, Fact::Written { own: true, .. });
        payload["evidenceQuality"] = number(if own { practice.quality * OWN_WORD } else { practice.quality });
        payload["target"] = target.clone();
        let evidence = json!([{
            "type": "study-session",
            "sessionId": practice.session,
            "itemId": about,
            "sessionRevision": revision,
        }]);

        let at = jiff::Timestamp::now();
        let name = event_name(at);
        let add =
            "INSERT INTO learning_events(id, schema_version, event_type, actor, session_id, document_id,
                concept_id, dedupe_key, payload_json, evidence_json, occurred_at, recorded_at)
            VALUES (?, 'learning-event.v1', ?, 'learner', ?, ?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(dedupe_key) DO NOTHING";
        self.database.prepare_cached(add)?.execute(params![
            name,
            kind,
            practice.session,
            practice.document,
            target["id"].as_str().filter(|_| target["type"] == "concept"),
            cut(&format!("study:{}:{suffix}", practice.session), 192),
            payload.to_string(),
            evidence.to_string(),
            stamp(at),
            stamp(at),
        ])?;
        Ok(())
    }

    /// What a question is about: a notion of the courses if one is named in it, or else itself.
    fn target(&self, practice: &Practice<'_>, item: &Value, said: &[&str], alone: Alone) -> Value {
        let said: Vec<_> = said.iter().copied().filter(|text| !text.is_empty()).collect();
        let said = said.join(" ");
        // What goes wrong there leaves the question on its own.
        let notion = self.notion(cut(&said, 1200), practice.subject).ok().flatten();
        let (kind, id, label, sure) = match notion {
            Some(notion) => ("concept", notion.id, notion.label, notion.score.clamp(0.65, 1.0)),
            None => {
                let id = item["id"].as_str().unwrap_or_default();
                let hash = Sha256::digest(format!("{}\u{1f}{id}", alone.origin));
                let hash: String = hash.iter().take(12).map(|byte| format!("{byte:02x}")).collect();
                ("item", format!("practice-item:{hash}"), clean(&json!(alone.label), 180), 0.6)
            }
        };
        let subject = practice.subject.map(|subject| clean(&json!(subject), 120));
        json!({
            "schemaVersion": "learner-model.v1",
            "type": kind,
            "id": id,
            // Once more: the cut may have left a space at the end.
            "label": clean(&json!(label), 180),
            "subject": subject.filter(|subject| !subject.is_empty()),
            "documentId": practice.document,
            "mappingConfidence": number(round(sure * 1000.0) / 1000.0),
        })
    }
}

/// The server goes through events by date, then by name, and never looks back: this one is named
/// after those it may have written in the same thousandth of a second.
fn event_name(at: jiff::Timestamp) -> String {
    let within = at.as_microsecond().rem_euclid(1000);
    let mut tail = [0; 4];
    let _ = getrandom::fill(&mut tail);
    let tail = u32::from_be_bytes(tail);
    format!("evt-{:013}-{:04}-{tail:08x}", at.as_millisecond(), 5000 + within)
}
