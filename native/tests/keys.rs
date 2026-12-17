//! The settings of the AI and their keys: a key is sealed with the key of the folder and never shown
//! again, a bad address is refused without anything changed, and a key sealed elsewhere locks the AI.
//! The keys are made up.

mod common;

use common::Profile;
use quicknote_native::store::Store;
use quicknote_native::vault;
use rusqlite::Connection;
use serde_json::json;

/// A folder with a key of its own, as the app makes it at its first opening.
fn sealed_folder(name: &str) -> (Profile, Store, Vec<u8>, Connection) {
    let profile = Profile::seeded(name, 0);
    let master = [17u8; vault::SIZE];
    vault::keep(profile.path(), &vault::seal(&master).unwrap()).unwrap();
    let master = vault::open(profile.path()).expect("the key of the folder");
    let store = Store::open(profile.path()).unwrap();
    let database = Connection::open(profile.path().join("data/quicknote.db")).unwrap();
    (profile, store, master, database)
}

/// Every key kept, opened with the key of the folder.
fn opened(database: &Connection, master: &[u8]) -> Vec<(String, Option<String>)> {
    let mut find = database.prepare("SELECT key, encrypted_value FROM secrets ORDER BY key").unwrap();
    find.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
        .unwrap()
        .map(|row| {
            let (name, sealed) = row.unwrap();
            (name, vault::read(master, &sealed))
        })
        .collect()
}

/// Settings and keys, exactly as the database holds them.
fn kept(database: &Connection) -> Vec<(String, String)> {
    let find =
        "SELECT key, value_json FROM settings UNION ALL SELECT key, encrypted_value FROM secrets ORDER BY 1";
    let mut find = database.prepare(find).unwrap();
    find.query_map([], |row| Ok((row.get(0)?, row.get(1)?))).unwrap().map(Result::unwrap).collect()
}

#[test]
fn a_key_is_sealed_and_never_shown_again() {
    let (_profile, store, master, database) = sealed_folder("keys");
    let body = json!({ "provider": "openai", "openAiApiKey": "  sk-inventee-1 ",
                       "openAiBaseUrl": "HTTPS://API.Example.com:443/v1/" });
    let said = store.save_access(&body, Some(&master)).unwrap();
    assert_eq!(said["provider"], "openai");
    assert_eq!(said["openAiApiKeySet"], true);
    assert!(!said.to_string().contains("sk-inventee"), "{said}");
    assert!(!store.saved_access().unwrap().to_string().contains("sk-inventee"));
    assert_eq!(
        opened(&database, &master),
        [("ai.openAiApiKey".to_string(), Some("sk-inventee-1".to_string()))]
    );
    let sealed: String =
        database.query_row("SELECT encrypted_value FROM secrets", [], |row| row.get(0)).unwrap();
    assert!(!sealed.contains("sk-inventee"), "kept in the open");
    assert!(!store.locked(Some(&master)).unwrap());

    // Saved without a key: the one kept stays.
    store.save_access(&json!({ "provider": "openai" }), Some(&master)).unwrap();
    assert_eq!(opened(&database, &master).len(), 1);
    // Cleared: nothing is left of it.
    store.clear_access().unwrap();
    assert!(opened(&database, &master).is_empty());
    assert_eq!(store.saved_access().unwrap()["openAiApiKeySet"], false);
}

#[test]
fn a_bad_address_is_refused_without_anything_changed() {
    let (_profile, store, master, database) = sealed_folder("keys-refused");
    store
        .save_access(&json!({ "provider": "gemini", "geminiApiKey": "AIza-inventee" }), Some(&master))
        .unwrap();
    let before = kept(&database);
    for body in [
        json!({ "openAiBaseUrl": "http://192.168.1.5/v1" }),
        json!({ "openAiBaseUrl": "http://moi:secret@x.fr/v1" }),
        json!({ "openAiBaseUrl": "ftp://x.fr" }),
        json!({ "nvidiaNimBaseUrl": "pas une adresse" }),
        json!({ "provider": "personne" }),
    ] {
        assert!(store.save_access(&body, Some(&master)).is_err(), "{body} was taken");
        assert_eq!(kept(&database), before, "{body} changed something");
    }
    // Ollama on this computer is no private address to fear.
    let body = json!({ "allowPrivateProviderEndpoints": false, "ollamaBaseUrl": "http://[::1]:11434" });
    store.save_access(&body, Some(&master)).unwrap();
    // A private address, allowed once asked for.
    let body =
        json!({ "allowPrivateProviderEndpoints": true, "openAiBaseUrl": "http://192.168.1.5:8080/v1/" });
    store.save_access(&body, Some(&master)).unwrap();
}

#[test]
fn a_key_sealed_elsewhere_locks_the_ai() {
    let (_profile, store, master, database) = sealed_folder("keys-elsewhere");
    let put = "INSERT INTO secrets(key, encrypted_value, updated_at) VALUES ('ai.geminiApiKey', ?, '')";
    database.execute(put, [vault::write(&master, "AIza-inventee").unwrap()]).unwrap();
    database
        .execute("INSERT OR REPLACE INTO settings(key, value_json, updated_at) VALUES ('ai', '{\"provider\":\"gemini\"}', '')", [])
        .unwrap();
    assert!(!store.locked(Some(&master)).unwrap());
    // One that another key sealed, or that is not sealed at all.
    for other in
        [vault::write(&[7; 32], "AIza-inventee").unwrap(), "v1:nimporte:quoi:la".into(), "texte".into()]
    {
        database.execute("DELETE FROM secrets", []).unwrap();
        let put = "INSERT INTO secrets(key, encrypted_value, updated_at) VALUES ('ai.openAiApiKey', ?, '')";
        database.execute(put, [&other]).unwrap();
        assert!(store.locked(Some(&master)).unwrap(), "{other}");
    }
    // Without the key of the folder, nothing kept opens.
    assert!(store.locked(None).unwrap());
    assert_eq!(store.saved_access().unwrap()["openAiApiKeySet"], true);
}
