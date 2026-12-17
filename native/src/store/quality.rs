//! How far the text read in a document can be trusted.

use icu_properties::CodePointMapData;
use icu_properties::props::{GeneralCategory, GeneralCategoryGroup};
use serde_json::{Value, json};

use super::loose::{figure, length, round, space, text};
use super::notions::plain;
use super::number;
use super::shape::tidy;

/// Below, a text is too short to say anything, or to be sure of it.
const SHORT: usize = 45;
const GOOD: usize = 120;

/// Words that a course in French always has some of. Those written twice count twice.
const COMMON: [&str; 33] = [
    "avec",
    "dans",
    "pour",
    "les",
    "des",
    "une",
    "un",
    "est",
    "sont",
    "exercice",
    "exercices",
    "enonce",
    "enonce",
    "solution",
    "corrige",
    "corrige",
    "determiner",
    "determiner",
    "calculer",
    "montrer",
    "justifier",
    "question",
    "coordonnees",
    "coordonnees",
    "fonction",
    "suite",
    "triangle",
    "droite",
    "point",
    "vecteur",
    "chapitre",
    "methode",
    "methode",
];

/// What school is about. In this order: the first one near enough is the one suggested.
const LEXICON: [&str; 65] = [
    "allemagne",
    "analyse",
    "angle",
    "auteur",
    "bataille",
    "biologie",
    "calcul",
    "capitale",
    "cellule",
    "chapitre",
    "chimie",
    "concept",
    "conclusion",
    "cours",
    "date",
    "definition",
    "demonstration",
    "document",
    "empire",
    "energie",
    "entretien",
    "entrevue",
    "equation",
    "etat",
    "etats",
    "etude",
    "evenement",
    "exemple",
    "exercice",
    "fonction",
    "formule",
    "france",
    "guerre",
    "histoire",
    "hypothese",
    "italie",
    "lumiere",
    "mathematiques",
    "methode",
    "nationalisme",
    "notion",
    "objectif",
    "paragraphe",
    "personnage",
    "philosophie",
    "photosynthese",
    "plombieres",
    "proclamation",
    "propriete",
    "question",
    "rattachement",
    "reponse",
    "revolution",
    "royaume",
    "sardaigne",
    "science",
    "soderino",
    "solferino",
    "tableau",
    "texte",
    "theoreme",
    "toscane",
    "transforme",
    "unification",
    "venetie",
];

pub(crate) fn is(c: char, group: GeneralCategoryGroup) -> bool {
    group.contains(CodePointMapData::<GeneralCategory>::new().get(c))
}

pub(crate) fn letter(c: char) -> bool {
    is(c, GeneralCategoryGroup::Letter)
}

/// The words of three letters or more.
fn words(text: &str) -> Vec<&str> {
    text.split(|c| !letter(c)).filter(|word| word.chars().nth(2).is_some()).collect()
}

/// Whether one of these words is there, whole. `text` has no accents nor capitals.
pub fn says(text: &str, words: &[&str]) -> bool {
    words.iter().any(|word| text.match_indices(word).any(|(at, _)| whole(text, at, at + word.len())))
}

fn whole(text: &str, from: usize, to: usize) -> bool {
    let inside = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    !inside(text[..from].chars().next_back()) && !inside(text[to..].chars().next())
}

/// Whether a page is named by its number, as in « page 12 ».
pub fn paged(text: &str) -> bool {
    text.match_indices("page").any(|(at, word)| {
        let digits = text[at + word.len()..].trim_start_matches(space);
        let rest = digits.trim_start_matches(|c: char| c.is_ascii_digit());
        rest.len() < digits.len() && whole(text, at, text.len() - rest.len())
    })
}

