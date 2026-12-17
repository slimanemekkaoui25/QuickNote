//! What a course made by the AI rests on: the documents of the student, or pages of the web.

use icu_normalizer::DecomposingNormalizer;
use serde_json::{Value, json};

use super::home::Held;
use super::loose::{amount, clean, either, label, round, space, text};
use crate::api::escape;
use crate::reading::Citation;

const MOST: usize = 20;

pub fn citations(document: &Value, held: &[Held]) -> Vec<Citation> {
    let mut citations: Vec<Citation> = Vec::new();
    for source in document["generatedFrom"].as_array().into_iter().flatten() {
        let mut citation = cited(source);
        let named = citation.document_name.as_deref().map(same);
        let found = held.iter().filter(|held| document["id"] != held.id.as_str()).find(|held| {
            let known = citation.document_id.as_deref() == Some(&*held.id);
            known || named.as_ref().is_some_and(|name| *name == same(&held.name))
        });
        if let Some(held) = found {
            citation.document_id = Some(held.id.clone());
            citation.document_name = Some(held.name.clone());
            citation.available = true;
        }
        let of = |one: &Citation| {
            let name = [&one.document_id, &one.url, &one.document_name].into_iter().flatten().next().cloned();
            (name, one.page_number)
        };
        if !citations.iter().any(|known| of(known) == of(&citation)) {
            citations.push(citation);
        }
    }
    citations.truncate(MOST);
    citations
}

fn cited(source: &Value) -> Citation {
    let some = |text: String| Some(text).filter(|text| !text.is_empty());
    let object = source.is_object();
    let found = if object {
        let (web, fields) = (&source["web"], ["url", "href", "uri", "link"]);
        let others = ["label", "sourceRef", "documentName", "name", "title"];
        let fields = fields.iter().map(|field| &source[*field]).chain([&web["uri"], &web["url"]]);
        fields.chain(others.iter().map(|field| &source[*field])).find_map(|value| address(&text(value)))
    } else {
        address(&text(source))
    };
    let said = match object {
        true => either(source, &["label", "sourceRef", "documentName", "name"]),
        false => source.clone(),
    };
    let mut name = label(&said, "Source");
    if let Some(found) = &found {
        // The address has its own place.
        let bare = name.replacen(found, "", 1);
        let bare = bare.trim_end_matches(|c| space(c) || "-–—:|".contains(c));
        name = label(&json!(bare), "Source");
    }
    let url = found.and_then(|found| if relayed(&found) { behind(&found) } else { Some(found) });
    // Some browsers are given an address only as it travels.
    let url = url.map(|url| {
        url.chars().map(|c| if c.is_ascii() { c.into() } else { escape(&c.to_string()) }).collect()
    });
    if object {
        let page = amount(&source["pageNumber"]).filter(|page| *page > 0.0);
        return Citation {
            document_id: some(clean(&source["documentId"], 180)),
            document_name: some(clean(&either(source, &["documentName", "name"]), 180))
                .or(Some(name.clone())),
            label: Some(name),
            page_number: page.map(|page| round(page) as u32),
            url,
            available: false,
        };
    }
    let (title, page) = paged(&name);
    let title = title.strip_prefix('[').unwrap_or(title);
    let title = title.strip_suffix(']').unwrap_or(title);
    Citation {
        document_name: some(title.into()),
        label: Some(name.clone()),
        page_number: page,
        url,
        ..Citation::default()
    }
}

/// A name without the page at its end, and that page: « Manuel.pdf, page 12 », « Manuel p. 12 ».
fn paged(name: &str) -> (&str, Option<u32>) {
    let rest = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let digits = &name[rest.len()..];
    let rest = rest.trim_end_matches(space);
    let rest = rest.strip_suffix('.').unwrap_or(rest);
    let ends = |word: &&str| {
        let end = rest.len().checked_sub(word.len()).and_then(|at| rest.get(at..));
        end.is_some_and(|end| end.eq_ignore_ascii_case(word))
    };
    let Some(word) = ["page", "p"].into_iter().find(ends).filter(|_| !digits.is_empty()) else {
        return (name, None);
    };
    let rest = &rest[..rest.len() - word.len()];
    let title = rest.trim_end_matches(space);
    let title = title.strip_suffix(',').unwrap_or(title);
    if title.len() == rest.len() {
        return (name, None);
    }
    (title.trim_matches(space), Some(digits.parse().unwrap_or(1).max(1)))
}

