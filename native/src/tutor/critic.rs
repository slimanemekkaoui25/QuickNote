//! Looks an answer over before it is kept: cut short, off the subject, quoting what was never given,
//! or with the manners of a machine. What it can, it puts right itself; for the rest it asks the AI
//! once more, then gives up.

use regex::Regex;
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
        match repair(once_more(asked, &last, &wrong)) {
            Ok(reply) => {
                last = tidied(&reply.text);
                after = inspect(&last, &reply, held);
                again = Some(reply);
            }
            Err(failure) if failure.code == "AI_REQUEST_ABORTED" => return Err(failure),
            Err(_) => after.push(&REPAIR),
        }
    }
    let verdict = match () {
        () if !grave(&after).is_empty() => "reject",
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

/// The same request, with what it gave and what is to be put right in it.
fn once_more(asked: &Request, draft: &str, flaws: &Flaws) -> Request {
    let mut lines = vec![
        "REPARATION INTERNE QUICKNOTE (priorite absolue):".to_string(),
        "Reecris le brouillon sans commenter la correction et sans ajouter de faits non justifies.".into(),
        "Conserve l'intention du dernier message, le niveau et les preuves autorisees du prompt initial."
            .into(),
    ];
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
    again.messages.push(Said::by_ai(draft));
    again.messages.push(Said::by_student("Corrige maintenant le brouillon selon les contraintes internes."));
    (again.temperature, again.web) = (0.2, false);
    again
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
    let mut quoted = pattern!(r"(?i)\[E(\d+)\]").captures_iter(said);
    if quoted.any(|quote| quote[1].parse().map_or(true, |at: usize| at < 1 || at > count)) {
        flaws.push(&EVIDENCE);
    }
    // What is between these brackets is not a link: no parenthesis after.
    let files =
        pattern!(r"(?i)\[([^\]\n]{1,260}\.(?:pdf|docx?|pptx?|txt|md)(?:\s*,?\s*p(?:age)?\.?\s*\d+)?)\]");
    let unknown = |found: regex::Captures| {
        let end = found.get(0).map_or(0, |whole| whole.end());
        !said[end..].starts_with('(') && !allowed(&found[1], packet)
    };
    if files.captures_iter(said).any(unknown) {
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
