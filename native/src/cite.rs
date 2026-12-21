//! Which sentence of an answer rests on which passage of a course, and where that passage is in
//! the course: what the preview under an answer highlights.
//!
//! The marks are characters no text uses: [`OPEN`], a number, [`NUMBERED`] start a cited run of
//! words; [`BADGE`] ends it with its number shown after it, [`SHUT`] ends it without.

use std::ops::Range;

use crate::spot::{self, Spot};
use crate::store::plain;

pub const OPEN: char = '\u{E000}';
pub const BADGE: char = '\u{E001}';
pub const NUMBERED: char = '\u{E002}';
pub const SHUT: char = '\u{E003}';

/// An answer with its sentences marked.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Cited {
    /// The text to lay out, marks in it.
    pub text: String,
    /// The passages in the order they are numbered, from 1: those the answer cites first, in the
    /// order it cites them, then the others. One comes several times when sentences speak of several
    /// places of it.
    pub order: Vec<usize>,
    /// The place of its passage each number is of. Nothing when it is of the whole passage.
    pub places: Vec<Option<Range<usize>>>,
    /// How many of them a sentence rests on.
    pub cited: usize,
}

/// Marks the sentences of `answer` that rest on one of `passages`: those that name it, `[E2]`, as
/// the model was asked to, or else those that share enough of its words. `None` is a passage
/// whose text is not known.
pub fn cite(answer: &str, passages: &[Option<&str>]) -> Cited {
    cite_from(answer, passages, &[], &[])
}

/// Where a passage comes from, as the model may write it: `[Le cours.pdf, p.2]`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Source {
    pub name: String,
    pub page: Option<u32>,
}

/// The same, knowing where each passage comes from: a sentence that names its course and page, as
/// the model is also asked to, rests on that passage, and the name gives way to its number. `spots`
/// are the very places the model showed, with the sources it named.
pub fn cite_from(
    answer: &str,
    passages: &[Option<&str>],
    sources: &[Option<Source>],
    spots: &[Spot],
) -> Cited {
    let first = marked_from(answer, passages, sources, spots, &[]);
    // Beside a precise place, a passage shown whole says nothing: its sentence goes without.
    let of = |whole: bool| {
        let all = first.order.iter().zip(&first.places).take(first.cited);
        all.filter(move |(_, place)| place.is_none() == whole).map(|(passage, _)| *passage)
    };
    let placed: Vec<usize> = of(false).collect();
    if !spots.is_empty() && of(true).any(|passage| placed.contains(&passage)) {
        return marked_from(answer, passages, sources, spots, &placed);
    }
    first
}

