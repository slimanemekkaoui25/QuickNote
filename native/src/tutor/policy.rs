//! How to teach: what the answer must do, and what it must not.

use serde_json::{Value, json};

use super::known;
use crate::store::loose::{figure, list};

const REQUIRED: [(&str, &str); 13] = [
    (
        "answer-current-request-first",
        "Reponds d'abord a la demande actuelle avant toute ouverture facultative.",
    ),
    (
        "acknowledge-technical-failure",
        "Reconnais concretement le probleme signale avant de proposer un test minimal.",
    ),
    (
        "diagnose-minimal-reproduction",
        "Distingue le contenu genere du probleme de rendu avec le plus petit exemple utile.",
    ),
    (
        "acknowledge-correction",
        "Prends la correction de l'utilisateur au serieux et verifie le point conteste.",
    ),
    (
        "verify-contested-claim",
        "Compare le point conteste aux preuves disponibles avant d'affirmer la correction.",
    ),
    ("replace-faulty-part-only", "Corrige la partie fautive sans reconstruire inutilement toute la reponse."),
    (
        "explain-from-prerequisite",
        "Pars du prerequis minimal, puis avance par une seule etape logique a la fois.",
    ),
    (
        "contrast-misconception",
        "Oppose explicitement la confusion probable au raisonnement correct avec un exemple discriminant.",
    ),
    ("require-transfer", "Demande ou montre un transfert vers un exemple nouveau, sans changer de notion."),
    (
        "follow-practice-plan",
        "Respecte exactement la cible, la strategie, la difficulte et le format du PracticePlan.",
    ),
    (
        "structure-for-reuse",
        "Organise le support pour qu'il soit directement reutilisable pendant une revision.",
    ),
    ("preserve-evidence-boundary", "Separe clairement les preuves locales des connaissances generales."),
    ("ask-one-focused-question", "Pose une seule question courte qui debloque la cible manquante."),
];

const FORBIDDEN: [(&str, &str); 7] = [
    ("no-learning-artifact", "Ne genere ni fiche, ni QCM, ni flashcards, ni cours dans cette reponse."),
    ("no-topic-lesson", "Ne transforme pas un retour technique en lecon sur le sujet mentionne."),
    ("no-defensive-language", "Ne justifie pas la reponse precedente et n'emploie pas de langage defensif."),
    ("no-silent-topic-switch", "Ne change pas silencieusement de sujet ou d'objectif."),
    ("no-fake-local-citation", "N'invente jamais de document, page ou preuve locale."),
    ("no-provider-choice", "Ne choisis pas un autre provider, modele ou outil que celui du plan."),
    ("no-extra-question", "N'ajoute aucune seconde question ou formulaire de clarification."),
];

pub fn of(intent: &Value, found: &Value, practice: &Value) -> Value {
    let kind = intent["kind"].as_str().unwrap_or_default();
    let (level, confusions) = known(found);
    let explains = matches!(kind, "explanation" | "artifact.mini_course");
    let way = match kind {
        _ if intent["requiresClarification"] == true => "clarification",
        "feedback.technical_issue" => "technical-repair",
        "feedback.correction" => "correction-repair",
        _ if !practice.is_null() => "guided-practice",
        "artifact.revision_sheet" | "artifact.summary" => "structured-synthesis",
        _ if explains && !confusions.is_empty() => "contrastive-explanation",
        _ if explains && matches!(&level[..], "unknown" | "emerging") => "scaffolded-explanation",
        _ if explains && level == "secure" => "transfer-explanation",
        _ => "direct-answer",
    };
    let (more, less): (&[&str], &[&str]) = match way {
        "clarification" => (&["ask-one-focused-question"], &["no-extra-question", "no-learning-artifact"]),
        "technical-repair" => (
            &["acknowledge-technical-failure", "diagnose-minimal-reproduction"],
            &["no-learning-artifact", "no-topic-lesson"],
        ),
        "correction-repair" => (
            &["acknowledge-correction", "verify-contested-claim", "replace-faulty-part-only"],
            &["no-defensive-language", "no-silent-topic-switch"],
        ),
        "scaffolded-explanation" => (&["explain-from-prerequisite"], &[]),
        "contrastive-explanation" => (&["contrast-misconception"], &[]),
        "transfer-explanation" => (&["require-transfer"], &[]),
        "guided-practice" => (&["follow-practice-plan"], &[]),
        "structured-synthesis" => (&["structure-for-reuse"], &[]),
        _ => (&[], &[]),
    };
    let evidence = figure(&found["evidence"], "itemCount").or_else(|| figure(found, "selectedPassages"));
    let ground = match kind {
        "feedback.technical_issue" => "conversation-only",
        _ if evidence.is_some_and(|count| count > 0.0) => "local-evidence",
        _ => "general-allowed",
    };
    let required = [&["answer-current-request-first", "preserve-evidence-boundary"], more].concat();
    let forbidden = [&["no-fake-local-citation", "no-provider-choice"], less].concat();
    json!({
        "schemaVersion": "pedagogy-policy.v1",
        "teachingMove": way,
        "grounding": ground,
        "requirements": required,
        "prohibitions": forbidden,
        "reasons": [format!("move:{way}"), format!("intent:{kind}"), format!("grounding:{ground}")],
    })
}

/// The same as it is told to the AI.
pub fn directive(policy: &Value) -> String {
    let ground = match policy["grounding"].as_str() {
        Some("local-evidence") => "Les preuves locales selectionnees sont la base factuelle prioritaire.",
        Some("conversation-only") => {
            "Le dernier retour utilisateur et la reponse precedente sont le contexte principal."
        }
        _ => "Les connaissances generales sont permises, sans attribution a un document local.",
    };
    let mut lines = vec![
        "POLITIQUE PEDAGOGIQUE QUICKNOTE (decision moteur prioritaire):".to_string(),
        format!("- Mouvement: {}.", policy["teachingMove"].as_str().unwrap_or_default()),
        format!("- Ancrage: {ground}"),
    ];
    for (field, word, rules) in
        [("requirements", "Exigence", &REQUIRED[..]), ("prohibitions", "Interdit", &FORBIDDEN[..])]
    {
        for rule in list(&policy[field]) {
            let told = rules.iter().find(|(name, _)| rule == name);
            lines.extend(told.map(|(_, told)| format!("- {word}: {told}")));
        }
    }
    lines.join("\n")
}
