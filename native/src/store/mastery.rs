//! What is known of each notion, worked out of the answers one after the other, and the mistakes that
//! come back.

use rusqlite::{OptionalExtension, Row, ToSql, params, params_from_iter};
use serde_json::{Value, json};

use super::loose::{amount, clean, cut, either, hashed, list, once, round, text};
use super::{Kept, Store, now, number};

const SCHEMA: &str = "learner-model.v1";
const ANSWERED: &str = "practice.quiz.answered";
const RATED: &str = "practice.flashcard.rated";
const FINISHED: &str = "practice.session.completed";
/// How many answers are gone through in one go.
const AT_ONCE: usize = 100;
/// The answers a notion, or a mistake, remembers it comes from.
const SOURCES: usize = 20;
const PROOFS: usize = 12;
/// What makes a mistake one that comes back.
const AGAIN: i64 = 2;
const WEIGHT: f64 = 1.2;
/// A student who says they knew proves less than one who chose the right answer.
const OWN_WORD: f64 = 0.45;

/// What is known of a notion.
struct Target {
    id: String,
    kind: String,
    label: String,
    subject: Option<String>,
    document: Option<String>,
    score: Option<f64>,
    confidence: f64,
    attempts: i64,
    right: i64,
    seen: i64,
    weight: f64,
    right_weight: f64,
    rights: i64,
    wrongs: i64,
    last: Option<String>,
    practised: Option<String>,
    review: Option<String>,
    payload: Value,
    updated: String,
}

/// An answer, as it was written down.
struct Event {
    id: String,
    kind: String,
    session: Option<String>,
    payload: Value,
    at: String,
    recorded: String,
}

/// Why nothing is learnt from an answer: that one is passed over.
struct Unusable {
    code: &'static str,
    text: String,
}

type Learnt<T> = Result<T, Unusable>;

impl From<rusqlite::Error> for Unusable {
    fn from(error: rusqlite::Error) -> Unusable {
        let text = match error {
            rusqlite::Error::SqliteFailure(_, Some(text)) => text,
            error => error.to_string(),
        };
        Unusable { code: "ERR_SQLITE_ERROR", text }
    }
}

impl Store {
    /// Goes through the answers nobody has learnt from yet, `most` of them.
    fn learn_answers(&self, most: usize) -> Kept<()> {
        let mut left = most;
        while left > 0 {
            let asked = left.min(AT_ONCE);
            let found = self.writing(|| {
                let events = self.unlearnt(asked)?;
                for event in &events {
                    self.database.execute_batch("SAVEPOINT answer")?;
                    if let Err(trouble) = self.learn_from(event) {
                        self.database.execute_batch("ROLLBACK TO answer")?;
                        self.pass_over(event, &trouble)?;
                    }
                    self.learnt_up_to(event)?;
                    self.database.execute_batch("RELEASE answer")?;
                }
                Ok(events.len())
            })?;
            left -= found;
            if found < asked {
                break;
            }
        }
        Ok(())
    }

    fn unlearnt(&self, most: usize) -> Kept<Vec<Event>> {
        let find =
            "SELECT last_recorded_at, last_event_id FROM learner_projection_state WHERE id = 'default'";
        let mut last = self.database.prepare_cached(find)?;
        let last = last.query_row([], |row| Ok((row.get(0)?, row.get(1)?))).optional()?;
        let (at, id): (Option<String>, Option<String>) = last.unwrap_or_default();
        let find = "SELECT id, event_type, session_id, payload_json, occurred_at, recorded_at
            FROM learning_events
            WHERE event_type IN ('practice.quiz.answered', 'practice.flashcard.revealed',
                    'practice.flashcard.rated', 'practice.session.completed')
                AND (recorded_at > ?1 OR (recorded_at = ?1 AND id > ?2))
            ORDER BY recorded_at ASC, id ASC LIMIT ?3";
        let mut find = self.database.prepare_cached(find)?;
        let events =
            find.query_map((at.unwrap_or_default(), id.unwrap_or_default(), most as i64), |row| {
                Ok(Event {
                    id: row.get(0)?,
                    kind: row.get(1)?,
                    session: row.get(2)?,
                    payload: serde_json::from_str(&row.get::<_, String>(3)?).unwrap_or_default(),
                    at: row.get(4)?,
                    recorded: row.get(5)?,
                })
            })?;
        Ok(events.collect::<Result<_, _>>()?)
    }

