//! Questions and cards as the server keeps them: cleaned, whole, and each under a name of its own.

use std::collections::HashSet;

use serde_json::{Value, json};

use super::loose::{cut, space, text};
use super::{Kept, refused};

/// How many points a written answer may be expected to say.
pub const POINTS: usize = 8;

/// How many are checked at once, and how many a document holds.
pub const MOST: usize = 40;

/// What a document holds to practise with.
pub fn content(value: &Value) -> Kept<Value> {
    let kind = tidy(&value["kind"], 30).to_lowercase();
    if !["quiz", "flashcards", "written"].contains(&kind.as_str()) {
        return Err(invalid("Type de support interactif invalide."));
    }
    let items = value["items"].as_array().map_or(&[][..], Vec::as_slice);
    if !(1..=MOST).contains(&items.len()) {
        return Err(invalid("Un support interactif doit contenir entre 1 et 40 items."));
    }
    Ok(json!({ "schemaVersion": "learning.v1", "kind": kind, "items": checked(&kind, items)? }))
}

pub fn checked(kind: &str, items: &[Value]) -> Kept<Vec<Value>> {
    let one = |(i, item)| match kind {
        "quiz" => question(item, i),
        "written" => open(item, i),
        _ => card(item, i),
    };
    let items = items.iter().enumerate().map(one).collect::<Kept<Vec<_>>>()?;
    match different(items.iter().map(|item| item["id"].clone())) {
        true => Ok(items),
        false => Err(invalid("Les identifiants des items doivent être uniques.")),
    }
}

fn question(item: &Value, at: usize) -> Kept<Value> {
    let id = name(&item["id"], format!("quiz:{}", at + 1));
    let asked = tidy(&item["question"], 1200);
    let explanation = tidy(&item["explanation"], 2500);
    let choices = item["choices"].as_array().map_or(&[][..], Vec::as_slice);
    let choice = |(i, choice): (usize, &Value)| {
        let said = if choice.is_object() { &choice["text"] } else { choice };
        json!({ "id": name(&choice["id"], format!("{id}:choice:{}", i + 1)), "text": tidy(said, 700) })
    };
    let choices: Vec<Value> = choices.iter().enumerate().map(choice).collect();
    let right = name(&item["correctChoiceId"], String::new());

    let trouble = if asked.is_empty() {
        "Chaque question du QCM doit contenir un énoncé."
    } else if choices.len() != 4 || choices.iter().any(|choice| choice["text"] == "") {
        "Chaque question du QCM doit contenir exactement quatre choix non vides."
    } else if !different(choices.iter().map(|choice| choice["id"].clone())) {
        "Les identifiants des choix doivent être uniques."
    } else if !different(choices.iter().map(|choice| tidy(&choice["text"], 700).to_lowercase())) {
        "Les quatre choix d'une question doivent être distincts."
    } else if !choices.iter().any(|choice| choice["id"] == right.as_str()) {
        "La bonne réponse doit désigner l'un des quatre choix."
    } else if explanation.is_empty() {
        "Chaque question du QCM doit contenir une explication."
    } else {
        return Ok(json!({
            "id": id,
            "question": asked,
            "choices": choices,
            "correctChoiceId": right,
            "explanation": explanation,
            "sourceRefs": sources(&item["sourceRefs"]),
        }));
    };
    Err(invalid(trouble))
}

/// A question answered in writing, with what its answer is expected to say.
fn open(item: &Value, at: usize) -> Kept<Value> {
    let asked = tidy(&item["question"], 1200);
    let points = item["points"].as_array().map_or(&[][..], Vec::as_slice);
    let point = |(i, point): (usize, &Value)| {
        json!({
            "id": name(&point["id"], format!("p{}", i + 1)),
            "text": tidy(&point["text"], 400),
            "quote": tidy(&point["quote"], 700),
            "passage": tidy(&point["passage"], 1600),
            "page": point["page"].as_u64().filter(|page| *page > 0),
        })
    };
    let points: Vec<Value> = points.iter().enumerate().map(point).collect();
    let trouble = if asked.is_empty() {
        "Chaque question écrite doit contenir un énoncé."
    } else if !(1..=POINTS).contains(&points.len()) || points.iter().any(|point| point["text"] == "") {
        "Chaque question écrite doit contenir de 1 à 8 points attendus."
    } else if !different(points.iter().map(|point| point["id"].clone())) {
        "Les identifiants des points doivent être uniques."
    } else {
        return Ok(json!({
            "id": name(&item["id"], format!("written:{}", at + 1)),
            "question": asked,
            "points": points,
            "sourceRefs": sources(&item["sourceRefs"]),
        }));
    };
    Err(invalid(trouble))
}

