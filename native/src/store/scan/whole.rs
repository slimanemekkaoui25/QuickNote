//! A whole document read by Gemini when asked to, from the documents or by the chat: what it reads
//! is set on the pages it says, as the server set it.

use std::collections::BTreeMap;
use std::sync::LazyLock;
use std::time::Duration;

use base64::Engine as _;
use regex::Regex;
use serde_json::{Value, json};

use super::summary;
use super::vision::{Gemini, Refusal};
use crate::ai::wire::Stop;
use crate::api::Document;
use crate::store::documents::unknown;
use crate::store::loose::{amount, cut, length, text, trim, truthy};
use crate::store::shape::{LONGEST, pages as shaped_pages};
use crate::store::{Kept, Store, now, refused};

const SYSTEM: &str = "Tu es un OCR pédagogique pour QuickNote.
Lis le document fourni et transcris uniquement le contenu utile pour un lycéen.
Garde les titres, numéros de page, exercices, consignes, corrections et formules.
N'invente aucun texte absent du document.
Si une zone est illisible, écris [illisible] au lieu de deviner.
Réponds en Markdown clair, sans introduction ni commentaire.";

/// Put between what was there and what Gemini read, when both are kept.
const SEPARATOR: &str = "\n\n--- Lecture Vision IA ---\n\n";
/// The largest file sent whole.
const LARGEST: u64 = 10 * 1024 * 1024;

/// A line that says which page follows.
static PAGE_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?mi)^[ \t*#`_]*={2,}[ \t]*page[ \t]+([0-9]{1,4})[ \t]*={2,}[ \t*`_]*$").expect("known")
});

/// How Gemini is to read a whole document.
pub struct Reading<'a> {
    /// Nothing when no key is given.
    pub gemini: Option<&'a Gemini>,
    /// The models asked, one after the other.
    pub models: Vec<String>,
    pub patience: Duration,
    /// Told not to read with Gemini.
    pub disabled: bool,
    pub stop: Stop,
}

/// How long Gemini is waited for when it reads a whole document, as the server waited.
pub fn patience(request: Option<String>, vision: Option<String>) -> Duration {
    let request =
        request.and_then(|ms| ms.trim().parse::<f64>().ok()).filter(|ms| ms.is_finite() && *ms > 0.0);
    let request = request.map_or(90_000.0, |ms| ms.round().clamp(1_000.0, 180_000.0));
    let vision = vision.and_then(|ms| ms.trim().parse::<f64>().ok()).filter(|ms| ms.is_finite() && *ms > 0.0);
    let ms = match vision {
        Some(ms) => request.max(ms.round().min(180_000.0)),
        None => request.max(90_000.0),
    };
    Duration::from_millis(ms as u64)
}

fn asked(document: &Value, pages: usize, prompt: &str) -> String {
    let field = |name: &str| text(&document[name]);
    let name = if field("name").is_empty() { "Document".to_string() } else { field("name") };
    let mut lines = vec![format!("Document: {name}")];
    if !field("subject").is_empty() {
        lines.push(format!("Matière: {}", field("subject")));
    }
    if !field("origin").is_empty() {
        lines.push(format!("Origine: {}", field("origin")));
    }
    if !prompt.is_empty() {
        lines.push(format!("Question ou zone demandée: {prompt}"));
    }
    if pages > 1 {
        lines.push(format!(
            "Le fichier a {pages} pages. Avant le contenu de chaque page, écris une ligne seule « === PAGE n === », où n est la position de la page dans le fichier (de 1 à {pages}), même si un autre numéro y est imprimé."
        ));
    }
    lines.push("Transcription:".into());
    lines.join("\n")
}

