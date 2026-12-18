//! A document as the database holds it: what was read in it, page by page and cut into passages,
//! and what that says of it. The server fills in what is missing the same way when it reads one.

use serde_json::{Map, Value, json};

use super::loose::{
    amount, clean, cut, either, figure, hashed, held, length, round, space, text, trim, truthy,
};
use super::notions::plain;
use super::quality::{mean, of_pages, paged, says};
use super::{learning, now, number};

/// How long a text may be, a passage, and how many passages are kept.
pub const LONGEST: usize = 120_000;
const PASSAGE: usize = 1800;
const PASSAGES: usize = 160;
/// How many former versions are kept.
const VERSIONS: usize = 19;

/// The text without spaces at the end of its lines, nor more than two empty lines in a row.
pub fn tidy(said: &str) -> String {
    let text = said.replace("\r\n", "\n").replace('\r', "\n");
    let text = lines_at_most(&unpadded(&text), 3);
    cut(trim(&text), LONGEST).into()
}

/// Without the spaces at the end of the lines.
pub fn unpadded(text: &str) -> String {
    let lines = text.split('\n');
    let last = lines.clone().count() - 1;
    let line = |(at, line): (usize, &str)| {
        String::from(if at == last { line } else { line.trim_end_matches([' ', '\t']) })
    };
    lines.enumerate().map(line).collect::<Vec<_>>().join("\n")
}

/// With that many ends of line in a row at most.
pub fn lines_at_most(text: &str, most: usize) -> String {
    let mut count = 0;
    let keep = |c: &char| {
        count = if *c == '\n' { count + 1 } else { 0 };
        count <= most
    };
    text.chars().filter(keep).collect()
}

/// What is said without accents nor capitals, to look for words in it.
fn kind_of_passage(said: &str, document: &str) -> String {
    let bare = plain(said);
    let known = [
        ("correction", &["corrige", "correction", "solution", "reponse", "reponses"][..]),
        (
            "exercise",
            &[
                "exercice",
                "exercices",
                "exo",
                "question",
                "questions",
                "enonce",
                "calculer",
                "determiner",
                "montrer",
                "justifier",
            ],
        ),
        ("course", &["definition", "propriete", "theoreme", "methode", "cours", "chapitre", "sequence"]),
        ("literary_text", &["lecture lineaire", "texte", "extrait", "parcours", "oeuvre", "auteur"]),
    ];
    let found = known.iter().find(|(_, words)| says(&bare, words)).map(|(kind, _)| *kind);
    found.unwrap_or(if document == "unknown" { "text" } else { document }).into()
}

fn kind_of_document(document: &Value, said: &str) -> &'static str {
    let origin = text(&document["origin"]);
    let bare = plain(&format!("{} {origin} {}", text(&document["name"]), cut(said, 6000)));
    let known = [
        ("correction", &["corrige", "correction", "solution", "solutions", "reponses", "reponse"][..]),
        ("evaluation", &["evaluation", "controle", "devoir surveille", "dst", "bac blanc", "interrogation"]),
        ("exercise", &["exercice", "exercices", "exo", "td", "tp"]),
        (
            "literary_text",
            &["lecture lineaire", "sequence", "parcours associe", "oeuvre", "extrait", "commentaire"],
        ),
        ("method", &["methode", "fiche methode", "procedure", "protocole"]),
        ("course", &["cours", "chapitre", "definition", "propriete", "theoreme", "lesson"]),
    ];
    let is = |kind: &str, words: &[&str]| says(&bare, words) || (kind == "exercise" && paged(&bare));
    known.iter().find(|(kind, words)| is(kind, words)).map_or("unknown", |(kind, _)| *kind)
}

