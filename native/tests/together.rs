//! What is written here reaches the search, and a text and its file change together or not at all.

mod common;

use std::time::{Duration, Instant};

use common::Profile;
use cpui::Waker;
use quicknote_native::api::{Ask, Change, Desk, Event, Query};
use quicknote_native::store::Store;
use rusqlite::Connection;
use serde_json::{Value, json};

/// Waits for what is asked for, and passes over the rest.
fn wait<T>(desk: &Desk, what: &str, mut found: impl FnMut(Event) -> Option<T>) -> T {
    let begun = Instant::now();
    loop {
        match desk.next() {
            Some(event) => {
                if let Some(found) = found(event) {
                    return found;
                }
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
        assert!(begun.elapsed() < Duration::from_secs(30), "{what} never came");
    }
}

#[test]
fn the_search_follows_what_is_written_here() {
    let profile = Profile::seeded("together-search", 0);
    let desk = Desk::open(profile.place(), Waker::new(|| ()));
    desk.ask(Ask::Create { title: "Les volcans".into(), subject: "SVT".into() });
    let course = wait(&desk, "the course", |event| match event {
        Event::Created(answer) => Some(answer.unwrap()),
        _ => None,
    });
    assert_eq!(course.rag_status.as_deref(), Some("pending"));
    let prepared = |event| match event {
        Event::Prepared(id) => Some(id),
        _ => None,
    };
    let state = || {
        let store = Store::open(profile.path()).unwrap();
        let reading = store.reading(&course.id).unwrap();
        (reading.document.rag_stale, reading.document.rag_status.unwrap())
    };
    assert_eq!(wait(&desk, "the search", prepared), course.id);
    let first = state();
    assert!(!first.0 && first.1 != "pending", "{first:?}");

    // Written many times over: prepared for the last of them.
    for version in 1..9 {
        let text = format!("# Les volcans\n\nLa lave, {version} fois.");
        desk.ask(Ask::SaveText { document: course.id.clone(), text, version });
    }
    desk.ask(Ask::Change(Change::Rename(course.id.clone(), "Volcans.md".into())));
    let mut written = 0;
    wait(&desk, "the last change", |event| match event {
        Event::Rewritten(_, answer) => {
            answer.unwrap();
            written += 1;
            None
        }
        Event::Changed(_, answer) => Some(answer.unwrap()),
        _ => None,
    });
    assert_eq!(written, 8);
    for _ in 0..60 {
        let store = Store::open(profile.path()).unwrap();
        store.put_in(&course.id, None).unwrap();
        store.rename(&course.id, "Volcans.md").unwrap();
    }
    let database = Connection::open(profile.path().join("data/quicknote.db")).unwrap();
    let told = "SELECT value_json FROM app_state WHERE key = 'documents-changed'";
    let told: String = database.query_row(told, [], |row| row.get(0)).unwrap();
    let told: Value = serde_json::from_str(&told).unwrap();
    let (last, items) = (told["last"].as_u64().unwrap(), told["items"].as_array().unwrap());
    assert_eq!((items.len(), &items[99]), (100, &json!([last, course.id])));
    let begun = Instant::now();
    while state().0 {
        assert!(begun.elapsed() < Duration::from_secs(30), "still {:?}", state());
        std::thread::sleep(Duration::from_millis(50));
    }
    let found = Store::open(profile.path()).unwrap();
    let query = Query { text: "volcans".into(), ..Query::default() };
    assert!(!found.library(&query, None, 10).unwrap().items[0].rag_stale);
    // Prepared here, without the server.
}

#[test]
fn a_text_and_its_file_change_together_or_not_at_all() {
    let profile = Profile::seeded("together-file", 0);
    let store = Store::open(profile.path()).unwrap();
    let course = store.create("Les marées", "SVT").unwrap();
    let file = profile.path().join(format!("uploads/{}.md", course.id));
    store.write_text(&course.id, "# Les marées\n\nLa lune.", 1).unwrap();
    let same = |what: &str| {
        let reading = store.reading(&course.id).unwrap();
        assert_eq!(
            (reading.extracted_text.as_str(), reading.content_version),
            ("# Les marées\n\nLa lune.", 2),
            "{what}"
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), reading.extracted_text, "{what}");
        let uploads = std::fs::read_dir(file.parent().unwrap()).unwrap();
        let halves = uploads.map(|one| one.unwrap().file_name().into_string().unwrap());
        assert_eq!(halves.filter(|name| name.ends_with(".tmp")).count(), 0, "{what}");
    };
    same("written");

    let lock = |locked: bool| {
        let mut rights = std::fs::metadata(&file).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)] // Windows only.
        rights.set_readonly(locked);
        std::fs::set_permissions(&file, rights).unwrap();
    };
    lock(true);
    let refused = store.write_text(&course.id, "# Perdu", 2).unwrap_err();
    assert!(
        refused.text.starts_with("Le fichier de ce cours n'a pas pu être enregistré"),
        "{}",
        refused.text
    );
    lock(false);
    same("the file could not be written");

    let database = Connection::open(profile.path().join("data/quicknote.db")).unwrap();
    let full =
        "CREATE TRIGGER full BEFORE INSERT ON app_state BEGIN SELECT RAISE(ABORT, 'disque plein'); END";
    database.execute_batch(full).unwrap();
    assert!(store.write_text(&course.id, "# Perdu", 2).is_err());
    assert!(store.rename(&course.id, "Perdu").is_err() && store.delete(&course.id).is_err());
    assert!(store.create("Perdu", "SVT").is_err() && store.create_folder("Perdu").is_err());
    same("the database is full");
    assert_eq!(store.folders().unwrap().len(), 2);
    // Refused at the very last moment, once the file is written.
    let late = "DROP TRIGGER full;
        CREATE TABLE late(id TEXT REFERENCES documents(id) DEFERRABLE INITIALLY DEFERRED);
        CREATE TRIGGER late AFTER UPDATE ON documents BEGIN INSERT INTO late VALUES ('personne'); END";
    database.execute_batch(late).unwrap();
    assert!(store.write_text(&course.id, "# Perdu", 2).is_err());
    same("the end was refused");
    database.execute_batch("DROP TRIGGER late").unwrap();
    store.write_text(&course.id, "# Les marées\n\nLe soleil aussi.", 2).unwrap();
}
