//! Going through flashcards or a quiz: where one is, what was answered, and what that says.

use rusqlite::{OptionalExtension, Row, params};
use serde_json::{Map, Value, json};

use super::events::{Alone, Fact, Practice};
use super::supports::Support;
use super::{Kept, Store, now, refused};
use crate::api::{Action, Rating, Strategy};

const COLUMNS: &str = "id, document_id, kind, content_version, status, strategy, item_order_json, \
                       state_json, snapshot_json, score_correct, score_total, revision, created_at, \
                       updated_at, completed_at";
/// How many of the last ones are told of.
const RECENT: usize = 20;

const INVALID: &str = "STUDY_ACTION_INVALID";
const NOT_FOUND: &str = "STUDY_SESSION_NOT_FOUND";
const OTHER: &str = "Cette action ne s'applique pas à ce support.";

struct Session {
    id: String,
    document: String,
    kind: String,
    version: i64,
    status: String,
    strategy: String,
    order: Vec<String>,
    state: Value,
    snapshot: Value,
    correct: usize,
    total: usize,
    revision: u64,
    created: String,
    updated: String,
    completed: Option<String>,
}

impl Store {
    /// Those of a document, and the one that can be gone on with.
    pub fn sessions(&self, document: &str) -> Kept<Value> {
        let support = self.support(document)?;
        support.content()?;
        self.outdate(&support)?;
        // One is left at the very instant the next one begins.
        let find = format!(
            "SELECT {COLUMNS} FROM study_sessions WHERE document_id = ?
                ORDER BY updated_at DESC, rowid DESC LIMIT {RECENT}"
        );
        let mut find = self.database.prepare_cached(&find)?;
        let sessions = find.query_map([document], Session::read)?.collect::<Result<Vec<_>, _>>()?;
        let open = sessions.iter().find(|one| one.status == "active" && one.version == support.version);
        Ok(json!({
            "resumable": open.map(Session::value),
            "items": sessions.iter().map(Session::value).collect::<Vec<_>>(),
        }))
    }

    /// Goes on with the open session, or begins another one and leaves that one for good.
    pub fn open_session(&self, document: &str, strategy: &Strategy, shuffle: bool) -> Kept<Value> {
        self.writing(|| {
            let support = self.support(document)?;
            let content = &support.content()?;
            self.outdate(&support)?;
            if *strategy == Strategy::Resume {
                let find = format!(
                    "SELECT {COLUMNS} FROM study_sessions WHERE document_id = ? AND status = 'active'
                        ORDER BY updated_at DESC LIMIT 1"
                );
                let open = self.database.prepare_cached(&find)?.query_row([document], Session::read);
                if let Some(open) = open.optional()? {
                    return Ok(open.value());
                }
            }
            let mut items = self.chosen(document, content, strategy)?;
            if shuffle {
                mix(&mut items);
                for choices in items.iter_mut().filter_map(|item| item.get_mut("choices")?.as_array_mut()) {
                    mix(choices);
                }
            }
            let now = now();
            let leave =
                "UPDATE study_sessions SET status = 'abandoned', revision = revision + 1, updated_at = ?
                WHERE document_id = ? AND status = 'active'";
            self.database.prepare_cached(leave)?.execute((&now, document))?;
            let session = Session::begin(document, support.version, content, strategy, items, now);
            let marks = ["?"; 15].join(", ");
            let add = format!("INSERT INTO study_sessions({COLUMNS}) VALUES ({marks})");
            self.database.prepare_cached(&add)?.execute(params![
                session.id,
                session.document,
                session.kind,
                session.version,
                session.status,
                session.strategy,
                json!(session.order).to_string(),
                session.state.to_string(),
                session.snapshot.to_string(),
                session.correct,
                session.total,
                session.revision,
                session.created,
                session.updated,
                session.completed,
            ])?;
            Ok(session.value())
        })
    }

    /// The questions or the cards to go through.
    fn chosen(&self, document: &str, content: &Value, strategy: &Strategy) -> Kept<Vec<Value>> {
        let items = content["items"].as_array().map_or(&[][..], Vec::as_slice);
        let (wanted, code, nothing) = match strategy {
            Strategy::Resume | Strategy::Restart => return Ok(items.to_vec()),
            Strategy::Mistakes(source) => {
                if content["kind"] != "quiz" {
                    let text = "La révision des erreurs est disponible uniquement pour les QCM.";
                    return Err(refused(INVALID, text));
                }
                let source = self.session(source)?.filter(|source| {
                    source.document == document && source.kind == "quiz" && source.status == "completed"
                });
                let Some(source) = source else {
                    return Err(refused(NOT_FOUND, "La tentative source est introuvable ou incomplète."));
                };
                (source.missed(), INVALID, "Cette tentative ne contient aucune erreur à revoir.")
            }
            Strategy::Due => {
                let nothing = "Aucune carte de ce support n'est à réviser aujourd'hui.";
                (self.due(document)?, "STUDY_NOTHING_DUE", nothing)
            }
        };
        let among = |item: &&Value| wanted.iter().any(|id| item["id"] == id.as_str());
        let items: Vec<_> = items.iter().filter(among).cloned().collect();
        if items.is_empty() { Err(refused(code, nothing)) } else { Ok(items) }
    }

