//! The places of a page read by an engine that may be wrong: unsure, odd or read otherwise by
//! another engine. They are what the correction screen shows, found as the server found them after
//! each import.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use super::layout::points;
use crate::store::loose::{amount, figure, text, trim, truthy};
use crate::store::number;
use crate::store::quality::{fold, plausibility_with};
use crate::store::{Kept, Store, now};

pub const THRESHOLD: f64 = 0.78;

/// The threshold given, as the server read it.
pub fn threshold(given: Option<String>) -> f64 {
    match given.map(|given| given.trim().to_string()) {
        None => THRESHOLD,
        Some(given) if given.is_empty() => 0.35,
        Some(given) => {
            given.parse::<f64>().ok().filter(|v| v.is_finite()).map_or(THRESHOLD, |v| v.clamp(0.35, 0.98))
        }
    }
}

/// `Math.max(lowest, Math.min(highest, Number(value) || 0))`.
fn clamp(value: f64, lowest: f64, highest: f64) -> f64 {
    let value = if value.is_nan() { 0.0 } else { value };
    lowest.max(highest.min(value))
}

/// The corners of a box: its four numbers taken as its sides, or the points written.
fn corners(value: &Value) -> Vec<(f64, f64)> {
    let Some(given) = value.as_array() else { return Vec::new() };
    if given.len() >= 4 {
        let four: Vec<f64> = given[..4].iter().map_while(amount).collect();
        if let [left, top, right, bottom] = four[..] {
            return vec![(left, top), (right, top), (right, bottom), (left, bottom)];
        }
    }
    points(given)
}

struct Dimensions {
    width: f64,
    height: f64,
    inferred: bool,
}

impl Dimensions {
    fn of(page: &Value) -> Dimensions {
        let blocks = page["blocks"].as_array().cloned().unwrap_or_default();
        let all: Vec<(f64, f64)> = blocks.iter().flat_map(|block| corners(&block["box"])).collect();
        let wide = all.iter().fold(0.0, |most: f64, point| most.max(point.0));
        let high = all.iter().fold(0.0, |most: f64, point| most.max(point.1));
        // `Number(page.imageWidth || page.width || inferred || 1)`.
        let side = |fields: [&str; 2], inferred: f64| {
            let given = fields.iter().map(|field| &page[*field]).find(|value| truthy(value));
            let given = given.map_or(if inferred != 0.0 { inferred } else { 1.0 }, |value| {
                amount(value).unwrap_or(f64::NAN)
            });
            if given.is_nan() { f64::NAN } else { given.max(1.0) }
        };
        let told = |fields: [&str; 2]| {
            let given = fields.iter().map(|field| &page[*field]).find(|value| truthy(value));
            given.and_then(amount).is_some_and(|side| side > 0.0)
        };
        Dimensions {
            width: side(["imageWidth", "width"], wide),
            height: side(["imageHeight", "height"], high),
            inferred: !(told(["imageWidth", "width"]) && told(["imageHeight", "height"])),
        }
    }

    fn written(&self) -> Value {
        json!({ "width": number(self.width), "height": number(self.height), "inferred": self.inferred })
    }
}

/// Where a box is on its page, as shares of the page.
fn geometry(value: &Value, page: &Dimensions) -> Option<Value> {
    let corners = corners(value);
    if corners.is_empty() {
        return None;
    }
    let least = |of: fn(&(f64, f64)) -> f64| corners.iter().map(of).fold(f64::INFINITY, f64::min);
    let most = |of: fn(&(f64, f64)) -> f64| corners.iter().map(of).fold(f64::NEG_INFINITY, f64::max);
    let (left, top, right, bottom) = (least(|p| p.0), least(|p| p.1), most(|p| p.0), most(|p| p.1));
    if right <= left || bottom <= top {
        return None;
    }
    let polygon: Vec<Value> = corners
        .iter()
        .map(|(x, y)| json!({ "x": number(clamp(x / page.width, 0.0, 1.0)), "y": number(clamp(y / page.height, 0.0, 1.0)) }))
        .collect();
    Some(json!({
        "x": number(clamp(left / page.width, 0.0, 1.0)),
        "y": number(clamp(top / page.height, 0.0, 1.0)),
        "width": number(clamp((right - left) / page.width, 0.002, 1.0)),
        "height": number(clamp((bottom - top) / page.height, 0.002, 1.0)),
        "polygon": polygon,
        "absolute": { "left": number(left), "top": number(top), "right": number(right), "bottom": number(bottom) },
        "page": page.written(),
    }))
}

