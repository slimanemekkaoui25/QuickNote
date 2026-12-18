//! The sheet a written answer is on: ruled paper, the student's words as they were typed, and what
//! the correction writes on it.

use std::ops::Range;

use cpui::{Color, ColorStop, Font, GradientShape, Painter, Rect, Ui};

use crate::api::{Mark, Worth};
use crate::look;

/// The letters of the student.
pub const SIZE: f32 = 22.0;
/// How far apart the lines are while they are typed, as a text area of that size sets them, and
/// once they are corrected: something is written between them.
pub const TIGHT: f32 = 33.0;
const LOOSE: f32 = 52.0;
/// Where the words start and end, from the edges of the sheet.
pub const LEFT: f32 = 84.0;
pub const RIGHT: f32 = 32.0;
/// The top of the first line of words, and how tall its letters are.
pub const FIRST: f32 = 30.0;
const TALL: f32 = 30.0;
const RED: f32 = 63.0;
pub const LOWEST: f32 = 208.0;
const RADIUS: f32 = 6.0;

pub const PAPER: Color = Color::hex(0xf1eadd);
pub const HINT: Color = Color::hex(0x857c6f);
/// The colours of the results, dark enough to be written on paper.
const GOOD: Color = Color::hex(0x3f7040);
const UNSURE: Color = Color::hex(0x8a5f10);
const BAD: Color = Color::hex(0xb03f2c);

/// When the marks come, in seconds: the lines part, then one mark after the other.
const PART: f32 = 0.35;
const EACH: f32 = 0.18;
const WASH: f32 = 0.35;

/// How long the correction takes to be written.
pub fn length(marks: usize) -> f32 {
    PART + EACH * marks.saturating_sub(1) as f32 + WASH
}

struct Word {
    range: Range<usize>,
    x: f32,
    line: usize,
}

/// What the correction writes about one point.
struct Trace {
    mark: usize,
    worth: Worth,
    /// The words it is about, on each of their lines: the line, from, how wide.
    washes: Vec<(usize, f32, f32)>,
    /// What it writes over them, or after the last words when they are missing.
    note: Option<(usize, f32, f32, String)>,
}

/// An answer laid out on its sheet.
#[derive(Default)]
pub struct Sheet {
    text: String,
    words: Vec<Word>,
    lines: usize,
    traces: Vec<Trace>,
}

fn pen() -> Font {
    Font::new(look::display(), 16.0).italic()
}

fn ink(worth: Worth) -> Color {
    match worth {
        Worth::Right => GOOD,
        Worth::Unsure | Worth::Missed => UNSURE,
        Worth::Wrong => BAD,
    }
}

impl Sheet {
    /// `claimed` says which points count after all: nothing is written against them.
    pub fn lay(ui: &Ui<'_>, text: &str, marks: &[Mark], claimed: &[String], width: f32) -> Sheet {
        let fonts = ui.font_system();
        let measure = |font: Font, text: &str| fonts.measure(font, text);
        Sheet::arranged(&measure, text, marks, claimed, width - LEFT - RIGHT)
    }

    fn arranged(
        measure: &dyn Fn(Font, &str) -> f32,
        text: &str,
        marks: &[Mark],
        claimed: &[String],
        room: f32,
    ) -> Sheet {
        let font = Font::ui(SIZE);
        let space = measure(font, " ");
        let mut sheet = Sheet { text: text.into(), ..Sheet::default() };
        let (mut x, mut line) = (0.0_f32, 0);
        let mut start = 0;
        for (number, paragraph) in text.split('\n').enumerate() {
            if number > 0 {
                (x, line) = (0.0, line + 1);
            }
            let mut at = start;
            // Lines end after a space or a hyphen, as they do in the text area.
            let pieces = paragraph.split_inclusive(' ').flat_map(|word| word.split_inclusive('-'));
            for piece in pieces {
                let word = piece.trim_end_matches([' ', '\r']);
                let mut rest = at..at + word.len();
                while !rest.is_empty() {
                    let width = measure(font, &text[rest.clone()]);
                    if width > room {
                        // A word longer than the line is cut where the line ends.
                        let fits = |end: &usize| measure(font, &text[rest.start..*end]) <= room - x;
                        let ends = text[rest.clone()].char_indices().skip(1).map(|(i, _)| rest.start + i);
                        let end = ends.take_while(fits).last();
                        if let Some(end) = end.or((x == 0.0).then_some(rest.end)) {
                            sheet.words.push(Word { range: rest.start..end, x, line });
                            rest.start = end;
                        }
                        if !rest.is_empty() {
                            (x, line) = (0.0, line + 1);
                        } else {
                            x += width;
                        }
                        continue;
                    }
                    if x > 0.0 && x + width > room {
                        (x, line) = (0.0, line + 1);
                    }
                    sheet.words.push(Word { range: rest.clone(), x, line });
                    x += width;
                    break;
                }
                if piece.ends_with(' ') {
                    x += space;
                }
                at += piece.len();
            }
            start += paragraph.len() + 1;
        }
        sheet.lines = line + 1;
        sheet.trace(measure, marks, claimed, room, (line, x));
        sheet
    }

