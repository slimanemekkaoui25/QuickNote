//! Cards and quizzes gone through here: the order mixed without changing the answers, nothing half
//! written on a full disk, and the decks of the first versions still opened.

mod common;

use std::time::{Duration, Instant};

use common::{Profile, rows};
use quicknote_native::api::{Action, Ask, Desk, Event, Rating, Strategy};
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
