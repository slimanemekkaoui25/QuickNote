//! The judge of revision methods, with a played AI: what it is told of the student, when it is
//! asked, and what is kept of it.

mod common;

use std::sync::Arc;

use common::Profile;
use common::played::{Line, Played, events, whole};
use quicknote_native::ai::Model;
use quicknote_native::ai::wire::Stop;
use quicknote_native::answer::method::{advised, results, wanted};
use quicknote_native::answer::{Means, answer};
use quicknote_native::api::{Provider, Secret};
use quicknote_native::search::meaning::Meaning;
use quicknote_native::store::{Measured, Store, history};
use quicknote_native::talk::{Failure, Speech, Tool};
use rusqlite::Connection;
use serde_json::{Value, json};

fn said(text: &str) -> Line {
    events(&[json!({
        "candidates": [{ "content": { "parts": [{ "text": text }] }, "finishReason": "STOP" }],
        "usageMetadata": { "promptTokenCount": 10, "candidatesTokenCount": 5, "totalTokenCount": 15 },
    })])
}

const VERDICT: &str = "**Verdict** : Peu rentable, tu relis sans te tester.\n\n**Le plus gros problème** : le jour \
    du bac, tu reconnaîtras sans savoir refaire.\n\n**À essayer** : 20 minutes de flashcards devinées, à \
    refaire dans deux jours.\n\n**Ce que je ne sais pas** : ce que tu dois rédiger.";

/// Three answers to questions, two of them right, on two days; one card late.
fn answered(profile: &Profile) {
    let database = Connection::open(profile.path().join("data/quicknote.db")).unwrap();
    let ago = |hours: i64| {
        let at = jiff::Timestamp::now() - jiff::SignedDuration::from_hours(hours);
        at.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
    };
    let add = "INSERT INTO learning_events(id, schema_version, event_type, actor, session_id, document_id,
            concept_id, dedupe_key, payload_json, evidence_json, occurred_at, recorded_at)
        VALUES (?, 'learning-event.v1', ?, 'learner', 's', NULL, NULL, ?, ?, '[]', ?, ?)";
    let rows = [
        ("practice.quiz.answered", true, 1),
        ("practice.quiz.answered", false, 1),
        ("practice.quiz.answered", true, 50),
        // Too old to count.
        ("practice.quiz.answered", true, 24 * 40),
    ];
    for (at, (kind, right, hours)) in rows.into_iter().enumerate() {
        let payload = json!({ "correct": right }).to_string();
        let when = ago(hours);
        let id = format!("evt-test-{at}");
        database.execute(add, rusqlite::params![id, kind, id, payload, when, when]).unwrap();
    }
}

#[test]
fn the_judge_is_told_what_was_measured_and_asks_before_judging() {
    let profile = Profile::seeded("method", 0);
    answered(&profile);
    let store = Store::open(profile.path()).unwrap();
    let exam = (jiff::Zoned::now().date() + jiff::Span::new().days(10)).to_string();
    let student = json!({
        "identity": { "firstName": "Léa" },
        "education": { "level": "1re", "pathway": "general", "subjects": ["Histoire"] },
        "goals": { "primaryGoal": "exam-prep", "exam": "Bac", "examDate": exam, "targetAverage": 14 },
        "preferences": {
            "weeklyStudyTime": "2-4h", "sessionMinutes": 25,
            "preferredFormats": ["quiz"], "coachingStyle": "concise",
        },
    });
    store.save_profile(&student).unwrap();

    let played = Played::new(&[
        said("Combien de temps te reste-t-il avant le bac ?"),
        said(VERDICT),
        whole(400, json!({})),
    ]);
    let model = Model::new(Provider::Gemini, "gemini-x", Secret("cle-inventee".into()), &played.address);
    let never: Stop = Arc::new(|| false);
    let mut meaning = Meaning::new("http://127.0.0.1:9", &never);
    let mut nothing = |_: &str, _: Option<&str>| -> Result<(), Failure> { Ok(()) };
    let mut means = Means {
        store: &store,
        model: &model,
        meaning: &mut meaning,
        stop: &never,
        seeing: false,
        reread: &mut nothing,
    };
    let speech = |message: &str, tool| Speech { message: message.into(), tool, ..Speech::default() };

    // Asked for: it is told the class, the goal, the exam and what was measured, by the code.
    let first =
        answer(&mut means, &speech("Je relis mes fiches", Some(Tool::Method)), "r1", &mut |_| {}).unwrap();
    assert_eq!(first.message.mode.as_deref(), Some("method"));
    let asked = played.asked();
    let told = asked[0]["body"].to_string();
    for part in [
        "Niveau : Première, voie générale",
        "Objectif : Préparer un examen, viser 14/20",
        "dans 10 jours",
        "3 réponses à des QCM, dont 2 justes (67 %)",
        "des révisions sur 2 jours différents",
    ] {
        assert!(told.contains(part), "{part}: {told}");
    }

    // Its questions answered, the next message goes to it again, with what was said before.
    let second = answer(&mut means, &speech("Il me reste dix jours", None), "r2", &mut |_| {}).unwrap();
    assert!(second.message.text.starts_with("**Verdict**"));
    let again = played.asked()[1]["body"].to_string();
    assert!(again.contains("Je relis mes fiches") && again.contains("Combien de temps"), "{again}");
    let shown = history(&store.chat().unwrap());
    let messages = shown["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 4);
    assert!(messages.iter().all(|said| said["mode"] == "method"));
    // The verdict given, the chat goes on as before; it advises the cards it speaks of.
    assert!(!wanted(None, messages));
    assert_eq!(advised(VERDICT), Tool::Flashcards);
    assert_eq!(advised("**Verdict** : Adapté si tu fais des QCM."), Tool::Quiz);

    // When the AI fails, nothing is kept.
    let failed = answer(&mut means, &speech("Et maintenant ?", Some(Tool::Method)), "r3", &mut |_| {});
    assert!(failed.is_err());
    assert_eq!(history(&store.chat().unwrap())["messages"].as_array().unwrap().len(), 4);
}

#[test]
fn nothing_measured_is_said_to_be_unknown() {
    let today = jiff::civil::date(2026, 12, 15);
    let none = Measured { answered: 0, right: 0, rated: 0, known: 0, days: 0, late: 3, today };
    assert_eq!(results(&none), "");
    let cards = Measured { rated: 1, known: 1, days: 1, ..none };
    let said = results(&cards);
    assert!(
        said.contains("1 flashcard notée, dont 1 sue (100 %)") && said.contains("3 cartes à revoir"),
        "{said}"
    );
    let _: Value = json!(said);
}
