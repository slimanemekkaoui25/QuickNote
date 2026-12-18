//! Reads the questions an AI wrote, under whatever names it gave them, and keeps only those that can
//! be asked: about the subject, with one right answer.

use regex::Regex;
use serde_json::{Value, json};

use super::Kind;
use crate::store::loose::{cut, either, length, list, pattern, text, truthy};
use crate::store::plain;

/// The longest text kept.
const LONGEST: usize = 3500;
/// The most sources of one question.
const SOURCES: usize = 5;
const FRONT: [&str; 8] = ["question", "prompt", "enonce", "énoncé", "front", "recto", "term", "concept"];
const BACK: [&str; 7] = ["answer", "reponse", "réponse", "solution", "back", "verso", "definition"];
const WHY: [&str; 9] = [
    "explanation",
    "explication",
    "takeaway",
    "a_retenir",
    "à retenir",
    "rationale",
    "justification",
    "answerExplanation",
    "correction",
];
const RIGHT: [&str; 15] = [
    "correctChoiceId",
    "correctAnswerId",
    "correct_answer_id",
    "correctAnswer",
    "correct_answer",
    "bonneReponse",
    "bonneRéponse",
    "bonne_reponse",
    "reponse_correcte",
    "réponse_correcte",
    "correct",
    "correctIndex",
    "correct_index",
    "answer",
    "reponse",
];
/// Words that name no notion.
const VAGUE: &str = " bibliotheque cela ceci complet complete complets completes notion notions principale \
    principales chapitre chapitres sujet matiere cours dessu dessus document documents entier entiere \
    ensemble integralite partir principaux precedent precedente source sources support supports tous \
    toute toutes ";

/// What the questions are to be about.
#[derive(Debug, Clone, Copy)]
pub struct About<'a> {
    pub kind: Kind,
    pub subject: &'a str,
    pub topic: &'a str,
}

/// Those that can be used, at most `most` of them.
pub fn read(said: &str, about: About, most: usize) -> Vec<Value> {
    let payload = payload(said);
    let raw = raw(&payload, about.kind);
    let mut items: Vec<Value> = if !raw.is_empty() {
        raw.iter().enumerate().filter_map(|(at, item)| item_of(item, about, at)).collect()
    } else {
        match about.kind {
            Kind::Flashcards => cards(said, about, most),
            Kind::Quiz => Vec::new(),
            Kind::Exercises => exercises(said, about),
        }
    };
    items.truncate(most);
    numbered(items, about.kind)
}

/// These then those, each question once.
pub fn joined(kept: Vec<Value>, more: Vec<Value>, kind: Kind, most: usize) -> Vec<Value> {
    let mut seen = Vec::new();
    let mut items = Vec::new();
    for item in kept.into_iter().chain(more) {
        let key = words(&text(&item["question"])).join(" ");
        if !key.is_empty() && !seen.contains(&key) {
            seen.push(key);
            items.push(item);
        }
    }
    items.truncate(most);
    numbered(items, kind)
}

fn numbered(mut items: Vec<Value>, kind: Kind) -> Vec<Value> {
    for (at, item) in items.iter_mut().enumerate() {
        item["id"] = named(kind, at).into();
    }
    items
}

fn named(kind: Kind, at: usize) -> String {
    let name = match kind {
        Kind::Flashcards => "flashcard",
        Kind::Quiz => "quiz",
        Kind::Exercises => "exercise",
    };
    format!("{name}:{}", at + 1)
}

/// The same text with its lines, but no needless space.
pub fn line(value: &Value, most: usize) -> String {
    let text = text(value).replace("\r\n", "\n").replace('\r', "\n");
    let text = pattern!(r"[ \t]+").replace_all(&text, " ");
    let text = pattern!(r"\n{3,}").replace_all(&text, "\n\n");
    cut(crate::store::loose::trim(&text), most).into()
}

fn words(said: &str) -> Vec<String> {
    let plain = plain(said);
    let words = plain.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty());
    words.map(String::from).collect()
}