    fn trace(
        &mut self,
        measure: &dyn Fn(Font, &str) -> f32,
        marks: &[Mark],
        claimed: &[String],
        room: f32,
        (mut line, mut x): (usize, f32),
    ) {
        let mut found: Vec<(Range<usize>, usize, Worth)> = Vec::new();
        for (at, mark) in marks.iter().enumerate() {
            let run = crate::writing::essays::spelled(&self.text, &mark.extract);
            if let Some(run) = run.filter(|_| mark.verdict != Worth::Missed) {
                let counts = claimed.contains(&mark.point);
                found.push((run, at, if counts { Worth::Right } else { mark.verdict }));
            }
        }
        found.sort_by_key(|(run, ..)| run.start);
        let (mut done, mut taken) = (0, (usize::MAX, 0.0));
        for (run, at, worth) in found {
            // The same words may say two things: the first one has them.
            let run = run.start.max(done)..run.end;
            if run.is_empty() {
                continue;
            }
            done = run.end;
            let washes = self.covered(measure, run);
            let Some(&(first, from, _)) = washes.first() else { continue };
            let word = &marks[at].word;
            let wide = measure(pen(), word);
            let from = from.min(room - wide).max(0.0);
            let free = taken.0 != first || from >= taken.1;
            let note = (worth != Worth::Right && !word.is_empty() && wide <= room && free).then(|| {
                taken = (first, from + wide + 14.0);
                (first, from, wide, word.clone())
            });
            self.traces.push(Trace { mark: at, worth, washes, note });
        }
        // What was left out, after the last words.
        for (at, mark) in marks.iter().enumerate() {
            if mark.verdict != Worth::Missed || mark.word.is_empty() || claimed.contains(&mark.point) {
                continue;
            }
            let wide = measure(pen(), &mark.word) + 16.0;
            if wide > room {
                continue;
            }
            x += 8.0;
            if x + wide > room {
                (x, line) = (0.0, line + 1);
            }
            let note = Some((line, x, wide, mark.word.clone()));
            self.traces.push(Trace { mark: at, worth: Worth::Missed, washes: Vec::new(), note });
            x += wide;
        }
        self.lines = line + 1;
    }

    /// Where these bytes of the text are, on each of their lines.
    fn covered(&self, measure: &dyn Fn(Font, &str) -> f32, run: Range<usize>) -> Vec<(usize, f32, f32)> {
        let font = Font::ui(SIZE);
        let mut washes: Vec<(usize, f32, f32)> = Vec::new();
        for word in &self.words {
            let (from, to) = (run.start.max(word.range.start), run.end.min(word.range.end));
            if from >= to {
                continue;
            }
            let left = word.x + measure(font, &self.text[word.range.start..from]);
            let right = word.x + measure(font, &self.text[word.range.start..to]);
            match washes.last_mut() {
                Some((line, start, wide)) if *line == word.line => *wide = right - *start,
                _ => washes.push((word.line, left, right - left)),
            }
        }
        washes
    }

    /// How tall the sheet is, `since` seconds after its correction.
    pub fn height(&self, since: f32) -> f32 {
        (FIRST + self.lines as f32 * pitch(since) + 14.0).max(LOWEST).round()
    }

