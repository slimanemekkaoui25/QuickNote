//! Where the words read on a page stand: in plain lines, in columns or in a table, and in which
//! order they are read. Then what two engines read of the same page, put together. As the server did.

use serde_json::{Map, Value, json};

use crate::store::loose::{amount, figure, length, round, text, trim};
use crate::store::number;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

/// `Number(value)` when that is a finite number.
fn finite(value: &Value) -> Option<f64> {
    amount(value)
}

/// The sides of a box written as four numbers or as its corners, when it has an inside.
pub fn bounds(value: &Value) -> Option<Bounds> {
    let corners = value.as_array().filter(|corners| !corners.is_empty())?;
    let made = |left, top, right, bottom| {
        let bounds = Bounds { left, top, right, bottom };
        (right > left && bottom > top).then_some(bounds)
    };
    if corners.len() >= 4 {
        let four: Vec<f64> = corners[..4].iter().map_while(finite).collect();
        if let [left, top, right, bottom] = four[..] {
            return made(left, top, right, bottom);
        }
    }
    let points = points(corners);
    if points.is_empty() {
        return None;
    }
    let least = |of: fn(&(f64, f64)) -> f64| points.iter().map(of).fold(f64::INFINITY, f64::min);
    let most = |of: fn(&(f64, f64)) -> f64| points.iter().map(of).fold(f64::NEG_INFINITY, f64::max);
    made(least(|p| p.0), least(|p| p.1), most(|p| p.0), most(|p| p.1))
}

/// The corners of a box written as points.
pub fn points(corners: &[Value]) -> Vec<(f64, f64)> {
    let point = |point: &Value| {
        let point = point.as_array().filter(|point| point.len() >= 2)?;
        Some((amount(&point[0]).unwrap_or(f64::NAN), amount(&point[1]).unwrap_or(f64::NAN)))
    };
    corners.iter().filter_map(point).filter(|(x, y)| x.is_finite() && y.is_finite()).collect()
}

/// Values close to one another, by their mean: each cluster names its items.
struct Cluster {
    center: f64,
    items: Vec<usize>,
}

fn clusters(values: &[f64], tolerance: f64) -> Vec<Cluster> {
    let mut order: Vec<usize> = (0..values.len()).collect();
    order.sort_by(|a, b| values[*a].total_cmp(&values[*b]));
    let mut clusters: Vec<Cluster> = Vec::new();
    for item in order {
        let value = values[item];
        let at = match clusters.iter().position(|cluster| (cluster.center - value).abs() <= tolerance) {
            Some(at) => at,
            None => {
                clusters.push(Cluster { center: value, items: Vec::new() });
                clusters.len() - 1
            }
        };
        let cluster = &mut clusters[at];
        cluster.items.push(item);
        cluster.center =
            cluster.items.iter().map(|item| values[*item]).sum::<f64>() / cluster.items.len() as f64;
    }
    clusters.sort_by(|a, b| a.center.total_cmp(&b.center));
    clusters
}

/// A block of a page whose box is known: `at` is its place among the blocks of the page.
#[derive(Clone, Copy)]
struct Measured {
    at: usize,
    bounds: Bounds,
}

struct Line {
    top: f64,
    bottom: f64,
    center: f64,
    height: f64,
    /// Indexes in the blocks given.
    blocks: Vec<usize>,
}

fn middle(bounds: &Bounds) -> f64 {
    (bounds.top + bounds.bottom) / 2.0
}

fn tall(bounds: &Bounds) -> f64 {
    (bounds.bottom - bounds.top).max(1.0)
}

