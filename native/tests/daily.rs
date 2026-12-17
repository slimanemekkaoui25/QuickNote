//! A marathon kept when the disk is full: nothing half written, and nothing learnt stops nothing.

mod common;

use common::{Profile, rows};
use quicknote_native::store::Store;
use rusqlite::Connection;
use serde_json::{Value, json};

fn database(profile: &Profile) -> Connection {
    Connection::open(profile.path().join("data/quicknote.db")).unwrap()
}

fn question(id: &str, text: &str) -> Value {
    let choice = |i: usize| json!({ "id": format!("{id}-{i}"), "text": format!("Choix {i}") });
    let choices = [0, 1, 2, 3].map(choice);
    json!({ "id": id, "question": text, "choices": choices, "correctChoiceId": format!("{id}-0"),
            "explanation": "Parce que." })
}

/// What cannot be written is not half written, and what cannot be learnt stops nothing.
#[test]
fn a_full_disk_keeps_the_marathon_as_it_was() {
    let profile = Profile::seeded("daily-full", 0);
    let store = Store::open(profile.path()).unwrap();
    let refuse = |name: &str, what: &str| {
        let text = format!("CREATE TRIGGER {name} BEFORE {what} BEGIN SELECT RAISE(ABORT, 'plein'); END");
        database(&profile).execute_batch(&text).unwrap();
    };
    let marathon = |id: &str| {
        json!({ "id": id, "kind": "quiz", "subject": "Maths", "topic": "Pi", "status": "active",
                "items": [question("a", "Pi ?")], "answers": { "a": { "selectedChoiceId": "a-0", "validated": true } } })
    };
    refuse("no_event", "INSERT ON learning_events");
    let kept = store.save_marathon(&marathon("un")).unwrap();
    assert_eq!(kept["activeSession"]["answers"]["a"]["correct"], true);
    assert!(rows(&profile, "learning_events", "id").is_empty());
    refuse("no_marathon", "INSERT ON marathon_sessions WHEN NEW.id = 'deux'");
    assert_eq!(store.save_marathon(&marathon("deux")).unwrap_err().code, "DATABASE_ERROR");
    assert_eq!(store.marathons().unwrap(), kept, "the first one is not left");
}
