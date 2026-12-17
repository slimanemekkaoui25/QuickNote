//! Files brought in from the computer, checked and read here as the server did: pictures and PDFs
//! whose text is missing or poor by an OCR engine.

use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;

use jiff::Timestamp;
use regex::Regex;
use rusqlite::{Transaction, TransactionBehavior};
use serde_json::{Value, json};

use super::documents::{file_name, made_by_ai, unknown};
use super::loose::{cut, length, space, trim};
use super::quality::evaluate;
use super::scan::{CANCELLED, Native, Scanned, Scanner, candidate};
use super::shape::{LONGEST, filled, pages as shaped_pages, tidy};
use super::{Kept, Store, now, refused};
use crate::api::{Document, Trouble};
use crate::pdf::Reading;
use crate::zip::{Archive, Entry};

/// The largest file that is taken.
const MOST: u64 = 10 * 1024 * 1024;
/// The shortest text of a PDF that is not read again by the OCR.
const PDF_SHORTEST: usize = 80;
/// The most pages of a PDF read without the OCR.
const PDF_PAGES: usize = 80;

const ARCHIVE_ENTRIES: usize = 2_000;
const ARCHIVE_CONTENT: u64 = 64 * 1024 * 1024;
const ARCHIVE_ENTRY: u64 = 32 * 1024 * 1024;
const ARCHIVE_TEXT: u64 = 12 * 1024 * 1024;
const ARCHIVE_RATIO: f64 = 400.0;

const WORD: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
const SLIDES: &str = "application/vnd.openxmlformats-officedocument.presentationml.presentation";
const SHEET: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
const ODT: &str = "application/vnd.oasis.opendocument.text";
const ODS: &str = "application/vnd.oasis.opendocument.spreadsheet";
const ODP: &str = "application/vnd.oasis.opendocument.presentation";
const LEGACY: [&str; 3] = ["application/msword", "application/vnd.ms-powerpoint", "application/vnd.ms-excel"];

/// The largest picture read, by its side and by its pixels.
const SIDE: u64 = 20_000;
const PIXELS: u64 = 50_000_000;

/// The type of a file, from the end of its name.
fn mime(name: &str) -> &'static str {
    let end = name.rsplit_once('.').map(|(_, end)| end.to_lowercase()).unwrap_or_default();
    match end.as_str() {
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        "md" => "text/markdown",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "doc" => LEGACY[0],
        "docx" => WORD,
        "ppt" => LEGACY[1],
        "pptx" => SLIDES,
        "xls" => LEGACY[2],
        "xlsx" => SHEET,
        "odt" => ODT,
        "ods" => ODS,
        "odp" => ODP,
        _ => "application/octet-stream",
    }
}

/// The end of the name, dot included, as `path.extname` gives it.
fn extension(name: &str) -> String {
    match name.rfind('.') {
        Some(at) if at > 0 => name[at..].to_lowercase(),
        _ => String::new(),
    }
}

fn mismatch() -> Trouble {
    refused(
        "DOCUMENT_CONTENT_MISMATCH",
        "Le contenu du fichier ne correspond pas à son extension. Réexporte-le dans son format d'origine.",
    )
}

/// The file checked as the server checked it, then its bytes.
fn checked(file: &Path, mime: &str) -> Kept<Vec<u8>> {
    let too_large = || refused("DOCUMENT_TOO_LARGE", "Fichier trop volumineux. Limite: 10 MB.");
    let about = std::fs::symlink_metadata(file)
        .map_err(|_| refused("DOCUMENT_FILE_MISSING", "Le fichier importé est introuvable."))?;
    if !about.is_file() {
        return Err(refused("DOCUMENT_FILE_INVALID", "Le fichier importé n'est pas un fichier régulier."));
    }
    if about.len() > MOST {
        return Err(too_large());
    }
    if about.len() < 1 {
        return Err(refused("DOCUMENT_EMPTY", "Le fichier importé est vide."));
    }
    let mut bytes = Vec::new();
    let opened = std::fs::File::open(file)
        .map_err(|_| refused("DOCUMENT_FILE_MISSING", "Le fichier importé est introuvable."))?;
    opened
        .take(MOST + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| refused("DOCUMENT_FILE_INVALID", "Le fichier importé n'est pas un fichier régulier."))?;
    if bytes.len() as u64 > MOST {
        return Err(too_large());
    }
    if bytes.is_empty() {
        return Err(refused("DOCUMENT_EMPTY", "Le fichier importé est vide."));
    }
    let starts = |signature: &[u8]| bytes.starts_with(signature);
    let fine = match mime {
        "application/pdf" => {
            let tail = &bytes[bytes.len().saturating_sub(8192)..];
            starts(b"%PDF-") && tail.windows(5).any(|window| window == b"%%EOF")
        }
        "text/plain" | "text/markdown" => {
            if bytes.contains(&0) || std::str::from_utf8(&bytes).is_err() {
                return Err(refused(
                    "DOCUMENT_ENCODING_UNSUPPORTED",
                    "Ce fichier texte utilise un encodage non pris en charge. Enregistre-le en UTF-8 puis réessaie.",
                ));
            }
            true
        }
        WORD | SLIDES | SHEET | ODT | ODS | ODP => starts(b"PK\x03\x04"),
        _ if LEGACY.contains(&mime) => starts(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]),
        "image/png" | "image/jpeg" | "image/webp" => {
            let Some((width, height)) = dimensions(&bytes, mime).filter(|(w, h)| *w >= 1 && *h >= 1) else {
                return Err(mismatch());
            };
            if width > SIDE || height > SIDE || width * height > PIXELS {
                return Err(refused(
                    "DOCUMENT_IMAGE_TOO_LARGE",
                    "Cette image est trop grande à analyser. Réduis sa résolution puis réessaie.",
                ));
            }
            true
        }
        _ => return Err(refused("UNSUPPORTED_DOCUMENT_TYPE", "Type de fichier non supporté.")),
    };
    if !fine {
        return Err(mismatch());
    }
    Ok(bytes)
}