    /// One more step, if the session is still where the window thinks it is.
    pub fn act(&self, session: &str, revision: u64, action: &Action) -> Kept<Value> {
        self.writing(|| {
            let Some(mut session) = self.session(session)? else {
                return Err(refused(NOT_FOUND, "Session de révision introuvable."));
            };
            if revision != session.revision {
                let text = "Cette session a été modifiée ailleurs. Recharge-la avant de continuer.";
                return Err(refused("STUDY_SESSION_CONFLICT", text));
            }
            let stale = || {
                let text = "Le support a été modifié depuis le début de cette session.";
                refused("STUDY_SESSION_STALE", text)
            };
            match session.status.as_str() {
                "active" => {}
                "stale" => return Err(stale()),
                _ => return Err(refused(INVALID, "Cette session est déjà terminée.")),
            }
            let support = self.support(&session.document)?;
            if support.version != session.version {
                self.outdate(&support)?;
                return Err(stale());
            }
            let Some(item) = session.item().cloned() else {
                return Err(refused(INVALID, "Item de session introuvable."));
            };
            let fact = if session.kind == "quiz" {
                session.answer(&item, action)?
            } else {
                session.turn(&item, action)?
            };
            self.keep(&mut session)?;
            if let Some(fact) = fact {
                // The answer is kept even if what it teaches cannot be.
                let _ = self.learn(&session, &support, &item, &fact);
            }
            Ok(session.value())
        })
    }

    fn learn(&self, session: &Session, support: &Support, item: &Value, fact: &Fact) -> Kept<()> {
        let practice = Practice {
            session: &session.id,
            kind: &session.kind,
            version: session.version,
            strategy: &session.strategy,
            revision: session.revision,
            score: (session.correct, session.total),
            document: Some(&support.id),
            subject: support.subject.as_deref(),
            quality: support.quality,
        };
        let said = ["question", "front", "explanation", "takeaway"]
            .map(|field| item[field].as_str().unwrap_or_default());
        let label = said.into_iter().find(|text| !text.is_empty()).unwrap_or_default().into();
        self.record(&practice, item, fact, &said, Alone { origin: support.id.clone(), label })
    }

    fn session(&self, id: &str) -> Kept<Option<Session>> {
        let find = format!("SELECT {COLUMNS} FROM study_sessions WHERE id = ?");
        Ok(self.database.prepare_cached(&find)?.query_row([id], Session::read).optional()?)
    }

    /// The open sessions on a former version of the document cannot be gone on with.
    fn outdate(&self, support: &Support) -> Kept<()> {
        let outdate = "UPDATE study_sessions SET status = 'stale', revision = revision + 1, updated_at = ?
            WHERE document_id = ? AND status = 'active' AND content_version <> ?";
        self.database.prepare_cached(outdate)?.execute((now(), &support.id, support.version))?;
        Ok(())
    }

    fn keep(&self, session: &mut Session) -> Kept<()> {
        session.revision += 1;
        session.updated = now();
        if session.status == "completed" {
            session.completed = Some(session.updated.clone());
        }
        let keep = "UPDATE study_sessions SET status = ?, state_json = ?, score_correct = ?, score_total = ?,
            revision = ?, updated_at = ?, completed_at = ? WHERE id = ?";
        self.database.prepare_cached(keep)?.execute(params![
            session.status,
            session.state.to_string(),
            session.correct,
            session.total,
            session.revision,
            session.updated,
            session.completed,
            session.id,
        ])?;
        Ok(())
    }
}

