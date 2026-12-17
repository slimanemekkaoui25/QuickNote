//! The settings of the interface, of the reminders and of the AI.

use rusqlite::OptionalExtension;
use serde_json::{Value, json};

use super::{Kept, Store, refused, switch};
use crate::api::{Access, Provider};

const INTERFACE: &str = "ui";
const REMINDERS: &str = "review-reminders";
const AI: &str = "ai";
/// The engine that reads pictures, in a row of its own: the server rebuilds the interface's from a
/// fixed list, and would drop it there.
const OCR: &str = "ocr";
/// The engines it can be, the first one until someone says otherwise.
pub const OCR_ENGINES: [&str; 2] = ["windows", "pp-structure"];
/// Each switch of the interface, and whether it is on until someone says otherwise.
const SWITCHES: [(&str, bool); 8] = [
    ("resourceSaverEnabled", false),
    ("backgroundVideoEnabled", true),
    ("highQualityVideoEnabled", false),
    ("enhancedContrastEnabled", false),
    ("interfaceAnimationsEnabled", true),
    ("reduceMotionEnabled", false),
    ("celebrationEffectsEnabled", true),
    ("interfaceSoundsEnabled", false),
];
const MOTION: &str = "motionIntensity";
/// The hours a reminder can be given at.
const HOURS: std::ops::Range<i64> = 7..22;
const EVENING: i64 = 18;

impl Store {
    pub fn interface(&self) -> Kept<Value> {
        let kept = self.setting(INTERFACE)?.unwrap_or_default();
        let mut settings = json!({ "schemaVersion": "ui-settings.v1" });
        for (name, usual) in SWITCHES {
            settings[name] = json!(kept[name].as_bool().unwrap_or(usual));
        }
        settings[MOTION] = json!(motion(&kept[MOTION]).unwrap_or("normal"));
        Ok(settings)
    }

    /// Changes what `input` says, and keeps the rest.
    pub fn save_interface(&self, input: &Value) -> Kept<Value> {
        let mut settings = self.interface()?;
        for (name, _) in SWITCHES {
            let refusal = "La préférence visuelle doit être activée ou désactivée.";
            let on = switch(input, name).map_err(|()| refused("INVALID_UI_SETTINGS", refusal))?;
            if let Some(on) = on {
                settings[name] = json!(on);
            }
        }
        if let Some(wanted) = input.get(MOTION) {
            let refusal = "L'intensite des animations est invalide.";
            let known = motion(wanted).ok_or_else(|| refused("INVALID_UI_SETTINGS", refusal))?;
            settings[MOTION] = json!(known);
        }
        self.set(INTERFACE, &settings)?;
        Ok(settings)
    }

    /// The engine that reads pictures and scanned PDFs.
    pub fn ocr_engine(&self) -> Kept<String> {
        let kept = self.setting(OCR)?.unwrap_or_default();
        let engine = kept["engine"].as_str().filter(|engine| OCR_ENGINES.contains(engine));
        Ok(engine.unwrap_or(OCR_ENGINES[0]).to_string())
    }

    pub fn save_ocr_engine(&self, engine: &str) -> Kept<String> {
        if !OCR_ENGINES.contains(&engine) {
            return Err(refused("INVALID_OCR_SETTINGS", "Ce moteur de lecture est inconnu."));
        }
        self.set(OCR, &json!({ "schemaVersion": "ocr-settings.v1", "engine": engine }))?;
        Ok(engine.to_string())
    }

    pub fn reminders(&self) -> Kept<Value> {
        let kept = self.setting(REMINDERS)?.unwrap_or_default();
        Ok(json!({
            "enabled": kept["enabled"].as_bool().unwrap_or(true),
            "hour": hour(&kept["hour"]).unwrap_or(EVENING),
            "background": kept["background"].as_bool().unwrap_or(false),
        }))
    }

    /// Changes what `input` says, and keeps the rest.
    pub fn save_reminders(&self, input: &Value) -> Kept<Value> {
        let refusal = || refused("INVALID_REMINDER_SETTINGS", "Le réglage des rappels est invalide.");
        let mut settings = self.reminders()?;
        for name in ["enabled", "background"] {
            if let Some(on) = switch(input, name).map_err(|()| refusal())? {
                settings[name] = json!(on);
            }
        }
        if let Some(wanted) = input.get("hour") {
            settings["hour"] = json!(hour(wanted).ok_or_else(refusal)?);
        }
        self.set(REMINDERS, &settings)?;
        Ok(settings)
    }

    /// Which AI answers and where it is, less the keys.
    pub fn access(&self) -> Kept<Access> {
        let mut settings = json!(Access::usual());
        if let Some(Value::Object(kept)) = self.setting(AI)? {
            for (name, value) in kept {
                settings[name] = value;
            }
        }
        Ok(serde_json::from_value(settings).unwrap_or_else(|_| Access::usual()))
    }

    /// The key of that provider, as the server sealed it.
    pub fn sealed(&self, provider: Provider) -> Kept<Option<String>> {
        let name = match provider {
            Provider::Gemini => "ai.geminiApiKey",
            Provider::OpenAi => "ai.openAiApiKey",
            Provider::OpenCode => "ai.openCodeApiKey",
            Provider::NvidiaNim => "ai.nvidiaNimApiKey",
            Provider::Ollama => return Ok(None),
        };
        let find = "SELECT encrypted_value FROM secrets WHERE key = ?";
        Ok(self.database.prepare_cached(find)?.query_row([name], |row| row.get(0)).optional()?)
    }
}

fn motion(value: &Value) -> Option<&str> {
    value.as_str().filter(|name| ["reduced", "normal", "dynamic"].contains(name))
}

/// A whole hour of the day, even written `18.0`.
fn hour(value: &Value) -> Option<i64> {
    let hour = value.as_f64().filter(|hour| hour.fract() == 0.0)? as i64;
    HOURS.contains(&hour).then_some(hour)
}