/// The width and height a picture says it has, as the server read them.
fn dimensions(bytes: &[u8], mime: &str) -> Option<(u64, u64)> {
    let at = |from: usize, long: usize| bytes.get(from..from + long);
    let big = |from: usize, long: usize| {
        at(from, long).map(|part| part.iter().fold(0u64, |n, b| n << 8 | u64::from(*b)))
    };
    let little = |from: usize, long: usize| {
        at(from, long).map(|part| part.iter().rev().fold(0u64, |n, b| n << 8 | u64::from(*b)))
    };
    match mime {
        "image/png" => {
            if !bytes.starts_with(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]) || bytes.len() < 24 {
                return None;
            }
            (at(12, 4)? == b"IHDR").then_some((big(16, 4)?, big(20, 4)?))
        }
        "image/jpeg" => {
            if !bytes.starts_with(&[0xff, 0xd8, 0xff]) {
                return None;
            }
            let frames = [0xc0, 0xc1, 0xc2, 0xc3, 0xc5, 0xc6, 0xc7, 0xc9, 0xca, 0xcb, 0xcd, 0xce, 0xcf];
            let mut offset = 2;
            while offset + 4 <= bytes.len() {
                if bytes[offset] != 0xff {
                    offset += 1;
                    continue;
                }
                while offset < bytes.len() && bytes[offset] == 0xff {
                    offset += 1;
                }
                if offset >= bytes.len() {
                    break;
                }
                let marker = bytes[offset];
                offset += 1;
                if marker == 0xd8 || marker == 0xd9 || (0xd0..=0xd7).contains(&marker) {
                    continue;
                }
                if marker == 0xda || offset + 2 > bytes.len() {
                    break;
                }
                let long = big(offset, 2)? as usize;
                if long < 2 || offset + long > bytes.len() {
                    return None;
                }
                if frames.contains(&marker) {
                    if long < 7 {
                        return None;
                    }
                    return Some((big(offset + 5, 2)?, big(offset + 3, 2)?));
                }
                offset += long;
            }
            None
        }
        _ => {
            if bytes.len() < 30 || at(0, 4)? != b"RIFF" || at(8, 4)? != b"WEBP" {
                return None;
            }
            if little(4, 4)? + 8 > bytes.len() as u64 {
                return None;
            }
            match at(12, 4)? {
                b"VP8X" => Some((little(24, 3)? + 1, little(27, 3)? + 1)),
                b"VP8L" if bytes.len() >= 25 && bytes[20] == 0x2f => {
                    let (b1, b2, b3, b4) = (
                        u64::from(bytes[21]),
                        u64::from(bytes[22]),
                        u64::from(bytes[23]),
                        u64::from(bytes[24]),
                    );
                    Some((1 + b1 + ((b2 & 0x3f) << 8), 1 + (b2 >> 6) + (b3 << 2) + ((b4 & 0x0f) << 10)))
                }
                b"VP8 " => {
                    let frame = bytes[20..].windows(3).position(|three| three == [0x9d, 0x01, 0x2a])? + 20;
                    if frame + 7 > bytes.len() {
                        return None;
                    }
                    Some((little(frame + 3, 2)? & 0x3fff, little(frame + 5, 2)? & 0x3fff))
                }
                _ => None,
            }
        }
    }
}

