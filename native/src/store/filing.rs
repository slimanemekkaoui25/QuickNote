//! The passages of a document as the server cuts them to look for them later: the same pieces, the
//! same names and the same fingerprints, so that both find what the other filed. Lengths are counted
//! as JavaScript counts them, in halves of the rarest characters.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use super::loose::{amount, length, text, trim, truthy};
use super::{notions::plain, number};
use crate::sha1;

/// The longest passage, and what two passages that follow each other share.
const LONGEST: usize = 1500;
const SHARED: usize = 220;
/// The most passages of one document.
const MOST: usize = 450;

/// What JavaScript takes for a space, a letter of a word and a figure.
const SPACE: &str =
    r"[\t\n\x0B\x0C\r \x{a0}\x{1680}\x{2000}-\x{200a}\x{2028}\x{2029}\x{202f}\x{205f}\x{3000}\x{feff}]";

/// An expression as JavaScript reads it, without its `u` flag.
pub(crate) fn scripted(text: &str) -> Regex {
    let text = text
        .replace(r"\s", SPACE)
        .replace(r"\w", "[A-Za-z0-9_]")
        .replace(r"\d", "[0-9]")
        .replace(r"\b", r"(?-u:\b)");
    Regex::new(&text).expect("a known expression")
}

macro_rules! script {
    ($text:expr) => {{
        static PATTERN: LazyLock<Regex> = LazyLock::new(|| scripted($text));
        &*PATTERN
    }};
}

/// `String(value || "").replace(/\s+/g, " ").trim()`, then cut and trimmed again.
pub(crate) fn line(value: &Value, most: usize) -> String {
    trim(&super::loose::clean(value, most)).to_string()
}

/// The lines of a text without what ends them needlessly.
fn lines(text: &str) -> String {
    let text = script!(r"\r\n?").replace_all(text, "\n");
    let text = script!(r"[ \t]+\n").replace_all(&text, "\n");
    let text = script!(r"\n{4,}").replace_all(&text, "\n\n\n");
    trim(&text).to_string()
}

fn fold(text: &str) -> String {
    plain(&line(&json!(text), usize::MAX))
}

/// The title a line gives to what follows it, if it is one.
fn title(line_: &str) -> String {
    let said = trim(line_);
    if let Some(found) = script!(r"^#{1,5}\s+(.+)$").captures(said) {
        let bare = script!(r"#+\s*$").replace_all(&found[1], "");
        return line(&json!(bare), 120);
    }
    const CHAPTER: &str = r"^(?i:chapitre|chapter|partie|section|sequence|séquence)\s+[\w\dIVXLC .:'’,-]+$";
    if script!(CHAPTER).is_match(said) {
        return line(&json!(said), 120);
    }
    let words = said.split(super::loose::space).filter(|word| !word.is_empty()).count();
    if script!(r"^[A-ZÀ-ÖØ-Þ0-9][A-ZÀ-ÖØ-Þ0-9 '’:-]{6,90}$").is_match(said) && words <= 12 {
        return line(&json!(said), 120);
    }
    String::new()
}

/// What a piece of text is.
fn kind(said: &str) -> &'static str {
    let value = trim(said);
    if value.is_empty() {
        return "paragraph";
    }
    if !title(value.split('\n').next().unwrap_or_default()).is_empty() && length(value) <= 180 {
        return "heading";
    }
    if script!(r"(?m)^\s*(?:[-*•]|\d+[.)])\s+").is_match(value) {
        return "list";
    }
    const DEFINED: &str = r"\b(definition|définition|propriete|propriété|theoreme|théorème|lemme)\b";
    if script!(DEFINED).is_match(&fold(value)) {
        return "definition";
    }
    let written = script!(r"(?:\$\$?[^$]+\$\$?|\\\(|\\\[|[∫√∞≤≥≈≠Σπ])").is_match(value)
        || script!(r"(?m)^[A-Za-z0-9_().^+\-*/\s]+=\s*[A-Za-z0-9_().^+\-*/\s]+$").is_match(value);
    if written { "formula" } else { "paragraph" }
}

/// Where `needle` last begins at `from` or before, as `lastIndexOf` says.
fn last(units: &[u16], needle: &str, from: usize) -> i64 {
    let needle: Vec<u16> = needle.encode_utf16().collect();
    if needle.len() > units.len() {
        return -1;
    }
    let start = from.min(units.len() - needle.len());
    (0..=start).rev().find(|at| units[*at..*at + needle.len()] == needle[..]).map_or(-1, |at| at as i64)
}

