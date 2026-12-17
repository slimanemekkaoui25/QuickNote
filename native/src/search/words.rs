//! The passages that say the words of the request, and why each one was kept.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::Control;
use super::evidence::Passage;
use crate::store::loose::{clean, cut, length, pattern};
use crate::store::{Course, Piece};
use crate::store::{among, plain, words};

/// The most passages of one document, and how many are taken around one.
const OF_ONE: usize = 3;
const AROUND: usize = 2;

pub const TASKS: &str = " carte cartes controle devoir entrainement entrainer exercice exercices fiche fiches \
    flashcard flashcards interro marathon qcm question questions quiz resume resumer revision reviser synthese ";
/// Words that name no notion, with those that name a task.
const VAGUE: &str = " document documents source sources cours chapitre chapitres page pages extrait extraits \
    quicknote ";

/// What is already known to matter.
pub struct Hints<'h> {
    pub consulted: Vec<&'h str>,
    pub saved: Vec<&'h str>,
    pub subjects: Vec<String>,
    /// Whether the request leans on what was said before.
    pub follows: bool,
}

pub struct Found {
    /// What is put forward, and all that was looked at.
    pub passages: Vec<Passage>,
    pub candidates: Vec<String>,
    pub summary: Value,
}

struct Asked<'a> {
    plain: String,
    subject: Option<&'a str>,
    /// With the words of the subject, and without.
    terms: Vec<String>,
    own: Vec<String>,
    pages: Vec<String>,
    all: bool,
    broad: bool,
    hints: &'a Hints<'a>,
}

struct Rank<'c> {
    course: &'c Course,
    at: usize,
    pinned: bool,
    score: i64,
    direct: i64,
    boost: i64,
    reasons: Vec<String>,
}

#[derive(Clone)]
struct Candidate<'r> {
    rank: &'r Rank<'r>,
    at: usize,
    piece: Piece,
    score: i64,
    matches: usize,
    reasons: Vec<String>,
}

const NAMED: &str = "Document nommé dans la demande";

pub fn find(
    courses: &[Course],
    query: &str,
    subject: Option<&str>,
    control: &Control,
    hints: &Hints,
    most: usize,
) -> Found {
    let asked = Asked::new(query, subject, control, hints);
    // A subject that is named keeps the others out.
    let mut named: Vec<String> = Vec::new();
    for course in courses {
        let subject = plain(course.subject.as_deref().unwrap_or_default());
        if length(&subject) >= 4 && asked.plain.contains(&subject) && !named.contains(&subject) {
            named.push(subject);
        }
    }
    let mut ranks: Vec<Rank> = Vec::new();
    for (at, course) in courses.iter().enumerate() {
        let pinned = control.pinned.contains(&course.id);
        if control.excluded.contains(&course.id) {
            continue;
        }
        let about = plain(&card(course));
        let wanted = named.is_empty() || pinned || named.iter().any(|subject| about.contains(subject));
        if wanted || asked.names(course) {
            ranks.push(asked.rank(course, at, pinned, &about));
        }
    }
    ranks.sort_by_key(|rank| Reverse(rank.score));
    ranks.retain(|rank| rank.pinned || rank.score > 0);

    let scored: Vec<Candidate> = ranks.iter().flat_map(|rank| asked.pieces(rank)).collect();
    let mut kept: Vec<Candidate> = scored.iter().filter(|found| asked.fits(found)).cloned().collect();
    if !kept.is_empty() && !asked.broad && asked.hints.follows {
        kept.extend(neighbours(&scored, &kept));
    }
    kept.sort_by(|a, b| {
        (b.rank.pinned.cmp(&a.rank.pinned))
            .then(b.score.cmp(&a.score))
            .then(a.rank.at.cmp(&b.rank.at))
            .then(a.at.cmp(&b.at))
    });
    let (chosen, used, truncated) = diverse(&kept, most);
    let mut documents: Vec<&str> = Vec::new();
    for found in &chosen {
        if !documents.contains(&&found.rank.course.id[..]) {
            documents.push(&found.rank.course.id);
        }
    }
    let mut summary = json!({
        "analyzedDocuments": courses.len(),
        "eligibleDocuments": ranks.len(),
        "selectedDocuments": documents.len(),
        "selectedPassages": chosen.len(),
        "selectedChars": used,
        "charBudget": most,
        "globalRequest": asked.all,
        "broadDiscovery": asked.broad,
        "truncated": truncated,
        "pinnedDocumentIds": control.pinned,
        "excludedDocumentIds": control.excluded,
        "conceptLinks": links(&chosen),
    });
    trust(&mut summary, &chosen, &ranks, &asked, control);
    Found {
        passages: chosen.iter().map(Candidate::passage).collect(),
        candidates: ranks.iter().map(|rank| rank.course.id.clone()).collect(),
        summary,
    }
}

