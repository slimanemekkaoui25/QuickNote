//! A course on paper: A4 pages, dark on white, as a PDF. Each page is the picture of what the window
//! shows, over the same words unseen, so that they can be searched and copied.

use std::fmt::Write;

use cpui::{App, Context, Frame, Offscreen, Rect, Sizing, TextAntialias, Ui};

use crate::look;
use crate::prose::Prose;
use crate::rich::{Paragraph, Press, Setting};

/// A4 in the window's pixels, 96 to an inch, and in those of the PDF, 72 to an inch.
const PAGE: (f32, f32) = (794.0, 1123.0);
const POINTS: (f32, f32) = (595.28, 841.89);
const MARGIN: f32 = 72.0;
/// 200 dots to an inch.
const SCALE: f32 = 200.0 / 96.0;
/// The lightest ink of the window becomes the darkest on paper.
const LIGHTEST: u32 = 222;
const LINE: f32 = 28.0;
/// No course is as long: the server keeps 120 000 characters of it.
const MOST: usize = 400;

/// `source` under its title, ready to be written in a file.
pub fn pdf(title: &str, note: &str, source: &str) -> Result<Vec<u8>, cpui::Error> {
    let whole = format!("# {title}\n\n{note}\n\n---\n\n{source}");
    let mut press = Press::new(SCALE)?;
    let mut prose = Prose::default();
    prose.set(&mut press, &whole, PAGE.0 - 2.0 * MARGIN);
    let said = prose.said();
    let mut target = Offscreen::with_fonts(PAGE.0, PAGE.1, SCALE, &look::fonts())?;
    let mut context = Context::new(look::theme(false));
    context.set_text_antialias(TextAntialias::Grayscale);
    let mut view = View { prose, from: 0.0, number: 1 };
    let room = PAGE.1 - 2.0 * MARGIN;
    let mut pages = Vec::new();
    while view.from < view.prose.height && pages.len() < MOST {
        context.frame(&mut target, &mut view);
        let shot = target.snapshot();
        let width = shot.width as usize;
        let mut ink: Vec<u8> = shot.pixels.iter().map(|pixel| darkness(*pixel)).collect();
        let left = view.prose.height - view.from;
        let (end, next) = if left <= room { (room, left) } else { cut(&ink, width, room) };
        // What goes to the next page.
        let row = |y: f32| ((MARGIN + y) * SCALE).round() as usize * width;
        ink[row(end)..row(room)].fill(0);
        let here = view.from..if left <= room { f32::INFINITY } else { view.from + next };
        let words = said.iter().filter(|(y, _)| here.contains(&(y + LINE / 2.0)));
        let words = words.map(|(y, line)| (y - view.from, line.as_str())).collect::<Vec<_>>();
        pages.push(Page { width, ink, words: hidden(&words) });
        view.from += next;
        view.number += 1;
    }
    Ok(bind(title, &pages))
}

struct View {
    prose: Prose,
    from: f32,
    number: usize,
}

impl App for View {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.custom_area(0, Sizing::FILL, Sizing::FILL);
    }

    fn paint(&mut self, _: u32, frame: &mut Frame<'_>, _: Rect) {
        let at = Rect::new(MARGIN, MARGIN - self.from, PAGE.0 - 2.0 * MARGIN, self.prose.height);
        self.prose.draw(frame, at, PAGE.1);
        for margin in [0.0, PAGE.1 - MARGIN] {
            frame.rect(Rect::new(0.0, margin, PAGE.0, MARGIN), look::VOID);
        }
        let setting = Setting { kind: cpui::FontKind::Ui, size: 12.0, line_height: 18.0, balance: false };
        let number = Paragraph::layout(frame, &self.number.to_string(), setting, 100.0);
        let at = ((PAGE.0 - number.width) / 2.0, PAGE.1 - MARGIN / 2.0 - 9.0);
        number.draw(frame, at, look::SOFT, Rect::new(0.0, 0.0, PAGE.0, PAGE.1));
    }
}

/// How dark that point is on paper, from nothing to 255.
fn darkness(pixel: u32) -> u8 {
    let light = ((pixel >> 16 & 0xff) * 2 + (pixel >> 8 & 0xff) * 5 + (pixel & 0xff)) / 8;
    (light.saturating_sub(4) * 255 / (LIGHTEST - 4)).min(255) as u8
}

/// Where a page that goes on ends, and where the next one begins: in the widest blank of its last
/// quarter, which is between two paragraphs rather than two lines, and before a title rather than after.
fn cut(ink: &[u8], width: usize, room: f32) -> (f32, f32) {
    let row = |y: f32| ((MARGIN + y) * SCALE).round() as usize;
    let (first, last) = (row(room * 0.75), row(room));
    let blank = |y: usize| ink[y * width..(y + 1) * width].iter().all(|dot| *dot < 4);
    let (mut best, mut run) = ((0, last, last), 0);
    for y in first..=last {
        if y < last && blank(y) {
            run += 1;
            continue;
        }
        if run > 3 && run >= best.0 {
            best = (run, y - run, y);
        }
        run = 0;
    }
    let back = |row: usize| row as f32 / SCALE - MARGIN;
    (back(best.1 + (best.2 - best.1).min(2)), back(best.2))
}