    /// The marks in the order they are written, and the one there, from the corner of the sheet.
    pub fn mark_at(&self, (x, y): (f32, f32), since: f32) -> Option<usize> {
        let pitch = pitch(since);
        let on = |line: usize, from: f32, wide: f32, over: f32| {
            let top = FIRST + line as f32 * pitch;
            (from - 3.0..=from + wide + 3.0).contains(&(x - LEFT)) && (top - over..=top + TALL).contains(&y)
        };
        let trace = self.traces.iter().find(|trace| {
            let over = trace.note.is_some() as u8 as f32 * 18.0;
            trace.washes.iter().any(|&(line, from, wide)| on(line, from, wide, over))
                || trace.note.as_ref().is_some_and(|&(line, from, wide, _)| on(line, from, wide, 18.0))
        });
        trace.map(|trace| trace.mark)
    }

    /// The words and what the correction wrote on them, over the [`paper`].
    pub fn paint(&self, p: &mut Painter<'_>, since: f32, chosen: Option<usize>) {
        let pitch = pitch(since);
        let top = |line: usize| FIRST + line as f32 * pitch;
        for (order, trace) in self.traces.iter().enumerate() {
            let t = written(since, order);
            let (color, chosen) = (ink(trace.worth), chosen == Some(trace.mark));
            let wash = match trace.worth {
                Worth::Right => Color::hex(0x60a05c).alpha(0.28),
                Worth::Wrong => Color::hex(0xd65c46).alpha(0.22),
                _ => Color::hex(0xdea832).alpha(0.38),
            };
            let total: f32 = trace.washes.iter().map(|(.., wide)| wide).sum();
            let mut reach = total * t;
            for &(line, from, wide) in &trace.washes {
                let wide = wide.min(reach);
                reach -= wide;
                if wide <= 0.0 {
                    break;
                }
                let place = Rect::new(LEFT + from - 2.0, top(line) + 1.0, wide + 4.0, TALL);
                p.rounded(place, 3.0, wash);
                if chosen {
                    p.rect(Rect::new(place.x, place.bottom() - 2.0, place.w, 2.0), color);
                }
            }
        }
        for word in &self.words {
            let at = (LEFT + word.x, top(word.line));
            p.text(Font::ui(SIZE), at, &self.text[word.range.clone()], look::INK);
        }
        for (order, trace) in self.traces.iter().enumerate() {
            let (t, color) = (written(since, order), ink(trace.worth));
            if trace.worth == Worth::Wrong {
                let mut reach = t * trace.washes.iter().map(|(.., wide)| wide).sum::<f32>();
                for &(line, from, wide) in &trace.washes {
                    let drawn = wide.min(reach);
                    reach -= drawn;
                    p.rect(Rect::new(LEFT + from, top(line) + 17.0, drawn, 2.0), color);
                }
            }
            let Some((line, from, wide, word)) = &trace.note else { continue };
            let (x, rise) = (LEFT + from, 5.0 * (1.0 - t));
            if !trace.washes.is_empty() {
                p.text(pen(), (x, top(*line) - 18.0 + rise), word, color.alpha(t));
                continue;
            }
            // A caret where something is missing, then what it is.
            let low = top(*line) + 25.0;
            for side in [-5.0, 5.0] {
                p.line((x + 6.0 + side, low), (x + 6.0, low - 7.0), 1.8, color.alpha(t));
            }
            p.text(pen(), (x + 16.0, top(*line) + 6.0 + rise), word, color.alpha(t));
            if chosen == Some(trace.mark) {
                let line = Rect::new(x + 16.0, top(*line) + TALL - 1.0, wide - 16.0, 2.0);
                p.rect(line, color.alpha(t));
            }
        }
    }
}

