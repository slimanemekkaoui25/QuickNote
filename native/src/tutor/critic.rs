//! Looks an answer over before it is kept: cut short, off the subject, quoting what was never given,
//! or with the manners of a machine. What it can, it puts right itself; for the rest it asks the AI
//! once more. What comes back takes the place of the answer only if it is one: else the answer that
//! was read stays, without what it quotes and nobody gave.

use regex::{Captures, Regex};
use serde_json::{Value, json};

use crate::ai::{Reply, Request, Said};
use crate::store::loose::{clean, figure, held, length, list, named, pattern, space, text, trim};
use crate::store::{plain, tidied};
use crate::talk::Failure;

/// What can be wrong: its name, what it touches, how bad it is, who puts it right, and what the AI
/// is told when it does.
struct Flaw(&'static str, &'static str, &'static str, &'static str, &'static str);

const EMPTY: Flaw = Flaw(
    "response.empty",
    "completeness",
    "error",
    "model",
    "Produis une reponse complete et directement exploitable.",
);
const CUT: Flaw = Flaw(
    "response.truncated",
    "completeness",
    "error",
    "model",
    "Reecris la reponse en entier avec une conclusion complete, sans annoncer une continuation.",
);
const ASTRAY: Flaw = Flaw(
    "understanding.technical-drift",
    "understanding",
    "error",
    "model",
    "Reponds au probleme technique signale; ne cree ni fiche, ni cours, ni quiz, ni flashcards.",
);
const FORMULA: Flaw = Flaw(
    "formatting.math-delimiter",
    "formatting",
    "error",
    "model",
    "Ferme chaque delimiteur LaTeX; utilise $...$ en ligne et $$...$$ pour un bloc.",
);
const LENGTHY: Flaw = Flaw(
    "style.explicit-brief-violation",
    "style",
    "error",
    "model",
    "Respecte la demande explicite de brievete et ne conserve que ce qui debloque la question.",
);
const OPENER: Flaw = Flaw("style.filler-opener", "style", "warning", "local", "");
const PERSONA: Flaw = Flaw("style.provider-persona", "style", "warning", "local", "");
const CLOSING: Flaw = Flaw("style.generic-closing", "style", "warning", "local", "");
const INVITATION: Flaw = Flaw("style.unrequested-next-step", "style", "warning", "local", "");
const DEFENSIVE: Flaw = Flaw("style.defensive-correction", "style", "warning", "none", "");
const SHORT: Flaw = Flaw("completeness.deep-response-too-short", "completeness", "warning", "none", "");
const EVIDENCE: Flaw = Flaw(
    "grounding.unsupported-evidence",
    "grounding",
    "error",
    "model",
    "Supprime tout identifiant de preuve absent des preuves autorisees.",
);
const SOURCE: Flaw = Flaw(
    "grounding.unsupported-local-source",
    "grounding",
    "error",
    "model",
    "Ne cite que les documents et pages effectivement presents dans les preuves autorisees.",
);
const UNSEEN: Flaw = Flaw(
    "grounding.false-evidence-unavailable",
    "grounding",
    "error",
    "model",
    "Utilise les preuves fournies au lieu de pretendre qu'elles sont indisponibles.",
);
const REPAIR: Flaw = Flaw("response.repair-failed", "completeness", "error", "none", "");
const RETRY: Flaw = Flaw("formatting.structured-retry", "formatting", "error", "model", "");

type Flaws = Vec<&'static Flaw>;

/// What was looked over, as it is kept with the answer.
#[derive(Debug, Clone, Default)]
pub struct Reviewed {
    pub text: String,
    pub critique: Value,
    /// It is not what was heard.
    pub replaced: bool,
    /// What the AI answered when it was asked to put it right.
    pub again: Option<Reply>,
}

/// What an answer is held against.
#[derive(Debug, Clone, Copy)]
pub struct Held<'h> {
    pub kind: &'h str,
    /// How it was to be said.
    pub manner: &'h Value,
    /// What was found in the courses, when something was looked for.
    pub packet: &'h Value,
    pub at: &'h str,
}

