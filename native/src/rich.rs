//! Text as the models write it: Markdown emphasis, code, lists and `$formulas$`, wrapped to a
//! width and drawn on one baseline per line.

use std::sync::Arc;

use cpui::{Color, Font, FontKind, FontWeight, Frame, Rect};

use crate::cite;
use crate::math::{Formula, MathBox};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Emphasis {
    bold: bool,
    italic: bool,
    code: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum Span {
    Text(String, Emphasis),
    Math {
        source: String,
        display: bool,
    },
    Link {
        words: String,
        address: String,
    },
    Break,
    /// What follows rests on a passage, numbered from 1, until a `Cite(0)`.
    Cite(u8),
    /// The number of the passage what was before rests on.
    Badge(u8),
}

/// Splits `source` into spans. Markers without their closing half stay as plain characters.
fn parse(source: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut plain = String::new();
    let mut emphasis = Emphasis::default();
    let mut rest = source;
    let mut line_start = true;

    fn flush(plain: &mut String, spans: &mut Vec<Span>, emphasis: Emphasis) {
        if !plain.is_empty() {
            spans.push(Span::Text(std::mem::take(plain), emphasis));
        }
    }
    /// What lies between `open` and the next `close`, and what follows.
    fn between<'s>(rest: &'s str, open: &str, close: &str) -> Option<(&'s str, &'s str)> {
        let body = rest.strip_prefix(open)?;
        let end = body.find(close)?;
        (end > 0).then(|| (&body[..end], &body[end + close.len()..]))
    }

    while let Some(c) = rest.chars().next() {
        if let Some(after) = rest.strip_prefix(cite::OPEN)
            && let Some((number, after)) = after.split_once(cite::NUMBERED)
        {
            flush(&mut plain, &mut spans, emphasis);
            spans.push(Span::Cite(number.parse().unwrap_or(0)));
            rest = after;
            continue;
        }
        if c == cite::BADGE || c == cite::SHUT {
            flush(&mut plain, &mut spans, emphasis);
            let open = spans.iter().rev().find_map(|span| match span {
                Span::Cite(number) => Some(*number),
                _ => None,
            });
            if let (cite::BADGE, Some(number)) = (c, open.filter(|number| *number > 0)) {
                spans.push(Span::Badge(number));
            }
            spans.push(Span::Cite(0));
            rest = &rest[c.len_utf8()..];
            continue;
        }
        if line_start {
            line_start = false;
            let trimmed = rest.trim_start_matches(' ');
            if let Some(item) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
                plain.push_str("•\u{a0}\u{a0}");
                rest = item;
                continue;
            }
        }
        let formula = between(rest, "$$", "$$")
            .or_else(|| between(rest, "\\[", "\\]"))
            .map(|found| (found, true))
            .or_else(|| between(rest, "\\(", "\\)").map(|found| (found, false)))
            .or_else(|| {
                // `5 $ et 6 $` is money: a formula touches both of its signs.
                let found = between(rest, "$", "$")?;
                let tight = !found.0.starts_with(' ') && !found.0.ends_with(' ');
                (tight && !found.0.contains('\n')).then_some((found, false))
            });
        if let Some(((body, after), display)) = formula {
            flush(&mut plain, &mut spans, emphasis);
            spans.push(Span::Math { source: body.trim().into(), display });
            rest = after;
            continue;
        }
        let word = !plain.chars().next_back().is_some_and(char::is_alphanumeric);
        if let Some((words, address, after)) = named(rest).or_else(|| bare(rest).filter(|_| word)) {
            flush(&mut plain, &mut spans, emphasis);
            spans.push(Span::Link { words, address });
            rest = after;
            continue;
        }
        if let Some((body, after)) = between(rest, "`", "`") {
            flush(&mut plain, &mut spans, emphasis);
            spans.push(Span::Text(body.into(), Emphasis { code: true, ..emphasis }));
            rest = after;
            continue;
        }
        if let Some(after) = rest.strip_prefix("**") {
            if emphasis.bold || after.contains("**") {
                flush(&mut plain, &mut spans, emphasis);
                emphasis.bold = !emphasis.bold;
                rest = after;
                continue;
            }
        } else if let Some(after) = rest.strip_prefix('*') {
            let opens = !after.starts_with([' ', '\n']) && after.contains('*');
            if emphasis.italic || opens {
                flush(&mut plain, &mut spans, emphasis);
                emphasis.italic = !emphasis.italic;
                rest = after;
                continue;
            }
        }
        rest = &rest[c.len_utf8()..];
        if c == '\n' {
            flush(&mut plain, &mut spans, emphasis);
            spans.push(Span::Break);
            line_start = true;
        } else {
            plain.push(c);
        }
    }
    flush(&mut plain, &mut spans, emphasis);
    spans
}

