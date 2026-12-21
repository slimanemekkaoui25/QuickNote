//! The very place of a course a sentence of an answer speaks of. The AI shows it right after the
//! source it names, by its first and its last words: `[Le cours.pdf, p.2]⟪premiers mots⟫⟪derniers
//! mots⟫`. That is never read by the student: it is lifted from the answer, kept beside it, and
//! only used to highlight the course.

use std::ops::Range;

use serde::{Deserialize, Serialize};

const OPEN: char = '⟪';
const CLOSE: char = '⟫';
/// In the place of what was lifted, while the answer is looked over: a number between them.
const HELD: char = '\u{E004}';
const LET: char = '\u{E005}';
/// The longest the AI writes of a course to show a place of it, and the longest place.
const LONGEST: usize = 400;
const WIDEST: usize = 1200;

/// A place of a course, by its first and its last words. The last are empty when the first say all.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Spot {
    /// The source it goes with: how many `[` come before its own in the answer.
    pub bracket: usize,
    pub from: String,
    pub to: String,
}

/// The first and the last words of a place.
pub type Ends = (String, String);

/// What is between the first marks of `text` when it starts with them, and what follows.
fn between(text: &str) -> Option<(&str, &str)> {
    let inside = text.strip_prefix(OPEN)?;
    let end = inside.find(CLOSE)?;
    let said = &inside[..end];
    (said.chars().count() <= LONGEST && !said.contains(OPEN))
        .then(|| (said, &inside[end + CLOSE.len_utf8()..]))
}

/// Without the places it shows: each is added to `places`, and its number stays where it was.
pub fn lift(text: &str, places: &mut Vec<Ends>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(OPEN) {
        out.push_str(rest[..at].trim_end_matches(' '));
        let Some((from, after)) = between(&rest[at..]) else {
            // Never closed: nothing of it is for the student.
            let line = rest[at..].find('\n').map_or(rest.len(), |end| at + end);
            rest = &rest[line..];
            continue;
        };
        rest = after;
        let mut to = "";
        if let Some((last, after)) = between(rest.trim_start_matches(' ')) {
            (to, rest) = (last, after);
        }
        out.push_str(&format!("{HELD}{}{LET}", places.len()));
        places.push((from.trim().into(), to.trim().into()));
    }
    out.push_str(rest);
    out
}

/// The parts of a text around the numbers [`lift`] left in it.
fn parts(text: &str) -> impl Iterator<Item = (&str, Option<usize>)> {
    let mut rest = Some(text);
    std::iter::from_fn(move || {
        let text = rest?;
        let found = text.split_once(HELD).and_then(|(before, after)| {
            let (number, after) = after.split_once(LET)?;
            Some((before, number.parse().ok(), after))
        });
        match found {
            Some((before, number, after)) => {
                rest = Some(after);
                Some((before, number))
            }
            None => {
                rest = None;
                Some((text, None))
            }
        }
    })
}

/// The places written back where they were lifted from, for the AI to read its answer again.
pub fn restore(text: &str, places: &[Ends]) -> String {
    let mut out = String::new();
    for (before, number) in parts(text) {
        out.push_str(before);
        if let Some((from, to)) = number.and_then(|number| places.get(number)) {
            out.push_str(&format!("{OPEN}{from}{CLOSE}"));
            if !to.is_empty() {
                out.push_str(&format!("{OPEN}{to}{CLOSE}"));
            }
        }
    }
    out
}

/// The answer as it is kept, and the places it shows, each with the source named just before it.
pub fn settle(text: &str, places: &[Ends]) -> (String, Vec<Spot>) {
    let (mut out, mut spots) = (String::with_capacity(text.len()), Vec::new());
    for (before, number) in parts(text) {
        out.push_str(before);
        let Some((from, to)) = number.and_then(|number| places.get(number)) else { continue };
        let line = out.rfind('\n').map_or(0, |at| at + 1);
        if out[line..].contains('[') && !from.is_empty() {
            let bracket = out.matches('[').count() - 1;
            spots.push(Spot { bracket, from: from.clone(), to: to.clone() });
        }
    }
    (out, spots)
}