/// The blocks gathered in lines, top to bottom, each line left to right.
fn lines(blocks: &[Measured]) -> Vec<Line> {
    let mut order: Vec<usize> = (0..blocks.len()).collect();
    order.sort_by(|a, b| {
        let (a, b) = (&blocks[*a].bounds, &blocks[*b].bounds);
        js_order(a.top - b.top).then(js_order(a.left - b.left))
    });
    let mut lines: Vec<Line> = Vec::new();
    for item in order {
        let bounds = blocks[item].bounds;
        let height = tall(&bounds);
        let center = middle(&bounds);
        let mut best: Option<usize> = None;
        let mut best_score = f64::NEG_INFINITY;
        for (at, line) in lines.iter().enumerate() {
            let overlap = (bounds.bottom.min(line.bottom) - bounds.top.max(line.top)).max(0.0);
            let overlap = overlap / height.min(line.height).max(1.0);
            let distance = (center - line.center).abs();
            let tolerance = (height.min(line.height) * 0.28).max(5.0);
            if overlap < 0.5 && distance > tolerance {
                continue;
            }
            let score = overlap - distance / (height + line.height).max(1.0);
            if score > best_score {
                best = Some(at);
                best_score = score;
            }
        }
        let at = best.unwrap_or_else(|| {
            let top = bounds.top;
            lines.push(Line { top, bottom: bounds.bottom, center, height, blocks: Vec::new() });
            lines.len() - 1
        });
        let line = &mut lines[at];
        line.blocks.push(item);
        line.top = line.top.min(bounds.top);
        line.bottom = line.bottom.max(bounds.bottom);
        let count = line.blocks.len() as f64;
        line.center = line.blocks.iter().map(|block| middle(&blocks[*block].bounds)).sum::<f64>() / count;
        line.height = line.blocks.iter().map(|block| tall(&blocks[*block].bounds)).sum::<f64>() / count;
    }
    lines.sort_by(|a, b| js_order(a.top - b.top));
    for line in &mut lines {
        line.blocks.sort_by(|a, b| js_order(blocks[*a].bounds.left - blocks[*b].bounds.left));
    }
    lines
}

/// What a comparison of JavaScript gives to its sort.
fn js_order(difference: f64) -> std::cmp::Ordering {
    difference.partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal)
}

fn nearest(clusters: &[Cluster], value: f64) -> usize {
    let (mut selected, mut distance) = (0, f64::INFINITY);
    for (at, cluster) in clusters.iter().enumerate() {
        let next = (cluster.center - value).abs();
        if next < distance {
            selected = at;
            distance = next;
        }
    }
    selected
}

fn with(page: &Value, fields: Value) -> Value {
    let mut kept: Map<String, Value> = page.as_object().cloned().unwrap_or_default();
    kept.extend(fields.as_object().cloned().unwrap_or_default());
    Value::Object(kept)
}

/// The texts of these blocks that say something, joined.
fn joined(blocks: &[Value], line: &[usize], between: &str) -> String {
    let texts: Vec<String> =
        line.iter().map(|at| text(&blocks[*at]["text"])).filter(|said| !said.is_empty()).collect();
    texts.join(between)
}