/// What an AI answered in JSON, whatever it put around it.
pub(super) fn payload(said: &str) -> Value {
    let said = crate::store::loose::trim(said);
    let said = pattern!(r"(?i)^```(?:json|markdown)?\s*").replace(said, "");
    let said = pattern!(r"\s*```$").replace(&said, "");
    let said = said.trim();
    if let Ok(payload) = serde_json::from_str(said) {
        return payload;
    }
    let between = |open: char, close: char| {
        let (from, to) = (said.find(open)?, said.rfind(close)?);
        (to > from).then(|| serde_json::from_str::<Value>(&said[from..=to]).ok())?
    };
    between('{', '}').or_else(|| between('[', ']').map(|items| json!({ "items": items }))).unwrap_or_default()
}

fn raw(payload: &Value, kind: Kind) -> &[Value] {
    if payload.is_array() {
        return list(payload);
    }
    let names: &[&str] = match kind {
        Kind::Quiz => &["items", "questions", "quiz", "qcm"],
        Kind::Flashcards => &["items", "flashcards", "flash_cards", "cards", "cartes"],
        Kind::Exercises => &["items", "exercises"],
    };
    names.iter().find_map(|name| payload[*name].as_array()).map_or(&[], Vec::as_slice)
}

/// The first of these fields that holds something, were it a no or a zero.
fn first<'i>(item: &'i Value, fields: &[&str]) -> &'i Value {
    let says = |value: &&Value| match value {
        Value::Null => false,
        Value::Bool(_) | Value::Number(_) => true,
        value => !text(value).trim().is_empty(),
    };
    fields.iter().map(|field| &item[*field]).find(says).unwrap_or(&Value::Null)
}

fn item_of(item: &Value, about: About, at: usize) -> Option<Value> {
    let question = line(first(item, &FRONT), LONGEST);
    let answer = line(first(item, &BACK), LONGEST);
    let why = line(first(item, &WHY), LONGEST);
    if !askable(&question, about.kind) {
        return None;
    }
    let sources = names(&either(item, &["sourceRefs", "sources"]));
    if about.kind == Kind::Quiz {
        return quiz(item, about, at, (question, why, sources));
    }
    if answer.is_empty() || empty_words(&answer) || off_subject(about, &[&question, &answer, &why]) {
        return None;
    }
    Some(json!({
        "id": named(about.kind, at),
        "type": if about.kind == Kind::Flashcards { "flashcard" } else { "exercise" },
        "question": question,
        "answer": answer,
        "explanation": why,
        "hint": line(&either(item, &["hint", "indice"]), 700),
        "sourceRefs": sources,
    }))
}

struct Choice {
    id: String,
    text: String,
    right: bool,
}