/// Puts the answer right, with `repair` asking the AI again when it takes that.
pub fn review(
    reply: &Reply,
    held: Held,
    mut repair: impl FnMut(Request) -> Result<Reply, Failure>,
    asked: &Request,
) -> Result<Reviewed, Failure> {
    let first = tidied(&reply.text);
    let before = inspect(&first, reply, held);
    let (mut last, repairs) = mend(&first, held.manner);
    let mut after = inspect(&last, reply, held);
    let (mut again, mut tried) = (None, false);
    let grave = |flaws: &Flaws| flaws.iter().copied().filter(|flaw| flaw.2 == "error").collect::<Flaws>();

    let wrong = grave(&after);
    if !wrong.is_empty() {
        tried = true;
        let right = match repair(once_more(asked, &last, &wrong)) {
            Ok(reply) => {
                let text = tidied(unmarked(&reply.text));
                let left = inspect(&text, &reply, held);
                let right = grave(&left).is_empty() && answers(asked, &last, &text, &wrong);
                right.then_some((text, left, reply))
            }
            Err(failure) if failure.code == "AI_REQUEST_ABORTED" => return Err(failure),
            Err(_) => None,
        };
        if let Some((text, left, reply)) = right {
            (last, after, again) = (text, left, Some(reply));
        } else {
            last = tidied(&founded(&last, held.packet));
            after = inspect(&last, reply, held);
            after.push(&REPAIR);
        }
    }
    let verdict = match () {
        () if after.iter().any(|flaw| flaw.0 == EMPTY.0) => "reject",
        () if !grave(&after).is_empty() => "keep",
        () if !repairs.is_empty() || again.is_some() => "repair",
        () => "pass",
    };
    let critique = Critique {
        verdict,
        mode: "deterministic",
        kind: held.kind,
        before: &before,
        after: &after,
        repairs: &repairs,
        attempts: u64::from(tried),
        by_ai: again.is_some(),
        lengths: [length(&first), length(&last)],
        routes: [&reply.route["id"], again.as_ref().map_or(&reply.route["id"], |again| &again.route["id"])],
        at: held.at,
    }
    .told();
    if verdict == "reject" {
        let text =
            "QuickNote n'a pas pu valider cette réponse. Relance la génération ou reformule la demande.";
        let (code, text) = ("AI_RESPONSE_REJECTED".into(), text.into());
        return Err(Failure { code, status: 502, provider: String::new(), text });
    }
    Ok(Reviewed { replaced: last != first, text: last, critique, again })
}

/// What is kept with an answer a program read: how many times it had to be asked for again.
pub fn structured(kind: &str, attempts: u64, route: &Value, lengths: [usize; 2], at: &str) -> Value {
    let attempts = attempts.min(3);
    let before: Flaws = if attempts > 0 { vec![&RETRY] } else { Vec::new() };
    let critique = Critique {
        verdict: if attempts > 0 { "repair" } else { "pass" },
        mode: "structured",
        kind,
        before: &before,
        after: &Vec::new(),
        repairs: &[],
        attempts,
        by_ai: attempts > 0,
        lengths,
        routes: [&route["id"]; 2],
        at,
    };
    critique.told()
}

struct Critique<'c> {
    verdict: &'c str,
    mode: &'c str,
    kind: &'c str,
    before: &'c Flaws,
    after: &'c Flaws,
    repairs: &'c [&'c str],
    attempts: u64,
    by_ai: bool,
    lengths: [usize; 2],
    routes: [&'c Value; 2],
    at: &'c str,
}

impl Critique<'_> {
    fn told(self) -> Value {
        let each = |flaws: &Flaws| {
            let told = |Flaw(code, touches, grave, by, _): &&Flaw| json!({ "code": code, "category": touches, "severity": grave, "repair": by });
            flaws.iter().map(told).collect::<Vec<_>>()
        };
        let mut checks = json!({});
        for touches in ["understanding", "completeness", "grounding", "formatting", "style"] {
            let mut grave = self.after.iter().filter(|flaw| flaw.1 == touches).map(|flaw| flaw.2);
            let status = match grave.clone().next() {
                None => "pass",
                Some(_) if grave.any(|grave| grave == "error") => "fail",
                Some(_) => "warning",
            };
            checks[touches] = status.into();
        }
        let kind = clean(&json!(self.kind), 64);
        let route = |route: &Value| held(&json!(clean(route, 180)));
        let mut whole = json!({
            "verdict": self.verdict,
            "validationMode": self.mode,
            "responseKind": if kind.is_empty() { "text" } else { &kind },
            "initialIssues": each(self.before),
            "remainingIssues": each(self.after),
            "checks": checks,
            "localRepairs": self.repairs,
            "repairAttempts": self.attempts,
            "modelRepair": self.by_ai,
            "originalLength": self.lengths[0],
            "finalLength": self.lengths[1],
            "originalRouteId": route(self.routes[0]),
            "finalRouteId": route(self.routes[1]),
            "createdAt": self.at,
        });
        let id = named("response-critique", &whole);
        let mut critique = json!({ "schemaVersion": "response-critique.v1", "id": id, "createdAt": self.at });
        if let (Some(critique), Some(whole)) = (critique.as_object_mut(), whole.as_object_mut()) {
            whole.shift_remove("createdAt");
            critique.append(whole);
        }
        critique
    }
}

