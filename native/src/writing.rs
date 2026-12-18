//! Has an AI write what is learnt from: questions, cards, exercises, sheets and short courses. What
//! it writes is read here, and what cannot be used is asked for again, or refused.

pub mod essays;
pub mod items;
pub mod prompts;
pub mod subject;

use serde_json::{Value, json};

use crate::ai::wire::Stop;
use crate::ai::{Heard, Model, Reply, Request, Said, Task};
use crate::store::loose::length;
use crate::store::{content, learnt, tidied};
use crate::talk::Failure;
use crate::tutor::critic::{self, Held};
use items::About;
use prompts::Prompt;

/// How many times questions are asked for again when too few of them can be used.
const AGAIN: u64 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Quiz,
    Flashcards,
    Exercises,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Quiz => "quiz",
            Kind::Flashcards => "flashcards",
            Kind::Exercises => "exercises",
        }
    }

    pub fn named(name: &str) -> Option<Kind> {
        [Kind::Quiz, Kind::Flashcards, Kind::Exercises].into_iter().find(|kind| kind.name() == name)
    }
}

/// What it is written from.
#[derive(Debug, Clone, Copy, Default)]
pub struct Work<'w> {
    pub subject: &'w str,
    pub topic: &'w str,
    /// How to teach, and how to say it.
    pub teaching: &'w str,
    pub manner: &'w str,
    /// What was found in the courses, and how many passages that is.
    pub courses: &'w str,
    pub documents: usize,
}

impl Work<'_> {
    fn subject_or<'s>(&'s self, otherwise: &'s str) -> &'s str {
        if self.subject.is_empty() { otherwise } else { self.subject }
    }

    fn topic_or(&self) -> &str {
        if self.topic.is_empty() { "les notions principales" } else { self.topic }
    }
}

/// What was written, as it is kept.
#[derive(Debug, Clone, Default)]
pub struct Written {
    pub markdown: String,
    pub items: Vec<Value>,
    /// What is learnt from, when there are questions or cards.
    pub learning: Value,
    pub critique: Value,
    /// The AI's own answer: who wrote it, and how it was asked.
    pub reply: Reply,
}

/// Asks for so many questions, cards or exercises: what the plan says.
pub fn exercises(
    model: &Model,
    work: &Work,
    (plan, seen): (&Value, &[String]),
    stop: &Stop,
    at: &str,
) -> Result<Written, Failure> {
    let activity = &plan["activity"];
    let kind = activity["kind"].as_str().and_then(Kind::named).unwrap_or(Kind::Quiz);
    let count = activity["itemCount"].as_u64().unwrap_or(1) as usize;
    let difficulty = activity["difficulty"].as_str().unwrap_or("medium");
    let courses = prompts::shortened(work.courses);
    let work = &Work { courses: &courses, ..*work };
    let prompt = prompts::exercises(work, kind, difficulty, count, seen, plan);
    let asked = |prompt: &Prompt, count: usize, web: bool| {
        let each = match kind {
            Kind::Quiz => 320,
            Kind::Flashcards => 300,
            Kind::Exercises => 500,
        };
        let most = Some((count.clamp(1, 40) as u64 * each).clamp(1024, 4096));
        let system = prompts::with_rules(&prompt.system, true);
        let messages = vec![Said::by_student(&prompt.user)];
        model.ask(&Request { system, messages, temperature: 0.3, most, web, task: Task::Structured }, stop)
    };

    let mut reply = asked(&prompt, count, kind == Kind::Quiz && work.documents == 0)?;
    let first = length(&reply.text);
    let about = About { kind, subject: work.subject, topic: work.topic_or() };
    let mut found = items::read(&reply.text, about, count);
    let mut web = vec![json!(items::on_the_web(&reply.last))];
    let (mut again, exact) = (0, kind != Kind::Exercises);
    while exact && found.len() < count && again < AGAIN {
        again += 1;
        let missing = count - found.len();
        reply = asked(&prompts::missing(&prompt, work, kind, missing, &found), missing, false)?;
        web.push(json!(items::on_the_web(&reply.last)));
        found = items::joined(found, items::read(&reply.text, about, missing), kind, count);
    }
    if found.is_empty() || exact && found.len() != count {
        let text =
            "Le provider IA a généré un entraînement incomplet ou inexploitable. Relance la génération.";
        return Err(Failure {
            code: "AI_GENERATION_UNUSABLE".into(),
            status: 502,
            provider: reply.route["provider"].as_str().unwrap_or_default().into(),
            text: text.into(),
        });
    }
    let web = json!(items::sources(&web));
    if web[0].is_string() {
        for item in &mut found {
            item["sourceRefs"] = json!(items::sources([&item["sourceRefs"], &web]));
        }
    }
    let learning = learning(kind, &found).map_err(|trouble| Failure::from(Some(trouble)))?;
    let markdown = if learning.is_null() { items::written(&found) } else { learnt(&learning) };
    let markdown = tidied(&markdown);
    let critique = critic::structured(kind.name(), again, &reply.route, [first, length(&markdown)], at);
    Ok(Written { markdown, items: found, learning, critique, reply })
}

/// The questions or the cards, as they are kept.
fn learning(kind: Kind, items: &[Value]) -> crate::store::Kept<Value> {
    let items = match kind {
        Kind::Exercises => return Ok(Value::Null),
        Kind::Quiz => json!(items),
        Kind::Flashcards => {
            let card = |item: &Value| {
                json!({
                    "id": item["id"],
                    "front": item["question"],
                    "back": item["answer"],
                    "takeaway": item["explanation"],
                    "sourceRefs": item["sourceRefs"],
                })
            };
            items.iter().map(card).collect()
        }
    };
    content(&json!({ "kind": kind.name(), "items": items }))
}

/// A sheet to revise from, or a notion explained, heard as it is written.
pub fn told(
    model: &Model,
    prompt: &Prompt,
    held: Held,
    stop: &Stop,
    hear: &mut dyn FnMut(Heard),
) -> Result<Written, Failure> {
    let system = prompts::with_rules(&prompt.system, false);
    let messages = vec![Said::by_student(&prompt.user)];
    let request = Request { system, messages, temperature: 0.3, task: Task::Writing, ..Request::default() };
    let mut reply = model.tell(&request, stop, hear)?;
    // The rules above are not told again when it is put right.
    let asked = Request { system: prompt.system.clone(), ..request };
    let reviewed = critic::review(&reply, held, |request| model.ask(&request, stop), &asked)?;
    if reviewed.replaced {
        hear(Heard::Instead(&reviewed.text));
    }
    if let Some(mut again) = reviewed.again {
        let mut tried = reply.tried;
        tried.extend(std::mem::take(&mut again.tried));
        let mut seen = std::collections::HashSet::new();
        tried.retain(|name| seen.insert(name.clone()));
        reply = Reply { tried, ..again };
    }
    let (markdown, critique) = (tidied(&reviewed.text), reviewed.critique);
    Ok(Written { markdown, critique, reply, ..Written::default() })
}