/// `[words](https://…)`, and what follows.
fn named(rest: &str) -> Option<(String, String, &str)> {
    let (words, after) = rest.strip_prefix('[')?.split_once(']')?;
    let after = after.strip_prefix('(')?;
    // An address may hold brackets of its own.
    let mut open = 0;
    let end = after.find(|c: char| {
        open += i32::from(c == '(') - i32::from(c == ')');
        open < 0 || c.is_whitespace()
    })?;
    let (address, after) = (&after[..end], after[end..].strip_prefix(')')?);
    (public(address) && !words.trim().is_empty() && !words.contains(['\n', '[']))
        .then(|| (words.trim().into(), address.into(), after))
}

/// An address written as it is, shown without what everyone skips.
fn bare(rest: &str) -> Option<(String, String, &str)> {
    if !rest.starts_with("http") {
        return None;
    }
    let stop = |c: char| c.is_whitespace() || "<>\"'[]{}".contains(c);
    let mut address = &rest[..rest.find(stop).unwrap_or(rest.len())];
    loop {
        let unopened = address.ends_with(')') && address.matches('(').count() < address.matches(')').count();
        let cut = address.ends_with(['.', ',', ';', ':', '!', '?', '…', '*']) || unopened;
        let Some((end, _)) = address.char_indices().next_back().filter(|_| cut) else { break };
        address = &address[..end];
    }
    let (_, shown) = address.split_once("://")?;
    let shown = shown.strip_prefix("www.").unwrap_or(shown);
    let shown = shown.strip_suffix('/').unwrap_or(shown);
    public(address).then(|| (shown.into(), address.into(), &rest[address.len()..]))
}

/// Whether an address is one of the web, and hides nothing: what stands before an `@` looks like
/// the name of a site and is not.
fn public(address: &str) -> bool {
    let rest = address.strip_prefix("https://").or_else(|| address.strip_prefix("http://"));
    let host = rest.map(|rest| &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())]);
    host.is_some_and(|host| !host.is_empty() && !host.contains('@'))
        && !address.contains(|c: char| c.is_control() || c == '\\')
}

/// How a paragraph is set.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Setting {
    pub kind: FontKind,
    pub size: f32,
    pub line_height: f32,
    /// Evens out the lines, for a few words set large.
    pub balance: bool,
}

#[derive(Debug, Clone)]
enum Piece {
    Word {
        text: String,
        font: Font,
        code: bool,
        link: Option<Arc<str>>,
    },
    Formula(MathBox),
    /// The number of a passage, raised after the words that rest on it.
    Badge {
        text: String,
        font: Font,
        size: f32,
    },
}

#[derive(Debug, Clone)]
struct Placed {
    piece: Piece,
    x: f32,
    width: f32,
    line: usize,
    /// The passage it rests on, from 1, or 0.
    cite: u8,
}

#[derive(Debug, Clone, Copy, Default)]
struct Line {
    baseline: f32,
    bottom: f32,
}

/// A paragraph laid out to a width.
#[derive(Debug, Clone, Default)]
pub struct Paragraph {
    pub width: f32,
    pub height: f32,
    placed: Vec<Placed>,
    lines: Vec<Line>,
}

enum Token {
    Piece { piece: Piece, width: f32, space: f32, cite: u8 },
    Display(MathBox, u8),
    Break,
}

impl Paragraph {
    pub fn layout(frame: &mut Frame<'_>, source: &str, setting: Setting, width: f32) -> Paragraph {
        let tokens = tokens(frame, source, setting, width);
        let ascent = frame.metrics(Font::new(setting.kind, setting.size));
        let wrapped = wrap(&tokens, setting, width, (ascent.ascent, ascent.descent));
        if !setting.balance || wrapped.lines.len() < 2 {
            return wrapped;
        }
        // The narrowest width that needs no extra line.
        let (mut low, mut high) = (width * 0.45, width);
        while high - low > 4.0 {
            let middle = (low + high) / 2.0;
            let lines = wrap(&tokens, setting, middle, (ascent.ascent, ascent.descent)).lines.len();
            if lines > wrapped.lines.len() { low = middle } else { high = middle }
        }
        wrap(&tokens, setting, high, (ascent.ascent, ascent.descent))
    }