/// Around the answer to put right, in the message that asks for it.
const MARKS: [&str; 2] = ["<reponse>", "</reponse>"];

/// The same request, with what it gave and what is to be put right in it. The answer goes with the
/// question, in one message: told apart, as a turn of its own, the AI may take it for something
/// else and say there is nothing to put right. Without an answer, the question is just asked again.
fn once_more(asked: &Request, draft: &str, flaws: &Flaws) -> Request {
    let mut lines = vec!["REPARATION INTERNE QUICKNOTE (priorite absolue):".to_string()];
    if !draft.is_empty() {
        let [open, close] = MARKS;
        lines.extend([
            format!("Le dernier message contient la reponse a corriger, entre {open} et {close}."),
            "Reecris cette reponse en entier, sans parler de la correction et sans ajouter de faits non justifies.".into(),
        ]);
    }
    lines.push(
        "Conserve l'intention du dernier message, le niveau et les preuves autorisees du prompt initial."
            .into(),
    );
    for flaw in flaws.iter().filter(|flaw| !flaw.4.is_empty()) {
        let line = format!("- {}", flaw.4);
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    lines.push("Retourne uniquement la reponse finale corrigee.".into());
    let directive = lines.join("\n");
    let mut again = asked.clone();
    again.system =
        if asked.system.is_empty() { directive } else { format!("{}\n\n{directive}", asked.system) };
    if !draft.is_empty() {
        let [open, close] = MARKS;
        let draft = MARKS.iter().fold(draft.to_string(), |draft, mark| draft.replace(mark, ""));
        let draft = format!("Reponse a reecrire en entier, corrigee:\n{open}\n{draft}\n{close}");
        match again.messages.last_mut().filter(|last| !last.by_ai) {
            Some(last) => last.text = format!("{}\n\n{draft}", last.text),
            None => again.messages.push(Said::by_student(draft)),
        }
    }
    (again.temperature, again.web) = (0.2, false);
    again
}

/// Without the marks the answer was shown between, when the AI gives them back, nor what it says
/// around them.
fn unmarked(said: &str) -> &str {
    let said = trim(said);
    let between = said.split_once(MARKS[0]).and_then(|(_, rest)| rest.rsplit_once(MARKS[1]));
    if let Some((inside, _)) = between {
        return trim(inside);
    }
    let said = said.strip_prefix(MARKS[0]).unwrap_or(said);
    trim(said.strip_suffix(MARKS[1]).unwrap_or(said))
}

/// Whether what came back is the answer put right, and not a word about putting it right.
fn answers(asked: &Request, draft: &str, said: &str, wrong: &Flaws) -> bool {
    let about = pattern!(
        r"\b(?:brouillon|draft|reparation interne|(?:contraintes|consignes) internes|(?:reponse|texte|rien|aucune erreur) a (?:corriger|reecrire))\b"
    );
    // The student may be the one who speaks of a draft.
    let spoken = |text: &str| about.is_match(&plain(text));
    let theirs = asked.messages.last().is_some_and(|last| spoken(&last.text));
    if spoken(said) && !spoken(draft) && !theirs {
        return false;
    }
    let shorter = wrong.iter().any(|flaw| [LENGTHY.0, ASTRAY.0].contains(&flaw.0));
    shorter || length(said) * 2 >= length(draft)
}

fn opener() -> &'static Regex {
    pattern!(r"(?i)^(?:bien s[uû]r|avec plaisir|excellente question|bonne question|absolument)\b[!.,:;\s-]*")
}

fn persona() -> &'static Regex {
    pattern!(
        r"(?i)^en tant qu(?:e|')\s+(?:ia|intelligence artificielle|mod[eè]le(?: de langage)?|assistant(?: ia)?)[^.!?\n]*[.!?]?\s*"
    )
}

