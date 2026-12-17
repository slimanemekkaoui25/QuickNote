//! Pictures and scanned PDFs, read by an OCR engine, then by Gemini where it read badly, as the
//! server read them. One file is read at a time: PP-StructureV3 alone takes several gigabytes.

mod engines;
mod layout;
mod vision;
mod whole;
mod zones;

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

pub use engines::{CANCELLED, Engine, Fault, Structure};
pub use vision::{ADDRESS as GEMINI_ADDRESS, Gemini, VISION as VISION_MODEL};
pub use whole::{Reading as WholeReading, patience as vision_patience};
pub use zones::{THRESHOLD, threshold};

use super::loose::{amount, figure, text, truthy};
use super::number;
use super::quality::{evaluate, of_pages};
use super::shape::{page as shaped, pages as shaped_pages, tidy};
use crate::ai::wire::Stop;

/// What reads the pictures, and what it is told.
pub struct Scanner<'a> {
    pub windows: Option<PathBuf>,
    pub structure: Option<Structure>,
    pub gemini: Option<Gemini>,
    /// A setting given to the server, by its name.
    pub setting: &'a dyn Fn(&str) -> Option<String>,
    pub stop: Stop,
    /// What is being done, for the one waiting.
    pub told: &'a dyn Fn(&str),
}

/// What was read in a file.
pub struct Scanned {
    pub text: String,
    pub method: String,
    pub pages: Vec<Value>,
    pub page_count: usize,
    pub meta: Value,
}

/// The text of a PDF read without the OCR, page by page, as the server's reader gave it.
pub struct Native {
    pub text: String,
    /// The pages that say something, judged.
    pub pages: Vec<Value>,
    pub count: usize,
}

/// One file read at a time, whatever asks it.
static READING: Mutex<()> = Mutex::new(());

fn with(object: &Value, fields: Value) -> Value {
    let mut kept: Map<String, Value> = object.as_object().cloned().unwrap_or_default();
    kept.extend(fields.as_object().cloned().unwrap_or_default());
    Value::Object(kept)
}

fn cancelled() -> Fault {
    Fault::new(CANCELLED, "OCR cancelled.")
}

