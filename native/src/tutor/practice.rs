//! Which exercises help the most, from what is known of the student.

use serde_json::{Value, json};

use super::{Turn, known};
use crate::store::loose::{amount, clean, figure, held, list, named, once, round, text};
use crate::store::{Kept, number, refused};

/// What was asked for, when it was said.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Wish {
    pub kind: Option<String>,
    pub difficulty: Option<String>,
    pub count: Option<u32>,
    /// Only from what the documents say.
    pub grounded: bool,
}

const ANYTHING: &str = "les notions principales";

/// Whether that asks for exercises.
pub fn is(kind: &str) -> bool {
    matches!(kind, "practice.quiz" | "practice.flashcards" | "practice.exercise_set")
}

pub fn plan(asked: &Turn, intent: &str) -> Kept<Value> {
    let (usual, count) = match intent {
        "practice.flashcards" => ("flashcards", 5),
        "practice.exercise_set" => ("exercises", 4),
        _ => ("quiz", 6),
    };
    let kind = asked.practice.kind.as_deref().unwrap_or(usual);
    if !["quiz", "flashcards", "exercises"].contains(&kind) {
        return Err(refused("PRACTICE_KIND_UNKNOWN", "Unknown practice kind."));
    }
    let count = asked.practice.count.unwrap_or(count).clamp(1, 40);
    let hint = asked.intent["targetHint"].as_str().filter(|hint| !hint.is_empty());
    let topic = clean(&json!(hint.or(asked.topic)), 180);

    let (target, confusions) = target(asked.found);
    let level = text(&target["level"]);
    let strategy = match &level[..] {
        _ if !confusions.is_empty() => "remediation",
        "emerging" => "scaffold",
        "developing" => "reinforcement",
        "secure" => "extension",
        _ => "diagnostic",
    };
    let said = asked.practice.difficulty.as_deref();
    let said = said.filter(|said| ["easy", "medium", "hard"].contains(said));
    let difficulty = said.unwrap_or(match strategy {
        "remediation" | "scaffold" => "easy",
        "extension" => "hard",
        _ => "medium",
    });

    let sources = list(&asked.found["sourceRefs"]);
    let documents = once(sources.iter().map(|source| source["documentId"].clone()), 12, 180);
    let evidence = once(sources.iter().flat_map(|source| list(&source["evidenceIds"]).to_vec()), 20, 180);
    let subject = asked.subject.filter(|subject| !subject.is_empty());
    let subject = subject.map_or_else(|| text(&target["subject"]), String::from);
    let or_none = |value: &Value, most| held(&json!(clean(value, most)));
    let goal = json!({
        "subject": or_none(&json!(subject), 120),
        "topic": if topic.is_empty() { ANYTHING } else { &topic },
        "targetId": or_none(&target["targetId"], 180),
        "targetLabel": or_none(&target["label"], 180),
    });
    let activity = json!({ "kind": kind, "difficulty": difficulty, "itemCount": count });
    let evidence = json!({
        "policy": match documents.is_empty() {
            _ if asked.practice.grounded => "required",
            true => "general",
            false => "preferred",
        },
        "documentIds": documents,
        "evidenceIds": evidence,
    });
    let thousandths = |score: f64| number(round(score * 1000.0) / 1000.0);
    let signals = json!({
        "masteryLevel": if level.is_empty() { "unknown" } else { &level },
        "masteryScore": score(&target, "masteryScore").map(thousandths),
        "confidence": thousandths(score(&target, "confidence").unwrap_or_default()),
        "misconceptionIds": once(confusions.iter().map(|confusion| confusion["id"].clone()), 8, 180),
    });
    let id = named(
        "practice-plan",
        &json!({
            "goal": goal,
            "activity": activity,
            "strategy": strategy,
            "evidence": evidence,
            "learnerSignals": signals,
        }),
    );
    let why = match () {
        () if !confusions.is_empty() => "active-misconception".to_string(),
        () if !level.is_empty() => format!("{level}-mastery"),
        () => "no-learner-signal".into(),
    };
    Ok(json!({
        "schemaVersion": "practice-plan.v1",
        "id": id,
        "createdAt": asked.at,
        "origin": if said.is_some() { "explicit" } else { "mixed" },
        "goal": goal,
        "activity": activity,
        "strategy": strategy,
        "learnerSignals": signals,
        "evidence": evidence,
        "reasons": [
            "user-kind",
            if said.is_some() { "user-difficulty" } else { "adaptive-difficulty" },
            &why,
            if list(&evidence["documentIds"]).is_empty() { "no-local-evidence" } else { "local-evidence" },
        ],
    }))
}

/// Between 0 and 1, or nothing.
fn score(target: &Value, field: &str) -> Option<f64> {
    let said = Some(&target[field]).filter(|said| !said.is_null()).and_then(amount);
    said.filter(|score| (0.0..=1.0).contains(score))
}

/// The notion that needs it most, and the confusions seen there.
fn target(found: &Value) -> (Value, Vec<&Value>) {
    let (_, confusions) = known(found);
    let confusions: Vec<_> =
        confusions.into_iter().filter(|one| !text(&one["targetId"]).is_empty()).collect();
    let confused = |target: &Value| confusions.iter().any(|one| one["targetId"] == target["targetId"]);
    let rank = |target: &Value| match target["level"].as_str() {
        Some("emerging") => 0,
        Some("developing") => 2,
        Some("secure") => 3,
        _ => 1,
    };
    let mut targets: Vec<&Value> = list(&found["learnerModel"]["targets"]).iter().collect();
    targets.retain(|target| !target.is_null());
    targets.sort_by(|a, b| {
        let mastery = |target: &Value| score(target, "masteryScore").unwrap_or(0.5);
        let sure = |target: &Value| score(target, "confidence").unwrap_or_default();
        (!confused(a))
            .cmp(&!confused(b))
            .then(rank(a).cmp(&rank(b)))
            .then(mastery(a).total_cmp(&mastery(b)))
            .then(sure(b).total_cmp(&sure(a)))
    });
    if let Some(target) = targets.first() {
        let mine = confusions.iter().filter(|one| one["targetId"] == target["targetId"]).copied();
        return ((*target).clone(), mine.collect());
    }
    let nodes = list(&found["curriculumGraph"]["matchedNodes"]).iter();
    let mut concepts = nodes.filter(|node| {
        node["kind"] == "concept" && !text(&node["nodeId"]).is_empty() && !text(&node["label"]).is_empty()
    });
    let target = concepts.next().map(|node| {
        json!({ "targetId": node["nodeId"], "label": node["label"], "level": "unknown", "confidence": 0 })
    });
    (target.unwrap_or_default(), Vec::new())
}

/// How many were asked for, when it was read from what an AI or the window said.
pub fn counted(value: &Value, field: &str) -> Option<u32> {
    figure(value, field).map(|count| round(count).clamp(1.0, 40.0) as u32)
}