fn quiz(item: &Value, about: About, at: usize, said: (String, String, Vec<String>)) -> Option<Value> {
    let (question, why, sources) = said;
    let mut choices: Vec<Choice> = Vec::new();
    let given = ["choices", "options", "propositions", "answers"].map(|field| &item[field]);
    let given = given.into_iter().find(|given| !given.is_null())?;
    let given: Vec<Value> = match given {
        Value::Array(given) => given.clone(),
        Value::Object(given) => {
            let each = given.iter().map(|(id, choice)| match choice {
                Value::Object(choice) if choice.contains_key("id") => json!(choice),
                Value::Object(choice) => {
                    let mut choice = choice.clone();
                    choice.insert("id".into(), json!(id));
                    json!(choice)
                }
                choice => json!({ "id": id, "text": choice }),
            });
            each.collect()
        }
        _ => Vec::new(),
    };
    for (which, choice) in given.iter().enumerate() {
        let id = line(&either(choice, &["id", "key", "value"]), 80);
        let said = match choice {
            Value::Object(_) => either(choice, &["text", "label", "content", "value"]),
            Value::Array(_) => Value::Null,
            choice => choice.clone(),
        };
        choices.push(Choice {
            id: if id.is_empty() { format!("{}:choice:{}", named(Kind::Quiz, at), which + 1) } else { id },
            text: line(&said, 700),
            right: choice["correct"] == true || choice["isCorrect"] == true,
        });
    }
    let lowered: std::collections::HashSet<_> =
        choices.iter().map(|choice| choice.text.to_lowercase()).collect();
    if choices.len() != 4 || lowered.len() != 4 || lowered.contains("") || why.is_empty() {
        return None;
    }
    let right = right(item, &choices)?;
    let found = choices.iter().position(|choice| choice.id == right)?;
    let texts = choices.iter().map(|choice| &choice.text[..]);
    let all: Vec<&str> = [&question[..]].into_iter().chain(texts).collect();
    if off_subject(about, &[&all[..], &[&why]].concat())
        || open_ended(&question)
        || !on_topic(&all, about.topic)
    {
        return None;
    }
    // The right answer is not always at the same place.
    let choice = choices.remove(found);
    choices.insert([1, 3, 0, 2][at % 4], choice);
    let choices: Vec<Value> =
        choices.iter().map(|choice| json!({ "id": choice.id, "text": choice.text })).collect();
    Some(json!({
        "id": named(Kind::Quiz, at),
        "type": "quiz",
        "question": question,
        "choices": choices,
        "correctChoiceId": right,
        "explanation": why,
        "sourceRefs": sources,
    }))
}

/// Which choice is said to be right, however it is said.
fn right(item: &Value, choices: &[Choice]) -> Option<String> {
    let mut flagged = choices.iter().filter(|choice| choice.right);
    if let (Some(choice), None) = (flagged.next(), flagged.next()) {
        return Some(choice.id.clone());
    }
    let mut said = first(item, &RIGHT);
    if said.is_object() || said.is_array() {
        said = first(said, &["id", "value", "text", "label"]);
    }
    let said = plain(&line(said, 700));
    let quoted = |c: char| crate::store::loose::space(c) || matches!(c, '"' | '\'' | '`');
    let said = said.trim_start_matches(quoted).trim_end_matches(|c| quoted(c) || c == '.');
    if said.is_empty() {
        return None;
    }
    if let Some(choice) = choices.iter().find(|choice| plain(&choice.id) == said) {
        return Some(choice.id.clone());
    }
    let mut same = choices.iter().filter(|choice| plain(&choice.text) == said);
    if let (Some(choice), None) = (same.next(), same.next()) {
        return Some(choice.id.clone());
    }
    let letter = pattern!(r"^(?:(?:option|choix|reponse)\s*)?([a-d])$").captures(said);
    let at = match letter {
        Some(letter) => usize::from(letter[1].as_bytes()[0] - b'a'),
        None if said.bytes().all(|byte| byte.is_ascii_digit()) => {
            said.parse::<usize>().ok()?.saturating_sub(1)
        }
        None => return None,
    };
    choices.get(at).map(|choice| choice.id.clone())
}

fn names(sources: &Value) -> Vec<String> {
    let names = list(sources).iter().map(|name| line(name, 260));
    names.filter(|name| !name.is_empty()).take(SOURCES).collect()
}

/// Those with their names, then the ones found on the web, each once.
pub fn sources<'s>(groups: impl IntoIterator<Item = &'s Value>) -> Vec<String> {
    let (mut kept, mut seen) = (Vec::new(), Vec::new());
    for group in groups {
        for name in names(group) {
            let key = name.to_lowercase();
            if !seen.contains(&key) {
                seen.push(key);
                kept.push(name);
            }
        }
    }
    kept.truncate(SOURCES);
    kept
}