fn whole_page(page: &Dimensions) -> Value {
    let corner = |x: f64, y: f64| json!({ "x": x, "y": y });
    json!({
        "x": 0.03,
        "y": 0.03,
        "width": 0.94,
        "height": 0.94,
        "polygon": [corner(0.03, 0.03), corner(0.97, 0.03), corner(0.97, 0.97), corner(0.03, 0.97)],
        "absolute": { "left": 0, "top": 0, "right": number(page.width), "bottom": number(page.height) },
        "page": page.written(),
    })
}

/// `value.toFixed(3)`: what is right in the middle goes up.
fn fixed3(value: f64) -> String {
    format!("{:.3}", crate::store::loose::fixed(value, 3))
}

/// The name of a place on a page, the same each time it is found there.
fn source_key(page: f64, geometry: &Value, block: Option<usize>) -> String {
    let share = |field: &str| fixed3(geometry[field].as_f64().unwrap_or_default());
    let place = block.map_or("page".to_string(), |block| format!("block:{block}"));
    let signature = format!(
        "{}:{}:{}:{}:{}:{place}",
        number(page),
        share("x"),
        share("y"),
        share("width"),
        share("height")
    );
    crate::sha1::hex(signature.as_bytes())
}

/// A character written five times in a row, but for the ends of lines.
fn stammers(said: &str) -> bool {
    let (mut last, mut times) = (None, 0);
    for c in said.chars() {
        if matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
            (last, times) = (None, 0);
            continue;
        }
        times = if last == Some(c) { times + 1 } else { 1 };
        last = Some(c);
        if times >= 5 {
            return true;
        }
    }
    false
}

static TINY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[^A-Za-z0-9_]*[\p{L}\p{N}][^A-Za-z0-9_]*$").expect("known"));
static MARKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[?_|~]{3,}").expect("known"));
static USEFUL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^[\p{L}\p{N}.,;:!?()'"+\-*/=%€$]$"#).expect("known"));

fn space(c: char) -> bool {
    crate::store::loose::space(c)
}

/// Why a text read looks wrong, if it does.
fn suspicious(said: &str) -> Option<&'static str> {
    let value = trim(said);
    if value.is_empty() {
        return Some("empty-detection");
    }
    if value.contains('\u{fffd}') || stammers(value) || MARKS.is_match(value) {
        return Some("uncertain-characters");
    }
    let visible: Vec<char> = value.chars().filter(|c| !space(*c)).collect();
    let useful = visible.iter().filter(|c| USEFUL.is_match(c.encode_utf8(&mut [0; 4]))).count();
    if visible.len() >= 6 && (useful as f64 / visible.len() as f64) < 0.7 {
        return Some("incoherent-text");
    }
    let words: Vec<&str> = value.split(space).filter(|word| !word.is_empty()).collect();
    let tiny = words.iter().filter(|word| TINY.is_match(word)).count();
    if words.len() >= 5 && tiny as f64 / words.len() as f64 > 0.55 {
        return Some("incoherent-text");
    }
    let open = value.contains(['(', '[', '{']) && !value.contains([')', ']', '}']);
    if value.ends_with(['-', '–', '—']) || open {
        return Some("incomplete-text");
    }
    None
}

fn content_type(said: &str, geometry: &Value) -> &'static str {
    let words = trim(said).split(space).filter(|word| !word.is_empty()).count();
    match words {
        0 => "zone",
        1 => "word",
        _ if words <= 12 && geometry["height"].as_f64().unwrap_or_default() < 0.12 => "phrase",
        _ => "paragraph",
    }
}

const CONTENT_TYPES: [&str; 7] =
    ["printed", "handwriting", "mixed", "formula", "table", "drawing", "unknown"];

/// `String(first ?? second ?? "")`.
fn first_of(first: &Value, second: &Value) -> String {
    let value = if first.is_null() { second } else { first };
    match value {
        Value::Null => String::new(),
        Value::Number(_) if value.as_f64() == Some(0.0) => "0".into(),
        Value::Bool(false) => "false".into(),
        value => text(value),
    }
}

fn or_null(value: &Value) -> Value {
    if truthy(value) { value.clone() } else { Value::Null }
}