/// A name to compare with another.
fn same(name: &str) -> String {
    let name = name.strip_prefix('[').unwrap_or(name);
    let name = name.strip_suffix(']').unwrap_or(name);
    let bare = DecomposingNormalizer::new_nfkd().normalize(name).into_owned();
    let bare = bare.chars().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).collect::<String>();
    bare.split(space).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ").to_lowercase()
}

/// The first address of the web in a text.
fn address(text: &str) -> Option<String> {
    let low = text.to_ascii_lowercase();
    let from = low.match_indices("http").map(|(at, _)| at).find(|at| {
        let rest = &low[*at + 4..];
        rest.strip_prefix('s').unwrap_or(rest).starts_with("://")
    })?;
    let rest = &text[from..];
    let end = rest.find(|c| space(c) || "<>\"')]".contains(c)).unwrap_or(rest.len());
    let address = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
    (!host(address).is_empty()).then(|| address.into())
}

fn host(address: &str) -> String {
    let rest = address.split_once("://").map_or("", |(_, rest)| rest);
    rest.split(['/', '?', '#', ':']).next().unwrap_or_default().to_ascii_lowercase()
}

/// Whether it only leads to the page, through a search engine.
fn relayed(address: &str) -> bool {
    let host = host(address);
    let path = address.split(['?', '#']).next().unwrap_or_default().to_ascii_lowercase();
    let leads = path.ends_with("/url") || path.contains("/url/") || path.contains("grounding-api-redirect");
    host == "vertexaisearch.cloud.google.com" || (host.ends_with(".google.com") && leads)
}

/// The page it leads to.
fn behind(relay: &str) -> Option<String> {
    let query = relay.split_once('?')?.1.split('#').next()?;
    ["url", "q", "u", "target"].iter().find_map(|name| {
        let given = query.split('&').find_map(|part| part.strip_prefix(name)?.strip_prefix('='))?;
        let address = decoded(given);
        let web = address.starts_with("http://") || address.starts_with("https://");
        (web && !relayed(&address)).then_some(address)
    })
}

fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let (mut out, mut at) = (Vec::new(), 0);
    while at < bytes.len() {
        let hex = text.get(at + 1..at + 3).and_then(|hex| u8::from_str_radix(hex, 16).ok());
        let (byte, next) = match (bytes[at], hex) {
            (b'%', Some(byte)) => (byte, at + 3),
            (b'+', _) => (b' ', at + 1),
            (byte, _) => (byte, at + 1),
        };
        out.push(byte);
        at = next;
    }
    String::from_utf8_lossy(&out).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_told_from_the_name() {
        assert_eq!(paged("Manuel.pdf, page 12"), ("Manuel.pdf", Some(12)));
        assert_eq!(paged("Manuel p. 3"), ("Manuel", Some(3)));
        assert_eq!(paged("Chap3"), ("Chap3", None));
        assert_eq!(paged("Groupe 3"), ("Groupe 3", None));
    }

    #[test]
    fn the_page_behind_a_search_is_found() {
        let leads = |text: &str| cited(&json!(text)).url;
        let relay = "Bastille - https://www.google.com/url?q=https%3A%2F%2Fexemple.fr%2Fa%3Fb%3D1&sa=D";
        assert_eq!(leads(relay).as_deref(), Some("https://exemple.fr/a?b=1"));
        assert_eq!(leads("X https://vertexaisearch.cloud.google.com/grounding-api-redirect/abc"), None);
        assert_eq!(leads("Voir (https://exemple.fr/a)."), Some("https://exemple.fr/a".into()));
        assert_eq!(leads("http://"), None);
    }
}
