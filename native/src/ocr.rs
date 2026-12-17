//! Text read on a picture or on a scanned PDF by the OCR that comes with Windows: nothing to
//! download, and it reads French on a French Windows.
//!
//! It runs in a process of its own, this program started again with [`READING`], as PDFium does:
//! a picture comes from anywhere, and decoding it is code that is not Rust. The server asks for it
//! the way it asks its other OCR engines, and gets the pages back as JSON on the output.

use std::path::PathBuf;
use std::process::ExitCode;

use serde_json::{Value, json};

/// What the program is started with: `--lire-image <file> [--travail <folder>] [--pages 1,3]`.
pub const READING: &str = "--lire-image";

/// What the program is started with to draw one page of a PDF for the correction screen:
/// `--dessiner-page <file> <page> <width>`. The picture, a PNG, comes out on the output.
pub const DRAWING: &str = "--dessiner-page";

/// Pages read at most in one PDF, as for the PDFs read without OCR.
const PAGES: u32 = 80;
/// How finely a PDF page is drawn before it is read, in dots per inch: enough for the small print
/// of a course, without pictures too large for a small computer.
const DPI: f32 = 200.0;
/// The widest a page is drawn, whatever its size.
const WIDEST: u32 = 4000;
/// Windows does not say how sure it is. The server needs a number, and counts a missing one as
/// zero, which would call every page weak and wake a slower engine for nothing: a page read by
/// Windows counts as fairly sure, and its text alone tells whether it is weak.
const SURE: f64 = 0.85;
/// The short words of nearly every line of French or English: a page read upside down has none.
const COMMON: [&str; 47] = [
    "le", "la", "les", "de", "des", "du", "un", "une", "et", "est", "en", "à", "au", "aux", "dans", "pour",
    "par", "sur", "que", "qui", "il", "elle", "on", "se", "ce", "ces", "son", "sa", "ses", "pas", "plus",
    "avec", "ne", "nous", "vous", "ils", "the", "of", "and", "to", "in", "is", "a", "for", "it", "that",
    "with",
];

/// How readable a text is: its common words first, then its letters.
fn readable(text: &str) -> (usize, usize) {
    let bare = |word: &str| word.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    let common = text.split_whitespace().filter(|word| COMMON.contains(&bare(word).as_str())).count();
    (common, text.chars().filter(|c| c.is_alphabetic()).count())
}

/// Whether a text was plainly read the right way up: long enough, with enough common words.
fn upright(text: &str) -> bool {
    let words = text.split_whitespace().count();
    words >= 8 && readable(text).0 * 10 >= words
}

/// What the server asked.
struct Asked {
    file: PathBuf,
    /// Where the drawn pages of a PDF are kept for the server, which may show them or send them
    /// to an AI that reads pictures.
    folder: Option<PathBuf>,
    pages: Vec<u32>,
}

fn asked(args: &[String]) -> Option<Asked> {
    let mut args = args.iter();
    let file = PathBuf::from(args.next()?);
    let (mut folder, mut pages) = (None, Vec::new());
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--travail" => folder = Some(PathBuf::from(args.next()?)),
            "--pages" => {
                pages = args.next()?.split(',').filter_map(|page| page.trim().parse().ok()).collect();
            }
            _ => return None,
        }
    }
    Some(Asked { file, folder, pages })
}

/// Reads what the arguments after [`READING`] name, and writes the result on the output.
pub fn serve(args: &[String]) -> ExitCode {
    let started = std::time::Instant::now();
    let answer = match asked(args) {
        None => failed("OCR_INVALID_REQUEST", "La demande de lecture est incomplète."),
        Some(asked) => match windows::read(&asked) {
            Ok(mut answer) => {
                answer["durationMs"] = json!(started.elapsed().as_millis() as u64);
                answer
            }
            Err(answer) => answer,
        },
    };
    println!("{answer}");
    ExitCode::SUCCESS
}