/// A page laid out: the order of its blocks, and its text read in that order.
pub fn page(page: &Value) -> Value {
    if page["layoutType"] == "structured" {
        // Laid out already by its engine, tables and formulas written out: rebuilt from its lines,
        // it would lose them.
        let said = text(&page["text"]);
        return with(
            page,
            json!({ "textLength": length(&said), "layoutConfidence": 0.9, "structuredText": said }),
        );
    }
    let given: Vec<Value> = page["blocks"].as_array().cloned().unwrap_or_default();
    let measured: Vec<Measured> = given
        .iter()
        .enumerate()
        .filter_map(|(at, block)| bounds(&block["box"]).map(|bounds| Measured { at, bounds }))
        .collect();
    if measured.is_empty() {
        let said = text(&page["text"]);
        return with(page, json!({ "layoutType": "plain", "layoutConfidence": 0, "structuredText": said }));
    }
    let widest = measured.iter().fold(1.0, |most: f64, block| most.max(block.bounds.right));
    let highest = measured.iter().fold(1.0, |most: f64, block| most.max(block.bounds.bottom));
    let side = |field: &str, inferred: f64| {
        let given = amount(&page[field]).filter(|side| *side != 0.0);
        given.unwrap_or(inferred).max(1.0)
    };
    let (width, height) = (side("imageWidth", widest), side("imageHeight", highest));
    // The blocks measured, and their texts, by their place among them.
    let texts: Vec<Value> = measured.iter().map(|block| given[block.at].clone()).collect();
    let lines = lines(&measured);
    let lefts: Vec<f64> = measured.iter().map(|block| block.bounds.left / width).collect();
    let repeated: Vec<Cluster> = clusters(&lefts, 0.075).into_iter().filter(|c| c.items.len() >= 2).collect();
    let several = lines.iter().filter(|line| line.blocks.len() >= 2).count();
    let ratio = several as f64 / lines.len().max(1) as f64;
    let table = lines.len() >= 3 && several >= 3 && ratio >= 0.3 && (2..=8).contains(&repeated.len());
    let least = 3.max((lines.len() as f64 * 0.35).floor() as usize);
    let strong: Vec<&Cluster> = repeated.iter().filter(|cluster| cluster.items.len() >= least).collect();
    let gaps: Vec<f64> = strong.windows(2).map(|two| two[1].center - two[0].center).collect();
    let columns = !table && (2..=3).contains(&strong.len()) && gaps.iter().any(|gap| *gap >= 0.2);
    let kind = if table {
        "table"
    } else if columns {
        "columns"
    } else {
        "plain"
    };
    let center = |block: &Measured| (block.bounds.left + block.bounds.right) / 2.0 / width;
    let strong_owned: Vec<Cluster> = strong
        .iter()
        .map(|cluster| Cluster { center: cluster.center, items: cluster.items.clone() })
        .collect();

    let (ordered, structured): (Vec<usize>, String) = match kind {
        "columns" => {
            let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); strong_owned.len()];
            for (at, block) in measured.iter().enumerate() {
                buckets[nearest(&strong_owned, center(block))].push(at);
            }
            let mut ordered = Vec::new();
            let mut parts = Vec::new();
            for bucket in &buckets {
                let column: Vec<Measured> = bucket.iter().map(|at| measured[*at]).collect();
                let mut said = Vec::new();
                for line in self::lines(&column) {
                    let line: Vec<usize> = line.blocks.iter().map(|at| bucket[*at]).collect();
                    ordered.extend(line.iter().copied());
                    let words = joined(&texts, &line, " ");
                    if !words.is_empty() {
                        said.push(words);
                    }
                }
                let said = said.join("\n");
                if !said.is_empty() {
                    parts.push(said);
                }
            }
            (ordered, parts.join("\n\n"))
        }
        _ => {
            let between = if table { " | " } else { " " };
            let ordered = lines.iter().flat_map(|line| line.blocks.iter().copied()).collect();
            let said: Vec<String> = lines
                .iter()
                .map(|line| joined(&texts, &line.blocks, between))
                .filter(|said| !said.is_empty())
                .collect();
            (ordered, said.join("\n"))
        }
    };

    let mut blocks: Vec<Value> = given.clone();
    for (at, block) in measured.iter().enumerate() {
        let line = lines.iter().position(|line| line.blocks.contains(&at)).unwrap_or(0);
        let order = ordered.iter().position(|kept| *kept == at).unwrap_or(block.at);
        let column = match kind {
            "plain" => 0,
            "columns" => nearest(&strong_owned, center(block)),
            _ => nearest(&repeated, center(block)),
        };
        let fields = json!({
            "lineId": format!("line-{line}"),
            "columnIndex": column,
            "readingOrder": order,
            "regionId": format!("{kind}-{column}"),
            "blockType": if table { "table-cell" } else { "text" },
        });
        blocks[block.at] = with(&given[block.at], fields);
    }
    // `Number(block.readingOrder ?? Number.MAX_SAFE_INTEGER)`.
    let rank = |block: &Value| match &block["readingOrder"] {
        Value::Null => 9_007_199_254_740_991.0,
        order => amount(order).unwrap_or(f64::NAN),
    };
    blocks.sort_by(|a, b| js_order(rank(a) - rank(b)));
    let confidence = match kind {
        "table" => (0.55 + ratio * 0.35).min(1.0),
        "columns" => (0.6 + gaps.iter().fold(0.0, |most: f64, gap| most.max(*gap)) * 0.5).min(1.0),
        _ => 0.75,
    };
    let said = if structured.is_empty() { text(&page["text"]) } else { structured.clone() };
    with(
        page,
        json!({
            "text": said,
            "textLength": length(&said),
            "blocks": blocks,
            "layoutType": kind,
            "layoutConfidence": number(round(confidence * 1000.0) / 1000.0),
            "structuredText": structured,
            "layoutMetrics": {
                "width": number(width),
                "height": number(height),
                "lineCount": lines.len(),
                "multiBlockLineCount": several,
                "repeatedColumnCount": repeated.len(),
            },
        }),
    )
}

/// Each page of a reading laid out, and its text read again from them.
pub fn result(result: &Value) -> Value {
    let pages: Vec<Value> = result["pages"].as_array().into_iter().flatten().map(page).collect();
    let texts: Vec<String> =
        pages.iter().map(|page| text(&page["text"])).filter(|said| !said.is_empty()).collect();
    let joined = texts.join("\n\n");
    let said = match trim(&joined) {
        "" => trim(&text(&result["text"])).to_string(),
        said => said.to_string(),
    };
    let blocks: Vec<Value> =
        pages.iter().flat_map(|page| page["blocks"].as_array().cloned().unwrap_or_default()).collect();
    let mut kinds: Vec<Value> = Vec::new();
    for page in &pages {
        let kind = &page["layoutType"];
        if !text(kind).is_empty() && !kinds.contains(kind) {
            kinds.push(kind.clone());
        }
    }
    with(result, json!({ "text": said, "pages": pages, "blocks": blocks, "layoutTypes": kinds }))
}

