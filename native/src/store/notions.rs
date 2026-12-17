//! Which notion of the courses a question is about.

use std::cmp::Ordering;

use icu_normalizer::DecomposingNormalizer;
use serde_json::{Value, json};

use super::loose::{clean, fixed, held, list, once};
use super::mastery::marks;
use super::{Kept, Store, number};

pub struct Notion {
    pub id: String,
    pub label: String,
    /// How sure it is, up to 1.
    pub score: f64,
}

/// Short, but they mean something here.
const SHORT: [&str; 8] = ["exo", "exos", "eval", "dst", "bac", "nsi", "ses", "si"];
/// Words that say nothing.
const EMPTY: &str = " aide aider avec aux cree creer dans des donne du elle elles faire fais fait genere \
    generer ils les leur leurs mes mets moi mon nous pour que quel prepare preparer quelle quels quelles \
    sans ses sur tes toi ton tous tout toutes une vous ";
/// Words that say nothing of the subject.
const VAGUE: &str = " avec dans pour sans cette cela quoi comment pourquoi explique expliquer resume \
    resumer question cours document documents source sources quicknote qcm quiz flashcards ";

/// A notion that was found, and why.
#[derive(Clone)]
struct Match {
    id: String,
    kind: String,
    label: String,
    score: f64,
    reasons: Vec<&'static str>,
}

impl Store {
    /// The notion that `text` names best, if it names one.
    pub fn notion(&self, text: &str, subject: Option<&str>) -> Kept<Option<Notion>> {
        let found =
            self.matched(&terms(text), text, subject)?.0.into_iter().find(|found| found.kind == "concept");
        Ok(found.map(|found| Notion { id: found.id, label: found.label, score: found.score }))
    }

    /// The notions `text` names, the first first, and the subjects it was near of.
    fn matched(&self, terms: &[String], text: &str, subject: Option<&str>) -> Kept<(Vec<Match>, Vec<Match>)> {
        let likely: Vec<_> =
            terms.iter().filter(|term| term.len() >= 3).map(|term| format!("%{term}%")).collect();
        if likely.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let find = format!(
            "SELECT id, kind, label, payload_json FROM curriculum_nodes
                WHERE ({}) AND kind IN ('concept', 'section', 'subject')
                ORDER BY CASE kind WHEN 'concept' THEN 1 WHEN 'section' THEN 2 ELSE 3 END,
                    length(canonical_key) ASC, label ASC
                LIMIT 50",
            vec!["canonical_key LIKE ?"; likely.len()].join(" OR ")
        );
        let mut find = self.database.prepare(&find)?;
        let nodes = find
            .query_map(rusqlite::params_from_iter(likely), |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })?
            .collect::<Result<Vec<(String, String, String, String)>, _>>()?;

