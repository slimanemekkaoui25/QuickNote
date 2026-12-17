//! Files brought in here: every kind the app reads is kept with its text, the others refused.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{Profile, pdf};
use cpui::Waker;
use quicknote_native::api::{Ask, Desk, Event};
use quicknote_native::doubt::Verdict;
use quicknote_native::reading::{Stage, Work};
use quicknote_native::server::Place;
use quicknote_native::zip::{self, Source};
use rusqlite::Connection;
use serde_json::{Value, json};

/// An Office or OpenDocument file made of these parts.
fn archive(folder: &Path, name: &str, parts: &[(&str, &str)]) -> PathBuf {
    let path = folder.join(name);
    let entries: Vec<(&str, Source<'_>)> =
        parts.iter().map(|(name, said)| (*name, Source::Bytes(said.as_bytes()))).collect();
    zip::write(&path, &entries).unwrap();
    path
}

fn file(folder: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = folder.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

const TYPES: &str = "<?xml version=\"1.0\"?><Types/>";

/// Files the app reads, each a little out of the ordinary.
fn readable(folder: &Path) -> Vec<PathBuf> {
    let word = r#"<w:document><w:body><w:p><w:r><w:t>La R&#233;volution &amp;lt;1789&amp;gt;</w:t></w:r>
        <w:r><w:t xml:space="preserve">  prise   de la&nbsp;Bastille </w:t></w:r></w:p>
        <w:p><w:r><w:t><![CDATA[Les « droits » de l'homme]]></w:t></w:r></w:p></w:body></w:document>"#;
    let slide = |said: &str| format!("<p:sld><a:p><a:r><a:t>{said}</a:t></a:r></a:p></p:sld>");
    let (two, ten) = (slide("Deuxième diapositive"), slide("Dixième diapositive"));
    let shared = r#"<sst><si><t>Matière</t></si><si><r><t>Note</t></r><r><t xml:space="preserve"> finale</t></r></si></sst>"#;
    let first = r#"<worksheet><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row>
        <row r="2"><c r="A2" t="inlineStr"><is><t>Histoire &amp;amp; géographie</t></is></c><c r="B2"><v>14.5</v></c></row>
        <row r="3"><c r="A3"/><c r="B3" t="s"><v>7</v></c></row></sheetData></worksheet>"#;
    let second = r#"<worksheet><sheetData><row><c><v>Feuille deux</v></c></row></sheetData></worksheet>"#;
    let text = r#"<office:document-content><office:body><office:text>
        <text:h text:outline-level="1">Le cycle de l'eau</text:h>
        <text:p text:style-name="P1">L'eau <text:span text:style-name="T1">s'évapore</text:span> puis retombe.</text:p>
        </office:text></office:body></office:document-content>"#;
    let cells = r#"<office:document-content><table:table><table:table-row>
        <table:table-cell office:value-type="string"><text:p>Date</text:p></table:table-cell>
        <table:table-cell/><table:table-cell><text:p>1515</text:p><text:p>Marignan</text:p></table:table-cell>
        </table:table-row></table:table></office:document-content>"#;
    let frames = r#"<office:document-content><draw:page><draw:frame><draw:text-box>
        <text:p>Titre de l'exposé</text:p><text:p>Sous-titre</text:p></draw:text-box></draw:frame>
        <draw:frame><draw:text-box><text:p>Plan &amp; idées</text:p></draw:text-box></draw:frame></draw:page>
        </office:document-content>"#;
    let unreadable =
        r#"<office:document-content><text:p>Signe &#x110000; perdu</text:p></office:document-content>"#;
    let markdown = "# Les fractions   \n\nUne fraction est le quotient de deux entiers.\n\n\n\n\n## Exercice\n\
        Calculer 3/4 + 1/2 puis simplifier.\n";
    vec![
        file(folder, "Révision des fractions.md", markdown.as_bytes()),
        file(
            folder,
            "notes.txt",
            "\u{feff}  Notes du cours de SVT \t\nLa photosynthèse produit du dioxygène.\r\n".as_bytes(),
        ),
        archive(
            folder,
            "Cours.docx",
            &[
                ("[Content_Types].xml", TYPES),
                ("word/footer1.xml", "<w:ftr><w:p><w:r><w:t>Page de pied</w:t></w:r></w:p></w:ftr>"),
                ("word/document.xml", word),
                ("word/header1.xml", "<w:hdr><w:p><w:r><w:t>En-tête</w:t></w:r></w:p></w:hdr>"),
            ],
        ),
        archive(
            folder,
            "Diapos.pptx",
            &[
                ("[Content_Types].xml", TYPES),
                ("ppt/presentation.xml", "<p:presentation/>"),
                ("ppt/slides/slide10.xml", &ten),
                ("ppt/slides/slide2.xml", &two),
            ],
        ),
        archive(
            folder,
            "Tableau.xlsx",
            &[
                ("[Content_Types].xml", TYPES),
                ("xl/workbook.xml", "<workbook/>"),
                ("xl/sharedStrings.xml", shared),
                ("xl/worksheets/sheet2.xml", second),
                ("xl/worksheets/sheet1.xml", first),
            ],
        ),
        archive(folder, "Eau.odt", &[("mimetype", ODT), ("content.xml", text)]),
        archive(folder, "Dates.ods", &[("mimetype", ODS), ("content.xml", cells)]),
        archive(folder, "Exposé.odp", &[("mimetype", ODP), ("content.xml", frames)]),
        archive(folder, "Perdu.odt", &[("mimetype", ODT), ("content.xml", unreadable)]),
        file(
            folder,
            "Ancien.doc",
            &[&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1][..], &[7; 600]].concat(),
        ),
        file(folder, "Cours de SVT.pdf", &pdf(&common::SENTENCES)),
    ]
}

const ODT: &str = "application/vnd.oasis.opendocument.text";
const ODS: &str = "application/vnd.oasis.opendocument.spreadsheet";
const ODP: &str = "application/vnd.oasis.opendocument.presentation";

/// Files the app refuses, each for its reason.
fn refused(folder: &Path) -> Vec<PathBuf> {
    let required = [("[Content_Types].xml", TYPES), ("word/document.xml", "<w:t>x</w:t>")];
    fn with<'a>(required: &[(&'a str, &'a str)], more: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
        [required, more].concat()
    }
    let zeros = "0".repeat(2 * 1024 * 1024);
    let many: Vec<(String, &str)> = (0..2001).map(|at| (format!("word/media/part{at}.xml"), "x")).collect();
    let many: Vec<(&str, &str)> = many.iter().map(|(name, said)| (name.as_str(), *said)).collect();
    vec![
        file(folder, "vide.txt", b""),
        file(folder, "binaire.txt", b"un\0deux"),
        file(folder, "latin.md", b"r\xe9vision"),
        file(folder, "faux.docx", b"pas une archive"),
        file(folder, "faux.pdf", b"%PDF-1.4 sans fin"),
        file(folder, "Ancien.xls", b"pas un vieux classeur"),
        file(folder, "programme.exe", b"MZ"),
        archive(folder, "manque.docx", &[("[Content_Types].xml", TYPES)]),
        archive(folder, "chemin.docx", &with(&required, &[("../ailleurs.xml", "x")])),
        archive(folder, "bombe.docx", &with(&required, &[("word/media/zeros.xml", &zeros)])),
        archive(folder, "nombreux.docx", &with(&required, &many)),
        archive(folder, "mauvais.odt", &[("mimetype", "application/zip"), ("content.xml", "<x/>")]),
        archive(folder, "entite.docx", &with(&required, &[("word/footer1.xml", "<w:t>&#x110000;</w:t>")])),
    ]
}

/// The same files brought in here, one after the other, with the search prepared for each.
fn imported_here(profile: &Profile, files: &[PathBuf]) -> Vec<Option<(String, String)>> {
    imported_here_at(profile.place(), files)
}

fn imported_here_at(place: Place, files: &[PathBuf]) -> Vec<Option<(String, String)>> {
    let desk = Desk::open(place, Waker::new(|| ()));
    let mut ends = Vec::new();
    for (at, path) in files.iter().enumerate() {
        let ticket = 7_000 + at as u64;
        desk.ask(Ask::Work(ticket, Work::Import(path.clone())));
        let begun = Instant::now();
        let ended = loop {
            assert!(begun.elapsed() < Duration::from_secs(60), "{path:?} never ended");
            match desk.next() {
                Some(Event::Work(told, stage)) if told == ticket && !matches!(stage, Stage::Going(..)) => {
                    break stage;
                }
                _ => std::thread::sleep(Duration::from_millis(10)),
            }
        };
        ends.push(match ended {
            Stage::Done { document: Some(document), next: None } => {
                let begun = Instant::now();
                loop {
                    assert!(begun.elapsed() < Duration::from_secs(60), "the search of {path:?}");
                    match desk.next() {
                        Some(Event::Prepared(id)) if id == document.id => break,
                        _ => std::thread::sleep(Duration::from_millis(10)),
                    }
                }
                None
            }
            // Read by the OCR, which goes on with the search in a job of its own.
            Stage::Done { document: Some(_), next: Some(_) } => None,
            Stage::Failed(None, trouble) => Some((trouble.code, trouble.text)),
            other => panic!("{path:?}: {other:?}"),
        });
    }
    drop(desk);
    ends
}

/// All the tables, without what differs from one import to the next: the documents are named by
/// their name, the instants and the time it took are left out.
fn library(profile: &Profile) -> Value {
    let database = Connection::open(profile.path().join("data/quicknote.db")).unwrap();
    let mut find = database.prepare("SELECT id, name FROM documents").unwrap();
    let names: Vec<(String, String)> =
        find.query_map([], |row| Ok((row.get(0)?, row.get(1)?))).unwrap().map(Result::unwrap).collect();
    let mut find = database
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT IN ('jobs', 'app_state', 'sqlite_sequence', 'schema_migrations') ORDER BY name")
        .unwrap();
    let tables: Vec<String> = find.query_map([], |row| row.get(0)).unwrap().map(Result::unwrap).collect();
    let mut all = serde_json::Map::new();
    for table in tables {
        let mut text = json!(common::rows(profile, &table, "rowid")).to_string();
        // The places to correct are named at random.
        text = ZONE.replace_all(&text, "ocr-zone-[id]").into_owned();
        for (id, name) in &names {
            text = text.replace(id, &format!("[{name}]"));
        }
        // What is drawn from the number of a document.
        // Not the long figures, whose digits are hexadecimal too.
        let hash = |found: &regex::Captures<'_>| match found[0].bytes().any(|byte| byte.is_ascii_alphabetic())
        {
            true => "[hash]".to_string(),
            false => found[0].to_string(),
        };
        text = HASH.replace_all(&text, hash).into_owned();
        let mut rows: Vec<Value> =
            serde_json::from_str::<Vec<Value>>(&text).unwrap().into_iter().map(still).collect();
        rows.sort_by_key(Value::to_string);
        all.insert(table, json!(rows));
    }
    let mut files: Vec<String> = std::fs::read_dir(profile.path().join("uploads"))
        .unwrap()
        .flatten()
        .filter(|entry| entry.path().is_file())
        .map(|entry| {
            let mut name = entry.file_name().to_string_lossy().into_owned();
            for (id, document) in &names {
                name = name.replace(id, &format!("[{document}]"));
            }
            name
        })
        .collect();
    files.sort();
    all.insert("uploads".into(), json!(files));
    Value::Object(all)
}

static HASH: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"\b[0-9a-f]{16,}\b").unwrap());

