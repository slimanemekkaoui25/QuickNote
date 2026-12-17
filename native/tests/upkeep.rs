//! How the files are doing and the cleaning, on a folder given leftovers: files no document names,
//! files put aside long ago or lately, works finished long ago.

mod common;

use std::time::{Duration, Instant};

use common::Profile;
use quicknote_native::store::Store;
use rusqlite::{Connection, params};
use serde_json::{Value, json};

const DAY: i64 = 24 * 60 * 60 * 1000;

fn millis() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

fn stamp(millis: i64) -> String {
    jiff::Timestamp::from_millisecond(millis).unwrap().strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

/// The leftovers of a folder used for a long time.
fn leftovers(profile: &Profile) {
    let uploads = profile.path().join("uploads");
    std::fs::create_dir_all(&uploads).unwrap();
    std::fs::write(uploads.join("doc-1700000000000-0a1b2c3d.pdf"), b"%PDF oublie").unwrap();
    std::fs::write(uploads.join("doc-1700000000001-deadbeef.TXT"), b"un texte perdu").unwrap();
    std::fs::write(uploads.join("notes.txt"), b"pas a QuickNote").unwrap();
    std::fs::write(uploads.join("documents.json"), b"[]").unwrap();
    std::fs::create_dir_all(uploads.join("un-dossier")).unwrap();
    let aside = profile.path().join("data/orphan-quarantine");
    for (age, hex, files) in [(40, "00000001", 2), (3, "00000002", 1)] {
        let batch = aside.join(format!("{}-{hex}", millis() - age * DAY));
        std::fs::create_dir_all(&batch).unwrap();
        for at in 0..files {
            std::fs::write(batch.join(format!("doc-16{at}-0000000{at}.pdf")), vec![b'x'; 100 + at]).unwrap();
        }
        std::fs::write(batch.join("garde.txt"), b"inconnu").unwrap();
    }
    std::fs::create_dir_all(aside.join("pas-un-lot")).unwrap();
    let database = Connection::open(profile.path().join("data/quicknote.db")).unwrap();
    let job = "INSERT INTO jobs(id, type, category, status, input_json, attempts, cancel_requested,
        created_at, updated_at, completed_at) VALUES (?, 'document-import', 'documents', ?, '{}', 1, 0, ?, ?, ?)";
    for (id, status, age) in [
        ("job-old-done", "succeeded", 45),
        ("job-old-failed", "failed", 31),
        ("job-recent", "succeeded", 2),
        ("job-old-cancelled", "cancelled", 60),
    ] {
        let at = stamp(millis() - age * DAY);
        database.execute(job, params![id, status, at, at, at]).unwrap();
    }
}

/// Without what changes from one instant to the next.
fn steady(mut said: Value) -> Value {
    if said.get("health").is_some() {
        said["health"] = steady(said["health"].take());
    }
    {
        if let Some(health) = said.as_object_mut() {
            health.remove("generatedAt");
            if let Some(disk) = health.get_mut("disk").and_then(Value::as_object_mut) {
                disk.remove("freeBytes");
            }
            if let Some(last) = health.get_mut("lastMaintenance").and_then(Value::as_object_mut) {
                last.remove("completedAt");
                last.remove("actions");
            }
            // The journal of the database is the one of whoever wrote last.
            for (group, field) in
                [("database", "walBytes"), ("database", "sizeBytes"), ("storage", "walBytes")]
            {
                health.get_mut(group).and_then(Value::as_object_mut).map(|group| group.remove(field));
            }
            if let Some(storage) = health.get_mut("storage").and_then(Value::as_object_mut) {
                storage.remove("databaseBytes");
                storage.remove("totalBytes");
            }
        }
    }
    if let Some(actions) = said.get_mut("actions").and_then(Value::as_object_mut) {
        actions.remove("checkpoint");
    }
    said
}

#[test]
fn the_files_are_looked_at_and_cleaned() {
    let profile = Profile::seeded("upkeep", 0);
    leftovers(&profile);
    let store = Store::open(profile.path()).unwrap();
    let health = store.health().unwrap();
    assert_eq!(health["status"], "attention");
    assert_eq!(health["files"]["quarantineCandidates"], 2);
    assert_eq!(health["files"]["expiredQuarantine"], 2);
    assert_eq!(health["jobs"]["expiredTerminal"], 3);

    // Not without saying so.
    assert!(store.clean(&json!({})).is_err());
    let done = store.clean(&json!({ "confirmed": true })).unwrap();
    assert_eq!(done["actions"]["orphanFilesQuarantined"], 2);
    assert_eq!(done["actions"]["quarantineFilesPurged"], 2);
    assert_eq!(steady(store.health().unwrap()), steady(done["health"].clone()));

    // Twice over: nothing more to do.
    let again = store.clean(&json!({ "confirmed": true })).unwrap();
    assert_eq!(again["actions"]["orphanFilesQuarantined"], 0);
    assert_eq!(again["health"]["status"], "attention");
}