    /// Text read off a page: kept as it is, its lines where they were, no mark read in it.
    pub fn literal(frame: &mut Frame<'_>, text: &str, setting: Setting, width: f32) -> Paragraph {
        let mut tokens = Vec::new();
        for (at, line) in text.lines().enumerate() {
            if at > 0 {
                tokens.push(Token::Break);
            }
            words(frame, line, (Emphasis::default(), None), setting, &mut tokens);
        }
        let metrics = frame.metrics(Font::new(setting.kind, setting.size));
        wrap(&tokens, setting, width, (metrics.ascent, metrics.descent))
    }

    /// How much of `room` the lines that fit in it whole take.
    pub fn whole_lines(&self, room: f32) -> f32 {
        self.lines.iter().map(|line| line.bottom).take_while(|bottom| *bottom <= room).last().unwrap_or(room)
    }

    pub fn draw(&self, frame: &mut Frame<'_>, at: (f32, f32), color: Color, clip: Rect) {
        self.draw_tinted(frame, at, &|_, _| color, clip);
    }

    /// Draws it, each piece in the color `tint` gives for the passage it rests on, from 1, and
    /// whether it is the number of that passage.
    pub fn draw_tinted(
        &self,
        frame: &mut Frame<'_>,
        (x, y): (f32, f32),
        tint: &dyn Fn(u8, bool) -> Color,
        clip: Rect,
    ) {
        for Placed { piece, x: dx, width, line, cite } in &self.placed {
            let at = (x + dx, y + self.lines[*line].baseline);
            let color = tint(*cite, matches!(piece, Piece::Badge { .. }));
            match piece {
                Piece::Word { text, font, code, .. } => {
                    if *code {
                        let m = frame.metrics(*font);
                        let plate =
                            Rect::new(at.0, at.1 - m.ascent - 1.0, *width, m.ascent + m.descent + 2.0);
                        frame.rounded(plate, 5.0, color.alpha(0.1));
                        frame.text(*font, (at.0 + CODE_PAD, at.1), text, color, clip);
                    } else {
                        frame.text(*font, at, text, color, clip);
                    }
                }
                Piece::Formula(formula) => formula.draw(frame, at, color, clip),
                Piece::Badge { text, font, size } => {
                    frame.text(*font, (at.0 + BADGE_GAP + BADGE_PAD, at.1 - size * RAISE), text, color, clip);
                }
            }
        }
    }

    /// Where the words that rest on each passage are, line by line, the spaces between them with
    /// them: the number of the passage, from 1, and the whole height of the line.
    pub fn cited(&self) -> Vec<(u8, Rect)> {
        let mut runs: Vec<(u8, Rect)> = Vec::new();
        let mut last = None;
        for (i, Placed { piece, x, width, line, cite }) in self.placed.iter().enumerate() {
            if *cite == 0 || matches!(piece, Piece::Badge { .. }) {
                continue;
            }
            let top = if *line == 0 { 0.0 } else { self.lines[line - 1].bottom };
            let goes_on = last == Some((i.wrapping_sub(1), *line, *cite));
            match runs.last_mut() {
                Some((_, rect)) if goes_on => rect.w = x + width - rect.x,
                _ => runs.push((*cite, Rect::new(*x, top, *width, self.lines[*line].bottom - top))),
            }
            last = Some((i, *line, *cite));
        }
        runs
    }

    /// Each word or formula, where it is from the top left with the whole height of its line,
    /// what it says, and its line: to choose a passage with the pointer.
    pub fn spots(&self) -> Vec<(Rect, String, usize)> {
        let spot = |Placed { piece, x, width, line, .. }: &Placed| {
            let text = match piece {
                Piece::Word { text, .. } => text.clone(),
                Piece::Formula(formula) => formula.source.clone(),
                Piece::Badge { .. } => return None,
            };
            let top = if *line == 0 { 0.0 } else { self.lines[line - 1].bottom };
            Some((Rect::new(*x, top, *width, self.lines[*line].bottom - top), text, *line))
        };
        self.placed.iter().filter_map(spot).collect()
    }

    /// Where the number of each passage is shown.
    pub fn badges(&self) -> Vec<(u8, Rect)> {
        let badge = |Placed { piece, x, width, line, cite }: &Placed| {
            let Piece::Badge { size, .. } = piece else { return None };
            let baseline = self.lines[*line].baseline - size * RAISE;
            let rect = Rect::new(x + BADGE_GAP, baseline - size * 0.95, width - BADGE_GAP, size * 1.3);
            Some((*cite, rect))
        };
        self.placed.iter().filter_map(badge).collect()
    }
}