/// What was read in a file, as the server gave it to the document.
struct Read_ {
    text: String,
    method: String,
    pages: Vec<Value>,
    /// Whether the server cut the text in passages before it had pages: once read again.
    paged_later: bool,
    page_count: usize,
    meta: Value,
}

impl Read_ {
    /// A text without pages: one, as the server wrote it once it had read the document again.
    fn plain(text: String, method: &'static str) -> Read_ {
        let said = tidy(&text);
        let pages = match said.is_empty() {
            true => Vec::new(),
            false => vec![json!({
                "pageNumber": 1,
                "text": said,
                "textLength": length(&said),
                "confidence": null,
                "extractionMethod": method,
                "blocks": [],
            })],
        };
        Read_ { text, method: method.into(), pages, paged_later: true, page_count: 0, meta: Value::Null }
    }

    fn scanned(scanned: Scanned) -> Read_ {
        let Scanned { text, method, pages, page_count, meta } = scanned;
        Read_ { text, method, pages, paged_later: false, page_count, meta }
    }
}

impl Store {
    /// Brings this file in as the server did. `pdf` reads the pages of a PDF, nothing when it could
    /// not; `scanner` what it cannot read.
    pub fn import(
        &self,
        file: &Path,
        pdf: &dyn Fn(&[u8]) -> Option<Reading>,
        scanner: &Scanner<'_>,
    ) -> Kept<Document> {
        let given = file.file_name().unwrap_or_default().to_string_lossy();
        let name = file_name(&given);
        let end = extension(&name);
        let allowed = [
            ".pdf", ".txt", ".md", ".png", ".jpg", ".jpeg", ".webp", ".doc", ".docx", ".ppt", ".pptx",
            ".xls", ".xlsx", ".odt", ".ods", ".odp",
        ];
        if !allowed.contains(&end.as_str()) {
            return Err(refused(
                "UNSUPPORTED_DOCUMENT_TYPE",
                "Type de fichier non supporté. Formats acceptés: PDF, TXT, Markdown, images et documents Office courants.",
            ));
        }
        let mime = mime(&name);
        let begun = std::time::Instant::now();
        let bytes = checked(file, mime)?;
        let read = self.read_file(file, mime, &bytes, pdf, scanner, begun)?;

        let at = Timestamp::now().as_millisecond();
        let mut tail = [0; 4];
        let _ = getrandom::fill(&mut tail);
        let id = format!("doc-{at}-{:08x}", u32::from_be_bytes(tail));
        let stored = format!("{id}{end}");
        let mut document = json!({
            "id": id,
            "name": name,
            "mime": mime,
            "size": bytes.len(),
            "storedName": stored,
            "extractedText": read.text,
            "extractionMethod": read.method,
            "pages": if read.paged_later { Vec::new() } else { read.pages.clone() },
            "pageCount": read.page_count,
            "ocrMeta": read.meta,
            "textLength": length(&read.text),
            "uploadedAt": now(),
            "source": "manual",
            "sourceId": null,
            "sourceUrl": null,
            "subject": null,
            "origin": null,
            "syncedAt": null,
            "tags": [],
            "folderId": null,
            "generatedByAi": false,
            "generatedFrom": [],
            "artifactType": null,
        });
        if read.paged_later {
            document = filled(document);
            document["pages"] = json!(read.pages);
        }
        let path = self.uploads.join(&stored);
        // The file and its document together, or neither.
        let all = Transaction::new_unchecked(&self.database, TransactionBehavior::Immediate)?;
        let unwritten = |error: std::io::Error| refused("DOCUMENT_WRITE_FAILED", &error.to_string());
        let written = std::fs::create_dir_all(&self.uploads)
            .and_then(|()| std::fs::write(&path, &bytes))
            .map_err(unwritten)
            .and_then(|()| self.hold(document))
            .and_then(|()| {
                self.found_to_correct(
                    &id,
                    super::scan::threshold((scanner.setting)("QUICKNOTE_OCR_CORRECTION_THRESHOLD")),
                )
            })
            .and_then(|()| all.commit().map_err(Trouble::from));
        if let Err(trouble) = written {
            let _ = std::fs::remove_file(&path);
            return Err(trouble);
        }
        self.brief(&id)
    }