/// The text Gemini read on each page, or nothing when it did not say which page it was on.
fn by_page(said: &str, pages: usize) -> Option<BTreeMap<usize, String>> {
    if pages <= 1 {
        return Some(BTreeMap::from([(1, said.to_string())]));
    }
    let marks: Vec<regex::Captures<'_>> = PAGE_LINE.captures_iter(said).collect();
    let mut read: BTreeMap<usize, String> = BTreeMap::new();
    for (at, mark) in marks.iter().enumerate() {
        let whole = mark.get(0).expect("a match");
        let number: usize = mark[1].parse().unwrap_or_default();
        let end = marks.get(at + 1).map_or(said.len(), |next| next.get(0).expect("a match").start());
        let before = if at == 0 { trim(&said[..whole.start()]) } else { "" };
        let parts: Vec<&str> =
            [before, trim(&said[whole.end()..end])].into_iter().filter(|part| !part.is_empty()).collect();
        let body = parts.join("\n\n");
        if body.is_empty() || number < 1 || number > pages {
            continue;
        }
        let joined = match read.remove(&number) {
            Some(known) if !known.is_empty() => format!("{known}\n\n{body}"),
            _ => body,
        };
        read.insert(number, joined);
    }
    (!read.is_empty()).then_some(read)
}

/// What Gemini read takes the place of a shorter text, and is added after a longer or corrected one.
fn with_vision(page: Option<&Value>, number: usize, said: &str) -> Value {
    let read = super::candidate(
        &json!({
            "pageNumber": number,
            "text": said,
            "confidence": 0.92,
            "extractionMethod": "gemini-vision",
            "engine": "gemini-vision",
            "blocks": [],
        }),
        "gemini-vision",
    );
    let Some(page) = page.filter(|page| truthy(&page["text"])) else { return read };
    let (was, now) = (text(&page["text"]), text(&read["text"]));
    let blocks = page["blocks"].as_array().into_iter().flatten();
    let corrected = truthy(&page["manualTranscriptEdited"])
        || blocks.into_iter().any(|block| truthy(&block["userCorrected"]));
    if !corrected && length(&now) >= length(&was) {
        return read;
    }
    if was.contains(&now) {
        return page.clone();
    }
    let mut longer = page.clone();
    longer["text"] = json!(format!("{was}{SEPARATOR}{now}"));
    super::candidate(&longer, &text(&page["engine"]))
}