        let (said, subject) = (key(text), key(subject.unwrap_or_default()));
        let (mut matched, mut subjects) = (Vec::new(), Vec::new());
        for (id, kind, label, payload) in nodes {
            let payload: Value = serde_json::from_str(&payload).unwrap_or_default();
            let about = payload["subject"].as_str().filter(|about| !about.is_empty());
            let of = match about {
                Some(about) => key(about),
                None if kind == "subject" => key(&label),
                None => String::new(),
            };
            let (mut score, why) = score(&key(&label), &said, terms);
            let mut reasons = vec![why];
            if score > 0.0 && !subject.is_empty() && of.contains(&subject) {
                score = (score + 0.05).min(1.0);
                reasons.push("matiere correspondante");
            }
            if score >= 0.72 {
                let found = Match { id, kind, label, score, reasons };
                if found.kind == "subject" {
                    subjects.push(found.clone());
                }
                matched.push(found);
            }
        }
        matched.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| alphabetical(&a.label, &b.label)));
        matched.truncate(6);
        subjects.retain(|subject| matched.iter().any(|found| found.id == subject.id));
        Ok((matched, subjects))
    }

    /// What the courses hold around what `text` names, within these documents.
    pub fn around(&self, text: &str, subject: Option<&str>, control: &Value) -> Kept<Value> {
        let terms = terms(text);
        let mut around = json!({
            "schemaVersion": "curriculum-graph.v1",
            "status": if terms.is_empty() { "empty" } else { "ready" },
            "matchedNodes": [],
            "relatedNodes": [],
            "relatedDocuments": [],
            "subjectHints": [],
        });
        let (matched, subjects) = self.matched(&terms, text, subject)?;
        if matched.is_empty() {
            return Ok(around);
        }
        let ids: Vec<&str> = matched.iter().map(|found| &found.id[..]).collect();
        let find = format!(
            "SELECT source.document_id, documents.name AS document_name, MAX(source.confidence) AS confidence,
                COUNT(*) AS matched_nodes
            FROM curriculum_node_sources source JOIN documents ON documents.id = source.document_id
            WHERE source.node_id IN ({}) GROUP BY source.document_id, documents.name
            ORDER BY confidence DESC, matched_nodes DESC, document_name ASC",
            marks(ids.len())
        );
        let mut find = self.database.prepare(&find)?;
        let documents = find.query_map(rusqlite::params_from_iter(&ids), |row| {
            Ok(json!({
                "documentId": row.get::<_, String>(0)?,
                "documentName": row.get::<_, String>(1)?,
                "confidence": number(row.get(2)?),
                "matchedNodes": row.get::<_, i64>(3)?,
            }))
        })?;
        let mut documents = documents.collect::<Result<Vec<_>, _>>()?;
        let (pinned, excluded) = (list(&control["pinnedDocumentIds"]), list(&control["excludedDocumentIds"]));
        documents.retain(|held| {
            let id = &held["documentId"];
            !excluded.contains(id) && (pinned.is_empty() || pinned.contains(id))
        });
        documents.truncate(10);

        let within: Vec<&str> = documents.iter().filter_map(|held| held["documentId"].as_str()).collect();
        let nodes = if within.is_empty() { Vec::new() } else { self.beside(&ids, &within)? };
        let hints = subjects.iter().map(|subject| json!(subject.label));
        let hints = once(hints.chain(nodes.iter().map(|node| node["subject"].clone())), 6, 500);
        around["provenance"] = json!(self.proofs(&ids, &within)?);
        around["matchedNodes"] = matched
            .iter()
            .map(|found| {
                json!({
                    "nodeId": found.id,
                    "kind": found.kind,
                    "label": found.label,
                    "score": number(fixed(found.score, 3)),
                    "reasons": found.reasons,
                })
            })
            .collect();
        around["relatedNodes"] = json!(nodes);
        around["relatedDocuments"] = json!(documents);
        around["subjectHints"] = json!(hints);
        Ok(around)
    }

    /// The other notions of these documents.
    fn beside(&self, ids: &[&str], within: &[&str]) -> Kept<Vec<Value>> {
        let find = format!(
            "SELECT node.id, node.kind, node.label, node.payload_json, MAX(source.confidence) AS source_confidence,
                COUNT(*) AS document_count
            FROM curriculum_node_sources source JOIN curriculum_nodes node ON node.id = source.node_id
            WHERE source.document_id IN ({}) AND node.kind IN ('concept', 'section') AND node.id NOT IN ({})
            GROUP BY node.id ORDER BY document_count DESC, source_confidence DESC, node.label ASC LIMIT 12",
            marks(within.len()),
            marks(ids.len())
        );
        let mut find = self.database.prepare(&find)?;
        let nodes = find.query_map(rusqlite::params_from_iter(within.iter().chain(ids)), |row| {
            let payload: Value = serde_json::from_str(&row.get::<_, String>(3)?).unwrap_or_default();
            Ok(json!({
                "nodeId": row.get::<_, String>(0)?,
                "kind": row.get::<_, String>(1)?,
                "label": row.get::<_, String>(2)?,
                "confidence": number(fixed(row.get(4)?, 3)),
                "documentCount": row.get::<_, i64>(5)?,
                "subject": held(&payload["subject"]),
            }))
        })?;
        Ok(nodes.collect::<Result<_, _>>()?)
    }

    /// Where these documents speak of these notions.
    fn proofs(&self, ids: &[&str], within: &[&str]) -> Kept<Vec<Value>> {
        let find =
            "SELECT document_id, relation, page_number, chunk_id, confidence FROM curriculum_assertions
            WHERE source_node_id = ?1 OR target_node_id = ?1 ORDER BY confidence DESC, id ASC LIMIT 20";
        let mut find = self.database.prepare_cached(find)?;
        let mut proofs = Vec::new();
        for id in ids {
            let told = find.query_map([id], |row| {
                Ok(json!({
                    "documentId": row.get::<_, String>(0)?,
                    "relation": row.get::<_, String>(1)?,
                    "pageNumber": row.get::<_, Option<i64>>(2)?.filter(|page| *page != 0),
                    "chunkId": row.get::<_, Option<String>>(3)?.filter(|chunk| !chunk.is_empty()),
                    "confidence": number(row.get(4)?),
                }))
            })?;
            proofs.extend(told.collect::<Result<Vec<_>, _>>()?);
        }
        proofs.retain(|proof| proof["documentId"].as_str().is_some_and(|id| within.contains(&id)));
        proofs.truncate(12);
        Ok(proofs)
    }
}