fn card(item: &Value, at: usize) -> Kept<Value> {
    // The first versions gave them the names of a question.
    let either = |field: &str, former: &str, most: usize| {
        tidy(item.get(field).filter(|value| !value.is_null()).unwrap_or(&item[former]), most)
    };
    let (front, back) = (either("front", "question", 1200), either("back", "answer", 2500));
    if front.is_empty() || back.is_empty() {
        return Err(invalid("Chaque flashcard doit contenir un recto et un verso."));
    }
    Ok(json!({
        "id": name(&item["id"], format!("flashcard:{}", at + 1)),
        "front": front,
        "back": back,
        "takeaway": either("takeaway", "explanation", 1200),
        "sourceRefs": sources(&item["sourceRefs"]),
    }))
}

/// What is written in the file of a support, from what it holds.
pub fn written(content: &Value) -> String {
    let items = content["items"].as_array().map_or(&[][..], Vec::as_slice);
    if content["kind"] == "written" {
        return expected(items);
    }
    let quiz = content["kind"] == "quiz";
    let said = |item: &Value, field: &str| text(&item[field]);
    let sources = |item: &Value| {
        let names = item["sourceRefs"].as_array().into_iter().flatten().map(text).collect::<Vec<_>>();
        (!names.is_empty()).then(|| format!("\n**Source** : {}", names.join(", ")))
    };
    let letter = |at: usize| (b'A' + at as u8) as char;
    let choices = |item: &Value| item["choices"].as_array().cloned().unwrap_or_default();
    let one = |(at, item): (usize, &Value)| {
        let mut lines = Vec::new();
        if quiz {
            lines.push(format!("### Question {}", at + 1));
            lines.push(said(item, "question"));
            let choices = choices(item);
            let choice = |(at, choice)| format!("- **{}.** {}", letter(at), said(choice, "text"));
            lines.extend(choices.iter().enumerate().map(choice));
        } else {
            lines.push(format!("### Flashcard {}", at + 1));
            lines.push(format!("**Question** : {}", said(item, "front")));
            lines.push(format!("**Réponse** : {}", said(item, "back")));
            let takeaway = said(item, "takeaway");
            lines.extend((!takeaway.is_empty()).then(|| format!("**À retenir** : {takeaway}")));
        }
        lines.extend(sources(item));
        lines.join("\n")
    };
    let asked = items.iter().enumerate().map(one).collect::<Vec<_>>().join("\n\n---\n\n");
    if !quiz {
        return asked;
    }
    let answer = |(at, item): (usize, &Value)| {
        let choices = choices(item);
        let right =
            choices.iter().position(|choice| choice["id"] == item["correctChoiceId"]).unwrap_or_default();
        format!(
            "### Question {}\n\n**Bonne réponse** : {}. {}\n\n**Explication** : {}",
            at + 1,
            letter(right),
            said(&choices[right], "text"),
            said(item, "explanation")
        )
    };
    let answers = items.iter().enumerate().map(answer).collect::<Vec<_>>().join("\n\n");
    format!("{asked}\n\n## Corrigé\n\n{answers}")
}

/// The written questions, then what their answers are expected to say.
fn expected(items: &[Value]) -> String {
    let question = |(at, item): (usize, &Value)| {
        let mut lines = vec![format!("### Question {}", at + 1), text(&item["question"])];
        let names = item["sourceRefs"].as_array().into_iter().flatten().map(text).collect::<Vec<_>>();
        lines.extend((!names.is_empty()).then(|| format!("\n**Source** : {}", names.join(", "))));
        lines.join("\n")
    };
    let answer = |(at, item): (usize, &Value)| {
        let points = item["points"].as_array().into_iter().flatten().map(|point| {
            let page = point["page"].as_u64().map(|page| format!(" (page {page})")).unwrap_or_default();
            format!("- {}{page}", text(&point["text"]))
        });
        format!("### Question {}\n\n{}", at + 1, points.collect::<Vec<_>>().join("\n"))
    };
    let asked = items.iter().enumerate().map(question).collect::<Vec<_>>().join("\n\n---\n\n");
    let answers = items.iter().enumerate().map(answer).collect::<Vec<_>>().join("\n\n");
    format!("{asked}\n\n## Corrigé\n\n{answers}")
}