    /// Reads a file of this kind as the server's reader did.
    fn read_file(
        &self,
        file: &Path,
        mime: &str,
        bytes: &[u8],
        pdf: &dyn Fn(&[u8]) -> Option<Reading>,
        scanner: &Scanner<'_>,
        begun: std::time::Instant,
    ) -> Kept<Read_> {
        let cancelled = |fault: super::scan::Fault| match fault.cancelled() {
            true => refused(CANCELLED, "La lecture a été annulée."),
            false => refused(&fault.code, &fault.message),
        };
        let chosen = self.ocr_engine()?;
        Ok(match mime {
            "text/plain" | "text/markdown" => {
                let text = String::from_utf8_lossy(bytes);
                Read_::plain(cut(trim(&text), LONGEST).into(), "text")
            }
            _ if mime.starts_with("image/") => {
                Read_::scanned(scanner.picture(&chosen, file).map_err(cancelled)?)
            }
            "application/pdf" => match from_pdf(bytes, pdf, begun) {
                Pdf::Read(read) => read,
                Pdf::Scan(native) => Read_::scanned(scanner.pdf(&chosen, file, &native).map_err(cancelled)?),
            },
            WORD | SLIDES | SHEET => Read_::plain(office(file, mime)?, "openxml"),
            ODT | ODS | ODP => Read_::plain(open_document(file, mime)?, "odf"),
            _ => Read_::plain(String::new(), "none"),
        })
    }

    /// Reads a document again from its file, as the server did when asked to: what is read is kept
    /// only when it is not worse than what was. Its places to correct are then found again.
    pub fn reextract(
        &self,
        id: &str,
        pdf: &dyn Fn(&[u8]) -> Option<Reading>,
        scanner: &Scanner<'_>,
    ) -> Kept<Reread> {
        let found = self.document(id)?;
        if made_by_ai(&found) || marker(&found["artifactType"]) == "manual-course" {
            return Err(refused(
                "OCR_NOT_APPLICABLE",
                "La relance OCR ne s'applique pas aux cours créés dans QuickNote.",
            ));
        }
        let mime = resolved_mime(&super::loose::text(&found["name"]), &super::loose::text(&found["mime"]));
        let path = self.file(&super::loose::text(&found["storedName"])).ok_or_else(unknown)?;
        let missing = |_| refused("DOCUMENT_FILE_MISSING", "Le fichier importé est introuvable.");
        let bytes = std::fs::read(&path).map_err(missing)?;
        let read = self.read_file(&path, &mime, &bytes, pdf, scanner, std::time::Instant::now())?;

        // Written only if nobody changed the document meanwhile.
        let all = Transaction::new_unchecked(&self.database, TransactionBehavior::Immediate)?;
        let previous = self.document(id)?;
        if previous["contentVersion"] != found["contentVersion"]
            || previous["extractedText"] != found["extractedText"]
        {
            drop(all);
            return Ok(Reread { document: self.brief(id)?, preserved: true });
        }
        let mut candidate = previous.clone();
        candidate["mime"] = json!(mime);
        candidate["extractedText"] = json!(read.text);
        candidate["extractionMethod"] = json!(read.method);
        candidate["pages"] = json!(if read.paged_later { Vec::new() } else { read.pages.clone() });
        candidate["pageCount"] = json!(read.page_count);
        candidate["ocrMeta"] = read.meta.clone();
        candidate["textLength"] = json!(length(&read.text));
        candidate["extractionStatus"] = json!("processing");
        candidate["ocrQuality"] = Value::Null;
        candidate["chunks"] = json!([]);
        let mut candidate = filled(candidate);
        if read.paged_later {
            candidate["pages"] = json!(read.pages);
        }
        let level = |document: &Value| super::loose::text(&document["ocrQuality"]["level"]);
        let score =
            |document: &Value| super::loose::amount(&document["ocrQuality"]["score"]).unwrap_or_default();
        let had = !super::loose::text(&previous["extractedText"]).is_empty();
        let usable = !super::loose::text(&candidate["extractedText"]).is_empty()
            && !["failed", "weak"].contains(&level(&candidate).as_str());
        if !usable {
            return Err(refused(
                "OCR_NO_USABLE_TEXT",
                if had {
                    "La nouvelle extraction OCR ne contient aucun texte suffisamment fiable. Le texte précédent a été conservé."
                } else {
                    "Aucun texte suffisamment fiable n'a été détecté. Le document n'a pas été modifié."
                },
            ));
        }
        if had && score(&candidate) + 2.0 < score(&previous) {
            drop(all);
            return Ok(Reread { document: self.brief(id)?, preserved: true });
        }
        self.hold(candidate)?;
        all.commit()?;
        Ok(Reread { document: self.brief(id)?, preserved: false })
    }

    /// The places to correct of a document found again, as the server did for each one when it
    /// started.
    pub fn find_to_correct(&self, id: &str, threshold: f64) -> Kept<()> {
        self.writing(|| self.found_to_correct(id, threshold))
    }

    /// After a document was read again: its places to correct found again, and what the student
    /// corrected written again in it, as the server did.
    pub fn reread_corrections(&self, id: &str, threshold: f64) -> Kept<()> {
        self.writing(|| self.found_to_correct(id, threshold))?;
        self.restore_corrections(id)?;
        Ok(())
    }
}

