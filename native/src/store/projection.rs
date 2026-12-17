//! What a document teaches, as the server draws it in the graph of the courses: the document, its
//! subject, its sections and the notions it names, and how they hold together. The same names and
//! the same fingerprint, so that both find what the other drew.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::filing::{Passage, line, passages, scripted};
use super::loose::{amount, length, list, round, text, truthy};
use super::{notions::plain, number};

pub const VERSION: &str = "curriculum-graph.v1";
const MOST_NOTIONS: usize = 6;
const MOST_PAGES: usize = 12;
const MOST_PASSAGES: usize = 16;
const MOST_REASONS: usize = 8;
/// Words that name no notion of their own.
const GENERIC: [&str; 19] = [
    "bonne-reponse",
    "chapitre",
    "conclusion",
    "cours",
    "definition",
    "document",
    "explication",
    "fiche",
    "flashcards",
    "introduction",
    "notes",
    "partie",
    "qcm",
    "question",
    "questions",
    "quiz",
    "resume",
    "section",
    "source",
];

macro_rules! script {
    ($text:expr) => {{
        static PATTERN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| scripted($text));
        &*PATTERN
    }};
}

/// `cleanLabel`: one line, cut.
fn label(value: &Value, most: usize) -> String {
    super::loose::clean(value, most)
}

/// The words of a label joined by dashes, as the graph files it.
pub fn key(value: &Value) -> String {
    let plain = plain(&label(value, 240));
    let words = plain.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty());
    words.collect::<Vec<_>>().join("-")
}

/// A name made of what it is.
fn named(prefix: &str, parts: &[String]) -> String {
    format!("{prefix}:{}", &super::loose::hashed(&parts.join("\u{1f}"))[..24])
}

/// What the graph can say, or why not.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub code: &'static str,
    pub text: &'static str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub id: String,
    pub kind: &'static str,
    pub key: String,
    pub label: String,
    pub payload: Value,
    pub confidence: f64,
    pub pages: Vec<f64>,
    pub passages: Vec<String>,
    pub reasons: Vec<String>,
}

impl Node {
    pub fn new(kind: &'static str, label_: &Value, key_: &Value, payload: Value) -> Result<Node, Refusal> {
        let (clean, canonical) = (label(label_, 160), key(key_));
        if clean.is_empty() || canonical.is_empty() {
            return Err(Refusal {
                code: "CURRICULUM_NODE_INVALID",
                text: "Curriculum node label is required.",
            });
        }
        Ok(Node {
            id: named("cur-node", &[kind.into(), canonical.clone()]),
            kind,
            key: canonical,
            label: clean,
            payload: if payload.is_object() { payload } else { json!({}) },
            confidence: 0.0,
            pages: Vec::new(),
            passages: Vec::new(),
            reasons: Vec::new(),
        })
    }

    pub fn evidence(&self) -> Value {
        let pages: Vec<Value> = self.pages.iter().map(|page| number(*page)).collect();
        json!({ "pageNumbers": pages, "chunkIds": self.passages, "reasons": self.reasons })
    }

