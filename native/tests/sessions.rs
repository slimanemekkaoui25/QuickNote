//! Cards and quizzes gone through here: the order mixed without changing the answers, nothing half
//! written on a full disk, and the decks of the first versions still opened.

mod common;

use std::time::{Duration, Instant};

use common::{Profile, rows};
use quicknote_native::api::{Action, Ask, Desk, Essay, Event, Judge, Mark, Rating, Strategy, Worth};
use quicknote_native::session::Play;
use quicknote_native::store::Store;
use rusqlite::Connection;
use serde_json::{Value, json};

#[test]
fn the_order_changes_but_not_the_answers() {
    let profile = Profile::seeded("sessions-order", 0);
    let documents: Value = profile.notions();
    let quiz = documents["quiz"].as_str().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let names = |items: &Value| {
        let name = |item: &Value| item["id"].as_str().unwrap().to_string();
        items.as_array().unwrap().iter().map(name).collect::<Vec<_>>()
    };
    let sorted = |mut names: Vec<String>| {
        names.sort();
        names
    };
    let plain = store.open_session(quiz, &Strategy::Restart, false).unwrap();
    let mixed = store.open_session(quiz, &Strategy::Restart, true).unwrap();
    let (before, after) = (names(&plain["snapshot"]["items"]), names(&mixed["snapshot"]["items"]));
    assert_ne!(before, after, "one chance in 479 million");
    assert_eq!(json!(after), mixed["itemOrder"]);
    assert_eq!(sorted(before), sorted(after));
    let first = |session: &Value| {
        let items = session["snapshot"]["items"].as_array().unwrap();
        items
            .iter()
            .filter(|item| names(&item["choices"])[0] == item["correctChoiceId"].as_str().unwrap())
            .count()
    };
    assert_eq!(first(&plain), 12);
    assert!(first(&mixed) < 12, "the right answer is not always the first one");
    for item in mixed["snapshot"]["items"].as_array().unwrap() {
        assert_eq!(names(&item["choices"]).len(), 4);
        assert!(names(&item["choices"]).contains(&item["correctChoiceId"].as_str().unwrap().to_string()));
    }
}

/// What cannot be written is not half written.
#[test]
fn a_full_disk_keeps_the_session_as_it_was() {
    let profile = Profile::seeded("sessions-full", 0);
    let documents: Value = profile.notions();
    let cards = documents["cards"].as_str().unwrap();
    let store = Store::open(profile.path()).unwrap();
    let opened = store.open_session(cards, &Strategy::Restart, false).unwrap();
    let database = Connection::open(profile.path().join("data/quicknote.db")).unwrap();
    let refuse = |name: &str, what: &str| {
        let text = format!("CREATE TRIGGER {name} BEFORE {what} BEGIN SELECT RAISE(ABORT, 'plein'); END");
        database.execute_batch(&text).unwrap();
    };
    // The other one is not left either.
    refuse("no_session", "INSERT ON study_sessions");
    assert_eq!(store.open_session(cards, &Strategy::Restart, false).unwrap_err().code, "DATABASE_ERROR");
    let resumed = store.open_session(cards, &Strategy::Resume, false).unwrap();
    assert_eq!(resumed, opened);

    // An answer counts even if nothing can be learnt from it.
    refuse("no_event", "INSERT ON learning_events");
    let moved = store.act(opened["id"].as_str().unwrap(), 1, &Action::Reveal).unwrap();
    assert_eq!(moved["revision"], 2);
    let events: i64 =
        database.query_row("SELECT COUNT(*) FROM learning_events", [], |row| row.get(0)).unwrap();
    assert_eq!(events, 0);
}