/// What the machine read, piece by piece, with where it was.
fn blocks(value: &Value, page: f64) -> Vec<Value> {
    let block = |block: &Value| {
        let mut kept = block.as_object().cloned().unwrap_or_default();
        let count = |field: &str| figure(block, field).map_or(Value::Null, number);
        let page = amount(&block["pageNumber"]).filter(|number| *number != 0.0).unwrap_or(page);
        let provenance = block["provenance"].as_array().into_iter().flatten().map(text);
        let provenance = provenance.collect::<Vec<_>>();
        let kind = held(&block["blockType"]);
        let fields = json!({
            "text": trim(&text(&block["text"])),
            "score": count("score"),
            "originalScore": count("originalScore"),
            "box": held(&block["box"]),
            "pageNumber": number(page),
            "userCorrected": truthy(&block["userCorrected"]),
            "engine": held(&block["engine"]),
            "provenance": provenance,
            "lineId": held(&block["lineId"]),
            "regionId": held(&block["regionId"]),
            "columnIndex": count("columnIndex"),
            "readingOrder": count("readingOrder"),
            "blockType": if kind.is_null() { json!("text") } else { kind },
        });
        kept.extend(fields.as_object().cloned().unwrap_or_default());
        Value::Object(kept)
    };
    let blocks = value.as_array().into_iter().flatten().map(block);
    blocks.filter(|block| block["text"] != "" || !block["box"].is_null()).collect()
}

/// The sides of what a box holds: left, top, right, bottom.
pub fn sides(value: &Value) -> Option<[f64; 4]> {
    let corners = value.as_array()?;
    let flat: Vec<f64> = corners.iter().take(4).map_while(amount).collect();
    if let Ok(sides) = <[f64; 4]>::try_from(flat) {
        return Some(sides);
    }
    let point = |point: &Value| Some((amount(point.get(0)?)?, amount(point.get(1)?)?));
    let points: Vec<(f64, f64)> = corners.iter().filter_map(point).collect();
    if points.is_empty() {
        return None;
    }
    let least = |of: fn(&(f64, f64)) -> f64| points.iter().map(of).fold(f64::INFINITY, f64::min);
    let most = |of: fn(&(f64, f64)) -> f64| points.iter().map(of).fold(f64::NEG_INFINITY, f64::max);
    Some([least(|p| p.0), least(|p| p.1), most(|p| p.0), most(|p| p.1)])
}

/// The size of a page, and how far it is to be turned to be read.
fn upright(page: &Value, blocks: &[Value]) -> (Value, Value, f64, Value) {
    let side = |fields: &[&str]| amount(&either(page, fields)).filter(|side| *side != 0.0);
    let (width, height) = (side(&["imageWidth", "width"]), side(&["imageHeight", "height"]));
    let turned = figure(page, "rotation").map_or(0.0, |angle| (round(angle / 90.0) * 90.0).rem_euclid(360.0));
    let source = trim(&text(&page["orientationSource"])).to_string();
    let said = |side: Option<f64>| side.map_or(Value::Null, number);
    let known = if source.is_empty() { json!("source") } else { json!(source) };
    let (Some(w), Some(h), true) = (width, height, turned == 0.0 && source.is_empty()) else {
        return (said(width), said(height), turned, known);
    };
    let found: Vec<[f64; 4]> = blocks.iter().filter_map(|block| sides(&block["box"])).collect();
    let far = |at: usize| found.iter().map(|sides| sides[at]).fold(0.0, f64::max);
    let (x, y) = (far(2), far(3));
    // The first versions kept the size of the photo as it was before it was turned.
    if (x > w * 1.08 || y > h * 1.08) && x <= h * 1.08 && y <= w * 1.08 {
        return (number(h), number(w), 90.0, json!("legacy-coordinate-inference"));
    }
    (number(w), number(h), 0.0, known)
}

