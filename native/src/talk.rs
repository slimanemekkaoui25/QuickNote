//! What the server says of the chat: the conversations kept so far, and an answer while it is
//! being written, one line at a time.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use crate::api::{Document, Trouble};

/// The longest message the server takes.
pub const LONGEST: usize = 6000;

/// The documents the student put first or set aside, for a conversation.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Sources {
    #[serde(rename = "pinnedDocumentIds")]
    pub pinned: Vec<String>,
    #[serde(rename = "excludedDocumentIds")]
    pub excluded: Vec<String>,
}

/// What an answer rests on.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Source {
    pub id: Option<String>,
    pub name: Option<String>,
    pub title: Option<String>,
    pub source_ref: Option<String>,
    pub page_number: Option<u32>,
    pub source_type: Option<String>,
}

impl Source {
    /// The document of the student it is, and the page it is on.
    pub fn document(&self) -> Option<(Document, Option<u32>)> {
        let own = matches!(self.source_type.as_deref(), Some("local" | "local-ai" | "ai"));
        let id = self.id.as_ref().filter(|id| own && !id.is_empty())?;
        let name = self.name.clone().unwrap_or_default();
        // The pages of what is written here mean nothing to the student.
        let page = self.page_number.filter(|_| self.source_type.as_deref() == Some("local"));
        Some((Document { id: id.clone(), name, ..Document::default() }, page))
    }

    pub fn label(&self) -> String {
        let named = [&self.source_ref, &self.title, &self.name];
        if self.source_type.as_deref() == Some("local-ai") {
            // Its format and its pages mean nothing to the student.
            let name = self.name.as_deref().or(self.source_ref.as_deref()).unwrap_or("Support");
            return format!("{} (créé par QuickNote)", crate::deck::display_name(name));
        }
        let name = named.into_iter().flatten().find(|name| !name.is_empty());
        let mut label = name.map_or("Source", String::as_str).to_string();
        if let Some(page) = self.page_number.filter(|page| !label.contains(&format!("p.{page}"))) {
            label.push_str(&format!(", p.{page}"));
        }
        // Where it comes from, when it is not one of the student's own documents.
        match self.source_type.as_deref() {
            Some("web") => label + " (web)",
            _ if label.contains(".md, p.") => label.split(".md, p.").next().unwrap_or_default().into(),
            Some("general") => label + " (connaissances générales)",
            _ => label,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Passage {
    pub source_ref: Option<String>,
    pub reasons: Vec<String>,
    // What follows only finds the passage again: a value of another kind is let go, never the
    // whole summary with it.
    #[serde(deserialize_with = "named")]
    pub evidence_id: Option<String>,
    /// A number for a course without passages of its own: its page.
    #[serde(deserialize_with = "named")]
    pub chunk_id: Option<String>,
    #[serde(deserialize_with = "named")]
    pub document_id: Option<String>,
    #[serde(deserialize_with = "perhaps")]
    pub page_number: Option<u32>,
    #[serde(deserialize_with = "perhaps")]
    pub vector_score: Option<f64>,
    #[serde(deserialize_with = "perhaps")]
    pub lexical_score: Option<f64>,
}

impl Passage {
    /// How to find it again in its course.
    pub fn wanted(&self) -> Option<Wanted> {
        let document = self.document_id.clone().filter(|id| !id.is_empty())?;
        Some(Wanted { document, chunk: self.chunk_id.clone(), page: self.page_number })
    }

    /// Why it was chosen, in words the student understands.
    pub fn why(&self) -> &'static str {
        let meaning = self.vector_score.is_some_and(|score| score > 0.0);
        let words = self.lexical_score.is_some_and(|score| score > 0.0);
        match (meaning, words) {
            (true, false) => "Retrouvé par le sens : il ne reprend pas forcément les mots de ta question.",
            (true, true) => "Retrouvé par le sens et par des mots de ta question.",
            (false, true) => "Retrouvé par des mots de ta question.",
            (false, false) => "Retenu parmi tes cours pour cette question.",
        }
    }
}

/// A passage to find in its course.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Wanted {
    pub document: String,
    pub chunk: Option<String>,
    pub page: Option<u32>,
}

/// The passages an answer rests on, as they are in their courses.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Quotes {
    pub courses: Vec<Quoted>,
    /// Each passage of the answer, in its order: `None` when its course is gone.
    pub passages: Vec<Option<Quote>>,
}

