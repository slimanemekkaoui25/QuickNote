//! The backups: one made here is restored here with its documents and files, the keys of the folder
//! kept, and archives made to deceive are refused, leaving nothing behind.

mod common;

use std::io::Read;
use std::path::{Path, PathBuf};

use common::{Profile, rows};
use quicknote_native::store::{Store, backup};
use quicknote_native::zip::{self, Archive, Source};
use rusqlite::Connection;
use serde_json::{Value, json};

fn secret(profile: &Profile, key: &str) {
    let database = Connection::open(profile.path().join("data/quicknote.db")).unwrap();
    let sql =
        "INSERT OR REPLACE INTO secrets(key, encrypted_value, updated_at) VALUES (?, 'v1:a:b:c', 'hier')";
    database.execute(sql, [key]).unwrap();
}

/// The documents and their files, as a backup must bring them back.
fn library(profile: &Profile) -> Value {
    let documents: Vec<Value> = rows(profile, "documents", "id")
        .into_iter()
        .map(|row| json!([row["id"], row["name"], row["stored_name"], row["payload_json"]]))
        .collect();
    let mut files: Vec<(String, Vec<u8>)> = std::fs::read_dir(profile.path().join("uploads"))
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_type().unwrap().is_file())
        .map(|entry| (entry.file_name().to_string_lossy().into_owned(), std::fs::read(entry.path()).unwrap()))
        .collect();
    files.sort();
    let files: Vec<Value> = files
        .into_iter()
        .map(|(name, bytes)| json!([name, bytes.len(), bytes.iter().map(|b| u64::from(*b)).sum::<u64>()]))
        .collect();
    json!({ "documents": documents, "files": files })
}

fn secrets(profile: &Profile) -> Vec<Value> {
    rows(profile, "secrets", "key")
}

/// The parts of a backup, to make others of it.
struct Parts {
    manifest: Value,
    files: Vec<(String, Vec<u8>)>,
}

fn parts(archive: &Path) -> Parts {
    let read = Archive::open(archive, 100).unwrap();
    let mut files = Vec::new();
    let mut manifest = Value::Null;
    for entry in &read.entries {
        let mut bytes = Vec::new();
        read.read(entry).unwrap().read_to_end(&mut bytes).unwrap();
        if entry.name == "manifest.json" {
            manifest = serde_json::from_slice(&bytes).unwrap();
        } else {
            files.push((entry.name.clone(), bytes));
        }
    }
    Parts { manifest, files }
}

fn made(folder: &Path, name: &str, manifest: Option<&Value>, files: &[(String, Vec<u8>)]) -> PathBuf {
    let path = folder.join(name);
    let _ = std::fs::remove_file(&path);
    let text = manifest.map(|manifest| serde_json::to_string_pretty(manifest).unwrap());
    let mut entries: Vec<(&str, Source<'_>)> = Vec::new();
    if let Some(text) = &text {
        entries.push(("manifest.json", Source::Bytes(text.as_bytes())));
    }
    entries.extend(files.iter().map(|(name, bytes)| (name.as_str(), Source::Bytes(bytes))));
    zip::write(&path, &entries).unwrap();
    path
}

/// What is left in the data folder of a restore that did not go through.
fn staging(profile: &Profile) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(profile.path().join("data"))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("pending-restore"))
        .collect();
    found.sort();
    found
}

#[test]
fn a_backup_made_here_is_restored_here() {
    let from = Profile::seeded("backup-from", 0);
    secret(&from, "ai.geminiApiKey");
    let archive = from.path().join("ici.quicknote");
    let manifest = Store::open(from.path()).unwrap().back_up(&archive).unwrap();
    assert!(!PathBuf::from(format!("{}.en-cours", archive.display())).exists());
    // The keys stay in the folder they were sealed for.
    assert_eq!(manifest["secretsIncluded"], false);
    let names: Vec<String> = parts(&archive).files.into_iter().map(|(name, _)| name).collect();
    // The database and the file of each document, nothing else.
    let uploads = names.iter().filter(|name| name.starts_with("uploads/")).count();
    assert_eq!(uploads, manifest["documents"].as_array().unwrap().len());
    assert_eq!(names.len(), uploads + 1, "{names:?}");
    assert!(names.contains(&"data/quicknote.db".to_string()), "{names:?}");

    let to = Profile::seeded("backup-to", 2);
    secret(&to, "ai.openaiApiKey");
    let kept = secrets(&to);
    let staged = backup::stage(to.path(), &archive).unwrap();
    assert_eq!(staged["documentCount"], manifest["documents"].as_array().unwrap().len());
    // Put in place at the next opening, the one before kept aside.
    let applied = backup::apply(to.path());
    assert_eq!(applied["applied"], true, "{applied}");
    assert_eq!(staging(&to), Vec::<String>::new());
    assert_eq!(library(&to), library(&from));
    assert_eq!(secrets(&to), kept);
    assert!(to.path().join("data/restore-rollbacks").read_dir().unwrap().next().is_some());
    assert_eq!(backup::status(to.path())["lastRestore"]["applied"], true);
    let documents = Store::open(to.path()).unwrap().documents().unwrap();
    assert_eq!(documents.len(), rows(&from, "documents", "id").len());
    assert_eq!(backup::apply(to.path()), json!({ "applied": false, "reason": "none" }));
}