/// What reading a document again came to: kept as it was, or read anew.
pub struct Reread {
    pub document: Document,
    pub preserved: bool,
}

/// The type of a stored document: the one it was given, unless its name says better.
pub(in crate::store) fn resolved_mime(name: &str, given: &str) -> String {
    let cleaned = given.split(';').next().unwrap_or_default().trim().to_lowercase();
    let detected = mime(name);
    let generic = [
        "",
        "application/octet-stream",
        "binary/octet-stream",
        "application/force-download",
        "application/download",
        "application/x-download",
        "application/unknown",
    ];
    let pdf_named = extension(name) == ".pdf" && cleaned != "application/pdf";
    let prefer = generic.contains(&cleaned.as_str()) || (detected != "application/octet-stream" && pdf_named);
    if prefer || cleaned.is_empty() { detected.to_string() } else { cleaned }
}

fn marker(value: &Value) -> String {
    let said = super::plain(&super::loose::text(value));
    trim(&said.split_whitespace().collect::<Vec<_>>().join(" ")).to_string()
}

/// What PDFium read in a PDF: all of it, or what the OCR is to complete.
enum Pdf {
    Read(Read_),
    Scan(Native),
}

/// The text of a PDF read by PDFium, laid out as the server's reader did, or what the OCR is to
/// complete when a page wants it.
fn from_pdf(bytes: &[u8], pdf: &dyn Fn(&[u8]) -> Option<Reading>, begun: std::time::Instant) -> Pdf {
    let Some(Reading::Pages(read)) = pdf(bytes) else {
        return Pdf::Scan(Native { text: String::new(), pages: Vec::new(), count: 0 });
    };
    let count = read.len();
    // Each page followed by its number, as the reader of the server wrote them.
    let laid: Vec<String> = read
        .iter()
        .enumerate()
        .map(|(at, said)| {
            let said = said.replace("\r\n", "\n").replace('\r', "\n").replace(['\u{2}', '\u{fffe}'], "-");
            format!("{said}\n\n-- {} of {count} --\n\n", at + 1)
        })
        .collect();
    let text: String = cut(trim(&laid.concat()), LONGEST).into();
    let scan = || Pdf::Scan(native(&laid, count, &text));
    if count == 0 || count > PDF_PAGES || length(&text) < PDF_SHORTEST {
        return scan();
    }
    let mut pages = Vec::new();
    for (at, said) in laid.iter().enumerate() {
        // A single page is the whole text.
        let said = if count == 1 { tidy(&text) } else { tidy(said) };
        let quality = evaluate(&said, 0.0);
        let level = quality["level"].as_str().unwrap_or_default();
        let score = quality["score"].as_f64().unwrap_or_default();
        if matches!(level, "failed" | "weak") || score < 38.0 {
            return scan();
        }
        let mut warnings: Vec<Value> = Vec::new();
        for warning in quality["warnings"].as_array().into_iter().flatten() {
            if !warnings.contains(warning) {
                warnings.push(warning.clone());
            }
        }
        pages.push(json!({
            "pageNumber": at + 1,
            "text": said,
            "textLength": length(&said),
            // Read twice by the server, null became zero.
            "confidence": 0,
            "layoutConfidence": null,
            "extractionMethod": "pdf-parse",
            "engine": "pdf-parse",
            "blocks": [],
            "score": quality["score"],
            "level": level,
            "warnings": warnings,
        }));
    }
    let meta = json!({
        "confidence": 0,
        "engine": "pdf-parse",
        "attemptedEngines": ["pdf-parse"],
        "durationMs": begun.elapsed().as_millis() as u64,
        "visionPages": [],
        "pageCount": count,
        "ocrPageCount": 0,
        "truncated": false,
        "lastError": null,
        "layoutTypes": ["plain"],
        "structuredPages": [],
    });
    Pdf::Read(Read_ { text, method: "pdf-parse".into(), pages, paged_later: false, page_count: count, meta })
}

/// The pages of a PDF as the server's reader gave them one by one, up to its limit, judged: a single
/// page is the whole text.
fn native(laid: &[String], count: usize, text: &str) -> Native {
    let mut raw = Vec::new();
    if count > 1 {
        for (at, said) in laid.iter().take(PDF_PAGES).enumerate() {
            let said = tidy(said);
            if !said.is_empty() {
                raw.push(json!({
                    "pageNumber": at + 1,
                    "text": said,
                    "textLength": length(&said),
                    "confidence": null,
                    "extractionMethod": "pdf-parse",
                    "blocks": [],
                }));
            }
        }
    }
    let shaped =
        shaped_pages(&json!({ "pages": raw, "extractedText": text, "extractionMethod": "pdf-parse" }));
    let pages = shaped
        .iter()
        .map(|page| {
            let mut page = page.clone();
            page["engine"] = json!("pdf-parse");
            page["extractionMethod"] = json!("pdf-parse");
            candidate(&page, "pdf-parse")
        })
        .collect();
    Native { text: text.to_string(), pages, count }
}