fn closing() -> &'static Regex {
    pattern!(
        r"(?i)(?:^|\n\s*\n?)(?:j['’]esp[eè]re que (?:cela|ca|ça) t['’]aide|n['’]h[eé]site pas (?:si tu as|a|à|pour)[^\n]*)[.!?\s]*$"
    )
}

fn invitation() -> &'static Regex {
    pattern!(
        r"(?i)(?:^|\n\s*\n?)(?:veux-tu|souhaites-tu|je peux te|on peut|dis-moi si|si tu veux)[^\n]*[?!]?\s*$"
    )
}

/// What is put right without asking anyone.
fn mend(said: &str, manner: &Value) -> (String, Vec<&'static str>) {
    let (mut said, mut repairs) = (tidied(said), Vec::new());
    let quiet = manner["response"]["nextStep"] == "none";
    let manners = [(&OPENER, opener()), (&PERSONA, persona()), (&CLOSING, closing())];
    for (flaw, found) in manners.into_iter().chain(quiet.then(|| (&INVITATION, invitation()))) {
        let next = found.replace(&said, "");
        let next = trim(&next);
        if !next.is_empty() && next != said {
            (said, _) = (next.to_string(), repairs.push(flaw.0));
        }
    }
    (tidied(&said), repairs)
}

fn inspect(said: &str, reply: &Reply, held: Held) -> Flaws {
    let said = trim(said);
    let response = &held.manner["response"];
    let (repairs, deep) = (response["objective"] == "repair", response["depth"] == "deep");
    let astray =
        pattern!(r"(?im)^(?:#{1,6}\s*)?(?:fiche de r[eé]vision|mini[- ]cours|qcm|quiz|flashcards?)\b");
    let defends =
        pattern!(r"(?i)^(?:ce n['’]est pas de ma faute|tu as mal compris|comme je l['’]ai d[eé]j[aà] dit)\b");
    let brief = response["depth"] == "brief"
        && list(&response["reasons"]).iter().any(|reason| reason == "request-depth:brief");
    let lines = said.split('\n').filter(|line| !trim(line).is_empty()).count();
    let long = length(said);
    let flaws = [
        (long < 2, &EMPTY),
        (cut_short(reply), &CUT),
        (repairs && astray.is_match(said), &ASTRAY),
        (formula_open(said), &FORMULA),
        (brief && (long > 2200 || lines > 18), &LENGTHY),
        (opener().is_match(said), &OPENER),
        (persona().is_match(said), &PERSONA),
        (closing().is_match(said), &CLOSING),
        (response["nextStep"] == "none" && invitation().is_match(said), &INVITATION),
        (repairs && defends.is_match(said), &DEFENSIVE),
        (deep && long > 0 && long < 320, &SHORT),
    ];
    let mut flaws: Flaws = flaws.into_iter().filter(|(is, _)| *is).map(|(_, flaw)| flaw).collect();
    if !held.packet.is_null() {
        flaws.extend(unfounded(said, held.packet));
    }
    flaws
}

fn cut_short(reply: &Reply) -> bool {
    if reply.cut || reply.continued > 0 {
        return reply.cut;
    }
    let last = reply.ended.iter().rev().map(|why| why.trim().to_lowercase()).find(|why| !why.is_empty());
    let reasons = ["length", "max_tokens", "max_output_tokens", "incomplete"];
    last.is_some_and(|last| reasons.iter().any(|reason| last.contains(reason)))
}

/// Whether a formula is opened and not closed.
pub fn formula_open(said: &str) -> bool {
    let said = pattern!(r"(?s)```.*?```").replace_all(said, "");
    let said = pattern!(r"`[^`\n]*`").replace_all(&said, "");
    let (mut inline, mut blocks, mut odd, mut before) = (0, 0, false, ' ');
    let mut signs = said.chars().peekable();
    while let Some(sign) = signs.next() {
        if sign == '$' && before != '\\' {
            let mut run = 1;
            while signs.next_if_eq(&'$').is_some() {
                run += 1;
            }
            match run {
                1 => inline += 1,
                2 => blocks += 1,
                _ => odd = true,
            }
        }
        before = sign;
    }
    let formula = pattern!(r"\\[a-zA-Z]+|[_^{}=]|\d\s*[+*/-]\s*\d").is_match(&said);
    let count = |sign: &str| said.matches(sign).count();
    odd || blocks % 2 != 0
        || formula && inline % 2 != 0
        || count(r"\[") != count(r"\]")
        || count(r"\(") != count(r"\)")
}

