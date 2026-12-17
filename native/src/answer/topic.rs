//! What a request is about: from its words, or else from what came before and what was found.

use serde_json::{Value, json};

use crate::store::loose::{clean, cut, list, pattern, text, trim};
use crate::store::plain;

const OTHERWISE: &str = "les notions principales";

/// Words that name no notion.
const VAGUE: [&str; 44] = [
    "analyse",
    "bibliotheque",
    "cela",
    "ceci",
    "chapitre",
    "chapitres",
    "complet",
    "complete",
    "complets",
    "completes",
    "contenu",
    "continue",
    "cours",
    "dernier",
    "derniers",
    "dessus",
    "document",
    "documents",
    "encore",
    "entier",
    "entiere",
    "ensemble",
    "integralite",
    "meme",
    "merci",
    "notion",
    "notions",
    "partir",
    "precedent",
    "precedente",
    "principal",
    "principaux",
    "principale",
    "principales",
    "source",
    "sources",
    "sujet",
    "support",
    "supports",
    "tous",
    "toute",
    "toutes",
    "urgent",
    "urgents",
];

fn one_line(said: &str) -> String {
    clean(&json!(said), usize::MAX)
}

/// What is asked, without the words that ask for it.
pub fn of_message(message: &str) -> String {
    let said = one_line(message);
    let said = pattern!(
        r"(?i)^(prépare-moi|prepare-moi|fais-moi|genere|génère|cree|crée|explique-moi|explique|resume|résume|interroge-moi|aide-moi)\s*"
    )
    .replace(&said, "");
    let said = pattern!(
        r"(?i)\b(un|une|des|de|du|la|le|les|qcm|quiz|flashcards|fiche|revision|révision|exercices|entrainement|entraînement|mini-cours|cours)\b"
    )
    .replace_all(&said, " ");
    let said = pattern!(r"[.!]+$").replace(&said, "");
    let said = pattern!(r"\s+").replace_all(&said, " ");
    let said = cut(trim(&said), 140).to_string();
    if said.is_empty() { OTHERWISE.into() } else { said }
}

/// Whether it names a notion.
fn specific(said: &str) -> bool {
    plain(&one_line(said))
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| word.len() >= 4 && !VAGUE.contains(&word))
}

fn candidate(said: &str) -> String {
    let said = one_line(said);
    let said = pattern!(
        r"(?i)^(pr(?:e|é)pare-moi|fais-moi|g(?:e|é)n(?:e|è)re|cr(?:e|é)e|explique-moi|explique|r(?:e|é)sume|interroge-moi|aide-moi)\s*"
    )
    .replace(&said, "");
    let said = pattern!(
        r"(?i)\b(qcm|quiz|flashcards?|fiche|r(?:e|é)vision|exercices?|entra(?:i|î)nement|mini-cours)\b"
    )
    .replace_all(&said, " ");
    let said = pattern!(r"[.!]+$").replace(&said, "");
    let said = pattern!(r"\s+").replace_all(&said, " ");
    cut(trim(&said), 140).to_string()
}

/// The name of a document, as a topic.
fn of_document(name: &str) -> String {
    let said = one_line(name);
    let said = pattern!(r"(?i)\.(pdf|docx?|pptx?|xlsx?|odt|ods|odp|txt|md)$").replace(&said, "");
    let said = pattern!(r"[_-]+").replace_all(&said, " ");
    let said = pattern!(r"\s+").replace_all(&said, " ");
    cut(trim(&said), 140).to_string()
}

/// The topic: the one asked if it names a notion, or else the last one asked, or else what was found.
pub fn resolved(asked: &str, packet: &Value, summary: &Value, history: &[Value]) -> String {
    if specific(asked) {
        return cut(&one_line(asked), 140).to_string();
    }
    let recent = &history[history.len().saturating_sub(8)..];
    for entry in recent.iter().rev().filter(|entry| entry["role"] == "user") {
        let said = [&entry["text"], &entry["content"]].into_iter().map(text).find(|said| !said.is_empty());
        let found = candidate(&said.unwrap_or_default());
        if specific(&found) {
            return found;
        }
    }
    let items = list(&packet["items"]);
    for item in items {
        let section = cut(&one_line(&text(&item["sectionTitle"])), 140).to_string();
        if specific(&section) {
            return section;
        }
    }
    let notions =
        list(&summary["curriculumGraph"]["matchedNodes"]).iter().chain(list(&summary["conceptLinks"]));
    for entry in notions {
        let said = match entry {
            Value::String(said) => said.clone(),
            _ => ["label", "title", "concept", "sectionTitle"]
                .into_iter()
                .map(|field| text(&entry[field]))
                .find(|said| !said.is_empty())
                .unwrap_or_default(),
        };
        let found = cut(&one_line(&said), 140).to_string();
        if specific(&found) {
            return found;
        }
    }
    for item in items {
        let name =
            [&item["documentName"], &item["sourceRef"]].into_iter().map(text).find(|said| !said.is_empty());
        let found = of_document(&name.unwrap_or_default());
        if specific(&found) {
            return found;
        }
    }
    let hints = list(&summary["subjectHints"]).iter().filter_map(Value::as_str).find(|hint| specific(hint));
    hints.map_or_else(|| OTHERWISE.into(), String::from)
}

/// The title of a support written in the chat.
pub fn title(kind: &str, subject: Option<&str>, topic: &str) -> String {
    let prefix = match kind {
        "revision_sheet" => "Fiche",
        "summary" => "Résumé",
        "flashcards" => "Flashcards",
        "quiz" => "QCM",
        "exercise_set" => "Exercices",
        "mini_course" => "Mini-cours",
        _ => "Génération",
    };
    let subject = subject.filter(|subject| !subject.is_empty()).unwrap_or("Révision");
    let topic = if topic.is_empty() { "notions" } else { topic };
    format!("{prefix} - {subject} - {topic}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_topic_is_what_is_asked_without_the_asking() {
        assert_eq!(of_message("Fais-moi un QCM sur les suites géométriques."), "sur suites géométriques");
        assert_eq!(of_message("Explique-moi la photosynthèse !"), "photosynthèse");
        assert_eq!(of_message("Fais-moi des flashcards"), OTHERWISE);
        let history = [json!({ "role": "user", "text": "Fiche sur les dérivées" })];
        assert_eq!(resolved("sur les notions", &json!({}), &json!({}), &history), "sur les dérivées");
        assert_eq!(resolved("le cours", &json!({}), &json!({}), &[]), OTHERWISE);
        assert_eq!(title("quiz", None, ""), "QCM - Révision - notions");
    }
}