/// What the server answered when an archive broke one of its rules.
fn archive_fault(code: &str, text: &str) -> Trouble {
    refused(code, text)
}

/// The archive of an Office or OpenDocument file, opened under the server's rules.
struct Opened {
    archive: Archive,
}

impl Opened {
    fn open(file: &Path, required: &[&str], declared: Option<&str>) -> Kept<Opened> {
        let invalid = || {
            archive_fault(
                "DOCUMENT_ARCHIVE_INVALID",
                "Le document Office est endommagé ou protégé par un mot de passe.",
            )
        };
        let archive = Archive::open(file, ARCHIVE_ENTRIES).map_err(|fault| match fault.code {
            "ZIP_TOO_MANY_ENTRIES" => archive_fault(
                "DOCUMENT_ARCHIVE_LIMIT_EXCEEDED",
                "Ce document Office contient trop d'éléments pour être analysé en sécurité.",
            ),
            _ => invalid(),
        })?;
        let mut total = 0u64;
        for entry in &archive.entries {
            let name = entry.name.replace('\\', "/");
            let drive = name.as_bytes().get(1) == Some(&b':') && name.as_bytes()[0].is_ascii_alphabetic();
            if name.is_empty()
                || name.contains('\0')
                || name.starts_with('/')
                || drive
                || name.split('/').any(|part| part == "..")
            {
                return Err(archive_fault(
                    "DOCUMENT_ARCHIVE_UNSAFE_PATH",
                    "Le document contient un chemin de fichier non sûr.",
                ));
            }
            if entry.unix.is_some_and(|rights| rights & 0o170000 == 0o120000) {
                return Err(archive_fault(
                    "DOCUMENT_ARCHIVE_UNSAFE_PATH",
                    "Le document contient un lien symbolique non autorisé.",
                ));
            }
            if entry.directory() {
                continue;
            }
            total += entry.size;
            let ratio = entry.size as f64 / entry.packed.max(1) as f64;
            if entry.size > ARCHIVE_ENTRY
                || total > ARCHIVE_CONTENT
                || (entry.size > 1024 * 1024 && ratio > ARCHIVE_RATIO)
            {
                return Err(archive_fault(
                    "DOCUMENT_ARCHIVE_LIMIT_EXCEEDED",
                    "Ce document Office est trop complexe ou compressé pour être analysé en sécurité.",
                ));
            }
        }
        let opened = Opened { archive };
        if required.iter().any(|name| opened.entry(name).is_none()) {
            return Err(archive_fault(
                "DOCUMENT_ARCHIVE_INVALID",
                "Le contenu du document Office ne correspond pas à son extension.",
            ));
        }
        if let Some(declared) = declared
            && trim(&opened.text_within("mimetype", 256)?) != declared
        {
            return Err(archive_fault(
                "DOCUMENT_ARCHIVE_INVALID",
                "Le contenu du document OpenDocument ne correspond pas à son extension.",
            ));
        }
        Ok(opened)
    }

    /// The file of that name, as JSZip finds it: the last one listed under it.
    fn entry(&self, name: &str) -> Option<&Entry> {
        self.archive.entries.iter().rev().find(|entry| entry.name == name && !entry.directory())
    }

