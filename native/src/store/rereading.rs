//! The documents worth reading again before the chat answers: those that fit the request and were
//! read badly. The server chose them so, among those the search found.

use serde_json::Value;

use super::documents::made_by_ai;
use super::loose::{length, pattern, text, trim};
use super::{Kept, Store, plain};

/// Words found in any page of a course that was read well.
const COMMON: [&str; 33] = [
    "avec",
    "dans",
    "pour",
    "les",
    "des",
    "une",
    "un",
    "est",
    "sont",
    "exercice",
    "exercices",
    "énoncé",
    "enonce",
    "solution",
    "corrigé",
    "corrige",
    "déterminer",
    "determiner",
    "calculer",
    "montrer",
    "justifier",
    "question",
    "coordonnées",
    "coordonnees",
    "fonction",
    "suite",
    "triangle",
    "droite",
    "point",
    "vecteur",
    "chapitre",
    "méthode",
    "methode",
];

/// How a document is to be read again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Again {
    /// By its text, with the reader of the server.
    Text,
    /// As pictures, by an AI.
    Pictures,
}

impl Store {
    /// Among `ids`, those to read again this way, the best fitting first.
    pub fn to_reread(
        &self,
        ids: &[String],
        query: &str,
        subject: Option<&str>,
        again: Again,
    ) -> Kept<Vec<String>> {
        let subject = subject.filter(|subject| !subject.is_empty());
        let terms = terms(&format!("{} {query}", subject.unwrap_or_default()));
        if again == Again::Text && terms.is_empty() && subject.is_none() {
            return Ok(Vec::new());
        }
        let mut found: Vec<(usize, u32, String)> = Vec::new();
        let courses = self.courses()?;
        let within = courses.iter().filter(|course| ids.contains(&course.id));
        for (at, course) in within.enumerate() {
            let Ok(document) = self.document(&course.id) else { continue };
            if made_by_ai(&document) || marker(&document["artifactType"]) == "manual-course" {
                continue;
            }
            let field = |name: &str| text(&document[name]);
            let about = plain(&format!("{} {} {}", field("subject"), field("name"), field("origin")));
            let mut score = 0;
            if subject.is_some_and(|subject| about.contains(&plain(subject))) {
                score += 8;
            }
            score += 4 * terms.iter().filter(|term| about.contains(term.as_str())).count() as u32;
            let status = field("extractionStatus");
            let weak = status == "failed" || status == "weak";
            let wanted = match again {
                Again::Text => weak || pdf(&document) && needs_reading(&field("extractedText")),
                Again::Pictures => weak || document["textLength"].as_f64().is_none_or(|length| length == 0.0),
            };
            if score > 0 && wanted {
                found.push((at, score, course.id.clone()));
            }
        }
        found.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        found.truncate(if again == Again::Text { 3 } else { 1 });
        Ok(found.into_iter().map(|(_, _, id)| id).collect())
    }
}

fn marker(value: &Value) -> String {
    let said = plain(&text(value));
    trim(&pattern!(r"\s+").replace_all(&said, " ")).to_string()
}

fn terms(said: &str) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    for term in plain(said).split(|c: char| !c.is_ascii_alphanumeric()) {
        let figures = term.len() >= 2 && term.bytes().all(|byte| byte.is_ascii_digit());
        if (term.len() >= 4 || figures) && !terms.iter().any(|known| known == term) {
            terms.push(term.into());
        }
    }
    terms.truncate(18);
    terms
}

fn pdf(document: &Value) -> bool {
    let mime = text(&document["mime"]).to_lowercase();
    mime == "application/pdf"
        || (mime.is_empty() || mime == "application/octet-stream")
            && text(&document["name"]).to_lowercase().ends_with(".pdf")
}

/// Whether the text a PDF gave is too short, or too garbled, to be what it says.
pub fn needs_reading(said: &str) -> bool {
    let said = plain(said);
    if length(trim(&said)) < 80 {
        return true;
    }
    let words: Vec<&str> = pattern!(r"\p{L}{3,}").find_iter(&said).map(|found| found.as_str()).collect();
    if words.len() < 12 && length(&said) > 250 {
        return true;
    }
    let common = COMMON.iter().filter(|word| {
        let word = plain(word);
        said.match_indices(&word).any(|(at, _)| {
            let before =
                said[..at].chars().next_back().is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
            let after =
                said[at + word.len()..].chars().next().is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
            before && after
        })
    });
    let common = common.count();
    let garbled = words
        .iter()
        .filter(|word| length(word) >= 7 && !word.contains(['a', 'e', 'i', 'o', 'u', 'y']))
        .count();
    words.len() > 20 && (common < 2 || garbled >= 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_garbled_pdf_is_read_again() {
        assert!(needs_reading("Trop court."));
        let good = "Exercice 1. Dans cette question, on considère la fonction f définie pour tout réel x. \
            Calculer sa dérivée puis montrer que la suite est croissante. Justifier avec la méthode du cours \
            et déterminer les coordonnées du point d'intersection avec la droite.";
        assert!(!needs_reading(good));
        let garbled = "xqzrtpl bnmkjhg wrtzpqd ".repeat(10);
        assert!(needs_reading(&garbled));
    }
}
