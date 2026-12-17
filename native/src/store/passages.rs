//! The passages a machine was not sure of, and what the student decides of each. The server finds them.

use rusqlite::{OptionalExtension, Row};
use serde::Deserialize;
use serde_json::{Value, json};

use super::documents::{count, read_again};
use super::loose::{amount, cut, length, text, trim};
use super::quality::mean;
use super::shape::{pages, sides, tidy, version};
use super::{Kept, Store, now, refused};
use crate::doubt::{Bench, Details, Doubt, Seen, Turned, Verdict, Zone};

/// How long a correction may be.
const LONGEST: usize = 20_000;
/// How much two frames have to share to be of the same passage.
const SAME: f64 = 0.25;

/// A passage, and what is needed to find it in its document.
struct Passage {
    zone: Zone,
    document: String,
    block: Option<usize>,
    /// In dots of the page.
    frame: Option<[f64; 4]>,
    /// What was read first.
    first: String,
}

const FIND: &str = "SELECT id, document_id, page_number, source_block_index, geometry_json, ocr_text,
        latest_ocr_text, correction_text, error_type, status, resolution_kind, payload_json
    FROM ocr_correction_zones WHERE active = 1 AND ";

/// The same, of passages no longer found too.
const FIND_ALL: &str = "SELECT id, document_id, page_number, source_block_index, geometry_json, ocr_text,
        latest_ocr_text, correction_text, error_type, status, resolution_kind, payload_json
    FROM ocr_correction_zones WHERE ";

impl Store {
    /// The documents with passages that were hard to read, the last one read first.
    pub fn doubts(&self) -> Kept<Vec<Doubt>> {
        let find = "SELECT state.document_id, name, json_extract(payload_json, '$.subject'), zone_count,
                unresolved_count
            FROM ocr_correction_state AS state JOIN documents ON documents.id = state.document_id
            WHERE zone_count > 0 ORDER BY analyzed_at DESC, state.document_id";
        let mut find = self.database.prepare_cached(find)?;
        let doubts = find.query_map([], |row| {
            Ok(Doubt {
                document_id: row.get(0)?,
                document_name: row.get(1)?,
                subject: row.get::<_, Option<String>>(2)?.filter(|subject| !subject.is_empty()),
                zone_count: row.get(3)?,
                unresolved_count: row.get(4)?,
            })
        })?;
        Ok(doubts.collect::<Result<_, _>>()?)
    }

    /// A document with its passages, in the order they are read.
    pub fn bench(&self, document: &str) -> Kept<Bench> {
        let held = self.document(document)?;
        let pages = held["pages"].as_array().map_or(&[][..], Vec::as_slice);
        let count = amount(&held["pageCount"]).unwrap_or_default().max(1.0) as usize;
        let turned = |number: usize| {
            let page = pages.iter().find(|page| page["pageNumber"] == number);
            let rotation = page.and_then(|page| amount(&page["rotation"])).unwrap_or_default();
            Turned { rotation: rotation as f32 }
        };
        let find = format!(
            "{FIND} document_id = ? ORDER BY page_number, COALESCE(source_block_index, 2147483647), detected_at"
        );
        let mut find = self.database.prepare_cached(&find)?;
        let zones = find.query_map([document], passage)?.collect::<Result<Vec<_>, _>>()?;
        Ok(Bench {
            document: Seen { pages: (1..=count).map(turned).collect() },
            zones: zones.into_iter().map(|passage| passage.zone).collect(),
        })
    }

    /// Keeps what is being written of a passage, for later.
    pub fn jot(&self, zone: &str, said: &str) -> Kept<()> {
        self.writing(|| {
            let passage = self.passage(zone)?;
            let save = "UPDATE ocr_correction_zones SET correction_text = ?, status = 'in_progress',
                resolution_kind = NULL, resolved_at = NULL, updated_at = ? WHERE id = ?";
            self.database.execute(save, (cut(said, LONGEST), now(), zone))?;
            self.counted(&passage.document)
        })
    }