    fn learnt_up_to(&self, event: &Event) -> Kept<()> {
        let save = "INSERT INTO learner_projection_state(id, schema_version, last_recorded_at, last_event_id,
                applied_events, updated_at) VALUES ('default', ?, ?, ?, 1, ?)
            ON CONFLICT(id) DO UPDATE SET schema_version = excluded.schema_version,
                last_recorded_at = excluded.last_recorded_at, last_event_id = excluded.last_event_id,
                applied_events = applied_events + 1, updated_at = excluded.updated_at";
        self.database.prepare_cached(save)?.execute((SCHEMA, &event.recorded, &event.id, now()))?;
        Ok(())
    }

    fn pass_over(&self, event: &Event, trouble: &Unusable) -> Kept<()> {
        let save = "INSERT INTO learner_projection_errors(event_id, code, message, occurred_at, created_at)
            VALUES (?, ?, ?, ?, ?)
            ON CONFLICT(event_id) DO UPDATE SET code = excluded.code, message = excluded.message,
                occurred_at = excluded.occurred_at, created_at = excluded.created_at";
        let said = cut(&trouble.text, 300);
        self.database.prepare_cached(save)?.execute((&event.id, trouble.code, said, &event.at, now()))?;
        Ok(())
    }

    fn learn_from(&self, event: &Event) -> Learnt<()> {
        if event.kind == FINISHED {
            return Ok(());
        }
        let (mut target, sure) = self.about(event)?;
        let quality = score(event.payload.get("evidenceQuality").filter(|said| !said.is_null()), 0.5);
        let quality = quality.ok_or_else(|| no_score("evidenceQuality"))?;
        let weight = thousandths(quality * sure);
        let right = event.payload["correct"] == true;
        match event.kind.as_str() {
            ANSWERED => target.answered(right, weight),
            RATED => target.answered(right, thousandths(weight * OWN_WORD)),
            _ => target.last = Some("exposed".into()),
        }
        target.seen += 1;
        target.practised = Some(event.at.clone());
        target.updated.clone_from(&event.recorded);
        let mut sources: Vec<Value> = list(&target.payload["sourceEventIds"]).to_vec();
        if !sources.contains(&json!(event.id)) {
            sources.push(json!(event.id));
        }
        sources.drain(..sources.len().saturating_sub(SOURCES));
        if !target.payload.is_object() {
            target.payload = json!({});
        }
        target.payload["sourceEventIds"] = json!(sources);
        self.hold_target(&target)?;

        if event.kind == ANSWERED && !right && event.payload["correct"] == false {
            self.mistaken(&target, event, weight)?;
        }
        if event.kind == ANSWERED && right && target.rights >= 2 {
            let at = now();
            let save =
                "UPDATE learner_misconceptions SET status = 'resolved', resolved_at = ?1, updated_at = ?1
                WHERE target_id = ?2 AND status <> 'resolved'";
            self.database.prepare_cached(save)?.execute((at, &target.id))?;
        }
        Ok(())
    }

    /// The notion the answer is about, as it is known so far, and how sure it is that one.
    fn about(&self, event: &Event) -> Learnt<(Target, f64)> {
        let said = &event.payload["target"];
        let kind = text(&said["type"]);
        if kind != "concept" && kind != "item" {
            return Err(Unusable {
                code: "LEARNING_TARGET_TYPE_UNKNOWN",
                text: "Unknown learning target type.".into(),
            });
        }
        let (id, label) = (clean(&said["id"], 160), clean(&said["label"], 180));
        if id.is_empty() || label.is_empty() {
            let text = "Learning target id and label are required.".into();
            return Err(Unusable { code: "LEARNING_TARGET_INVALID", text });
        }
        let sure = score(said.get("mappingConfidence"), 1.0).ok_or_else(|| no_score("mappingConfidence"))?;
        let find = "SELECT * FROM learner_model_targets WHERE target_id = ?";
        let known = self.database.prepare_cached(find)?.query_row([&id], target).optional()?;
        let some = |text: String| Some(text).filter(|text| !text.is_empty());
        let target = known.unwrap_or_else(|| Target {
            id,
            kind,
            label,
            subject: some(clean(&said["subject"], 120)),
            document: some(clean(&said["documentId"], 128)),
            score: None,
            confidence: 0.0,
            attempts: 0,
            right: 0,
            seen: 0,
            weight: 0.0,
            right_weight: 0.0,
            rights: 0,
            wrongs: 0,
            last: None,
            practised: None,
            review: None,
            payload: json!({}),
            updated: String::new(),
        });
        Ok((target, sure))
    }

    fn hold_target(&self, target: &Target) -> Learnt<()> {
        let save = "INSERT INTO learner_model_targets(target_id, schema_version, target_type, label, subject,
                document_id, mastery_score, confidence, attempts, correct_attempts, exposures, evidence_weight,
                correct_weight, consecutive_correct, consecutive_incorrect, last_outcome, last_practiced_at,
                next_review_at, payload_json, updated_at)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(target_id) DO UPDATE SET schema_version = excluded.schema_version,
                target_type = excluded.target_type, label = excluded.label,
                subject = COALESCE(excluded.subject, learner_model_targets.subject),
                document_id = COALESCE(excluded.document_id, learner_model_targets.document_id),
                mastery_score = excluded.mastery_score, confidence = excluded.confidence,
                attempts = excluded.attempts, correct_attempts = excluded.correct_attempts,
                exposures = excluded.exposures, evidence_weight = excluded.evidence_weight,
                correct_weight = excluded.correct_weight, consecutive_correct = excluded.consecutive_correct,
                consecutive_incorrect = excluded.consecutive_incorrect, last_outcome = excluded.last_outcome,
                last_practiced_at = excluded.last_practiced_at, next_review_at = excluded.next_review_at,
                payload_json = excluded.payload_json, updated_at = excluded.updated_at";
        self.database.prepare_cached(save)?.execute(params![
            target.id,
            SCHEMA,
            target.kind,
            target.label,
            target.subject,
            target.document,
            target.score,
            target.confidence,
            target.attempts,
            target.right,
            target.seen,
            target.weight,
            target.right_weight,
            target.rights,
            target.wrongs,
            target.last,
            target.practised,
            target.review,
            target.payload.to_string(),
            target.updated,
        ])?;
        Ok(())
    }

    /// The same wrong answer, once more.
    fn mistaken(&self, target: &Target, event: &Event, weight: f64) -> Learnt<()> {
        let which = text(&either(&event.payload, &["selectedChoiceId", "itemId"]));
        let which = cut(if which.is_empty() { "unknown" } else { &which }, 120);
        let find = "SELECT id, status, occurrences, evidence_weight, first_observed_at, evidence_json
            FROM learner_misconceptions
            WHERE target_id = ? AND kind = 'repeated-distractor' AND fingerprint = ?";
        let known = self.database.prepare_cached(find)?.query_row((&target.id, which), |row| {
            let proofs: Value = serde_json::from_str(&row.get::<_, String>(5)?).unwrap_or_default();
            let of_before: (String, i64, f64, String, Value) =
                (row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, proofs);
            Ok((row.get::<_, String>(0)?, of_before))
        });
        let (id, before) = known.optional()?.unzip();
        // One that was overcome starts again from nothing.
        let before = before.filter(|(status, ..)| status != "resolved");
        let id = id.unwrap_or_else(|| {
            format!("misconception:{}", &hashed(&format!("{}\u{1f}{which}", target.id))[..24])
        });
        let (_, times, sum, first, proofs) =
            before.unwrap_or_else(|| (String::new(), 0, 0.0, event.at.clone(), json!([])));
        let (times, sum) = (times + 1, thousandths(sum + weight));
        let mut proofs = list(&proofs).to_vec();
        let mut proof = json!({ "eventId": event.id, "sessionId": event.session });
        if let Some(item) = event.payload.get("itemId") {
            proof["itemId"] = item.clone();
        }
        proofs.push(proof);
        proofs.drain(..proofs.len().saturating_sub(PROOFS));
        let save =
            "INSERT INTO learner_misconceptions(id, schema_version, target_id, kind, fingerprint, status,
                occurrences, evidence_weight, confidence, first_observed_at, last_observed_at, resolved_at,
                evidence_json, updated_at)
            VALUES (?, ?, ?, 'repeated-distractor', ?, ?, ?, ?, ?, ?, ?, NULL, ?, ?)
            ON CONFLICT(target_id, kind, fingerprint) DO UPDATE SET schema_version = excluded.schema_version,
                status = excluded.status, occurrences = excluded.occurrences,
                evidence_weight = excluded.evidence_weight, confidence = excluded.confidence,
                first_observed_at = excluded.first_observed_at, last_observed_at = excluded.last_observed_at,
                resolved_at = NULL, evidence_json = excluded.evidence_json, updated_at = excluded.updated_at";
        self.database.prepare_cached(save)?.execute(params![
            id,
            SCHEMA,
            target.id,
            which,
            if times >= AGAIN && sum >= WEIGHT { "active" } else { "candidate" },
            times,
            sum,
            thousandths((sum / 2.0).min(0.95)),
            first,
            event.at,
            json!(proofs).to_string(),
            event.recorded,
        ])?;
        Ok(())
    }

    /// What is known of these notions, or else of this subject: what an answer is adapted to.
    /// Brings what comes back and what is known up to date with every answer, as reading them does.
    pub fn catch_up_learning(&self) -> Kept<()> {
        self.writing(|| self.catch_up())?;
        self.learn_answers(10_000)
    }

    pub fn known(&self, subject: Option<&str>, notions: &[String]) -> Kept<Value> {
        self.learn_answers(500)?;
        let events = "SELECT applied_events FROM learner_projection_state WHERE id = 'default'";
        let events: Option<i64> = self.database.query_row(events, [], |row| row.get(0)).optional()?;
        let find =
            "SELECT code FROM learner_projection_errors ORDER BY created_at DESC, event_id DESC LIMIT 10";
        let mut find = self.database.prepare_cached(find)?;
        let troubles = find.query_map([], |row| row.get(0))?.collect::<Result<Vec<String>, _>>()?;
        let subject = subject.filter(|subject| !subject.is_empty());
        let mut known = json!({
            "schemaVersion": SCHEMA,
            "status": if troubles.is_empty() { "ready" } else { "degraded" },
            "targets": [],
            "misconceptions": [],
            "evidenceEvents": events.unwrap_or_default(),
        });
        let notions = once(notions.iter().map(|id| json!(id)), 100, 200);
        if subject.is_none() && notions.is_empty() {
            return Ok(known);
        }
        let targets = self.targets(subject.filter(|_| notions.is_empty()), &notions, 8)?;
        known["misconceptions"] = json!(self.mistakes(&targets, true, 8)?);
        known["targets"] = targets.iter().map(shown).collect();
        known["warnings"] = json!(troubles);
        Ok(known)
    }

    /// What resists the student: the mistakes that come back, and the notions they know least.
    pub fn resisting(&self) -> Kept<Value> {
        self.learn_answers(10_000)?;
        let targets = self.targets(None, &[], 1000)?;
        let weak = |target: &&Target| target.attempts >= 2 && target.score.is_some_and(|score| score < 0.55);
        Ok(json!({
            "weakTargets": targets.iter().filter(weak).take(8).map(shown).collect::<Vec<_>>(),
            "misconceptions": self.mistakes(&targets, false, 100)?,
        }))
    }

    fn targets(&self, subject: Option<&str>, ids: &[String], most: usize) -> Kept<Vec<Target>> {
        let mut only = Vec::new();
        let mut given: Vec<&dyn ToSql> = Vec::new();
        if let Some(subject) = &subject {
            only.push("lower(subject) = lower(?)".to_string());
            given.push(subject);
        }
        if !ids.is_empty() {
            only.push(format!("target_id IN ({})", marks(ids.len())));
            given.extend(ids.iter().map(|id| id as &dyn ToSql));
        }
        let only = if only.is_empty() { String::new() } else { format!("WHERE {}", only.join(" AND ")) };
        let find = format!(
            "SELECT * FROM learner_model_targets {only}
            ORDER BY CASE WHEN mastery_score IS NULL THEN 1 ELSE 0 END, mastery_score ASC, confidence DESC,
                last_practiced_at DESC LIMIT {most}"
        );
        let mut find = self.database.prepare(&find)?;
        Ok(find.query_map(params_from_iter(given), target)?.collect::<Result<_, _>>()?)
    }

    /// The mistakes that come back, of those notions only or of any.
    fn mistakes(&self, targets: &[Target], only: bool, most: usize) -> Kept<Vec<Value>> {
        // None of them is asked for as if it were all of them.
        let ids = if only { &targets[..targets.len().min(100)] } else { &[] };
        let among =
            if ids.is_empty() { String::new() } else { format!("AND target_id IN ({})", marks(ids.len())) };
        let find = format!(
            "SELECT id, target_id, kind, status, occurrences, confidence, last_observed_at
            FROM learner_misconceptions WHERE status = 'active' {among}
            ORDER BY confidence DESC, last_observed_at DESC LIMIT {most}"
        );
        let mut find = self.database.prepare(&find)?;
        let mistakes = find.query_map(params_from_iter(ids.iter().map(|target| &target.id)), |row| {
            let about: String = row.get(1)?;
            let target = targets.iter().find(|target| target.id == about);
            Ok(json!({
                "id": row.get::<_, String>(0)?,
                "targetId": about,
                "targetLabel": target.map_or("Notion", |target| &target.label),
                "subject": target.and_then(|target| target.subject.as_ref()),
                "kind": row.get::<_, String>(2)?,
                "status": row.get::<_, String>(3)?,
                "occurrences": row.get::<_, i64>(4)?,
                "confidence": number(thousandths(row.get(5)?)),
                "lastObservedAt": row.get::<_, String>(6)?,
            }))
        })?;
        Ok(mistakes.collect::<Result<_, _>>()?)
    }
}