/// Draws the page the arguments after [`DRAWING`] name, as wide as they say, on the output.
pub fn draw(args: &[String]) -> ExitCode {
    use std::io::Write;
    let asked = match args {
        [file, page, width] => {
            page.parse::<u32>().ok().zip(width.parse::<u32>().ok()).map(|asked| (file, asked))
        }
        _ => None,
    };
    let Some((file, (page, width))) = asked else { return ExitCode::FAILURE };
    let Ok(bytes) = std::fs::read(file) else { return ExitCode::FAILURE };
    match windows::draw(&bytes, page, width.clamp(1, WIDEST)) {
        Some(png) if std::io::stdout().write_all(&png).is_ok() => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}

fn failed(code: &str, error: &str) -> Value {
    json!({ "ok": false, "engine": "windows-ocr", "code": code, "error": error })
}

/// The pages, as the server's engines give them.
fn result(pages: Vec<Value>, count: u32, truncated: bool) -> Value {
    let text = pages
        .iter()
        .filter_map(|page| page["text"].as_str())
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    json!({
        "ok": !text.is_empty(),
        "code": if text.is_empty() { json!("OCR_NO_USABLE_TEXT") } else { Value::Null },
        "engine": "windows-ocr",
        "offline": true,
        "text": text,
        "pages": pages,
        "pageCount": count,
        "truncated": truncated,
    })
}

#[cfg(windows)]
mod windows {
    use serde_json::{Value, json};
    use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use windows::Globalization::Language;
    use windows::Graphics::Imaging::{
        BitmapAlphaMode, BitmapDecoder, BitmapInterpolationMode, BitmapPixelFormat, BitmapRotation,
        BitmapTransform, ColorManagementMode, ExifOrientationMode, SoftwareBitmap,
    };
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::{DataReader, DataWriter, InMemoryRandomAccessStream};
    use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
    use windows::core::{HSTRING, Interface};
    use windows_future::IAsyncOperation;

    use super::{Asked, DPI, PAGES, SURE, WIDEST, failed, result};

    pub fn read(asked: &Asked) -> Result<Value, Value> {
        let bytes = std::fs::read(&asked.file)
            .map_err(|_| failed("FILE_MISSING", "Le fichier à lire est introuvable."))?;
        // SAFETY: once, at the start of this process, which does nothing else.
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        let engine = engine().ok_or_else(|| {
            let error = "La reconnaissance de texte de Windows n'est pas installée pour le français.";
            failed("OCR_LANGUAGE_MISSING", error)
        })?;
        let broken = |_| failed("OCR_ENGINE_FAILED", "Windows n'a pas pu lire ce fichier.");
        match bytes.starts_with(b"%PDF-") {
            true => pdf(&engine, &bytes, asked).map_err(broken),
            false => {
                let mut page = page(&engine, &stream(&bytes).map_err(broken)?, 1).map_err(broken)?;
                page["imagePath"] = json!(asked.file.to_string_lossy());
                Ok(result(vec![page], 1, false))
            }
        }
    }

    /// One page of a PDF drawn by Windows as a PNG `width` pixels wide, or nothing when it has none.
    pub fn draw(file: &[u8], number: u32, width: u32) -> Option<Vec<u8>> {
        // SAFETY: once, at the start of this process, which does nothing else.
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        let drawn = || -> windows::core::Result<Option<Vec<u8>>> {
            let document = PdfDocument::LoadFromStreamAsync(&stream(file)?)?.join()?;
            if number == 0 || number > document.PageCount()? {
                return Ok(None);
            }
            let page = document.GetPage(number - 1)?;
            let options = PdfPageRenderOptions::new()?;
            options.SetDestinationWidth(width)?;
            let drawn = InMemoryRandomAccessStream::new()?;
            page.RenderWithOptionsToStreamAsync(&drawn, &options)?.join()?;
            Ok(Some(bytes(&drawn)?))
        };
        drawn().ok().flatten()
    }

    /// French if Windows can read it, else the languages of the person.
    fn engine() -> Option<OcrEngine> {
        let french = Language::CreateLanguage(&HSTRING::from("fr-FR")).ok()?;
        match OcrEngine::IsLanguageSupported(&french).unwrap_or(false) {
            true => OcrEngine::TryCreateFromLanguage(&french).ok(),
            false => OcrEngine::TryCreateFromUserProfileLanguages().ok(),
        }
    }

    fn stream(bytes: &[u8]) -> windows::core::Result<InMemoryRandomAccessStream> {
        let stream = InMemoryRandomAccessStream::new()?;
        let writer = DataWriter::new()?;
        writer.WriteBytes(bytes)?;
        stream.WriteAsync(&writer.DetachBuffer()?)?.join()?;
        stream.Seek(0)?;
        Ok(stream)
    }

    fn bytes(stream: &InMemoryRandomAccessStream) -> windows::core::Result<Vec<u8>> {
        let size = stream.Size()? as u32;
        let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
        let loading: IAsyncOperation<u32> = reader.LoadAsync(size)?.cast()?;
        loading.join()?;
        let mut bytes = vec![0; size as usize];
        reader.ReadBytes(&mut bytes)?;
        Ok(bytes)
    }

    /// The picture upright as its camera meant it, turned a quarter more `turns` times, and
    /// small enough for the OCR.
    fn picture(decoder: &BitmapDecoder, turns: i32) -> windows::core::Result<SoftwareBitmap> {
        let largest = decoder.OrientedPixelWidth()?.max(decoder.OrientedPixelHeight()?);
        let most = OcrEngine::MaxImageDimension()?;
        let transform = BitmapTransform::new()?;
        if largest > most {
            let scale = most as f64 / largest as f64;
            transform.SetScaledWidth((decoder.PixelWidth()? as f64 * scale) as u32)?;
            transform.SetScaledHeight((decoder.PixelHeight()? as f64 * scale) as u32)?;
            transform.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
        }
        transform.SetRotation(BitmapRotation(turns))?;
        decoder
            .GetSoftwareBitmapTransformedAsync(
                BitmapPixelFormat::Bgra8,
                BitmapAlphaMode::Premultiplied,
                &transform,
                ExifOrientationMode::RespectExifOrientation,
                ColorManagementMode::DoNotColorManage,
            )?
            .join()
    }

    /// One page: its lines, each with the box around its words. Windows does not find out
    /// itself that a page lies on its side or upside down: unless the first reading is plainly
    /// right, the three other ways are read too, and the most readable is kept.
    fn page(
        engine: &OcrEngine,
        stream: &InMemoryRandomAccessStream,
        number: u32,
    ) -> windows::core::Result<Value> {
        let decoder = BitmapDecoder::CreateAsync(stream)?.join()?;
        let text = |page: &Value| page["text"].as_str().unwrap_or_default().to_owned();
        let mut best = lines(engine, &picture(&decoder, 0)?, number, 0)?;
        if super::upright(&text(&best)) {
            return Ok(best);
        }
        for turns in 1..4 {
            let other = lines(engine, &picture(&decoder, turns)?, number, turns)?;
            if super::readable(&text(&other)) > super::readable(&text(&best)) {
                best = other;
            }
        }
        Ok(best)
    }

    fn lines(
        engine: &OcrEngine,
        bitmap: &SoftwareBitmap,
        number: u32,
        turns: i32,
    ) -> windows::core::Result<Value> {
        let read = engine.RecognizeAsync(bitmap)?.join()?;
        let mut blocks = Vec::new();
        for line in read.Lines()? {
            let text = line.Text()?.to_string_lossy().trim().to_owned();
            let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for word in line.Words()? {
                let rect = word.BoundingRect()?;
                left = left.min(rect.X);
                top = top.min(rect.Y);
                right = right.max(rect.X + rect.Width);
                bottom = bottom.max(rect.Y + rect.Height);
            }
            if text.is_empty() {
                continue;
            }
            let boxed =
                (left <= right).then(|| json!([left.round(), top.round(), right.round(), bottom.round()]));
            blocks.push(json!({ "text": text, "score": SURE, "box": boxed }));
        }
        let text = blocks.iter().filter_map(|block| block["text"].as_str()).collect::<Vec<_>>().join("\n");
        Ok(json!({
            "pageNumber": number,
            "text": text,
            "blocks": blocks,
            "confidence": if text.is_empty() { Value::Null } else { json!(SURE) },
            "engine": "windows-ocr",
            "extractionMethod": "windows-ocr",
            "imageWidth": bitmap.PixelWidth()?,
            "imageHeight": bitmap.PixelHeight()?,
            // As Paddle says it, and as the correction screen turns the page back: the angle the
            // picture lies at, counted the other way from the quarter turns that set it upright.
            "rotation": (4 - turns) % 4 * 90,
            "orientationSource": if turns == 0 { "source" } else { "windows-ocr" },
        }))
    }

    /// Each page asked drawn by the PDF reader of Windows, then read as a picture.
    fn pdf(engine: &OcrEngine, file: &[u8], asked: &Asked) -> windows::core::Result<Value> {
        let document = PdfDocument::LoadFromStreamAsync(&stream(file)?)?.join()?;
        let count = document.PageCount()?;
        let wanted: Vec<u32> = match asked.pages.is_empty() {
            true => (1..=count).collect(),
            false => asked.pages.iter().copied().filter(|page| (1..=count).contains(page)).collect(),
        };
        let truncated = wanted.len() > PAGES as usize;
        let mut pages = Vec::new();
        for number in wanted.into_iter().take(PAGES as usize) {
            let page = document.GetPage(number - 1)?;
            let width = (page.Size()?.Width / 96.0 * DPI).round().clamp(1.0, WIDEST as f32) as u32;
            let options = PdfPageRenderOptions::new()?;
            options.SetDestinationWidth(width)?;
            let drawn = InMemoryRandomAccessStream::new()?;
            page.RenderWithOptionsToStreamAsync(&drawn, &options)?.join()?;
            drawn.Seek(0)?;
            let mut read = self::page(engine, &drawn, number)?;
            if let Some(folder) = &asked.folder {
                let path = folder.join(format!("windows-ocr-page-{number}.png"));
                if std::fs::write(&path, bytes(&drawn)?).is_ok() {
                    read["imagePath"] = json!(path.to_string_lossy());
                }
            }
            pages.push(read);
        }
        Ok(result(pages, count, truncated))
    }
}

#[cfg(not(windows))]
mod windows {
    use serde_json::Value;

    pub fn read(_asked: &super::Asked) -> Result<Value, Value> {
        Err(super::failed("OCR_ENGINE_UNAVAILABLE", "La lecture de Windows n'existe que sur Windows."))
    }

    pub fn draw(_file: &[u8], _number: u32, _width: u32) -> Option<Vec<u8>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_is_read_or_refused_whole() {
        let args = |list: &[&str]| list.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
        let asked = asked(&args(&["scan.pdf", "--pages", "1, 3", "--travail", "dossier"])).unwrap();
        assert_eq!(asked.pages, [1, 3]);
        assert_eq!(asked.folder, Some(PathBuf::from("dossier")));
        assert!(super::asked(&args(&["scan.pdf", "--inconnu"])).is_none());
        assert!(super::asked(&args(&["scan.pdf", "--pages"])).is_none());
        assert!(super::asked(&[]).is_none());
    }

    #[test]
    fn a_page_read_upside_down_is_not_taken_for_text() {
        let right = "À la lumière, la plante absorbe du dioxyde de carbone et de l'eau.";
        let wrong = "•soll!nol SOI suep ppous usa •ouQîÂxo!p np osoonlî uo naa,l op";
        assert!(upright(right));
        assert!(!upright(wrong));
        assert!(readable(right) > readable(wrong));
        assert!(!upright("Chapitre 4"), "too short to be sure: the other ways are read too");
    }
}
