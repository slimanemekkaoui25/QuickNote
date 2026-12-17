//! What the automatic reading of a page was not sure of, as the server tells it.

use serde::{Deserialize, Serialize};

use crate::controls::{many, plural};

/// A document with passages that were hard to read.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Doubt {
    pub document_id: String,
    pub document_name: String,
    pub subject: Option<String>,
    pub zone_count: usize,
    pub unresolved_count: usize,
}

impl Doubt {
    pub fn says(&self) -> String {
        let state = match (self.unresolved_count, self.zone_count) {
            (0, count) => format!("{} relu{}", many(count, "passage"), plural(count)),
            (left, count) if left == count => format!("{} à relire", many(left, "passage")),
            (left, count) => format!("{} à relire sur {count}", many(left, "passage")),
        };
        match self.subject.as_deref().filter(|subject| !subject.is_empty()) {
            Some(subject) => format!("{subject}, {state}"),
            None => state,
        }
    }
}

/// Where a passage is, in shares of the sides of its page.
#[derive(Debug, Clone, Copy, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Zone {
    pub id: String,
    pub page_number: u32,
    pub geometry: Option<Place>,
    pub latest_ocr_text: String,
    pub correction_text: String,
    pub error_type: String,
    /// « pending », « in_progress », « corrected » or « ignored ».
    pub status: String,
    pub resolution_kind: Option<String>,
    pub metadata: Details,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Details {
    pub alternatives: Vec<Other>,
}

/// What another reading made of it.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Other {
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    /// The text given is the right one.
    Validate,
    /// What was read was right.
    MarkCorrect,
    MarkIllegible,
    Ignore,
}

impl Zone {
    pub fn decided(&self) -> bool {
        matches!(self.status.as_str(), "corrected" | "ignored")
    }

    /// What it says so far.
    pub fn text(&self) -> &str {
        if self.correction_text.trim().is_empty() { &self.latest_ocr_text } else { &self.correction_text }
    }

    /// Its place, or the whole page when it is not known.
    pub fn place(&self) -> Place {
        let whole = Place { x: 0.0, y: 0.0, width: 1.0, height: 1.0 };
        let Some(place) = self.geometry else { return whole };
        if !(place.width > 0.0 && place.height > 0.0) {
            return whole;
        }
        let (x, y) = (place.x.clamp(0.0, 0.99), place.y.clamp(0.0, 0.99));
        Place { x, y, width: place.width.min(1.0 - x), height: place.height.min(1.0 - y) }
    }

    /// The other readings that say something else, without saying the same twice.
    pub fn others(&self) -> Vec<&str> {
        let mut others: Vec<&str> = Vec::new();
        for other in &self.metadata.alternatives {
            let text = other.text.trim();
            if !text.is_empty() && text != self.latest_ocr_text.trim() && !others.contains(&text) {
                others.push(text);
            }
        }
        others.truncate(3);
        others
    }

    pub fn why(&self) -> &'static str {
        match self.error_type.as_str() {
            "empty-detection" => "Rien n'a été reconnu",
            "uncertain-characters" => "Des lettres incertaines",
            "incoherent-text" => "Un texte incohérent",
            "incomplete-text" => "Un texte incomplet",
            "page-unreadable" => "Une page illisible",
            "engine-disagreement" => "Des lectures contradictoires",
            "implausible-text" => "Un texte peu probable",
            "handwriting-review" => "De l'écriture à vérifier",
            "handwriting-difficult" => "De l'écriture difficile à lire",
            "handwriting-illegible" => "De l'écriture sans doute illisible",
            _ => "Une lecture peu sûre",
        }
    }

    /// What was decided, in words.
    pub fn verdict(&self) -> Option<&'static str> {
        Some(match (self.status.as_str(), self.resolution_kind.as_deref()) {
            ("ignored", _) => "Ignoré",
            ("corrected", Some("accepted")) => "Jugé juste",
            ("corrected", _) if self.correction_text == self.latest_ocr_text => "Jugé juste",
            ("corrected", _) if self.correction_text == "[illisible]" => "Marqué illisible",
            ("corrected", _) => "Corrigé",
            _ => return None,
        })
    }

    /// Shows what was just decided before the server says it too.
    pub fn decide(&mut self, verdict: Verdict, text: &str) {
        let (status, kind) = match verdict {
            Verdict::Ignore => ("ignored", "ignored"),
            Verdict::MarkCorrect => ("corrected", "accepted"),
            _ => ("corrected", "correction"),
        };
        (self.status, self.resolution_kind) = (status.into(), Some(kind.into()));
        self.correction_text = match verdict {
            Verdict::MarkCorrect => self.latest_ocr_text.clone(),
            Verdict::MarkIllegible => "[illisible]".into(),
            _ => text.into(),
        };
    }
}

/// A document on the bench, with its passages.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Bench {
    pub document: Seen,
    pub zones: Vec<Zone>,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Seen {
    pub pages: Vec<Turned>,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Turned {
    /// In degrees, to be read.
    pub rotation: f32,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_passage_is_read_whatever_it_lacks() {
        let zone: Zone = serde_json::from_value(json!({
            "id": "z", "pageNumber": 2, "geometry": null, "latestOcrText": "abc", "correctionText": "",
            "errorType": "low-confidence", "status": "pending", "resolutionKind": null,
            "metadata": { "alternatives": [{ "text": "abc" }, { "text": "abd", "score": 0.2 }, { "text": "abd" }] },
        }))
        .unwrap();
        assert_eq!((zone.text(), zone.others(), zone.decided()), ("abc", vec!["abd"], false));
        assert_eq!(zone.place().width, 1.0);
        let beyond = Place { x: 0.9, y: -1.0, width: 0.5, height: 0.2 };
        let place = Zone { geometry: Some(beyond), ..Zone::default() }.place();
        assert!((place.x + place.width - 1.0).abs() < 1e-6 && place.y == 0.0);
    }

    #[test]
    fn a_decision_is_shown_as_the_server_will_say_it() {
        let mut zone = Zone { latest_ocr_text: "lu".into(), status: "pending".into(), ..Zone::default() };
        zone.decide(Verdict::Validate, "bon");
        assert_eq!((zone.verdict(), zone.text()), (Some("Corrigé"), "bon"));
        zone.decide(Verdict::Validate, "lu");
        assert_eq!(zone.verdict(), Some("Jugé juste"));
        zone.decide(Verdict::MarkCorrect, "bon");
        assert_eq!((zone.verdict(), zone.text()), (Some("Jugé juste"), "lu"));
        zone.decide(Verdict::MarkIllegible, "bon");
        assert_eq!(zone.verdict(), Some("Marqué illisible"));
        zone.decide(Verdict::Ignore, "");
        assert_eq!(zone.verdict(), Some("Ignoré"));
    }

    #[test]
    fn a_document_says_what_is_left() {
        let doubt = |left, count| Doubt { unresolved_count: left, zone_count: count, ..Doubt::default() };
        assert_eq!(doubt(2, 2).says(), "2 passages à relire");
        assert_eq!(doubt(1, 4).says(), "1 passage à relire sur 4");
        assert_eq!(doubt(0, 1).says(), "1 passage relu");
    }
}
