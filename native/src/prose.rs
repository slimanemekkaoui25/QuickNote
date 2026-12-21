//! A whole answer as a model writes it: titles, lists, tables, code and formulas on their own
//! lines, over the paragraphs of [`crate::rich`].

use cpui::{Color, FontKind, Frame, Rect};

use crate::cite;
use crate::look;
use crate::paper::spread;
use crate::rich::{Paragraph, Press, Setting, spoken};

#[derive(Debug, Clone, PartialEq)]
enum Block {
    Title(usize, String),
    Words(String),
    List(Vec<Entry>),
    Table {
        columns: Vec<Side>,
        rows: Vec<Vec<String>>,
    },
    Quote(String),
    Code(String),
    Rule,
    /// Text read off a page, kept as it is.
    Plain(String),
}

#[derive(Debug, Clone, PartialEq)]
struct Entry {
    depth: usize,
    /// « 2. », or nothing for a point.
    mark: String,
    text: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Side {
    Left,
    Middle,
    Right,
}

// ---------------------------------------------------------------------------------- Reading --

fn read(source: &str) -> Vec<Block> {
    read_with(source, " ")
}

/// The same, with what goes between two lines of one paragraph: a space, or a new line for a page
/// whose lines are where they were on paper.
fn read_with(source: &str, between: &str) -> Vec<Block> {
    let source = source.replace("\r\n", "\n");
    let mut lines: Vec<&str> = source.lines().collect();
    // The start of an entry whose first word has not come yet.
    if lines.last().is_some_and(|line| matches!(line.trim(), "-" | "*" | "+" | "•")) {
        lines.pop();
    }
    let mut blocks = Vec::new();
    let mut at = 0;
    while let Some(&line) = lines.get(at) {
        let trimmed = line.trim();
        at += 1;
        if trimmed.is_empty() {
            continue;
        }
        if let Some(language) = trimmed.strip_prefix("```") {
            let end = lines[at..].iter().position(|line| line.trim().starts_with("```"));
            let inside = &lines[at..end.map_or(lines.len(), |end| at + end)];
            at = (at + inside.len() + 1).min(lines.len());
            match language.trim() {
                // Some models put the whole answer in there.
                "markdown" | "md" => blocks.extend(read_with(&inside.join("\n"), between)),
                _ => blocks.push(Block::Code(inside.join("\n"))),
            }
            continue;
        }
        let (mark, bare) = unmarked(trimmed);
        if let Some((open, close)) = opening(bare) {
            let open = mark.len() + open;
            // Until it is closed, or to the next empty line if it never is.
            let rest = &lines[at - 1..];
            let body =
                |i: usize, line: &str| if i == 0 { line.trim()[open..].into() } else { String::from(line) };
            let last = rest.iter().enumerate().position(|(i, line)| body(i, line).contains(&close));
            let last = last.or_else(|| rest.iter().position(|line| line.trim().is_empty()));
            let taken = last.map_or(rest.len(), |last| last + 1);
            let whole = rest[..taken].join("\n").trim().to_string();
            at += taken - 1;
            let environment = bare.starts_with("\\begin");
            blocks.push(Block::Words(if environment { between_signs(&whole, equation) } else { whole }));
            continue;
        }
        if let Some((columns, rows)) = table(&lines[at - 1..]) {
            at += rows.len();
            blocks.push(Block::Table { columns, rows });
            continue;
        }
        let level = trimmed.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&level) && trimmed[level..].starts_with(' ') {
            let title = trimmed[level..].trim().trim_end_matches('#').trim_end();
            blocks.push(Block::Title(level, title.into()));
            continue;
        }
        if let Some(quoted) = trimmed.strip_prefix('>') {
            let mut words = vec![quoted.trim()];
            while let Some(more) = lines.get(at).and_then(|line| line.trim().strip_prefix('>')) {
                words.push(more.trim());
                at += 1;
            }
            blocks.push(Block::Quote(words.join("\n")));
            continue;
        }
        if rule(trimmed) {
            blocks.push(Block::Rule);
            continue;
        }
        if let Some(first) = entry(line) {
            let mut entries = vec![first];
            while let Some(&line) = lines.get(at) {
                if let Some(entry) = entry(line) {
                    entries.push(entry);
                } else if line.trim().is_empty() {
                    // An empty line between two entries does not end the list.
                    if lines.get(at + 1).and_then(|line| entry(line)).is_none() {
                        break;
                    }
                } else if line.starts_with("  ") && !starts(&lines, at) {
                    let last = entries.last_mut().expect("it has the first one");
                    last.text.push(' ');
                    last.text.push_str(line.trim());
                } else {
                    break;
                }
                at += 1;
            }
            let least = entries.iter().map(|entry| entry.depth).min().unwrap_or(0);
            entries.iter_mut().for_each(|entry| entry.depth = ((entry.depth - least) / 2).min(3));
            blocks.push(Block::List(entries));
            continue;
        }
        if equals(bare) {
            blocks.push(Block::Words(between_signs(trimmed, str::to_string)));
            continue;
        }
        let mut words = vec![trimmed];
        while let Some(&line) = lines.get(at) {
            if line.trim().is_empty() || starts(&lines, at) || equals(unmarked(line.trim()).1) {
                break;
            }
            words.push(line.trim());
            at += 1;
        }
        blocks.push(Block::Words(words.join(between)));
    }
    blocks
}