#[test]
fn a_document_without_its_file_is_told() {
    let profile = Profile::seeded("upkeep-missing", 0);
    let database = Connection::open(profile.path().join("data/quicknote.db")).unwrap();
    let stored: String =
        database.query_row("SELECT stored_name FROM documents LIMIT 1", [], |row| row.get(0)).unwrap();
    std::fs::remove_file(profile.path().join("uploads").join(&stored)).unwrap();
    database.execute("UPDATE documents SET stored_name = '../ailleurs.pdf' WHERE stored_name <> ? AND rowid = (SELECT max(rowid) FROM documents)", [&stored]).unwrap();
    let health = Store::open(profile.path()).unwrap().health().unwrap();
    assert_eq!((health["status"].as_str(), health["ok"].as_bool()), (Some("degraded"), Some(false)));
    assert!(health["documents"]["missing"].as_u64().unwrap() >= 1);
}

#[test]
fn the_window_checks_and_cleans_here() {
    use quicknote_native::api::{Ask, Desk, Done, Event, Upkeep};
    let profile = Profile::seeded("upkeep-window", 0);
    leftovers(&profile);
    let desk = Desk::open(profile.place(), cpui::Waker::new(|| ()));
    let asked = |upkeep: Upkeep| {
        desk.ask(Ask::Upkeep(upkeep.clone()));
        let begun = Instant::now();
        loop {
            match desk.next() {
                Some(Event::Upkeep(told, answer)) if told == upkeep => return answer.unwrap(),
                Some(_) => {}
                None => std::thread::sleep(Duration::from_millis(10)),
            }
            assert!(begun.elapsed() < Duration::from_secs(60), "{upkeep:?} never came");
        }
    };
    let Done::Checked(health) = asked(Upkeep::Check) else { panic!("not a check") };
    assert_eq!((health.status.as_str(), health.files.quarantine_candidates), ("attention", 2));
    let Done::Cleaned { files, jobs, health } = asked(Upkeep::Clean) else { panic!("not a cleaning") };
    assert_eq!((files, jobs, health.files.quarantine_candidates), (2, 3, 0));
}

#[test]
fn a_file_being_imported_is_not_put_aside() {
    let profile = Profile::seeded("upkeep-importing", 0);
    leftovers(&profile);
    let database = Connection::open(profile.path().join("data/quicknote.db")).unwrap();
    let job = "INSERT INTO jobs(id, type, category, status, input_json, attempts, cancel_requested, created_at, updated_at)
        VALUES ('job-importing', 'document-upload', 'documents', 'running', '{}', 1, 0, 'x', 'x')";
    database.execute(job, []).unwrap();
    let store = Store::open(profile.path()).unwrap();
    let orphan = profile.path().join("uploads/doc-1700000000000-0a1b2c3d.pdf");
    assert_eq!(store.clean(&json!({ "confirmed": true })).unwrap_err().code, "DATA_MAINTENANCE_BUSY");
    assert!(orphan.exists());
    database
        .execute("UPDATE jobs SET status = 'succeeded', completed_at = 'x' WHERE id = 'job-importing'", [])
        .unwrap();
    // Nor while a file is imported here.
    let importing = quicknote_native::store::Importing::begin();
    assert_eq!(store.clean(&json!({ "confirmed": true })).unwrap_err().code, "DATA_MAINTENANCE_BUSY");
    drop(importing);
    assert_eq!(store.clean(&json!({ "confirmed": true })).unwrap()["actions"]["orphanFilesQuarantined"], 2);
    assert!(!orphan.exists());
}

/// « Tout effacer »: every document, file and trace of work goes, and so does a file this program
/// was bringing in when its window closed. What the first screen needs to stay away is kept.
#[test]
fn everything_is_forgotten() {
    let profile = Profile::seeded("forget", 2);
    profile.sheet_and_photo();
    let database = Connection::open(profile.path().join("data/quicknote.db")).unwrap();
    database
        .execute("INSERT OR REPLACE INTO settings(key, value_json, updated_at) VALUES ('onboarding', '{\"done\":true}', 'hier')", [])
        .unwrap();
    drop(database);
    let quiz = profile.notions()["quiz"].as_str().unwrap().to_string();
    let store = Store::open(profile.path()).unwrap();
    // A quiz begun, which leaves a session and what was learnt.
    store.open_session(&quiz, &quicknote_native::api::Strategy::Restart, false).unwrap();
    let waiting = profile.path().join("imports-en-cours/0a1b2c3d4e5f6a7b");
    std::fs::create_dir_all(&waiting).unwrap();
    std::fs::write(waiting.join("Cours.txt"), "La photosynthèse").unwrap();
    assert!(!common::rows(&profile, "documents", "id").is_empty());

    store.forget_everything().unwrap();
    assert!(!profile.path().join("imports-en-cours").exists(), "a file kept aside is forgotten too");
    for table in
        ["documents", "study_sessions", "learning_events", "review_cards", "rag_chunks", "curriculum_nodes"]
    {
        assert!(common::rows(&profile, table, "rowid").is_empty(), "{table} is left");
    }
    let files = std::fs::read_dir(profile.path().join("uploads"))
        .map(|read| read.flatten().filter(|entry| entry.path().is_file()).count())
        .unwrap_or_default();
    assert_eq!(files, 0, "a file is left");
    let settings = common::rows(&profile, "settings", "key");
    assert!(settings.iter().any(|row| row["key"] == "onboarding"), "{settings:?}");
}
