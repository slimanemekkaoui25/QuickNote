//! Questions written outside the chat: the next batch of a marathon, and the quiz or the cards made
//! from one course, as the server writes them.

use serde_json::{Value, json};

use super::{instant, stopped, sure};
use crate::ai::Model;
use crate::ai::wire::Stop;
use crate::search::evidence::{as_documents, validated};
use crate::search::meaning::Meaning;
use crate::search::{self, Asked, Control};
use crate::store::loose::{list, pattern, text, trim};
use crate::store::{Course, Made, Piece, Store, content, learnt};
use crate::talk::Failure;
use crate::tutor::{self, Turn, intent, manner_told, policy_told};
use crate::writing::{self, Work, Written, essays, subject};

/// What a marathon asks for, as the server reads it.
struct Marathon {
    kind: String,
    subject: String,
    topic: String,
    difficulty: Option<String>,
    batch: u64,
    seen: Vec<String>,
}

const BATCH: u32 = 3;

fn refused(code: &str, status: u16, said: &str) -> Failure {
    Failure { code: code.into(), status, text: said.into(), ..Failure::default() }
}

/// Spaces folded, 120 characters at most.
fn short(value: &Value, otherwise: &str) -> String {
    let said = text(value).split_whitespace().collect::<Vec<_>>().join(" ");
    let said: String = said.chars().take(120).collect();
    if said.is_empty() { otherwise.into() } else { said }
}

fn marathon(asked: &Value) -> Result<Marathon, Failure> {
    let kind = trim(&text(&asked["kind"])).to_lowercase();
    let kind = if kind.is_empty() { "quiz".to_string() } else { kind };
    if !["quiz", "flashcards"].contains(&kind.as_str()) {
        return Err(refused("MARATHON_KIND_INVALID", 400, "Type de Marathon invalide."));
    }
    let difficulty = asked["difficulty"].as_str().filter(|said| ["easy", "medium", "hard"].contains(said));
    let batch = match &asked["batchIndex"] {
        Value::Number(number) => number.as_f64().map(|said| said.trunc()),
        Value::String(said) => trim(said).parse::<f64>().ok().map(f64::trunc),
        _ => None,
    };
    let batch = batch.filter(|said| *said != 0.0 && said.is_finite()).unwrap_or(1.0).clamp(1.0, 500.0) as u64;
    let seen: Vec<String> = list(&asked["seenPrompts"]).iter().map(|said| short(said, "")).collect();
    let seen: Vec<String> = seen.into_iter().filter(|said| !said.is_empty()).collect();
    Ok(Marathon {
        kind,
        subject: short(&asked["subject"], "Matière générale"),
        topic: short(&asked["topic"], "les notions principales"),
        difficulty: difficulty.map(String::from),
        batch,
        seen: seen[seen.len().saturating_sub(50)..].to_vec(),
    })
}

/// Names the questions after the batch, so that none has the name of another.
fn numbered(mut content: Value, kind: &str, batch: u64) -> Value {
    for (at, item) in content["items"].as_array_mut().into_iter().flatten().enumerate() {
        if kind == "quiz" {
            let id = format!("marathon:quiz:{batch}:{}", at + 1);
            let right = item["correctChoiceId"].clone();
            let mut named = None;
            for (choice_at, choice) in item["choices"].as_array_mut().into_iter().flatten().enumerate() {
                let choice_id = format!("{id}:choice:{}", choice_at + 1);
                if named.is_none() && choice["id"] == right {
                    named = Some(choice_id.clone());
                }
                choice["id"] = json!(choice_id);
            }
            let first = item["choices"][0]["id"].as_str().map(String::from);
            item["correctChoiceId"] = match named.or(first) {
                Some(id) => json!(id),
                None => right,
            };
            item["id"] = json!(id);
        } else {
            item["id"] = json!(format!("marathon:flashcard:{batch}:{}", at + 1));
        }
    }
    content
}

