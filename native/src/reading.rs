//! A document read whole, and what is asked of the server that takes a while: to read a file, to
//! make questions of a course.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::api::{Document, Kind, Trouble};

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Page {
    pub page_number: u32,
    pub text: String,
}

/// What a course rests on.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Citation {
    pub label: Option<String>,
    pub document_id: Option<String>,
    pub document_name: Option<String>,
    pub page_number: Option<u32>,
    pub url: Option<String>,
    /// It is one of the student's documents, and still there.
    pub available: bool,
}

impl Citation {
    pub fn name(&self) -> String {
        let named = [&self.document_name, &self.label];
        let name = named.into_iter().flatten().find(|name| !name.trim().is_empty());
        let mut name = name.map_or("Source", String::as_str);
        // The address has its own place.
        if let Some(at) = name.find("http") {
            name = name[..at].trim_end_matches([' ', '-', '–', '—', ':', '|', '(']);
        }
        let name = if name.is_empty() { "Source" } else { crate::deck::display_name(name) };
        match self.page_number {
            Some(page) => format!("{name}, page {page}"),
            None => name.into(),
        }
    }

    /// The page of the web it leads to: its own, or else a search of its name.
    pub fn address(&self) -> Option<String> {
        if let Some(url) = &self.url {
            return Some(url.clone());
        }
        let name = self.name();
        let known = !self.available && name != "Source";
        known.then(|| format!("https://www.google.com/search?q={}", crate::api::escape(&name)))
    }
}

/// A document with its text.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Reading {
    #[serde(flatten)]
    pub document: Document,
    pub mime: Option<String>,
    pub extracted_text: String,
    pub citations: Vec<Citation>,
    /// Each change to the text counts one more: what is written over an older one is refused.
    pub content_version: u64,
    pub version_count: usize,
    pub rag_chunk_count: Option<usize>,
    pub rag_last_error: Option<String>,
    /// Why the questions of a deck cannot be played.
    pub learning_warning: Option<String>,
    /// The text page by page and how each was turned, for a file.
    #[serde(skip)]
    pub sheets: Vec<Sheet>,
}

/// A page of a file: what is read on it, and how it is.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sheet {
    pub page: Page,
    /// How far it was turned to be read, in degrees.
    pub turned: i32,
}

impl Reading {
    /// Whether it was written here, by the student or by QuickNote, rather than brought in.
    pub fn written(&self) -> bool {
        self.document.written()
    }

    /// Whether its pages can be shown as they are.
    pub fn pictured(&self) -> bool {
        let mime = self.mime.as_deref().unwrap_or_default();
        !self.written() && (mime == "application/pdf" || mime.starts_with("image/"))
    }
}

/// What a course said at a moment.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Version {
    pub id: String,
    pub version: u64,
    pub reason: String,
    pub current: bool,
    pub created_at: String,
    pub character_count: usize,
    pub markdown: String,
}

/// What the server does on its own time, and says how far it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Work {
    /// Brings a file in. One at a time, in the order they were given.
    Import(PathBuf),
    /// Takes up what failed, under the number the server gave it.
    Again(String),
    /// What was already going on.
    Follow(String),
    /// Makes questions or cards of a document.
    Derive(String, Kind),
    /// Reads the file again from the start.
    Reextract(String),
    /// Has the AI read the file itself, its drawings too.
    Vision(String),
    /// Prepares a document again for the search of the chat.
    Reindex(String),
}

/// How far it is, in the server's words.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Progress {
    pub message: Option<String>,
    pub document_name: Option<String>,
    pub current_page: Option<u32>,
    pub total_pages: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stage {
    /// The server has it, under this number.
    Going(String, Progress),
    /// What came of it, and what the server goes on with by itself.
    Done {
        document: Option<Document>,
        next: Option<String>,
    },
    /// Under its number, when it can be taken up again.
    Failed(Option<String>, Trouble),
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Job {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    /// « pending », « running », « succeeded », « failed » or « cancelled ».
    pub status: String,
    pub progress: Option<Progress>,
    pub result: Option<Value>,
    pub error_code: Option<String>,
    pub error: Option<String>,
}

impl Job {
    pub fn active(&self) -> bool {
        matches!(self.status.as_str(), "pending" | "running")
    }

    pub fn stage(self) -> Stage {
        match self.status.as_str() {
            "pending" | "running" => Stage::Going(self.id, self.progress.unwrap_or_default()),
            "succeeded" => {
                let result = self.result.unwrap_or_default();
                let document = Document::deserialize(&result["document"]).ok();
                let next = result["rag"]["job"]["id"].as_str().map(String::from);
                Stage::Done { document, next }
            }
            "cancelled" => Stage::Cancelled,
            _ => {
                let text = self.error.filter(|text| !text.is_empty());
                let text = text.unwrap_or_else(|| "Le traitement a échoué.".into());
                Stage::Failed(Some(self.id), Trouble { code: self.error_code.unwrap_or_default(), text })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_source_says_where_it_leads() {
        let read = |value| serde_json::from_value::<Citation>(value).unwrap();
        let local = read(json!({ "documentName": "Manuel.pdf", "pageNumber": 12, "available": true }));
        assert_eq!((local.name().as_str(), local.address()), ("Manuel, page 12", None));
        let web = read(json!({
            "documentName": "Wikipédia : https://fr.wikipedia.org/wiki/Bastille",
            "url": "https://fr.wikipedia.org/wiki/Bastille", "available": false,
        }));
        assert_eq!(web.name(), "Wikipédia");
        assert_eq!(web.address().as_deref(), Some("https://fr.wikipedia.org/wiki/Bastille"));
        let lost = read(json!({ "label": "Manuel d'histoire", "available": false, "url": null }));
        assert_eq!(lost.address().as_deref(), Some("https://www.google.com/search?q=Manuel%20d%27histoire"));
        assert_eq!(read(json!({})).address(), None);
    }

    #[test]
    fn a_job_says_what_came_of_it() {
        let stage = |value| serde_json::from_value::<Job>(value).unwrap().stage();
        let going = stage(json!({ "id": "j", "status": "running", "progress": null, "result": null }));
        assert_eq!(going, Stage::Going("j".into(), Progress::default()));
        let done = stage(json!({
            "id": "j", "status": "succeeded",
            "result": { "document": { "id": "d", "name": "Cours.pdf" }, "rag": { "job": { "id": "r" } } },
        }));
        let Stage::Done { document, next } = done else { panic!("{done:?}") };
        assert_eq!((document.unwrap().id.as_str(), next.as_deref()), ("d", Some("r")));
        let failed = stage(json!({ "id": "j", "status": "failed", "errorCode": "X", "error": "Illisible." }));
        let trouble = Trouble { code: "X".into(), text: "Illisible.".into() };
        assert_eq!(failed, Stage::Failed(Some("j".into()), trouble));
        assert_eq!(stage(json!({ "id": "j", "status": "cancelled" })), Stage::Cancelled);
    }
}
