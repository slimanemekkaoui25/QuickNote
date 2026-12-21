//! The conversations of the chat, as the server kept them: the one that goes on, and the others.
//! A conversation is written again whole each time something is said in it.

use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

use super::loose::{clean, cut, length, list, text, trim};
use super::{Kept, Store, now, refused, tidied};
use crate::search::Control;

/// The most messages a conversation keeps.
pub const KEPT: usize = 20;

/// The conversation that goes on, its messages as they were saved.
#[derive(Debug, Clone, Default)]
pub struct Chat {
    pub id: Option<String>,
    pub messages: Vec<Value>,
}

impl Store {
    pub fn chat(&self) -> Kept<Chat> {
        let find = "SELECT id FROM conversations WHERE active = 1 LIMIT 1";
        let id: Option<String> = self.database.query_row(find, [], |row| row.get(0)).optional()?;
        Ok(Chat { messages: self.messages_of(id.as_deref())?, id })
    }

    fn messages_of(&self, id: Option<&str>) -> Kept<Vec<Value>> {
        let Some(id) = id else { return Ok(Vec::new()) };
        let find = "SELECT id, role, mode, subject, text, payload_json, created_at FROM messages
            WHERE conversation_id = ? ORDER BY position ASC";
        let mut find = self.database.prepare_cached(find)?;
        let messages = find.query_map([id], |row| {
            let payload: String = row.get(5)?;
            let mut message: Value = serde_json::from_str(&payload).unwrap_or_default();
            if !message.is_object() {
                message = json!({});
            }
            message["id"] = json!(row.get::<_, String>(0)?);
            message["role"] = json!(row.get::<_, String>(1)?);
            // An answer of the chat itself has no subject: none is added to it.
            for (at, field) in [(2, "mode"), (3, "subject")] {
                let value: Option<String> = row.get(at)?;
                if value.is_some() || message.get(field).is_some() {
                    message[field] = json!(value);
                }
            }
            message["text"] = json!(row.get::<_, String>(4)?);
            message["createdAt"] = json!(row.get::<_, String>(6)?);
            Ok(message)
        })?;
        Ok(messages.collect::<Result<_, _>>()?)
    }

    /// Writes the conversation again with these messages, and has it go on. It gets its name then.
    pub fn save_chat(&self, id: Option<&str>, messages: &[Value]) -> Kept<String> {
        let id = id.map_or_else(chat_name, String::from);
        self.writing(|| self.replace_chat(&id, messages))?;
        Ok(id)
    }

