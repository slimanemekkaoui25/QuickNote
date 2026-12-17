//! The documents one can practise with: decks of flashcards and quizzes. Only read here.

use rusqlite::OptionalExtension;
use serde_json::Value;

use super::{Kept, Store, learning, refused};

pub struct Support {
    pub id: String,
    pub subject: Option<String>,
    pub version: i64,
    /// How much an answer says of what is known: a question made by an AI may be wrong.
    pub quality: f64,
    /// Whether it has cards, even if they cannot be read here.
    pub deck: bool,
    /// Its questions or cards, or null.
    content: Value,
}

impl Store {
    pub fn support(&self, document: &str) -> Kept<Support> {
        // The text and the pages stay where they are.
        let find = "SELECT json_extract(payload_json, '$.subject', '$.contentVersion', '$.generatedByAi',
                '$.source', '$.artifactType', '$.generatedFrom', '$.learningContent')
            FROM documents WHERE id = ?";
        let mut find = self.database.prepare_cached(find)?;
        let fields: Option<String> = find.query_row([document], |row| row.get(0)).optional()?;
        let Some(fields) = fields else {
            return Err(refused("DOCUMENT_NOT_FOUND", "Document non trouvé."));
        };
        let fields: Value = serde_json::from_str(&fields).unwrap_or_default();
        let text = |at: usize| fields[at].as_str().filter(|text| !text.is_empty());
        let made = fields[2] == true || text(3) == Some("ai") || text(4).is_some();
        let sources = fields[5].as_array().into_iter().flatten();
        let sourced =
            sources.take(12).any(|source| source["documentId"].as_str().is_some_and(|id| !id.is_empty()));
        let quality = match (made, sourced) {
            (false, _) => 1.0,
            (true, true) => 0.82,
            (true, false) => 0.55,
        };
        let deck = text(4) == Some("flashcards");
        let mut content = fields[6].clone();
        if deck && learning::content(&content).is_err() {
            // The decks of the first versions are only text.
            let whole = self.document(document).unwrap_or_default();
            content = whole["learningContent"].clone();
        }
        Ok(Support {
            id: document.into(),
            subject: text(0).map(String::from),
            version: fields[1].as_i64().unwrap_or(1).max(1),
            quality,
            deck,
            content,
        })
    }
}

impl Support {
    /// What it holds. Refused when there is nothing to practise with.
    pub fn content(&self) -> Kept<Value> {
        let text = "Ce support ne contient pas de données interactives exploitables.";
        learning::content(&self.content).map_err(|_| refused("LEARNING_CONTENT_UNAVAILABLE", text))
    }
}