/// Without the time each reading took.
fn still(mut value: Value) -> Value {
    match &mut value {
        Value::Object(fields) => {
            fields.remove("durationMs");
            for field in fields.values_mut() {
                *field = still(field.take());
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| *item = still(item.take())),
        _ => {}
    }
    value
}

/// Every kind of file the app reads becomes a document of its own.
#[test]
fn files_are_brought_in_here() {
    let profile = Profile::empty("import-here");
    let folder = profile.path().join("à importer");
    std::fs::create_dir_all(&folder).unwrap();
    let files = readable(&folder);
    let ends = imported_here(&profile, &files);
    assert!(ends.iter().all(Option::is_none), "{ends:#?}");
    assert_eq!(library(&profile)["documents"].as_array().unwrap().len(), files.len());
}

/// What the app cannot read is refused with its reason, and nothing of it is kept.
#[test]
fn files_are_refused_here() {
    let profile = Profile::empty("refused-here");
    let folder = profile.path().join("à refuser");
    std::fs::create_dir_all(&folder).unwrap();
    let files = refused(&folder);
    for (path, end) in files.iter().zip(imported_here(&profile, &files)) {
        assert!(end.is_some(), "{path:?} was taken");
    }
    let left = std::fs::read_dir(profile.path().join("uploads"))
        .map(|read| read.flatten().filter(|entry| entry.path().is_file()).count())
        .unwrap_or_default();
    assert_eq!(left, 0, "nothing is kept of a refused file");
}

#[test]
fn a_file_too_large_is_refused_before_it_is_read() {
    let profile = Profile::empty("too-large");
    let path = profile.path().join("énorme.txt");
    std::fs::write(&path, vec![b'a'; 10 * 1024 * 1024 + 1]).unwrap();
    let store = quicknote_native::store::Store::open(profile.path()).unwrap();
    let never = |_: &[u8]| panic!("not read");
    let setting = |_: &str| None;
    let scanner = quicknote_native::store::scan::Scanner {
        windows: None,
        structure: None,
        gemini: None,
        setting: &setting,
        stop: std::sync::Arc::new(|| false),
        told: &|_| (),
    };
    let refused = store.import(&path, &never, &scanner).err().unwrap();
    assert_eq!(
        (refused.code.as_str(), refused.text.as_str()),
        ("DOCUMENT_TOO_LARGE", "Fichier trop volumineux. Limite: 10 MB.")
    );
}

/// What was kept of the one document of a profile: its text, and how it was read.
fn read_one(profile: &Profile) -> (String, String) {
    let database = Connection::open(profile.path().join("data/quicknote.db")).unwrap();
    let payloads: Vec<String> = database
        .prepare("SELECT payload_json FROM documents")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(payloads.len(), 1, "{payloads:#?}");
    let payload: Value = serde_json::from_str(&payloads[0]).unwrap();
    (payload["extractedText"].as_str().unwrap_or_default().to_owned(), payloads[0].clone())
}

#[test]
fn a_picture_and_a_scanned_pdf_are_read_by_the_ocr_of_windows() {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    // A photo lying on its side, as a phone may take a course, and a PDF of two scanned pages.
    for (name, pages) in [("cours-couche.jpg", 1), ("cours-scanne.pdf", 2)] {
        let profile = Profile::empty(&format!("windows-{name}"));
        let file = profile.path().join(name);
        std::fs::copy(here.join(name), &file).unwrap();
        assert_eq!(imported_here(&profile, &[file]), [None], "{name}");
        let (text, payload) = read_one(&profile);
        assert!(text.contains("photosynthèse"), "{name}: {text}");
        assert!(text.contains("dioxyde de carbone"), "{name}: {text}");
        assert_eq!(text.matches("La photosynthèse").count(), pages, "{name}: {text}");
        assert!(payload.contains("windows-ocr"), "{name} was not read by Windows: {payload}");
        // Lying on its side as Paddle would say it, for the correction screen to set it upright.
        let page: Value = serde_json::from_str(&payload).unwrap();
        let turned = if pages == 1 { 270 } else { 0 };
        assert_eq!(page["pages"][0]["rotation"], json!(turned), "{name}");
    }
}

/// With PP-StructureV3 chosen, a table and formulas come in as they are laid out on the page, and
/// no other engine reads them again. Run with `QUICKNOTE_PP_STRUCTURE_DIR` naming an installation,
/// and `--ignored`.
#[test]
#[ignore = "needs PP-StructureV3 installed, and two minutes"]
fn pp_structure_keeps_the_tables_and_the_formulas() {
    let installed = std::env::var("QUICKNOTE_PP_STRUCTURE_DIR").expect("an installation");
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    for (name, kept) in
        [("cours-tableau.png", "| Planète | Distance au Soleil |"), ("cours-formules.png", "$$")]
    {
        let profile = Profile::empty(&format!("structure-{name}"));
        let store = quicknote_native::store::Store::open(profile.path()).unwrap();
        store.save_ocr_engine("pp-structure").unwrap();
        drop(store);
        let file = profile.path().join(name);
        std::fs::copy(here.join(name), &file).unwrap();
        let mut place = profile.place();
        place.settings.push(("QUICKNOTE_PP_STRUCTURE_DIR", installed.clone()));
        let desk = Desk::open(place, Waker::new(|| ()));
        desk.ask(Ask::Work(1, Work::Import(file)));
        let begun = Instant::now();
        loop {
            assert!(begun.elapsed() < Duration::from_secs(600), "{name} never ended");
            match desk.next() {
                Some(Event::Work(1, Stage::Done { next: None, .. })) => break,
                Some(Event::Work(1, stage)) if !matches!(stage, Stage::Going(..)) => {
                    panic!("{name}: {stage:?}")
                }
                _ => std::thread::sleep(Duration::from_millis(50)),
            }
        }
        drop(desk);
        let (text, payload) = read_one(&profile);
        let payload: Value = serde_json::from_str(&payload).unwrap();
        assert!(text.contains(kept), "{name}: {text}");
        let page = &payload["pages"][0];
        assert_eq!(page["engine"], "pp-structure", "{name}: {page:#}");
        assert_ne!(page["level"], "weak", "{name}: {page:#}");
        let warnings = page["warnings"].to_string();
        assert!(!warnings.contains("suspects"), "{name}: {warnings}");
        println!("{name}: {:?} {}", page["level"], text.chars().take(160).collect::<String>());
    }
}

/// A file the fake engine reads as these pages, or as it is told to answer.
fn scanned(folder: &Path, name: &str, canned: Value) -> PathBuf {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut bytes = if name.ends_with(".png") {
        std::fs::read(here.join("cours-tableau.png")).unwrap()
    } else {
        let lines: Vec<Vec<&str>> = canned["native"]
            .as_array()
            .map(|pages| {
                pages
                    .iter()
                    .map(|page| page.as_array().unwrap().iter().map(|line| line.as_str().unwrap()).collect())
                    .collect()
            })
            .unwrap_or_default();
        let pages: Vec<&[&str]> = lines.iter().map(Vec::as_slice).collect();
        pdf(&pages)
    };
    bytes.extend_from_slice(format!("\n%FAUX-OCR:{canned}\n").as_bytes());
    file(folder, name, &bytes)
}

fn block(said: &str, score: f64, top: f64) -> Value {
    json!({ "text": said, "score": score, "box": [[40, top], [560, top], [560, top + 30.0], [40, top + 30.0]] })
}

/// A page as the OCR of Windows writes it.
fn page(number: u64, blocks: &[Value]) -> Value {
    let said: Vec<&str> = blocks.iter().map(|block| block["text"].as_str().unwrap()).collect();
    let scores: Vec<f64> = blocks.iter().map(|block| block["score"].as_f64().unwrap()).collect();
    let mean = if scores.is_empty() { 0.0 } else { scores.iter().sum::<f64>() / scores.len() as f64 };
    json!({
        "pageNumber": number,
        "text": said.join("\n"),
        "confidence": mean,
        "imageWidth": 600,
        "imageHeight": 800,
        "rotation": 0,
        "blocks": blocks,
    })
}

const COURSE: [&str; 4] = [
    "La photosynthèse permet aux plantes vertes de fabriquer leur matière organique.",
    "Elle utilise la lumière du soleil, l'eau du sol et le dioxyde de carbone de l'air.",
    "Elle se déroule dans les chloroplastes des cellules des feuilles.",
    "Elle rejette du dioxygène dans l'atmosphère.",
];

/// Gemini switched off in Paramètres reads nothing: not a scanned page the OCR could not read, not a
/// document the student asks it to read.
#[test]
fn gemini_switched_off_in_the_settings_reads_nothing() {
    let profile = Profile::empty("vision-off");
    let blank = json!({ "pageNumber": 1, "text": "", "confidence": 0, "blocks": [], "drawn": true });
    let files = [
        scanned(profile.path(), "scan illisible.pdf", json!({ "native": [[]], "pages": [blank] })),
        scanned(profile.path(), "photo.png", json!({ "pages": [page(1, &[block(COURSE[0], 0.97, 60.0)])] })),
    ];
    drop(quicknote_native::store::Store::open(profile.path()).unwrap());
    common::Gemini::key(&profile);
    let database = Connection::open(profile.path().join("data/quicknote.db")).unwrap();
    let off = "INSERT OR REPLACE INTO settings(key, value_json, updated_at)
        VALUES ('ai', '{\"geminiVisionEnabled\":false}', '')";
    database.execute(off, []).unwrap();
    let gemini = common::Gemini::answering(|_, _| common::Gemini::said("Lu par Gemini."));
    let mut place = profile.place();
    place.settings.push(("QUICKNOTE_WINDOWS_OCR", env!("CARGO_BIN_EXE_faux-ocr").to_string()));
    place.settings.push(("QUICKNOTE_OCR_ENGINE_ORDER", "windows-ocr".into()));
    place.settings.push(("QUICKNOTE_ENABLE_HTR", "0".into()));
    place.settings.push(("QUICKNOTE_GEMINI_ADDRESS", gemini.address.clone()));
    let brought = imported_here_at(place.clone(), &files);
    assert_eq!(brought[1], None, "{brought:?}");
    let id: String = database
        .query_row("SELECT id FROM documents WHERE name = 'photo.png'", [], |row| row.get(0))
        .unwrap();

    let desk = Desk::open(place, Waker::new(|| ()));
    desk.ask(Ask::Work(1, Work::Vision(id)));
    let begun = Instant::now();
    let ended = loop {
        assert!(begun.elapsed() < Duration::from_secs(60), "never ended");
        match desk.next() {
            Some(Event::Work(1, stage)) if !matches!(stage, Stage::Going(..)) => break stage,
            _ => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    drop(desk);
    let Stage::Failed(None, trouble) = ended else { panic!("{ended:?}") };
    assert_eq!(
        (trouble.code.as_str(), trouble.text.as_str()),
        ("VISION_DISABLED", "Vision OCR est désactivée.")
    );
    assert!(gemini.asked.lock().unwrap().is_empty(), "Gemini was asked");
}

static ZONE: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"ocr-zone-[0-9a-f-]{36}").unwrap());

/// Closing the window while a picture is read stops its engine; the file is kept aside and offered
/// again at the next opening, and nothing of it is kept once it is given up.
#[test]
fn a_picture_being_read_is_taken_up_at_the_next_opening() {
    let profile = Profile::empty("scan-stopped");
    let file = scanned(profile.path(), "longue.png", json!({ "sleeps": 30_000 }));
    let mut place = profile.place();
    place.settings.push(("QUICKNOTE_WINDOWS_OCR", env!("CARGO_BIN_EXE_faux-ocr").to_string()));
    let desk = Desk::open(place.clone(), Waker::new(|| ()));
    desk.ask(Ask::Work(3, Work::Import(file)));
    std::thread::sleep(Duration::from_millis(800));
    drop(desk);
    let desk = Desk::open(place, Waker::new(|| ()));
    desk.ask(Ask::Works);
    let begun = Instant::now();
    let left = loop {
        assert!(begun.elapsed() < Duration::from_secs(20), "never told what was left");
        match desk.next() {
            Some(Event::Works(jobs)) => break jobs,
            _ => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let named: Vec<_> =
        left.iter().map(|job| job.progress.clone().unwrap_or_default().document_name).collect();
    assert_eq!(named, [Some("longue.png".to_string())], "{left:#?}");
    // Taken up, then given up.
    desk.ask(Ask::Work(4, Work::Follow(left[0].id.clone())));
    std::thread::sleep(Duration::from_millis(800));
    desk.give_up(4);
    let begun = Instant::now();
    loop {
        assert!(begun.elapsed() < Duration::from_secs(10), "the engine was waited for");
        match desk.next() {
            Some(Event::Work(4, Stage::Cancelled)) => break,
            Some(Event::Work(4, stage)) if !matches!(stage, Stage::Going(..)) => panic!("{stage:?}"),
            _ => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    drop(desk);
    let database = Connection::open(profile.path().join("data/quicknote.db")).unwrap();
    let kept: i64 = database.query_row("SELECT COUNT(*) FROM documents", [], |row| row.get(0)).unwrap();
    assert_eq!(kept, 0);
    for folder in ["uploads", "imports-en-cours"] {
        // The server keeps a folder of its own among the files.
        let left = std::fs::read_dir(profile.path().join(folder))
            .map(|read| {
                read.flatten().filter(|entry| !entry.file_name().to_string_lossy().starts_with('.')).count()
            })
            .unwrap_or_default();
        assert_eq!(left, 0, "{folder}: nothing is left of it");
    }
}

/// A Gemini on this computer that answers once with that text, and the body it was asked.
fn gemini_answering(said: &'static str) -> (String, std::thread::JoinHandle<String>) {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/v1beta/models", listener.local_addr().unwrap());
    let served = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut long = 0;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                long = value.trim().parse().unwrap();
            }
            if line == "\r\n" {
                break;
            }
        }
        let mut body = vec![0; long];
        reader.read_exact(&mut body).unwrap();
        let answer = json!({ "candidates": [{ "content": { "parts": [{ "text": said }] } }] }).to_string();
        let mut stream = stream;
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{answer}",
            answer.len()
        )
        .unwrap();
        String::from_utf8(body).unwrap()
    });
    (address, served)
}