/// What a text is worth, from its length, its words and how sure the reading was. An unknown
/// confidence counts for zero, as `Number(null)` does.
pub fn evaluate(said: &str, confidence: f64) -> Value {
    let cleaned = tidy(said);
    let long = length(&cleaned);
    let bare = plain(&cleaned);
    let words = words(&bare).len();
    let expected = |c: &char| {
        space(*c)
            || ".,;:!?()[]{}'\"’+-*/=<>_%€".contains(*c)
            || letter(*c)
            || is(*c, GeneralCategoryGroup::Number)
    };
    let strange = match long {
        0 => 1.0,
        _ => 1.0 - bare.chars().filter(expected).count() as f64 / long as f64,
    };
    let common = COMMON.iter().filter(|word| says(&bare, &[word])).count();
    let plausibility = plausibility(&cleaned);
    let confidence = confidence.clamp(0.0, 1.0);

    let mut score = 0.0;
    score += (long as f64 / 12.0).min(35.0);
    score += (words as f64 * 1.25).min(28.0);
    score += (common as f64 * 3.0).min(12.0);
    score += (15.0 - strange * 65.0).max(0.0);
    score += confidence * 10.0;
    score -= figure(&plausibility, "penalty").unwrap_or_default() * 25.0;
    let score = round(score.clamp(0.0, 100.0));

    let mut warnings = Vec::new();
    let mut warn = |when: bool, text: &str| when.then(|| warnings.push(text.to_string()));
    warn(long == 0, "aucun texte extrait");
    warn(long > 0 && long < SHORT, "texte très court");
    warn(words < 8 && long > GOOD, "peu de mots exploitables");
    warn(strange > 0.18, "caractères suspects");
    warn(plausibility["shouldReview"] == true, "mots OCR potentiellement errones");
    warn(confidence < 0.72, "confiance OCR faible");

    let sure = score >= 38.0 && long >= 20 && words >= 4 && confidence >= 0.9;
    let level = if score >= 68.0 && long >= GOOD && words >= 18 {
        "good"
    } else if (score >= 38.0 && long >= SHORT && words >= 6) || sure {
        "medium"
    } else if long > 0 {
        "weak"
    } else {
        "failed"
    };
    json!({
        "level": level,
        "score": number(score),
        "confidence": number(confidence),
        "textLength": long,
        "wordCount": words,
        "suspiciousRatio": number(round(strange * 10_000.0) / 10_000.0),
        "plausibility": plausibility,
        "warnings": warnings,
    })
}

/// The same for a document, from its pages.
pub fn of_pages(said: &str, pages: &[Value], method: &str) -> Value {
    let mut quality = evaluate(said, mean(pages, "confidence").unwrap_or_default());
    let empty = pages.iter().filter(|page| text(&page["text"]).trim_matches(space).is_empty()).count();
    if empty > 0
        && let Some(warnings) = quality["warnings"].as_array_mut()
    {
        warnings.push(json!(format!("{empty} page(s) sans texte")));
    }
    let written = usize::from(quality["textLength"] != 0);
    quality["pageCount"] = json!(if pages.is_empty() { written } else { pages.len() });
    quality["emptyPages"] = json!(empty);
    quality["extractionMethod"] = json!(method);
    quality
}

/// The mean of a field, to the thousandth.
pub fn mean(items: &[Value], field: &str) -> Option<f64> {
    let figures: Vec<f64> = items.iter().filter_map(|item| figure(item, field)).collect();
    let sum = figures.iter().fold(0.0, |sum, figure| sum + figure);
    (!figures.is_empty()).then(|| round(sum / figures.len() as f64 * 1000.0) / 1000.0)
}

/// Whether the words look like words, or like what a machine misread.
pub(crate) fn plausibility(said: &str) -> Value {
    plausibility_with(said, &[])
}

/// The same, these texts' words known too: the corrections a student already made.
pub(crate) fn plausibility_with(said: &str, known_too: &[String]) -> Value {
    let mut extra: Vec<String> = Vec::new();
    for value in known_too {
        for word in words(value) {
            let token = fold(word);
            if !token.is_empty() && !LEXICON.contains(&token.as_str()) && !extra.contains(&token) {
                extra.push(token);
            }
        }
    }
    let lexicon = Lexicon(&extra);
    let found = words(said);
    let (mut odd, mut known) = (Vec::new(), 0);
    for word in &found {
        let token = fold(word);
        if token.is_empty() {
            continue;
        }
        if lexicon.has(&token) {
            known += 1;
            continue;
        }
        let near = lexicon.nearest(&token);
        let malformed = stutters(&token) || (length(&token) >= 6 && !token.contains(vowel));
        if malformed || near.is_some() {
            odd.push(json!({
                "token": word,
                "suggestion": near.as_ref().map(|(word, _)| word.clone()),
                "distance": near.as_ref().map(|(_, distance)| *distance),
                "reason": if malformed { "malformed-token" } else { "near-known-word" },
            }));
        }
    }
    let share = odd.len() as f64 / found.len().max(1) as f64;
    let penalty = (share * 1.4).min(0.65);
    json!({
        "score": number(round((1.0 - penalty) * 1000.0) / 1000.0),
        "penalty": number(round(penalty * 1000.0) / 1000.0),
        "shouldReview": !odd.is_empty() && (share >= 0.12 || found.len() <= 5),
        "suspiciousTokens": odd,
        "checkedTokens": found.len(),
        "knownTokens": known,
    })
}