/// The decks of the first versions are only text: they are read, then all goes on.
#[test]
fn a_deck_of_the_first_versions_still_opens() {
    let profile = Profile::seeded("sessions-old", 0);
    let documents: Value = profile.notions();
    let cards = documents["cards"].as_str().unwrap();
    let database = Connection::open(profile.path().join("data/quicknote.db")).unwrap();
    let forget =
        "UPDATE documents SET payload_json = json_set(payload_json, '$.learningContent', NULL) WHERE id = ?";
    assert_eq!(database.execute(forget, [cards]).unwrap(), 1);
    drop(database);

    let desk = Desk::open(profile.place(), cpui::Waker::new(|| ()));
    let next = || {
        let begun = Instant::now();
        loop {
            if let Some(event) = desk.next() {
                return event;
            }
            assert!(begun.elapsed() < Duration::from_secs(30), "no answer");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    assert!(matches!(next(), Event::Started(Ok(_))));
    desk.ask(Ask::Deck(cards.into()));
    let Event::Deck(_, Ok(deck)) = next() else { panic!("the deck is read") };
    assert_eq!((deck.cards.len(), deck.sessions.items.len()), (3, 0));
    desk.ask(Ask::Open { document: cards.into(), strategy: Strategy::Resume, shuffle: false });
    let Event::Opened(_, Ok(session)) = next() else { panic!("a session is opened") };
    assert_eq!(session.snapshot.items.len(), 3);
    for (action, revision) in [(Action::Reveal, 2), (Action::Rate(Rating::Known), 3)] {
        desk.ask(Ask::Act { session: session.id.clone(), action });
        let Event::Acted(_, _, Ok(session)) = next() else { panic!("it goes on") };
        assert_eq!(session.revision, revision);
    }
    drop(desk);
    assert_eq!(rows(&profile, "learning_events", "rowid").len(), 2);
}

/// Written questions kept, read again, and gone through: the answer saved before its correction, the
/// correction discussed, and what it says of the student noted once.
#[test]
fn written_questions_are_counted_in_points() {
    let profile = Profile::seeded("sessions-written", 0);
    let store = Store::open(profile.path()).unwrap();
    let document = profile.essays();
    let deck = store.cards(&document).unwrap();
    assert_eq!(deck.content["items"][0]["points"][1]["quote"], "dans les chloroplastes", "nothing is lost");
    assert!(deck.text.contains("## Corrigé") && deck.text.contains("- Elle se passe dans les chloroplastes"));

    let opened = store.open_session(&document, &Strategy::Restart, false).unwrap();
    let id = opened["id"].as_str().unwrap().to_string();
    assert_eq!((&opened["kind"], &opened["score"]["total"]), (&json!("written"), &json!(7)));
    let filed: String = profile
        .database()
        .query_row("SELECT kind FROM study_sessions WHERE id = ?", [&id], |row| row.get(0))
        .unwrap();
    assert_eq!(filed, "quiz", "the only name the database knows for it");
    let mut revision = 1;
    let mut act = |action: Action| {
        let done = store.act(&id, revision, &action);
        revision += u64::from(done.is_ok());
        done
    };
    let mark = |point: &str, verdict| Mark { point: point.into(), verdict, ..Mark::default() };
    let corrected = |text: &str| {
        let marks = vec![mark("p1", Worth::Right), mark("p2", Worth::Unsure), mark("p8", Worth::Right)];
        Action::Correct(Essay { text: text.into(), marks, ..Essay::default() })
    };
    assert_eq!(act(Action::Next).unwrap_err().code, "STUDY_ACTION_INVALID");
    assert!(act(corrected("")).is_err(), "nothing to correct");
    act(Action::Write("Elle fabrique du sucre".into())).unwrap();
    assert!(act(corrected("Autre chose")).is_err(), "a correction of something else");
    let done = act(corrected("Elle fabrique du sucre")).unwrap();
    let essay = &done["state"]["answers"]["w1"]["essay"];
    assert_eq!(essay["marks"].as_array().unwrap().len(), 5, "one mark for each point expected, no more");
    assert_eq!(essay["marks"][2]["verdict"], "missed");
    assert_eq!(done["score"], json!({ "correct": 1, "total": 7 }));
    assert!(act(Action::Write("Trop tard".into())).is_err());

    // The last word is the student's, until the question is left.
    assert!(act(Action::Claim("p1".into())).is_err(), "already right");
    assert_eq!(act(Action::Claim("p2".into())).unwrap()["score"]["correct"], 2);
    assert_eq!(act(Action::Claim("p2".into())).unwrap()["score"]["correct"], 1);
    let again = act(Action::Rewrite).unwrap();
    assert_eq!(
        again["state"]["answers"]["w1"]["essay"]["text"], "Elle fabrique du sucre",
        "kept to be put right"
    );
    assert_eq!(again["score"]["correct"], 0);
    act(corrected("Elle fabrique du sucre")).unwrap();
    act(Action::Claim("p2".into())).unwrap();
    assert_eq!(rows(&profile, "learning_events", "rowid").len(), 0, "nothing is noted before it is left");
    act(Action::Next).unwrap();
    assert!(act(Action::Finish).is_err(), "the second one has no answer");
    let nobody = Essay { judge: Judge::Nobody, ..Essay::default() };
    act(Action::Correct(nobody)).unwrap();
    assert!(act(Action::Claim("p1".into())).is_err(), "nothing was written to claim it from");
    act(Action::Previous).unwrap();
    assert!(act(Action::Claim("p3".into())).is_err(), "already counted");
    act(Action::Next).unwrap();
    let over = act(Action::Finish).unwrap();
    assert_eq!(
        (&over["status"], &over["score"]),
        (&json!("completed"), &json!({ "correct": 2, "total": 7 }))
    );
    assert_eq!(over["assessment"]["outcome"]["band"], "needs-support");

    let events = rows(&profile, "learning_events", "rowid");
    let said: Vec<&Value> = events.iter().map(|event| &event["payload_json"]).collect();
    assert_eq!(said.len(), 3, "each question once, then the end");
    assert_eq!((&said[0]["correct"], &said[0]["points"]["found"]), (&json!(false), &json!(2)));
    assert!(said[0]["evidenceQuality"].as_f64() < Some(0.82), "a claimed point says less");
    let answered = |event: &Value| event["event_type"] == "practice.quiz.answered";
    assert_eq!(events.iter().filter(|event| answered(event)).count(), 2);
    store.due(&document).unwrap();
    assert_eq!(rows(&profile, "review_cards", "rowid").len(), 2, "both come back later");

    let mistakes = store.open_session(&document, &Strategy::Mistakes(id), false).unwrap();
    assert_eq!(mistakes["itemOrder"], json!(["w1", "w2"]));

    // Opened from what the home says to review today: still written questions, with their points.
    let past = "UPDATE review_cards SET due_at = '2020-01-01T00:00:00.000Z' WHERE item_id = 'w1'";
    let later = "UPDATE review_cards SET due_at = '2999-01-01T00:00:00.000Z' WHERE item_id = 'w2'";
    profile.database().execute_batch(&format!("{past}; {later}")).unwrap();
    let due = store.open_session(&document, &Strategy::Due, true).unwrap();
    assert_eq!((&due["kind"], &due["itemOrder"]), (&json!("written"), &json!(["w1"])));
    assert_eq!(due["snapshot"]["items"][0]["points"].as_array().unwrap().len(), 5);
    let title = "Questions écrites - La photosynthèse";
    let opened = serde_json::from_value(due).unwrap();
    assert!(matches!(Play::new(title, opened), Ok(Play::Written(_))), "and the window can show them");
}