/// Whether a page was written down in Markdown by what read it, as the AIs do. The text of most
/// files has no such mark, and is better left as it is.
fn formatted(text: &str) -> bool {
    let lines: Vec<&str> = text.lines().collect();
    let point = |line: &&str| line.trim_start().starts_with("- ") && entry(line).is_some();
    (0..lines.len()).any(|at| {
        let line = lines[at].trim();
        let level = line.chars().take_while(|c| *c == '#').count();
        let title = (1..=6).contains(&level) && line[level..].starts_with(' ');
        let bold = line.split("**").nth(1).is_some_and(|inside| {
            line.matches("**").count() > 1 && !inside.is_empty() && inside.trim() == inside
        });
        let points = point(&lines[at]) && lines.get(at + 1).is_some_and(point);
        title || bold || points || opening(line).is_some() || formula(line) || table(&lines[at..]).is_some()
    })
}

/// Whether a formula is between its signs on this line. Prices have the same sign, and no more.
fn formula(line: &str) -> bool {
    if line.contains("\\(") && line.contains("\\)") {
        return true;
    }
    let mut parts = line.split('$').skip(1);
    let closed = line.matches('$').count() / 2;
    (0..closed).any(|_| {
        let inside = parts.next().unwrap_or_default();
        parts.next();
        let letter = inside.chars().count() <= 2 && inside.chars().any(char::is_alphabetic);
        !inside.is_empty()
            && inside.trim() == inside
            && (letter || inside.contains(['\\', '^', '_', '=', '<', '>']))
    })
}

/// The mark of a passage that starts a line, and the line after it.
fn unmarked(line: &str) -> (&str, &str) {
    let length = line.starts_with(cite::OPEN).then(|| line.find(cite::NUMBERED)).flatten();
    line.split_at(length.map_or(0, |at| at + cite::NUMBERED.len_utf8()))
}

/// A formula written without its signs gets them, inside the marks of a passage if it has some.
fn between_signs(source: &str, bare: fn(&str) -> String) -> String {
    let (mark, formula) = unmarked(source);
    let (formula, end) = match formula.strip_suffix(cite::SHUT) {
        Some(formula) => (formula, cite::SHUT.to_string()),
        None => (formula, String::new()),
    };
    format!("{mark}$${}$${end}", bare(formula))
}

/// Whether something else than words starts there.
fn starts(lines: &[&str], at: usize) -> bool {
    let trimmed = lines[at].trim();
    let (_, bare) = unmarked(trimmed);
    let title = trimmed.trim_start_matches('#');
    trimmed.starts_with("```")
        || trimmed.starts_with('>')
        || (title.len() < trimmed.len() && title.starts_with(' '))
        || opening(bare).is_some()
        || named(bare)
        || rule(trimmed)
        || entry(lines[at]).is_some()
        || table(&lines[at..]).is_some()
}