/// What may be wrong in a document, as the server found it: none for one written by the AI.
pub fn detected(document: &Value, threshold: f64, known: &[String]) -> Vec<Value> {
    if !truthy(&document["id"]) || truthy(&document["generatedByAi"]) || document["source"] == "ai" {
        return Vec::new();
    }
    let mut found = Vec::new();
    for (at, page) in document["pages"].as_array().into_iter().flatten().enumerate() {
        let number_ = amount(&page["pageNumber"]).filter(|n| *n != 0.0).unwrap_or((at + 1) as f64).max(1.0);
        let dimensions = Dimensions::of(page);
        let blocks = page["blocks"].as_array().cloned().unwrap_or_default();
        let method = format!("{} {}", text(&page["extractionMethod"]), text(&page["engine"])).to_lowercase();
        if blocks.is_empty() && !method.contains("ocr") && !method.contains("vision") {
            continue;
        }
        let read_by = || {
            ["extractionMethod", "engine"]
                .iter()
                .map(|field| &page[*field])
                .find(|value| truthy(value))
                .cloned()
        };
        let rotation = |page: &Value| {
            number(if truthy(&page["rotation"]) {
                amount(&page["rotation"]).unwrap_or(f64::NAN)
            } else {
                0.0
            })
        };
        for (index, block) in blocks.iter().enumerate() {
            let Some(geometry) = geometry(&block["box"], &dimensions) else { continue };
            let said = trim(&text(&block["text"])).to_string();
            let confidence = figure(block, "score");
            let kind = text(&block["contentType"]).trim().to_lowercase();
            let kind = if CONTENT_TYPES.contains(&kind.as_str()) { kind } else { "unknown".into() };
            let odd = suspicious(&said);
            let plausible = plausibility_with(&said, known);
            let folded = fold(&said);
            let alternatives: Vec<Value> = block["alternatives"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|other| {
                    json!({
                        "text": trim(&text(&other["text"])),
                        "score": figure(other, "score").map_or(Value::Null, number),
                        "engine": if truthy(&other["engine"]) { json!(text(&other["engine"])) } else { Value::Null },
                    })
                })
                .filter(|other| other["text"] != "" && fold(other["text"].as_str().unwrap_or_default()) != folded)
                .collect();
            let error = if said.is_empty() {
                "empty-detection"
            } else if confidence.is_some_and(|sure| sure < threshold) {
                "low-confidence"
            } else if let Some(odd) = odd.filter(|_| confidence.is_none_or(|sure| sure < 0.92)) {
                odd
            } else if !alternatives.is_empty() {
                "engine-disagreement"
            } else if plausible["shouldReview"] == true {
                "implausible-text"
            } else {
                continue;
            };
            let tokens: Vec<Value> = plausible["suspiciousTokens"].as_array().cloned().unwrap_or_default();
            let likely = figure(block, "handwritingLikelihood").map_or(Value::Null, number);
            let engine =
                if truthy(&block["engine"]) { block["engine"].clone() } else { or_null(&page["engine"]) };
            found.push(json!({
                "documentId": document["id"],
                "pageNumber": number(number_),
                "sourceKey": source_key(number_, &geometry, Some(index)),
                "sourceBlockIndex": index,
                "geometry": geometry,
                "ocrText": said,
                "latestOcrText": said,
                "confidence": confidence.map_or(Value::Null, number),
                "errorType": error,
                "contentType": content_type(&said, &geometry),
                "metadata": {
                    "rawText": first_of(&block["rawText"], &block["text"]),
                    "normalizedText": first_of(&block["normalizedText"], &block["text"]),
                    "detectedContentType": kind,
                    "handwritingLikelihood": likely,
                    "pageRotation": rotation(page),
                    "dimensionsInferred": dimensions.inferred,
                    "extractionMethod": read_by().unwrap_or(json!("ocr")),
                    "engine": engine,
                    "provenance": block["provenance"].as_array().cloned().unwrap_or_default(),
                    "alternatives": alternatives,
                    "plausibility": {
                        "score": plausible["score"],
                        "suspiciousTokens": tokens.into_iter().take(8).collect::<Vec<_>>(),
                    },
                    "layoutType": or_null(&page["layoutType"]),
                    "blockType": or_null(&block["blockType"]),
                    "htr": null,
                },
            }));
        }
        if blocks.is_empty() && trim(&text(&page["text"])).is_empty() {
            let geometry = whole_page(&dimensions);
            found.push(json!({
                "documentId": document["id"],
                "pageNumber": number(number_),
                "sourceKey": source_key(number_, &geometry, None),
                "sourceBlockIndex": null,
                "geometry": geometry,
                "ocrText": "",
                "latestOcrText": "",
                "confidence": figure(page, "confidence").map_or(Value::Null, number),
                "errorType": "page-unreadable",
                "contentType": "zone",
                "metadata": {
                    "pageRotation": rotation(page),
                    "dimensionsInferred": dimensions.inferred,
                    "extractionMethod": read_by().unwrap_or(json!("ocr")),
                },
            }));
        }
    }
    found
}