impl Target {
    fn answered(&mut self, right: bool, weight: f64) {
        let (sum, of_right) = (self.weight + weight, self.right_weight + if right { weight } else { 0.0 });
        self.score = Some(thousandths((1.0 + of_right) / (2.0 + sum)));
        self.confidence = thousandths((sum / 5.0).min(0.95));
        self.attempts += 1;
        self.right += i64::from(right);
        (self.weight, self.right_weight) = (thousandths(sum), thousandths(of_right));
        (self.rights, self.wrongs) = if right { (self.rights + 1, 0) } else { (0, self.wrongs + 1) };
        self.last = Some(if right { "correct" } else { "incorrect" }.into());
    }

    fn level(&self) -> &'static str {
        match self.score {
            None => "unknown",
            _ if self.attempts == 0 => "unknown",
            _ if self.attempts < 2 || self.confidence < 0.3 => "emerging",
            Some(score) if score >= 0.78 && self.confidence >= 0.6 => "secure",
            Some(score) if score >= 0.5 => "developing",
            _ => "emerging",
        }
    }
}

fn shown(target: &Target) -> Value {
    json!({
        "targetId": target.id,
        "targetType": target.kind,
        "label": target.label,
        "subject": target.subject,
        "masteryScore": target.score.map(|score| number(thousandths(score))),
        "confidence": number(thousandths(target.confidence)),
        "level": target.level(),
        "attempts": target.attempts,
        "correctAttempts": target.right,
        "exposures": target.seen,
        "lastOutcome": target.last,
        "lastPracticedAt": target.practised,
    })
}

