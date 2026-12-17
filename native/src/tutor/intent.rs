//! What a message asks for: an answer, something to keep, exercises, or to put right what was said.

use serde_json::{Value, json};

use crate::store::loose::{clean, cut, held, length, pattern, space, trim};
use crate::store::{Kept, number, plain, refused};

/// The longest message.
const LONGEST: usize = 6000;

/// What can be asked for, and the name the first versions gave it.
const KINDS: [(&str, &str); 10] = [
    ("conversation", "chat"),
    ("explanation", "explain"),
    ("feedback.correction", "chat"),
    ("feedback.technical_issue", "chat"),
    ("practice.quiz", "quiz"),
    ("practice.flashcards", "flashcards"),
    ("practice.exercise_set", "exercise_set"),
    ("artifact.revision_sheet", "revision_sheet"),
    ("artifact.summary", "summary"),
    ("artifact.mini_course", "mini_course"),
];

struct Found<'f> {
    kind: &'f str,
    sure: f64,
    signals: Vec<&'f str>,
    hint: Option<String>,
    otherwise: Option<(&'f str, f64)>,
    explicit: bool,
    unclear: bool,
}

impl Found<'_> {
    fn told(self) -> Value {
        let former = KINDS.iter().find(|(kind, _)| *kind == self.kind).map_or("chat", |(_, former)| former);
        let otherwise =
            self.otherwise.map(|(kind, sure)| json!({ "kind": kind, "confidence": number(sure) }));
        json!({
            "schemaVersion": "tutor.intent.v1",
            "kind": self.kind,
            "legacyIntent": former,
            "confidence": number(self.sure),
            "explicit": self.explicit,
            "requiresClarification": self.unclear,
            "signals": self.signals,
            "targetHint": self.hint,
            "alternatives": otherwise.into_iter().collect::<Vec<_>>(),
        })
    }
}

/// What was chosen rather than written.
pub fn chosen(kind: &str) -> Kept<Value> {
    let kind = clean(&json!(kind), LONGEST);
    let known = KINDS.iter().find(|(name, former)| *name == kind || (*former == kind && *former != "chat"));
    let known = known.or_else(|| (kind == "chat").then_some(&KINDS[0]));
    let Some((kind, _)) = known else {
        let kind = if kind.is_empty() { "vide" } else { &kind };
        return Err(refused("UNKNOWN_FORCED_INTENT", &format!("Intention forcee inconnue: {kind}.")));
    };
    let (signals, sure) = (vec!["forced-intent"], 1.0);
    let found = Found { kind, sure, signals, hint: None, otherwise: None, explicit: true, unclear: false };
    Ok(found.told())
}

pub fn of(message: &str) -> Kept<Value> {
    let said = clean(&json!(message), usize::MAX);
    if said.is_empty() {
        return Err(refused("EMPTY_TUTOR_MESSAGE", "Le message ne peut pas etre vide."));
    }
    if length(&said) > LONGEST {
        let text = "Le message depasse la limite du Tutor Engine.";
        return Err(refused("TUTOR_MESSAGE_TOO_LONG", text));
    }
    let text = clean(&json!(plain(&said).replace(['’', '\''], " ")), usize::MAX);
    Ok(read(&said, &text).told())
}