impl Session {
    fn begin(
        document: &str,
        version: i64,
        content: &Value,
        strategy: &Strategy,
        items: Vec<Value>,
        now: String,
    ) -> Session {
        let kind = content["kind"].as_str().unwrap_or_default();
        let state = if kind == "quiz" {
            json!({ "currentIndex": 0, "answers": {} })
        } else {
            json!({ "currentIndex": 0, "revealedItemIds": [], "ratings": {} })
        };
        let strategy = match strategy {
            Strategy::Resume => "resume",
            Strategy::Restart => "restart",
            Strategy::Due => "due",
            Strategy::Mistakes(_) => "retry-incorrect",
        };
        let tail = chance() as u32;
        Session {
            id: format!("study-{}-{tail:08x}", jiff::Timestamp::now().as_millisecond()),
            document: document.into(),
            kind: kind.into(),
            version,
            status: "active".into(),
            strategy: strategy.into(),
            order: items.iter().filter_map(|item| item["id"].as_str()).map(String::from).collect(),
            state,
            correct: 0,
            total: items.len(),
            snapshot: json!({ "schemaVersion": content["schemaVersion"], "kind": kind, "items": items }),
            revision: 1,
            created: now.clone(),
            updated: now,
            completed: None,
        }
    }

    fn read(row: &Row<'_>) -> rusqlite::Result<Session> {
        let json = |at: usize| -> rusqlite::Result<Value> {
            Ok(serde_json::from_str(&row.get::<_, String>(at)?).unwrap_or_default())
        };
        Ok(Session {
            id: row.get(0)?,
            document: row.get(1)?,
            kind: row.get(2)?,
            version: row.get(3)?,
            status: row.get(4)?,
            strategy: row.get(5)?,
            order: names(&json(6)?),
            // A state that is no object could not be written to.
            state: object(&json(7)?).into(),
            snapshot: json(8)?,
            correct: row.get(9)?,
            total: row.get(10)?,
            revision: row.get(11)?,
            created: row.get(12)?,
            updated: row.get(13)?,
            completed: row.get(14)?,
        })
    }

    /// As the server says it, but for the advice that comes with the result, which no page shows.
    fn value(&self) -> Value {
        json!({
            "id": self.id,
            "documentId": self.document,
            "kind": self.kind,
            "contentVersion": self.version,
            "status": self.status,
            "strategy": self.strategy,
            "itemOrder": self.order,
            "state": self.state,
            "snapshot": self.snapshot,
            "score": { "correct": self.correct, "total": self.total },
            "revision": self.revision,
            "createdAt": self.created,
            "updatedAt": self.updated,
            "completedAt": self.completed,
            "assessment": self.assessment(),
        })
    }

    /// The question or the card shown.
    fn item(&self) -> Option<&Value> {
        let id = self.order.get(self.at())?;
        self.snapshot["items"].as_array()?.iter().find(|item| item["id"] == id.as_str())
    }

    fn at(&self) -> usize {
        self.state["currentIndex"].as_u64().unwrap_or_default() as usize
    }

    fn go(&mut self, back: bool) {
        let at = if back { self.at().saturating_sub(1) } else { self.at() + 1 };
        self.state["currentIndex"] = json!(at.min(self.order.len().saturating_sub(1)));
    }

    fn score(&mut self, correct: usize) {
        (self.correct, self.total) = (correct, self.order.len());
    }

    fn missed(&self) -> Vec<String> {
        let wrong = |answer: &Value| answer["validated"] == true && answer["correct"] == false;
        let answers = object(&self.state["answers"]);
        answers.into_iter().filter(|(_, answer)| wrong(answer)).map(|(id, _)| id).collect()
    }

    fn answer(&mut self, item: &Value, action: &Action) -> Kept<Option<Fact>> {
        let id = item["id"].as_str().unwrap_or_default();
        let mut answers = object(&self.state["answers"]);
        let mut given = answers.get(id).cloned().unwrap_or_default();
        let validated = given["validated"] == true;
        match action {
            Action::Select(choice) => {
                if validated {
                    return Err(refused(INVALID, "Cette réponse a déjà été validée."));
                }
                let mut choices = item["choices"].as_array().into_iter().flatten();
                if !choices.any(|known| known["id"] == choice.as_str()) {
                    return Err(refused(INVALID, "Choix de réponse invalide."));
                }
                self.state["answers"][id] = json!({ "selectedChoiceId": choice, "validated": false });
                Ok(None)
            }
            Action::Validate => {
                let chosen = given["selectedChoiceId"].as_str().unwrap_or_default().to_string();
                if chosen.is_empty() {
                    return Err(refused(INVALID, "Sélectionne une réponse avant de valider."));
                }
                let correct = item["correctChoiceId"] == chosen.as_str();
                given["validated"] = json!(true);
                given["correct"] = json!(correct);
                answers.insert(id.into(), given);
                let right = |id: &&String| answers.get(*id).is_some_and(|answer| answer["correct"] == true);
                self.score(self.order.iter().filter(right).count());
                self.state["answers"] = answers.into();
                Ok(Some(Fact::Answered { correct, chosen }))
            }
            Action::Previous => {
                self.go(true);
                Ok(None)
            }
            Action::Next if !validated => {
                Err(refused(INVALID, "Valide la réponse avant de passer à la suite."))
            }
            Action::Next => {
                self.go(false);
                Ok(None)
            }
            Action::Finish => {
                let done = |id: &String| answers.get(id).is_some_and(|answer| answer["validated"] == true);
                if !self.order.iter().all(done) {
                    return Err(refused(INVALID, "Réponds à toutes les questions avant de terminer."));
                }
                self.status = "completed".into();
                Ok(Some(Fact::Finished))
            }
            Action::Reveal | Action::Rate(_) => Err(refused(INVALID, OTHER)),
        }
    }