fn target(row: &Row<'_>) -> rusqlite::Result<Target> {
    Ok(Target {
        id: row.get("target_id")?,
        kind: row.get("target_type")?,
        label: row.get("label")?,
        subject: row.get::<_, Option<String>>("subject")?.filter(|subject| !subject.is_empty()),
        document: row.get("document_id")?,
        score: row.get("mastery_score")?,
        confidence: row.get("confidence")?,
        attempts: row.get("attempts")?,
        right: row.get("correct_attempts")?,
        seen: row.get("exposures")?,
        weight: row.get("evidence_weight")?,
        right_weight: row.get("correct_weight")?,
        rights: row.get("consecutive_correct")?,
        wrongs: row.get("consecutive_incorrect")?,
        last: row.get("last_outcome")?,
        practised: row.get("last_practiced_at")?,
        review: row.get("next_review_at")?,
        payload: serde_json::from_str(&row.get::<_, String>("payload_json")?).unwrap_or_default(),
        updated: row.get("updated_at")?,
    })
}

/// So many places to fill in a request.
pub fn marks(count: usize) -> String {
    vec!["?"; count].join(", ")
}

fn thousandths(value: f64) -> f64 {
    round(value * 1000.0) / 1000.0
}

/// A share of 1, that one when nothing is said. None when it is no share.
fn score(said: Option<&Value>, usual: f64) -> Option<f64> {
    let said = said.map_or(Some(usual), amount)?;
    (0.0..=1.0).contains(&said).then(|| thousandths(said))
}

fn no_score(field: &str) -> Unusable {
    Unusable { code: "LEARNER_SCORE_INVALID", text: format!("{field} must be between 0 and 1.") }
}