/// A course passages come from: its pages as they are read.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Quoted {
    pub document: Document,
    pub mime: Option<String>,
    pub pages: Vec<crate::reading::Page>,
}

/// A passage in its course.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Quote {
    /// Which of the courses.
    pub course: usize,
    pub page: Option<u32>,
    /// Its words, empty when only its page is known.
    pub text: String,
}

/// How the sources of an answer were chosen.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Choice {
    pub analyzed_documents: usize,
    pub selected_passages: usize,
    pub passages: Vec<Passage>,
    pub truncated: bool,
}

/// How full the memory of the model is.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Usage {
    pub used_tokens: u64,
    pub limit_tokens: u64,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Message {
    pub id: String,
    /// « user » or « assistant ».
    pub role: String,
    pub text: String,
    pub mode: Option<String>,
    pub subject: Option<String>,
    #[serde(deserialize_with = "each")]
    pub sources: Vec<Source>,
    #[serde(deserialize_with = "each")]
    pub saved_documents: Vec<Document>,
    /// The places of the courses the AI showed with its sources.
    #[serde(deserialize_with = "each")]
    pub spots: Vec<crate::spot::Spot>,
    #[serde(rename = "contextSummary", deserialize_with = "perhaps")]
    pub choice: Option<Choice>,
    #[serde(rename = "contextUsage", deserialize_with = "perhaps")]
    pub usage: Option<Usage>,
}

impl Message {
    pub fn asked(&self) -> bool {
        self.role == "user"
    }

    /// Whether it is something QuickNote chose to tell.
    pub fn discovery(&self) -> bool {
        self.mode.as_deref() == Some("discovery")
    }

    /// What the judge of revision methods advises to make, once it has given its verdict.
    pub fn verdict(&self) -> Option<Tool> {
        use crate::answer::method::{advised, judged};
        let given = !self.asked() && self.mode.as_deref() == Some("method") && judged(&self.text);
        given.then(|| advised(&self.text))
    }
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub message_count: usize,
}

/// The conversation that goes on, and all of them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Talk {
    pub id: Option<String>,
    pub messages: Vec<Message>,
    pub sources: Sources,
    /// Those where something was said.
    pub conversations: Vec<Conversation>,
}

/// What can be done to the conversations. Each has them read again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Turn {
    Read,
    New,
    Open(String),
    Delete(String),
    DeleteAll,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    Quiz,
    Flashcards,
    /// The judge of revision methods.
    Method,
}

/// « Surprends-moi »: the one of the day, or another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Discovery {
    Daily,
    Next,
}

/// A message, and how to answer it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Speech {
    pub message: String,
    pub sources: Sources,
    pub tool: Option<Tool>,
    pub discovery: Option<Discovery>,
    /// Starts a conversation instead of going on with the last one.
    pub fresh: bool,
}

impl Speech {
    pub fn body(&self) -> Value {
        let mut body = json!({ "message": self.message, "contextControl": self.sources });
        if let Some(tool) = self.tool {
            body["forceTool"] = json!(tool);
        }
        if let Some(discovery) = self.discovery {
            body["experienceMode"] = "discovery".into();
            body["discoveryMode"] = json!(discovery);
        }
        body
    }
}

/// Why there is no answer, with what the server knows of it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Failure {
    pub code: String,
    pub status: u16,
    pub provider: String,
    pub text: String,
}

impl From<Option<Trouble>> for Failure {
    /// What happened before the first line: refused by QuickNote itself, or not reached.
    fn from(trouble: Option<Trouble>) -> Failure {
        match trouble {
            Some(Trouble { code, text }) => Failure { code, text, status: 400, ..Failure::default() },
            None => Failure { code: "BACKEND_UNREACHABLE".into(), ..Failure::default() },
        }
    }
}