/// The room before the number of a passage, and around it.
const BADGE_GAP: f32 = 2.0;
const BADGE_PAD: f32 = 3.0;
/// How far up it goes, in sizes of its letters.
const RAISE: f32 = 0.55;

impl Paragraph {
    /// Text kept as it is, every letter as wide as the others. A line too long goes on below.
    pub fn verbatim(frame: &mut Frame<'_>, text: &str, size: f32, height: f32, width: f32) -> Paragraph {
        let font = Font::mono(size);
        let (metrics, letter) = (frame.metrics(font), frame.measure(font, "0").max(1.0));
        let most = ((width / letter) as usize).max(1);
        let mut out = Paragraph { width, ..Paragraph::default() };
        for line in text.lines() {
            let letters: Vec<char> = line.replace('\t', "    ").chars().collect();
            for part in letters.chunks(most).chain(letters.is_empty().then_some(&[][..])) {
                let text: String = part.iter().collect();
                let (line, wide) = (out.lines.len(), frame.measure(font, &text));
                let piece = Piece::Word { text, font, code: false, link: None };
                out.placed.push(Placed { piece, x: 0.0, width: wide, line, cite: 0 });
                let baseline = out.height + (height + metrics.ascent - metrics.descent) / 2.0;
                out.height += height;
                out.lines.push(Line { baseline, bottom: out.height });
            }
        }
        out
    }

    /// Where each link is, words of a line together, and where it leads.
    pub fn links(&self) -> Vec<(Rect, &str)> {
        let mut links: Vec<(Rect, &str)> = Vec::new();
        let mut last = None;
        for (i, Placed { piece, x, width, line, .. }) in self.placed.iter().enumerate() {
            let Piece::Word { link: Some(link), .. } = piece else { continue };
            let top = if *line == 0 { 0.0 } else { self.lines[line - 1].bottom };
            let end = x + width;
            let goes_on = last == Some((i.wrapping_sub(1), *line));
            match links.last_mut() {
                Some((rect, to)) if goes_on && std::ptr::eq(*to, &**link) => rect.w = end - rect.x,
                _ => links.push((Rect::new(*x, top, *width, self.lines[*line].bottom - top), link)),
            }
            last = Some((i, *line));
        }
        links
    }

    /// The same links, underlined.
    pub fn underline(&self, frame: &mut Frame<'_>, (x, y): (f32, f32), color: Color) {
        for (rect, _) in self.links() {
            let line = self.lines.iter().find(|line| line.bottom >= rect.bottom() - 0.5);
            let at = line.map_or(rect.bottom(), |line| line.baseline + 4.0);
            frame.rect(Rect::new(x + rect.x, (y + at).round(), rect.w, 1.0), color);
        }
    }
}

const CODE_PAD: f32 = 5.0;

fn tokens(frame: &mut Frame<'_>, source: &str, setting: Setting, width: f32) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut cite = 0;
    for span in parse(source) {
        let from = tokens.len();
        match span {
            Span::Cite(number) => cite = number,
            Span::Badge(number) => {
                let size = (setting.size * 0.68).round();
                let font = Font::mono(size).weight(FontWeight(560));
                let text = number.to_string();
                let width = frame.measure(font, &text) + BADGE_GAP + 2.0 * BADGE_PAD;
                let piece = Piece::Badge { text, font, size };
                tokens.push(Token::Piece { piece, width, space: 0.0, cite: number });
                continue;
            }
            Span::Break => tokens.push(Token::Break),
            Span::Link { words: text, address } => {
                let link = Some(Arc::from(address));
                words(frame, &text, (Emphasis::default(), link), setting, &mut tokens);
            }
            Span::Math { source, display } => match Formula::parse(&source) {
                Ok(formula) => {
                    let mut laid = formula.layout(frame, setting.size, display);
                    if laid.width > width {
                        laid = formula.layout(frame, setting.size * (width / laid.width), display);
                    }
                    laid.source = match display {
                        true => format!("$${source}$$"),
                        false => format!("${source}$"),
                    };
                    let advance = laid.width;
                    tokens.push(if display {
                        Token::Display(laid, cite)
                    } else {
                        Token::Piece { piece: Piece::Formula(laid), width: advance, space: 0.0, cite: 0 }
                    });
                }
                // Like the web version: the source, rather than a formula missing a part.
                Err(_) => {
                    let code = Emphasis { code: true, ..Emphasis::default() };
                    words(frame, &source, (code, None), setting, &mut tokens);
                }
            },
            Span::Text(text, emphasis) => words(frame, &text, (emphasis, None), setting, &mut tokens),
        }
        for token in &mut tokens[from..] {
            if let Token::Piece { cite: of, .. } = token {
                *of = cite;
            }
        }
    }
    tokens
}