fn eased(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// How far apart the lines are, `since` seconds after the correction came. Before it, less than 0.
fn pitch(since: f32) -> f32 {
    TIGHT + (LOOSE - TIGHT) * eased(since / PART)
}

/// How much of that mark is written.
fn written(since: f32, order: usize) -> f32 {
    eased((since - PART - EACH * order as f32) / WASH)
}

/// The sheet itself, its lines under the words. `reading` is how far the light has gone down it.
pub fn paper(p: &mut Painter<'_>, since: f32, reading: Option<f32>) {
    let (w, h) = p.size();
    let whole = Rect::new(0.0, 0.0, w, h);
    p.rounded(Rect::new(0.0, 3.0, w, h), RADIUS, Color::hex(0x000000).alpha(0.4));
    p.rounded(whole, RADIUS, PAPER);
    let (pitch, mut y) = (pitch(since), FIRST + TALL + 1.0);
    while y < h - 4.0 {
        p.rect(Rect::new(0.0, y.round(), w, 1.0), Color::hex(0x3c5082).alpha(0.17));
        y += pitch;
    }
    p.rect(Rect::new(RED, 0.0, 1.0, h), BAD.alpha(0.38));
    if let Some(t) = reading {
        let light = Color::hex(0xffd678);
        let (from, tall) = (t * (h + 110.0) - 110.0, 110.0);
        let (top, bottom) = (from.max(0.0), (from + tall).min(h));
        if bottom > top {
            // How bright it is at that height, the brightest in its middle.
            let bright = |y: f32| 0.5 * (1.0 - ((y - from) / tall * 2.0 - 1.0).abs()).clamp(0.0, 1.0);
            let middle = ((from + tall / 2.0 - top) / (bottom - top)).clamp(0.0, 1.0);
            let stops = [(top, 0.0), (top + middle * (bottom - top), middle), (bottom, 1.0)]
                .map(|(y, at)| ColorStop::new(light.alpha(bright(y)), at));
            let place = Rect::new(0.0, top, w, bottom - top);
            p.fill_gradient(place, 0.0, GradientShape::Linear(180.0), &stops);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Letters as wide as each other.
    fn lay(text: &str, marks: &[Mark], claimed: &[String], letters: usize) -> Sheet {
        let measure = |_: Font, text: &str| text.chars().count() as f32 * 10.0;
        Sheet::arranged(&measure, text, marks, claimed, letters as f32 * 10.0)
    }

    fn mark(point: &str, verdict: Worth, extract: &str, word: &str) -> Mark {
        let (extract, word) = (extract.into(), word.into());
        Mark { point: point.into(), verdict, extract, word, ..Mark::default() }
    }

    #[test]
    fn words_go_on_below_and_none_is_lost() {
        let sheet = lay("un deux\ntrois  quatre", &[], &[], 9);
        let placed: Vec<_> =
            sheet.words.iter().map(|word| (&sheet.text[word.range.clone()], word.line, word.x)).collect();
        assert_eq!(placed, [("un", 0, 0.0), ("deux", 0, 30.0), ("trois", 1, 0.0), ("quatre", 2, 0.0)]);
        let joined = lay("peut-être", &[], &[], 6);
        assert_eq!(joined.words.iter().map(|word| word.line).collect::<Vec<_>>(), [0, 1], "after a hyphen");
        let long = lay("a abcdefghijklmnop é", &[], &[], 5);
        let said: String = long.words.iter().map(|word| &long.text[word.range.clone()]).collect();
        assert_eq!(said, "aabcdefghijklmnopé");
        assert!(long.words.iter().all(|word| word.x + word.range.len() as f32 * 10.0 <= 60.0));
        assert_eq!((lay("", &[], &[], 5).lines, lay("\n\n", &[], &[], 5).lines), (1, 3));
    }

    #[test]
    fn marks_are_where_the_words_are() {
        let marks = [
            mark("p1", Worth::Wrong, "du sucre", "glucose"),
            mark("p2", Worth::Right, "elle fait du", ""),
            mark("p3", Worth::Missed, "", "la nuit"),
            mark("p4", Worth::Wrong, "jamais écrit", "non"),
        ];
        let sheet = lay("Elle fait du sucre.", &marks, &[], 40);
        assert_eq!(sheet.traces.len(), 3, "nothing is written about words that are not there");
        assert_eq!(sheet.traces[0].mark, 1);
        assert_eq!(sheet.traces[0].washes, [(0, 0.0, 120.0)]);
        assert_eq!(sheet.traces[1].washes, [(0, 130.0, 50.0)], "the first to have a word keeps it");
        let later = f32::INFINITY;
        assert_eq!(sheet.mark_at((LEFT + 140.0, FIRST + 10.0), later), Some(0));
        assert_eq!(sheet.mark_at((LEFT + 20.0, FIRST + 10.0), later), Some(1));
        assert_eq!(sheet.mark_at((LEFT + 250.0, FIRST + 10.0), later), Some(2));
        assert_eq!(sheet.mark_at((10.0, 10.0), later), None);

        let claimed = lay("Elle fait du sucre.", &marks, &["p1".into(), "p3".into()], 40);
        assert!(claimed.traces.iter().all(|trace| trace.worth == Worth::Right && trace.note.is_none()));
    }
}