pub(crate) fn page(page: &Value, method: &str, at: usize) -> Value {
    let pages = amount(&page["pageNumber"]).filter(|number| *number != 0.0).unwrap_or(at as f64).max(1.0);
    let blocks = blocks(&page["blocks"], pages);
    let said = text(&page["text"]);
    let lines = || blocks.iter().map(|block| text(&block["text"])).collect::<Vec<_>>().join("\n");
    let said = tidy(&if said.is_empty() { lines() } else { said });
    let sure = figure(page, "confidence").or_else(|| mean(&blocks, "score"));
    let count = |value: Option<f64>| value.map_or(Value::Null, number);
    let or = |value: Value, otherwise: &str| if value.is_null() { json!(otherwise) } else { value };
    let (width, height, turned, upright) = upright(page, &blocks);
    json!({
        "pageNumber": number(pages),
        "text": said,
        "textLength": length(&said),
        "confidence": count(sure),
        "extractionMethod": or(held(&page["extractionMethod"]), method),
        "score": count(figure(page, "score")),
        "level": held(&page["level"]),
        "warnings": page["warnings"].as_array().cloned().unwrap_or_default(),
        "engine": or(either(page, &["engine", "extractionMethod"]), method),
        "variant": held(&page["variant"]),
        "imageWidth": width,
        "imageHeight": height,
        "rotation": number(turned),
        "orientationSource": upright,
        "layoutType": or(held(&page["layoutType"]), "plain"),
        "layoutConfidence": count(figure(page, "layoutConfidence")),
        "layoutMetrics": held(&page["layoutMetrics"]),
        "structuredText": text(&page["structuredText"]),
        "manualTranscriptEdited": truthy(&page["manualTranscriptEdited"]),
        "manualTranscriptEditedAt": held(&page["manualTranscriptEditedAt"]),
        "blocks": blocks,
    })
}

/// A text as a document of one page.
pub fn one_page(said: &str, method: &str) -> Value {
    let said = tidy(said);
    if said.is_empty() {
        return json!([]);
    }
    let long = length(&said);
    json!([{
        "pageNumber": 1, "text": said, "textLength": long, "confidence": null, "extractionMethod": method,
        "blocks": [],
    }])
}

/// The pages of a document, or its text as the only one.
pub fn pages(document: &Value) -> Vec<Value> {
    let method = text(&document["extractionMethod"]);
    let method = if method.is_empty() { "none" } else { &method };
    let pages = document["pages"].as_array().into_iter().flatten().enumerate();
    let pages = pages.map(|(at, one)| page(one, method, at + 1));
    let says = |page: &Value| {
        page["text"] != "" || page["blocks"] != json!([]) || page["manualTranscriptEdited"] == true
    };
    let pages: Vec<Value> = pages.filter(says).collect();
    if pages.is_empty() {
        return one_page(&text(&document["extractedText"]), method).as_array().cloned().unwrap_or_default();
    }
    pages
}

/// The paragraphs of a text: what is between two empty lines, or under a title.
fn paragraphs(said: &str) -> Vec<String> {
    let mut paragraphs = vec![String::new()];
    let mut empty = false;
    let mut lines = said.split('\n').peekable();
    while let Some(line) = lines.next() {
        let rest = line.trim_start_matches('#');
        let marks = line.len() - rest.len();
        let apart = rest.starts_with(space) || rest.is_empty() && lines.peek().is_some();
        let title = (1..=3).contains(&marks) && apart;
        if title || empty {
            paragraphs.push(String::new());
        }
        empty = line.is_empty();
        if let Some(last) = paragraphs.last_mut() {
            last.push_str(line);
            last.push('\n');
        }
    }
    paragraphs.iter().map(|text| trim(text).to_string()).filter(|text| !text.is_empty()).collect()
}