/// « **Solution :** … »: the models put several of them one under the other.
fn named(line: &str) -> bool {
    let name = line.strip_prefix("**").and_then(|rest| rest.split_once("**"));
    name.is_some_and(|(name, after)| name.trim_end().ends_with(':') || after.trim_start().starts_with(':'))
}

/// How long what opens the formula on this line is, and what closes it.
fn opening(line: &str) -> Option<(usize, String)> {
    if line.starts_with("$$") {
        return Some((2, "$$".into()));
    }
    if line.starts_with("\\[") {
        return Some((2, "\\]".into()));
    }
    let name = line.strip_prefix("\\begin{")?.split_once('}')?.0;
    Some((7, format!("\\end{{{name}}}")))
}

/// An environment that only numbers its lines is what it holds.
fn equation(source: &str) -> String {
    ["equation*", "equation"].iter().fold(source.to_string(), |source, name| {
        source.replace(&format!("\\begin{{{name}}}"), "").replace(&format!("\\end{{{name}}}"), "")
    })
}

fn rule(line: &str) -> bool {
    line.len() >= 3 && ['-', '*', '_'].iter().any(|mark| line.chars().all(|c| c == *mark))
}

fn entry(line: &str) -> Option<Entry> {
    let text = line.trim_start();
    let depth = line[..line.len() - text.len()].chars().map(|c| if c == '\t' { 4 } else { 1 }).sum();
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let (mark, text) = match text.strip_prefix(['-', '*', '+', '•']) {
        Some(text) => (String::new(), text),
        None if (1..4).contains(&digits) => {
            (format!("{}.", &text[..digits]), text[digits..].strip_prefix(['.', ')'])?)
        }
        None => return None,
    };
    let text = text.strip_prefix([' ', '\u{a0}', '\t'])?.trim();
    (!text.is_empty()).then(|| Entry { depth, mark, text: text.into() })
}

/// A table that starts at the first line: how its columns are set, and its rows, titles first. Its
/// second line is not among them.
fn table(lines: &[&str]) -> Option<(Vec<Side>, Vec<Vec<String>>)> {
    let (titles, under) = (lines.first()?, lines.get(1)?);
    if !titles.contains('|') || !under.contains('-') {
        return None;
    }
    let side = |cell: &String| {
        let dashes = cell.trim_matches(':');
        let (left, right) = (cell.starts_with(':'), cell.ends_with(':'));
        (dashes.len() >= 2 && dashes.chars().all(|c| c == '-')).then_some(match (left, right) {
            (true, true) => Side::Middle,
            (false, true) => Side::Right,
            _ => Side::Left,
        })
    };
    let columns: Vec<Side> = cells(under).iter().map(side).collect::<Option<_>>()?;
    let titles = cells(titles);
    if titles.len() < 2 || titles.len() != columns.len() {
        return None;
    }
    let mut rows = vec![titles];
    for line in lines[2..].iter().take_while(|line| line.contains('|')) {
        let mut row = cells(line);
        row.resize(columns.len(), String::new());
        rows.push(row);
    }
    Some((columns, rows))
}

/// A bar inside a formula or after a `\` does not end a cell.
fn cells(line: &str) -> Vec<String> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = line.strip_suffix('|').filter(|line| !line.ends_with('\\')).unwrap_or(line);
    let closed = line.matches('$').count() % 2 == 0;
    let (mut out, mut cell, mut formula) = (Vec::new(), String::new(), false);
    let mut letters = line.chars().peekable();
    while let Some(c) = letters.next() {
        formula ^= closed && c == '$';
        match c {
            '\\' if letters.peek() == Some(&'|') && !formula => cell.extend(letters.next()),
            '|' if !formula => out.push(std::mem::take(&mut cell)),
            c => cell.push(c),
        }
    }
    out.push(cell);
    out.iter().map(|cell| cell.trim().into()).collect()
}

