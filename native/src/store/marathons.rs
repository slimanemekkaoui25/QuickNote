//! The marathons: what their page shows of them, and the one being run.

use jiff::Timestamp;
use rusqlite::{OptionalExtension, Row, params};
use serde_json::{Map, Value, json};

use super::events::{Alone, Fact, Practice};
use super::learning::{MOST, checked, different};
use super::loose::{amount, clean, round};
use super::{Kept, Store, now, refused, stamp, streak};

/// How many of the last ones count for the days in a row and the best subject.
const RECENT: usize = 20;
const SHOWN: usize = 12;
const LONGEST: usize = 600;
const YEAR: u64 = 365 * 24 * 60 * 60;
const COLUMNS: &str = "payload_json, id, schema_version, kind, subject, topic, status, created_at, \
                       updated_at, completed_at";
/// What these columns are called in a session, after the first one.
const NAMES: [&str; 9] =
    ["id", "schemaVersion", "kind", "subject", "topic", "status", "createdAt", "updatedAt", "completedAt"];

impl Store {
    pub fn marathons(&self) -> Kept<Value> {
        // One is left at the very instant another one goes on.
        let find = format!(
            "SELECT {COLUMNS} FROM marathon_sessions
                ORDER BY updated_at DESC, status = 'active' DESC LIMIT {RECENT}"
        );
        let mut find = self.database.prepare_cached(&find)?;
        let sessions = find.query_map([], session)?.collect::<Result<Vec<_>, _>>()?;
        let count: i64 =
            self.database.query_row("SELECT COUNT(*) FROM marathon_sessions", [], |row| row.get(0))?;

        let day = |session: &Value| self.day(session["updatedAt"].as_str()?);
        let summaries: Vec<_> = sessions.iter().map(Summary::of).collect();
        let played = summaries.iter().filter(|one| one.begun()).filter_map(|one| day(one.session)).collect();
        Ok(json!({
            "ok": true,
            "schemaVersion": "marathon-state.v1",
            "activeSession": self.unfinished_marathon()?,
            "history": summaries.iter().take(SHOWN).map(Summary::value).collect::<Vec<_>>(),
            "streak": {
                "current": streak(&played, self.here().date()),
                "lastDate": sessions.first().map(|last| day(last).map_or_else(String::new, |day| day.to_string())),
            },
            "bestSubject": best_subject(&summaries),
            "sessionCount": count,
        }))
    }

    /// The last one that can be gone on with.
    pub fn unfinished_marathon(&self) -> Kept<Option<Value>> {
        let find = format!(
            "SELECT {COLUMNS} FROM marathon_sessions WHERE status IN ('active', 'paused')
                ORDER BY updated_at DESC LIMIT 1"
        );
        Ok(self.database.prepare_cached(&find)?.query_row([], session).optional()?)
    }

    /// Keeps a marathon as it is now, and leaves the others for it. Then says where they all are.
    pub fn save_marathon(&self, input: &Value) -> Kept<Value> {
        self.writing(|| {
            let find = format!("SELECT {COLUMNS} FROM marathon_sessions WHERE id = ?");
            let mut find = self.database.prepare_cached(&find)?;
            let former = find.query_row([clean(&input["id"], 128)], session).optional()?.unwrap_or_default();
            let marathon = whole(input, &former, &now())?;
            let text = |field: &str| marathon[field].as_str();
            let leave = "UPDATE marathon_sessions SET status = 'abandoned', updated_at = ?1,
                    payload_json = json_set(payload_json, '$.status', 'abandoned', '$.updatedAt', ?1)
                WHERE id <> ?2 AND status = 'active' AND ?3 = 'active'";
            self.database.execute(leave, [text("updatedAt"), text("id"), text("status")])?;
            let keep = format!(
                "INSERT INTO marathon_sessions({COLUMNS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                    ON CONFLICT(id) DO UPDATE SET schema_version = excluded.schema_version,
                        kind = excluded.kind, subject = excluded.subject, topic = excluded.topic,
                        status = excluded.status, payload_json = excluded.payload_json,
                        updated_at = excluded.updated_at, completed_at = excluded.completed_at"
            );
            let [id, schema, kind, subject, topic, status, created, updated, completed] = NAMES.map(text);
            self.database.prepare_cached(&keep)?.execute(params![
                marathon.to_string(),
                id,
                schema,
                kind,
                subject,
                topic,
                status,
                created,
                updated,
                completed
            ])?;
            // It is kept even if what it teaches cannot be.
            for (item, fact) in news(&former, &marathon) {
                let _ = self.learn_on_the_run(&marathon, item, &fact);
            }
            Ok(())
        })?;
        self.marathons()
    }