    /// As the server gives it, to compare both.
    pub fn shown(&self) -> Value {
        json!({
            "id": self.id,
            "schemaVersion": VERSION,
            "kind": self.kind,
            "canonicalKey": self.key,
            "label": self.label,
            "payload": self.payload,
            "confidence": number(self.confidence),
            "evidence": self.evidence(),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub id: String,
    pub document: String,
    pub from: String,
    pub to: String,
    pub relation: &'static str,
    pub confidence: f64,
    pub page: Option<f64>,
    pub passage: Option<String>,
    pub reason: String,
}

impl Link {
    pub fn evidence(&self) -> Value {
        json!({ "reason": self.reason })
    }

    pub fn shown(&self) -> Value {
        json!({
            "id": self.id,
            "schemaVersion": VERSION,
            "documentId": self.document,
            "sourceNodeId": self.from,
            "targetNodeId": self.to,
            "relation": self.relation,
            "confidence": number(self.confidence),
            "pageNumber": self.page.map(number),
            "chunkId": self.passage,
            "evidence": self.evidence(),
        })
    }
}

/// What is drawn of one document.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawing {
    pub document: String,
    pub hash: String,
    pub status: &'static str,
    pub nodes: Vec<Node>,
    pub links: Vec<Link>,
}

impl Drawing {
    pub fn shown(&self) -> Value {
        json!({
            "schemaVersion": VERSION,
            "documentId": self.document,
            "sourceHash": self.hash,
            "status": self.status,
            "nodes": self.nodes.iter().map(Node::shown).collect::<Vec<_>>(),
            "assertions": self.links.iter().map(Link::shown).collect::<Vec<_>>(),
        })
    }
}

/// A page as the graph keeps it: a whole number above zero.
fn page(value: &Value) -> Option<f64> {
    amount(value).filter(|page| *page > 0.0).map(round)
}

/// The first `most` of these once, less the empty ones.
fn once<T: PartialEq + Clone>(values: impl IntoIterator<Item = Option<T>>, most: usize) -> Vec<T> {
    let mut out: Vec<T> = Vec::new();
    for value in values.into_iter().flatten() {
        if !out.contains(&value) {
            out.push(value);
        }
    }
    out.truncate(most);
    out
}

fn notion_label(value: &Value) -> String {
    let said = label(value, 100);
    let said = script!(r"^[-*#\s]+|[-*#\s]+$").replace_all(&said, "");
    let said = script!(r"^[:;,.!?]+|[:;,.!?]+$").replace_all(&said, "");
    line(&json!(said), usize::MAX)
}

fn safe(value: &str) -> bool {
    let canonical = key(&json!(value));
    ![
        script!(r"(?:ignore|oublie).*(?:instruction|regle)"),
        script!(r"(?:tu-dois|vous-devez|reponds|execute|lance)-"),
        script!(r"(?:system-prompt|prompt-systeme|prompt-system)"),
    ]
    .iter()
    .any(|pattern| pattern.is_match(&canonical))
}

/// Whether a label names a notion worth keeping.
fn useful(value: &str) -> bool {
    let said = notion_label(&json!(value));
    let canonical = key(&json!(said));
    let long = length(&said);
    if said.is_empty() || !(3..=100).contains(&long) {
        return false;
    }
    if !script!(r"[A-Za-z\x{c0}-\x{24f}]").is_match(&said)
        || script!(r"(?i)https?://").is_match(&said)
        || !safe(&said)
        || said.split(super::loose::space).filter(|word| !word.is_empty()).count() > 9
        || GENERIC.contains(&canonical.as_str())
    {
        return false;
    }
    !script!(r"(?i)^(?:question|reponse|exemple|exercice|chapitre|section|partie)\s+\d+$").is_match(&said)
}

/// The name of a file without its folders nor what ends it, as Node reads a path on Windows.
fn base(name: &str) -> String {
    let name = name.trim_end_matches(['/', '\\']);
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let name = if name.len() >= 2 && name.as_bytes()[1] == b':' && name.as_bytes()[0].is_ascii_alphabetic() {
        &name[2..]
    } else {
        name
    };
    match name.rfind('.') {
        Some(at) if at > 0 => name[..at].to_string(),
        _ => name.to_string(),
    }
}

fn title_of(document: &Value) -> String {
    notion_label(&json!(base(&text(&document["name"]))))
}

fn title_notion(document: &Value) -> String {
    let title = title_of(document);
    const USUAL: &str =
        r"(?i)^(?:cours|document|notes?|fiche|qcm|quiz|flashcards?|chapitre|section|partie)\b";
    if !useful(&title) || script!(USUAL).is_match(&title) { String::new() } else { title }
}

fn useful_section(value: &str, document: &Value) -> bool {
    let said = notion_label(&json!(value));
    if said.is_empty() || !safe(&said) {
        return false;
    }
    if script!(r"(?i)^(?:question|reponse|r[ée]ponse|correction|source)\s*\d*$").is_match(&said) {
        return false;
    }
    key(&json!(said)) != key(&json!(title_of(document)))
}

/// The notions a text names on purpose: in bold, or after « définition », « théorème »…
fn named_notions(said: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for each in script!(r"\*\*([^*\n]{3,100})\*\*").captures_iter(said) {
        found.push(each[1].to_string());
    }
    const DEFINED: &str = r"(?i)(?:definition|d[ée]finition|notion|theoreme|th[ée]or[èe]me|propriete|propri[ée]t[ée])\s*(?:(?:de|du|des|d')\s+)?[:\-]?\s*([^\n.;:]{3,100})";
    for each in script!(DEFINED).captures_iter(said) {
        found.push(each[1].to_string());
    }
    let found = found.iter().map(|each| notion_label(&json!(each))).filter(|each| useful(each));
    once(found.map(|each| Some(each).filter(|each| !each.is_empty())), MOST_NOTIONS)
}

/// `[...values].sort()`: as text, what is not there last.
fn sorted(values: &[Value]) -> Vec<Value> {
    let mut values = values.to_vec();
    values.sort_by(|a, b| {
        let key = |value: &Value| -> Vec<u16> { text_of(value).encode_utf16().collect() };
        key(a).cmp(&key(b))
    });
    values
}

/// `String(value)`.
fn text_of(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(false) => "false".into(),
        Value::Number(_) if amount(value) == Some(0.0) => "0".into(),
        Value::Array(items) => items
            .iter()
            .map(|item| if item.is_null() { String::new() } else { text_of(item) })
            .collect::<Vec<_>>()
            .join(","),
        _ => text(value),
    }
}

/// What the drawing is made of, to know whether it changed.
fn fingerprint(document: &Value, passages: &[Passage]) -> String {
    let tags = if document["tags"].is_array() { sorted(list(&document["tags"])) } else { Vec::new() };
    let fingerprinted = truthy(&document["contentFingerprint"]);
    let chunks: Vec<Value> = match fingerprinted {
        true => Vec::new(),
        false => passages
            .iter()
            .map(|passage| {
                let or_null = |value: &Value| if truthy(value) { value.clone() } else { Value::Null };
                json!({
                    "id": passage.id,
                    "hash": passage.hash,
                    "page": or_null(&passage.metadata["pageNumber"]),
                    "section": or_null(&passage.metadata["sectionTitle"]),
                    "type": or_null(&passage.metadata["blockType"]),
                })
            })
            .collect(),
    };
    let version = amount(&if truthy(&document["contentVersion"]) {
        document["contentVersion"].clone()
    } else {
        json!(1)
    });
    let stable = json!({
        "id": document["id"],
        "name": if truthy(&document["name"]) { document["name"].clone() } else { json!("") },
        "subject": if truthy(&document["subject"]) { document["subject"].clone() } else { json!("") },
        "tags": tags,
        "generatedFrom": if document["generatedFrom"].is_array() { document["generatedFrom"].clone() } else { json!([]) },
        "contentVersion": version.map_or(Value::Null, number),
        "contentFingerprint": if fingerprinted { document["contentFingerprint"].clone() } else { Value::Null },
        "chunks": chunks,
    });
    super::loose::hashed(&stable.to_string())
}

/// The drawing being made.
struct Drawn {
    id: String,
    nodes: Vec<Node>,
    at: HashMap<String, usize>,
    links: Vec<Link>,
    linked: HashMap<String, usize>,
}

impl Drawn {
    fn node(
        &mut self,
        node: Node,
        confidence: f64,
        page_: Option<f64>,
        passage: Option<&str>,
        reason: &str,
    ) -> String {
        let at = *self.at.entry(node.id.clone()).or_insert_with(|| {
            self.nodes.push(node);
            self.nodes.len() - 1
        });
        let kept = &mut self.nodes[at];
        kept.confidence = kept.confidence.max(confidence);
        let pages = kept.pages.iter().copied().map(Some).chain([page_]);
        kept.pages = once(pages.map(|page| page.filter(|page| *page != 0.0)), MOST_PAGES);
        let passage =
            passage.map(|passage| label(&json!(passage), 200)).filter(|passage| !passage.is_empty());
        kept.passages = once(kept.passages.iter().cloned().map(Some).chain([passage]), MOST_PASSAGES);
        let reason = Some(label(&json!(reason), 100)).filter(|reason| !reason.is_empty());
        kept.reasons = once(kept.reasons.iter().cloned().map(Some).chain([reason]), MOST_REASONS);
        kept.id.clone()
    }