    /// Decides of a passage, and puts it right in its document. Says whether that one changed.
    pub fn judge(&self, zone: &str, verdict: Verdict, said: &str) -> Kept<(Zone, Option<String>)> {
        self.writing(|| {
            let passage = self.passage(zone)?;
            let said = said.replace("\r\n", "\n").replace('\r', "\n");
            let (status, kind, said) = match verdict {
                Verdict::Ignore => ("ignored", "ignored", cut(&said, LONGEST).to_string()),
                Verdict::MarkCorrect => {
                    let read = &passage.zone.latest_ocr_text;
                    ("corrected", "accepted", if read.is_empty() { &passage.first } else { read }.clone())
                }
                Verdict::MarkIllegible => ("corrected", "correction", "[illisible]".into()),
                Verdict::Validate => ("corrected", "correction", cut(&said, LONGEST).to_string()),
            };
            let mut changed = None;
            if kind == "correction" {
                if trim(&said).is_empty() {
                    let text = "Saisis une correction avant de la valider.";
                    return Err(refused("OCR_CORRECTION_TEXT_REQUIRED", text));
                }
                changed = self.put_right(&passage, &said)?.then(|| passage.document.clone());
            }
            let save = "UPDATE ocr_correction_zones SET correction_text = ?1, status = ?2,
                resolution_kind = ?3, conflict = 0, resolved_at = ?4, updated_at = ?4 WHERE id = ?5";
            self.database.execute(save, (&said, status, kind, now(), zone))?;
            self.counted(&passage.document)?;
            Ok((self.passage(zone)?.zone, changed))
        })
    }

    /// Back to what was read, to decide again.
    pub fn reopen(&self, zone: &str) -> Kept<Zone> {
        self.writing(|| {
            let passage = self.passage(zone)?;
            let save =
                "UPDATE ocr_correction_zones SET correction_text = latest_ocr_text, status = 'pending',
                resolution_kind = NULL, conflict = 0, resolved_at = NULL, updated_at = ? WHERE id = ?";
            self.database.execute(save, (now(), zone))?;
            self.counted(&passage.document)?;
            Ok(self.passage(zone)?.zone)
        })
    }

    /// Writes again the corrections of a document read again: what the student wrote stays.
    /// Says how many there were.
    pub(super) fn restore_corrections(&self, document: &str) -> Kept<usize> {
        let find = format!(
            "{FIND_ALL} document_id = ? AND resolution_kind = 'correction'
            ORDER BY page_number, COALESCE(source_block_index, 2147483647), detected_at"
        );
        let mut find = self.database.prepare(&find)?;
        let passages = find.query_map([document], passage)?.collect::<Result<Vec<_>, _>>()?;
        let passages: Vec<Passage> =
            passages.into_iter().filter(|passage| !trim(&passage.zone.correction_text).is_empty()).collect();
        for passage in &passages {
            let said = passage.zone.correction_text.replace("\r\n", "\n").replace('\r', "\n");
            self.writing(|| self.put_right(passage, cut(&said, LONGEST)).map(|_| ()))?;
        }
        Ok(passages.len())
    }

    fn passage(&self, zone: &str) -> Kept<Passage> {
        let mut find = self.database.prepare_cached(&format!("{FIND} id = ?"))?;
        let found = find.query_row([zone], passage).optional()?;
        found.ok_or_else(|| refused("OCR_CORRECTION_ZONE_NOT_FOUND", "Zone de correction OCR introuvable."))
    }