/// What a document says of itself.
fn card(course: &Course) -> String {
    let own = [Some(&course.name), course.subject.as_ref(), course.origin.as_ref(), Some(&course.source)];
    let all = own.into_iter().flatten().chain(&course.tags).filter(|text| !text.is_empty());
    all.map(String::as_str).collect::<Vec<_>>().join(" ")
}

fn says(text: &str, term: &str) -> bool {
    text.contains(term) || term.len() >= 6 && term.strip_suffix('s').is_some_and(|one| text.contains(one))
}

fn figures(term: &str) -> bool {
    term.bytes().all(|byte| byte.is_ascii_digit())
}

fn bare(name: &str) -> String {
    pattern!(r"(?i)\.[a-z0-9]+$").replace(name, "").into_owned()
}

impl<'a> Asked<'a> {
    fn new(query: &str, subject: Option<&'a str>, control: &Control, hints: &'a Hints) -> Asked<'a> {
        let plain = plain(query);
        let terms = words(&format!("{} {query}", subject.unwrap_or_default()));
        let all = pattern!(r"\b(tous|toutes|ensemble|global|globale|complet|complete)\b.*\b(cours|documents|fichiers|sources)\b").is_match(&plain)
            || pattern!(r"\b(resume|resumer|synthese|analyse)\b.*\b(mes|tous|toutes|ensemble)\b").is_match(&plain)
            || pattern!(r"\b(quoi reviser|priorites de revision|priorites pour reviser)\b").is_match(&plain);
        let task =
            plain.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).any(|word| among(TASKS, word));
        let vague = terms.iter().all(|term| among(TASKS, term));
        let pages = pattern!(r"(?i)\b(?:page|p)\s*\.?\s*(\d{1,4})\b").captures_iter(query);
        Asked {
            subject,
            own: words(query),
            pages: pages.map(|page| page[1].to_string()).collect(),
            all,
            broad: control.is_empty() && (all || task && vague),
            plain,
            terms,
            hints,
        }
    }

    /// Whether the request names that document.
    fn names(&self, course: &Course) -> bool {
        let bare = bare(&course.name);
        let name = plain(&bare);
        if length(&name) >= 4 && self.plain.contains(&name) {
            return true;
        }
        let words = words(&bare);
        let said = words.iter().filter(|word| self.terms.contains(word)).count();
        !words.is_empty() && said >= words.len().min(2)
    }

    fn rank<'c>(&self, course: &'c Course, at: usize, pinned: bool, about: &str) -> Rank<'c> {
        let body = plain(cut(&course.text, 12_000));
        let (mut direct, mut reasons) = (0, Vec::new());
        if pinned {
            direct += 1000;
            reasons.push("Priorisé manuellement".to_string());
        }
        if self.names(course) {
            direct += 280;
            reasons.push(NAMED.into());
        }
        if let Some(subject) =
            self.subject.filter(|subject| !subject.is_empty() && about.contains(&plain(subject)))
        {
            direct += 24;
            reasons.push(format!("Matière correspondante : {subject}"));
        }
        for term in &self.terms {
            let figures = figures(term);
            direct += if !says(about, term) {
                0
            } else if figures {
                4
            } else {
                9
            };
            direct += if !figures && says(&body, term) { 3 } else { 0 };
        }
        let name = plain(&course.name);
        if self.pages.iter().any(|page| name.contains(page)) {
            direct += 180;
            reasons.push("Page nommée dans la demande".into());
        }
        let mut score = direct;
        if self.all && !course.text.is_empty() {
            score += 1;
            reasons.push("Synthèse globale demandée".into());
        }
        if reasons.is_empty() && score > 0 {
            reasons.push("Contenu correspondant à la demande".into());
        }
        if self.broad {
            score += 1;
            reasons.push("Exploration automatique du fonds documentaire".into());
        }
        let mut boost = 0;
        if pinned || direct > 0 || self.all || self.hints.follows {
            let saved = self.hints.saved.contains(&&course.id[..]);
            if self.hints.consulted.contains(&&course.id[..]) {
                boost += 70;
                reasons.push("Deja consulte pendant la session".into());
            }
            if saved || course.by_ai || course.source == "ai" {
                boost += if saved { 54 } else { 20 };
                reasons.push("Connaissance QuickNote sauvegardee".into());
            }
            let active = |hint: &String| !hint.is_empty() && about.contains(&plain(hint));
            if self.hints.subjects.iter().any(active) {
                boost += 16;
                reasons.push("Matiere active dans le parcours".into());
            }
        }
        Rank { course, at, pinned, score: score + boost, direct, boost, reasons }
    }

    fn pieces<'r>(&self, rank: &'r Rank<'r>) -> Vec<Candidate<'r>> {
        let course = rank.course;
        let mut pieces = course.pieces.clone();
        if pieces.is_empty() && !course.text.is_empty() {
            let id = format!("{}:document", course.id);
            let text = cut(&course.text, 4000).into();
            pieces.push(Piece { id, page: None, kind: course.kind.clone(), text });
        }
        pieces.into_iter().enumerate().map(|(at, piece)| self.score(rank, at, piece)).collect()
    }

    fn score<'r>(&self, rank: &'r Rank<'r>, at: usize, piece: Piece) -> Candidate<'r> {
        let page = piece.page.map(|page| page.to_string()).unwrap_or_default();
        let about = plain(&format!("{} {} {page}", card(rank.course), piece.kind));
        let body = plain(&piece.text);
        let (mut score, mut reasons) = (rank.score, rank.reasons.clone());
        if self.pages.contains(&page) {
            score += 320;
            reasons.insert(0, format!("Page {page} demandée"));
        }
        let inside = |term: &&String| !figures(term) && says(&body, term);
        for term in &self.terms {
            score += if !says(&about, term) {
                0
            } else if figures(term) {
                5
            } else {
                7
            };
        }
        let said = self.terms.iter().filter(inside).count();
        if said > 0 {
            score += 6 * said as i64;
            reasons.push("Passage correspondant au sujet".into());
        }
        let matches = self.own.iter().filter(inside).count();
        Candidate { rank, at, piece, score, matches, reasons: few(reasons) }
    }

    fn fits(&self, found: &Candidate) -> bool {
        let rank = found.rank;
        let page = found.piece.page.is_some_and(|page| self.pages.contains(&page.to_string()));
        if rank.pinned || self.all || self.broad || page || rank.reasons.iter().any(|reason| reason == NAMED)
        {
            return true;
        }
        let known = |reason: &String| {
            let reason = reason.to_lowercase();
            reason.contains("session") || reason.contains("quicknote")
        };
        if self.hints.follows && rank.reasons.iter().any(known) {
            return true;
        }
        if rank.direct <= 0 && rank.boost > 0 && !self.hints.follows {
            return false;
        }
        if self.own.is_empty() { found.score > 0 } else { found.matches > 0 }
    }
}

