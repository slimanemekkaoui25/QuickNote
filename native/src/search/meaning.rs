//! The passages that mean what is asked, in whatever words: a small AI on this computer turns the
//! request into figures, which are compared with those of each passage.

use std::time::Duration;

use serde_json::{Value, json};

use super::Control;
use super::evidence::Passage;
use crate::ai::wire::{Stop, Wire};
use crate::store::loose::{amount, clean, fixed, list, pattern, text, trim};
use crate::store::{Filed, Kept, Store, among, number, plain, words};

/// The small AI that does it.
const MODEL: &str = "all-minilm";
const PATIENCE: Duration = Duration::from_secs(45);
/// From what likeness a passage counts, and from what one when it also says the words.
const ALIKE: f64 = 0.22;
const NEARLY: f64 = 0.18;
/// The most passages, and the most of one document.
const MOST: usize = 14;
const OF_ONE: usize = 3;
/// Words that name no notion.
const NOISE: &str = " continue reprends encore pareil dessus qcm quiz quizz flashcard flashcards fiche resume \
    revision reviser exercice exercices question questions interro ";

/// Where that AI is, and what it last said: a request is often looked for twice.
pub struct Meaning {
    address: String,
    stop: Stop,
    last: Option<(String, Result<Vec<f32>, String>)>,
}

/// What was found.
pub struct Found {
    /// Whether that AI answered.
    pub on: bool,
    pub passages: Vec<Passage>,
    pub trust: Option<&'static str>,
    pub warnings: Vec<String>,
    /// How it was done, for whoever wants to check.
    pub details: Value,
}

struct Hit {
    filed: Filed,
    score: f64,
    lexical: f64,
    last: f64,
    worded: bool,
    reasons: Vec<String>,
}

impl Meaning {
    /// At the address of Ollama.
    pub fn new(address: &str, stop: &Stop) -> Meaning {
        Meaning { address: address.trim_end_matches('/').into(), stop: stop.clone(), last: None }
    }

    /// Among these documents, or among all of them when there is none.
    pub fn find(&mut self, store: &Store, query: &str, control: &Control, within: &[String]) -> Kept<Found> {
        let asked = match &self.last {
            Some((known, figures)) if known == query => figures.clone(),
            _ => {
                let figures = self.figures(query);
                self.last = Some((query.into(), figures.clone()));
                figures
            }
        };
        let details = |mode: &str, hits: &[Hit], warnings: &[String]| {
            let only = |ids: &[String]| ids.iter().map(|id| json!({ "documentId": id })).collect::<Vec<_>>();
            json!({
                "query": trim(&clean(&json!(query), 800)),
                "retrievalMode": mode,
                "rankedChunks": hits.iter().map(Hit::shown).collect::<Vec<_>>(),
                "excludedDocuments": only(&control.excluded),
                "pinnedDocuments": only(&control.pinned),
                "warnings": warnings,
            })
        };
        let asked = match asked {
            Ok(asked) => asked,
            Err(trouble) => {
                let usual = "RAG vectoriel indisponible: QuickNote utilise le retrieval lexical local.";
                return Ok(Found {
                    on: false,
                    passages: Vec::new(),
                    trust: None,
                    warnings: vec![usual.into()],
                    details: details("lexical-fallback", &[], &[trouble]),
                });
            }
        };

        let terms: Vec<String> =
            words(query).into_iter().filter(|term| term.len() >= 3 && !among(NOISE, term)).collect();
        let plain = line(query);
        let mut hits = Vec::new();
        store.filed(MODEL, |filed| {
            let wanted = !control.excluded.contains(&filed.document)
                && (control.pinned.is_empty() || control.pinned.contains(&filed.document))
                && (within.is_empty() || within.contains(&filed.document));
            if wanted && !filed.vector.is_empty() && filed.vector.len() == asked.len() {
                hits.extend(hit(filed, &asked, &plain, &terms, control));
            }
        })?;
        hits.sort_by(|a, b| b.last.total_cmp(&a.last).then(a.filed.rank.cmp(&b.filed.rank)));
        // What the student brought in comes before what was written from it.
        if hits.iter().any(|hit| !hit.by_ai()) {
            hits.retain(|hit| !hit.by_ai());
        }
        let hits = varied(joined(hits));
        let trust = match hits.first() {
            None => "none",
            Some(best) if best.score >= 0.34 && best.worded => "high",
            Some(best) if best.score >= ALIKE => "medium",
            Some(_) => "low",
        };
        let (mode, nothing) = match hits.is_empty() {
            true => ("general-fallback", vec!["Aucun chunk vectoriel local fiable.".to_string()]),
            false => ("vector", Vec::new()),
        };
        Ok(Found {
            on: true,
            trust: Some(trust),
            warnings: Vec::new(),
            details: details(mode, &hits, &nothing),
            passages: hits.iter().map(Hit::passage).collect(),
        })
    }