/// One line of an answer being written.
#[derive(Debug, Clone, PartialEq)]
pub enum Word {
    Phase(String),
    Choice(Box<Choice>),
    More(String),
    /// Everything written so far is replaced.
    Instead(String),
    /// The answer, as the server keeps it, and the conversation it is in.
    Done(Box<Message>),
    Failed(Failure),
    /// Nobody waits for it any more.
    Hushed,
}

impl Word {
    /// Whether nothing comes after it.
    pub fn last(&self) -> bool {
        matches!(self, Word::Done(_) | Word::Failed(_) | Word::Hushed)
    }
}

/// Reads one line of the stream. `None` for those that only say the server is still there.
pub fn heard(line: &str) -> Option<Word> {
    let line: Value = serde_json::from_str(line).ok()?;
    let text = |name: &str| line[name].as_str().unwrap_or_default().to_string();
    Some(match line["type"].as_str()? {
        "progress" => Word::Phase(text("phase")),
        "context" => Word::Choice(Box::new(Choice::deserialize(&line["context"]).ok()?)),
        "delta" => Word::More(text("delta")),
        "replace" => Word::Instead(text("text")),
        "complete" => {
            let result = &line["result"];
            let mut message = Message::deserialize(&result["assistantMessage"]).unwrap_or_default();
            if message.text.is_empty() {
                message.text = result["message"].as_str().unwrap_or_default().into();
            }
            message.role = "assistant".into();
            if message.saved_documents.is_empty() {
                message.saved_documents = each(&result["savedDocuments"]).unwrap_or_default();
            }
            Word::Done(Box::new(message))
        }
        "error" => {
            let provider = line["details"]["provider"].as_str().map_or(text("provider"), String::from);
            let status = line["status"].as_u64().and_then(|status| status.try_into().ok()).unwrap_or(500);
            Word::Failed(Failure { code: text("code"), status, provider, text: text("error") })
        }
        _ => return None,
    })
}

/// The server writes the subject it found before what was asked: the student did not.
pub fn asked(text: &str) -> &str {
    let rest = text.strip_prefix("[Matière: ").and_then(|rest| rest.split_once("] "));
    rest.map_or(text, |(_, rest)| rest)
}

/// What can be read of a list: one entry of another shape does not take the others away.
fn each<'d, D: Deserializer<'d>, T: DeserializeOwned>(from: D) -> Result<Vec<T>, D::Error> {
    let values = Option::<Vec<Value>>::deserialize(from)?.unwrap_or_default();
    Ok(values.into_iter().filter_map(|value| serde_json::from_value(value).ok()).collect())
}

/// Words or a number, as words.
fn named<'d, D: Deserializer<'d>>(from: D) -> Result<Option<String>, D::Error> {
    Ok(match Option::<Value>::deserialize(from)? {
        Some(Value::String(text)) if !text.is_empty() => Some(text),
        Some(Value::Number(number)) => Some(number.to_string()),
        _ => None,
    })
}