/// The text cut into what the chat can quote.
fn passages(pages: &[Value], document: &Value, kind: &str) -> Vec<Value> {
    let id = text(&document["id"]);
    let source = held(&document["source"]);
    let mut passages = Vec::new();
    for page in pages {
        let mut texts: Vec<String> = Vec::new();
        for part in paragraphs(&text(&page["text"])) {
            match texts.last_mut() {
                Some(last) if length(last) + length(&part) + 2 <= PASSAGE => *last += &format!("\n\n{part}"),
                _ => texts.push(part),
            }
        }
        let number = &page["pageNumber"];
        let methods = [held(&page["extractionMethod"]), held(&document["extractionMethod"])];
        let method = methods.into_iter().find(|method| !method.is_null()).unwrap_or(json!("none"));
        passages.extend(texts.iter().enumerate().map(|(at, said)| {
            json!({
                "id": format!("{id}:p{number}:c{}", at + 1),
                "documentId": id,
                "documentName": document["name"],
                "subject": held(&document["subject"]),
                "source": if source.is_null() { json!("manual") } else { source.clone() },
                "origin": held(&document["origin"]),
                "pageNumber": number,
                "kind": kind_of_passage(said, kind),
                "text": cut(said, PASSAGE),
                "textLength": length(said),
                "confidence": page["confidence"],
                "extractionMethod": method,
            })
        }));
    }
    passages.truncate(PASSAGES);
    passages
}

/// Fills in what follows from the text and the pages, where it is not known yet.
pub fn filled(mut document: Value) -> Value {
    let said = tidy(&text(&document["extractedText"]));
    document["extractedText"] = json!(said);
    if !truthy(&document["extractionMethod"]) {
        document["extractionMethod"] = json!("none");
    }
    let method = text(&document["extractionMethod"]);
    let pages = pages(&document);
    let texts = || pages.iter().map(|page| text(&page["text"])).collect::<Vec<_>>().join("\n\n");
    let said = if said.is_empty() { tidy(&texts()) } else { said };

    let known = &document["documentKind"];
    let kind = if truthy(known) && known != "unknown" {
        known.clone()
    } else {
        json!(kind_of_document(&document, &said))
    };
    if document["chunks"].as_array().is_none_or(Vec::is_empty) {
        document["chunks"] = json!(passages(&pages, &document, &text(&kind)));
    }
    if !truthy(&document["ocrQuality"]["level"]) {
        document["ocrQuality"] = of_pages(&said, &pages, &method);
    }
    let status = text(&document["extractionStatus"]);
    if status.is_empty() || status == "processing" {
        document["extractionStatus"] = json!(match document["ocrQuality"]["level"].as_str() {
            Some("failed") | None => "failed",
            Some("weak") => "weak",
            Some(_) => "ready",
        });
    }
    let mut content = learning::content(&document["learningContent"]).ok();
    let mut warning = clean(&document["learningWarning"], 180);
    if content.is_none() && document["artifactType"] == "flashcards" {
        content = learning::recovered(&said);
        warning.clear();
        if content.is_none() {
            warning = "Ces anciennes flashcards ne peuvent pas être converties en mode interactif.".into();
        }
    } else if content.is_none() && document["artifactType"] == "quiz" {
        warning = "Ancien format : ce QCM reste disponible en lecture seule.".into();
    } else if content.is_none() && document["artifactType"] == "written" {
        warning = "Ces questions écrites restent disponibles en lecture seule.".into();
    }
    let counts = [&document["pageCount"], &json!(pages.len()), &document["ocrQuality"]["pageCount"]];
    let count = counts.into_iter().find(|count| truthy(count)).and_then(amount).unwrap_or_default();

    document["pageCount"] = number(count);
    document["textLength"] = json!(length(&said));
    document["extractedText"] = json!(said);
    document["pages"] = json!(pages);
    document["documentKind"] = kind;
    document["learningContent"] = content.unwrap_or_default();
    document["learningWarning"] = held(&json!(warning));
    document
}

/// A document as it comes out of the database, ready to be read and changed.
pub fn woken(mut document: Value) -> Value {
    let file = text(&either(&document, &["storedName", "storedPath"]));
    let file = file.rsplit(['/', '\\']).next().unwrap_or_default();
    document["storedName"] = json!(file);
    common(&mut document);
    document["learningWarning"] = held(&json!(clean(&document["learningWarning"], 180)));
    document["contentVersions"] = json!(former(&document));
    filled(document)
}