/// What it says of the courses that is not in what was found there.
fn unfounded(said: &str, packet: &Value) -> Flaws {
    let mut flaws = Vec::new();
    let count = list(&packet["items"]).len();
    if quotes().captures_iter(said).any(|quote| beyond(&quote, count)) {
        flaws.push(&EVIDENCE);
    }
    if files().captures_iter(said).any(|file| unknown(&file, said, packet)) {
        flaws.push(&SOURCE);
    }
    let blind = pattern!(
        r"(?i)(?:je n['’]ai pas (?:acces|acc[eè]s|le contenu)|je ne peux pas (?:lire|acceder|acc[eé]der)|document (?:n['’]est pas|non) disponible|aucun extrait (?:n['’]est|ne m['’]est) fourni)"
    );
    if count > 0 && blind.is_match(&plain(said)) {
        flaws.push(&UNSEEN);
    }
    flaws
}

fn quotes() -> &'static Regex {
    pattern!(r"(?i)[ \t]?\[E(\d+)\]")
}

fn files() -> &'static Regex {
    pattern!(r"(?i)[ \t]?\[([^\]\n]{1,260}\.(?:pdf|docx?|pptx?|txt|md)(?:\s*,?\s*p(?:age)?\.?\s*\d+)?)\]")
}

/// Whether that quote is of none of the passages that were found.
fn beyond(quote: &Captures, count: usize) -> bool {
    quote[1].parse().map_or(true, |at: usize| at < 1 || at > count)
}

/// Whether that document is none of those found. With a parenthesis after, it is a link.
fn unknown(file: &Captures, said: &str, packet: &Value) -> bool {
    let end = file.get(0).map_or(0, |whole| whole.end());
    !said[end..].starts_with('(') && !allowed(&file[1], packet)
}

/// The answer without the passages and the documents it names and was never given.
fn founded(said: &str, packet: &Value) -> String {
    if packet.is_null() {
        return said.into();
    }
    let count = list(&packet["items"]).len();
    let bare = |found: &Captures, away: bool| if away { String::new() } else { found[0].to_string() };
    let said = quotes().replace_all(said, |quote: &Captures| bare(quote, beyond(quote, count)));
    files().replace_all(&said, |file: &Captures| bare(file, unknown(file, &said, packet))).into_owned()
}