/// A formula alone on its line, without its signs.
fn equals(line: &str) -> bool {
    const WORDS: [&str; 14] = [
        "alors", "avec", "car", "dans", "donc", "est", "et", "les", "ou", "pour", "si", "soit", "sont", "une",
    ];
    const COMMANDS: [&str; 9] =
        ["\\frac", "\\sqrt", "\\lim", "\\sum", "\\int", "\\cdot", "\\to", "\\approx", "\\times"];
    if line.contains(['$', '|', '`', '«', '"']) || line.contains("://") || line.contains("**") {
        return false;
    }
    let mut words = line.split(|c: char| !c.is_alphabetic());
    COMMANDS.iter().any(|command| line.contains(command))
        && !words.any(|word| WORDS.contains(&word.to_lowercase().as_str()))
        && !line.contains("\\(")
        && !line.ends_with(['.', ':', ';'])
        && line.split_whitespace().count() <= 24
}

// ----------------------------------------------------------------------------------- Laying --

const WORDS: Setting = Setting { kind: FontKind::Ui, size: 17.0, line_height: 28.0, balance: false };
/// How far the words of a list are from its side, at each depth.
const STEP: f32 = 26.0;

enum Part {
    Words { words: Paragraph, at: (f32, f32), soft: bool },
    Plate(Rect),
    Line(Rect, f32),
}

struct Laid {
    block: Block,
    y: f32,
    height: f32,
    parts: Vec<Part>,
}

/// A word of a text: where it is, what it says, and its block, its part and its line.
#[derive(Debug, Clone)]
pub struct Spot {
    pub rect: Rect,
    pub text: String,
    pub row: (usize, usize, usize),
}

/// The colors of a text: its ink, that of what is said aside, and that of the plates and rules.
#[derive(Debug, Clone, Copy)]
pub struct Inks {
    pub ink: Color,
    pub soft: Color,
    pub base: Color,
}

impl Inks {
    /// Light on the dark of the window.
    pub fn screen() -> Inks {
        Inks { ink: look::CREAM.alpha(0.92), soft: look::PALE, base: look::CREAM }
    }
}

/// An answer laid out to a width.
#[derive(Default)]
pub struct Prose {
    pub height: f32,
    width: f32,
    laid: Vec<Laid>,
}

impl Prose {
    /// Lays `source` out again, all but the blocks that were already there: only the end of an
    /// answer changes while it is being written.
    pub fn set(&mut self, press: &mut Press, source: &str, width: f32) {
        self.set_blocks(press, read(source), width);
    }

    /// Lays out text read off a page: its titles, lists and formulas when it was written down with
    /// them, its lines where they were. Without any, it is left as it is.
    pub fn set_page(&mut self, press: &mut Press, text: &str, width: f32) {
        let text = text.trim();
        let blocks = if formatted(text) { read_with(text, "\n") } else { vec![Block::Plain(text.into())] };
        self.set_blocks(press, blocks, width);
    }

    fn set_blocks(&mut self, press: &mut Press, blocks: Vec<Block>, width: f32) {
        let mut before = std::mem::take(&mut self.laid);
        if self.width != width {
            before.clear();
        }
        self.width = width;
        self.laid = press.run(move |frame| {
            let (mut before, mut same) = (before.into_iter(), true);
            let lay = |block: Block| {
                let kept = before.next().filter(|laid| same && laid.block == block);
                same = kept.is_some();
                kept.unwrap_or_else(|| {
                    let mut sheet = Sheet { frame, parts: Vec::new(), width, y: 0.0 };
                    sheet.block(&block);
                    Laid { height: sheet.y, parts: sheet.parts, y: 0.0, block }
                })
            };
            blocks.into_iter().map(lay).collect::<Vec<_>>()
        });
        self.height = 0.0;
        let mut last = None;
        for Laid { block, y, height, .. } in &mut self.laid {
            let gap = match (last, &*block) {
                (None, _) => 0.0,
                (Some(true), _) => 10.0,
                (_, Block::Title(1 | 2, _)) => 34.0,
                (_, Block::Title(..)) => 26.0,
                _ => 16.0,
            };
            *y = self.height + gap;
            self.height = *y + *height;
            last = Some(matches!(block, Block::Title(..)));
        }
    }

