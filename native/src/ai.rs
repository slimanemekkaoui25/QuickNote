//! Speaks to the AI the student chose, from here: on this computer or through a secure connection.

pub mod access;
mod names;
pub mod protocol;
mod route;
pub mod window;
pub mod wire;

use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use ureq::http::Response;

use crate::api::{Provider, Secret};
use crate::store::loose;
use crate::talk::Failure;
use protocol::{Broken, Protocol, Told};
use route::Route;
use wire::{Fault, Stop, Wire};

/// How many times an answer cut short is gone on with.
const MORE: u32 = 12;
/// Asked in turn when Gemini's chosen model has too much to do.
const OTHERS: [&str; 2] = ["gemini-2.5-flash", "gemini-2.5-flash-lite"];
const PATIENCE: Duration = Duration::from_secs(90);
/// Ollama first loads the model, which takes a while on a small computer.
const LOADING: Duration = Duration::from_secs(300);
/// The longest answer read.
const LONGEST: u64 = 64 << 20;
const GO_ON: &str = "Continue exactement là où la réponse s'est arrêtée. Ne recommence pas et ne résume pas. \
                     Termine naturellement le contenu en français avec le même format.";

/// What the answer is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub enum Task {
    #[default]
    #[serde(rename = "conversation")]
    Conversation,
    #[serde(rename = "content-generation")]
    Writing,
    /// An answer a program reads.
    #[serde(rename = "structured-generation")]
    Structured,
}

/// One message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub by_ai: bool,
    pub text: String,
}

impl Said {
    pub fn by_student(text: impl Into<String>) -> Said {
        Said { by_ai: false, text: text.into() }
    }