/// How much two boxes are one: what they share over what they cover.
pub fn overlap(first: &Value, second: &Value) -> f64 {
    let (Some(a), Some(b)) = (bounds(first), bounds(second)) else { return 0.0 };
    let width = (a.right.min(b.right) - a.left.max(b.left)).max(0.0);
    let height = (a.bottom.min(b.bottom) - a.top.max(b.top)).max(0.0);
    let shared = width * height;
    let area = |s: &Bounds| (s.right - s.left).max(0.0) * (s.bottom - s.top).max(0.0);
    let union = area(&a) + area(&b) - shared;
    if union > 0.0 { shared / union } else { 0.0 }
}

/// How good a page read is, to choose among engines.
fn worth(page: &Value) -> f64 {
    let confidence = figure(page, "confidence").unwrap_or(0.0);
    let score = figure(page, "score").unwrap_or(confidence * 100.0);
    score + (length(trim(&text(&page["text"]))) as f64 / 120.0).min(12.0)
}

/// `Number(value || 0)`.
fn or_zero(value: &Value) -> f64 {
    if crate::store::loose::truthy(value) { amount(value).unwrap_or(f64::NAN) } else { 0.0 }
}

/// What a reading says of a block, as another reading of it.
fn other(block: &Value, engine: Value) -> Value {
    json!({ "text": block["text"], "score": figure(block, "score").map_or(Value::Null, number), "engine": engine })
}

/// The blocks of the same page read by several engines: one for each place, the surest.
fn merged(pages: &[Value]) -> Vec<Value> {
    let mut merged: Vec<Value> = Vec::new();
    let engine_of = |block: &Value, page: &Value| {
        if crate::store::loose::truthy(&block["engine"]) {
            block["engine"].clone()
        } else {
            page["engine"].clone()
        }
    };
    for page in pages {
        for block in page["blocks"].as_array().into_iter().flatten() {
            let engine = engine_of(block, page);
            let Some(at) = merged.iter().position(|kept| overlap(&kept["box"], &block["box"]) >= 0.62) else {
                let provenance: Vec<Value> =
                    [engine].into_iter().filter(crate::store::loose::truthy).collect();
                merged.push(with(block, json!({ "provenance": provenance })));
                continue;
            };
            let existing = merged[at].clone();
            let preferred =
                if or_zero(&block["score"]) > or_zero(&existing["score"]) { block } else { &existing };
            let listed = |value: &Value| value.as_array().cloned().unwrap_or_default();
            let mut all = listed(&existing["alternatives"]);
            all.extend(listed(&block["alternatives"]));
            all.push(other(&existing, engine_of(&existing, page)));
            all.push(other(block, engine.clone()));
            let mut alternatives: Vec<Value> = Vec::new();
            for (index, alternative) in all.iter().enumerate() {
                let first = all.iter().position(|seen| {
                    seen["text"] == alternative["text"] && seen["engine"] == alternative["engine"]
                });
                if crate::store::loose::truthy(&alternative["text"])
                    && alternative["text"] != preferred["text"]
                    && first == Some(index)
                {
                    alternatives.push(alternative.clone());
                }
            }
            let mut provenance: Vec<Value> = Vec::new();
            for engine in listed(&existing["provenance"]).into_iter().chain([engine]) {
                if crate::store::loose::truthy(&engine) && !provenance.contains(&engine) {
                    provenance.push(engine);
                }
            }
            merged[at] = with(preferred, json!({ "alternatives": alternatives, "provenance": provenance }));
        }
    }
    merged
}