/// What each block of a document reads now, where it is: to follow a passage already decided.
fn observed(document: &Value) -> Vec<Observed> {
    let mut found = Vec::new();
    for (at, page) in document["pages"].as_array().into_iter().flatten().enumerate() {
        let number_ = amount(&page["pageNumber"]).filter(|n| *n != 0.0).unwrap_or((at + 1) as f64).max(1.0);
        let dimensions = Dimensions::of(page);
        for (index, block) in page["blocks"].as_array().into_iter().flatten().enumerate() {
            let Some(geometry) = geometry(&block["box"], &dimensions) else { continue };
            found.push(Observed {
                page: number_,
                key: source_key(number_, &geometry, Some(index)),
                block: index as i64,
                said: trim(&text(&block["text"])).to_string(),
                confidence: figure(block, "score"),
                geometry,
            });
        }
    }
    found
}

struct Observed {
    page: f64,
    key: String,
    block: i64,
    geometry: Value,
    said: String,
    confidence: Option<f64>,
}

/// A place to correct as it was kept.
struct Kept_ {
    id: String,
    page: f64,
    key: String,
    block: Option<i64>,
    geometry: Value,
    status: String,
}

/// `Math.max` and `Math.min`, which give nothing when one side is nothing.
fn most(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() { f64::NAN } else { a.max(b) }
}

fn least(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() { f64::NAN } else { a.min(b) }
}

/// How much two places share of what they cover together, as the server measured it.
fn overlap(one: &Value, other: &Value) -> f64 {
    if !truthy(one) || !truthy(other) {
        return 0.0;
    }
    let side = |of: &Value, field: &str| of[field].as_f64().unwrap_or(f64::NAN);
    let (x1, y1, w1, h1) = (side(one, "x"), side(one, "y"), side(one, "width"), side(one, "height"));
    let (x2, y2, w2, h2) = (side(other, "x"), side(other, "y"), side(other, "width"), side(other, "height"));
    let width = most(0.0, least(x1 + w1, x2 + w2) - most(x1, x2));
    let height = most(0.0, least(y1 + h1, y2 + h2) - most(y1, y2));
    let shared = width * height;
    let union = w1 * h1 + w2 * h2 - shared;
    if union > 0.0 { shared / union } else { 0.0 }
}

/// A name nobody else has, as `crypto.randomUUID` makes them.
fn unique() -> String {
    let mut bytes = [0u8; 16];
    let _ = getrandom::fill(&mut bytes);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
}