    /// `room` is how tall the window is: what is out of it is not drawn.
    pub fn draw(&self, frame: &mut Frame<'_>, rect: Rect, room: f32) {
        self.draw_tinted(frame, rect, room, Inks::screen(), &|_, _, color| color);
    }

    /// Draws it in `inks`, each piece in the color `tint` makes of its own for the passage it rests
    /// on, from 1, and whether it is the number of that passage.
    pub fn draw_tinted(
        &self,
        frame: &mut Frame<'_>,
        rect: Rect,
        room: f32,
        inks: Inks,
        tint: &dyn Fn(u8, bool, Color) -> Color,
    ) {
        let Inks { ink, soft: aside, base } = inks;
        for Laid { y, height, parts, .. } in &self.laid {
            let top = rect.y + y;
            if top > room || top + height < 0.0 {
                continue;
            }
            for part in parts {
                match part {
                    Part::Words { words, at, soft } => {
                        let at = (rect.x + at.0, top + at.1);
                        let own = if *soft { aside } else { ink };
                        words.draw_tinted(frame, at, &|cite, badge| tint(cite, badge, own), rect);
                        words.underline(frame, at, base.alpha(0.4));
                    }
                    Part::Plate(plate) => {
                        let plate = Rect::new(rect.x + plate.x, top + plate.y, plate.w, plate.h);
                        frame.rounded(plate, 10.0, base.alpha(0.06));
                    }
                    Part::Line(line, alpha) => {
                        let line = Rect::new(rect.x + line.x, (top + line.y).round(), line.w, line.h);
                        frame.rect(line, Color::alpha(base, *alpha));
                    }
                }
            }
        }
    }

    /// Where the words that rest on each passage are, line by line: the number of the passage,
    /// from 1, and a rect from the top left of the whole.
    pub fn cited(&self) -> Vec<(u8, Rect)> {
        self.placed(Paragraph::cited)
    }

    /// Where the number of each passage is shown.
    pub fn badges(&self) -> Vec<(u8, Rect)> {
        self.placed(Paragraph::badges)
    }

    fn placed(&self, of: fn(&Paragraph) -> Vec<(u8, Rect)>) -> Vec<(u8, Rect)> {
        let mut found = Vec::new();
        for laid in &self.laid {
            for part in &laid.parts {
                let Part::Words { words, at, .. } = part else { continue };
                let moved = |(cite, rect): (u8, Rect)| {
                    (cite, Rect::new(rect.x + at.0, rect.y + laid.y + at.1, rect.w, rect.h))
                };
                found.extend(of(words).into_iter().map(moved));
            }
        }
        found
    }

    /// Each word, from the top left of the whole, to choose a passage with the pointer.
    pub fn spots(&self) -> Vec<Spot> {
        let mut found = Vec::new();
        for (block, laid) in self.laid.iter().enumerate() {
            for (part, placed) in laid.parts.iter().enumerate() {
                let Part::Words { words, at, .. } = placed else { continue };
                for (rect, text, line) in words.spots() {
                    let rect = Rect::new(rect.x + at.0, rect.y + laid.y + at.1, rect.w, rect.h);
                    found.push(Spot { rect, text, row: (block, part, line) });
                }
            }
        }
        found
    }

    /// Its words line by line, and about how far down each is.
    pub fn said(&self) -> Vec<(f32, String)> {
        self.laid.iter().flat_map(|laid| spread(&told(&laid.block), laid.y, laid.height)).collect()
    }

    /// Where the link at a point of the answer leads.
    pub fn link(&self, (x, y): (f32, f32)) -> Option<&str> {
        let laid = self.laid.iter().find(|laid| (laid.y..laid.y + laid.height).contains(&y))?;
        laid.parts.iter().find_map(|part| {
            let Part::Words { words, at, .. } = part else { return None };
            let point = (x - at.0, y - laid.y - at.1);
            words.links().into_iter().find(|(rect, _)| rect.contains(point.0, point.1)).map(|(_, to)| to)
        })
    }
}

/// Where a block is being laid out, from its top down.
struct Sheet<'s, 'f> {
    frame: &'s mut Frame<'f>,
    parts: Vec<Part>,
    width: f32,
    y: f32,
}

