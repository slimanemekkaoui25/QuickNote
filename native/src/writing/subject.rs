//! Which of the student's own subjects a support belongs to: a support without one cannot count in
//! the review reminders.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::prompts;
use crate::ai::wire::Stop;
use crate::ai::{Model, Request, Said};
use crate::store::{named, plain};

/// All that asking the AI may take: the support is already written.
const PATIENCE: Duration = Duration::from_secs(20);

/// The one that is known, or named in these texts, or else the one the AI finds for what was written.
/// Not finding any is not a failure.
pub fn of(
    (known, texts): (Option<&str>, &[&str]),
    (topic, content): (&str, &str),
    subjects: &[String],
    model: &Model,
    stop: &Stop,
) -> Option<String> {
    if let Some(known) = known.filter(|known| !known.is_empty()) {
        return Some(known.into());
    }
    if let Some(named) = texts.iter().find_map(|text| named_in(text, subjects)) {
        return Some(named);
    }
    if content.is_empty() || subjects.is_empty() {
        return None;
    }
    let (end, stop) = (Instant::now() + PATIENCE, stop.clone());
    let stop: Stop = Arc::new(move || stop() || Instant::now() > end);
    let asked = prompts::subject(topic, content, subjects);
    let messages = vec![Said::by_student(asked.user)];
    let request = Request { system: asked.system, messages, ..Request::default() };
    let model = Model { patience: model.patience.min(PATIENCE), ..model.clone() };
    answered(&model.briefly(&request, &stop).ok()?.text, subjects)
}

fn words(said: &str) -> Vec<String> {
    let plain = plain(said);
    let words = plain.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty());
    words.map(String::from).collect()
}

/// « un QCM de maths » names Mathématiques.
fn named_in(said: &str, subjects: &[String]) -> Option<String> {
    if let Some(subject) = subjects.iter().find(|subject| named(said, subject)) {
        return Some(subject.clone());
    }
    let said = words(said);
    let said: Vec<&str> = said.iter().map(|word| if word == "maths" { "math" } else { word }).collect();
    let begins = |subject: &&String| {
        let first = words(subject).into_iter().next().unwrap_or_default();
        said.iter().any(|word| *word == first || word.len() >= 4 && first.starts_with(word))
    };
    subjects.iter().find(begins).cloned()
}

/// The one subject the AI named, whatever it said around it. Two of them decide nothing.
fn answered(said: &str, subjects: &[String]) -> Option<String> {
    // Some weigh several subjects aloud before they answer.
    let said = said.rsplit("</think>").next().unwrap_or_default();
    let all = words(said);
    if let Some(subject) = subjects.iter().find(|subject| !all.is_empty() && words(subject) == all) {
        return Some(subject.clone());
    }
    let mut found = subjects.iter().filter(|subject| named(said, subject));
    found.next().filter(|_| found.next().is_none()).cloned()
}
