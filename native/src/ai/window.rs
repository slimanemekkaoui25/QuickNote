//! How much Ollama is told to keep in mind. It drops without a word what goes over, beginning with
//! what it was asked: each request says how much it needs.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};

use super::wire::{Stop, Wire};
use crate::store::loose;

const LEAST: u64 = 2_048;
const USUAL: u64 = 16_384;
pub const MOST: u64 = 32_768;
/// Few letters for each piece of a word, to be sure: French takes between three and a half and four.
const LETTERS: u64 = 3;
/// What each message costs besides its words.
const MESSAGE: u64 = 8;
/// What is left for the answer when nothing limits it, and to be safe.
const ANSWER: u64 = 2_048;
const SAFETY: u64 = 256;

/// For each model, where it is. Ollama loads it again when this changes: it only grows.
static OPENED: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);
/// What each model was made for, which only changes with it.
static BUILT: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);

fn within<T>(
    map: &Mutex<Option<HashMap<String, u64>>>,
    work: impl FnOnce(&mut HashMap<String, u64>) -> T,
) -> T {
    work(map.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_default())
}

fn name(base: &str, model: &str) -> String {
    format!("{}|{model}", base.trim_end_matches('/'))
}

pub fn opened(base: &str, model: &str, messages: &[Value], most: Option<u64>) -> u64 {
    let letters: usize =
        messages.iter().map(|message| loose::length(message["content"].as_str().unwrap_or_default())).sum();
    let asked = (letters as u64).div_ceil(LETTERS) + messages.len() as u64 * MESSAGE;
    let needed = asked + most.unwrap_or(ANSWER) + SAFETY;
    within(&OPENED, |opened| {
        let opened = opened.entry(name(base, model)).or_insert(USUAL);
        *opened = needed.max(LEAST).next_power_of_two().max(*opened).min(MOST);
        *opened
    })
}

/// How much of it an answer filled, as Ollama counts it. Nothing when one of the figures is missing:
/// a gauge never shows a guess.
pub fn filled(base: &str, model: &str, last: &Value, stop: &Stop) -> Option<Value> {
    let count = |of: &Value| of.as_u64().filter(|count| *count > 0);
    let used = count(&last["prompt_eval_count"])? + count(&last["eval_count"])?;
    let known = within(&BUILT, |built| built.get(&name(base, model)).copied());
    let built = known.or_else(|| {
        let wire = Wire { stop: stop.clone(), patience: Duration::from_secs(2) };
        let address = format!("{}/api/show", base.trim_end_matches('/'));
        let mut answer = wire.ask(&address, &[], Some(&json!({ "model": model }))).ok()?;
        if !answer.status().is_success() {
            return None;
        }
        let told: Value = answer.body_mut().with_config().limit(64 << 20).read_json().ok()?;
        let info = &told["model_info"];
        let family = info["general.architecture"].as_str()?;
        let built = count(&info[format!("{family}.context_length")])?;
        within(&BUILT, |all| all.insert(name(base, model), built));
        Some(built)
    })?;
    Some(json!({ "model": model, "usedTokens": used, "limitTokens": built.min(MOST) }))
}
