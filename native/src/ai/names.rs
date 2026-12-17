//! The models a provider has, and whether the chosen one answers.

use std::cmp::Ordering;
use std::iter::Peekable;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::protocol::{Protocol, refusal};
use super::wire::{Fault, Stop, Wire};
use super::{Model, Request, Said};
use crate::api::{Provider, Reached};
use crate::store::loose;
use crate::talk::Failure;

const PATIENCE: Duration = Duration::from_secs(30);
/// The longest wait of someone who only wants to know whether it works.
const TRIAL: Duration = Duration::from_secs(15);
/// Gemini gives its models a thousand at a time.
const PAGES: usize = 20;

impl Model {
    /// The models that can be chosen there, in order.
    pub fn names(&self, stop: &Stop) -> Result<Vec<String>, Failure> {
        let base = self.address.as_str();
        let mut names = Vec::new();
        match self.provider {
            Provider::Gemini => {
                let mut page = String::new();
                for _ in 0..PAGES {
                    let next = if page.is_empty() {
                        page
                    } else {
                        format!("&pageToken={}", crate::api::escape(&page))
                    };
                    let told = self.told(&format!("{base}?pageSize=1000{next}"), stop)?;
                    // The others listen, draw or compare.
                    let talks = |model: &&Value| {
                        let ways = model["supportedGenerationMethods"].as_array();
                        ways.is_some_and(|ways| ways.iter().any(|way| way == "generateContent"))
                    };
                    let models = told["models"].as_array().into_iter().flatten();
                    names.extend(models.filter(talks).map(|model| loose::text(&model["name"])));
                    page = loose::text(&told["nextPageToken"]);
                    if page.is_empty() {
                        break;
                    }
                }
            }
            Provider::Ollama => {
                let base = base.strip_suffix("/api").unwrap_or(base);
                let told = self.told(&format!("{base}/api/tags"), stop)?;
                let models = told["models"].as_array().into_iter().flatten();
                names.extend(models.map(|model| loose::text(&loose::either(model, &["name", "model"]))));
            }
            _ => {
                let told = self.told(&format!("{base}/models"), stop)?;
                let models = told["data"].as_array().or(told["models"].as_array()).into_iter().flatten();
                names.extend(models.map(|model| match model.as_str() {
                    Some(name) => name.into(),
                    None => loose::text(&loose::either(model, &["id", "name", "model"])),
                }));
            }
        }
        let clean = |name: String| name.trim().trim_start_matches("models/").to_string();
        let mut names: Vec<_> = names.into_iter().map(clean).filter(|name| !name.is_empty()).collect();
        names.sort_by(|a, b| before(a, b).then_with(|| a.cmp(b)));
        names.dedup();
        Ok(names)
    }

    fn told(&self, address: &str, stop: &Stop) -> Result<Value, Failure> {
        let headers = match self.provider {
            Provider::Gemini => Protocol::Gemini.headers(&self.key.0),
            Provider::Ollama => Vec::new(),
            _ => Protocol::ChatCompletions.headers(&self.key.0),
        };
        let mut headers: Vec<_> = headers.iter().map(|(name, value)| (*name, value.as_str())).collect();
        headers.push(("Accept", "application/json"));
        let wire = Wire { stop: stop.clone(), patience: PATIENCE };
        let mut answer = wire.ask(address, &headers, None).map_err(|fault| match fault {
            Fault::Late => {
                let text = format!("{} met trop de temps à donner ses modèles.", self.label());
                self.failure("AI_MODELS_SCAN_TIMEOUT".into(), 504, text)
            }
            fault => self.fault(fault),
        })?;
        let text = super::text(&mut answer).map_err(|error| self.fault(wire.broken(error)))?;
        let told: Option<Value> = serde_json::from_str(&text).ok();
        if !answer.status().is_success() {
            let said = told.map(|told| refusal(&told)).filter(|said| !said.is_empty());
            let usual = || format!("{} a refusé de donner ses modèles.", self.label());
            let text = said.unwrap_or_else(usual);
            return Err(self.failure("AI_MODELS_SCAN_FAILED".into(), answer.status().as_u16(), text));
        }
        told.ok_or_else(|| {
            let text = format!("{} a renvoyé une réponse illisible.", self.label());
            self.failure("AI_MODELS_INVALID_RESPONSE".into(), 502, text)
        })
    }

    /// Has it say one word.
    pub fn greet(&self, stop: &Stop) -> Result<Reached, Failure> {
        let model = Model { patience: TRIAL, ..self.clone() };
        let begun = Instant::now();
        let reply = model.ask(
            &Request {
                system: "Tu vérifies uniquement la disponibilité technique du provider QuickNote.".into(),
                messages: vec![Said::by_student("Réponds exactement par OK.")],
                most: Some(16),
                ..Request::default()
            },
            stop,
        )?;
        let spent = begun.elapsed().as_millis();
        Ok(Reached { model: reply.model, latency_ms: u64::try_from(spent).unwrap_or(u64::MAX) })
    }
}

/// As a person sorts them: `gpt-4` before `gpt-10`, whatever the capitals.
fn before(a: &str, b: &str) -> Ordering {
    let number = |letters: &mut Peekable<std::str::Chars>| {
        let mut digits = String::new();
        while let Some(digit) = letters.next_if(char::is_ascii_digit) {
            digits.push(digit);
        }
        let digits = digits.trim_start_matches('0').to_string();
        (digits.len(), digits)
    };
    // What parts words, then figures, then letters.
    let rank = |c: char| match "_-,;:!?.'\"()[]{}@*/\\&#%".find(c) {
        Some(place) => (0, place as u32),
        None => (1 + u32::from(c.is_alphabetic()), c as u32),
    };
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        let order = match (a.peek(), b.peek()) {
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                number(&mut a).cmp(&number(&mut b))
            }
            (Some(_), Some(_)) => a.next().map(rank).cmp(&b.next().map(rank)),
            (x, y) => return x.is_some().cmp(&y.is_some()),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}