/// The pages of the web an answer of Gemini rests on.
pub fn on_the_web(last: &Value) -> Vec<String> {
    let chunks =
        list(&last["candidates"]).iter().flat_map(|one| list(&one["groundingMetadata"]["groundingChunks"]));
    let pages = chunks.filter_map(|chunk| {
        let address = address(&text(&chunk["web"]["uri"]))?;
        let title = line(&chunk["web"]["title"], 120);
        Some(format!("{} {address}", if title.is_empty() { &address } else { &title }))
    });
    pages.map(|page| line(&json!(page), 260)).take(SOURCES).collect()
}

/// An address of the web, as a browser writes it.
fn address(said: &str) -> Option<String> {
    let parts = pattern!(r"(?i)^(https?)://([^/?#\s]+)(/[^?#\s]*)?([^\s]*)$").captures(said.trim())?;
    let part = |at| parts.get(at).map_or("", |part| part.as_str());
    let path = if part(3).is_empty() { "/" } else { part(3) };
    Some(format!("{}://{}{path}{}", part(1).to_lowercase(), part(2).to_lowercase(), part(4)))
}

// What is not a question.

fn askable(question: &str, kind: Kind) -> bool {
    let question = line(&json!(question), 500);
    !empty_words(&question) && !(kind == Kind::Flashcards && greets(&question))
}

fn spaced(said: &str) -> String {
    plain(said)
        .split(crate::store::loose::space)
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Words that say nothing, where an answer should be.
fn empty_words(said: &str) -> bool {
    let said = spaced(said);
    let signs = [
        "bien sur",
        "voici",
        "je vais",
        "c'est parti",
        "quicknote",
        "compilation",
        "serie d'exercices",
        "entrainement progressif",
        "question a generer",
        "reponse a completer",
        "notion a revoir",
        "quelle notion ou quel chapitre",
        "placeholder",
        "lorem ipsum",
    ];
    length(&said) < 8 || signs.iter().any(|sign| said.contains(sign))
}

/// A card that only says what the others are.
fn greets(question: &str) -> bool {
    let said = spaced(question);
    let signs = [
        "voici une compilation",
        "voici une serie",
        "voici des flashcards",
        "c'est quicknote",
        "salut",
        "on va reprendre",
        "reprendre les bases",
        "remonter cette note",
        "preparer sereinement",
        "basees sur tes",
        "basees sur vos",
        "basees sur les",
        "pour consolider tes bases",
        "pour consolider vos bases",
    ];
    said.is_empty()
        || signs.iter().any(|sign| said.contains(sign))
        || said.contains("flashcards") && (said.contains("voici") || said.contains("compilation"))
        || !said.contains('?')
            && pattern!(r"\b(voici|reprendre|preparer|consolider|remonter)\b").is_match(&said)
}

/// A question to which anything is an answer.
fn open_ended(question: &str) -> bool {
    let said = spaced(question);
    let free = pattern!(
        r"\b(?:ecris|invente|donne|propose|redige|compose|formule|imagine|mets)\b.{0,90}\b(?:une?|des)\s+(?:phrase|exemple|reponse)\b|\b(?:phrase|exemple|reponse)\s+(?:quelconque|libre|de ton choix|au choix|personnelle)\b|\bselon (?:ton|votre) opinion\b"
    );
    said.is_empty() || free.is_match(&said)
}

fn on_topic(said: &[&str], topic: &str) -> bool {
    let said = plain(&said.join("\n"));
    let mut terms: Vec<String> = Vec::new();
    for word in words(topic) {
        let mut forms = vec![&word[..]];
        let without = |end: &str, more: usize| word.strip_suffix(end).filter(|_| word.len() > more);
        forms.extend([without("s", 5), without("es", 6), without("x", 5)].into_iter().flatten());
        for form in forms {
            let vague = VAGUE.contains(&format!(" {form} "));
            if form.len() >= 4 && !vague && !terms.iter().any(|term| term == form) {
                terms.push(form.into());
            }
        }
    }
    terms.truncate(24);
    terms.is_empty() || terms.iter().any(|term| said.contains(term))
}

/// Whether it belongs to another subject: poems among the sums, or sums among the poems.
fn off_subject(about: About, said: &[&str]) -> bool {
    let (subject, said) = (plain(about.subject), plain(&said.join("\n")));
    let letters = [
        "helene dorion",
        "la boetie",
        "colette",
        "baudelaire",
        "rimbaud",
        "commentaire compose",
        "lecture lineaire",
        "dissertation",
        "poeme",
        "poesie",
        "roman",
    ];
    let sums = [
        "suite arithmetique",
        "suite geometrique",
        "derivee",
        "equation du second degre",
        "probabilite",
        "fonction affine",
        "u_n",
        "u_{n",
    ];
    let of = |words: &[&str]| words.iter().any(|word| subject.contains(word));
    let says = |words: &[&str]| words.iter().any(|word| said.contains(word));
    of(&["math", "nsi", "inform"]) && says(&letters) || of(&["franc"]) && says(&sums)
}

// What was written as a text instead of what was asked for.

/// Cut before each of these titles.
fn at_titles<'t>(said: &'t str, title: &Regex) -> Vec<&'t str> {
    let mut starts: Vec<usize> =
        title.find_iter(said).map(|found| found.start()).filter(|at| *at > 0).collect();
    starts.push(said.len());
    let mut from = 0;
    starts.into_iter().map(|to| &said[std::mem::replace(&mut from, to)..to]).collect()
}

