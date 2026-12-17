//! What a message asks for, and how it is best answered: decided here, from what is known of the
//! student, before any AI is asked. The plans are kept with the answers, as the server writes them.

pub mod critic;
pub mod intent;
mod manner;
mod policy;
pub mod practice;

use serde_json::{Value, json};

use crate::store::Kept;
use crate::store::loose::{clean, either, figure, held, list, named, truthy};

pub use manner::directive as manner_told;
pub use policy::directive as policy_told;

/// What is known when an answer is being planned.
#[derive(Debug, Clone)]
pub struct Turn<'t> {
    pub message: &'t str,
    pub intent: &'t Value,
    pub subject: Option<&'t str>,
    pub topic: Option<&'t str>,
    /// What was found in the courses and in what is known of the student.
    pub found: &'t Value,
    pub profile: &'t Value,
    /// The messages before this one.
    pub history: &'t [Value],
    /// What was asked of the exercises, when it was said.
    pub practice: practice::Wish,
    pub at: &'t str,
}

/// What to do, then how to say it.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub turn: Value,
    pub manner: Value,
}

impl Plan {
    /// The exercises to write, when there are any.
    pub fn practice(&self) -> &Value {
        &self.turn["practicePlan"]
    }
}

pub fn plan(asked: &Turn) -> Kept<Plan> {
    let turn = turn(asked)?;
    let manner = manner::plan(asked, &turn["pedagogy"]);
    Ok(Plan { turn, manner })
}

fn turn(asked: &Turn) -> Kept<Value> {
    let intent = asked.intent;
    let (kind, unclear) =
        (intent["kind"].as_str().unwrap_or_default(), intent["requiresClarification"] == true);
    let (action, handler, mode, streams) = match kind {
        _ if unclear => ("clarify", "requestClarification", "free", false),
        "explanation" => ("respond", "sendChatMessage", "explain", true),
        "conversation" | "feedback.correction" | "feedback.technical_issue" => {
            ("respond", "sendChatMessage", "free", true)
        }
        _ if practice::is(kind) => ("generate", "generateExercises", "structured-practice", false),
        "artifact.revision_sheet" => ("generate", "generateRevisionSheet", "revise", true),
        "artifact.mini_course" => ("generate", "generateExplanation", "mini-course", true),
        _ => ("generate", "sendChatMessage", "free", true),
    };
    let practice = if practice::is(kind) && !unclear { practice::plan(asked, kind)? } else { Value::Null };
    let pedagogy = policy::of(intent, asked.found, &practice);

    let found = asked.found;
    let count = figure(&found["evidence"], "itemCount").or_else(|| figure(found, "selectedPassages"));
    let status = clean(&found["learnerModel"]["status"], 40);
    let context = json!({
        "evidencePacketId": held(&json!(clean(&found["evidence"]["packetId"], 180))),
        "evidenceCount": count.unwrap_or_default().round().clamp(0.0, 100.0) as u64,
        "generalKnowledgeFallback": truthy(&found["generalKnowledgeFallback"]),
        "learnerStatus": if status.is_empty() { "unavailable" } else { &status },
    });
    let question = match kind {
        "practice.quiz" => "Sur quelle notion veux-tu que je prépare ce QCM ?",
        "practice.flashcards" => "Sur quelle notion veux-tu créer ces flashcards ?",
        "artifact.revision_sheet" => "Sur quel chapitre veux-tu préparer cette fiche ?",
        "artifact.mini_course" => "Quel concept veux-tu travailler dans ce mini-cours ?",
        _ => "Quel sujet précis veux-tu travailler ?",
    };
    let clarification = match unclear {
        true => json!({ "message": question, "missing": ["learning-target"] }),
        false => Value::Null,
    };
    let execution = json!({ "handler": handler, "mode": mode, "stream": streams, "persist": true });
    let id = named(
        "tutor-turn",
        &json!({
            "intentKind": kind,
            "action": action,
            "execution": execution,
            "pedagogy": pedagogy,
            "practicePlanId": held(&practice["id"]),
            "context": context,
            "clarification": clarification,
        }),
    );
    Ok(json!({
        "schemaVersion": "tutor-turn-plan.v1",
        "id": id,
        "createdAt": asked.at,
        "intentDecision": intent,
        "action": action,
        "execution": execution,
        "pedagogy": pedagogy,
        "practicePlan": practice,
        "context": context,
        "clarification": clarification,
    }))
}

/// How well the first of the notions asked about is known, and the confusions seen there.
fn known(found: &Value) -> (String, Vec<&Value>) {
    let level = clean(&either(&found["learnerModel"]["targets"][0], &["level"]), 40);
    let confusions = list(&found["learnerModel"]["misconceptions"]).iter();
    let active = confusions.filter(|confusion| confusion["status"] == "active").collect();
    (if level.is_empty() { "unknown".into() } else { level }, active)
}