    /// The names listed, in their order, each once.
    fn names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = Vec::new();
        for entry in &self.archive.entries {
            if !names.contains(&entry.name.as_str()) {
                names.push(&entry.name);
            }
        }
        names
    }

    fn text(&self, name: &str) -> Kept<String> {
        self.text_within(name, ARCHIVE_TEXT)
    }

    fn text_within(&self, name: &str, most: u64) -> Kept<String> {
        let Some(entry) = self.entry(name) else { return Ok(String::new()) };
        if entry.size > most {
            return Err(archive_fault(
                "DOCUMENT_ARCHIVE_LIMIT_EXCEEDED",
                "Une section du document Office dépasse la limite d'analyse.",
            ));
        }
        let damaged = || archive_fault("DOCUMENT_ARCHIVE_INVALID", "Le document Office est endommagé.");
        let mut bytes = Vec::new();
        let mut reader = self.archive.read(entry).map_err(|_| damaged())?;
        reader.read_to_end(&mut bytes).map_err(|_| damaged())?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

/// When the reading broke something else than the rules of the archive.
struct Undecodable;

/// What JavaScript's `\s+` → `" "` and `trim()` leave.
fn squeezed(text: &str) -> String {
    text.split(space).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ")
}

/// The entities of XML written out, in the server's order: `&amp;lt;` becomes `<`.
fn decoded(text: &str) -> Result<String, Undecodable> {
    static CDATA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<!\[CDATA\[(.*?)\]\]>").unwrap());
    static HEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)&#x([0-9a-f]+);").unwrap());
    static DECIMAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&#(\d+);").unwrap());
    let mut text = CDATA.replace_all(text, "$1").into_owned();
    for (entity, written) in
        [("&nbsp;", " "), ("&amp;", "&"), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'")]
    {
        text = text.replace(entity, written);
    }
    let point = |digits: &str, radix: u32| -> Result<char, Undecodable> {
        let code = u32::from_str_radix(digits, radix).map_err(|_| Undecodable)?;
        if code > 0x10FFFF {
            return Err(Undecodable);
        }
        // JavaScript keeps half a pair, which the database writes as this.
        Ok(char::from_u32(code).unwrap_or('\u{fffd}'))
    };
    for (pattern, radix) in [(&*HEX, 16), (&*DECIMAL, 10)] {
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        for found in pattern.captures_iter(&text) {
            let whole = found.get(0).unwrap();
            out.push_str(&text[last..whole.start()]);
            out.push(point(&found[1], radix)?);
            last = whole.end();
        }
        out.push_str(&text[last..]);
        text = out;
    }
    Ok(text)
}

/// The parts, each decoded and on one line, one under the other.
fn compact(parts: &[String]) -> Result<String, Undecodable> {
    let mut lines = Vec::new();
    for part in parts {
        let line = squeezed(&decoded(part)?);
        if !line.is_empty() {
            lines.push(line);
        }
    }
    Ok(cut(trim(&lines.join("\n")), LONGEST).into())
}

/// What is inside each element of that name.
fn nodes(xml: &str, tag: &str) -> Vec<String> {
    let pattern = format!(r"(?is)<{tag}(?:\s[^>]*)?>(.*?)</{tag}>", tag = regex::escape(tag));
    let pattern = Regex::new(&pattern).expect("a tag");
    pattern.captures_iter(xml).map(|found| found[1].to_string()).collect()
}

/// The number in a name, to sort slides and sheets.
fn numbered(name: &str, pattern: &Regex) -> f64 {
    pattern.captures(name).and_then(|found| found[1].parse().ok()).unwrap_or_default()
}

/// The text of a Word, PowerPoint or Excel file.
fn office(file: &Path, mime: &str) -> Kept<String> {
    let required = match mime {
        WORD => ["[Content_Types].xml", "word/document.xml"],
        SLIDES => ["[Content_Types].xml", "ppt/presentation.xml"],
        _ => ["[Content_Types].xml", "xl/workbook.xml"],
    };
    let failed = || {
        refused(
            "DOCUMENT_EXTRACTION_FAILED",
            "Le document Office n'a pas pu être lu. Réexporte-le puis réessaie.",
        )
    };
    let opened = Opened::open(file, &required, None)?;
    let read = match mime {
        WORD => word(&opened)?,
        SLIDES => slides(&opened)?,
        _ => sheets(&opened)?,
    };
    read.map_err(|Undecodable| failed())
}

fn word(opened: &Opened) -> Kept<Result<String, Undecodable>> {
    static PARTS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^word/(?:document|header\d+|footer\d+|footnotes|endnotes|comments)\.xml$").unwrap()
    });
    let mut names: Vec<&str> = opened.names().into_iter().filter(|name| PARTS.is_match(name)).collect();
    names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    let mut parts = Vec::new();
    for name in names {
        parts.extend(nodes(&opened.text(name)?, "w:t"));
    }
    Ok(compact(&parts))
}

fn slides(opened: &Opened) -> Kept<Result<String, Undecodable>> {
    static SLIDE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^ppt/slides/slide\d+\.xml$").unwrap());
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)slide(\d+)\.xml").unwrap());
    let mut names: Vec<&str> = opened.names().into_iter().filter(|name| SLIDE.is_match(name)).collect();
    names.sort_by(|a, b| numbered(a, &NUMBER).total_cmp(&numbered(b, &NUMBER)));
    let mut parts = Vec::new();
    for name in names {
        parts.extend(nodes(&opened.text(name)?, "a:t"));
    }
    Ok(compact(&parts))
}