impl Candidate<'_> {
    fn passage(&self) -> Passage {
        let course = self.rank.course;
        let name = if course.name.is_empty() { "Document" } else { &course.name };
        Passage {
            document: course.id.clone(),
            name: name.into(),
            source: match self.piece.page {
                Some(page) => format!("{name}, p.{page}"),
                None => name.into(),
            },
            subject: course.subject.clone(),
            by_ai: course.by_ai || course.source == "ai",
            origin: course.origin.clone(),
            quality: course.quality.clone(),
            kind: Some(self.piece.kind.clone()),
            page: self.piece.page,
            chunk: Some(self.piece.id.clone()),
            text: self.piece.text.clone(),
            rank: Some(self.score as f64),
            reasons: self.reasons.clone(),
            ..Passage::default()
        }
    }
}

/// The first four, each once.
fn few(reasons: Vec<String>) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for reason in reasons {
        if !kept.contains(&reason) {
            kept.push(reason);
        }
    }
    kept.truncate(4);
    kept
}

/// What is written just before and just after, to link the pages.
fn neighbours<'r>(scored: &[Candidate<'r>], kept: &[Candidate<'r>]) -> Vec<Candidate<'r>> {
    let place = |found: &Candidate| (found.rank.at, found.at);
    let here: HashSet<_> = kept.iter().map(place).collect();
    let near = |found: &&Candidate| {
        let (course, at) = place(found);
        let (from, to) = (at.saturating_sub(AROUND), at + AROUND);
        !here.contains(&(course, at)) && (from..=to).any(|at| here.contains(&(course, at)))
    };
    let next = |found: &Candidate<'r>| {
        let mut next = found.clone();
        next.score = (next.score - 1).max(1);
        next.reasons.push("Passage voisin pour relier les pages".into());
        next.reasons = few(next.reasons);
        next
    };
    scored.iter().filter(near).map(next).collect()
}