/// Whether that document, at that page, was among what was found.
fn allowed(named: &str, packet: &Value) -> bool {
    let bare =
        |text: &str| plain(text).split(space).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ");
    let page = pattern!(r"(?i)\bp(?:age)?\.?\s*(\d+)\b").captures(named);
    let page = page.and_then(|page| page[1].parse::<f64>().ok()).filter(|page| *page != 0.0);
    let name = bare(named);
    list(&packet["sourceRefs"]).iter().any(|source| {
        let here = page.is_none_or(|page| figure(source, "pageNumber").unwrap_or_default() == page);
        let known = [&source["sourceRef"], &source["documentName"]].map(|known| bare(&text(known)));
        let same = |known: &String| !known.is_empty() && (name.contains(&known[..]) || known.contains(&name));
        here && known.iter().any(same)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPEN: &str = "La dérivée est $f'(x) = 2x et elle donne la pente de la tangente en chaque point.";
    const LOST: &str =
        "Le brouillon précédent n'a pas été généré, car il n'y avait pas de brouillon à corriger.";

    fn reply(text: &str) -> Reply {
        Reply { text: text.into(), ..Reply::default() }
    }

    fn asked(question: &str) -> Request {
        Request { messages: vec![Said::by_student(question)], ..Request::default() }
    }

    fn failure(code: &str) -> Failure {
        Failure { code: code.into(), status: 502, provider: String::new(), text: "Panne".into() }
    }

    /// What is kept of `first`, when the AI answers `second` to what it is asked then.
    fn after(
        question: &str,
        first: &str,
        second: Result<&str, &str>,
        manner: Value,
        packet: Value,
    ) -> Result<Reviewed, Failure> {
        let held = Held { kind: "chat", manner: &manner, packet: &packet, at: "2026-12-18T00:00:00.000Z" };
        let again = |_| second.map(reply).map_err(failure);
        review(&reply(first), held, again, &asked(question))
    }

    fn kept(question: &str, first: &str, second: Result<&str, &str>) -> Reviewed {
        after(question, first, second, Value::Null, Value::Null).unwrap()
    }

    #[test]
    fn a_word_about_the_correction_is_not_the_answer() {
        let other =
            "Il n'y a aucune réponse à corriger ici, donne-moi le texte et je le reprendrai volontiers.";
        for word in [LOST, other, "Voilà."] {
            let reviewed = kept("La dérivée ?", OPEN, Ok(word));
            assert_eq!((reviewed.text.as_str(), reviewed.replaced), (OPEN, false), "{word}");
            assert!(reviewed.again.is_none());
            assert_eq!(reviewed.critique["verdict"], "keep");
            assert_eq!(reviewed.critique["repairAttempts"], 1);
        }
    }

    #[test]
    fn a_good_correction_takes_its_place() {
        let right = OPEN.replace("2x et", "2x$ et");
        let marked = format!("<reponse>\n{right}\n</reponse>");
        let introduced = format!("Voici la réponse corrigée :\n\n{marked}\n\nC'est fait.");
        for said in [right.clone(), marked, introduced, format!("<reponse>\n{right}")] {
            let reviewed = kept("La dérivée ?", OPEN, Ok(&said));
            assert_eq!((reviewed.text.as_str(), reviewed.replaced), (right.as_str(), true));
            assert_eq!(reviewed.critique["verdict"], "repair");
        }
        // The student may be asking about a draft.
        let draft = format!("Ton brouillon est juste. {right}");
        assert_eq!(kept("Relis mon brouillon", OPEN, Ok(&draft)).text, draft);
        // Nothing wrong: nobody is asked.
        assert_eq!(kept("La dérivée ?", &right, Err("NEVER")).critique["verdict"], "pass");
    }

    #[test]
    fn a_failed_correction_leaves_the_answer_and_a_stop_stops() {
        assert_eq!(kept("La dérivée ?", OPEN, Err("AI_DOWN")).text, OPEN);
        let stopped = after("?", OPEN, Err("AI_REQUEST_ABORTED"), Value::Null, Value::Null);
        assert_eq!(stopped.unwrap_err().code, "AI_REQUEST_ABORTED");
    }

    #[test]
    fn an_empty_answer_is_asked_for_again_then_refused() {
        assert_eq!(kept("La dérivée ?", "", Ok("C'est une pente.")).text, "C'est une pente.");
        for second in [Ok(""), Err("AI_DOWN")] {
            let refused = after("?", "", second, Value::Null, Value::Null);
            assert_eq!(refused.unwrap_err().code, "AI_RESPONSE_REJECTED");
        }
        let again = once_more(&asked("La dérivée ?"), "", &vec![&EMPTY]);
        assert_eq!((again.messages.len(), again.messages[0].text.as_str()), (1, "La dérivée ?"));
    }

    #[test]
    fn a_long_answer_may_come_back_short_when_that_was_asked() {
        let brief = json!({ "response": { "depth": "brief", "reasons": ["request-depth:brief"] } });
        let long = "Une phrase de trop. ".repeat(150);
        let reviewed = after("En bref ?", &long, Ok("C'est une pente."), brief, Value::Null).unwrap();
        assert_eq!(reviewed.text, "C'est une pente.");
    }

    #[test]
    fn what_was_never_given_is_not_quoted() {
        let packet = json!({
            "items": [{ "id": "a" }],
            "sourceRefs": [{ "documentName": "Cours.pdf", "pageNumber": 2 }],
        });
        let first =
            "La pente est positive [E1] et croissante [E7]. Vu dans [Cours.pdf, p. 2] et [Faux.pdf, p. 9].";
        let reviewed = after("?", first, Ok(LOST), Value::Null, packet).unwrap();
        assert_eq!(reviewed.text, "La pente est positive [E1] et croissante. Vu dans [Cours.pdf, p. 2] et.");
        assert!(reviewed.replaced, "the window is told");
    }

    #[test]
    fn the_answer_to_put_right_goes_with_the_question() {
        let mut request = asked("La dérivée ?");
        request.messages.insert(0, Said::by_ai("Bonjour"));
        let again = once_more(&request, OPEN, &vec![&FORMULA]);
        assert_eq!(again.messages.len(), 2, "no turn of its own");
        let last = &again.messages[1];
        assert!(!last.by_ai && last.text.starts_with("La dérivée ?") && last.text.contains(OPEN));
        assert!(again.system.contains(FORMULA.4));
    }
}
