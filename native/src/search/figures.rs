//! The figures of the passages of a course, asked of the small AI of Ollama on this computer as the
//! server asks for them: it first makes sure Ollama has that AI, and has it fetched when it has not.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::ai::wire::{Fault, Stop, Wire};
use crate::store::indexing::Unfigured;
use crate::store::loose::{amount, text, trim, truthy};

/// The small AI that does it, as the server names it.
pub const MODEL: &str = "all-minilm";
const PATIENCE: Duration = Duration::from_secs(45);
/// Fetching that AI is longer.
const FETCHING: Duration = Duration::from_secs(120);
/// How long Ollama is believed to still have that AI once it said so.
const BELIEVED: Duration = Duration::from_secs(10 * 60);

/// Nothing answers where Ollama should be: most computers do without it.
pub const UNREACHED: &str = "RAG_EMBEDDING_FETCH_FAILED";
/// What is said of it then.
pub const WITHOUT: &str = "Ollama ne répond pas. Le Chat cherche quand même dans ce document, par mots-clés.";

/// Where and when Ollama last said it had that AI.
static CHECKED: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Default::default);

/// Where Ollama is, which small AI it uses and whether it may fetch it, as the server reads them:
/// what the tests or this computer say first, then Paramètres.
#[derive(Debug, Clone, PartialEq)]
pub struct Setup {
    pub address: String,
    pub model: String,
    pub fetch: bool,
}

impl Setup {
    /// `saved` is the address of Ollama in Paramètres; `told` reads a setting of this computer.
    pub fn read(saved: &str, told: impl Fn(&str) -> Option<String>) -> Setup {
        let told =
            |name: &str| told(name).map(|said| said.trim().to_string()).filter(|said| !said.is_empty());
        let address = told("OLLAMA_EMBEDDING_BASE_URL")
            .or_else(|| Some(saved.trim().to_string()).filter(|said| !said.is_empty()))
            .unwrap_or_else(|| "http://localhost:11434".into());
        let model = told("OLLAMA_EMBEDDING_MODEL")
            .or_else(|| told("OLLAMA_EMBED_MODEL"))
            .unwrap_or_else(|| MODEL.into());
        let fetch = told("OLLAMA_EMBEDDING_AUTO_PULL").is_none_or(|said| said.to_lowercase() != "false");
        Setup { address, model, fetch }
    }
}

pub struct Ollama {
    address: String,
    model: String,
    fetch: bool,
    stop: Stop,
}

fn failed(code: &str, said: &str) -> Unfigured {
    Unfigured { code: code.into(), text: said.into() }
}

impl Ollama {
    /// The usual small AI, fetched when Ollama does not have it.
    pub fn new(address: &str, stop: &Stop) -> Ollama {
        let setup = Setup { address: address.into(), model: MODEL.into(), fetch: true };
        Ollama::with(&setup, stop)
    }

    pub fn with(setup: &Setup, stop: &Stop) -> Ollama {
        Ollama {
            address: setup.address.trim_end_matches('/').into(),
            model: setup.model.clone(),
            fetch: setup.fetch,
            stop: stop.clone(),
        }
    }

    /// What Ollama answers, or why it does not. `None` asks with GET.
    fn ask(&self, path: &str, body: Option<&Value>, patience: Duration) -> Result<(u16, Value), Fault> {
        let wire = Wire { stop: self.stop.clone(), patience };
        let mut answer = wire.ask(&format!("{}{path}", self.address), &[], body)?;
        let status = answer.status().as_u16();
        let told = answer.body_mut().with_config().limit(64 << 20).read_json().unwrap_or(Value::Null);
        Ok((status, told))
    }

    /// As the server sends a body: a refusal says why.
    fn send(&self, path: &str, body: &Value, patience: Duration) -> Result<Value, Unfigured> {
        let (status, told) = self.ask(path, Some(body), patience).map_err(|fault| match fault {
            Fault::Late => failed("RAG_EMBEDDING_TIMEOUT", "Ollama a mis trop de temps à répondre."),
            Fault::Stopped => failed("RAG_EMBEDDING_STOPPED", "La préparation a été arrêtée."),
            Fault::Unreached => failed(UNREACHED, WITHOUT),
        })?;
        if !(200..300).contains(&status) {
            let said = text(&told["error"]);
            let said = if said.is_empty() {
                format!("Ollama a refusé la requête embeddings ({status}).")
            } else {
                said
            };
            let code =
                if status == 404 { "RAG_EMBEDDING_ENDPOINT_NOT_FOUND" } else { "RAG_EMBEDDING_HTTP_ERROR" };
            return Err(failed(code, &said));
        }
        Ok(told)
    }