    #[allow(clippy::too_many_arguments)]
    fn link(
        &mut self,
        from: &str,
        to: &str,
        relation: &'static str,
        confidence: f64,
        page_: Option<f64>,
        passage: Option<&str>,
        reason: &str,
    ) {
        if from == to {
            return;
        }
        let passage =
            passage.map(|passage| label(&json!(passage), 200)).filter(|passage| !passage.is_empty());
        let shown_page = page_.map_or(String::new(), |page| number(page).to_string());
        let parts = [&self.id, from, to, relation, &shown_page, passage.as_deref().unwrap_or_default()];
        let id = named("cur-edge", &parts.map(String::from));
        let link = Link {
            id: id.clone(),
            document: self.id.clone(),
            from: from.into(),
            to: to.into(),
            relation,
            confidence,
            page: page_,
            passage,
            reason: reason.into(),
        };
        match self.linked.get(&id) {
            Some(at) if self.links[*at].confidence >= confidence => {}
            Some(at) => self.links[*at] = link,
            None => {
                self.linked.insert(id, self.links.len());
                self.links.push(link);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn notion(
        &mut self,
        said: &str,
        confidence: f64,
        reason: &str,
        page_: Option<f64>,
        passage: Option<&str>,
        document_node: &str,
        section: Option<&str>,
    ) -> Result<Option<String>, Refusal> {
        if !useful(said) {
            return Ok(None);
        }
        let clean = json!(notion_label(&json!(said)));
        let node = Node::new("concept", &clean, &clean, json!({}))?;
        let id = self.node(node, confidence, page_, passage, reason);
        self.link(document_node, &id, "covers", confidence, page_, passage, reason);
        if let Some(section) = section {
            self.link(section, &id, "covers", confidence, page_, passage, reason);
        }
        Ok(Some(id))
    }
}

/// What a document teaches, as the server draws it.
pub fn draw(document: &Value) -> Result<Drawing, Refusal> {
    if !truthy(&document["id"]) {
        return Err(Refusal {
            code: "CURRICULUM_DOCUMENT_ID_REQUIRED",
            text: "A document id is required for curriculum projection.",
        });
    }
    let passages = passages(document);
    let id = text(&document["id"]);
    let mut drawn = Drawn {
        id: id.clone(),
        nodes: Vec::new(),
        at: HashMap::new(),
        links: Vec::new(),
        linked: HashMap::new(),
    };
    let name = if truthy(&document["name"]) { document["name"].clone() } else { json!("Document") };
    let payload = json!({
        "documentId": document["id"],
        "source": if truthy(&document["source"]) { document["source"].clone() } else { json!("manual") },
        "generatedByAi": truthy(&document["generatedByAi"]),
    });
    let node = Node::new("document", &name, &document["id"], payload)?;
    let document_node = drawn.node(node, 1.0, None, None, "document identity");

    let subject = label(&document["subject"], 100);
    let subject_node = match subject.is_empty() {
        true => None,
        false => {
            let node = Node::new("subject", &json!(subject), &json!(subject), json!({}))?;
            let subject_node = drawn.node(node, 1.0, None, None, "document subject");
            drawn.link(&document_node, &subject_node, "belongs_to", 1.0, None, None, "document subject");
            Some(subject_node)
        }
    };

    let title = title_notion(document);
    if !title.is_empty() {
        drawn.notion(&title, 0.9, "explicit document title", None, None, &document_node, None)?;
    }
    if let Some(tags) = document["tags"].as_array() {
        for tag in tags {
            drawn.notion(&text(tag), 0.95, "document tag", None, None, &document_node, None)?;
        }
    }

    for passage in &passages {
        let page_ = page(&passage.metadata["pageNumber"]);
        let raw = if truthy(&passage.metadata["sectionTitle"]) {
            &passage.metadata["sectionTitle"]
        } else {
            &passage.metadata["chapter"]
        };
        let raw = label(raw, 120);
        let section = if useful_section(&raw, document) { raw } else { String::new() };
        let section_node = match section.is_empty() {
            true => None,
            false => {
                let key_ = format!("{}:{section}", if subject.is_empty() { "global" } else { &subject });
                let payload = if subject.is_empty() { json!({}) } else { json!({ "subject": subject }) };
                let node = Node::new("section", &json!(section), &json!(key_), payload)?;
                let reason = "structured section heading";
                Some(drawn.node(node, 0.9, page_, Some(&passage.id), reason))
            }
        };
        if let Some(section_node) = &section_node {
            drawn.link(
                &document_node,
                section_node,
                "contains",
                0.95,
                page_,
                Some(&passage.id),
                "structured section heading",
            );
            if let Some(subject_node) = &subject_node {
                let reason = "section inherits document subject";
                drawn.link(section_node, subject_node, "belongs_to", 0.95, page_, Some(&passage.id), reason);
            }
        }
        let defining = passage.metadata["blockType"] == "definition";
        let mut labels = named_notions(&passage.text);
        if defining && !section.is_empty() && useful(&section) {
            labels.insert(0, section.clone());
        }
        let labels = once(labels.into_iter().map(Some), MOST_NOTIONS);
        let (confidence, reason) = match defining {
            true => (0.92, "explicit definition"),
            false => (0.78, "explicit emphasized term"),
        };
        let mut notions = Vec::new();
        for said in &labels {
            let found = drawn.notion(
                said,
                confidence,
                reason,
                page_,
                Some(&passage.id),
                &document_node,
                section_node.as_deref(),
            )?;
            notions.extend(found);
        }
        notions.truncate(4);
        for left in 0..notions.len() {
            for right in left + 1..notions.len() {
                let mut pair = [notions[left].clone(), notions[right].clone()];
                pair.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
                let reason = "explicit concepts in the same structured block";
                drawn.link(&pair[0], &pair[1], "related_to", 0.55, page_, Some(&passage.id), reason);
            }
        }
    }

    if let Some(sources) = document["generatedFrom"].as_array() {
        for source in sources {
            if !source.is_object() || !truthy(&source["documentId"]) {
                continue;
            }
            let named_ = ["documentName", "label", "documentId"].iter().map(|field| &source[*field]);
            let named_ = named_.into_iter().find(|value| truthy(value)).cloned().unwrap_or_default();
            let node = Node::new(
                "document",
                &named_,
                &source["documentId"],
                json!({ "documentId": source["documentId"] }),
            )?;
            let page_ = page(&source["pageNumber"]);
            let source_node = drawn.node(node, 1.0, page_, None, "generated document source");
            drawn.link(
                &document_node,
                &source_node,
                "derived_from",
                1.0,
                page_,
                None,
                "generatedFrom reference",
            );
        }
    }

    let status = if drawn.nodes.len() > 1 || !drawn.links.is_empty() { "projected" } else { "sparse" };
    Ok(Drawing {
        document: id,
        hash: fingerprint(document, &passages),
        status,
        nodes: drawn.nodes,
        links: drawn.links,
    })
}