/// A text in pieces short enough, each beginning a little before the last one ended.
fn pieces(said: &str) -> Vec<String> {
    let cleaned = lines(said);
    if cleaned.is_empty() {
        return Vec::new();
    }
    let units: Vec<u16> = cleaned.encode_utf16().collect();
    if units.len() <= LONGEST {
        return vec![cleaned];
    }
    let mut out = Vec::new();
    let mut cursor = 0usize;
    while cursor < units.len() {
        let mut end = units.len().min(cursor + LONGEST);
        if end < units.len() {
            let at = last(&units, "\n\n", end).max(last(&units, ". ", end)).max(last(&units, "; ", end));
            if at > cursor as i64 + 500 {
                end = at as usize + 1;
            }
        }
        let piece = String::from_utf16_lossy(&units[cursor..end]);
        let piece = trim(&piece);
        if !piece.is_empty() {
            out.push(piece.to_string());
        }
        if end >= units.len() {
            break;
        }
        cursor = (cursor + 1).max(end.saturating_sub(SHARED));
    }
    out
}

/// A piece, under the title it falls under.
struct Part {
    text: String,
    section: String,
    kind: &'static str,
}

/// A text in blocks, one for each title, list, formula or definition, then in pieces.
fn parts(said: &str, otherwise: &str) -> Vec<Part> {
    let cleaned = lines(said);
    if cleaned.is_empty() {
        return Vec::new();
    }
    let mut blocks: Vec<Part> = Vec::new();
    let mut section = line(&json!(otherwise), 120);
    let mut buffer: Vec<&str> = Vec::new();
    let mut buffered = "";
    let mut flush = |buffer: &mut Vec<&str>, buffered: &mut &'static str, section: &mut String| {
        let block = trim(&buffer.join("\n")).to_string();
        let kind_ = if buffered.is_empty() { kind(&block) } else { *buffered };
        buffer.clear();
        *buffered = "";
        if block.is_empty() {
            return;
        }
        let heading = title(block.split('\n').next().unwrap_or_default());
        if !heading.is_empty() {
            *section = heading.clone();
        }
        let named = [section.as_str(), heading.as_str(), otherwise].into_iter().find(|name| !name.is_empty());
        blocks.push(Part { text: block, section: named.unwrap_or_default().into(), kind: kind_ });
    };
    for each in cleaned.split('\n') {
        let trimmed = trim(each);
        if trimmed.is_empty() {
            flush(&mut buffer, &mut buffered, &mut section);
            continue;
        }
        let heading = title(trimmed);
        if !heading.is_empty() {
            flush(&mut buffer, &mut buffered, &mut section);
            section = heading;
            buffer = vec![trimmed];
            buffered = "heading";
            continue;
        }
        let kind_ = kind(trimmed);
        if !buffered.is_empty() && kind_ != buffered && ["list", "formula", "definition"].contains(&kind_) {
            flush(&mut buffer, &mut buffered, &mut section);
        }
        buffer.push(each);
        if buffered.is_empty() {
            buffered = kind_;
        }
    }
    flush(&mut buffer, &mut buffered, &mut section);
    if blocks.is_empty() {
        blocks.push(Part { text: cleaned, section: otherwise.into(), kind: "paragraph" });
    }
    let mut out = Vec::new();
    for block in blocks {
        for (at, piece) in pieces(&block.text).into_iter().enumerate() {
            let section = if block.section.is_empty() { otherwise } else { &block.section };
            let kind_ = if at > 0 && block.kind == "heading" { "paragraph" } else { block.kind };
            out.push(Part { text: piece, section: section.into(), kind: kind_ });
        }
    }
    out
}

/// The chapter a text is about, or the name of its document.
fn chapter(document: &Value, said: &str) -> String {
    let heading = script!(r"(?mR)^\s*#{1,4}\s+(.+)$").captures(said).map(|found| found[1].to_string());
    let heading = heading.or_else(|| {
        let named = script!(r"(?i:chapitre|chapter)\s+([\w\dIVXLC .:-]+)").find(said);
        named.map(|found| found.as_str().to_string())
    });
    let title = heading.map(Value::String).unwrap_or_else(|| {
        let named = [&document["chapter"], &document["name"]].into_iter().find(|value| truthy(value));
        named.cloned().unwrap_or_else(|| json!("Document"))
    });
    line(&title, 120)
}

/// `left || right`.
fn or(left: &Value, right: Value) -> Value {
    if truthy(left) { left.clone() } else { right }
}

/// Whether an AI wrote it, rather than the student.
fn by_ai(document: &Value) -> bool {
    truthy(&document["generatedByAi"]) || document["source"] == "ai" || truthy(&document["artifactType"])
}

/// A passage, as it is filed.
#[derive(Debug, Clone, PartialEq)]
pub struct Passage {
    pub id: String,
    pub index: usize,
    pub text: String,
    pub hash: String,
    pub metadata: Value,
    pub priority: i64,
}

impl Passage {
    /// As the server writes it down, to compare both.
    pub fn shown(&self) -> Value {
        json!({
            "chunkId": self.id,
            "chunkIndex": self.index,
            "text": self.text,
            "contentHash": self.hash,
            "metadata": self.metadata,
            "sourcePriority": self.priority,
        })
    }
}

