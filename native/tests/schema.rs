//! The database made and brought up to date here: every step recorded with its fingerprint, and a
//! database of another shape refused without being touched.

mod common;

use std::path::{Path, PathBuf};

use common::Profile;
use quicknote_native::store::{SCHEMA, Store, schema};
use rusqlite::Connection;

fn file(profile: &Profile) -> PathBuf {
    profile.path().join("data/quicknote.db")
}

/// The shape of every table, index, view and trigger, and the steps recorded.
fn shape(file: &Path) -> (Vec<(String, String, Option<String>)>, Vec<(i64, String, Option<String>)>) {
    let database = Connection::open(file).unwrap();
    let mut find = database
        .prepare(
            "SELECT type, name, sql FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY type, name",
        )
        .unwrap();
    let tables = find.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).unwrap();
    let tables = tables.map(Result::unwrap).collect();
    let mut find =
        database.prepare("SELECT version, name, checksum FROM schema_migrations ORDER BY version").unwrap();
    let steps = find.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).unwrap();
    (tables, steps.map(Result::unwrap).collect())
}

/// Every step, with its name and its fingerprint, as this version knows them.
fn known() -> Vec<(i64, String, String)> {
    let known = schema::fingerprints().into_iter();
    known.map(|(version, name, print)| (version, name.to_string(), print)).collect()
}

#[test]
fn a_new_database_records_every_step() {
    let profile = Profile::empty("schema-new");
    Store::open(profile.path()).unwrap();
    let steps = shape(&file(&profile)).1;
    assert_eq!(steps.last().map(|step| step.0), Some(SCHEMA));
    let steps: Vec<_> =
        steps.into_iter().map(|(version, name, print)| (version, name, print.unwrap())).collect();
    assert_eq!(steps, known());
    // Opened again, nothing changes.
    let before = shape(&file(&profile));
    Store::open(profile.path()).unwrap();
    assert_eq!(shape(&file(&profile)), before);
}

#[test]
fn a_database_of_another_shape_is_refused() {
    let profile = Profile::empty("schema-other");
    Store::open(profile.path()).unwrap();
    let changes = [
        "INSERT INTO schema_migrations(version, name, applied_at) VALUES (12, 'later', '')",
        "UPDATE schema_migrations SET checksum = 'autre' WHERE version = 3",
        "UPDATE schema_migrations SET name = 'autre' WHERE version = 5",
    ];
    for change in changes {
        let copy = profile.copy("schema-other-copy");
        Connection::open(file(&copy)).unwrap().execute(change, []).unwrap();
        let before = shape(&file(&copy));
        assert_eq!(Store::open(copy.path()).err().unwrap().code, "DATABASE_SCHEMA_UNKNOWN", "{change}");
        // Refused without anything changed.
        assert_eq!(shape(&file(&copy)), before, "{change}");
    }
    // A step whose fingerprint was never written is given one.
    let copy = profile.copy("schema-other-copy");
    Connection::open(file(&copy))
        .unwrap()
        .execute("UPDATE schema_migrations SET checksum = NULL", [])
        .unwrap();
    Store::open(copy.path()).unwrap();
    let prints: Vec<_> = shape(&file(&copy))
        .1
        .into_iter()
        .map(|(version, name, print)| (version, name, print.unwrap()))
        .collect();
    assert_eq!(prints, known());
}