/// What several engines read of the same file, put together page by page.
pub fn fused(results: &[Value]) -> Option<Value> {
    let candidates: Vec<&Value> = results
        .iter()
        .filter(|result| {
            result["pages"].as_array().is_some_and(|pages| !pages.is_empty())
                || crate::store::loose::truthy(&result["text"])
        })
        .collect();
    match candidates.len() {
        0 => return None,
        1 => return Some(self::result(candidates[0])),
        _ => {}
    }
    let mut numbers: Vec<f64> = Vec::new();
    for result in &candidates {
        for page in result["pages"].as_array().into_iter().flatten() {
            let number = amount(&page["pageNumber"]).unwrap_or(f64::NAN);
            if !numbers.iter().any(|kept| kept.to_bits() == number.to_bits()) {
                numbers.push(number);
            }
        }
    }
    numbers.sort_by(|a, b| js_order(a - b));
    let pages: Vec<Value> = numbers
        .iter()
        .map(|number| {
            let read: Vec<Value> = candidates
                .iter()
                .flat_map(|result| {
                    let pages = result["pages"].as_array().cloned().unwrap_or_default();
                    pages.into_iter().filter(|page| amount(&page["pageNumber"]) == Some(*number)).map(
                        |page| {
                            let engine = if crate::store::loose::truthy(&page["engine"]) {
                                page["engine"].clone()
                            } else {
                                result["engine"].clone()
                            };
                            with(&page, json!({ "engine": engine }))
                        },
                    )
                })
                .collect();
            let mut ranked = read.clone();
            ranked.sort_by(|a, b| js_order(worth(b) - worth(a)));
            let preferred = &ranked[0];
            let blocks = merged(&read);
            let blocks = if blocks.is_empty() { preferred["blocks"].clone() } else { json!(blocks) };
            let engine = if read.len() > 1 { json!("hybrid") } else { preferred["engine"].clone() };
            let mut engines: Vec<Value> = Vec::new();
            for page in &read {
                if crate::store::loose::truthy(&page["engine"]) && !engines.contains(&page["engine"]) {
                    engines.push(page["engine"].clone());
                }
            }
            with(preferred, json!({ "blocks": blocks, "engine": engine, "provenance": engines }))
        })
        .collect();
    let count =
        candidates.iter().map(|result| or_zero(&result["pageCount"])).fold(pages.len() as f64, f64::max);
    let lasted: f64 = candidates.iter().map(|result| or_zero(&result["durationMs"])).sum();
    let peak = candidates.iter().map(|result| or_zero(&result["peakRssBytes"])).fold(0.0, f64::max);
    let ok = pages.iter().any(|page| {
        crate::store::loose::truthy(&page["text"])
            || page["blocks"].as_array().is_some_and(|blocks| !blocks.is_empty())
    });
    let mut fused = self::result(&json!({
        "ok": ok,
        "engine": "hybrid",
        "offline": candidates.iter().all(|result| result["offline"] != false),
        "pages": pages,
        "pageCount": number(count),
        "durationMs": number(lasted),
        "peakRssBytes": number(peak),
        "truncated": candidates.iter().any(|result| crate::store::loose::truthy(&result["truncated"])),
    }));
    let mut engines: Vec<Value> = Vec::new();
    for result in &candidates {
        if crate::store::loose::truthy(&result["engine"]) && !engines.contains(&result["engine"]) {
            engines.push(result["engine"].clone());
        }
    }
    fused["attemptedEngines"] = json!(engines);
    Some(fused)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(said: &str, left: f64, top: f64, right: f64, bottom: f64) -> Value {
        json!({ "text": said, "score": 0.9, "box": [[left, top], [right, top], [right, bottom], [left, bottom]] })
    }

    #[test]
    fn a_table_is_read_row_by_row() {
        let mut blocks = Vec::new();
        for (row, top) in [10.0, 40.0, 70.0].iter().enumerate() {
            blocks.push(block(&format!("a{row}"), 10.0, *top, 60.0, top + 20.0));
            blocks.push(block(&format!("b{row}"), 300.0, *top, 360.0, top + 20.0));
        }
        let read = page(&json!({ "text": "", "blocks": blocks, "imageWidth": 600, "imageHeight": 400 }));
        assert_eq!(read["layoutType"], "table");
        assert_eq!(read["text"], "a0 | b0\na1 | b1\na2 | b2");
        assert_eq!(read["blocks"][1]["regionId"], "table-1");
        assert_eq!(read["layoutConfidence"], json!(0.9));
    }

    #[test]
    fn lines_are_read_left_to_right_then_down() {
        let blocks =
            vec![block("monde", 120.0, 10.0, 200.0, 30.0), block("Bonjour", 10.0, 12.0, 100.0, 30.0)];
        let read = page(&json!({ "text": "monde\nBonjour", "blocks": blocks }));
        assert_eq!(read["layoutType"], "plain");
        assert_eq!(read["text"], "Bonjour monde");
        assert_eq!(read["blocks"][0]["text"], "Bonjour");
        assert_eq!(read["layoutConfidence"], json!(0.75));
        let page = page(&json!({ "text": "x", "layoutType": "structured" }));
        assert_eq!(page["layoutConfidence"], json!(0.9));
    }
}