    /// Counts what is left to decide in a document.
    pub(super) fn counted(&self, document: &str) -> Kept<()> {
        let count = "SELECT COUNT(*), COALESCE(SUM(status IN ('pending', 'in_progress')), 0),
                COALESCE(SUM(status <> 'pending'), 0), COALESCE(SUM(status = 'ignored'), 0)
            FROM ocr_correction_zones WHERE document_id = ? AND active = 1";
        let read = |row: &Row<'_>| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?));
        let (all, left, begun, ignored): (i64, i64, i64, i64) =
            self.database.query_row(count, [document], read)?;
        let status = match (all, left, begun) {
            (0, ..) => "clean",
            (_, 0, _) if ignored == all => "ignored",
            (_, 0, _) => "corrected",
            (_, _, 0) => "pending",
            _ => "in_progress",
        };
        let save = "INSERT INTO ocr_correction_state(document_id, content_fingerprint, status, zone_count,
                unresolved_count, analyzed_at, updated_at) VALUES (?1, NULL, ?2, ?3, ?4, ?5, ?5)
            ON CONFLICT(document_id) DO UPDATE SET status = excluded.status, zone_count = excluded.zone_count,
                unresolved_count = excluded.unresolved_count, updated_at = excluded.updated_at";
        self.database.execute(save, (document, status, all, left, now()))?;
        Ok(())
    }

    /// Writes a correction in the place of what was misread. Says whether that changed anything.
    fn put_right(&self, passage: &Passage, said: &str) -> Kept<bool> {
        let mut document = self.document(&passage.document)?;
        let mut pages = pages(&document);
        let Some(page) = pages.iter_mut().find(|page| page["pageNumber"] == passage.zone.page_number) else {
            return Err(refused("OCR_CORRECTION_PAGE_NOT_FOUND", "Page OCR introuvable."));
        };
        let edited = page["manualTranscriptEdited"] == true;
        let whole = text(&page["text"]);
        let mut read = vec![passage.zone.latest_ocr_text.clone(), passage.first.clone()];
        let blocks = page["blocks"].as_array_mut().map_or(&mut [][..], Vec::as_mut_slice);
        let now_whole = if let Some(at) = found(blocks, passage) {
            let block = &mut blocks[at];
            let former = text(&block["text"]);
            if former == said {
                return Ok(false);
            }
            read.push(former);
            if block["originalScore"].is_null() {
                block["originalScore"] = block["score"].clone();
            }
            block["score"] = json!(1);
            block["text"] = json!(said);
            block["userCorrected"] = json!(true);
            let lines = || {
                let lines = blocks.iter().map(|block| text(&block["text"])).filter(|line| !line.is_empty());
                lines.collect::<Vec<_>>().join("\n")
            };
            swapped(&whole, &read, said).unwrap_or_else(|| if edited { whole.clone() } else { lines() })
        } else if passage.block.is_some() {
            let there = edited || whole.contains(said);
            let added = || if there { whole.clone() } else { trim(&format!("{whole}\n{said}")).into() };
            let next = swapped(&whole, &read, said).unwrap_or_else(added);
            if next == whole {
                return Ok(false);
            }
            next
        } else if whole == said {
            return Ok(false);
        } else {
            said.into()
        };
        let next = if passage.block.is_none() && blocks.is_empty() { now_whole } else { tidy(&now_whole) };
        page["confidence"] = mean(blocks_of(page), "score").map_or(Value::Null, super::number);
        page["textLength"] = json!(length(&next));
        page["text"] = json!(next);

        let texts = pages.iter().map(|page| text(&page["text"])).filter(|text| !text.is_empty());
        document["extractedText"] = json!(tidy(&texts.collect::<Vec<_>>().join("\n\n")));
        document["pages"] = json!(pages);
        document["contentVersion"] = json!(version(&document) + 1);
        let at = now();
        document["contentUpdatedAt"] = json!(at);
        count(&mut document, "manualCorrections", "lastManualCorrectionAt", &at);
        self.hold(read_again(document))?;
        Ok(true)
    }
}