/// How well a label is found in what was said, and why.
fn score(label: &str, said: &str, terms: &[String]) -> (f64, &'static str) {
    let words: Vec<&str> = label.split('-').filter(|word| word.len() >= 3).collect();
    let named = |word: &&&str| terms.iter().any(|term| term.contains(**word) || word.contains(term.as_str()));
    let found = words.iter().filter(named).count();
    if !label.is_empty() && said.contains(label) {
        (0.98, "libelle present dans la demande")
    } else if found > 0 && found == words.len() {
        (0.9, "tous les termes du libelle correspondent")
    } else if found > 0 {
        let share = (found as f64 / words.len() as f64 * 0.2).min(0.2);
        (0.62 + share, "correspondance partielle du libelle")
    } else {
        (0.0, "")
    }
}

/// What to look for: the beginning of the text as it is, then its words.
fn terms(text: &str) -> Vec<String> {
    let mut terms = vec![key(&clean(&json!(text), 160))];
    for word in words(text) {
        if word.len() >= 3 && !among(VAGUE, &word) && terms[0] != word {
            terms.push(word);
        }
    }
    terms.retain(|term| !term.is_empty());
    terms.truncate(12);
    terms
}

/// The words of a text that mean something, each once and plain: the first of them.
pub fn words(text: &str) -> Vec<String> {
    let plain = plain(text);
    let mut words: Vec<String> = Vec::new();
    for word in plain.split(|c: char| !c.is_ascii_alphanumeric()) {
        let figures = word.len() >= 2 && word.bytes().all(|byte| byte.is_ascii_digit());
        let counts = word.len() >= 4 || figures || SHORT.contains(&word);
        if counts && !among(EMPTY, word) && !words.iter().any(|known| known == word) {
            words.push(word.into());
        }
    }
    words.truncate(24);
    words
}

pub fn among(words: &str, word: &str) -> bool {
    words.contains(&format!(" {word} "))
}

/// Without capitals nor accents.
pub fn plain(text: &str) -> String {
    let bare = DecomposingNormalizer::new_nfd().normalize(text).into_owned();
    bare.chars().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).collect::<String>().to_lowercase()
}

/// The words of a label joined by dashes, as the notions are filed.
fn key(text: &str) -> String {
    let plain = plain(&clean(&json!(text), 240));
    let words = plain.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty());
    words.collect::<Vec<_>>().join("-")
}

/// As in a dictionary, where no two notions are spelled with the same letters.
pub fn alphabetical(a: &str, b: &str) -> Ordering {
    let rank = |c: char| (if c.is_alphabetic() { 2 } else { u8::from(c.is_numeric()) }, c);
    let letters = |text: &str| plain(text).chars().map(rank).collect::<Vec<_>>();
    letters(a).cmp(&letters(b))
}