#[test]
fn a_deceiving_archive_is_refused() {
    let from = Profile::seeded("backup-model", 0);
    let good = from.path().join("bonne.quicknote");
    Store::open(from.path()).unwrap().back_up(&good).unwrap();
    let Parts { manifest, files } = parts(&good);
    let folder = from.path().to_path_buf();
    let upload = files.iter().position(|(name, _)| name.starts_with("uploads/")).unwrap();

    let mut cases: Vec<(&str, PathBuf)> = Vec::new();
    let mut more = files.clone();
    more.push(("uploads/sous/dossier.pdf".into(), b"non".to_vec()));
    cases.push(("ZIP_PATH_INVALID", made(&folder, "dossier.zip", Some(&manifest), &more)));
    let mut more = files.clone();
    more.push(("uploads/doc-9-00000000.pdf".into(), b"en trop".to_vec()));
    cases.push(("BACKUP_ENTRY_UNEXPECTED", made(&folder, "trop.zip", Some(&manifest), &more)));
    let mut fewer = files.clone();
    fewer.remove(upload);
    cases.push(("BACKUP_ENTRY_MISSING", made(&folder, "manque.zip", Some(&manifest), &fewer)));
    let mut changed = files.clone();
    let last = changed[upload].1.len() - 1;
    changed[upload].1[last] ^= 1;
    cases.push(("ZIP_INTEGRITY_FAILED", made(&folder, "change.zip", Some(&manifest), &changed)));
    let mut other = manifest.clone();
    other["schemaVersion"] = json!("quicknote-backup.v0");
    cases.push(("BACKUP_SCHEMA_UNSUPPORTED", made(&folder, "version.zip", Some(&other), &files)));
    cases.push(("ZIP_MANIFEST_MISSING", made(&folder, "sans.zip", None, &files)));
    let mut longer = manifest.clone();
    longer["documents"][0]["size"] = json!(longer["documents"][0]["size"].as_u64().unwrap() + 1);
    cases.push(("ZIP_ENTRY_SIZE_MISMATCH", made(&folder, "taille.zip", Some(&longer), &files)));
    let mut fewer_listed = manifest.clone();
    let dropped = fewer_listed["documents"].as_array_mut().unwrap().remove(0);
    let gone = format!("uploads/{}", dropped["storedName"].as_str().unwrap());
    let without: Vec<_> = files.iter().filter(|(name, _)| *name != gone).cloned().collect();
    cases.push(("BACKUP_DOCUMENT_INDEX_MISMATCH", made(&folder, "index.zip", Some(&fewer_listed), &without)));
    let mut wrong = manifest.clone();
    wrong["documents"][0]["storedName"] = json!("../x");
    cases.push(("BACKUP_MANIFEST_INVALID", made(&folder, "nom.zip", Some(&wrong), &files)));

    let here = Profile::seeded("backup-refuse", 0);
    let before = library(&here);
    for (code, archive) in &cases {
        let refused = backup::stage(here.path(), archive).unwrap_err();
        assert_eq!(refused.code, *code, "{archive:?}");
        assert!(!refused.text.is_empty(), "{code}");
        assert_eq!(staging(&here), Vec::<String>::new(), "{code}");
    }
    // A way out of the folder.
    let mut out = files.clone();
    out.push(("../ailleurs.txt".into(), b"non".to_vec()));
    let out = made(&folder, "remonte.zip", Some(&manifest), &out);
    assert_eq!(backup::stage(here.path(), &out).unwrap_err().code, "ZIP_PATH_INVALID");
    assert_eq!(staging(&here), Vec::<String>::new());
    std::fs::write(folder.join("rien.zip"), b"PK pas une archive").unwrap();
    assert_eq!(backup::stage(here.path(), &folder.join("rien.zip")).unwrap_err().code, "ZIP_ARCHIVE_INVALID");
    std::fs::write(folder.join("vide.zip"), b"").unwrap();
    assert_eq!(
        backup::stage(here.path(), &folder.join("vide.zip")).unwrap_err().code,
        "BACKUP_ARCHIVE_TOO_LARGE"
    );
    assert_eq!(backup::apply(here.path()), json!({ "applied": false, "reason": "none" }));
    assert_eq!(library(&here), before);
}