fn read<'f>(said: &str, text: &str) -> Found<'f> {
    let hint = about(said);
    let found = |kind, sure, signals, otherwise| Found {
        kind,
        sure,
        signals,
        hint: hint.clone(),
        otherwise: Some(otherwise),
        explicit: true,
        unclear: false,
    };
    let failure = pattern!(
        r"\b(ne (?:marche|fonctionne|s affiche) pas|n a pas (?:marche|fonctionne)|rien ne s affiche|ne correspond pas|hors sujet|a cote de la plaque|tu n as pas repondu|tu as oublie|est faux|est incorrect)\b"
    )
    .is_match(text);
    let correction = pattern!(
        r"\b(corrige|correction|reponse fausse|reponse incorrecte|tu t es trompe|ce n est pas ce que j ai demande)\b"
    )
    .is_match(text);
    let polite =
        pattern!(r"^(peux[- ]tu|pourrais[- ]tu|est ce que tu peux|je veux|j aimerais)\b").is_match(text);
    let question = !polite
        && pattern!(
            r"^(pourquoi|comment|qu est ce|c est quoi|a quoi sert|quelle? est|quels? sont|est ce que)\b"
        )
        .is_match(text);
    let of_the_tutor = pattern!(r"\b(ton|ta|tes|tu|quicknote)\b").is_match(text);

    if (failure || correction) && (!question || of_the_tutor) {
        let technical = pattern!(
            r"\b(latex|formatage|rendu|affichage|interface|bouton|chargement|popup|pop up|page|bloc|code|bug)\b"
        )
        .is_match(text);
        let signals = [
            (failure, "feedback:failure"),
            (correction, "feedback:correction"),
            (technical, "feedback:technical"),
        ];
        let signals = signals.iter().filter(|(is, _)| *is).map(|(_, signal)| *signal).collect();
        let kind = if technical { "feedback.technical_issue" } else { "feedback.correction" };
        return found(kind, 0.97, signals, ("conversation", 0.03));
    }
    if question {
        return found("explanation", 0.91, vec!["speech-act:information-question"], ("conversation", 0.09));
    }

    let creates = pattern!(
        r"\b(cree|creer|genere|generer|fais|faire|prepare|preparer|construis|produis|fabrique|donne[- ]moi|propose[- ]moi|je veux|j aimerais)\b"
    )
    .is_match(text);
    let words = text.split(space).count();
    let begins =
        pattern!(r"^(?:un |une |des )?(?:qcm|quiz|flashcards?|cartes? de revision|fiche|mini[- ]cours)\b")
            .is_match(text);
    let short = words <= 10 && begins;
    let things = [
        ("practice.flashcards", "artifact:flashcards", pattern!(r"\b(flashcards?|cartes? de revision)\b")),
        ("practice.quiz", "artifact:quiz", pattern!(r"\b(qcm|quiz)\b")),
        (
            "artifact.revision_sheet",
            "artifact:revision-sheet",
            pattern!(r"\b(fiche(?:s)?(?: de revision)?|revision sheet)\b"),
        ),
        ("artifact.mini_course", "artifact:mini-course", pattern!(r"\b(mini[- ]cours|cours complet)\b")),
    ];
    let thing = things.iter().find(|(.., named)| named.is_match(text) && (creates || short));
    if let Some((kind, signal, _)) = thing {
        let (sure, action, other) =
            if creates { (0.97, "action:create", 0.03) } else { (0.82, "action:short-command", 0.18) };
        let unclear = hint.is_none() && short && words <= 2;
        return Found { unclear, ..found(kind, sure, vec![signal, action], ("conversation", other)) };
    }

    let practises = pattern!(
        r"\b(interroge[- ]moi|teste[- ]moi|testez[- ]moi|entraine[- ]moi|fais[- ]moi travailler|faire travailler|entrainement)\b"
    );
    if practises.is_match(text) || creates && pattern!(r"\b(exercices?|entrainement)\b").is_match(text) {
        return found("practice.exercise_set", 0.95, vec!["action:practice"], ("conversation", 0.05));
    }
    let sums = pattern!(
        r"^(?:(?:peux[- ]tu |pourrais[- ]tu )?(?:me )?|(?:fais|prepare)[- ]moi (?:un )?)(?:resume|resumer|synthetise|faire une synthese)\b"
    );
    if sums.is_match(text) {
        return found("artifact.summary", 0.96, vec!["action:summary"], ("conversation", 0.04));
    }
    if pattern!(r"\b(explique|expliquer|aide[- ]moi a comprendre)\b").is_match(text) {
        return found("explanation", 0.95, vec!["action:explain"], ("conversation", 0.05));
    }
    let signals = vec!["fallback:conversation"];
    Found { explicit: false, ..found("conversation", 0.74, signals, ("explanation", 0.26)) }
}

/// What comes after « sur », « à partir de »…
fn about(said: &str) -> Option<String> {
    let after = pattern!(r"(?i)\b(?:sur|à propos de|a propos de|à partir de|a partir de|concernant)\s+(.+)$");
    let text = after.captures(said)?.get(1)?.as_str();
    let text = cut(trim(text).trim_end_matches(['?', '!', '.']), 180);
    held(&json!(text)).as_str().map(|text| trim(text).into())
}