    pub fn by_ai(text: impl Into<String>) -> Said {
        Said { by_ai: true, text: text.into() }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Request {
    /// What the AI is told about itself and about what it has.
    pub system: String,
    pub messages: Vec<Said>,
    /// How much it may surprise.
    pub temperature: f64,
    /// The longest answer, in pieces of words.
    pub most: Option<u64>,
    /// Whether it may look on the web, when it can.
    pub web: bool,
    pub task: Task,
}

/// A whole answer.
#[derive(Debug, Clone, Default)]
pub struct Reply {
    pub text: String,
    /// Who answered.
    pub model: String,
    /// Those that were asked, in turn.
    pub tried: Vec<String>,
    /// How it was asked, as it is kept with the answer.
    pub route: Value,
    pub ended: Vec<String>,
    /// How many times it was gone on with, and whether it is cut short all the same.
    pub continued: u32,
    pub cut: bool,
    pub usage: Value,
    /// The last thing the provider said.
    pub last: Value,
}

/// What comes of an answer being written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heard<'h> {
    More(&'h str),
    /// What was heard so far is of no use: this is the answer.
    Instead(&'h str),
}

/// An AI, and how it is reached.
#[derive(Debug, Clone)]
pub struct Model {
    pub provider: Provider,
    pub protocol: Protocol,
    pub name: String,
    /// Those asked when it has too much to do.
    pub others: Vec<String>,
    pub key: Secret,
    pub address: String,
    /// How long it may say nothing.
    pub patience: Duration,
}

impl Model {
    pub fn new(provider: Provider, name: &str, key: Secret, address: &str) -> Model {
        let host = wire::host(address);
        let protocol = match provider {
            Provider::Gemini => Protocol::Gemini,
            Provider::Ollama => Protocol::OllamaChat,
            Provider::OpenAi if host == "api.openai.com" => Protocol::Responses,
            Provider::OpenCode if host == "opencode.ai" && address.contains("/zen/v1") => {
                let name = name.to_lowercase();
                let begins = |with: &str| name.starts_with(with);
                if begins("gpt-") {
                    Protocol::Responses
                } else if begins("claude-") || begins("qwen") {
                    Protocol::Messages
                } else if begins("gemini-") {
                    Protocol::Gemini
                } else {
                    Protocol::ChatCompletions
                }
            }
            _ => Protocol::ChatCompletions,
        };
        Model {
            provider,
            protocol,
            name: name.into(),
            others: if provider == Provider::Gemini { OTHERS.map(String::from).into() } else { Vec::new() },
            key,
            address: address.trim_end_matches('/').into(),
            patience: if provider == Provider::Ollama { LOADING } else { PATIENCE },
        }
    }

    pub fn candidates(&self) -> Vec<String> {
        let mut names = vec![self.name.clone()];
        for other in &self.others {
            if !names.contains(other) {
                names.push(other.clone());
            }
        }
        names
    }

    /// Asks, and waits for the whole answer, gone on with for as long as it is cut short.
    pub fn ask(&self, request: &Request, stop: &Stop) -> Result<Reply, Failure> {
        self.whole(request, |request| self.ask_once(request, stop))
    }

    /// A word or two: not gone on with when it is cut short.
    pub fn briefly(&self, request: &Request, stop: &Stop) -> Result<Reply, Failure> {
        self.ask_once(request, stop)
    }

    /// The same, heard as it is written. An answer that breaks off is asked for again, whole.
    pub fn tell(
        &self,
        request: &Request,
        stop: &Stop,
        hear: &mut dyn FnMut(Heard),
    ) -> Result<Reply, Failure> {
        let mut begun = false;
        let told = self.whole(request, |request| {
            self.tell_once(request, stop, &mut |more| {
                begun = true;
                hear(Heard::More(more));
            })
        });
        match told {
            Err(_) if !stop() => {
                let reply = self.ask(request, stop)?;
                hear(if begun { Heard::Instead(&reply.text) } else { Heard::More(&reply.text) });
                Ok(reply)
            }
            told => told,
        }
    }

    fn whole(
        &self,
        request: &Request,
        mut once: impl FnMut(&Request) -> Result<Reply, Failure>,
    ) -> Result<Reply, Failure> {
        let mut whole = Reply::default();
        let mut next = request.clone();
        loop {
            let reply = once(&next)?;
            let text = join(&whole.text, &reply.text);
            let short = reply.ended.iter().any(|reason| shortened(reason));
            let (mut ended, mut tried) = (whole.ended, whole.tried);
            ended.extend(reply.ended);
            tried.extend(reply.tried.into_iter().filter(|name| !tried.contains(name)).collect::<Vec<_>>());
            let cut = short && whole.continued >= MORE;
            whole = Reply { text, ended, tried, continued: whole.continued, cut, ..reply };
            if !short || cut {
                return Ok(whole);
            }
            whole.continued += 1;
            next = Request { web: false, ..request.clone() };
            next.messages.extend([Said::by_ai(&whole.text), Said::by_student(GO_ON)]);
        }
    }

    fn ask_once(&self, request: &Request, stop: &Stop) -> Result<Reply, Failure> {
        let route = Route::new(self, request.task, request.web, false);
        self.in_turn(&route, &mut || false, |name, mut route| {
            let mut asked = self.read(name, request, route.web(), stop);
            if route.web() && asked.as_ref().is_err_and(web_refused) {
                route = route.without_web();
                asked = self.read(name, request, false, stop);
            }
            Ok((asked?, route))
        })
    }

    fn tell_once(
        &self,
        request: &Request,
        stop: &Stop,
        hear: &mut dyn FnMut(&str),
    ) -> Result<Reply, Failure> {
        let route = Route::new(self, request.task, request.web, true);
        let begun = std::cell::Cell::new(false);
        self.in_turn(&route, &mut || begun.get(), |name, route| {
            let (protocol, wire) = (self.protocol, self.wire(stop));
            let mut answer = self.send(&wire, name, request, route.web(), true)?;
            let from = answer.body_mut().with_config().limit(LONGEST).reader();
            let told = protocol.listen(std::io::BufReader::new(from), |more| {
                begun.set(true);
                hear(more);
            });
            let told = told.map_err(|(_, broken)| match broken {
                Broken::Line(error) => self.fault(wire.broken(error)),
                Broken::Unclear => {
                    let text = format!("{} a renvoyé un événement illisible.", self.label());
                    self.failure("AI_STREAM_INVALID".into(), 502, text)
                }
                Broken::Refused(said) => {
                    let usual = format!("{} a interrompu sa réponse.", self.label());
                    self.failure(self.code("STREAM_FAILED"), 502, if said.is_empty() { usual } else { said })
                }
            })?;
            Ok((self.said(told)?, route))
        })
    }

    /// Gemini has other models when the first one has too much to do, unless it already spoke.
    fn in_turn(
        &self,
        route: &Route,
        begun: &mut dyn FnMut() -> bool,
        mut ask: impl FnMut(&str, Route) -> Result<(Told, Route), Failure>,
    ) -> Result<Reply, Failure> {
        let mut tried = Vec::new();
        let names = match self.provider {
            Provider::Gemini => self.candidates(),
            _ => vec![self.name.clone()],
        };
        for name in &names {
            tried.push(name.clone());
            let route = if self.provider == Provider::Gemini { route.with(name) } else { route.clone() };
            match ask(name, route) {
                Ok((told, route)) => {
                    let ended = reasons(&told);
                    let Told { text, usage, last, .. } = told;
                    let (model, route) = (name.clone(), route.kept());
                    return Ok(Reply { text, model, tried, route, ended, usage, last, ..Reply::default() });
                }
                Err(failure) => {
                    let busy = [408, 409, 425, 429, 500, 502, 503, 504].contains(&failure.status);
                    if !busy || begun() || tried.len() == names.len() {
                        return Err(failure);
                    }
                }
            }
        }
        Err(self.fault(Fault::Unreached))
    }

    fn read(&self, name: &str, request: &Request, web: bool, stop: &Stop) -> Result<Told, Failure> {
        let wire = self.wire(stop);
        let mut answer = self.send(&wire, name, request, web, false)?;
        let text = text(&mut answer).map_err(|error| self.fault(wire.broken(error)))?;
        let answer = serde_json::from_str(&text).unwrap_or_default();
        self.said(self.protocol.read(answer))
    }

    /// Sends a request, and gives back what answers if it is a yes.
    fn send(
        &self,
        wire: &Wire,
        name: &str,
        request: &Request,
        web: bool,
        streaming: bool,
    ) -> Result<Response<ureq::Body>, Failure> {
        let protocol = self.protocol;
        let mut base = self.address.clone();
        if self.provider == Provider::OpenCode && protocol == Protocol::Gemini {
            base += "/models";
        }
        let headers = protocol.headers(&self.key.0);
        let headers: Vec<_> = headers.iter().map(|(name, value)| (*name, value.as_str())).collect();
        let body = protocol.body(&base, name, request, web, streaming);
        let answer = wire.ask(&protocol.address(&base, name, streaming), &headers, Some(&body));
        let mut answer = answer.map_err(|fault| self.fault(fault))?;
        if answer.status().is_success() {
            return Ok(answer);
        }
        let text = text(&mut answer).unwrap_or_default();
        let told: Value = serde_json::from_str(&text).unwrap_or_default();
        let said = [protocol::refusal(&told), text.trim().to_string()];
        let usual = format!("{} n'a pas pu répondre.", self.label());
        let said = said.into_iter().find(|said| !said.is_empty()).unwrap_or(usual);
        let mut details = told["error"]["details"].as_array().into_iter().flatten();
        let code = match details.any(|detail| detail["reason"] == "API_KEY_INVALID") {
            true => "API_KEY_INVALID",
            false => "REQUEST_FAILED",
        };
        Err(self.failure(self.code(code), answer.status().as_u16(), said))
    }

    fn wire(&self, stop: &Stop) -> Wire {
        Wire { stop: stop.clone(), patience: self.patience }
    }

    /// An answer that says something, or why it does not.
    fn said(&self, told: Told) -> Result<Told, Failure> {
        if told.text.trim().is_empty() {
            let text = format!("{} a répondu mais sans texte exploitable.", self.label());
            return Err(self.failure(self.code("EMPTY_RESPONSE"), 502, text));
        }
        Ok(told)
    }

    fn fault(&self, fault: Fault) -> Failure {
        let (code, status, text) = match fault {
            Fault::Stopped => {
                let text = "Requête IA annulée avant la réponse du fournisseur.";
                ("AI_REQUEST_ABORTED".into(), 499, text.into())
            }
            Fault::Late => {
                let wait = self.patience.as_secs();
                (
                    self.code("REQUEST_TIMEOUT"),
                    504,
                    format!("{} n'a rien dit pendant {wait} s.", self.label()),
                )
            }
            Fault::Unreached => {
                let text = format!(
                    "Impossible de joindre {}. Vérifie l'adresse, la connexion et que le service est démarré.",
                    self.label()
                );
                ("AI_PROVIDER_UNREACHABLE".into(), 502, text)
            }
        };
        self.failure(code, status, text)
    }

    fn failure(&self, code: String, status: u16, text: String) -> Failure {
        Failure { code, status, provider: name(self.provider), text }
    }

    fn code(&self, what: &str) -> String {
        format!("{}_{what}", name(self.provider).to_uppercase().replace('-', "_"))
    }

    pub fn label(&self) -> &'static str {
        match self.provider {
            Provider::Gemini => "Gemini",
            Provider::OpenAi => "OpenAI",
            Provider::OpenCode => "OpenCode",
            Provider::NvidiaNim => "NVIDIA NIM",
            Provider::Ollama => "Ollama",
        }
    }
}

/// As it is written in the settings.
pub fn name(provider: Provider) -> String {
    serde_json::to_value(provider).ok().and_then(|name| name.as_str().map(String::from)).unwrap_or_default()
}

fn text(answer: &mut Response<ureq::Body>) -> std::io::Result<String> {
    let bytes = answer.body_mut().with_config().limit(LONGEST).read_to_vec().map_err(ureq::Error::into_io)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Some providers refuse the whole request when they cannot look on the web.
fn web_refused(failure: &Failure) -> bool {
    static SAYS: LazyLock<Regex> = LazyLock::new(|| {
        let says = "(?i)web.?search|google.?search|grounding|built-in tool|unsupported tool|\
                    tool.+(?:unsupported|not supported|invalid)";
        Regex::new(says).expect("a known expression")
    });
    [400, 404, 422, 500, 502, 503].contains(&failure.status) && SAYS.is_match(&failure.text)
}

/// Why an answer ended, each reason once.
fn reasons(told: &Told) -> Vec<String> {
    let last = &told.last;
    let cut = (last["status"] == "incomplete")
        .then(|| last["incomplete_details"]["reason"].as_str().unwrap_or("incomplete").to_string());
    let of = |list: &Value, field: &str| -> Vec<String> {
        list.as_array().into_iter().flatten().map(|one| loose::text(&one[field])).collect()
    };
    let mut reasons: Vec<String> = Vec::new();
    let all = told.ended.iter().cloned().chain(cut);
    let all = all.chain([loose::text(&last["stop_reason"]), loose::text(&last["done_reason"])]);
    let all = all.chain(of(&last["choices"], "finish_reason")).chain(of(&last["candidates"], "finishReason"));
    for reason in all.map(|reason| reason.trim().to_string()) {
        if !reason.is_empty() && !reasons.contains(&reason) {
            reasons.push(reason);
        }
    }
    reasons
}

/// Whether that reason says there was more to write.
fn shortened(reason: &str) -> bool {
    let reason = reason.to_lowercase().replace([' ', '-'], "_");
    ["length", "max_tokens", "max_output_tokens", "max_new_tokens", "token_limit", "incomplete"]
        .contains(&reason.as_str())
}

/// Puts what goes on after what was cut, be it in the middle of a word.
fn join(first: &str, next: &str) -> String {
    let left = first.trim_end_matches(loose::space);
    let right = next.trim_start_matches(loose::space);
    if left.is_empty() || right.is_empty() {
        return format!("{left}{right}");
    }
    if right.len() < next.len() {
        return format!("{left}{next}");
    }
    let word = |c: char| c.is_ascii_alphanumeric() || ('À'..='ÿ').contains(&c);
    let opens = left.ends_with(|c| word(c) || "([{'\"*_".contains(c));
    let goes_on = right.starts_with(|c| word(c) || ")]}'\".,_*:-".contains(c));
    let closes = right.starts_with([')', ']', '}', '\'', '"', '.', ',', ';', ':', '!', '?']);
    if (opens && goes_on) || closes { format!("{left}{right}") } else { format!("{left}\n\n{right}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_goes_on_is_put_after_what_was_cut() {
        assert_eq!(join("", " Bonjour"), "Bonjour");
        assert_eq!(join("La cellu", "le vit"), "La cellule vit");
        assert_eq!(join("La cellule", " vit"), "La cellule vit");
        assert_eq!(join("Elle vit", ", puis meurt."), "Elle vit, puis meurt.");
        assert_eq!(join("Fin.", "Ensuite"), "Fin.\n\nEnsuite");
        assert_eq!(join("Fin. ", ""), "Fin.");
    }

    #[test]
    fn an_answer_cut_short_is_known() {
        let short = ["MAX_TOKENS", "max tokens", "length", "max-output-tokens"];
        assert!(short.iter().all(|reason| shortened(reason)));
        assert!(!shortened("stop") && !shortened("SAFETY"));
    }

    #[test]
    fn a_provider_without_the_web_is_asked_again_without_it() {
        let failure = |status, text: &str| Failure { status, text: text.into(), ..Failure::default() };
        assert!(web_refused(&failure(400, "Search Grounding is not supported.")));
        assert!(web_refused(&failure(400, "tool google is not supported here")));
        assert!(!web_refused(&failure(400, "bad key")) && !web_refused(&failure(429, "web search")));
    }
}