    /// Makes sure Ollama has that AI. When Ollama does not say what it has, it is tried anyway.
    fn ensure(&self) -> Result<(), Unfigured> {
        let place = format!("{}|{}", self.address, self.model);
        let known = CHECKED.lock().map(|checked| checked.get(&place).copied()).unwrap_or_default();
        if known.is_some_and(|at| at.elapsed() < BELIEVED) {
            return Ok(());
        }
        let models = match self.ask("/api/tags", None, PATIENCE) {
            Ok((200..=299, told)) if !told.is_null() => {
                Some(told["models"].as_array().cloned().unwrap_or_default())
            }
            _ => None,
        };
        let Some(models) = models else { return Ok(()) };
        let has = models.iter().any(|model| {
            let name = if truthy(&model["name"]) { &model["name"] } else { &model["model"] };
            let name = trim(&text(name)).to_string();
            name == self.model || name == format!("{}:latest", self.model)
        });
        if !has && !self.fetch {
            let said = format!("Le modèle d'embedding Ollama \"{}\" est absent.", self.model);
            return Err(failed("RAG_EMBEDDING_MODEL_MISSING", &said));
        }
        if !has {
            self.send("/api/pull", &json!({ "name": self.model, "stream": false }), FETCHING)?;
        }
        if let Ok(mut checked) = CHECKED.lock() {
            checked.insert(place, Instant::now());
        }
        Ok(())
    }

    /// The figures of each of these texts, all of the same length.
    pub fn figures(&self, texts: &[String]) -> Result<Vec<Vec<f64>>, Unfigured> {
        let texts: Vec<&str> = texts.iter().map(|said| trim(said)).filter(|said| !said.is_empty()).collect();
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        self.ensure()?;
        let found = match self.send("/api/embed", &json!({ "model": self.model, "input": texts }), PATIENCE) {
            Ok(told) => {
                let found = match (&told["embeddings"], &told["embedding"]) {
                    (Value::Array(all), _) => Some(all.clone()),
                    (_, Value::Array(_)) => Some(vec![told["embedding"].clone()]),
                    _ => None,
                };
                found.filter(|found| found.len() == texts.len()).ok_or_else(|| {
                    failed("RAG_EMBEDDING_INVALID_RESPONSE", "Réponse Ollama /api/embed invalide.")
                })?
            }
            // The first versions of Ollama only knew this way, one text at a time.
            Err(refused) if refused.code == "RAG_EMBEDDING_ENDPOINT_NOT_FOUND" => {
                let mut found = Vec::new();
                for said in &texts {
                    let told = self.send(
                        "/api/embeddings",
                        &json!({ "model": self.model, "prompt": said }),
                        PATIENCE,
                    )?;
                    if !told["embedding"].is_array() {
                        return Err(failed(
                            "RAG_EMBEDDING_INVALID_RESPONSE",
                            "Réponse Ollama /api/embeddings invalide.",
                        ));
                    }
                    found.push(told["embedding"].clone());
                }
                found
            }
            Err(refused) => return Err(refused),
        };
        let length = found.first().and_then(Value::as_array).map_or(0, Vec::len);
        if length == 0 || found.iter().any(|each| each.as_array().is_none_or(|each| each.len() != length)) {
            return Err(failed(
                "RAG_EMBEDDING_DIMENSION_INVALID",
                "Embeddings Ollama invalides ou dimensions incohérentes.",
            ));
        }
        let figure = |value: &Value| amount(value).unwrap_or(f64::NAN);
        Ok(found
            .iter()
            .map(|each| each.as_array().map_or_else(Vec::new, |each| each.iter().map(figure).collect()))
            .collect())
    }
}