/// A scanned PDF page the OCR could not read is read by Gemini, from the picture the engine drew of
/// it. The server never did: it lost that picture on the way.
#[test]
fn gemini_reads_a_scanned_page_the_ocr_could_not() {
    let profile = Profile::empty("scan-vision");
    let blank = json!({ "pageNumber": 1, "text": "", "confidence": 0, "blocks": [], "drawn": true });
    let file = scanned(profile.path(), "scan illisible.pdf", json!({ "native": [[]], "pages": [blank] }));
    let read = "La photosynthèse permet aux plantes vertes de fabriquer leur matière organique à partir \
                de la lumière, de l'eau et du dioxyde de carbone. Elle a lieu dans les chloroplastes.";
    let (address, asked) = gemini_answering(read);
    let store = quicknote_native::store::Store::open(profile.path()).unwrap();
    let setting = |_: &str| None;
    let scanner = quicknote_native::store::scan::Scanner {
        windows: Some(env!("CARGO_BIN_EXE_faux-ocr").into()),
        structure: None,
        gemini: Some(quicknote_native::store::scan::Gemini {
            key: "k".into(),
            model: String::new(),
            vision: quicknote_native::store::scan::VISION_MODEL.into(),
            address,
            patience: Duration::from_secs(10),
        }),
        setting: &setting,
        stop: std::sync::Arc::new(|| false),
        told: &|_| (),
    };
    // PDFium found one page, with nothing written on it.
    let pdfium = |_: &[u8]| Some(quicknote_native::pdf::Reading::Pages(vec![String::new()]));
    store.import(&file, &pdfium, &scanner).unwrap();
    let (text, payload) = read_one(&profile);
    let payload: Value = serde_json::from_str(&payload).unwrap();
    assert!(text.contains("chloroplastes"), "{text}\n{:#}", payload["ocrMeta"]);
    let asked: Value = serde_json::from_str(&asked.join().unwrap()).unwrap();
    let picture = &asked["contents"][0]["parts"][1]["inlineData"];
    assert_eq!(picture["mimeType"], "image/png", "{asked}");
    assert!(picture["data"].as_str().is_some_and(|data| !data.is_empty()));
    assert_eq!(payload["ocrMeta"]["visionPages"], json!([1]), "{:#}", payload["ocrMeta"]);
    assert_eq!(payload["pages"][0]["engine"], "gemini-vision");
    assert!(payload["ocrMeta"]["attemptedEngines"].to_string().contains("gemini-vision"));
}