/// The passages of a document: its own when it has some, else those of its pages, else its text.
pub fn passages(document: &Value) -> Vec<Passage> {
    let id = text(&document["id"]);
    let kind_ = or(&document["documentKind"], json!("text"));
    let sources: Vec<Value> = match (document["chunks"].as_array(), document["pages"].as_array()) {
        (Some(chunks), _) if !chunks.is_empty() => chunks.clone(),
        (_, Some(pages)) if !pages.is_empty() => pages
            .iter()
            .enumerate()
            .map(|(at, page)| {
                let number_ = or(&page["pageNumber"], json!(at + 1));
                json!({
                    "id": format!("{id}:p{}", text(&number_)),
                    "pageNumber": number_,
                    "text": or(&page["text"], or(&page["content"], json!(""))),
                    "kind": kind_,
                })
            })
            .collect(),
        _ => {
            let named = if id.is_empty() { "document" } else { &id };
            let said = or(&document["extractedText"], or(&document["text"], json!("")));
            vec![json!({ "id": format!("{named}:text"), "pageNumber": 1, "text": said, "kind": kind_ })]
        }
    };

    let mut out: Vec<Passage> = Vec::new();
    for source in &sources {
        let said = text(&or(&source["text"], or(&source["content"], json!(""))));
        let otherwise = match truthy(&source["sectionTitle"]) {
            true => text(&source["sectionTitle"]),
            false => chapter(document, &said),
        };
        let parts = parts(&said, &otherwise);
        for (at, part) in parts.iter().enumerate() {
            let page = or(&source["pageNumber"], or(&source["page"], json!(1)));
            let page = amount(&page).filter(|page| *page != 0.0).unwrap_or(1.0);
            let page_ = number(page);
            let named =
                |otherwise: String| if truthy(&source["id"]) { text(&source["id"]) } else { otherwise };
            let name = match parts.len() > 1 {
                true => format!("{}:r{}", named(format!("{id}:p{page_}")), at + 1),
                false => named(format!("{id}:p{page_}:c{}", out.len() + 1)),
            };
            let section =
                line(&json!([&part.section, &otherwise].into_iter().find(|name| !name.is_empty())), 120);
            let section = if section.is_empty() { String::new() } else { section };
            let added = ["uploadedAt", "contentUpdatedAt", "syncedAt"].iter().map(|field| &document[*field]);
            let added = added.into_iter().find(|value| truthy(value)).cloned().unwrap_or_default();
            let mut metadata = json!({
                "documentId": document["id"],
                "documentName": or(&document["name"], json!("Document")),
                "subject": or(&document["subject"], Value::Null),
                "chapter": if section.is_empty() { chapter(document, &part.text) } else { section.clone() },
                "sectionTitle": if section.is_empty() { Value::Null } else { json!(section) },
                "blockType": part.kind,
                "addedAt": added,
                "pageNumber": page_,
                "source": or(&document["source"], json!("manual")),
                "sourceType": if by_ai(document) { "ai" } else { "manual" },
                "origin": or(&document["origin"], Value::Null),
                "kind": or(&source["kind"], kind_.clone()),
                "extractionMethod": or(&source["extractionMethod"], or(&document["extractionMethod"], json!("unknown"))),
                "chunkIndex": out.len(),
                "neighborChunkIds": [],
            });
            // JSON leaves out what is not there at all.
            if document.get("id").is_none() {
                metadata.as_object_mut().map(|fields| fields.shift_remove("documentId"));
            }
            let priority = if by_ai(document) { 2 } else { 3 };
            out.push(Passage {
                id: name,
                index: out.len(),
                text: part.text.clone(),
                hash: String::new(),
                metadata,
                priority,
            });
        }
    }
    out.truncate(MOST);
    let pages: Vec<Value> = out.iter().map(|passage| passage.metadata["pageNumber"].clone()).collect();
    let names: Vec<String> = out.iter().map(|passage| passage.id.clone()).collect();
    for (at, passage) in out.iter_mut().enumerate() {
        let mut near = Vec::new();
        if at > 0 && pages[at - 1] == pages[at] {
            near.push(json!(names[at - 1]));
        }
        if at + 1 < pages.len() && pages[at + 1] == pages[at] {
            near.push(json!(names[at + 1]));
        }
        passage.index = at;
        passage.metadata["chunkIndex"] = json!(at);
        passage.metadata["neighborChunkIds"] = json!(near);
        passage.hash = sha1::hex(format!("{}\n{}", passage.text, passage.metadata).as_bytes());
    }
    out
}

/// What all the passages of a document make together, to know whether it changed.
pub fn fingerprint(document: &Value, passages: &[Passage]) -> String {
    if truthy(&document["contentFingerprint"]) {
        return text(&document["contentFingerprint"]);
    }
    let whole: Vec<String> =
        passages.iter().map(|passage| format!("{}:{}", passage.id, passage.hash)).collect();
    sha1::hex(whole.join("\n").as_bytes())
}