struct Page {
    width: usize,
    ink: Vec<u8>,
    words: String,
}

/// The words of a page where they are seen, drawn with nothing.
fn hidden(lines: &[(f32, &str)]) -> String {
    let scale = POINTS.0 / PAGE.0;
    let mut out = String::from("BT 3 Tr /F 12.5 Tf\n");
    for (y, line) in lines {
        let up = POINTS.1 - (MARGIN + y + 20.0) * scale;
        let _ = write!(out, "1 0 0 1 {:.1} {up:.1} Tm <", MARGIN * scale);
        for unit in line.encode_utf16() {
            let _ = write!(out, "{unit:04X}");
        }
        out.push_str("> Tj\n");
    }
    out.push_str("ET\n");
    out
}

/// `text` over as many lines as it takes on the page, about.
pub fn spread(text: &str, y: f32, height: f32) -> Vec<(f32, String)> {
    let rows: Vec<&str> = text.lines().filter(|row| !row.trim().is_empty()).collect();
    let room = ((height / LINE).round() as usize).max(rows.len()).max(1);
    let letters: usize = rows.iter().map(|row| row.len()).sum();
    let mut lines: Vec<String> = Vec::new();
    for row in &rows {
        let most = (letters / room).max(40) + 12;
        let mut line = String::new();
        for word in row.split_whitespace() {
            if !line.is_empty() && line.len() + word.len() > most {
                lines.push(std::mem::take(&mut line) + " ");
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        lines.push(line);
    }
    let step = height / lines.len().max(1) as f32;
    lines.into_iter().enumerate().map(|(i, line)| (y + step * i as f32, line)).collect()
}

/// Puts the pages in a file.
fn bind(title: &str, pages: &[Page]) -> Vec<u8> {
    let mut book = Book { out: b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec(), places: Vec::new() };
    let sheets: Vec<_> = (0..pages.len()).map(|i| format!("{} 0 R", FIRST + i * 3)).collect();
    book.object("<< /Type /Catalog /Pages 2 0 R /Info 3 0 R >>");
    book.object(&format!("<< /Type /Pages /Count {} /Kids [{}] >>", pages.len(), sheets.join(" ")));
    let title: String = title.encode_utf16().map(|unit| format!("{unit:04X}")).collect();
    book.object(&format!("<< /Title <FEFF{title}> /Producer (QuickNote) >>"));
    // A font that says which letters are there, without any shape: nothing of it is seen.
    book.object(
        "<< /Type /Font /Subtype /Type0 /BaseFont /Helvetica /Encoding /Identity-H \
         /DescendantFonts [5 0 R] /ToUnicode 7 0 R >>",
    );
    book.object(
        "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Helvetica /CIDToGIDMap /Identity /DW 500 \
         /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor 6 0 R >>",
    );
    book.object(
        "<< /Type /FontDescriptor /FontName /Helvetica /Flags 4 /FontBBox [0 -200 1000 900] \
         /ItalicAngle 0 /Ascent 900 /Descent -200 /CapHeight 700 /StemV 80 >>",
    );
    book.stream("", letters().as_bytes());
    for (i, page) in pages.iter().enumerate() {
        let at = FIRST + i * 3;
        let (w, h) = POINTS;
        book.object(&format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Contents {} 0 R \
             /Resources << /Font << /F 4 0 R >> /XObject << /I {} 0 R >> >> >>",
            at + 1,
            at + 2
        ));
        let drawn = format!("q {w} 0 0 {h} 0 0 cm /I Do Q\n{}", page.words);
        book.stream("", drawn.as_bytes());
        let (width, height) = (page.width, page.ink.len() / page.width);
        let settings = format!(
            "/Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /DeviceGray \
             /BitsPerComponent 8 /Decode [1 0] \
             /DecodeParms << /Predictor 15 /Colors 1 /BitsPerComponent 8 /Columns {width} >>"
        );
        book.stream(&settings, &filtered(&page.ink, width));
    }
    book.close()
}

/// The number of the first page in the file.
const FIRST: usize = 8;

/// Each row as what changes from the one above, which takes far less room.
fn filtered(ink: &[u8], width: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(ink.len() + ink.len() / width);
    for (y, row) in ink.chunks_exact(width).enumerate() {
        out.push(if y == 0 { 0 } else { 2 });
        for (x, dot) in row.iter().enumerate() {
            let above = if y == 0 { 0 } else { ink[(y - 1) * width + x] };
            out.push(dot.wrapping_sub(above));
        }
    }
    out
}

/// Each number of the font is the letter of that number.
fn letters() -> String {
    let mut out = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    for block in (0..256).collect::<Vec<_>>().chunks(100) {
        let _ = writeln!(out, "{} beginbfrange", block.len());
        for high in block {
            let _ = writeln!(out, "<{high:02X}00> <{high:02X}FF> <{high:02X}00>");
        }
        out.push_str("endbfrange\n");
    }
    out.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    out
}

struct Book {
    out: Vec<u8>,
    places: Vec<usize>,
}

impl Book {
    fn begin(&mut self) {
        self.places.push(self.out.len());
        self.out.extend(format!("{} 0 obj\n", self.places.len()).bytes());
    }

    fn object(&mut self, text: &str) {
        self.begin();
        self.out.extend(text.bytes());
        self.out.extend(b"\nendobj\n");
    }

    fn stream(&mut self, settings: &str, bytes: &[u8]) {
        let bytes = miniz_oxide::deflate::compress_to_vec_zlib(bytes, 6);
        self.begin();
        let head = format!("<< /Length {} /Filter /FlateDecode {settings} >>\nstream\n", bytes.len());
        self.out.extend(head.bytes());
        self.out.extend(bytes);
        self.out.extend(b"\nendstream\nendobj\n");
    }

    fn close(mut self) -> Vec<u8> {
        let (start, count) = (self.out.len(), self.places.len() + 1);
        let mut end = format!("xref\n0 {count}\n0000000000 65535 f \n");
        for place in &self.places {
            let _ = writeln!(end, "{place:010} 00000 n ");
        }
        let _ =
            write!(end, "trailer\n<< /Size {count} /Root 1 0 R /Info 3 0 R >>\nstartxref\n{start}\n%%EOF\n");
        self.out.extend(end.bytes());
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_ends_in_its_widest_blank() {
        let (width, rows) = (4, (PAGE.1 * SCALE) as usize + 1);
        let mut ink = vec![200_u8; width * rows];
        let room = PAGE.1 - 2.0 * MARGIN;
        let row = |y: f32| ((MARGIN + y) * SCALE).round() as usize;
        ink[row(700.0) * width..row(730.0) * width].fill(0);
        ink[row(800.0) * width..row(834.0) * width].fill(0);
        ink[row(900.0) * width..row(910.0) * width].fill(0);
        let (end, next) = cut(&ink, width, room);
        assert!((end - 801.0).abs() < 1.5 && (next - 834.0).abs() < 1.0, "{end} {next}");
        // Nowhere to cut: at the bottom, rather than never.
        let (end, next) = cut(&vec![200; width * rows], width, room);
        assert!((end - room).abs() < 1.0 && (next - room).abs() < 1.0, "{end} {next}");
    }

    #[test]
    fn every_word_is_under_the_picture_once() {
        let text = "Une phrase assez longue pour prendre deux lignes sur la page, et même un peu plus.\nFin";
        let lines = spread(text, 100.0, 84.0);
        let whole: String = lines.iter().map(|(_, line)| line.trim().to_string() + " ").collect();
        assert_eq!(whole.split_whitespace().count(), text.split_whitespace().count());
        assert!(lines.iter().all(|(y, _)| (100.0..184.0).contains(y)), "{lines:?}");
        assert_eq!(spread("", 0.0, 10.0), []);
    }

    #[test]
    fn a_long_course_takes_several_pages() {
        let part = |i: usize| {
            let words =
                "La **limite** d'une fonction se lit sur sa courbe, quand on s'en approche. ".repeat(6);
            let formula = r"$$\frac{f(a+h) - f(a)}{h} \to \sqrt{\frac{x^2 + 1}{y}}$$";
            let table = "| Fonction | Dérivée |\n|---|---|\n| $x^2$ | $2x$ |\n| $\\ln x$ | $1/x$ |";
            format!(
                "## Partie {i}\n\n{words}\n\n{formula}\n\n{table}\n\n```\nlet a = {i};\nlet b = a;\n```\n"
            )
        };
        let source = (1..=14).map(part).collect::<Vec<_>>().join("\n");
        let begun = std::time::Instant::now();
        let book = pdf("Un long cours", "Maths", &source).unwrap();
        println!("{:?} for {} KB", begun.elapsed(), book.len() / 1024);
        if let Ok(folder) = std::env::var("CAPTURES") {
            std::fs::write(format!("{folder}/long.pdf"), &book).unwrap();
        }
        let text = String::from_utf8_lossy(&book);
        let pages =
            text.split("/Count ").nth(1).unwrap().split(' ').next().unwrap().parse::<usize>().unwrap();
        assert!((5..12).contains(&pages), "{pages} pages");
    }

    #[test]
    fn the_file_says_where_everything_is() {
        let page = || Page { width: 2, ink: vec![0, 255, 9, 9], words: hidden(&[(0.0, "é")]) };
        let book = bind("Été", &[page(), page()]);
        let text = String::from_utf8_lossy(&book);
        assert!(text.contains("/Count 2 /Kids [8 0 R 11 0 R]") && text.contains("/Title <FEFF00C9007400E9>"));
        let start: usize =
            text.rsplit("startxref\n").next().unwrap().lines().next().unwrap().parse().unwrap();
        assert!(book[start..].starts_with(b"xref\n0 14\n"));
        let place = |i: usize| {
            let line = start + "xref\n0 14\n".len() + i * 20;
            std::str::from_utf8(&book[line..line + 10]).unwrap().parse::<usize>().unwrap()
        };
        assert!((1..14).all(|i| book[place(i)..].starts_with(format!("{i} 0 obj").as_bytes())));
    }
}
