//! What the AI wrote, kept in Mes cours: a sheet, questions, cards, or an answer of the chat.

use jiff::Timestamp;
use serde_json::{Value, json};

use super::chats::Chat;
use super::citations::citations;
use super::documents::{file_name, replace, unwritten};
use super::loose::{clean, cut, either, list, pattern, text, trim};
use super::shape::{filled, former, version};
use super::{Kept, Store, learning, now, refused, tidied};

/// The longest text kept of a file.
const LONGEST: usize = 120_000;

/// A support to keep.
#[derive(Debug, Clone, Default)]
pub struct Made<'m> {
    pub kind: &'m str,
    pub title: &'m str,
    pub markdown: &'m str,
    pub sources: Vec<Value>,
    pub tags: &'m [&'m str],
    pub subject: Option<&'m str>,
    /// What tells it apart: the same is not kept twice.
    pub source: Option<&'m str>,
    pub learning: &'m Value,
}

impl Store {
    /// Keeps it among the courses. Says whether it is new, and what it is.
    pub fn keep_made(&self, made: &Made) -> Kept<(bool, Value)> {
        let content = match made.learning {
            Value::Null => Value::Null,
            given => learning::content(given)?,
        };
        let body =
            tidied(&if content.is_null() { made.markdown.to_string() } else { learning::written(&content) });
        if body.is_empty() {
            return Err(refused("EMPTY_GENERATED_ARTIFACT", "Artefact IA vide."));
        }
        let source = made.source.map(|source| clean(&json!(source), 180)).filter(|source| !source.is_empty());
        if let Some(source) = &source {
            let find = "SELECT id FROM documents WHERE json_extract(payload_json, '$.source') = 'ai'
                AND json_extract(payload_json, '$.sourceId') = ? ORDER BY created_at, id";
            let mut find = self.database.prepare_cached(find)?;
            let known: Vec<String> = find.query_map([source], |row| row.get(0))?.collect::<Result<_, _>>()?;
            for id in known {
                match self.document(&id) {
                    Ok(document) => return Ok((false, self.public(&document)?)),
                    Err(trouble) if trouble.code == "DOCUMENT_NOT_FOUND" => {}
                    Err(trouble) => return Err(trouble),
                }
            }
        }
        let title =
            clean(&json!(if made.title.is_empty() { "Génération QuickNote" } else { made.title }), 180);
        let title = pattern!(r"(?i)\.[a-z0-9]+$").replace(&title, "").into_owned();
        let at = Timestamp::now().as_millisecond();
        let mut tail = [0; 4];
        let _ = getrandom::fill(&mut tail);
        let id = format!("doc-{at}-{:08x}", u32::from_be_bytes(tail));
        let file = format!("{id}.md");
        let said = cut(trim(&body), LONGEST).to_string();
        let mut tags: Vec<String> = Vec::new();
        for tag in made.tags.iter().chain(&["Généré par IA"]) {
            let tag = trim(tag).to_string();
            if !tag.is_empty() && !tags.contains(&tag) {
                tags.push(tag);
            }
        }
        tags.truncate(12);
        let kind = clean(&json!(made.kind), 180);
        let document = filled(json!({
            "id": id,
            "name": file_name(&format!("{title}.md")),
            "mime": "text/markdown",
            "size": body.len(),
            "storedName": file,
            "extractedText": said,
            "extractionMethod": "text",
            "pages": [],
            "pageCount": 0,
            "ocrMeta": null,
            "textLength": super::loose::length(&said),
            "uploadedAt": now(),
            "source": "ai",
            "sourceId": source.unwrap_or_else(|| format!("ai:{}:{at}", made.kind)),
            "sourceUrl": null,
            "subject": made.subject.filter(|subject| !subject.is_empty()),
            "origin": "QuickNote Agent",
            "syncedAt": null,
            "tags": tags,
            "folderId": null,
            "generatedByAi": true,
            "generatedFrom": made.sources.iter().take(12).collect::<Vec<_>>(),
            "artifactType": Some(kind).filter(|kind| !kind.is_empty()),
            "documentKind": null,
            "extractionStatus": null,
            "learningContent": content,
        }));
        let path = self.uploads.join(&file);
        let written = self.writing(|| {
            self.hold(document.clone())?;
            std::fs::create_dir_all(&self.uploads).map_err(unwritten)?;
            replace(&path, body.as_bytes())
        });
        if let Err(trouble) = written {
            let _ = std::fs::remove_file(&path);
            return Err(trouble);
        }
        Ok((true, self.public(&self.document(&id)?)?))
    }