    /// The request as figures, of length 1 all together.
    fn figures(&self, query: &str) -> Result<Vec<f32>, String> {
        let query = trim(query);
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let found = match self.ask("/api/embed", json!({ "model": MODEL, "input": [query] }))? {
            Some(told) => {
                let first = list(&told["embeddings"]).first().cloned();
                first.or_else(|| Some(told["embedding"].clone()).filter(Value::is_array))
            }
            // The first versions of Ollama only knew that one.
            None => {
                let told = self.ask("/api/embeddings", json!({ "model": MODEL, "prompt": query }))?;
                told.map(|told| told["embedding"].clone())
            }
        };
        let found = found.ok_or("Réponse Ollama /api/embed invalide.")?;
        let figures: Vec<f64> = list(&found).iter().filter_map(amount).collect();
        if figures.is_empty() {
            return Err("Embeddings Ollama invalides ou dimensions incohérentes.".into());
        }
        let long = figures.iter().map(|figure| figure * figure).sum::<f64>().sqrt();
        Ok(figures.iter().map(|figure| if long == 0.0 { 0.0 } else { (figure / long) as f32 }).collect())
    }

    /// None when Ollama does not know that way of asking, nor that model.
    fn ask(&self, path: &str, body: Value) -> Result<Option<Value>, String> {
        let wire = Wire { stop: self.stop.clone(), patience: PATIENCE };
        let unreached = |_| "Ollama embeddings indisponible.".to_string();
        let mut answer = wire.ask(&format!("{}{path}", self.address), &[], Some(&body)).map_err(unreached)?;
        let status = answer.status().as_u16();
        let told: Value = answer.body_mut().with_config().limit(8 << 20).read_json().unwrap_or_default();
        match status {
            200..=299 => Ok(Some(told)),
            404 if path == "/api/embed" => Ok(None),
            _ => {
                let said = text(&told["error"]);
                let usual = || format!("Ollama a refusé la requête embeddings ({status}).");
                Err(if said.is_empty() { usual() } else { said })
            }
        }
    }
}

/// On one line, without capitals nor accents.
fn line(said: &str) -> String {
    plain(&clean(&json!(said), usize::MAX))
}

/// How near a passage is of what is asked, if it is.
fn hit(filed: Filed, asked: &[f32], query: &str, terms: &[String], control: &Control) -> Option<Hit> {
    let score: f64 = filed.vector.iter().zip(asked).map(|(a, b)| f64::from(*a) * f64::from(*b)).sum();
    let count = |said: &str| {
        let said = line(said);
        terms.iter().filter(|term| said.contains(*term)).count()
    };
    let said = count(&filed.text);
    if score < NEARLY || score < ALIKE && said == 0 {
        return None;
    }
    let mut last = score;
    let mut reasons = vec![format!("score vectoriel {:.2}", fixed(score, 2))];
    let mut more = |amount: f64, reason: &str| {
        last += amount;
        reasons.push(reason.into());
    };
    if control.pinned.contains(&filed.document) {
        more(0.18, "source priorisee");
    }
    if said > 0 {
        more((0.02 + said as f64 * 0.01).min(0.06), "coherence lexicale");
    }
    // These are added up first, as they were by the server: the last figure of a sum depends on it.
    let (mut boost, mut why) = (0.0, Vec::new());
    let titles = count(&format!("{} {}", text(&filed.about["sectionTitle"]), text(&filed.about["chapter"])));
    if titles > 0 {
        boost += (0.015 + titles as f64 * 0.01).min(0.04);
        why.push("titre de section pertinent");
    }
    let block = filed.about["blockType"].as_str().unwrap_or_default();
    let asks = match block {
        "definition" => pattern!(r"\b(definition|definis|c'est quoi|qu'est-ce que|notion)\b").is_match(query),
        "formula" => {
            pattern!(r"\b(formule|equation|calcul|fonction|derivee|integrale|math)\b").is_match(query)
        }
        "list" => pattern!(r"\b(liste|etapes|raisons|points|resume)\b").is_match(query),
        _ => false,
    };
    if asks {
        boost += if block == "list" { 0.02 } else { 0.035 };
        why.push(match block {
            "definition" => "definition ciblee",
            "formula" => "formule pertinente",
            _ => "liste structuree",
        });
    }
    if boost > 0.0 {
        last += boost;
        reasons.extend(why.iter().map(|why| why.to_string()));
    }
    last += ((filed.priority - 1) as f64 * 0.01).clamp(0.0, 0.03);
    let lexical = (said as f64 / terms.len().max(1) as f64).min(1.0);
    Some(Hit { filed, score, lexical, last, worded: said > 0, reasons })
}