fn words(
    frame: &mut Frame<'_>,
    text: &str,
    (emphasis, link): (Emphasis, Option<Arc<str>>),
    setting: Setting,
    out: &mut Vec<Token>,
) {
    let mut font =
        if emphasis.code { Font::mono(setting.size * 0.88) } else { Font::new(setting.kind, setting.size) };
    if emphasis.bold {
        font = font.weight(FontWeight(650));
    }
    if emphasis.italic {
        font = font.italic();
    }
    let space = frame.measure(font, " ");
    let mut push = |text: &str, spaces: f32, frame: &mut Frame<'_>| {
        let pad = if emphasis.code { 2.0 * CODE_PAD } else { 0.0 };
        let piece = Piece::Word { text: text.into(), font, code: emphasis.code, link: link.clone() };
        out.push(Token::Piece { width: frame.measure(font, text) + pad, piece, space: spaces, cite: 0 });
    };
    if emphasis.code {
        push(text, 0.0, frame);
        return;
    }
    // A word keeps the space after it, so that a comma stays against the formula before it.
    for word in text.split_inclusive(' ') {
        let kept = word.trim_end_matches(' ');
        push(kept, if kept.len() < word.len() { space } else { 0.0 }, frame);
    }
}

fn wrap(tokens: &[Token], setting: Setting, width: f32, (ascent, descent): (f32, f32)) -> Paragraph {
    struct Row {
        above: f32,
        below: f32,
        blank: bool,
    }
    let plain = || Row { above: 0.0, below: 0.0, blank: true };
    let (mut rows, mut placed) = (vec![plain()], Vec::new());
    let (mut x, mut widest) = (0.0_f32, 0.0_f32);
    let mut index = 0;
    while index < tokens.len() {
        match &tokens[index] {
            Token::Break => {
                rows.push(plain());
                x = 0.0;
                index += 1;
            }
            Token::Display(formula, cite) => {
                if !rows.last().expect("a row").blank {
                    rows.push(plain());
                }
                let margin = setting.size * 0.35;
                let line = rows.len() - 1;
                *rows.last_mut().expect("a row") =
                    Row { above: formula.above + margin, below: formula.below + margin, blank: false };
                let piece = Piece::Formula(formula.clone());
                placed.push(Placed { piece, x: 0.0, width: formula.width, line, cite: *cite });
                widest = widest.max(formula.width);
                index += 1;
                // The line break written after a formula is the one it already makes.
                if matches!(tokens.get(index), Some(Token::Break)) {
                    index += 1;
                }
                if index < tokens.len() {
                    rows.push(plain());
                }
                x = 0.0;
            }
            Token::Piece { .. } => {
                // Pieces with no space between them move to the next line together.
                let mut end = index;
                let mut unit = 0.0;
                while let Some(Token::Piece { width, space, .. }) = tokens.get(end) {
                    end += 1;
                    unit += width;
                    if *space > 0.0 {
                        break;
                    }
                }
                if x > 0.0 && x + unit > width {
                    rows.push(plain());
                    x = 0.0;
                }
                let line = rows.len() - 1;
                for token in &tokens[index..end] {
                    let Token::Piece { piece, width, space, cite } = token else {
                        unreachable!("pieces only")
                    };
                    let row = &mut rows[line];
                    row.blank = false;
                    if let Piece::Formula(formula) = piece {
                        row.above = row.above.max(formula.above + 3.0);
                        row.below = row.below.max(formula.below + 3.0);
                    }
                    placed.push(Placed { piece: piece.clone(), x, width: *width, line, cite: *cite });
                    x += width;
                    widest = widest.max(x);
                    x += space;
                }
                index = end;
            }
        }
    }
    // Text sits in the middle of its line height; a tall formula opens the line around it.
    let slack = (setting.line_height - ascent - descent) / 2.0;
    let mut y = 0.0;
    let lines = rows
        .iter()
        .map(|row| {
            let above = row.above.max(ascent + slack);
            let baseline = y + above;
            y = baseline + row.below.max(descent + slack);
            Line { baseline, bottom: y }
        })
        .collect();
    Paragraph { width: widest, height: y, placed, lines }
}