/// A scan read with doubts, its passages decided by the student, under the fake OCR.
fn decided(profile: &Profile, name: &str) -> (Place, String, String) {
    let lines: Vec<Value> = COURSE
        .iter()
        .zip([0.55, 0.5, 0.93, 0.52])
        .enumerate()
        .map(|(at, (said, score))| block(said, score, 60.0 + at as f64 * 40.0))
        .collect();
    let file = scanned(profile.path(), name, json!({ "pages": [page(1, &lines)] }));
    let mut place = profile.place();
    place.settings.push(("QUICKNOTE_WINDOWS_OCR", env!("CARGO_BIN_EXE_faux-ocr").to_string()));
    place.settings.push(("QUICKNOTE_OCR_ENGINE_ORDER", "windows-ocr".into()));
    place.settings.push(("QUICKNOTE_ENABLE_HTR", "0".into()));
    assert_eq!(imported_here_at(place.clone(), &[file]), [None]);
    let store = quicknote_native::store::Store::open(profile.path()).unwrap();
    let database = Connection::open(profile.path().join("data/quicknote.db")).unwrap();
    let id: String =
        database.query_row("SELECT id FROM documents WHERE name = ?", [name], |row| row.get(0)).unwrap();
    let zones = store.bench(&id).unwrap().zones;
    assert!(zones.len() >= 2, "{zones:?}");
    let corrected = "Elle utilise la lumière du soleil, l'eau du sol et le gaz carbonique de l'air.";
    store.judge(&zones[0].id, Verdict::Validate, corrected).unwrap();
    store.judge(&zones[1].id, Verdict::Ignore, "").unwrap();
    (place, id, corrected.to_string())
}