/// Those that follow one another on a page make only one.
fn joined(mut hits: Vec<Hit>) -> Vec<Hit> {
    let page = |hit: &Hit| amount(&hit.filed.about["pageNumber"]).unwrap_or_default();
    hits.sort_by(|a, b| {
        (a.filed.document.cmp(&b.filed.document))
            .then(page(a).total_cmp(&page(b)))
            .then(a.filed.rank.cmp(&b.filed.rank))
    });
    let mut whole: Vec<Hit> = Vec::new();
    for hit in hits {
        let follows = |before: &&mut Hit| {
            before.filed.document == hit.filed.document
                && page(before) == page(&hit)
                && (hit.filed.rank - before.filed.rank).abs() <= 1
        };
        let Some(before) = whole.last_mut().filter(follows) else {
            whole.push(hit);
            continue;
        };
        let (start, end) = (trim(&before.filed.text), trim(&hit.filed.text));
        before.filed.text = match () {
            () if start.is_empty() => end.into(),
            () if end.is_empty() || start.contains(end) => start.into(),
            () => format!("{start}\n\n{end}"),
        };
        before.last = before.last.max(hit.last);
        before.score = before.score.max(hit.score);
        before.worded |= hit.worded;
        for reason in hit.reasons {
            if !before.reasons.contains(&reason) {
                before.reasons.push(reason);
            }
        }
    }
    whole.sort_by(|a, b| b.last.total_cmp(&a.last).then(a.filed.rank.cmp(&b.filed.rank)));
    whole
}

/// Not too many of the same document.
fn varied(hits: Vec<Hit>) -> Vec<Hit> {
    let mut kept: Vec<Hit> = Vec::new();
    for hit in hits {
        let same = kept.iter().filter(|known| known.filed.document == hit.filed.document).count();
        if kept.len() < MOST && (same < OF_ONE || kept.len() < OF_ONE) {
            kept.push(hit);
        }
    }
    kept
}

impl Hit {
    fn by_ai(&self) -> bool {
        self.filed.about["sourceType"] == "ai"
    }

    fn said(&self, field: &str) -> Option<String> {
        Some(text(&self.filed.about[field])).filter(|said| !said.is_empty())
    }

    fn name(&self) -> String {
        self.said("documentName").unwrap_or("Document".into())
    }

    fn page(&self) -> Option<u32> {
        amount(&self.filed.about["pageNumber"]).map(|page| page as u32).filter(|page| *page > 0)
    }

    fn section(&self) -> Option<String> {
        self.said("sectionTitle").or_else(|| self.said("chapter"))
    }

    fn passage(&self) -> Passage {
        Passage {
            document: self.filed.document.clone(),
            name: self.name(),
            source: self.name(),
            subject: self.said("subject"),
            by_ai: self.by_ai() || self.filed.about["source"] == "ai",
            origin: self.said("origin"),
            quality: None,
            kind: self.said("kind").or(Some("text".into())),
            page: self.page(),
            chunk: Some(self.filed.id.clone()),
            section: self.section(),
            block: self.said("blockType"),
            text: self.filed.text.clone(),
            vector: Some(self.score),
            lexical: Some(self.lexical),
            rank: None,
            reasons: self.reasons.clone(),
        }
    }

    fn shown(&self) -> Value {
        json!({
            "chunkId": self.filed.id,
            "documentId": self.filed.document,
            "documentName": self.name(),
            "pageNumber": self.page(),
            "sectionTitle": self.section(),
            "blockType": self.said("blockType"),
            "snippet": trim(&clean(&json!(self.filed.text), 220)),
            "vectorScore": number(fixed(self.score, 4)),
            "lexicalScore": number(fixed(self.lexical, 4)),
            "finalScore": number(fixed(self.last, 4)),
            "reasons": self.reasons[..self.reasons.len().min(5)],
        })
    }
}