/// What every version of a document has, whatever it lacked.
fn common(document: &mut Value) {
    if !truthy(&document["source"]) {
        document["source"] = json!("manual");
    }
    for field in ["sourceId", "sourceUrl", "subject", "origin", "syncedAt", "artifactType"] {
        document[field] = held(&document[field]);
    }
    document["tags"] = json!(tags(&document["tags"]));
    document["folderId"] = held(&json!(trim(&text(&document["folderId"]))));
    document["generatedByAi"] = json!(truthy(&document["generatedByAi"]));
    let from = document["generatedFrom"].as_array().into_iter().flatten().take(12).cloned();
    document["generatedFrom"] = from.collect();
    document["contentVersion"] = json!(version(document));
    document["contentUpdatedAt"] = either(document, &["contentUpdatedAt", "uploadedAt"]);
}

pub fn version(document: &Value) -> u64 {
    amount(&document["contentVersion"]).unwrap_or_default().max(1.0) as u64
}

fn tags(value: &Value) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    for tag in value.as_array().into_iter().flatten() {
        let tag = trim(&text(tag)).to_string();
        if !tag.is_empty() && !tags.contains(&tag) {
            tags.push(tag);
        }
    }
    tags.truncate(12);
    tags
}

/// A document as it goes into the database.
pub fn kept(document: Value) -> Value {
    const KEPT: [&str; 34] = [
        "id",
        "name",
        "mime",
        "size",
        "storedName",
        "extractedText",
        "extractionMethod",
        "textLength",
        "pages",
        "chunks",
        "ocrQuality",
        "ocrMeta",
        "extractionStatus",
        "documentKind",
        "pageCount",
        "visionReads",
        "uploadedAt",
        "source",
        "sourceId",
        "sourceUrl",
        "subject",
        "origin",
        "syncedAt",
        "tags",
        "folderId",
        "generatedByAi",
        "generatedFrom",
        "artifactType",
        "learningContent",
        "learningWarning",
        "contentVersion",
        "contentUpdatedAt",
        "contentVersionReason",
        "restoredFromVersion",
    ];
    let mut document = filled(document);
    common(&mut document);
    for field in ["ocrMeta", "contentVersionReason", "restoredFromVersion"] {
        document[field] = held(&document[field]);
    }
    if !document["visionReads"].is_array() {
        document["visionReads"] = json!([]);
    }
    let versions = former(&document);
    let print = fingerprint(&document);
    let mut kept = Map::new();
    for field in KEPT {
        // The server leaves out what it never knew.
        if let Some(value) = document.get_mut(field) {
            kept.insert(field.into(), value.take());
        }
    }
    kept.insert("contentVersions".into(), json!(versions));
    kept.insert("contentFingerprint".into(), json!(print));
    Value::Object(kept)
}

/// The versions before this one, the oldest first.
pub fn former(document: &Value) -> Vec<Value> {
    let version = |version: &Value| {
        let said = |field: &str| trim(&text(&version[field])).to_string();
        let or = |text: String, otherwise: &str| if text.is_empty() { otherwise.into() } else { text };
        json!({
            "id": said("id"),
            "version": number(amount(&version["version"]).unwrap_or_default().max(1.0)),
            "markdown": tidy(&text(&either(version, &["markdown", "text"]))),
            "createdAt": or(said("createdAt"), &now()),
            "reason": or(said("reason"), "edit"),
            "restoredFromVersion": held(&json!(said("restoredFromVersion"))),
            "learningContent": learning::content(&version["learningContent"]).unwrap_or_default(),
        })
    };
    let versions = document["contentVersions"].as_array().into_iter().flatten().map(version);
    let mut versions: Vec<Value> =
        versions.filter(|version| version["id"] != "" && version["markdown"] != "").collect();
    versions.drain(..versions.len().saturating_sub(VERSIONS));
    versions
}