/// The next batch of a marathon: three questions or cards on what is asked, from the courses.
pub fn batch(
    store: &Store,
    model: &Model,
    meaning: &mut Meaning,
    stop: &Stop,
    asked: &Value,
) -> Result<Value, Failure> {
    let wish = marathon(asked)?;
    let chat = sure(store.chat())?;
    let shown = crate::store::history(&chat);
    let messages = list(&shown["messages"]).to_vec();
    let control = Control::read(&shown["contextControl"]);
    let profile = sure(store.profile())?;
    let catalog = sure(store.courses())?;
    let message = format!("{} {}", wish.kind, wish.topic);
    let looked = Asked {
        message: &message,
        query: &wish.topic,
        subject: Some(&wish.subject),
        control: &control,
        history: &messages,
        profile: &profile,
    };
    let found = sure(search::find(store, meaning, &catalog, &looked))?;
    let said = format!("{} sur {}", wish.kind, wish.topic);
    let intent = sure(intent::chosen(&wish.kind))?;
    let at = instant();
    let turn = Turn {
        message: &said,
        intent: &intent,
        subject: Some(&wish.subject),
        topic: Some(&wish.topic),
        found: &found.summary,
        profile: &profile,
        history: &messages,
        practice: tutor::practice::Wish {
            kind: Some(wish.kind.clone()),
            difficulty: wish.difficulty.clone(),
            count: Some(BATCH),
            grounded: false,
        },
        at: &at,
    };
    let plan = sure(tutor::plan(&turn))?;
    let (teaching, manner) = (policy_told(&plan.turn["pedagogy"]), manner_told(&plan.manner));
    let work = Work {
        subject: &wish.subject,
        topic: &wish.topic,
        teaching: &teaching,
        manner: &manner,
        courses: &found.whole,
        documents: as_documents(&found.packet).len(),
    };
    let practice = plan.practice();
    let written = writing::exercises(model, &work, (practice, &wish.seen), stop, &at)?;
    if written.learning.is_null() {
        let said = "Le lot Marathon généré est inexploitable.";
        return Err(refused("MARATHON_BATCH_UNUSABLE", 502, said));
    }
    let content = numbered(written.learning, &wish.kind, wish.batch);
    let hint = match wish.batch {
        1 => "Marathon prépare la suite automatiquement à partir de la 2e question.".to_string(),
        batch => format!("Lot {batch} prêt. Continue sans t'arrêter."),
    };
    Ok(json!({
        "ok": true,
        "kind": wish.kind,
        "subject": wish.subject,
        "topic": wish.topic,
        "difficulty": practice["activity"]["difficulty"],
        "batchIndex": wish.batch,
        "batchSize": BATCH,
        "practicePlan": practice,
        "items": content["items"],
        "content": content,
        "hint": hint,
    }))
}

/// Written questions on a course, from all of it and not only what was found for its name.
fn essays_on(model: &Model, course: &Course, work: &Work, stop: &Stop) -> Result<Written, Failure> {
    fn part(piece: &Piece) -> essays::Part<'_> {
        essays::Part { page: piece.page, text: &piece.text }
    }
    let mut parts: Vec<essays::Part> = course.pieces.iter().map(part).collect();
    if parts.is_empty() {
        parts.push(essays::Part { page: None, text: &course.text });
    }
    let items = essays::questions(model, (work.topic, work.subject, work.manner), &parts, stop)?;
    let learning = sure(content(&json!({ "kind": "written", "items": items })))?;
    Ok(Written { markdown: learnt(&learning), items, learning, ..Written::default() })
}