fn perhaps<'d, D: Deserializer<'d>, T: DeserializeOwned>(from: D) -> Result<Option<T>, D::Error> {
    let value = Option::<Value>::deserialize(from)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_passage_of_another_kind_keeps_the_summary() {
        let summary = json!({"selectedPassages": 2, "passages": [
            {"chunkId": 3, "documentId": "d", "pageNumber": "deux", "vectorScore": null, "reasons": ["a"]},
            {"chunkId": "c-1", "documentId": "d", "pageNumber": 2, "lexicalScore": 0.4}
        ]});
        let choice: Choice = serde_json::from_value(summary).unwrap();
        assert_eq!(choice.passages.len(), 2);
        assert_eq!(choice.passages[0].chunk_id.as_deref(), Some("3"));
        assert_eq!(choice.passages[0].page_number, None);
        assert_eq!(choice.passages[1].wanted().map(|wanted| wanted.page), Some(Some(2)));
        assert_eq!(choice.passages[1].why(), "Retrouvé par des mots de ta question.");
    }

    #[test]
    fn an_answer_is_heard_line_by_line() {
        let phase = heard(r#"{"type":"progress","phase":"ocr","message":"…","elapsedMs":3}"#);
        assert_eq!(phase, Some(Word::Phase("ocr".into())));
        assert_eq!(heard(r#"{"type":"heartbeat","phase":"ocr"}"#), None);
        assert_eq!(heard(r#"{"type":"delta","delta":"Bon"}"#), Some(Word::More("Bon".into())));
        assert_eq!(heard(r#"{"type":"replace","text":"Bonjour"}"#), Some(Word::Instead("Bonjour".into())));
        let choice = heard(
            r#"{"type":"context","context":{"analyzedDocuments":3,"selectedPassages":1,
                "passages":[{"sourceRef":"Cours.pdf, p.2","reasons":["mots communs"]}]}}"#,
        );
        let Some(Word::Choice(choice)) = choice else { panic!("{choice:?}") };
        assert_eq!((choice.analyzed_documents, choice.passages.len()), (3, 1));
        for nothing in ["", "{", "[]", r#"{"type":"later"}"#] {
            assert_eq!(heard(nothing), None, "{nothing}");
        }
    }

    #[test]
    fn the_end_of_an_answer_carries_what_is_kept() {
        let end = heard(
            r#"{"type":"complete","result":{"message":"Voilà.","savedDocuments":[{"id":"d","name":"QCM.md",
                "artifactType":"quiz","learningInteractive":true}, 4],
                "assistantMessage":{"id":"m","role":"assistant","text":"Voilà.","mode":null,
                "sources":[{"name":"Cours.pdf","pageNumber":2,"sourceType":"local"},{"name":7}],
                "contextSummary":null,"contextUsage":{"usedTokens":10,"limitTokens":100,"model":"m"}}}}"#,
        );
        let Some(Word::Done(message)) = end else { panic!("{end:?}") };
        assert_eq!((message.id.as_str(), message.sources.len()), ("m", 1));
        assert_eq!(message.sources[0].label(), "Cours.pdf, p.2");
        assert!(message.saved_documents[0].playable() && message.usage.is_some());
        // Without what it should carry, there is still something to read.
        let Some(Word::Done(bare)) = heard(r#"{"type":"complete","result":{"message":"Oui"}}"#) else {
            panic!("not the end")
        };
        assert_eq!(bare.text, "Oui");
    }

    #[test]
    fn a_failure_says_who_failed() {
        let failed = heard(
            r#"{"type":"error","ok":false,"code":"AI_PROVIDER_UNREACHABLE","error":"fetch failed",
                "details":{"provider":"ollama"},"status":502}"#,
        );
        let failure = Failure {
            code: "AI_PROVIDER_UNREACHABLE".into(),
            status: 502,
            provider: "ollama".into(),
            text: "fetch failed".into(),
        };
        assert_eq!(failed, Some(Word::Failed(failure)));
    }

    #[test]
    fn the_subject_added_by_the_server_is_left_out() {
        assert_eq!(asked("[Matière: Maths] Les limites ?"), "Les limites ?");
        assert_eq!(asked("[Matière: Maths"), "[Matière: Maths");
        assert_eq!(asked("Pourquoi [a, b] ?"), "Pourquoi [a, b] ?");
    }

    #[test]
    fn a_message_says_how_to_answer_it() {
        let speech = Speech { message: "Bonjour".into(), ..Speech::default() };
        let sources = json!({ "pinnedDocumentIds": [], "excludedDocumentIds": [] });
        assert_eq!(speech.body(), json!({ "message": "Bonjour", "contextControl": sources }));
        let speech = Speech { tool: Some(Tool::Flashcards), discovery: Some(Discovery::Next), ..speech };
        let body = speech.body();
        assert_eq!(body["forceTool"], "flashcards");
        assert_eq!((&body["experienceMode"], &body["discoveryMode"]), (&json!("discovery"), &json!("next")));
    }
}