/// What comes after this, up to that.
fn between(said: &str, from: &Regex, to: &Regex) -> String {
    let Some(start) = from.find(said) else { return String::new() };
    let rest = &said[start.end()..];
    crate::store::loose::trim(&rest[..to.find(rest).map_or(rest.len(), |end| end.start())]).into()
}

fn card(said: &str) -> [String; 3] {
    let question = pattern!(r"(?i)\*\*Question\*\*\s*:?\s*");
    let after = pattern!(r"(?i)\n\s*\*\*(?:R[eé]ponse|[AÀ] retenir)\*\*");
    let answer = pattern!(r"(?i)\*\*R[eé]ponse\*\*\s*:?\s*");
    let last = pattern!(r"(?i)\n\s*\*\*[AÀ] retenir\*\*");
    let takeaway = pattern!(r"(?i)\*\*[AÀ] retenir\*\*\s*:?\s*");
    [
        between(said, question, after),
        between(said, answer, last),
        between(said, takeaway, pattern!(r"\n\s*---")),
    ]
}

fn cards(said: &str, about: About, most: usize) -> Vec<Value> {
    let title = pattern!(r"(?im)^#{2,3}\s+Flashcard\s+\d+");
    let said = said.replace("\r\n", "\n").replace('\r', "\n");
    let start = title.find(&said).or_else(|| pattern!(r"(?i)\*\*Question\*\*\s*:?").find(&said));
    let said = crate::store::loose::trim(&said[start.map_or(0, |start| start.start())..]);
    let mut tidy = Vec::new();
    for chunk in at_titles(said, title) {
        let [question, answer, _] = card(chunk);
        if !question.is_empty() && !answer.is_empty() && !greets(&question) {
            let body = pattern!(r"(?im)^#{2,3}\s+Flashcard\s+\d+\s*$").replace(chunk.trim(), "");
            let body = pattern!(r"^\s*(?:---\s*)+").replace(&body, "");
            let body = pattern!(r"(?:\n\s*---\s*)+$").replace(&body, "");
            tidy.push(format!("### Flashcard {}\n\n{}", tidy.len() + 1, body.trim()));
        }
    }
    tidy.truncate(most);
    let tidy = tidy.join("\n\n---\n\n");
    let items = at_titles(&tidy, title).into_iter().enumerate().filter_map(|(at, chunk)| {
        let [question, answer, why] = card(chunk);
        let item = json!({ "question": question, "answer": answer, "explanation": why });
        item_of(&item, About { topic: "", ..about }, at)
    });
    items.collect()
}