/// An answer still being written, without the places it shows nor the start of one.
pub fn hidden(text: &str) -> String {
    let lifted = lift(text, &mut Vec::new());
    parts(&lifted).map(|(before, _)| before).collect()
}

/// A letter or a figure of a text, as it is compared, and where it is.
struct Letter {
    sign: char,
    at: Range<usize>,
}

/// The letters and figures of a text, whatever its spaces, its signs and its accents: the AI may
/// write `\frac{U'}{V^2}` for what the course writes U'/V².
fn letters(text: &str) -> Vec<Letter> {
    let mut out = Vec::new();
    let mut signs = text.char_indices().peekable();
    while let Some((at, sign)) = signs.next() {
        if sign == '\\' {
            while signs.next_if(|(_, sign)| sign.is_ascii_alphabetic()).is_some() {}
            continue;
        }
        let sign = match sign {
            '⁰' | '₀' => '0',
            '¹' | '₁' => '1',
            '²' | '₂' => '2',
            '³' | '₃' => '3',
            sign => sign,
        };
        if !sign.is_alphanumeric() {
            continue;
        }
        let sign = match sign.to_lowercase().next().unwrap_or(sign) {
            'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            sign => sign,
        };
        let end = signs.peek().map_or(text.len(), |(next, _)| *next);
        out.push(Letter { sign, at: at..end });
    }
    out
}

/// Where `wanted` is among `letters`, as whole words when it is short.
fn everywhere(text: &str, letters: &[Letter], wanted: &[Letter]) -> Vec<usize> {
    let long = wanted.len();
    if long == 0 || long > letters.len() {
        return Vec::new();
    }
    let alone = |at: usize| {
        let before = text[..letters[at].at.start].chars().next_back();
        let after = text[letters[at + long - 1].at.end..].chars().next();
        long > 6 || [before, after].into_iter().flatten().all(|sign| !sign.is_alphanumeric())
    };
    (0..=letters.len() - long)
        .filter(|&at| wanted.iter().zip(&letters[at..]).all(|(a, b)| a.sign == b.sign) && alone(at))
        .collect()
}

/// Where the place is in `text`, or nothing when it is not there: the AI may have made it up.
pub fn find(text: &str, spot: &Spot) -> Option<Range<usize>> {
    let all = letters(text);
    let place = |first: usize, last: usize| all[first].at.start..all[last].at.end;
    let (from, to) = (letters(&spot.from), letters(&spot.to));
    let starts = everywhere(text, &all, &from);
    if !to.is_empty() {
        let ends = everywhere(text, &all, &to);
        // From the first words to the nearest last ones after them.
        let mut best: Option<(usize, usize)> = None;
        for &first in &starts {
            for last in ends.iter().map(|end| end + to.len() - 1) {
                let fits = last + 1 >= first + from.len() && last - first < WIDEST;
                if fits && best.is_none_or(|(from, to)| last - first < to - from) {
                    best = Some((first, last));
                }
            }
        }
        if let Some((first, last)) = best {
            return Some(place(first, last));
        }
    }
    if from.len() >= 3
        && let Some(&first) = starts.first()
    {
        return Some(place(first, first + from.len() - 1));
    }
    // Both ends between one pair of marks: « début … fin ».
    if to.is_empty() {
        for dots in ["…", "..."] {
            if let Some((from, to)) = spot.from.split_once(dots)
                && letters(to).len() >= 2
            {
                let apart = Spot { bracket: spot.bracket, from: from.into(), to: to.into() };
                return find(text, &apart);
            }
        }
    }
    alike(text, &from, &to)
}

