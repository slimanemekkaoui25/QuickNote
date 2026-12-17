//! Which AI answers, and its keys, sealed in the database as the server seals them: the server still
//! reads them, to have pages read by Gemini.

use rusqlite::OptionalExtension;
use serde_json::{Map, Value, json};

use super::loose::{cut, text, truthy};
use super::{Kept, Store, now, refused};
use crate::ai::access::validated;
use crate::vault;

const AI: &str = "ai";
/// What the server writes when a new key could not read the old ones: said until the AI is set again.
const RECOVERY: &str = "secret-recovery";
/// Each key as the window names it, and as the database does.
const KEYS: [(&str, &str); 4] = [
    ("geminiApiKey", "ai.geminiApiKey"),
    ("openAiApiKey", "ai.openAiApiKey"),
    ("openCodeApiKey", "ai.openCodeApiKey"),
    ("nvidiaNimApiKey", "ai.nvidiaNimApiKey"),
];
const PROVIDERS: [&str; 5] = ["gemini", "openai", "opencode", "nvidia-nim", "ollama"];

/// What holds until someone says otherwise.
fn usual() -> Value {
    json!({
        "provider": "gemini",
        "geminiModel": "gemini-3-flash-preview",
        "geminiVisionEnabled": true,
        "openAiModel": "gpt-4o-mini",
        "openAiBaseUrl": "https://api.openai.com/v1",
        "openCodeModel": "gpt-5.4-mini",
        "openCodeBaseUrl": "https://opencode.ai/zen/v1",
        "nvidiaNimModel": "meta/llama-3.3-70b-instruct",
        "nvidiaNimBaseUrl": "https://integrate.api.nvidia.com/v1",
        "ollamaModel": "llama3.1",
        "ollamaBaseUrl": "http://localhost:11434",
        "allowPrivateProviderEndpoints": false,
    })
}

/// `String(value || fallback).trim().slice(0, most)`.
fn clean(value: &Value, fallback: &Value, most: usize) -> String {
    let said = if truthy(value) { text(value) } else { text(fallback) };
    cut(said.trim(), most).to_string()
}

/// What is to be saved: the settings, and the keys given.
pub struct Prepared {
    pub settings: Value,
    pub keys: Vec<(&'static str, String)>,
}

impl Store {
    /// The settings kept, over what holds until someone says otherwise.
    fn kept_access(&self) -> Kept<Map<String, Value>> {
        let Value::Object(mut settings) = usual() else { unreachable!() };
        if let Some(Value::Object(kept)) = self.setting(AI)? {
            settings.extend(kept);
        }
        Ok(settings)
    }

    fn sealed_key(&self, name: &str) -> Kept<Option<String>> {
        let find = "SELECT encrypted_value FROM secrets WHERE key = ?";
        Ok(self.database.prepare_cached(find)?.query_row([name], |row| row.get(0)).optional()?)
    }

    /// The settings of the AI as the window sees them: never a key, only whether there is one.
    pub fn saved_access(&self) -> Kept<Value> {
        let mut shown = self.kept_access()?;
        for (field, name) in KEYS {
            shown.insert(field.into(), json!(""));
            shown.insert(format!("{field}Set"), json!(self.sealed_key(name)?.is_some()));
        }
        Ok(Value::Object(shown))
    }

    /// What `input` changes, checked; nothing is written.
    pub fn prepared_access(&self, input: &Value) -> Kept<Prepared> {
        let current = Value::Object(self.kept_access()?);
        let provider = match input.get("provider") {
            None => text(&current["provider"]),
            Some(given) => match given.as_str().filter(|name| PROVIDERS.contains(name)) {
                Some(name) => name.to_string(),
                None => return Err(refused("INVALID_AI_PROVIDER", "Provider IA invalide.")),
            },
        };
        let private = match input.get("allowPrivateProviderEndpoints") {
            None => current["allowPrivateProviderEndpoints"] == true,
            Some(given) => *given == true,
        };
        let vision = match input.get("geminiVisionEnabled") {
            None => current["geminiVisionEnabled"] != false,
            Some(given) => *given != false,
        };
        let model = |field: &str| clean(&input[field], &current[field], 200);
        let address = |field: &str, name: &str, loopback: bool| {
            validated(&clean(&input[field], &current[field], 2048), name, private, loopback)
        };
        let settings = json!({
            "provider": provider,
            "geminiModel": model("geminiModel"),
            "geminiVisionEnabled": vision,
            "openAiModel": model("openAiModel"),
            "openAiBaseUrl": address("openAiBaseUrl", "OpenAI", false)?,
            "openCodeModel": model("openCodeModel"),
            "openCodeBaseUrl": address("openCodeBaseUrl", "OpenCode", false)?,
            "nvidiaNimModel": model("nvidiaNimModel"),
            "nvidiaNimBaseUrl": address("nvidiaNimBaseUrl", "NVIDIA NIM", false)?,
            "ollamaModel": model("ollamaModel"),
            "ollamaBaseUrl": address("ollamaBaseUrl", "Ollama", true)?,
            "allowPrivateProviderEndpoints": private,
        });
        let keys = KEYS
            .iter()
            .map(|(field, name)| (*name, clean(&input[*field], &Value::Null, 4096)))
            .filter(|(_, key)| !key.is_empty())
            .collect();
        Ok(Prepared { settings, keys })
    }