impl Sheet<'_, '_> {
    fn words(&mut self, text: &str, setting: Setting, x: f32, soft: bool) {
        let words = Paragraph::layout(self.frame, text, setting, self.width - x);
        let at = (x, self.y);
        self.y += words.height;
        self.parts.push(Part::Words { words, at, soft });
    }

    fn block(&mut self, block: &Block) {
        match block {
            Block::Title(level, text) => {
                let serif =
                    |size, line_height| Setting { kind: look::display(), size, line_height, balance: true };
                match level {
                    1 => self.words(text, serif(30.0, 38.0), 0.0, false),
                    2 => self.words(text, serif(26.0, 34.0), 0.0, false),
                    3 => self.words(text, serif(22.0, 30.0), 0.0, false),
                    _ => self.words(&format!("**{}**", text.replace("**", "")), WORDS, 0.0, false),
                }
            }
            Block::Words(text) => self.words(text, WORDS, 0.0, false),
            Block::Plain(text) => {
                let words = Paragraph::literal(self.frame, text, WORDS, self.width);
                let at = (0.0, self.y);
                self.y += words.height;
                self.parts.push(Part::Words { words, at, soft: false });
            }
            Block::List(entries) => self.list(entries),
            Block::Quote(text) => {
                self.words(text, WORDS, 22.0, true);
                self.parts.push(Part::Line(Rect::new(0.0, 0.0, 2.0, self.y), 0.3));
            }
            Block::Code(text) => {
                let words = Paragraph::verbatim(self.frame, text, 14.5, 22.0, self.width - 32.0);
                let height = words.height.max(22.0) + 28.0;
                self.parts.push(Part::Plate(Rect::new(0.0, 0.0, self.width, height)));
                self.parts.push(Part::Words { words, at: (16.0, 14.0), soft: true });
                self.y = height;
            }
            Block::Rule => {
                self.parts.push(Part::Line(Rect::new(0.0, 8.0, self.width, 1.0), 0.16));
                self.y = 17.0;
            }
            Block::Table { columns, rows } => self.table(columns, rows),
        }
    }

    fn list(&mut self, entries: &[Entry]) {
        for (i, entry) in entries.iter().enumerate() {
            if i > 0 {
                self.y += 6.0;
            }
            let x = STEP * entry.depth as f32;
            let mark = match (entry.mark.as_str(), entry.depth % 2) {
                ("", 0) => "•",
                ("", _) => "◦",
                (mark, _) => mark,
            };
            let words = Paragraph::layout(self.frame, mark, WORDS, STEP * 3.0);
            // A long number keeps its distance from the words.
            let indent = STEP.max(words.width + 8.0);
            self.parts.push(Part::Words { words, at: (x, self.y), soft: true });
            self.words(&entry.text, WORDS, x + indent, false);
        }
    }

    fn table(&mut self, columns: &[Side], rows: &[Vec<String>]) {
        const PAD: (f32, f32) = (14.0, 9.0);
        let setting = Setting { size: 15.5, line_height: 24.0, ..WORDS };
        let text = |row: usize, text: &String| match row == 0 && !text.is_empty() {
            true => format!("**{}**", text.replace("**", "")),
            false => text.clone(),
        };
        let mut widths = vec![0.0_f32; columns.len()];
        for (i, row) in rows.iter().enumerate() {
            for (cell, width) in row.iter().zip(&mut widths) {
                let whole = Paragraph::layout(self.frame, &text(i, cell), setting, f32::INFINITY);
                *width = width.max(whole.width.ceil() + 2.0 * PAD.0 + 1.0);
            }
        }
        let widths = share(&widths, self.width);
        let total = widths.iter().sum();
        for (i, row) in rows.iter().enumerate() {
            let (mut x, mut height) = (0.0, setting.line_height);
            for ((cell, width), side) in row.iter().zip(&widths).zip(columns) {
                let room = (width - 2.0 * PAD.0).max(1.0);
                let words = Paragraph::layout(self.frame, &text(i, cell), setting, room);
                let left = match side {
                    Side::Left => 0.0,
                    Side::Middle => (room - words.width) / 2.0,
                    Side::Right => room - words.width,
                };
                height = height.max(words.height);
                let at = (x + PAD.0 + left.max(0.0), self.y + PAD.1);
                self.parts.push(Part::Words { words, at, soft: false });
                x += width;
            }
            self.y += height + 2.0 * PAD.1;
            let alpha = if i == 0 { 0.3 } else { 0.1 };
            self.parts.push(Part::Line(Rect::new(0.0, self.y - 1.0, total, 1.0), alpha));
        }
    }
}