impl Store {
    /// Has Gemini read a whole document, from its file, and sets what it read on its pages.
    pub fn vision_read(&self, id: &str, prompt: &str, reading: &Reading<'_>) -> Kept<Document> {
        if reading.disabled {
            return Err(refused("VISION_DISABLED", "Vision OCR est désactivée."));
        }
        let Some(gemini) = reading.gemini.filter(|gemini| !gemini.key.trim().is_empty()) else {
            return Err(refused(
                "VISION_NOT_CONFIGURED",
                "Aucune clé Gemini n'est configurée pour Vision OCR.",
            ));
        };
        let found = self.document(id)?;
        let pages = shaped_pages(&found);
        let counted = amount(&found["pageCount"]).unwrap_or_default().max(1.0) as usize;
        let count = pages
            .iter()
            .filter_map(|page| amount(&page["pageNumber"]))
            .fold(counted, |most, n| most.max(n as usize));

        let missing = || refused("DOCUMENT_FILE_MISSING", "Fichier introuvable pour la lecture Vision.");
        let file = self.file(&text(&found["storedName"])).ok_or_else(missing)?;
        let size = std::fs::metadata(&file).map_err(|_| missing())?.len();
        if size > LARGEST {
            return Err(refused(
                "DOCUMENT_TOO_LARGE_FOR_VISION",
                "Document trop volumineux pour la lecture Vision IA directe. Relance d'abord l'OCR local ou découpe le fichier.",
            ));
        }
        let bytes = std::fs::read(&file).map_err(|_| missing())?;
        let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
        let mime = super::super::import::resolved_mime(&text(&found["name"]), &text(&found["mime"]));
        let user = asked(&found, count, prompt);
        let transcribed = gemini.transcribe(
            &reading.models,
            (SYSTEM, &user),
            (&mime, &data),
            reading.patience,
            &reading.stop,
        );
        let transcribed = transcribed.map_err(|refusal| match refusal {
            None => refused(super::CANCELLED, "La lecture a été annulée."),
            Some(Refusal { code, message, .. }) => refused(&code, &message),
        })?;

        self.writing(|| {
            let previous = self.document(id).map_err(|_| unknown())?;
            let had = text(&previous["extractedText"]);
            let read = match by_page(&transcribed.text, count) {
                Some(read) => read,
                None if had.is_empty() => BTreeMap::from([(1, transcribed.text.clone())]),
                None => {
                    return Err(refused(
                        "GEMINI_VISION_PAGES_MISSING",
                        "L'IA n'a pas séparé les pages du document. Ton texte n'a pas été modifié, tu peux relancer l'analyse.",
                    ));
                }
            };
            let mut pages: Vec<Value> = shaped_pages(&previous);
            for (number, said) in &read {
                let at = pages.iter().position(|page| amount(&page["pageNumber"]) == Some(*number as f64));
                let page = with_vision(at.map(|at| &pages[at]), *number, said);
                match at {
                    Some(at) => pages[at] = page,
                    None => pages.push(page),
                }
            }
            let number = |page: &Value| amount(&page["pageNumber"]).unwrap_or_default();
            pages.sort_by(|a, b| number(a).partial_cmp(&number(b)).unwrap_or(std::cmp::Ordering::Equal));
            let read_text = read.values().cloned().collect::<Vec<_>>().join("\n\n");
            let texts: Vec<String> = pages.iter().map(|page| text(&page["text"])).filter(|said| !said.is_empty()).collect();
            let pages_text = texts.join("\n\n");
            let merged =
                if length(&pages_text) >= length(&had) { pages_text } else { format!("{had}{SEPARATOR}{read_text}") };
            let method = text(&previous["extractionMethod"]);
            let method =
                if !method.is_empty() && method != "none" { format!("{method}+gemini-vision") } else { "gemini-vision".into() };
            let meta = &previous["ocrMeta"];
            let mut attempted: Vec<String> =
                meta["attemptedEngines"].as_array().into_iter().flatten().map(text).collect();
            attempted.push("gemini-vision".into());
            let duration = amount(&meta["durationMs"]).filter(|ms| *ms != 0.0).unwrap_or_default();
            let numbers: Vec<u64> = read.keys().map(|number| *number as u64).collect();
            let summary =
                summary(&pages, &attempted, duration.round().max(0.0) as u64, count as f64, 0.0, false, &numbers, None);
            let mut reads: Vec<Value> = previous["visionReads"].as_array().cloned().unwrap_or_default();
            reads.drain(..reads.len().saturating_sub(4));
            reads.push(json!({
                "readAt": now(),
                "prompt": cut(prompt, 500),
                "model": transcribed.model,
                "textLength": length(&read_text),
            }));
            let mut document = previous;
            document["extractedText"] = json!(cut(&merged, LONGEST));
            document["extractionMethod"] = json!(method);
            document["pages"] = json!(pages);
            document["pageCount"] = json!(count);
            document["chunks"] = json!([]);
            document["ocrQuality"] = Value::Null;
            document["extractionStatus"] = json!("processing");
            document["ocrMeta"] = summary;
            document["visionReads"] = json!(reads);
            self.hold(document)
        })?;
        self.brief(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_gemini_read_is_set_on_the_pages_it_names() {
        let said = "Titre\n=== PAGE 1 ===\nUn\n** === Page 2 === **\nDeux\n=== PAGE 9 ===\nHors du fichier";
        let read = by_page(said, 2).unwrap();
        assert_eq!(read[&1], "Titre\n\nUn");
        assert_eq!(read[&2], "Deux");
        assert_eq!(read.len(), 2);
        assert!(by_page("Rien de dit sur les pages", 2).is_none());
        assert_eq!(by_page("Seule", 1).unwrap()[&1], "Seule");
    }

    #[test]
    fn gemini_is_waited_for_as_the_server_waited() {
        assert_eq!(patience(None, None), Duration::from_secs(90));
        assert_eq!(patience(Some("30000".into()), Some("120000".into())), Duration::from_secs(120));
        assert_eq!(patience(Some("150000".into()), None), Duration::from_secs(150));
        assert_eq!(patience(None, Some("999999".into())), Duration::from_secs(180));
    }
}