pub(crate) fn fold(word: &str) -> String {
    let kept = |c: &char| letter(*c) || is(*c, GeneralCategoryGroup::Number) || *c == '-';
    plain(word).chars().filter(kept).collect()
}

fn vowel(c: char) -> bool {
    "aeiouy".contains(c)
}

/// Whether a letter comes four times in a row.
fn stutters(word: &str) -> bool {
    let letters: Vec<char> = word.chars().collect();
    letters.windows(4).any(|four| four.iter().all(|c| *c == four[0]))
}

/// The words of school, and those a student wrote, in the order they are tried.
struct Lexicon<'a>(&'a [String]);

impl Lexicon<'_> {
    fn has(&self, token: &str) -> bool {
        LEXICON.contains(&token) || self.0.iter().any(|word| word == token)
    }

    fn words(&self) -> impl Iterator<Item = &str> {
        LEXICON.iter().copied().chain(self.0.iter().map(String::as_str))
    }

    /// The word this one was probably meant to be, and how many letters away it is.
    fn nearest(&self, token: &str) -> Option<(String, usize)> {
        let long = length(token);
        let ends = ["er", "ir", "re", "e", "es", "ee", "ees", "s", "ent"];
        let stems = ends.iter().filter_map(|end| token.strip_suffix(end));
        if long < 4 || self.has(token) || stems.into_iter().any(|stem| length(stem) >= 4 && self.has(stem)) {
            return None;
        }
        let most = match long {
            ..=5 => 1,
            6..=9 => 2,
            _ => 3,
        };
        let first = token.encode_utf16().next();
        let mut best: Option<(&str, usize, f64)> = None;
        for word in self.words() {
            let size = length(word);
            if word.encode_utf16().next() != first || size.abs_diff(long) > most {
                continue;
            }
            let Some(distance) = distance(token, word, most) else { continue };
            let alike = 1.0 - distance as f64 / size.max(long) as f64;
            if alike >= 0.68 && best.is_none_or(|(_, least, most)| distance < least || alike > most) {
                best = Some((word, distance, alike));
            }
        }
        best.map(|(word, distance, _)| (word.to_string(), distance))
    }
}

/// The word of school this one was probably meant to be, and how many letters away it is.
#[cfg(test)]
fn nearest(token: &str) -> Option<(String, usize)> {
    Lexicon(&[]).nearest(token)
}

/// How many letters to change, add or take away, if no more than `most`.
fn distance(from: &str, to: &str, most: usize) -> Option<usize> {
    let (from, to): (Vec<u16>, Vec<u16>) = (from.encode_utf16().collect(), to.encode_utf16().collect());
    let mut former: Vec<usize> = (0..=to.len()).collect();
    for (i, left) in from.iter().enumerate() {
        let mut row = vec![i + 1];
        for (j, right) in to.iter().enumerate() {
            let swap = former[j] + usize::from(left != right);
            row.push(swap.min(former[j + 1] + 1).min(row[j] + 1));
        }
        former = row;
    }
    Some(former[to.len()]).filter(|distance| *distance <= most)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_named_by_its_number() {
        let named = ["page 12", "fiche page12.", "la page\n3"];
        assert!(named.iter().all(|text| paged(text)));
        let not = ["page", "pages 3", "homepage 3", "page 3a", "page_3"];
        assert!(not.iter().all(|text| !paged(text)));
    }

    #[test]
    fn a_misread_word_is_told_from_a_rare_one() {
        assert_eq!(nearest("photosynthase"), Some(("photosynthese".into(), 1)));
        // A word the student wrote in a correction is known from then on.
        let known = plausibility_with("Le mitochondrie", &["la mitochondrie".into()]);
        assert_eq!(known["suspiciousTokens"], json!([]));
        assert_eq!(nearest("chloroplaste"), None);
        assert_eq!(nearest("exercices"), None, "the plural of a known word");
        assert!(says("le td de maths", &["td"]) && !says("std", &["td"]));
    }
}