    fn turn(&mut self, item: &Value, action: &Action) -> Kept<Option<Fact>> {
        let id = item["id"].as_str().unwrap_or_default();
        let mut turned = names(&self.state["revealedItemIds"]);
        let mut ratings = object(&self.state["ratings"]);
        let seen = turned.iter().any(|known| known == id);
        let fact = match action {
            Action::Reveal => {
                if !seen {
                    turned.push(id.into());
                }
                self.score(turned.len());
                (!seen).then_some(Fact::Revealed)
            }
            Action::Rate(_) if !seen => {
                return Err(refused(INVALID, "Affiche la réponse avant d’évaluer cette carte."));
            }
            Action::Rate(rating) => {
                ratings.insert(id.into(), json!(rating));
                self.go(false);
                self.score(known(&ratings));
                Some(Fact::Rated(*rating))
            }
            Action::Previous => {
                self.go(true);
                None
            }
            Action::Next if !ratings.contains_key(id) => {
                return Err(refused(INVALID, "Évalue cette carte avant de passer à la suivante."));
            }
            Action::Next => {
                self.go(false);
                None
            }
            Action::Finish => {
                if !self.order.iter().all(|id| ratings.get(id).is_some_and(rated)) {
                    return Err(refused(INVALID, "Évalue toutes les cartes avant de terminer."));
                }
                self.status = "completed".into();
                self.score(known(&ratings));
                Some(Fact::Finished)
            }
            Action::Select(_) | Action::Validate => return Err(refused(INVALID, OTHER)),
        };
        self.state["revealedItemIds"] = json!(turned);
        self.state["ratings"] = ratings.into();
        Ok(fact)
    }

    /// How it went, once it is over.
    fn assessment(&self) -> Value {
        let (answers, ratings) = (&self.state["answers"], &self.state["ratings"]);
        let total = self.order.len();
        let count = |what: &dyn Fn(&str) -> bool| self.order.iter().filter(|id| what(id)).count();
        let over = |done: usize| self.status == "completed" || (total > 0 && done == total);
        let validated = |id: &str| answers[id]["validated"] == true;
        let done = count(&|id| rated(&ratings[id]));
        // How much was known, and under what it was not enough.
        let (evidence, complete, share, low) = if self.kind == "quiz" {
            let right = count(&|id| validated(id) && answers[id]["correct"] == true) as f64;
            ("scored-recall", over(count(&validated)), Some(right / total as f64), 0.6)
        } else if done > 0 {
            let (sure, unsure) = (count(&|id| ratings[id] == "known"), count(&|id| ratings[id] == "hard"));
            let share = (sure as f64 + unsure as f64 * 0.5) / total as f64;
            ("self-rated-recall", over(done), Some(share), 0.5)
        } else {
            let turned = names(&self.state["revealedItemIds"]);
            let seen = count(&|id| turned.iter().any(|known| known == id));
            ("exposure-only", over(seen), None, 0.0)
        };
        let band = match share.filter(|_| complete) {
            None => "unassessed",
            Some(share) if share < low => "needs-support",
            Some(share) if share < 0.8 => "developing",
            Some(_) => "secure",
        };
        json!({
            "status": if complete { "complete" } else { "in-progress" },
            "outcome": { "evidenceType": evidence, "band": band },
        })
    }
}

fn rated(rating: &Value) -> bool {
    matches!(rating.as_str(), Some("again" | "hard" | "known"))
}

fn known(ratings: &Map<String, Value>) -> usize {
    ratings.values().filter(|rating| json!(Rating::Known) == **rating).count()
}

fn object(value: &Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

/// The different names of a list.
fn names(value: &Value) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in value.as_array().into_iter().flatten().filter_map(Value::as_str) {
        if !names.iter().any(|known| known == name) {
            names.push(name.into());
        }
    }
    names
}

fn mix<T>(items: &mut [T]) {
    for last in (1..items.len()).rev() {
        items.swap(last, (chance() % (last as u64 + 1)) as usize);
    }
}

fn chance() -> u64 {
    // Without it, the order stays much the same.
    getrandom::u64().unwrap_or_default()
}