/// Questions or cards made from one course, kept with the others: the document kept, as the courses
/// show it.
pub fn derive(
    store: &Store,
    model: &Model,
    stop: &Stop,
    document: &str,
    asked: &Value,
) -> Result<Value, Failure> {
    let format = trim(&text(&asked["format"])).to_lowercase();
    if !["quiz", "flashcards", "written"].contains(&format.as_str()) {
        return Err(refused("INVALID_DERIVATIVE_FORMAT", 400, "Format de génération invalide."));
    }
    let count = match asked["count"].as_f64().filter(|count| count.is_finite()) {
        Some(count) => count.round().clamp(3.0, 20.0) as u32,
        None if format == "flashcards" => 8,
        None => 4,
    };
    // As the server finds it first: one whose file is gone is not found either.
    sure(store.brief(document))?;
    let catalog = sure(store.courses())?;
    let Some(course) = catalog.iter().find(|course| course.id == document) else {
        let said = "Le cours n'est pas disponible pour la génération.";
        return Err(refused("DOCUMENT_SOURCE_UNAVAILABLE", 409, said));
    };
    let opened = sure(store.opened(std::slice::from_ref(course), |_| true))?;
    let Some(course) = opened.into_iter().next() else {
        let said = "Le cours n'est pas disponible pour la génération.";
        return Err(refused("DOCUMENT_SOURCE_UNAVAILABLE", 409, said));
    };
    if trim(&course.text).is_empty() {
        return Err(refused(
            "DOCUMENT_CONTENT_REQUIRED",
            409,
            "Ce cours ne contient aucun texte exploitable.",
        ));
    }
    let profile = sure(store.profile())?;
    let topic = pattern!(r"(?i)\.[a-z0-9]+$").replace(&course.name, "").into_owned();
    let known = course.subject.clone().filter(|subject| !subject.is_empty());
    let subject = known.clone().unwrap_or_else(|| "Révision".into());
    let control = Control::read(&json!({ "pinnedDocumentIds": [course.id], "excludedDocumentIds": [] }));
    let message = format!("{format} {topic}");
    let looked = Asked {
        message: &message,
        query: &topic,
        subject: Some(&subject),
        control: &control,
        history: &[],
        profile: &profile,
    };
    let found = sure(search::by_words(store, std::slice::from_ref(&course), &looked))?;
    let said = format!("{format} sur {topic}");
    // Written questions are planned as those of a quiz: what to work on, and how to say it.
    let asked_for = if format == "written" { "quiz" } else { &format };
    let intent = sure(intent::chosen(asked_for))?;
    let at = instant();
    let planned = known.clone().unwrap_or_else(|| "Revision".into());
    let turn = Turn {
        message: &said,
        intent: &intent,
        subject: Some(&planned),
        topic: Some(&topic),
        found: &found.summary,
        profile: &profile,
        history: &[],
        practice: tutor::practice::Wish {
            kind: Some(asked_for.to_string()),
            difficulty: None,
            count: Some(count),
            grounded: true,
        },
        at: &at,
    };
    let plan = sure(tutor::plan(&turn))?;
    let practice = plan.practice();
    if list(&practice["evidence"]["documentIds"]).is_empty() {
        let said = "Aucun passage fiable n'a ete retrouve dans ce cours pour creer le support.";
        return Err(refused("DOCUMENT_EVIDENCE_UNAVAILABLE", 409, said));
    }
    let (teaching, manner) = (policy_told(&plan.turn["pedagogy"]), manner_told(&plan.manner));
    let work = Work {
        subject: &subject,
        topic: &topic,
        teaching: &teaching,
        manner: &manner,
        courses: &found.whole,
        documents: as_documents(&found.packet).len(),
    };
    let written = match format.as_str() {
        "written" => essays_on(model, &course, &work, stop)?,
        _ => writing::exercises(model, &work, (practice, &[]), stop, &at)?,
    };

    let mut proposed: Vec<Value> = list(&found.packet["sourceRefs"]).to_vec();
    proposed.extend(written.items.iter().flat_map(|item| list(&item["sourceRefs"]).to_vec()));
    let sources = validated(&proposed, &found.packet, true).into_iter().map(|source| match source {
        Value::String(label) => json!({ "label": label, "sourceType": "web" }),
        source if source["sourceType"] == "web" => source,
        source => json!({
            "documentId": source["documentId"],
            "documentName": source["documentName"],
            "label": source["sourceRef"],
            "pageNumber": source["pageNumber"],
            "evidenceIds": source["evidenceIds"],
        }),
    });
    let sources: Vec<Value> = sources.collect();
    let subjects: Vec<String> = list(&profile["education"]["subjects"])
        .iter()
        .map(text)
        .filter(|subject| !subject.is_empty())
        .collect();
    let content = if written.learning.is_null() { "" } else { written.markdown.as_str() };
    let support = subject::of((known.as_deref(), &[&course.name]), (&topic, content), &subjects, model, stop);
    if stop() {
        return Err(stopped("Génération annulée avant la sauvegarde."));
    }
    let name = match trim(&topic) {
        "" => "Cours".to_string(),
        named => named.to_string(),
    };
    let called = match format.as_str() {
        "flashcards" => "Flashcards",
        "written" => "Questions écrites",
        _ => "QCM",
    };
    let title = format!("{called} - {name}");
    let made = Made {
        kind: &format,
        title: &title,
        markdown: &written.markdown,
        sources,
        tags: &["Généré depuis un cours"],
        subject: support.as_deref(),
        source: None,
        learning: &written.learning,
    };
    let (_, kept) = sure(store.keep_made(&made))?;
    Ok(kept)
}