fn sheets(opened: &Opened) -> Kept<Result<String, Undecodable>> {
    static SHEET: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^xl/worksheets/sheet\d+\.xml$").unwrap());
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)sheet(\d+)\.xml").unwrap());
    static ROW: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<row(?:\s[^>]*)?>(.*?)</row>").unwrap());
    static CELL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<c([^>]*)>(.*?)</c>").unwrap());
    static SHARED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?-u:\b)t=["']s["']"#).unwrap());
    let mut shared = Vec::new();
    for item in nodes(&opened.text("xl/sharedStrings.xml")?, "si") {
        match compact(&nodes(&item, "t")) {
            Ok(said) => shared.push(said),
            Err(undecodable) => return Ok(Err(undecodable)),
        }
    }
    let mut names: Vec<&str> = opened.names().into_iter().filter(|name| SHEET.is_match(name)).collect();
    names.sort_by(|a, b| numbered(a, &NUMBER).total_cmp(&numbered(b, &NUMBER)));
    let mut rows = Vec::new();
    for name in names {
        let xml = opened.text(name)?;
        for row in ROW.captures_iter(&xml) {
            let mut cells = Vec::new();
            for cell in CELL.captures_iter(&row[1]) {
                let (attributes, body) = (&cell[1], &cell[2]);
                let inline = nodes(body, "t").join(" ");
                let raw = nodes(body, "v").into_iter().next().unwrap_or_default();
                let value = if SHARED.is_match(attributes) {
                    index(&raw).and_then(|at| shared.get(at)).cloned().unwrap_or_default()
                } else if inline.is_empty() {
                    raw
                } else {
                    inline
                };
                if !trim(&value).is_empty() {
                    cells.push(value);
                }
            }
            if !cells.is_empty() {
                rows.push(cells.join(" | "));
            }
        }
    }
    Ok(compact(&rows))
}

/// The place JavaScript's `Number(value)` points to in a list, if it points to one.
fn index(value: &str) -> Option<usize> {
    let value = trim(value);
    if value.is_empty() {
        return Some(0);
    }
    let lower = value.to_ascii_lowercase();
    let found = if let Some(hex) = lower.strip_prefix("0x") {
        u64::from_str_radix(hex, 16).ok().map(|at| at as f64)
    } else if value.bytes().all(|c| c.is_ascii_digit() || b"+-.eE".contains(&c)) {
        value.parse::<f64>().ok()
    } else {
        None
    };
    found.filter(|at| at.fract() == 0.0 && *at >= 0.0 && *at < usize::MAX as f64).map(|at| at as usize)
}

/// The text of an OpenDocument file.
fn open_document(file: &Path, mime: &str) -> Kept<String> {
    static PARAGRAPH: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?is)<(?:text:h|text:p)(?:\s[^>]*)?>(.*?)</(?:text:h|text:p)>").unwrap()
    });
    static CELL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<table:table-cell(?:\s[^>]*)?>(.*?)</table:table-cell>").unwrap());
    static FRAME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<draw:frame(?:\s[^>]*)?>(.*?)</draw:frame>").unwrap());
    let opened = Opened::open(file, &["mimetype", "content.xml"], Some(mime))?;
    let xml = opened.text("content.xml")?;
    if xml.is_empty() {
        return Ok(String::new());
    }
    let within = |text: &str| nodes(text, "text:p");
    let parts: Vec<String> = match mime {
        ODT => PARAGRAPH.captures_iter(&xml).map(|found| found[1].to_string()).collect(),
        ODS => CELL
            .captures_iter(&xml)
            .map(|found| within(&found[1]))
            .filter(|texts| !texts.is_empty())
            .map(|texts| texts.join(" | "))
            .collect(),
        _ => FRAME.captures_iter(&xml).flat_map(|found| within(&found[1])).collect(),
    };
    // A text the server could not decode was left empty.
    Ok(compact(&parts).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entities_are_written_out_as_the_server_did() {
        let said = decoded("<![CDATA[a &amp;lt; b]]> &amp;lt;i&amp;gt; &#x41;&#66;&nbsp;x").ok().unwrap();
        assert_eq!(said, "a < b <i> AB x");
        assert!(decoded("&#x110000;").is_err());
        assert_eq!(
            compact(&["  un \n deux ".into(), " ".into(), "trois".into()]).ok().unwrap(),
            "un deux\ntrois"
        );
    }

    #[test]
    fn a_cell_points_where_javascript_would() {
        assert_eq!(index(""), Some(0));
        assert_eq!(index(" 3 "), Some(3));
        assert_eq!(index("1.5"), None);
        assert_eq!(index("0x2"), Some(2));
        assert_eq!(index("abc"), None);
    }

    #[test]
    fn a_name_is_typed_by_its_end() {
        assert_eq!(mime("Cours.PDF"), "application/pdf");
        assert_eq!(extension("notes.Md"), ".md");
        assert_eq!(extension(".md"), "");
        assert_eq!(mime("photo.jpeg"), "image/jpeg");
    }
}