/// Draws nowhere, to lay texts out before there is a frame to draw them in. Kept from one time to
/// the next: it holds the fonts.
pub struct Press {
    target: cpui::Offscreen,
    context: cpui::Context,
}

impl Press {
    pub fn new(scale: f32) -> Result<Press, cpui::Error> {
        let target = cpui::Offscreen::with_fonts(8.0, 8.0, scale, &crate::look::fonts())?;
        Ok(Press { target, context: cpui::Context::new(crate::look::theme(false)) })
    }

    pub fn run<R: 'static>(&mut self, work: impl FnOnce(&mut Frame<'_>) -> R + 'static) -> R {
        struct Sheet<F, R>(Option<F>, Option<R>);
        impl<F: FnOnce(&mut Frame<'_>) -> R + 'static, R: 'static> cpui::App for Sheet<F, R> {
            fn ui(&mut self, ui: &mut cpui::Ui<'_>) {
                ui.custom_area(0, cpui::Sizing::FILL, cpui::Sizing::FILL);
            }
            fn paint(&mut self, _: u32, frame: &mut Frame<'_>, _: Rect) {
                if let Some(work) = self.0.take() {
                    self.1 = Some(work(frame));
                }
            }
        }
        let mut sheet = Sheet(Some(work), None);
        self.context.frame(&mut self.target, &mut sheet);
        sheet.1.expect("an area without a revision is painted each time")
    }
}

/// Lays several texts out before there is a frame to draw them in, to know their heights.
pub fn lay(texts: &[(&str, Setting, f32)], scale: f32) -> Result<Vec<Paragraph>, cpui::Error> {
    let own = |(text, setting, width): &(&str, _, _)| (String::from(*text), *setting, *width);
    let texts: Vec<(String, Setting, f32)> = texts.iter().map(own).collect();
    Ok(Press::new(scale)?.run(move |frame| {
        texts.iter().map(|(text, setting, width)| Paragraph::layout(frame, text, *setting, *width)).collect()
    }))
}

/// `source` without its markers, for screen readers.
pub fn spoken(source: &str) -> String {
    let text = |span| match span {
        Span::Text(text, _) => text,
        Span::Math { source, .. } => source,
        Span::Link { words, .. } => words,
        Span::Break => " ".into(),
        Span::Cite(_) | Span::Badge(_) => String::new(),
    };
    parse(source).into_iter().map(text).collect()
}

#[cfg(test)]
mod tests {
    use super::{Emphasis, Span, parse, spoken};

    fn plain(text: &str) -> Span {
        Span::Text(text.into(), Emphasis::default())
    }

    #[test]
    fn separates_emphasis_code_and_formulas() {
        let bold = Emphasis { bold: true, ..Emphasis::default() };
        let spans = parse("La **dérivée** de $x^2$ est `2x`");
        assert_eq!(spans[0], plain("La "));
        assert_eq!(spans[1], Span::Text("dérivée".into(), bold));
        assert_eq!(spans[3], Span::Math { source: "x^2".into(), display: false });
        assert_eq!(spoken("La **dérivée** de $x^2$"), "La dérivée de x^2");
    }

    #[test]
    fn only_public_addresses_become_links() {
        let link = |words: &str, address: &str| Span::Link { words: words.into(), address: address.into() };
        let page = "https://fr.wikipedia.org/wiki/Aire_(math)";
        assert_eq!(parse(&format!("[Aire]({page})")), [link("Aire", page)]);
        let spans = parse("Voir https://www.exemple.fr/cours, puis (http://b.fr).");
        assert_eq!(spans[1], link("exemple.fr/cours", "https://www.exemple.fr/cours"));
        assert_eq!(spans[3], link("b.fr", "http://b.fr"));
        for text in [
            "[ici](javascript:alert(1))",
            "[ici](file:///C:/x)",
            "https://banque.fr@ailleurs.fr/x",
            "[0, 1](a)",
            "xhttps://a.fr",
        ] {
            assert!(!parse(text).iter().any(|span| matches!(span, Span::Link { .. })), "{text}");
        }
    }

    #[test]
    fn leaves_money_and_lone_markers_alone() {
        assert_eq!(parse("De 5 $ à 6 $ environ"), [plain("De 5 $ à 6 $ environ")]);
        assert_eq!(parse("2 * 3 = 6"), [plain("2 * 3 = 6")]);
        assert_eq!(parse("un ** seul"), [plain("un ** seul")]);
    }
}