/// The best of each document, then the others, each said once.
fn diverse<'r>(ranked: &[Candidate<'r>], most: usize) -> (Vec<Candidate<'r>>, usize, bool) {
    let mut first: Vec<&Candidate> = Vec::new();
    for found in ranked {
        if !first.iter().any(|known| known.rank.at == found.rank.at) {
            first.push(found);
        }
    }
    first.sort_by_key(|found| !found.rank.pinned);
    let (mut chosen, mut used, mut truncated) = (Vec::<Candidate>::new(), 0, false);
    let (mut ids, mut said, mut of) = (HashSet::new(), HashSet::new(), HashMap::<usize, usize>::new());
    for found in first.into_iter().chain(ranked) {
        let text = plain(&clean(&json!(found.piece.text), usize::MAX));
        let count = of.entry(found.rank.at).or_default();
        if ids.contains(&found.piece.id) || said.contains(&text) || *count >= OF_ONE {
            continue;
        }
        if most - used < 200 {
            truncated = true;
            continue;
        }
        let mut found = found.clone();
        let short = cut(&found.piece.text, most - used);
        truncated |= short.len() < found.piece.text.len();
        found.piece.text = short.into();
        used += length(&found.piece.text);
        *count += 1;
        ids.insert(found.piece.id.clone());
        said.insert(text);
        chosen.push(found);
    }
    (chosen, used, truncated)
}

/// The notions several passages speak of.
fn links(chosen: &[Candidate]) -> Vec<Value> {
    struct Link {
        concept: String,
        documents: Vec<String>,
        names: Vec<String>,
        subjects: Vec<String>,
        count: usize,
    }
    let mut links: Vec<Link> = Vec::new();
    for found in chosen {
        let course = found.rank.course;
        let subject = course.subject.as_deref().unwrap_or_default();
        let said = format!("{} {subject} {} {}", course.name, found.piece.kind, cut(&found.piece.text, 1200));
        let told = words(&said).into_iter();
        let told = told.filter(|term| term.len() >= 5 && !among(TASKS, term) && !among(VAGUE, term));
        for concept in told.take(18) {
            let at = links.iter().position(|link| link.concept == concept).unwrap_or_else(|| {
                let empty = || Vec::new();
                links.push(Link { concept, documents: empty(), names: empty(), subjects: empty(), count: 0 });
                links.len() - 1
            });
            let link = &mut links[at];
            let add = |to: &mut Vec<String>, what: &str| {
                if !what.is_empty() && !to.iter().any(|known| known == what) {
                    to.push(what.into());
                }
            };
            add(&mut link.documents, &course.id);
            add(&mut link.names, if course.name.is_empty() { "Document" } else { &course.name });
            add(&mut link.subjects, subject);
            link.count += 1;
        }
    }
    links.retain(|link| link.documents.len() >= 2 || link.count >= 2);
    links.sort_by(|a, b| {
        (b.documents.len().cmp(&a.documents.len()))
            .then(b.count.cmp(&a.count))
            .then_with(|| a.concept.cmp(&b.concept))
    });
    links.truncate(8);
    let shown = |link: &Link| {
        json!({
            "concept": link.concept,
            "documentIds": link.documents,
            "documentNames": link.names[..link.names.len().min(6)],
            "subjects": link.subjects[..link.subjects.len().min(6)],
            "passageCount": link.count,
        })
    };
    links.iter().map(shown).collect()
}

/// How sure the choice is, and what to say of it.
fn trust(summary: &mut Value, chosen: &[Candidate], ranks: &[Rank], asked: &Asked, control: &Control) {
    let direct = chosen.iter().any(|found| found.rank.direct > 0);
    let matched = chosen.iter().any(|found| found.matches > 0);
    let follows = asked.hints.follows;
    let mut warnings = Vec::new();
    if chosen.is_empty() {
        warnings.push("Aucune preuve locale suffisamment pertinente n'a ete retenue.");
    }
    if asked.broad {
        warnings.push("Exploration large du corpus local: aucune source n'etait fixee manuellement.");
    }
    if !chosen.is_empty() && !direct && !follows && !asked.all && !asked.broad {
        warnings.push("Selection faible: les signaux directs etaient insuffisants.");
    }
    if ranks.iter().any(|rank| rank.boost > 0) && !follows && !asked.all {
        warnings.push("Les boosts de session n'ont pas force de source sans signal direct.");
    }
    let mut reasons: Vec<&String> = Vec::new();
    for reason in chosen.iter().flat_map(|found| &found.reasons) {
        if !reasons.contains(&reason) {
            reasons.push(reason);
        }
    }
    reasons.truncate(8);
    summary["selectionConfidence"] = json!(match () {
        () if chosen.is_empty() => "none",
        () if !control.is_empty() || matched => "high",
        () if direct || asked.all => "medium",
        () => "low",
    });
    summary["selectionWarnings"] = json!(warnings);
    summary["selectionReasons"] = json!(reasons);
}