/// Waits for the end of a work asked of the desk, and for the search it prepares.
fn ended(desk: &Desk, ticket: u64) -> Stage {
    let begun = Instant::now();
    loop {
        assert!(begun.elapsed() < Duration::from_secs(60), "the work never ended");
        match desk.next() {
            Some(Event::Work(told, stage)) if told == ticket && !matches!(stage, Stage::Going(..)) => {
                return stage;
            }
            _ => std::thread::sleep(Duration::from_millis(10)),
        }
    }
}

fn text_of(profile: &Profile, id: &str) -> String {
    let database = Connection::open(profile.path().join("data/quicknote.db")).unwrap();
    database.query_row("SELECT payload_json FROM documents WHERE id = ?", [id], |row| row.get(0)).unwrap()
}

/// Read again from its file, a document keeps what the student decided: the correction stays in
/// its text, and the passages decided stay decided.
#[test]
fn a_document_read_again_keeps_what_the_student_decided() {
    let profile = Profile::empty("reread");
    let (place, id, corrected) = decided(&profile, "mieux.png");
    // The file now reads otherwise, and better.
    let mut better: Vec<Value> =
        COURSE.iter().enumerate().map(|(at, said)| block(said, 0.97, 60.0 + at as f64 * 40.0)).collect();
    better.push(block("(voir le schéma ci-dessous)", 0.95, 240.0));
    let stored: String = Connection::open(profile.path().join("data/quicknote.db"))
        .unwrap()
        .query_row("SELECT stored_name FROM documents WHERE id = ?", [&id], |row| row.get(0))
        .unwrap();
    let path = profile.path().join("uploads").join(stored);
    let mut bytes = std::fs::read(&path).unwrap();
    bytes.extend_from_slice(format!("\n%FAUX-OCR:{}\n", json!({ "pages": [page(1, &better)] })).as_bytes());
    std::fs::write(&path, bytes).unwrap();

    let desk = Desk::open(place, Waker::new(|| ()));
    desk.ask(Ask::Work(1, Work::Reextract(id.clone())));
    assert!(matches!(ended(&desk, 1), Stage::Done { document: Some(_), .. }));
    drop(desk);
    let text = text_of(&profile, &id);
    assert!(text.contains(&corrected), "the correction is lost: {text}");
    assert!(text.contains("voir le schéma ci-dessous"), "not read again: {text}");
    let zones = common::rows(&profile, "ocr_correction_zones", "source_key");
    assert!(
        zones
            .iter()
            .any(|zone| zone["correction_text"] == corrected.as_str() && zone["status"] == "corrected")
    );
    assert!(zones.iter().any(|zone| zone["status"] == "ignored"), "{zones:#?}");
}

/// Read whole by Gemini, a page keeps the text the student corrected, with Gemini's reading after.
#[test]
fn gemini_reads_a_whole_document_and_keeps_what_was_corrected() {
    let profile = Profile::empty("vision");
    let (mut place, id, corrected) = decided(&profile, "photo.png");
    common::Gemini::key(&profile);
    let read = "La photosynthèse a lieu dans les chloroplastes, grâce à la chlorophylle.";
    let gemini = common::Gemini::answering(move |_, _| common::Gemini::said(read));
    place.settings.push(("QUICKNOTE_GEMINI_ADDRESS", gemini.address.clone()));
    let desk = Desk::open(place, Waker::new(|| ()));
    desk.ask(Ask::Work(1, Work::Vision(id.clone())));
    let stage = ended(&desk, 1);
    assert!(matches!(stage, Stage::Done { document: Some(_), .. }), "{stage:?}");
    drop(desk);
    assert!(!gemini.asked.lock().unwrap().is_empty(), "Gemini was never asked");
    let text = text_of(&profile, &id);
    assert!(text.contains("grâce à la chlorophylle"), "Gemini's reading is not kept: {text}");
    assert!(text.contains(&corrected), "the correction is lost: {text}");
}