/// Marks the answer. A sentence without a place says no number of the passages of `placed`.
fn marked_from(
    answer: &str,
    passages: &[Option<&str>],
    sources: &[Option<Source>],
    spots: &[Spot],
    placed: &[usize],
) -> Cited {
    let stems: Vec<Vec<String>> = passages.iter().map(|text| text.map(stems).unwrap_or_default()).collect();
    let mut order: Vec<usize> = Vec::new();
    let mut places: Vec<Option<Range<usize>>> = Vec::new();
    let mut text = String::with_capacity(answer.len() + 64);
    // Where the source each place goes with is in the answer.
    let brackets: Vec<usize> = answer.match_indices('[').map(|(at, _)| at).collect();
    let shown: Vec<(usize, &Spot)> =
        spots.iter().filter_map(|spot| Some((*brackets.get(spot.bracket)?, spot))).collect();
    // Once the model names its sources, a paragraph that names none is its own: what it adds
    // beyond the course is not tied to it by a few words in common.
    let names = |line: &str| {
        let known = |at: &usize| passages.get(*at).is_some_and(Option::is_some);
        named(line).iter().any(known)
            || mentioned(&clean(line), sources).iter().any(|(_, at)| at.iter().any(known))
    };
    let mut paragraphs: Vec<bool> = vec![false];
    for line in answer.split('\n') {
        if line.trim().is_empty() {
            paragraphs.push(false);
        } else if names(line) {
            *paragraphs.last_mut().unwrap() = true;
        }
    }
    let sourced = paragraphs.contains(&true);
    let mut paragraph = 0;
    let mut fenced = false;
    let mut next = 0;
    // The place the paragraph spoke of last, by its number.
    let mut last: Option<usize> = None;
    for (at, line) in answer.split('\n').enumerate() {
        let here = next;
        next += line.len() + 1;
        if at > 0 {
            text.push('\n');
        }
        if line.trim().is_empty() {
            paragraph += 1;
        }
        // Another paragraph or another point of a list speaks of something else.
        if line.trim().is_empty() || prefixed(line).len() < line.trim_start().len() {
            last = None;
        }
        let by_words = !sourced || paragraphs[paragraph];
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            fenced = !fenced;
        }
        if fenced || trimmed.starts_with("```") || unmarked(trimmed) {
            text.push_str(&clean(line));
            continue;
        }
        let start = line.len() - prefixed(line).len();
        text.push_str(&line[..start]);
        let mut rest = &line[start..];
        while !rest.is_empty() {
            let from = here + line.len() - rest.len();
            let mut end = sentence_end(rest);
            // A source after the stop is still of that sentence.
            let after = &rest[end..];
            if let Some(length) = after.starts_with('[').then(|| after.find(']')).flatten() {
                let source = &after[..=length];
                let ends = after[length + 1..].chars().next().is_none_or(|sign| sign == ' ');
                if ends && (named_at(source).is_some() || !mentioned(source, sources).is_empty()) {
                    end += length + 1;
                    end += rest[end..].len() - rest[end..].trim_start_matches(' ').len();
                }
            }
            // Two places in one sentence: each has its half.
            let mut ours = shown.iter().filter(|(at, _)| (from..from + end).contains(at));
            let place = ours.next();
            if let (Some((first, _)), Some(_)) = (place, ours.next()) {
                let first = first - from;
                end = rest[first..].find(']').map_or(end, |close| first + close + 1);
            }
            let (sentence, after) = rest.split_at(end);
            rest = after;
            let named = named(sentence).into_iter().find(|&at| at < passages.len() && passages[at].is_some());
            let said = clean(sentence);
            let mentions = mentioned(&said, sources);
            let known = |at: &usize| passages.get(*at).is_some_and(Option::is_some);
            let by_name = || {
                let many: Vec<usize> =
                    mentions.iter().flat_map(|(_, at)| at.iter().copied()).filter(known).collect();
                match many.len() {
                    0 | 1 => many.first().copied(),
                    // Several passages of the course: the one that says it most.
                    _ => {
                        let only: Vec<Vec<String>> = (0..stems.len())
                            .map(|at| if many.contains(&at) { stems[at].clone() } else { Vec::new() })
                            .collect();
                        closest(&said, &only).or(many.first().copied())
                    }
                }
            };
            // A question asks, it does not say what the course says.
            let asks = said.trim_end().ends_with('?');
            // Where the model showed it: in a passage of the source it names, else in any other.
            let shown = place.and_then(|(_, spot)| {
                let of_source =
                    named.into_iter().chain(mentions.iter().flat_map(|(_, at)| at.iter().copied()));
                let find = |at: usize| Some((at, spot::find((*passages.get(at)?)?, spot)?));
                of_source.chain(0..passages.len()).find_map(find)
            });
            let chosen = shown
                .as_ref()
                .map(|(at, _)| *at)
                .or(named)
                .or_else(by_name)
                .or_else(|| (by_words && !asks).then(|| closest(&said, &stems)).flatten());
            let Some(passage) = chosen else {
                text.push_str(&said);
                continue;
            };
            // The name of its course gives way to the number.
            let mut said = said;
            for (range, at) in mentions.iter().rev() {
                if at.contains(&passage) {
                    let before = said[..range.start].trim_end_matches(' ').len();
                    said.replace_range(before..range.end, "");
                }
            }
            let place = match shown {
                Some((_, place)) => Some(place),
                // A model that shows places and shows none here speaks of the whole passage.
                None if place.is_none() && !spots.is_empty() => None,
                None => passages[passage].and_then(|text| narrow(text, 0..text.len(), &said)),
            };
            // What follows goes on about the same place: « Il faut lire… » after the mistake.
            let before = last.filter(|_| place.is_none() && !spots.is_empty());
            let before = before.filter(|number| passages[order[number - 1]] == passages[passage]);
            let (passage, place) = match before {
                Some(number) => (order[number - 1], places[number - 1].clone()),
                None => (passage, place),
            };
            if place.is_none() && placed.contains(&passage) {
                text.push_str(&said);
                continue;
            }
            let same = |at: &usize| order[*at] == passage && alike(&places[*at], &place);
            let number = match (0..order.len()).find(same) {
                Some(at) => at + 1,
                None => {
                    order.push(passage);
                    places.push(place);
                    order.len()
                }
            };
            if places[number - 1].is_some() {
                last = Some(number);
            }
            // The number goes before the stop that ends the sentence, and the spaces after it.
            let body = said.trim_end();
            let body = body.trim_end_matches(['.', '!', '?', '…', ':', ';', ',']);
            let (body, tail) = said.split_at(body.len());
            if body.trim().is_empty() {
                text.push_str(&said);
                continue;
            }
            text.push(OPEN);
            text.push_str(&number.to_string());
            text.push(NUMBERED);
            text.push_str(body);
            text.push(BADGE);
            text.push_str(tail);
        }
    }
    let cited = order.len();
    for (at, passage) in passages.iter().enumerate() {
        if passage.is_some() && !order.contains(&at) {
            order.push(at);
            places.push(None);
        }
    }
    Cited { text, order, places, cited }
}