fn exercises(said: &str, about: About) -> Vec<Value> {
    let said = said.replace("\r\n", "\n").replace('\r', "\n");
    let title =
        pattern!(r"(?im)^#{2,3}\s+(?:Exercice|Quiz|Question|Mini[- ]?[eé]valuation|Correction)\s+\d+");
    let chunks = at_titles(crate::store::loose::trim(&said), title).into_iter().map(str::trim);
    let chunks = chunks.filter(|chunk| pattern!(r"(?m)^#{2,3}\s+").is_match(chunk));
    let items = chunks.enumerate().filter_map(|(at, chunk)| {
        let [question, answer, hint, why] = exercise(chunk);
        let unfit = !askable(&question, Kind::Exercises) || answer.is_empty() || empty_words(&answer);
        if unfit || off_subject(about, &[&question, &answer, &why]) {
            return None;
        }
        Some(json!({
            "id": named(Kind::Exercises, at),
            "type": "exercise",
            "question": question,
            "answer": answer,
            "explanation": why,
            "hint": hint,
            "sourceRefs": [],
        }))
    });
    items.collect()
}

fn exercise(said: &str) -> [String; 4] {
    let question = pattern!(r"(?i)\*\*(?:[EÉ]nonc[eé]|Question|Prompt)\*\*\s*:?\s*");
    let after = pattern!(
        r"(?i)\n\s*\*\*(?:Solution|Correction|R[eé]ponse|Indice|[AÀ] retenir|Ce qu'il faut retenir)\*\*"
    );
    let answer = pattern!(r"(?i)\*\*(?:Solution d[ée]taill[ée]e|Solution|Correction|R[eé]ponse)\*\*\s*:?\s*");
    let last = pattern!(r"(?i)\n\s*\*\*(?:Ce qu'il faut retenir|[AÀ] retenir|Indice)\*\*");
    let hint = pattern!(r"(?i)\*\*(?:Indice|Hint)\*\*\s*:?\s*");
    let after_hint =
        pattern!(r"(?i)\n\s*\*\*(?:Solution|Correction|R[eé]ponse|[AÀ] retenir|Ce qu'il faut retenir)\*\*");
    let why = pattern!(r"(?i)\*\*(?:Ce qu'il faut retenir|[AÀ] retenir)\*\*\s*:?\s*");
    let mut asked = between(said, question, after);
    if asked.is_empty() {
        let bare = pattern!(r"(?m)^#{2,3}\s+.+$").replace(said, "").trim().to_string();
        let end = pattern!(r"(?i)\*\*(?:Solution|Correction|R[eé]ponse)")
            .find(&bare)
            .map_or(bare.len(), |end| end.start());
        asked = bare[..end].into();
    }
    [
        line(&json!(asked), LONGEST),
        line(&json!(between(said, answer, last)), LONGEST),
        line(&json!(between(said, hint, after_hint)), 700),
        line(&json!(between(said, why, pattern!(r"\n\s*---"))), LONGEST),
    ]
}

/// The exercises as they are read.
pub fn written(items: &[Value]) -> String {
    let each = items.iter().enumerate().map(|(at, item)| {
        let (hint, why) = (text(&item["hint"]), text(&item["explanation"]));
        let mut lines =
            vec![format!("### Exercice {}", at + 1), format!("**Énoncé**: {}", text(&item["question"]))];
        if !hint.is_empty() {
            lines.push(format!("**Indice**: {hint}"));
        }
        lines.push(format!("**Solution détaillée**: {}", text(&item["answer"])));
        let why = if why.is_empty() { "Méthode à revoir avec la correction." } else { &why };
        lines.push(format!("**Ce qu'il faut retenir**: {why}"));
        if truthy(&item["sourceRefs"][0]) {
            let sources: Vec<String> = list(&item["sourceRefs"]).iter().map(text).collect();
            lines.push(format!("\n**Source**: {}", sources.join(", ")));
        }
        lines.join("\n")
    });
    each.collect::<Vec<_>>().join("\n\n---\n\n")
}