    fn replace_chat(&self, id: &str, messages: &[Value]) -> Kept<()> {
        let at = now();
        let database = &self.database;
        database.execute("UPDATE conversations SET active = 0 WHERE active = 1 AND id <> ?", [id])?;
        database.execute(
            "INSERT INTO conversations(id, active, created_at, updated_at) VALUES (?, 1, ?, ?)
            ON CONFLICT(id) DO UPDATE SET active = 1, updated_at = excluded.updated_at",
            (id, &at, &at),
        )?;
        database.execute("DELETE FROM messages WHERE conversation_id = ?", [id])?;
        let add =
            "INSERT INTO messages(id, conversation_id, position, role, mode, subject, text, payload_json,
                created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)";
        let mut add = database.prepare_cached(add)?;
        for (position, message) in messages.iter().enumerate() {
            let or_null = |field: &str| Some(text(&message[field])).filter(|text| !text.is_empty());
            let made = or_null("createdAt").unwrap_or_else(|| at.clone());
            add.execute(params![
                text(&message["id"]),
                id,
                position as i64,
                text(&message["role"]),
                or_null("mode"),
                or_null("subject"),
                text(&message["text"]),
                message.to_string(),
                made,
            ])?;
        }
        Ok(())
    }

    /// A conversation begins, empty.
    pub fn new_chat(&self) -> Kept<String> {
        self.save_chat(None, &[])
    }

    pub fn open_chat(&self, id: &str) -> Kept<()> {
        let id = trim(id);
        self.writing(|| {
            if !self.has_chat(id)? {
                return Err(lost());
            }
            self.database.execute("UPDATE conversations SET active = 0 WHERE active = 1", [])?;
            self.database
                .execute("UPDATE conversations SET active = 1, updated_at = ? WHERE id = ?", (now(), id))?;
            Ok(())
        })
    }

    /// Puts a conversation away. When it was the one going on, the last one where something was said
    /// goes on instead.
    pub fn delete_chat(&self, id: &str) -> Kept<()> {
        let id = trim(id);
        self.writing(|| {
            let find = "SELECT active FROM conversations WHERE id = ?";
            let active: Option<bool> = self.database.query_row(find, [id], |row| row.get(0)).optional()?;
            let Some(active) = active else { return Err(lost()) };
            self.database.execute("DELETE FROM messages WHERE conversation_id = ?", [id])?;
            self.database.execute("DELETE FROM conversations WHERE id = ?", [id])?;
            if active {
                let next = "SELECT c.id FROM conversations c
                    WHERE EXISTS (SELECT 1 FROM messages m WHERE m.conversation_id = c.id)
                    ORDER BY c.updated_at DESC, c.created_at DESC LIMIT 1";
                let next: Option<String> = self.database.query_row(next, [], |row| row.get(0)).optional()?;
                if let Some(next) = next {
                    let activate = "UPDATE conversations SET active = 1, updated_at = ? WHERE id = ?";
                    self.database.execute(activate, (now(), next))?;
                }
            }
            Ok(())
        })
    }

    pub fn delete_chats(&self) -> Kept<()> {
        self.writing(|| {
            self.database.execute("DELETE FROM messages", [])?;
            self.database.execute("DELETE FROM conversations", [])?;
            Ok(())
        })
    }

    pub fn has_chat(&self, id: &str) -> Kept<bool> {
        let find = "SELECT 1 FROM conversations WHERE id = ?";
        Ok(self.database.query_row(find, [id], |_| Ok(())).optional()?.is_some())
    }

    /// All of them, the one where something was said last first.
    pub fn conversations(&self) -> Kept<Vec<Value>> {
        let find = "SELECT c.id, c.active, c.created_at, c.updated_at, COUNT(m.id) AS message_count,
                COALESCE(MAX(m.created_at), c.updated_at, c.created_at) AS last_message_at,
                (SELECT text FROM messages WHERE conversation_id = c.id AND role = 'user'
                    ORDER BY position ASC LIMIT 1) AS title_text,
                (SELECT text FROM messages WHERE conversation_id = c.id ORDER BY position DESC LIMIT 1)
                    AS preview_text
            FROM conversations c LEFT JOIN messages m ON m.conversation_id = c.id
            GROUP BY c.id ORDER BY last_message_at DESC";
        let mut find = self.database.prepare_cached(find)?;
        let rows = find.query_map([], |row| {
            let title: Option<String> = row.get(6)?;
            let title = title.filter(|title| !title.is_empty());
            Ok(json!({
                "id": row.get::<_, String>(0)?,
                "active": row.get::<_, i64>(1)? != 0,
                "title": snippet(title.as_deref().unwrap_or("Nouvelle conversation"), 72),
                "preview": snippet(&row.get::<_, Option<String>>(7)?.unwrap_or_default(), 120),
                "messageCount": row.get::<_, i64>(4)?,
                "createdAt": row.get::<_, String>(2)?,
                "updatedAt": row.get::<_, String>(3)?,
                "lastMessageAt": row.get::<_, Option<String>>(5)?,
            }))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Adds a document saved from a message to it.
    pub fn attach(&self, chat: &mut Chat, message: &str, document: &Value) -> Kept<()> {
        let Some(at) = chat.messages.iter().position(|said| said["id"] == message) else { return Ok(()) };
        let said = &mut chat.messages[at];
        let mut saved = vec![document.clone()];
        let others = list(&said["savedDocuments"]).iter().filter(|known| known["id"] != document["id"]);
        saved.extend(others.cloned());
        said["savedDocuments"] = json!(saved);
        chat.id = Some(self.save_chat(chat.id.as_deref(), &chat.messages)?);
        Ok(())
    }
}

/// The conversation as it is shown, and as it is told to the AI.
pub fn history(chat: &Chat) -> Value {
    let asked = |message: &&Value| message["role"] == "user" && !message["contextControl"].is_null();
    let control = chat.messages.iter().rev().find(asked).map(|message| &message["contextControl"]);
    let control = Control::read(control.unwrap_or(&Value::Null)).told();
    let messages: Vec<Value> = chat.messages.iter().map(shown).collect();
    json!({
        "ok": true,
        "schemaVersion": "chat.v1",
        "conversationId": chat.id,
        "messageCount": chat.messages.len(),
        "contextControl": control,
        "messages": messages,
    })
}

fn shown(message: &Value) -> Value {
    let by_ai = message["role"] == "assistant";
    let said = if by_ai { tidied(&text(&message["text"])) } else { text(&message["text"]) };
    let each = |field: &str| if message[field].is_array() { message[field].clone() } else { json!([]) };
    let mut shown = json!({
        "id": message["id"],
        "role": message["role"],
        "mode": super::loose::held(&message["mode"]),
        "content": said,
        "text": said,
        "sources": each("sources"),
        "artifacts": each("artifacts"),
        "savedDocuments": each("savedDocuments"),
        "toolCalls": each("toolCalls"),
    });
    if message["role"] == "user" {
        shown["contextControl"] = Control::read(&message["contextControl"]).told();
    }
    if by_ai {
        let fields = [
            "contextSummary",
            "tutorTurnPlan",
            "tutorExperiencePlan",
            "modelRoute",
            "responseCritique",
            "contextUsage",
            "spots",
        ];
        for field in fields {
            if super::loose::truthy(&message[field]) {
                shown[field] = message[field].clone();
            }
        }
    }
    shown["subject"] = super::loose::held(&message["subject"]);
    if let Some(made) = message.get("createdAt") {
        shown["createdAt"] = made.clone();
    }
    shown
}

/// On one line, and followed by an ellipsis when it is cut.
fn snippet(said: &str, most: usize) -> String {
    let said = clean(&json!(said), usize::MAX);
    if length(&said) <= most { said } else { format!("{}…", trim(cut(&said, most - 1))) }
}

/// A new name, as the server gives one: the instant, then six letters or figures.
pub fn chat_name() -> String {
    let mut bytes = [0; 8];
    let _ = getrandom::fill(&mut bytes);
    let mut left = u64::from_le_bytes(bytes);
    let mut tail = String::new();
    for _ in 0..6 {
        tail.push(char::from_digit((left % 36) as u32, 36).unwrap_or('0'));
        left /= 36;
    }
    format!("chat-{}-{tail}", jiff::Timestamp::now().as_millisecond())
}

fn lost() -> crate::api::Trouble {
    refused("CHAT_CONVERSATION_NOT_FOUND", "Conversation introuvable.")
}