/// What the document says now, as one of its versions.
pub fn snapshot(document: &Value, reason: &str) -> Value {
    let version = version(document);
    let known = text(&document["contentVersionReason"]);
    let at = either(document, &["contentUpdatedAt", "uploadedAt"]);
    json!({
        "id": format!("version-{version}"),
        "version": version,
        "markdown": tidy(&text(&document["extractedText"])),
        "createdAt": if at.is_null() { json!(now()) } else { at },
        "reason": trim(if known.is_empty() { reason } else { &known }),
        "restoredFromVersion": held(&json!(trim(&text(&document["restoredFromVersion"])))),
        "learningContent": learning::content(&document["learningContent"]).unwrap_or_default(),
    })
}

/// Adds to the former versions what the document says now, before that changes.
pub fn with_version(document: &Value, reason: &str) -> Value {
    let mut versions = former(document);
    versions.push(snapshot(document, reason));
    versions.drain(..versions.len().saturating_sub(VERSIONS));
    json!(versions)
}

/// What changes as soon as what the search knows of the document does. The server works it out too:
/// both must find the same, down to the order of the fields.
fn fingerprint(document: &Value) -> String {
    let said = |value: &Value| json!(trim(&text(value).replace("\r\n", "\n").replace('\r', "\n")));
    let count = |value: &Value, otherwise: usize| {
        number(
            Some(value)
                .filter(|value| truthy(value))
                .map_or(Some(otherwise as f64), amount)
                .unwrap_or_default(),
        )
    };
    let some =
        |values: &[&Value]| values.iter().find(|value| truthy(value)).map_or(Value::Null, |v| (*v).clone());
    let or = |value: Value, otherwise: Value| if value.is_null() { otherwise } else { value };
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let (chunks, pages) = (list(&document["chunks"]), list(&document["pages"]));
    let object = |fields: &[(&str, Value)]| {
        let fields = fields.iter().map(|(name, value)| format!("\"{name}\":{value}")).collect::<Vec<_>>();
        format!("{{{}}}", fields.join(","))
    };
    let chunk = |(at, chunk): (usize, &Value)| {
        let more = &chunk["metadata"];
        object(&[
            ("id", or(some(&[&chunk["id"], &chunk["chunkId"]]), json!(at))),
            ("page", count(&either(chunk, &["pageNumber", "page"]), 1)),
            ("section", some(&[&chunk["sectionTitle"], &more["sectionTitle"]])),
            ("type", some(&[&chunk["blockType"], &chunk["kind"], &more["blockType"]])),
            ("text", said(&either(chunk, &["text", "content"]))),
        ])
    };
    let page = |(at, page): (usize, &Value)| {
        object(&[
            ("id", or(held(&page["id"]), json!(at))),
            ("page", count(&either(page, &["pageNumber", "page"]), at + 1)),
            ("text", said(&either(page, &["text", "content"]))),
        ])
    };
    let units = if !chunks.is_empty() {
        chunks.iter().enumerate().map(chunk).collect()
    } else if !pages.is_empty() {
        pages.iter().enumerate().map(page).collect()
    } else {
        vec![object(&[("id", json!("text")), ("page", json!(1)), ("text", said(&document["extractedText"]))])]
    };
    let string = |value: &Value| if truthy(value) { text(value) } else { value.to_string().replace('"', "") };
    let strings = |value: &Value| value.as_array().into_iter().flatten().map(string).collect::<Vec<_>>();
    let mut tags = strings(&document["tags"]);
    tags.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    let head = object(&[
        ("name", json!(trim(&text(&document["name"])))),
        ("subject", json!(trim(&text(&document["subject"])))),
        ("tags", json!(tags)),
        (
            "source",
            json!(if truthy(&document["source"]) { text(&document["source"]) } else { "manual".into() }),
        ),
        ("generatedFrom", json!(strings(&document["generatedFrom"]))),
        ("contentVersion", json!(version(document))),
    ]);
    let all = format!("{},\"units\":[{}]}}", head.trim_end_matches('}'), units.join(","));
    hashed(&all)
}