/// The lines that are nearly what the AI wrote of them, three at most: a formula is often written
/// down in another way than it was read.
fn alike(text: &str, from: &[Letter], to: &[Letter]) -> Option<Range<usize>> {
    let pairs = |signs: &[char]| signs.windows(2).map(|two| (two[0], two[1])).collect::<Vec<_>>();
    let wanted: Vec<char> = from.iter().chain(to).map(|letter| letter.sign).collect();
    if wanted.len() < 8 {
        return None;
    }
    let wanted = pairs(&wanted);
    let mut lines: Vec<Range<usize>> = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let start = at + line.len() - line.trim_start().len();
        if !line.trim().is_empty() {
            lines.push(start..at + line.trim_end().len());
        }
        at += line.len();
    }
    let mut best: Option<(f64, Range<usize>)> = None;
    for first in 0..lines.len() {
        for last in first..lines.len().min(first + 3) {
            let span = lines[first].start..lines[last].end;
            let theirs: Vec<char> = letters(&text[span.clone()]).iter().map(|letter| letter.sign).collect();
            let theirs = pairs(&theirs);
            if theirs.len() > wanted.len() * 3 {
                break;
            }
            let mut left = theirs.clone();
            let shared = wanted.iter().filter(|pair| {
                let known = left.iter().position(|other| other == *pair);
                known.map(|at| left.swap_remove(at)).is_some()
            });
            let score = 2.0 * shared.count() as f64 / (wanted.len() + theirs.len()) as f64;
            if best.as_ref().is_none_or(|(most, _)| score > *most) {
                best = Some((score, span));
            }
        }
    }
    best.filter(|(score, _)| *score >= 0.7).map(|(_, span)| span)
}