impl Store {
    /// Finds again the places to correct of a document read again, or just brought in. Those
    /// already decided keep what the student decided, and are told when the reading changed.
    pub(in crate::store) fn found_to_correct(&self, id: &str, threshold: f64) -> Kept<()> {
        let find = "SELECT payload_json FROM documents WHERE id = ?";
        let payload: String = self.database.query_row(find, [id], |row| row.get(0))?;
        let document: Value = serde_json::from_str(&payload).unwrap_or_default();
        let at = now();
        let known: Vec<String> = {
            let find = "SELECT correction_text, latest_ocr_text FROM ocr_correction_zones
                WHERE document_id = ? AND resolution_kind IN ('correction', 'accepted')
                ORDER BY page_number ASC, COALESCE(source_block_index, 2147483647) ASC, detected_at ASC";
            let mut find = self.database.prepare(find)?;
            let rows = find.query_map([id], |row| {
                Ok([row.get::<_, Option<String>>(0)?, row.get::<_, Option<String>>(1)?])
            })?;
            let mut known = Vec::new();
            for row in rows {
                known.extend(row?.into_iter().flatten().filter(|said| !said.is_empty()));
            }
            known
        };
        let kept: Vec<Kept_> = {
            let find = "SELECT id, page_number, source_key, source_block_index, geometry_json, status
                FROM ocr_correction_zones WHERE document_id = ?
                ORDER BY page_number ASC, COALESCE(source_block_index, 2147483647) ASC, detected_at ASC";
            let mut find = self.database.prepare(find)?;
            let rows = find.query_map([id], |row| {
                let geometry: Option<String> = row.get(4)?;
                Ok(Kept_ {
                    id: row.get(0)?,
                    page: row.get(1)?,
                    key: row.get(2)?,
                    block: row.get(3)?,
                    geometry: geometry
                        .and_then(|said| serde_json::from_str(&said).ok())
                        .unwrap_or(Value::Null),
                    status: row.get(5)?,
                })
            })?;
            rows.collect::<Result<_, _>>()?
        };
        // By its name, the last one kept under it.
        let exact = |key: &str| kept.iter().rev().find(|zone| zone.key == key);
        let mut used: Vec<String> = Vec::new();
        let asleep = "UPDATE ocr_correction_zones SET active = 0, updated_at = ? WHERE document_id = ?";
        self.database.execute(asleep, rusqlite::params![at, id])?;
        let add = "INSERT INTO ocr_correction_zones(id, document_id, page_number, source_key, source_block_index,
                geometry_json, ocr_text, latest_ocr_text, correction_text, confidence, error_type, content_type,
                status, resolution_kind, active, conflict, detected_at, updated_at, resolved_at, payload_json)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'pending', NULL, 1, 0, ?, ?, NULL, ?)";
        let again = "UPDATE ocr_correction_zones SET
                page_number = ?, source_key = ?, source_block_index = ?, geometry_json = ?,
                ocr_text = CASE WHEN status IN ('corrected', 'ignored') THEN ocr_text ELSE ? END,
                latest_ocr_text = ?,
                correction_text = CASE WHEN status IN ('corrected', 'ignored', 'in_progress') THEN correction_text ELSE ? END,
                confidence = ?, error_type = ?, content_type = ?, active = 1,
                conflict = CASE WHEN status IN ('corrected', 'ignored') AND latest_ocr_text <> ? THEN 1 ELSE conflict END,
                updated_at = ?, payload_json = ?
            WHERE id = ?";
        for zone in detected(&document, threshold, &known) {
            let said = text(&zone["ocrText"]);
            let page = zone["pageNumber"].as_f64().unwrap_or(1.0);
            let block = zone["sourceBlockIndex"].as_i64();
            let mut current = exact(&text(&zone["sourceKey"]));
            if current.is_none() && block.is_some() {
                current = kept
                    .iter()
                    .find(|other| !used.contains(&other.id) && other.page == page && other.block == block);
            }
            if current.is_none() {
                let mut near: Vec<&Kept_> = kept
                    .iter()
                    .filter(|other| {
                        !used.contains(&other.id)
                            && other.page == page
                            && overlap(&other.geometry, &zone["geometry"]) >= 0.68
                    })
                    .collect();
                near.sort_by(|a, b| {
                    let (a, b) =
                        (overlap(&a.geometry, &zone["geometry"]), overlap(&b.geometry, &zone["geometry"]));
                    b.partial_cmp(&a).unwrap_or(std::cmp::Ordering::Equal)
                });
                current = near.first().copied();
            }
            let Some(current) = current else {
                let new = format!("ocr-zone-{}", unique());
                self.database.execute(
                    add,
                    rusqlite::params![
                        new,
                        id,
                        zone["pageNumber"].as_f64(),
                        text(&zone["sourceKey"]),
                        zone["sourceBlockIndex"].as_u64(),
                        zone["geometry"].to_string(),
                        said,
                        said,
                        said,
                        zone["confidence"].as_f64(),
                        text(&zone["errorType"]),
                        text(&zone["contentType"]),
                        at,
                        at,
                        zone["metadata"].to_string(),
                    ],
                )?;
                used.push(new);
                continue;
            };
            used.push(current.id.clone());
            self.database.execute(
                again,
                rusqlite::params![
                    zone["pageNumber"].as_f64(),
                    text(&zone["sourceKey"]),
                    zone["sourceBlockIndex"].as_u64(),
                    zone["geometry"].to_string(),
                    said,
                    said,
                    said,
                    zone["confidence"].as_f64(),
                    text(&zone["errorType"]),
                    text(&zone["contentType"]),
                    said,
                    at,
                    zone["metadata"].to_string(),
                    current.id,
                ],
            )?;
        }
        // What was decided and is no longer doubtful: still followed, where it is read now.
        let seen = observed(&document);
        let follow = "UPDATE ocr_correction_zones SET
                page_number = ?, source_key = ?, source_block_index = ?, geometry_json = ?,
                latest_ocr_text = ?, confidence = ?, active = 1,
                conflict = CASE WHEN latest_ocr_text <> ? AND correction_text <> ? THEN 1 ELSE conflict END,
                updated_at = ?
            WHERE id = ?";
        let decided: Vec<&Kept_> = kept
            .iter()
            .filter(|zone| {
                !used.contains(&zone.id) && ["corrected", "ignored"].contains(&zone.status.as_str())
            })
            .collect();
        for current in decided {
            let mut near: Vec<(&Observed, f64)> = seen
                .iter()
                .filter(|other| other.page == current.page)
                .map(|other| (other, overlap(&current.geometry, &other.geometry)))
                .filter(|(other, shared)| {
                    other.key == current.key || current.block == Some(other.block) || *shared >= 0.68
                })
                .collect();
            near.sort_by(|(a, a_shared), (b, b_shared)| {
                let named = |other: &Observed| u8::from(other.key == current.key);
                let placed = |other: &Observed| u8::from(current.block == Some(other.block));
                named(b)
                    .cmp(&named(a))
                    .then(placed(b).cmp(&placed(a)))
                    .then(b_shared.partial_cmp(a_shared).unwrap_or(std::cmp::Ordering::Equal))
            });
            let Some((other, _)) = near.first() else { continue };
            let key = match exact(&other.key) {
                Some(named) if named.id != current.id => current.key.clone(),
                _ => other.key.clone(),
            };
            self.database.execute(
                follow,
                rusqlite::params![
                    other.page,
                    key,
                    other.block,
                    other.geometry.to_string(),
                    other.said,
                    other.confidence,
                    other.said,
                    other.said,
                    at,
                    current.id,
                ],
            )?;
            used.push(current.id.clone());
        }
        let counts = "SELECT COUNT(*), COALESCE(SUM(CASE WHEN status IN ('pending', 'in_progress') THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN status IN ('in_progress', 'corrected', 'ignored') THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN status = 'ignored' THEN 1 ELSE 0 END), 0)
            FROM ocr_correction_zones WHERE document_id = ? AND active = 1";
        let (total, unresolved, started, ignored): (i64, i64, i64, i64) =
            self.database
                .query_row(counts, [id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?;
        let status = match () {
            _ if total == 0 => "clean",
            _ if unresolved > 0 && started > 0 => "in_progress",
            _ if unresolved > 0 => "pending",
            _ if ignored == total => "ignored",
            _ => "corrected",
        };
        let print = document["contentFingerprint"].as_str().map(String::from);
        let save = "INSERT INTO ocr_correction_state(document_id, content_fingerprint, status, zone_count,
                unresolved_count, analyzed_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)
            ON CONFLICT(document_id) DO UPDATE SET content_fingerprint = excluded.content_fingerprint,
                status = excluded.status, zone_count = excluded.zone_count,
                unresolved_count = excluded.unresolved_count, analyzed_at = excluded.analyzed_at,
                updated_at = excluded.updated_at";
        self.database.execute(save, rusqlite::params![id, print, status, total, unresolved, at])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_texts_are_told() {
        assert_eq!(suspicious("Bonjour à tous"), None);
        assert_eq!(suspicious("aaaaa"), Some("uncertain-characters"));
        assert_eq!(suspicious("la suite (voir"), Some("incomplete-text"));
        // As JavaScript counts a letter with an accent among the signs around a word.
        assert_eq!(suspicious("lé a b c d"), Some("incoherent-text"));
        assert_eq!(threshold(None), 0.78);
        assert_eq!(threshold(Some("2".into())), 0.98);
    }

    #[test]
    fn an_unsure_block_is_a_place_to_correct() {
        let document = json!({ "id": "doc-1", "pages": [{
            "pageNumber": 1, "text": "Bonjour", "extractionMethod": "windows-ocr", "engine": "windows-ocr",
            "imageWidth": 100, "imageHeight": 50,
            "blocks": [
                { "text": "Bonjour", "score": 0.5, "box": [[10, 10], [60, 10], [60, 20], [10, 20]] },
                { "text": "le cours de chimie", "score": 0.95, "box": [10, 30, 90, 40] },
            ],
        }] });
        let found = detected(&document, THRESHOLD, &[]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0]["errorType"], "low-confidence");
        assert_eq!(found[0]["contentType"], "word");
        assert_eq!(found[0]["geometry"]["x"], json!(0.1));
        assert_eq!(found[0]["geometry"]["page"], json!({ "width": 100, "height": 50, "inferred": false }));
        assert_eq!(found[0]["sourceKey"].as_str().unwrap().len(), 40);
    }
}