    /// Saves what `input` changes. The keys given are sealed with `master`, the key the server was
    /// given too: without it, none can be kept.
    pub fn save_access(&self, input: &Value, master: Option<&[u8]>) -> Kept<Value> {
        let prepared = self.prepared_access(input)?;
        let mut sealed = Vec::new();
        for (name, key) in &prepared.keys {
            let master = master.ok_or_else(|| {
                refused(
                    "INVALID_MASTER_KEY",
                    "La clé qui protège tes accès manque : la clé n'a pas été gardée.",
                )
            })?;
            let seal = vault::write(master, key)
                .ok_or_else(|| refused("INVALID_MASTER_KEY", "Clé maître QuickNote invalide."))?;
            sealed.push((*name, seal));
        }
        self.writing(|| {
            let at = now();
            self.set(AI, &prepared.settings)?;
            let keep = "INSERT INTO secrets(key, encrypted_value, updated_at) VALUES (?, ?, ?)
                ON CONFLICT(key) DO UPDATE SET
                    encrypted_value = excluded.encrypted_value, updated_at = excluded.updated_at";
            for (name, seal) in &sealed {
                self.database.prepare_cached(keep)?.execute((name, seal, &at))?;
            }
            self.database.execute("DELETE FROM settings WHERE key = ?", [RECOVERY])?;
            Ok(())
        })?;
        self.saved_access()
    }

    /// Forgets the settings of the AI and all its keys.
    pub fn clear_access(&self) -> Kept<Value> {
        self.writing(|| {
            self.database.execute("DELETE FROM settings WHERE key = ?", [AI])?;
            for (_, name) in KEYS {
                self.database.execute("DELETE FROM secrets WHERE key = ?", [name])?;
            }
            self.database.execute("DELETE FROM settings WHERE key = ?", [RECOVERY])?;
            Ok(())
        })?;
        self.saved_access()
    }

    /// After a new key was drawn: the keys the former one sealed are put aside in `data`, then
    /// forgotten, and the window told to ask for them again, as the server did. Once only, until the
    /// AI is set again.
    pub fn put_keys_aside(&self, data: &std::path::Path) -> Kept<()> {
        if self.setting(RECOVERY)?.is_some() {
            return Ok(());
        }
        let at = now();
        let find = "SELECT key, encrypted_value, updated_at FROM secrets ORDER BY key ASC";
        let mut find = self.database.prepare(find)?;
        let rows = find
            .query_map([], |row| {
                Ok(json!({
                    "key": row.get::<_, String>(0)?,
                    "encrypted_value": row.get::<_, String>(1)?,
                    "updated_at": row.get::<_, String>(2)?,
                }))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut aside = Value::Null;
        if !rows.is_empty() {
            let name = format!("encrypted-secrets-{}.json", at.replace([':', '.'], "-"));
            let folder = data.join("recovery-backups");
            let written = json!({
                "schemaVersion": "secret-recovery.v1",
                "recoveredAt": at,
                "reason": "master-key-rotation",
                "secrets": rows,
            });
            let text = serde_json::to_string_pretty(&written).unwrap_or_default();
            let temporary = folder.join(format!("{name}.tmp-{}", std::process::id()));
            let kept = std::fs::create_dir_all(&folder)
                .and_then(|_| std::fs::write(&temporary, text))
                .and_then(|_| std::fs::rename(&temporary, folder.join(&name)));
            if let Err(error) = kept {
                let _ = std::fs::remove_file(&temporary);
                let text = format!("Les anciennes clés n'ont pas pu être mises de côté : {error}.");
                return Err(refused("SECRET_RECOVERY_FAILED", &text));
            }
            aside = json!(name);
        }
        let notice = json!({
            "code": "AI_SECRETS_REQUIRE_RECONFIGURATION",
            "requiresAiReconfiguration": !rows.is_empty(),
            "recoveredAt": at,
            "clearedSecretCount": rows.len(),
            "keyBackupFileName": "quicknote-master-key.invalid.bak",
            "secretBackupFileName": aside,
        });
        self.writing(|| {
            self.database.execute("DELETE FROM secrets", [])?;
            self.set(RECOVERY, &notice)?;
            Ok(())
        })
    }

    /// Whether a key is kept that `master` does not open: the server then refuses every AI.
    pub fn locked(&self, master: Option<&[u8]>) -> Kept<bool> {
        for (_, name) in KEYS {
            let Some(sealed) = self.sealed_key(name)? else { continue };
            if master.and_then(|master| vault::read(master, &sealed)).is_none() {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