/// Whether two sentences speak of the same place: each is at least half of the other.
fn alike(one: &Option<Range<usize>>, other: &Option<Range<usize>>) -> bool {
    match (one, other) {
        (None, None) => true,
        (Some(one), Some(other)) => {
            let shared = one.end.min(other.end).saturating_sub(one.start.max(other.start));
            shared * 2 >= one.len().max(other.len())
        }
        _ => false,
    }
}

/// The text as it is read and copied: without the `[E2]` the model writes, nor the places it shows.
pub fn clean(text: &str) -> String {
    let text = spot::hidden(text);
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(at) = rest.find('[') {
        let after = &rest[at..];
        match named_at(after) {
            Some(length) => {
                out.push_str(rest[..at].trim_end_matches(' '));
                rest = &after[length..];
            }
            None => {
                out.push_str(&rest[..=at]);
                rest = &rest[at + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Without the marks of [`cite`] and of [`mark`].
pub fn unmarked_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            OPEN => {
                for c in chars.by_ref() {
                    if c == NUMBERED {
                        break;
                    }
                }
            }
            BADGE | SHUT => {}
            c => out.push(c),
        }
    }
    out
}

/// Where `passage` is in `text`, spaces and line breaks aside: it was cut from it, then evened out.
pub fn locate(text: &str, passage: &str) -> Option<Range<usize>> {
    let wanted: Vec<char> = passage.chars().filter(|c| !c.is_whitespace()).collect();
    if wanted.len() < 8 {
        return None;
    }
    let letters: Vec<(usize, char)> = text.char_indices().filter(|(_, c)| !c.is_whitespace()).collect();
    let found = |wanted: &[char]| {
        let first = wanted[0];
        (0..letters.len().saturating_sub(wanted.len() - 1))
            .find(|&at| letters[at].1 == first && wanted.iter().zip(&letters[at..]).all(|(a, (_, b))| a == b))
    };
    let end_of = |at: usize| letters[at].0 + letters[at].1.len_utf8();
    if let Some(at) = found(&wanted) {
        return Some(letters[at].0..end_of(at + wanted.len() - 1));
    }
    // A passage changed a little further on: its beginning, as long as it is the same, if that is
    // at least half of it.
    let head = &wanted[..wanted.len().min(24)];
    let at = found(head)?;
    let mut same = head.len();
    while at + same < letters.len() && same < wanted.len() && letters[at + same].1 == wanted[same] {
        same += 1;
    }
    (same * 2 >= wanted.len()).then(|| letters[at].0..end_of(at + same - 1))
}

/// Where `place` of `passage` is in `text`, `run` being where the passage is in it: as many letters
/// further, whatever the spaces.
pub fn within(text: &str, run: &Range<usize>, passage: &str, place: &Range<usize>) -> Option<Range<usize>> {
    let count = |text: &str| text.chars().filter(|c| !c.is_whitespace()).count();
    let (before, long) = (count(passage.get(..place.start)?), count(passage.get(place.clone())?));
    let mut letters = text[run.clone()].char_indices().filter(|(_, c)| !c.is_whitespace());
    let start = run.start + letters.nth(before)?.0;
    let (at, last) = match long {
        0 => return None,
        1 => (start - run.start, text[start..].chars().next()?),
        _ => letters.nth(long - 2)?,
    };
    Some(start..run.start + at + last.len_utf8())
}

/// `text` with each of `runs` marked line by line, without a number after it: the passages of a
/// course. The runs do not overlap, the first first.
pub fn mark(text: &str, runs: &[(Range<usize>, usize)]) -> String {
    let mut out = String::with_capacity(text.len() + runs.len() * 16);
    let mut done = 0;
    for (run, number) in runs {
        if run.start < done || run.end > text.len() || run.start >= run.end {
            continue;
        }
        out.push_str(&text[done..run.start]);
        let mut at = run.start;
        while at < run.end {
            let rest = &text[at..run.end];
            let line_start = at == 0 || text.as_bytes()[at - 1] == b'\n';
            let line = text[..at].rfind('\n').map_or(0, |at| at + 1);
            let line = text[line..].split('\n').next().unwrap_or_default().trim();
            // A formula on lines of its own is marked as one.
            let formula = line_start.then(|| set_apart(rest)).flatten();
            let end = rest.find('\n').map_or(rest.len(), |at| at + 1);
            let end = formula.map_or(end, |length| length.max(end));
            let piece = &rest[..end];
            at += end;
            if line.starts_with('|') && formula.is_none() {
                let mut formula = false;
                let bar = |sign: char| {
                    formula ^= sign == '$';
                    sign == '|' && !formula
                };
                for (i, cell) in piece.split(bar).enumerate() {
                    out.push_str(if i > 0 { "|" } else { "" });
                    let ruled = line.chars().all(|c| "|-: ".contains(c));
                    marked(&mut out, cell, if ruled { cell.len() } else { 0 }, *number);
                }
                continue;
            }
            let skip = match line_start {
                true if formula.is_some() => 0,
                true if line.starts_with("```") || matches!(line, "---" | "***" | "___") => piece.len(),
                true if line.starts_with('#') => {
                    piece.len() - piece.trim_start().trim_start_matches('#').trim_start().len()
                }
                true => piece.len() - prefixed(piece).len(),
                false => 0,
            };
            marked(&mut out, piece, skip, *number);
        }
        done = run.end;
    }
    out.push_str(&text[done..]);
    out
}

/// Marks `piece` but its first `skip` bytes and the spaces around the rest.
fn marked(out: &mut String, piece: &str, skip: usize, number: usize) {
    let (before, inside) = piece.split_at(skip);
    let body = inside.trim();
    if body.is_empty() {
        out.push_str(piece);
        return;
    }
    let start = inside.len() - inside.trim_start().len();
    out.push_str(before);
    out.push_str(&inside[..start]);
    out.push_str(&format!("{OPEN}{number}{NUMBERED}{body}{SHUT}"));
    out.push_str(&inside[start + body.len()..]);
}

/// How long the formula set apart that starts `text` is, to the end of its last line.
fn set_apart(text: &str) -> Option<usize> {
    let start = text.len() - text.trim_start().len();
    let inside = &text[start..];
    let close = match () {
        () if inside.starts_with("$$") => "$$".to_string(),
        () if inside.starts_with("\\[") => "\\]".to_string(),
        () => format!("\\end{{{}}}", inside.strip_prefix("\\begin{")?.split_once('}')?.0),
    };
    let end = start + 2 + inside[2..].find(&close)? + close.len();
    Some(text[end..].find('\n').map_or(text.len(), |at| end + at + 1))
}

/// The part of `run` in `text` that says what `said` says: its sentences that share the most of
/// its words, three at most and following each other. A course is often without a stop: its lines
/// then. A short run is wanted whole; nothing when none of a long one says enough.
pub fn narrow(text: &str, run: Range<usize>, said: &str) -> Option<Range<usize>> {
    if run.len() < SHORT {
        return Some(run);
    }
    let own = stems(said);
    if own.len() < 3 {
        return None;
    }
    // The sentences of the run, where each starts and ends.
    let mut sentences: Vec<Range<usize>> = Vec::new();
    let mut at = run.start;
    while at < run.end {
        let rest = &text[at..run.end];
        let start = at + rest.len() - rest.trim_start().len();
        if start >= run.end {
            break;
        }
        let mut length = sentence_end(&text[start..run.end]).max(1);
        if length > SHORT {
            let line = text[start..start + length].find('\n').filter(|line| *line > 0);
            length = line.unwrap_or(length);
        }
        let length =
            (start + length..=run.end).find(|&end| text.is_char_boundary(end)).unwrap_or(run.end) - start;
        sentences.push(start..(start + text[start..start + length].trim_end().len()));
        at = start + length;
    }
    let shared = |range: &Range<usize>| {
        let theirs = stems(&text[range.clone()]);
        own.iter().filter(|stem| theirs.contains(stem)).count()
    };
    let mut best: Option<(usize, Range<usize>)> = None;
    for first in 0..sentences.len() {
        for last in first..sentences.len().min(first + 3) {
            let span = sentences[first].start..sentences[last].end;
            let score = shared(&span);
            // One more sentence must say something more: the shortest of equals.
            let better = |(most, kept): &(usize, Range<usize>)| {
                score > *most || (score == *most && span.len() < kept.len())
            };
            if best.as_ref().is_none_or(better) {
                best = Some((score, span));
            }
        }
    }
    best.filter(|(score, _)| *score >= 3 && score * 10 >= own.len() * 4).map(|(_, span)| span)
}

/// A passage is long beyond that: highlighted whole, it would not say where to look.
const SHORT: usize = 240;

/// Lines that are not sentences: titles, tables, formulas set apart, rules.
fn unmarked(trimmed: &str) -> bool {
    trimmed.starts_with('#')
        || trimmed.starts_with('|')
        || trimmed.starts_with("$$")
        || trimmed.starts_with("\\[")
        || trimmed.starts_with("```")
        || matches!(trimmed, "---" | "***" | "___")
}

/// The line after what starts it as a list entry or a quote.
fn prefixed(line: &str) -> &str {
    let mut rest = line.trim_start();
    loop {
        let before = rest;
        for mark in ["- ", "* ", "+ ", "• ", "> "] {
            rest = rest.strip_prefix(mark).unwrap_or(rest).trim_start();
        }
        let figures = rest.bytes().take_while(u8::is_ascii_digit).count();
        if figures > 0 && rest[figures..].starts_with(['.', ')']) && rest[figures + 1..].starts_with(' ') {
            rest = rest[figures + 1..].trim_start();
        }
        if rest.len() == before.len() {
            return rest;
        }
    }
}

/// Where the first sentence of `text` ends, the spaces after it with it.
fn sentence_end(text: &str) -> usize {
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if !matches!(c, '.' | '!' | '?' | '…') {
            continue;
        }
        let mut end = at + c.len_utf8();
        // « ?! », « ... », a closing quote or emphasis.
        while let Some(&(next, c)) = chars.peek() {
            if matches!(c, '.' | '!' | '?' | '…' | '»' | '"' | ')' | '*') {
                end = next + c.len_utf8();
                chars.next();
            } else {
                break;
            }
        }
        let after = &text[end..];
        let spaces = after.len() - after.trim_start_matches([' ', '\u{a0}', '\n', '\r']).len();
        if spaces == 0 {
            continue;
        }
        let next = after[spaces..].chars().next();
        // « p. 3 », « env. 20 » and the like go on.
        let short = text[..at].rsplit([' ', '(']).next().is_some_and(|word| word.chars().count() <= 3);
        let goes_on = next.is_none_or(|c| c.is_lowercase() || c.is_ascii_digit() && short);
        if !goes_on || next.is_none() {
            return end + spaces;
        }
    }
    text.len()
}

/// The passages a sentence names, `[E2]` being the second, from 0.
fn named(sentence: &str) -> Vec<usize> {
    let mut found = Vec::new();
    let mut rest = sentence;
    while let Some(at) = rest.find('[') {
        let after = &rest[at..];
        if let Some(length) = named_at(after) {
            for part in after[1..length - 1].split([',', ';']) {
                let number = part.trim().trim_start_matches(['E', 'e']);
                if let Some(number) = number.parse::<usize>().ok().filter(|&number| number > 0) {
                    found.push(number - 1);
                }
            }
            rest = &after[length..];
        } else {
            rest = &rest[at + 1..];
        }
    }
    found
}

/// The sources a sentence names, `[Le cours.pdf, p.2]` or `[Le cours.md]`, each with the passages
/// it may mean. Brackets that name no known course, an interval `[0, 1]` among them, are left.
fn mentioned(sentence: &str, sources: &[Option<Source>]) -> Vec<(Range<usize>, Vec<usize>)> {
    let bare = |name: &str| {
        let name = name.trim();
        let name = match name.rsplit_once('.') {
            Some((stem, extension))
                if (2..=5).contains(&extension.len()) && extension.chars().all(char::is_alphanumeric) =>
            {
                stem
            }
            _ => name,
        };
        plain(name).trim().to_string()
    };
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = sentence[from..].find('[') {
        let start = from + at;
        let Some(length) = sentence[start..].find(']').filter(|&length| length <= 240) else { break };
        let inside = &sentence[start + 1..start + length];
        from = start + length + 1;
        if inside.contains(['[', '\n']) {
            continue;
        }
        let mut meant = Vec::new();
        for part in inside.split(';') {
            let (name, page) = match part.rsplit_once(',') {
                Some((name, page)) => {
                    let digits = page.trim().trim_start_matches(['p', 'P']).trim_start_matches('.').trim();
                    match digits.parse::<u32>() {
                        Ok(page) => (name, Some(page)),
                        Err(_) => (part, None),
                    }
                }
                None => (part, None),
            };
            let name = bare(name);
            if name.is_empty() {
                continue;
            }
            let same = |source: &Source| bare(&source.name) == name;
            let of_course: Vec<usize> = sources
                .iter()
                .enumerate()
                .filter(|(_, source)| source.as_ref().is_some_and(same))
                .map(|(at, _)| at)
                .collect();
            let on_page: Vec<usize> = of_course
                .iter()
                .copied()
                .filter(|&at| {
                    page.is_some() && sources[at].as_ref().is_some_and(|source| source.page == page)
                })
                .collect();
            meant.extend(if on_page.is_empty() { of_course } else { on_page });
        }
        if !meant.is_empty() {
            found.push((start..start + length + 1, meant));
        }
    }
    found
}

/// How long the `[E2]` or `[E1, E3]` at the start of `text` is.
fn named_at(text: &str) -> Option<usize> {
    let inside = text.strip_prefix('[')?;
    let end = inside.find(']')?;
    let body = &inside[..end];
    let each = body.split([',', ';']).map(str::trim);
    let valid = !body.is_empty()
        && each.clone().all(|part| {
            let number = part.strip_prefix('E').or_else(|| part.strip_prefix('e'));
            number.is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
        });
    valid.then_some(end + 2)
}

/// The passage a sentence says the most of, if it says enough of one.
fn closest(sentence: &str, passages: &[Vec<String>]) -> Option<usize> {
    let own = stems(sentence);
    if own.len() < 3 {
        return None;
    }
    let mut best: Option<(usize, usize)> = None;
    for (at, passage) in passages.iter().enumerate() {
        let shared = own.iter().filter(|stem| passage.contains(stem)).count();
        if best.is_none_or(|(_, most)| shared > most) {
            best = Some((at, shared));
        }
    }
    let (at, shared) = best?;
    (shared >= 3 && shared * 10 >= own.len() * 3).then_some(at)
}

/// The words of a text that carry its meaning, cut to their first letters: « fabriquent » and
/// « fabrique » are the same.
fn stems(text: &str) -> Vec<String> {
    // The commands of a formula, `\frac`, are no words: every formula has the same ones.
    let mut words = String::with_capacity(text.len());
    for (at, part) in unmarked_text(text).split('\\').enumerate() {
        words.push(' ');
        words.push_str(if at > 0 {
            part.trim_start_matches(|c: char| c.is_ascii_alphabetic())
        } else {
            part
        });
    }
    let plain = plain(&words);
    let mut stems: Vec<String> = Vec::new();
    for word in plain.split(|c: char| !c.is_alphanumeric()) {
        let length = word.chars().count();
        if length < 4 || EMPTY.split(' ').any(|empty| empty == word) {
            continue;
        }
        let stem: String = word.chars().take(6).collect();
        if !stems.contains(&stem) {
            stems.push(stem);
        }
    }
    stems
}

/// Words every sentence may have.
const EMPTY: &str = "alors aussi autre autres avant avec avoir avons cela celle celles celui cette ceux chaque comme \
    comment dans depuis donc dont elle elles encore entre etre etait faire fait font leur leurs mais meme \
    moins notre nous parce pendant peut plus pour pourquoi quand quel quelle quelles quels sans selon sera \
    sont sous tous tout toute toutes tres votre vous ainsi apres cours document passage texte page";

#[cfg(test)]
mod tests {
    use super::*;

    const COURSE: [&str; 3] = [
        "À la lumière, la plante absorbe du dioxyde de carbone par les stomates de ses feuilles et de \
         l'eau par ses racines. Grâce à l'énergie lumineuse, elle les transforme en glucose et rejette \
         du dioxygène.",
        "Ce glucose est une matière organique. La plante l'utilise pour produire l'énergie dont elle a \
         besoin, ou le stocke sous forme d'amidon dans ses feuilles, ses tubercules ou ses graines.",
        "L'eau iodée colore l'amidon en bleu-noir : seule la partie éclairée de la feuille devient \
         bleu-noire, la partie cachée ne change pas de couleur.",
    ];

    fn passages() -> Vec<Option<&'static str>> {
        COURSE.iter().map(|text| Some(*text)).collect()
    }

    #[test]
    fn a_sentence_goes_to_the_passage_it_says_the_most_of() {
        let answer = "Elles le fabriquent elles-mêmes, par la **photosynthèse**. Dans leurs feuilles, \
            elles captent la lumière, puis combinent le dioxyde de carbone de l'air avec l'eau puisée par \
            les racines pour produire du glucose, en rejetant du dioxygène.\n\nCe glucose leur sert de \
            carburant, ou il est mis en réserve sous forme d'amidon dans les feuilles, les tubercules et \
            les graines. Ton cours le vérifie avec l'eau iodée, qui colore l'amidon en bleu-noir.";
        let cited = cite(answer, &passages());
        assert_eq!(cited.order, vec![0, 1, 2]);
        assert_eq!(cited.cited, 3);
        assert!(
            cited.text.starts_with(
                "Elles le fabriquent elles-mêmes, par la **photosynthèse**. \u{E000}1\u{E002}Dans"
            )
        );
        assert!(cited.text.contains("en rejetant du dioxygène\u{E001}.\n\n\u{E000}2\u{E002}Ce glucose"));
        assert!(cited.text.ends_with("colore l'amidon en bleu-noir\u{E001}."));
        assert_eq!(unmarked_text(&cited.text), answer);
    }

    #[test]
    fn the_passages_the_model_names_win() {
        let answer = "Ton cours le dit très simplement [E3]. Rien à voir ici.";
        let cited = cite(answer, &passages());
        assert_eq!(cited.order, vec![2, 0, 1]);
        assert_eq!(cited.cited, 1);
        assert_eq!(cited.text, "\u{E000}1\u{E002}Ton cours le dit très simplement\u{E001}. Rien à voir ici.");
        assert_eq!(clean("Le glucose [E1, E2] et l'amidon [E3]."), "Le glucose et l'amidon.");
        assert_eq!(clean("Un tableau [voir plus bas] [E] reste."), "Un tableau [voir plus bas] [E] reste.");
    }

    #[test]
    fn what_is_not_a_sentence_or_not_known_stays_as_it_is() {
        let answer = "## La photosynthèse du glucose et du dioxygène\n| feuilles | racines | glucose |\n\
            ```\nle dioxyde de carbone et le glucose et le dioxygène.\n```";
        let cited = cite(answer, &passages());
        assert_eq!(cited.text, answer);
        assert_eq!(cited.cited, 0);
        // A passage whose text is lost can be named, never guessed.
        let lost = [None, Some(COURSE[1])];
        let cited = cite("La plante rejette du dioxygène [E1]. Bonjour.", &lost);
        assert_eq!(cited.text, "La plante rejette du dioxygène. Bonjour.");
        assert_eq!(cited.order, vec![1]);
    }

    #[test]
    fn list_entries_keep_their_mark_in_front() {
        let answer = "- L'eau iodée colore l'amidon en bleu-noir sur la partie éclairée de la feuille.\n\
            2. Le glucose est stocké en amidon dans les tubercules et les graines.";
        let cited = cite(answer, &passages());
        assert!(cited.text.starts_with("- \u{E000}1\u{E002}L'eau iodée"));
        assert!(cited.text.contains("\n2. \u{E000}2\u{E002}Le glucose"));
    }

    #[test]
    fn short_words_with_a_stop_do_not_end_a_sentence() {
        let text = "Voir p. 3 du cours, puis la suite. Ensuite autre chose.";
        assert_eq!(sentence_end(text), "Voir p. 3 du cours, puis la suite. ".len());
        assert_eq!(sentence_end("Une seule phrase"), "Une seule phrase".len());
    }

    #[test]
    fn a_passage_is_found_in_its_course_whatever_its_spaces() {
        let page = "Titre\n\nLes feuilles contiennent des cellules.\nÀ la lumière, la plante\nabsorbe du \
            dioxyde de carbone. Fin.";
        let found = locate(page, "À la lumière, la plante absorbe du dioxyde de carbone.").expect("found");
        assert_eq!(&page[found.clone()], "À la lumière, la plante\nabsorbe du dioxyde de carbone.");
        // Cut short, or changed at its end: as far as it is the same.
        let found = locate(page, "À la lumière, la plante absorbe du dioxyde d'azote.").expect("found");
        assert_eq!(&page[found], "À la lumière, la plante\nabsorbe du dioxyde d");
        assert_eq!(locate(page, "Rien de tout cela ici"), None);
        assert_eq!(locate(page, "court"), None);
    }

    #[test]
    fn a_course_named_by_the_model_gives_way_to_its_number() {
        let course = "La photosynthèse se déroule dans les chloroplastes. La chlorophylle capte la lumière.";
        let other = "La respiration consomme du dioxygène et rejette du dioxyde de carbone.";
        let sources = [
            Some(Source { name: "La photosynthèse.md".into(), page: Some(1) }),
            Some(Source { name: "La respiration".into(), page: Some(1) }),
        ];
        // Too few words in common: the name alone ties it.
        let answer = "Elle se passe dans la feuille [La photosynthèse.md, p.1]. Un intervalle [0, 1] reste.";
        let cited = cite_from(answer, &[Some(course), Some(other)], &sources, &[]);
        assert_eq!(unmarked_text(&cited.text), "Elle se passe dans la feuille. Un intervalle [0, 1] reste.");
        assert_eq!(cited.order[..cited.cited], [0]);
        // Its own paragraph after it, and a question, are not tied by their words.
        let answer = "La photosynthèse se déroule dans les chloroplastes [La photosynthèse.md, p.1].\n\n\
            Au-delà du cours, la chlorophylle des chloroplastes capte la lumière.\n\n\
            Veux-tu une question sur la chlorophylle des chloroplastes et la lumière ?";
        let cited = cite_from(answer, &[Some(course)], &sources[..1], &[]);
        assert_eq!(cited.text.matches(BADGE).count(), 1, "{}", cited.text);
        // A course the answer names that is not among the passages stays written.
        let cited = cite_from("Vu dans [Autre cours.pdf, p.3].", &[Some(course)], &sources[..1], &[]);
        assert_eq!(unmarked_text(&cited.text), "Vu dans [Autre cours.pdf, p.3].");
    }

    #[test]
    fn a_long_passage_is_narrowed_to_what_the_answer_says() {
        let filler = "Ligne sans rapport avec la question posee.\n".repeat(8);
        let page =
            format!("{filler}La photosynthese des feuilles fabrique du glucose grace a la lumiere. {filler}");
        let run = 0..page.len();
        let marked = cite(
            "La photosynthese des feuilles vertes fabrique du glucose avec la lumiere du soleil.",
            &[Some(&page)],
        );
        assert_eq!(marked.order, [0]);
        let narrowed = marked.places[0].clone().expect("a place");
        assert_eq!(&page[narrowed], "La photosynthese des feuilles fabrique du glucose grace a la lumiere.");
        // Nothing said of it: no place rather than all of it.
        assert_eq!(narrow(&page, run, "Rien de tout cela ici, vraiment rien."), None);
        assert_eq!(narrow("court", 0..5, "Rien de tout cela"), Some(0..5));
    }

    #[test]
    fn a_passage_is_marked_line_by_line() {
        let page = "# Titre\n- premier point\nsuite du texte\n\nautre";
        let start = page.find("point").expect("there");
        let end = page.find(" du").expect("there");
        let marked = mark(page, &[(start..end, 2)]);
        assert_eq!(
            marked,
            "# Titre\n- premier \u{E000}2\u{E002}point\u{E003}\n\u{E000}2\u{E002}suite\u{E003} du texte\n\nautre"
        );
        assert_eq!(unmarked_text(&marked), page);
        // A title inside is still one.
        let marked = mark(page, &[(0..page.len(), 1)]);
        assert!(
            marked
                .starts_with("# \u{E000}1\u{E002}Titre\u{E003}\n- \u{E000}1\u{E002}premier point\u{E003}\n")
        );
        // A rule too, which a mark would turn into words.
        let ruled = "avant\n---\napres";
        assert_eq!(
            mark(ruled, &[(0..ruled.len(), 1)]),
            "\u{E000}1\u{E002}avant\u{E003}\n---\n\u{E000}1\u{E002}apres\u{E003}"
        );
    }
}