    /// A document as the server shows it, without its text.
    pub fn public(&self, document: &Value) -> Kept<Value> {
        let held = self.documents()?;
        let citations: Vec<Value> = citations(document, &held)
            .into_iter()
            .map(|citation| {
                json!({
                    "label": citation.label,
                    "documentId": citation.document_id,
                    "documentName": citation.document_name,
                    "pageNumber": citation.page_number,
                    "url": citation.url,
                    "available": citation.available,
                })
            })
            .collect();
        let field = |name: &str| document[name].clone();
        let or_null = |name: &str| super::loose::held(&document[name]);
        let content = &document["learningContent"];
        let length = document["textLength"].as_u64().unwrap_or_default();
        Ok(json!({
            "id": field("id"),
            "name": field("name"),
            "mime": field("mime"),
            "size": field("size"),
            "textLength": field("textLength"),
            "extractionMethod": field("extractionMethod"),
            "hasText": length > 0,
            "pageCount": document["pageCount"].as_u64().unwrap_or_default(),
            "ocrQuality": field("ocrQuality"),
            "ocrMeta": or_null("ocrMeta"),
            "extractionStatus": field("extractionStatus"),
            "documentKind": field("documentKind"),
            "chunkCount": list(&document["chunks"]).len(),
            "uploadedAt": field("uploadedAt"),
            "source": either(document, &["source"]).as_str().map_or(json!("manual"), |source| json!(source)),
            "sourceId": or_null("sourceId"),
            "sourceUrl": or_null("sourceUrl"),
            "subject": or_null("subject"),
            "origin": or_null("origin"),
            "syncedAt": or_null("syncedAt"),
            "tags": field("tags"),
            "folderId": or_null("folderId"),
            "generatedByAi": document["generatedByAi"] == true,
            "generatedFrom": list(&document["generatedFrom"]).iter().take(12).collect::<Vec<_>>(),
            "artifactType": or_null("artifactType"),
            "learningContent": or_null("learningContent"),
            "learningInteractive": content.is_object(),
            "learningItemCount": list(&content["items"]).len(),
            "learningWarning": or_null("learningWarning"),
            "contentVersion": version(document),
            "contentUpdatedAt": either(document, &["contentUpdatedAt", "uploadedAt"]),
            "versionCount": former(document).len() + 1,
            "citationCount": citations.len(),
            "citations": citations,
        }))
    }

    /// Keeps an answer of the chat among the courses, once: saved again, it is the same document.
    pub fn keep_message(&self, chat: &mut Chat, message: &str) -> Kept<(bool, Value)> {
        let said = chat.messages.iter().find(|said| said["id"] == message).cloned();
        let said = said.ok_or_else(|| refused("CHAT_MESSAGE_NOT_FOUND", "Message introuvable."))?;
        if said["role"] != "assistant" {
            let text = "Seules les réponses de l'IA peuvent être enregistrées.";
            return Err(refused("CHAT_MESSAGE_NOT_SAVABLE", text));
        }
        for saved in list(&said["savedDocuments"]) {
            match self.document(&text(&saved["id"])) {
                Ok(document) => return Ok((false, self.public(&document)?)),
                Err(trouble) if trouble.code == "DOCUMENT_NOT_FOUND" => {}
                Err(trouble) => return Err(trouble),
            }
        }
        let sources: Vec<Value> = list(&said["sources"])
            .iter()
            .map(|source| either(source, &["sourceRef", "name", "title"]))
            .filter(super::loose::truthy)
            .collect();
        let source = format!("ai:chat-message:{}", text(&said["id"]));
        let title = note_title(&text(&said["text"]));
        let subject = text(&said["subject"]);
        let made = Made {
            kind: "chat-note",
            title: &title,
            markdown: &text(&said["text"]),
            sources,
            tags: &["Enregistré depuis le chat"],
            subject: Some(subject.as_str()).filter(|subject| !subject.is_empty()),
            source: Some(&source),
            learning: &Value::Null,
        };
        let (created, document) = self.keep_made(&made)?;
        self.attach(chat, message, &document)?;
        Ok((created, document))
    }
}

/// The title of a note made of an answer: its first heading, or else its first sentence.
fn note_title(said: &str) -> String {
    let heading = pattern!(r"(?m)^[\t\n\x0B\x0C\r \u{a0}\u{feff}]*#{1,6}[\t\n\x0B\x0C\r \u{a0}\u{feff}]+([^\n\r\u{2028}\u{2029}]+)$")
        .captures(said)
        .map(|found| found[1].to_string());
    let first = || pattern!(r"\n|[.!?]\s").split(said).next().unwrap_or_default().to_string();
    let source = heading.unwrap_or_else(first);
    let source = if source.is_empty() { "Réponse QuickNote".to_string() } else { source };
    let bare = pattern!(r"[*_`#\[\]]").replace_all(&source, "");
    let bare = clean(&json!(bare), usize::MAX);
    let bare = cut(&bare, 110);
    if bare.is_empty() { "Note QuickNote".into() } else { format!("Note - {bare}") }
}