/// The cards of a deck of the first versions, which were only text.
pub fn recovered(deck: &str) -> Option<Value> {
    const ANSWER: [&str; 2] = ["réponse", "reponse"];
    const TAKEAWAY: [&str; 2] = ["à retenir", "a retenir"];
    const SOURCE: [&str; 1] = ["source"];
    let deck = deck.replace("\r\n", "\n").replace('\r', "\n");
    let mut cards: Vec<String> = Vec::new();
    for line in deck.trim_matches(space).split('\n') {
        match (titled(line), cards.last_mut()) {
            (Some(true), _) => cards.push(line.into()),
            (_, Some(card)) => *card += &format!("\n{line}"),
            (Some(false), None) => cards.push(line.into()),
            (None, None) => {}
        }
    }
    let card = |card: &String| {
        // With every letter in its place, to look for a word whatever its capitals.
        let small = |c: char| c.to_lowercase().next().filter(|s| s.len_utf8() == c.len_utf8()).unwrap_or(c);
        let low: String = card.chars().map(small).collect();
        let part = |names: &[&str], ends: &[&[&str]]| {
            let mark = |name: &&str| low.find(&format!("**{name}**")).map(|at| at + name.len() + 4);
            let from = names.iter().filter_map(mark).min()?;
            let rest = card[from..].trim_start_matches(space);
            let rest = rest.strip_prefix(':').unwrap_or(rest).trim_start_matches(space);
            let from = card.len() - rest.len();
            let ended = |at: usize| {
                let next = low[at..].trim_start_matches(space);
                let next = next.strip_prefix("**").unwrap_or_default();
                ends.iter()
                    .flat_map(|names| names.iter())
                    .any(|name| next.strip_prefix(name).is_some_and(|rest| rest.starts_with("**")))
            };
            let end = low[from..].match_indices('\n').map(|(at, _)| from + at).find(|at| ended(*at));
            Some(card[from..end.unwrap_or(card.len())].to_string())
        };
        let source = part(&SOURCE, &[]).unwrap_or_default();
        let source = source.lines().next().unwrap_or_default();
        json!({
            "front": part(&["question"], &[&ANSWER, &TAKEAWAY, &SOURCE]),
            "back": part(&ANSWER, &[&TAKEAWAY, &SOURCE]),
            "takeaway": part(&TAKEAWAY, &[&SOURCE]),
            "sourceRefs": source.split(',').map(|name| name.trim_matches(space)).collect::<Vec<_>>(),
        })
    };
    let items: Vec<Value> = cards.iter().map(card).collect();
    content(&json!({ "kind": "flashcards", "items": items })).ok()
}

/// Whether the line is the title of a card, and nothing more. `None` when it is not one at all.
fn titled(line: &str) -> Option<bool> {
    let rest = line.trim_start_matches('#');
    let blank = |text: &str| text.trim_start_matches(space).len() < text.len();
    let name = rest.trim_start_matches(space);
    let word = name.get(..9).filter(|word| word.eq_ignore_ascii_case("flashcard"))?;
    let after = &name[word.len()..];
    let digits = after.trim_start_matches(space);
    let end = digits.trim_start_matches(|c: char| c.is_ascii_digit());
    let is = (2..=4).contains(&(line.len() - rest.len())) && blank(rest) && blank(after);
    (is && end.len() < digits.len()).then(|| end.trim_matches(space).is_empty())
}

/// Where it comes from, in words and with an address.
fn sources(value: &Value) -> Vec<String> {
    const WORDS: [&str; 8] = ["label", "sourceRef", "documentName", "name", "title", "url", "href", "uri"];
    let mut sources: Vec<String> = Vec::new();
    for source in value.as_array().into_iter().flatten() {
        let first = |fields: &[&str], most: usize| {
            let said = fields.iter().find(|field| !text(&source[**field]).is_empty());
            said.map(|field| tidy(&source[*field], most)).unwrap_or_default()
        };
        let source = if source.is_object() || source.is_array() {
            let mut address = first(&WORDS[5..], 180);
            if address.is_empty() {
                address = tidy(&source["web"]["uri"], 180);
            }
            let parts = [first(&WORDS, 140), address];
            parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ")
        } else {
            tidy(source, 180)
        };
        if !source.is_empty() && !sources.contains(&source) {
            sources.push(source);
        }
    }
    sources.truncate(8);
    sources
}

/// Without needless spaces nor empty lines, which keep their place between the paragraphs.
fn tidy(value: &Value, most: usize) -> String {
    let mut tidy = String::new();
    let (mut spaces, mut lines) = (false, 0);
    for c in text(value).replace("\r\n", "\n").replace('\r', "\n").chars() {
        let space = c == ' ' || c == '\t';
        lines = if c == '\n' { lines + 1 } else { 0 };
        if !(space && spaces) && lines <= 2 {
            tidy.push(if space { ' ' } else { c });
        }
        spaces = space;
    }
    cut(tidy.trim_matches(space), most).into()
}

/// What is left of a name once nothing in it can be misread.
fn name(value: &Value, otherwise: String) -> String {
    let text = text(value);
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-');
    let mut name = String::new();
    let mut strange = false;
    for c in text.trim_matches(space).chars() {
        if plain(c) {
            name.push(c);
        } else if !strange {
            name.push('-');
        }
        strange = !plain(c);
    }
    let name = cut(name.trim_matches('-'), 80);
    if name.is_empty() { otherwise } else { name.into() }
}

/// Whether none of them is there twice.
pub fn different<T: std::hash::Hash + Eq>(names: impl Iterator<Item = T>) -> bool {
    let mut seen = HashSet::new();
    names.into_iter().all(|name| seen.insert(name))
}

fn invalid(text: &str) -> crate::api::Trouble {
    refused("INVALID_LEARNING_CONTENT", text)
}