/// How wide each column gets: what it wants when there is room, and otherwise the wide ones share
/// what the narrow ones leave.
fn share(wanted: &[f32], room: f32) -> Vec<f32> {
    if wanted.iter().sum::<f32>() <= room {
        return wanted.into();
    }
    let mut widths = vec![None; wanted.len()];
    loop {
        let left = room - widths.iter().flatten().sum::<f32>();
        let part = left / widths.iter().filter(|width| width.is_none()).count().max(1) as f32;
        let mut settled = false;
        for (width, wanted) in widths.iter_mut().zip(wanted) {
            if width.is_none() && *wanted <= part {
                (*width, settled) = (Some(*wanted), true);
            }
        }
        if !settled {
            return widths.into_iter().map(|width| width.unwrap_or(part)).collect();
        }
    }
}

/// The words of an answer, for screen readers.
pub fn heard(source: &str) -> String {
    read(source).iter().map(told).filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n")
}

fn told(block: &Block) -> String {
    match block {
        Block::Title(_, text) | Block::Words(text) | Block::Quote(text) => spoken(text),
        Block::List(entries) => {
            entries.iter().map(|entry| spoken(&entry.text)).collect::<Vec<_>>().join("\n")
        }
        Block::Table { rows, .. } => {
            let row = |row: &Vec<String>| row.iter().map(|cell| spoken(cell)).collect::<Vec<_>>().join(", ");
            rows.iter().map(row).collect::<Vec<_>>().join("\n")
        }
        Block::Code(text) | Block::Plain(text) => text.clone(),
        Block::Rule => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Block {
        Block::Words(text.into())
    }

    #[test]
    fn each_kind_of_block_is_read() {
        let source = "## Les limites\nUne limite,\nc'est **simple**.\n\n> Attention\n> au signe\n\n---\n\
                      ```rust\nlet a = 1;\n\n```\nFin";
        let expected = [
            Block::Title(2, "Les limites".into()),
            words("Une limite, c'est **simple**."),
            Block::Quote("Attention\nau signe".into()),
            Block::Rule,
            Block::Code("let a = 1;\n".into()),
            words("Fin"),
        ];
        assert_eq!(read(source), expected);
        assert_eq!(read("```markdown\n# Titre\n```"), [Block::Title(1, "Titre".into())]);
        assert_eq!(read("**A** : un\n**B :** deux\n**gras** aussi").len(), 2);
        assert_eq!(read("#hashtag"), [words("#hashtag")]);
    }

    #[test]
    fn a_page_is_set_only_when_it_was_written_down_so() {
        let marked = [
            "# Chapitre 1 : Second degré",
            "Sommet de la parabole $(\\alpha ; \\beta)$",
            "Le produit ($P$ et $S$)",
            "- Factorisée\n- Développée",
            "Un mot **important** ici",
            "$$x^2$$",
            "| a | b |\n|---|---|\n| 1 | 2 |",
        ];
        for text in marked {
            assert!(formatted(text), "{text}");
        }
        let plain = [
            "",
            "Les plantes captent la lumière\ndu soleil",
            "Le stylo coûte 5 $ et le cahier 6 $ de plus",
            "Entre $5 et $6 par jour",
            "#hashtag et 2 ** 3",
            "- Bonjour, dit-il.\nIl s'en alla.",
            "L'un | l'autre",
            "Il reste 3 $",
        ];
        for text in plain {
            assert!(!formatted(text), "{text}");
        }
        let page = "[manuscrit]\nPremière Rappels\n\n# Second degré";
        let expected = [words("[manuscrit]\nPremière Rappels"), Block::Title(1, "Second degré".into())];
        assert_eq!(read_with(page, "\n"), expected, "its lines stay where they were");
    }

    #[test]
    fn lists_keep_their_numbers_and_depths() {
        let blocks = read("1. Un\n   - dedans\n\n2) Deux\n   et sa suite\n12. Douze\nAprès");
        let Block::List(entries) = &blocks[0] else { panic!("{blocks:?}") };
        let found: Vec<_> = entries.iter().map(|e| (e.depth, e.mark.as_str(), e.text.as_str())).collect();
        let expected =
            [(0, "1.", "Un"), (1, "", "dedans"), (0, "2.", "Deux et sa suite"), (0, "12.", "Douze")];
        assert_eq!(found, expected);
        assert_eq!(blocks[1], words("Après"));
        assert_eq!(read("- Un\n- "), read("- Un"), "the next one is not written yet");
        // A year, a subtraction and emphasis are no entries.
        for text in ["1789 est une date", "-3 est négatif", "*mot* seul"] {
            assert_eq!(read(text), [words(text)]);
        }
    }

    #[test]
    fn tables_are_read_whole() {
        let blocks = read("| Fonction | Dérivée |\n|:--|--:|\n| $|x|$ | a\\|b |\n| seule |\n\nFin");
        let Block::Table { columns, rows } = &blocks[0] else { panic!("{blocks:?}") };
        assert_eq!(columns, &[Side::Left, Side::Right]);
        assert_eq!(rows[1], ["$|x|$", "a|b"]);
        assert_eq!(rows[2], ["seule", ""]);
        assert_eq!(blocks[1], words("Fin"));
        assert_eq!(read("a | b\nc | d"), [words("a | b c | d")], "nothing under its titles");
    }

    #[test]
    fn formulas_alone_stand_out() {
        let display = [
            ("$$\nx^2\n$$\nFin", "$$\nx^2\n$$"),
            ("\\[ x^2 \\]\nFin", "\\[ x^2 \\]"),
            ("\\begin{align}\na &= b\n\\end{align}\nFin", "$$\\begin{align}\na &= b\n\\end{align}$$"),
            ("\\begin{equation}a\\end{equation}\nFin", "$$a$$"),
            ("f'(x) = \\frac{1}{x}\nFin", "$$f'(x) = \\frac{1}{x}$$"),
            // Not closed yet, or never: what follows is still read.
            ("$$x^2\n\nFin", "$$x^2"),
        ];
        for (source, formula) in display {
            assert_eq!(read(source), [words(formula), words("Fin")], "{source}");
        }
        assert_eq!(read("On a \\frac{1}{x} dans ce cas").len(), 1);
    }

    #[test]
    fn narrow_columns_keep_what_they_need() {
        assert_eq!(share(&[50.0, 60.0], 200.0), [50.0, 60.0]);
        assert_eq!(share(&[50.0, 400.0, 300.0], 250.0), [50.0, 100.0, 100.0]);
    }

    /// The end of an answer changes at each word: what is over it is not laid out again.
    #[test]
    fn writing_goes_on_under_what_is_there() {
        let mut press = Press::new(1.0).unwrap();
        let mut prose = Prose::default();
        prose.set(&mut press, "# Titre\n\nUn mot", 400.0);
        let (first, height) = (prose.laid[0].height, prose.height);
        prose.laid[0].height += 1000.0;
        prose.set(&mut press, "# Titre\n\nUn mot de plus, et [un lien](https://exemple.fr) au bout", 400.0);
        assert_eq!(prose.laid[0].height, first + 1000.0, "kept");
        assert!(prose.height > height + 999.0);
        let y = prose.laid[1].y + 14.0;
        let found: Vec<_> = (0..400).filter_map(|x| prose.link((x as f32, y))).collect();
        assert!(!found.is_empty() && found.iter().all(|link| *link == "https://exemple.fr"));
        prose.set(&mut press, "# Titre", 300.0);
        assert!(prose.height < 100.0);
    }
}