    fn learn_on_the_run(&self, marathon: &Value, item: &Value, fact: &Fact) -> Kept<()> {
        let text = |value: &'static str| marathon[value].as_str().unwrap_or_default();
        let (subject, topic) = (text("subject"), text("topic"));
        let practice = Practice {
            session: text("id"),
            kind: text("kind"),
            version: 1,
            strategy: "marathon",
            revision: marathon["revision"].as_u64().unwrap_or(1),
            score: (0, 0),
            document: None,
            subject: Some(subject),
            // Written on the spot, and checked by nobody.
            quality: if text("kind") == "quiz" { 0.65 } else { 0.55 },
        };
        let field = |name: &str| item[name].as_str().unwrap_or_default();
        let asked = if text("kind") == "quiz" { field("question") } else { field("front") };
        let label = clean(&json!(asked), 180);
        let said = [topic, &label, field("explanation"), field("takeaway")];
        let alone = Alone { origin: format!("marathon:{subject}:{topic}"), label: label.clone() };
        self.record(&practice, item, fact, &said, alone)
    }
}

/// The marathon as it is kept, after `former`.
fn whole(input: &Value, former: &Value, now: &str) -> Kept<Value> {
    let trouble = |code: &str, text: &str| Err(refused(code, text));
    let word = |field: &str| clean(&input[field], 24).to_lowercase();
    let or = |word: String, usual: &str| if word.is_empty() { usual.into() } else { word };
    let (id, kind) = (clean(&input["id"], 128), word("kind"));
    let status: String = or(word("status"), "paused");
    let difficulty: String = or(word("difficulty"), "medium");
    if id.is_empty() {
        return trouble("MARATHON_SESSION_ID_REQUIRED", "Identifiant Marathon manquant.");
    }
    if !["quiz", "flashcards"].contains(&kind.as_str()) {
        return trouble("MARATHON_KIND_INVALID", "Type de Marathon invalide.");
    }
    if !["active", "paused", "completed", "abandoned"].contains(&status.as_str()) {
        return trouble("MARATHON_STATUS_INVALID", "État de Marathon invalide.");
    }
    if !["easy", "medium", "hard"].contains(&difficulty.as_str()) {
        return trouble("MARATHON_DIFFICULTY_INVALID", "Difficulté Marathon invalide.");
    }
    let (subject, topic) = (clean(&input["subject"], 120), clean(&input["topic"], 180));
    if subject.is_empty() || topic.is_empty() {
        return trouble("MARATHON_TARGET_REQUIRED", "Matière et sujet sont requis.");
    }
    let given = input["items"].as_array().map_or(&[][..], Vec::as_slice);
    if given.len() > LONGEST {
        let text = "Le Marathon dépasse la taille locale autorisée.";
        return trouble("MARATHON_SESSION_TOO_LARGE", text);
    }
    let mut items: Vec<Value> = Vec::new();
    for some in given.chunks(MOST) {
        items.extend(checked(&kind, some)?);
    }
    if !different(items.iter().map(|item| &item["id"])) {
        return trouble("MARATHON_ITEM_DUPLICATE", "Les identifiants du Marathon doivent être uniques.");
    }

    let mut answers = Map::new();
    let mut revealed: Vec<String> = Vec::new();
    if kind == "quiz" {
        for item in &items {
            let id = item["id"].as_str().unwrap_or_default();
            let answer = &input["answers"][id];
            let chosen = clean(&answer["selectedChoiceId"], 100);
            let mut choices = item["choices"].as_array().into_iter().flatten();
            if !choices.any(|choice| choice["id"] == chosen.as_str()) {
                continue;
            }
            let validated = answer["validated"] == true;
            let mut answer = json!({ "selectedChoiceId": chosen, "validated": validated });
            if validated {
                answer["correct"] = json!(item["correctChoiceId"] == chosen.as_str());
            }
            answers.insert(id.into(), answer);
        }
    } else {
        for id in input["revealedIds"].as_array().into_iter().flatten().map(|id| clean(id, 100)) {
            if items.iter().any(|item| item["id"] == id.as_str()) && !revealed.contains(&id) {
                revealed.push(id);
            }
        }
    }

    let within = |value: &Value, least: u64, most: u64| {
        amount(value).map_or(least, |amount| round(amount).clamp(least as f64, most as f64) as u64)
    };
    let when = |value: &Value, otherwise: &str| {
        let at = clean(value, 40).parse::<Timestamp>();
        at.map_or_else(|_| otherwise.to_string(), stamp)
    };
    let began = if former["createdAt"].is_string() { &former["createdAt"] } else { &input["createdAt"] };
    let before = |field: &str| within(&input["legacySummary"][field], 0, LONGEST as u64);
    let ready = &input["readyBatchIndex"];
    Ok(json!({
        "schemaVersion": "marathon-session.v1",
        "id": id,
        "kind": kind,
        "subject": subject,
        "topic": topic,
        "difficulty": difficulty,
        "status": status,
        "currentIndex": within(&input["currentIndex"], 0, items.len().saturating_sub(1) as u64),
        "items": items,
        "answers": answers,
        "revealedIds": revealed,
        "nextBatchIndex": within(&input["nextBatchIndex"], 1, 10_000),
        "readyBatchIndex": if ready.is_null() { Value::Null } else { json!(within(ready, 1, 10_000)) },
        "elapsedSeconds": within(&input["elapsedSeconds"], 0, YEAR),
        "legacySummary": {
            "answeredCount": before("answeredCount"),
            "correctCount": before("correctCount"),
            "revealedCount": before("revealedCount"),
            "totalSeen": before("totalSeen"),
        },
        "revision": former["revision"].as_u64().unwrap_or(0) + 1,
        "createdAt": when(began, now),
        "updatedAt": now,
        "completedAt": if status == "completed" { json!(when(&input["completedAt"], now)) } else { Value::Null },
    }))
}