/// The same place, wide enough to be marked: a formula, a code or a cell of a table is whole or not
/// at all.
pub fn whole(text: &str, place: Range<usize>) -> Range<usize> {
    let mut place = place;
    let line = |at: usize| {
        let start = text[..at].rfind('\n').map_or(0, |at| at + 1);
        let end = text[at..].find('\n').map_or(text.len(), |end| at + end);
        (start, end, text[start..end].trim_start().starts_with('|'))
    };
    let (start, _, row) = line(place.start);
    if row {
        place.start = text[start..place.start].rfind('|').map_or(place.start, |at| start + at + 1);
    }
    let (_, end, row) = line(place.end);
    if row {
        place.end = text[place.end..end].find('|').map_or(place.end, |at| place.end + at);
    }
    let mut at = 0;
    while let Some(found) = text[at..].find(['$', '\\', '`']).map(|found| at + found) {
        let rest = &text[found..];
        let known = [("$$", "$$"), ("\\[", "\\]"), ("\\(", "\\)"), ("$", "$"), ("`", "`")];
        let closed = known.into_iter().find_map(|(open, close)| {
            let inside = rest.strip_prefix(open)?;
            let end = inside.find(close).filter(|end| *end > 0)?;
            let one_line = open.len() == 2 && open != "\\(" || !inside[..end].contains('\n');
            one_line.then_some(open.len() + end + close.len())
        });
        let Some(length) = closed else {
            at = found + 1;
            continue;
        };
        let formula = found..found + length;
        if formula.start < place.end && place.start < formula.end {
            place = place.start.min(formula.start)..place.end.max(formula.end);
        }
        at = formula.end;
    }
    place
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(from: &str, to: &str) -> Spot {
        Spot { bracket: 0, from: from.into(), to: to.into() }
    }

    fn found<'t>(text: &'t str, from: &str, to: &str) -> Option<&'t str> {
        find(text, &spot(from, to)).map(|place| &text[whole(text, place)])
    }

    #[test]
    fn a_place_is_lifted_then_kept_with_its_source() {
        let says = "**Correct [A.pdf, p.1].**\n* La formule est fausse [A.pdf, p.1]⟪(1/V)'⟫ ⟪U²⟫.\n\
            * Un mot est coupé [A.pdf, p.1] ⟪Proba\nbilité⟫, et [0, 1] reste.";
        let mut places = Vec::new();
        let lifted = lift(says, &mut places);
        assert_eq!(places.len(), 2);
        assert!(!lifted.contains(['⟪', '⟫']));
        // The AI reads it again as it wrote it.
        assert_eq!(restore(&lifted, &places), says.replace("⟫ ⟪", "⟫⟪").replace("] ⟪", "]⟪"));
        let (kept, spots) = settle(&lifted, &places);
        assert_eq!(
            kept,
            "**Correct [A.pdf, p.1].**\n* La formule est fausse [A.pdf, p.1].\n\
             * Un mot est coupé [A.pdf, p.1], et [0, 1] reste."
        );
        assert_eq!(spots.iter().map(|spot| spot.bracket).collect::<Vec<_>>(), [1, 2]);
        assert_eq!((spots[0].from.as_str(), spots[0].to.as_str()), ("(1/V)'", "U²"));
        // Inside the brackets of the source, or without one.
        let mut places = Vec::new();
        let lifted = lift("Vu [A.pdf, p.1 ⟪ici⟫]. Rien ⟪là⟫.\nRien ⟪non plus⟫.", &mut places);
        let (kept, spots) = settle(&lifted, &places);
        assert_eq!(kept, "Vu [A.pdf, p.1]. Rien.\nRien.");
        assert_eq!(spots.iter().filter(|spot| spot.from == "non plus").count(), 0);
    }

    #[test]
    fn nothing_of_it_shows_while_it_is_written() {
        let says = "La formule est fausse [A.pdf, p.1]⟪\\left(\\frac{1}{V}⟫⟪U²⟫. Fin.";
        for (at, _) in says.char_indices() {
            let shown = hidden(&says[..at]);
            assert!(!shown.contains(['⟪', '⟫', '\\', HELD, LET]), "{shown}");
        }
        assert_eq!(hidden(says), "La formule est fausse [A.pdf, p.1]. Fin.");
        assert_eq!(
            hidden("Jamais fermé [A.pdf, p.1]⟪oups\nLa suite."),
            "Jamais fermé [A.pdf, p.1]\nLa suite."
        );
    }

    #[test]
    fn a_place_goes_from_its_first_words_to_its_last() {
        let text = "Les dérivées\n(U+V)' = U' + V'\n(U/V)' = (U'V - UV')/V²\n(1/V)' = -U'/U²\n\
            Les probabilités\nP(A) = somme des Proba\nbilité de chaque branche.";
        assert_eq!(found(text, "(1/V)'", "-U'/U²"), Some("1/V)' = -U'/U²"));
        // As the AI writes formulas.
        let latex = "\\left(\\frac{1}{V}\\right)' = -\\frac{U'}{U^2}";
        assert_eq!(found(text, latex, ""), Some("1/V)' = -U'/U²"));
        assert_eq!(found(text, "somme des probabilité", ""), Some("somme des Proba\nbilité"));
        assert_eq!(
            found(text, "Les probabilites … chaque branche", ""),
            Some(&text[text.find("Les prob").unwrap()..text.len() - 1])
        );
        // Made up, or too short to say where.
        assert_eq!(found(text, "Le théorème de Pythagore", "de l'hypoténuse"), None);
        assert_eq!(found(text, "U", ""), None);
        // The last words are not there: the first ones only.
        assert_eq!(found(text, "Les probabilités", "la loi normale"), Some("Les probabilités"));
    }

    #[test]
    fn a_formula_or_a_cell_is_never_cut() {
        let text = "Avec $\\frac{1}{V}$ on a\n\n$$\n(1/V)' = -U'/U^2\n$$\n\n| Fonction | Dérivée |\n|---|---|\n\
            | 1/V quotient | -U'/U² faux |\n";
        assert_eq!(found(text, "on", ""), None, "too short");
        assert_eq!(found(text, "(1/V)' = -U'", ""), Some("$$\n(1/V)' = -U'/U^2\n$$"));
        assert_eq!(found(text, "quotient", ""), Some(" 1/V quotient "));
        assert_eq!(found(text, "quotient", "faux"), Some(" 1/V quotient | -U'/U² faux "));
        assert_eq!(whole("Prix : 5 $ ou 6", 0..4), 0..4);
    }
}