fn passage(row: &Row<'_>) -> rusqlite::Result<Passage> {
    let geometry: Value = serde_json::from_str(&row.get::<_, String>(4)?).unwrap_or_default();
    let details: Value = serde_json::from_str(&row.get::<_, String>(11)?).unwrap_or_default();
    let side = |name: &str| amount(&geometry["absolute"][name]);
    let frame = || Some([side("left")?, side("top")?, side("right")?, side("bottom")?]);
    Ok(Passage {
        document: row.get(1)?,
        block: row.get(3)?,
        frame: if geometry["absolute"].is_object() { frame() } else { None },
        first: row.get(5)?,
        zone: Zone {
            id: row.get(0)?,
            page_number: row.get(2)?,
            geometry: Option::deserialize(&geometry).unwrap_or_default(),
            latest_ocr_text: row.get(6)?,
            correction_text: row.get(7)?,
            error_type: row.get(8)?,
            status: row.get(9)?,
            resolution_kind: row.get(10)?,
            metadata: Details::deserialize(&details).unwrap_or_default(),
        },
    })
}

fn blocks_of(page: &Value) -> &[Value] {
    page["blocks"].as_array().map_or(&[], Vec::as_slice)
}

/// Which of the pieces read in the page this passage is.
fn found(blocks: &[Value], passage: &Passage) -> Option<usize> {
    let shared = |block: &Value| {
        let sides = sides(&block["box"]).zip(passage.frame);
        sides.map_or(0.0, |(block, frame)| overlap(block, frame))
    };
    let mut best: Option<(usize, f64)> = None;
    for (at, block) in blocks.iter().enumerate() {
        let shared = shared(block);
        if best.is_none_or(|(_, most)| shared > most) {
            best = Some((at, shared));
        }
    }
    match passage.block.filter(|at| *at < blocks.len()) {
        None => best.map(|(at, _)| at),
        Some(at) if passage.frame.is_none() || shared(&blocks[at]) >= SAME => Some(at),
        Some(_) => best.filter(|(_, shared)| *shared >= SAME).map(|(at, _)| at),
    }
}

/// How much of both frames is in each of them.
fn overlap(a: [f64; 4], b: [f64; 4]) -> f64 {
    let area = |[left, top, right, bottom]: [f64; 4]| (right - left).max(0.0) * (bottom - top).max(0.0);
    let both = area([a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])]);
    let all = area(a) + area(b) - both;
    if all > 0.0 { both / all } else { 0.0 }
}

/// The text with the correction in the place of the first of these it holds.
fn swapped(whole: &str, read: &[String], said: &str) -> Option<String> {
    let found = read.iter().find(|text| !text.is_empty() && whole.contains(text.as_str()))?;
    Some(whole.replacen(found.as_str(), said, 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_passage_is_found_again_where_it_was_seen() {
        let blocks = [json!({ "box": [0, 0, 100, 10] }), json!({ "box": [0, 20, 100, 30] })];
        let found = |block: Option<usize>, frame: Option<[f64; 4]>| {
            let zone = Zone {
                id: String::new(),
                page_number: 1,
                geometry: None,
                latest_ocr_text: String::new(),
                correction_text: String::new(),
                error_type: String::new(),
                status: String::new(),
                resolution_kind: None,
                metadata: Details::default(),
            };
            found(&blocks, &Passage { zone, document: String::new(), block, frame, first: String::new() })
        };
        assert_eq!(found(Some(0), None), Some(0));
        assert_eq!(found(Some(0), Some([0.0, 0.0, 100.0, 10.0])), Some(0));
        // Half of it is enough, a tenth is not.
        assert_eq!(found(Some(0), Some([0.0, 0.0, 50.0, 10.0])), Some(0));
        assert_eq!(found(Some(0), Some([0.0, 9.0, 100.0, 10.0])), None);
        // The pieces were read again in another order.
        assert_eq!(found(Some(0), Some([0.0, 20.0, 100.0, 31.0])), Some(1));
        assert_eq!(found(None, Some([0.0, 20.0, 100.0, 31.0])), Some(1));
        assert_eq!(found(Some(7), Some([0.0, 20.0, 100.0, 31.0])), Some(1));
    }
}
