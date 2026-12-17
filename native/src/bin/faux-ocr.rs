//! A stand-in for the OCR of Windows, for the tests alone: it answers as `quicknote-native
//! --lire-image` does, with the pages written in the file it is given, after its last `FAUX-OCR:`
//! and up to the end of that line: one written later is a reading changed. Both the server and this app are then shown the same pages, to see that they
//! keep the same document. Never shipped.
//!
//! What may be written there: `{"pages": [...], "pageCount": 2}`, each page as the OCR of Windows
//! writes it, `"drawn": true` to have its picture kept in the working folder as a PDF page is;
//! `{"fails": "OCR_ENGINE_FAILED"}` for an engine that breaks; `{"sleeps": 30000}` for one that never
//! ends; `{"garbled": true}` for one that says nothing anyone can read.

use std::process::ExitCode;

use serde_json::{Value, json};

/// A picture of a page, as small as one may be: a PNG of one white pixel.
const DRAWN: [u8; 67] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00,
    0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00,
    0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01,
    0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some("--lire-image"), Some(file)) = (args.first().map(String::as_str), args.get(1)) else {
        return ExitCode::FAILURE;
    };
    let mut folder = None;
    let mut asked: Vec<u64> = Vec::new();
    let mut rest = args[2..].iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--travail" => folder = rest.next().cloned(),
            "--pages" => {
                let pages = rest.next().cloned().unwrap_or_default();
                asked = pages.split(',').filter_map(|page| page.trim().parse().ok()).collect();
            }
            _ => return ExitCode::FAILURE,
        }
    }
    let bytes = std::fs::read(file).unwrap_or_default();
    let mark = b"FAUX-OCR:";
    let Some(at) = bytes.windows(mark.len()).rposition(|window| window == mark) else {
        println!("{}", json!({ "ok": false, "code": "OCR_NO_USABLE_TEXT", "pages": [] }));
        return ExitCode::SUCCESS;
    };
    let written = &bytes[at + mark.len()..];
    let line = written.split(|byte| *byte == b'\n').next().unwrap_or_default();
    let canned: Value = serde_json::from_slice(line).expect("the pages written in the file");

    if let Some(code) = canned["fails"].as_str() {
        println!("{}", json!({ "ok": false, "engine": "windows-ocr", "code": code, "error": "Panne." }));
        return ExitCode::SUCCESS;
    }
    if let Some(sleeps) = canned["sleeps"].as_u64() {
        std::thread::sleep(std::time::Duration::from_millis(sleeps));
    }
    if canned["garbled"] == true {
        println!("pas du JSON");
        return ExitCode::SUCCESS;
    }
    let mut pages = Vec::new();
    for page in canned["pages"].as_array().cloned().unwrap_or_default() {
        let number = page["pageNumber"].as_u64().unwrap_or(1);
        if !asked.is_empty() && !asked.contains(&number) {
            continue;
        }
        let mut page = page;
        if page["drawn"] == true
            && let Some(folder) = &folder
        {
            let path = std::path::Path::new(folder).join(format!("page-{number}.png"));
            let _ = std::fs::write(&path, DRAWN);
            page["imagePath"] = json!(path.to_string_lossy());
        }
        if let Some(page) = page.as_object_mut() {
            page.remove("drawn");
        }
        pages.push(page);
    }
    let text = pages
        .iter()
        .filter_map(|page| page["text"].as_str())
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    let count = canned["pageCount"].as_u64().unwrap_or(pages.len() as u64);
    println!(
        "{}",
        json!({
            "ok": !text.is_empty(),
            "code": if text.is_empty() { json!("OCR_NO_USABLE_TEXT") } else { Value::Null },
            "engine": "windows-ocr",
            "offline": true,
            "text": text,
            "pages": pages,
            "pageCount": count,
            "truncated": false,
            "durationMs": 12,
        })
    );
    ExitCode::SUCCESS
}