/// A page with how good its text is, as the server judged the pages it chose among.
pub fn candidate(page: &Value, otherwise: &str) -> Value {
    let at = amount(&page["pageNumber"]).filter(|number| *number != 0.0).unwrap_or(1.0) as usize;
    let normalized = shaped(page, otherwise, at);
    let quality = evaluate(&text(&normalized["text"]), figure(&normalized, "confidence").unwrap_or(0.0));
    let mut warnings: Vec<Value> = Vec::new();
    let all = normalized["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(quality["warnings"].as_array().into_iter().flatten());
    for warning in all {
        if !warnings.contains(warning) {
            warnings.push(warning.clone());
        }
    }
    let mut chosen = with(&normalized, quality);
    chosen["warnings"] = json!(warnings);
    for field in ["engine", "extractionMethod"] {
        if !truthy(&chosen[field]) {
            chosen[field] = json!(otherwise);
        }
    }
    chosen
}

/// The engine that read a page, or how.
fn read_by(page: &Value) -> String {
    let engine = text(&page["engine"]);
    if engine.is_empty() { text(&page["extractionMethod"]) } else { engine }
}

/// The better of two readings of a page.
pub fn better(first: Option<Value>, second: Option<Value>) -> Option<Value> {
    let (first, second) = match (first, second) {
        (None, second) => return second,
        (first, None) => return first,
        (Some(first), Some(second)) => (first, second),
    };
    let first = candidate(&first, &read_by(&first));
    let second = candidate(&second, &read_by(&second));
    let score = |page: &Value| figure(page, "score").unwrap_or(f64::NAN);
    let long = |page: &Value| figure(page, "textLength").unwrap_or(f64::NAN);
    if score(&second) > score(&first) + 2.0
        || (score(&second) >= score(&first) && long(&second) > long(&first) * 1.15)
    {
        return Some(second);
    }
    Some(first)
}

/// Whether a page wants to be read again.
pub fn weak(page: Option<&Value>) -> bool {
    let quality = match page {
        Some(page) => candidate(page, &read_by(page)),
        None => evaluate("", 0.0),
    };
    let unsure =
        quality["engine"] == "paddleocr" && figure(&quality, "confidence").is_some_and(|sure| sure < 0.82);
    matches!(quality["level"].as_str(), Some("failed" | "weak"))
        || figure(&quality, "score").is_none_or(|score| score < 38.0)
        || unsure
}

/// Whether a page read by an engine wants another engine.
fn wants_another(page: &Value) -> bool {
    let level = &page["level"];
    let score = if truthy(&page["score"]) { amount(&page["score"]).unwrap_or(f64::NAN) } else { 0.0 };
    level == "failed"
        || level == "weak"
        || score < 38.0
        || figure(page, "confidence").is_some_and(|sure| sure < 0.72)
}

/// How long the engines may read that many pages.
fn patience(pages: usize, setting: &dyn Fn(&str) -> Option<String>) -> Duration {
    let number = |name: &str| setting(name).and_then(|value| value.trim().parse::<f64>().ok());
    let startup = number("QUICKNOTE_PADDLEOCR_TIMEOUT_MS").filter(|ms| *ms > 0.0).unwrap_or(60_000.0);
    let per_page =
        number("QUICKNOTE_OCR_TIMEOUT_PER_PAGE_MS").filter(|ms| *ms != 0.0).unwrap_or(35_000.0).max(5_000.0);
    let ms = (startup + pages.max(1) as f64 * per_page).min(30.0 * 60_000.0);
    Duration::from_millis(ms as u64)
}

impl Scanner<'_> {
    fn engines(&self, chosen: &str) -> Vec<Engine> {
        let mut engines = Vec::new();
        if chosen == "pp-structure"
            && let Some(structure) = &self.structure
        {
            engines.push(Engine::Structure(structure.clone()));
        }
        if let Some(windows) = &self.windows {
            engines.push(Engine::Windows(windows.clone()));
        }
        engines
    }

    fn vision(&self) -> Option<&Gemini> {
        let disabled = (self.setting)("QUICKNOTE_DISABLE_VISION_OCR").as_deref() == Some("1");
        self.gemini.as_ref().filter(|gemini| vision::usable(Some(gemini), disabled))
    }

    /// Waits for the file read before, unless nobody waits for this one any more.
    fn turn(&self) -> Result<std::sync::MutexGuard<'static, ()>, Fault> {
        let mut said = false;
        loop {
            match READING.try_lock() {
                Ok(turn) => return Ok(turn),
                Err(std::sync::TryLockError::Poisoned(poisoned)) => return Ok(poisoned.into_inner()),
                Err(std::sync::TryLockError::WouldBlock) => {}
            }
            if (self.stop)() {
                return Err(cancelled());
            }
            if !said {
                (self.told)("En attente : un autre fichier est en cours de lecture.");
                said = true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// The file read by the engines in their order, each reading again what the one before read
    /// badly, as the server's orchestrator did.
    fn orchestrated(
        &self,
        chosen: &str,
        file: &Path,
        work: &Path,
        pages: &[u64],
        count: usize,
    ) -> Result<Value, Fault> {
        let timeout = patience(count, self.setting);
        let stop = self.stop.clone();
        let stop = move || stop();
        let mut candidates = Vec::new();
        let mut last: Option<Fault> = None;
        let mut targeted: Vec<u64> = pages.to_vec();
        for engine in self.engines(chosen) {
            if !engine.ready() {
                continue;
            }
            let asked =
                engines::Asked { file, work, pages: &targeted, page_count: count, timeout, stop: &stop };
            match engines::read(&engine, &asked) {
                Ok(read) => {
                    let read = layout::result(&engines::normalized(&read, engine.id()));
                    let empty = read["ok"] != true || text(&read["text"]).trim().is_empty();
                    let pages = read["pages"].as_array().cloned().unwrap_or_default();
                    let again = empty || pages.iter().any(wants_another);
                    candidates.push(read);
                    if !again {
                        break;
                    }
                    let weak: Vec<u64> = pages
                        .iter()
                        .filter(|page| wants_another(page))
                        .filter_map(|page| amount(&page["pageNumber"]))
                        .filter(|number| *number > 0.0)
                        .map(|number| number as u64)
                        .collect();
                    if !weak.is_empty() {
                        targeted = weak;
                    }
                }
                Err(fault) if fault.cancelled() => return Err(fault),
                Err(fault) => last = Some(fault),
            }
        }
        layout::fused(&candidates).ok_or_else(|| {
            last.unwrap_or_else(|| Fault::new("OCR_ENGINE_UNAVAILABLE", "No local OCR engine is available."))
        })
    }

    /// What Gemini reads on this picture of a page, as a reading among others.
    fn seen(&self, gemini: &Gemini, picture: &Path, page: u64) -> Result<Option<Value>, Fault> {
        (self.told)(&format!("Gemini relit la page {page}."));
        let seen = gemini.read(picture, &self.stop).map_err(|_| cancelled())?;
        Ok(seen.map(|seen| {
            let page = json!({
                "pageNumber": page,
                "text": seen.text,
                "confidence": seen.confidence,
                "extractionMethod": "gemini-vision",
                "engine": "gemini-vision",
                "blocks": [],
            });
            candidate(&page, "gemini-vision")
        }))
    }

    /// A picture, read as the server read it.
    pub fn picture(&self, chosen: &str, file: &Path) -> Result<Scanned, Fault> {
        let begun = Instant::now();
        let _turn = self.turn()?;
        let work = Work::new("image");
        let mut attempted = vec!["paddleocr".to_string()];
        let mut last = None;
        (self.told)("Lecture de l'image.");
        let read = match self.orchestrated(chosen, file, &work.0, &[], 1) {
            Ok(read) => Some(read),
            Err(fault) if fault.cancelled() => return Err(fault),
            Err(fault) => {
                last = Some(fault);
                None
            }
        };
        let raw = read.as_ref().and_then(|read| read["pages"].get(0).cloned());
        let mut selected = raw.map(|raw| {
            let engine = if truthy(&raw["engine"]) { text(&raw["engine"]) } else { "paddleocr".into() };
            candidate(&with(&raw, json!({ "engine": engine, "extractionMethod": engine })), &engine)
        });
        if weak(selected.as_ref())
            && let Some(gemini) = self.vision()
        {
            attempted.push("gemini-vision".into());
            let seen = self.seen(gemini, file, 1)?;
            selected = better(selected, seen);
        }
        let mut said = tidy(&selected.as_ref().map(|page| text(&page["text"])).unwrap_or_default());
        if !said.is_empty()
            && vision::mathematical(&said)
            && let Some(gemini) = &self.gemini
            && !gemini.key.trim().is_empty()
        {
            (self.told)("Les formules sont écrites en LaTeX.");
            said = gemini.latex(&said, &self.stop).map_err(|_| cancelled())?;
        }
        let pages: Vec<Value> = selected.iter().map(|page| with(page, json!({ "text": said }))).collect();
        let vision_pages = if selected.as_ref().is_some_and(|page| page["engine"] == "gemini-vision") {
            vec![1]
        } else {
            vec![]
        };
        let last = last.or_else(|| said.is_empty().then(nothing_read));
        let meta = summary(&pages, &attempted, elapsed(begun), 1.0, 1.0, false, &vision_pages, last.as_ref());
        Ok(Scanned { text: said, method: text(&meta["engine"]), pages, page_count: 1, meta })
    }

    /// A PDF whose text is missing or poor, read as the server read it: the weak pages by the OCR,
    /// the others as they were.
    pub fn pdf(&self, chosen: &str, file: &Path, native: &Native) -> Result<Scanned, Fault> {
        let begun = Instant::now();
        let number_of = |page: &Value| amount(&page["pageNumber"]).unwrap_or_default() as u64;
        let highest = native.pages.iter().map(number_of).max().unwrap_or(0) as usize;
        let total = native.count.max(highest).max(usize::from(!native.text.is_empty()));
        let native_page = |number: u64| native.pages.iter().find(|page| number_of(page) == number).cloned();
        let weak_pages: Vec<u64> =
            (1..=total as u64).filter(|number| weak(native_page(*number).as_ref())).collect();
        let fast = (self.setting)("QUICKNOTE_FAST_IMPORT").is_none_or(|fast| fast.to_lowercase() != "false");
        let most = match fast {
            true => {
                let given =
                    (self.setting)("QUICKNOTE_FAST_IMPORT_OCR_PAGES").filter(|given| !given.is_empty());
                given.and_then(|given| given.trim().parse::<f64>().ok()).unwrap_or(24.0).max(1.0) as usize
            }
            false => usize::MAX,
        };
        let chosen_pages: Vec<u64> = weak_pages.iter().copied().take(most).collect();
        let deferred = chosen_pages.len() < weak_pages.len();

        let _turn = self.turn()?;
        let work = Work::new("pages");
        let mut attempted: Vec<String> = Vec::new();
        if !native.pages.is_empty() {
            attempted.push("pdf-parse".into());
        }
        attempted.push("paddleocr".into());
        let mut last = None;
        let count = if chosen_pages.is_empty() { total.max(1) } else { chosen_pages.len() };
        (self.told)(&format!("Lecture des pages scannées ({count})."));
        let read = match self.orchestrated(chosen, file, &work.0, &chosen_pages, count) {
            Ok(read) => Some(read),
            Err(fault) if fault.cancelled() => return Err(fault),
            Err(fault) => {
                last = Some(fault);
                None
            }
        };
        let read = read.unwrap_or_else(|| json!({}));
        let raw = read["pages"].as_array().cloned().unwrap_or_default();
        let shaped = shaped_pages(
            &json!({ "pages": raw, "extractedText": read["text"], "extractionMethod": "paddleocr" }),
        );
        // Kept aside: the server dropped them with the pages, and never let Gemini read a page of
        // a PDF. A page the engine read nothing on has its picture all the same.
        let pictures: Vec<(u64, PathBuf)> = raw
            .iter()
            .filter_map(|page| {
                let picture = text(&page["imagePath"]);
                let number = amount(&page["pageNumber"]).filter(|number| *number > 0.0)? as u64;
                (!picture.is_empty()).then(|| (number, PathBuf::from(picture)))
            })
            .collect();
        let ocr: Vec<Value> = shaped
            .iter()
            .map(|page| {
                let given = raw.iter().find(|raw| amount(&raw["pageNumber"]) == amount(&page["pageNumber"]));
                let engine = given.map(|given| text(&given["engine"])).filter(|engine| !engine.is_empty());
                let engine = engine.unwrap_or_else(|| "paddleocr".into());
                let mut fields = json!({ "engine": engine, "extractionMethod": engine });
                if let Some(kind) = given.map(|given| &given["layoutType"]).filter(|kind| truthy(kind)) {
                    fields["layoutType"] = kind.clone();
                }
                candidate(&with(page, fields), &engine)
            })
            .collect();

        let read_count =
            if truthy(&read["pageCount"]) { amount(&read["pageCount"]).unwrap_or(0.0) } else { 0.0 };
        let mut chosen_ones = Vec::new();
        let mut vision_pages = Vec::new();
        let mut tries = 0;
        for number in 1..=(total as f64).max(read_count) as u64 {
            let by_ocr = ocr.iter().find(|page| number_of(page) == number).cloned();
            let mut selected = better(native_page(number), by_ocr);
            let picture = pictures.iter().find(|(page, _)| *page == number).map(|(_, picture)| picture);
            if weak(selected.as_ref())
                && let (Some(gemini), Some(picture)) = (self.vision(), picture)
                && tries < 20
            {
                attempted.push("gemini-vision".into());
                tries += 1;
                let seen = self.seen(gemini, picture, number)?;
                let chosen = better(selected, seen);
                if chosen.as_ref().is_some_and(|page| page["engine"] == "gemini-vision") {
                    vision_pages.push(number);
                }
                selected = chosen;
            }
            chosen_ones.extend(selected);
        }
        let pages: Vec<Value> = chosen_ones
            .into_iter()
            .filter(|page| {
                truthy(&page["text"]) || page["blocks"].as_array().is_some_and(|blocks| !blocks.is_empty())
            })
            .collect();
        let texts: Vec<String> =
            pages.iter().map(|page| text(&page["text"])).filter(|said| !said.is_empty()).collect();
        let joined = tidy(&texts.join("\n\n"));
        let said = if joined.is_empty() { native.text.clone() } else { joined };
        let page_count = (total as f64).max(if read_count != 0.0 { read_count } else { pages.len() as f64 });
        let ocr_pages = if chosen_pages.is_empty() { read_count } else { chosen_pages.len() as f64 };
        let truncated = truthy(&read["truncated"]) || deferred;
        let last = last.or_else(|| {
            let left = weak_pages.len() - chosen_pages.len();
            let message = format!("{left} page(s) OCR reportee(s) par l'import rapide.");
            deferred.then(|| Fault::new("FAST_IMPORT_OCR_DEFERRED", &message))
        });
        let last = last.or_else(|| said.is_empty().then(nothing_read));
        let meta = summary(
            &pages,
            &attempted,
            elapsed(begun),
            page_count,
            ocr_pages,
            truncated,
            &vision_pages,
            last.as_ref(),
        );
        Ok(Scanned {
            text: said,
            method: text(&meta["engine"]),
            pages,
            page_count: page_count as usize,
            meta,
        })
    }
}

fn nothing_read() -> Fault {
    Fault::new("OCR_NO_USABLE_TEXT", "Aucun texte exploitable détecté.")
}

/// What the server kept of how a document was read.
#[allow(clippy::too_many_arguments)]
fn elapsed(begun: Instant) -> u64 {
    begun.elapsed().as_millis() as u64
}

#[allow(clippy::too_many_arguments)]
pub(super) fn summary(
    pages: &[Value],
    attempted: &[String],
    duration_ms: u64,
    page_count: f64,
    ocr_pages: f64,
    truncated: bool,
    vision_pages: &[u64],
    last: Option<&Fault>,
) -> Value {
    let mut engines: Vec<String> = Vec::new();
    for page in pages {
        let engine = read_by(page);
        if !engine.is_empty() && !engines.contains(&engine) {
            engines.push(engine);
        }
    }
    let method = if engines.len() == 1 { engines[0].clone() } else { "hybrid".into() };
    let texts: Vec<String> =
        pages.iter().map(|page| text(&page["text"])).filter(|said| !said.is_empty()).collect();
    let quality = of_pages(&texts.join("\n\n"), pages, &method);
    let mut tried: Vec<String> = Vec::new();
    for engine in attempted {
        if !tried.contains(engine) {
            tried.push(engine.clone());
        }
    }
    let mut kinds: Vec<Value> = Vec::new();
    for page in pages {
        if truthy(&page["layoutType"]) && !kinds.contains(&page["layoutType"]) {
            kinds.push(page["layoutType"].clone());
        }
    }
    let structured: Vec<Value> = pages
        .iter()
        .filter(|page| truthy(&page["layoutType"]) && page["layoutType"] != "plain")
        .map(|page| page["pageNumber"].clone())
        .collect();
    json!({
        "confidence": quality["confidence"],
        "engine": match engines.len() { 0 => "none".to_string(), 1 => engines[0].clone(), _ => "hybrid".into() },
        "attemptedEngines": tried,
        "durationMs": duration_ms,
        "visionPages": vision_pages,
        "pageCount": number(page_count),
        "ocrPageCount": number(super::loose::round(ocr_pages).max(0.0)),
        "truncated": truncated,
        "lastError": last.map_or(Value::Null, |fault| json!({ "code": fault.code, "message": fault.message })),
        "layoutTypes": kinds,
        "structuredPages": structured,
    })
}

/// A folder of its own for an engine to draw its pages in, taken away after.
struct Work(PathBuf);

impl Work {
    fn new(kind: &str) -> Work {
        let mut tail = [0u8; 6];
        let _ = getrandom::fill(&mut tail);
        let tail: String = tail.iter().map(|byte| format!("{byte:02x}")).collect();
        let folder = std::env::temp_dir().join(format!("quicknote-ocr-{kind}-{tail}"));
        let _ = std::fs::create_dir_all(&folder);
        Work(folder)
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_read_well_wants_nothing_more() {
        let said = "La photosynthèse permet aux plantes de fabriquer leur matière organique à partir de la lumière, \
                    de l'eau et du dioxyde de carbone. Elle se déroule dans les chloroplastes des cellules.";
        let page = json!({ "pageNumber": 1, "text": said, "confidence": 0.9, "engine": "windows-ocr", "blocks": [] });
        assert!(!weak(Some(&page)));
        assert!(weak(None));
        let chosen = candidate(&page, "windows-ocr");
        assert_eq!(chosen["level"], "good");
        let short = json!({ "pageNumber": 1, "text": "-- 1 of 1 --", "engine": "pdf-parse", "blocks": [] });
        assert_eq!(better(Some(short), Some(page.clone())).unwrap()["engine"], "windows-ocr");
    }
}