/// What was answered or seen since `former`.
fn news<'m>(former: &Value, marathon: &'m Value) -> Vec<(&'m Value, Fact)> {
    let items = marathon["items"].as_array().into_iter().flatten();
    let seen = |marathon: &Value, id: &Value| {
        marathon["revealedIds"].as_array().is_some_and(|seen| seen.contains(id))
    };
    let news = items.filter_map(|item| {
        let id = item["id"].as_str()?;
        let answer = &marathon["answers"][id];
        if answer["validated"] == true && former["answers"][id]["validated"] != true {
            let chosen = answer["selectedChoiceId"].as_str()?.to_string();
            return Some((item, Fact::Answered { correct: answer["correct"] == true, chosen }));
        }
        let new = seen(marathon, &item["id"]) && !seen(former, &item["id"]);
        new.then_some((item, Fact::Revealed))
    });
    news.collect()
}

/// What was kept of it, under what its columns say.
fn session(row: &Row<'_>) -> rusqlite::Result<Value> {
    let kept: String = row.get(0)?;
    let mut session: Map<String, Value> = serde_json::from_str(&kept).unwrap_or_default();
    for (i, name) in NAMES.into_iter().enumerate() {
        session.insert(name.into(), row.get::<_, Option<String>>(i + 1)?.into());
    }
    Ok(session.into())
}

struct Summary<'s> {
    session: &'s Value,
    answered: f64,
    correct: f64,
    revealed: f64,
    seen: f64,
}

impl Summary<'_> {
    fn of(session: &Value) -> Summary<'_> {
        let yes = |answer: &&Value, field: &str| answer[field].as_bool() == Some(true);
        let answers = session["answers"].as_object();
        let validated: Vec<_> =
            answers.iter().flat_map(|all| all.values()).filter(|answer| yes(answer, "validated")).collect();
        let correct = validated.iter().filter(|answer| yes(answer, "correct")).count();
        let length = |field: &str| session[field].as_array().map_or(0, Vec::len) as f64;
        let seen = length("items").min(session["currentIndex"].as_f64().unwrap_or_default() + 1.0);
        // What was played before this version kept the questions.
        let before = |field: &str, now: f64| now.max(amount(&session["legacySummary"][field]).unwrap_or(0.0));
        Summary {
            session,
            answered: before("answeredCount", validated.len() as f64),
            correct: before("correctCount", correct as f64),
            revealed: before("revealedCount", length("revealedIds")),
            seen: before("totalSeen", seen),
        }
    }

    fn begun(&self) -> bool {
        self.answered > 0.0 || self.revealed > 0.0 || self.seen > 1.0
    }

    fn value(&self) -> Value {
        let status = self.session["status"].as_str().unwrap_or_default();
        let active = matches!(status, "active" | "paused");
        let mut summary = json!({
            "answeredCount": self.answered as u64,
            "correctCount": self.correct as u64,
            "revealedCount": self.revealed as u64,
            "totalSeen": self.seen as u64,
            "active": active,
        });
        let same = [
            "id",
            "kind",
            "subject",
            "topic",
            "difficulty",
            "status",
            "elapsedSeconds",
            "createdAt",
            "updatedAt",
        ];
        for name in same {
            if let Some(value) = self.session.get(name) {
                summary[name] = value.clone();
            }
        }
        summary
    }
}

fn best_subject(sessions: &[Summary<'_>]) -> String {
    struct Tally<'s> {
        subject: &'s str,
        answered: f64,
        correct: f64,
        seen: f64,
    }
    let mut subjects: Vec<Tally<'_>> = Vec::new();
    for one in sessions {
        let subject = one.session["subject"].as_str().unwrap_or_default();
        let at = subjects.iter().position(|tally| tally.subject == subject).unwrap_or_else(|| {
            subjects.push(Tally { subject, answered: 0.0, correct: 0.0, seen: 0.0 });
            subjects.len() - 1
        });
        subjects[at].answered += one.answered;
        subjects[at].correct += one.correct;
        subjects[at].seen += one.seen;
    }
    subjects.retain(|tally| tally.answered >= 3.0 || tally.seen >= 5.0);
    let rate = |tally: &Tally<'_>| if tally.answered > 0.0 { tally.correct / tally.answered } else { 0.0 };
    subjects.sort_by(|a, b| rate(b).total_cmp(&rate(a)).then(b.seen.total_cmp(&a.seen)));
    match subjects.first() {
        None => "pas assez de données".into(),
        Some(best) if best.answered > 0.0 => {
            format!("{} ({}%)", best.subject, round(rate(best) * 100.0))
        }
        Some(best) => best.subject.into(),
    }
}
