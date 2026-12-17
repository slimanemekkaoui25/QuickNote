//! The backups, as the server made and restored them: one archive holds the database, without the
//! keys of the AI nor what can be made again, and the files of the documents, each with its size
//! and its fingerprint. A backup to restore comes from elsewhere: every part of it is checked, set
//! apart beside the data, and only put in place while nothing has the data open. What it replaces
//! is kept aside.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Kept, Store, now, refused, schema};
use crate::zip::{self, Archive, Source};

const VERSION: &str = "quicknote-backup.v1";
const MOST_ARCHIVE: u64 = 256 * 1024 * 1024;
const MOST_CONTENT: u64 = 512 * 1024 * 1024;
const MOST_DOCUMENTS: usize = 5_000;
const MOST_MANIFEST: u64 = 1024 * 1024;
const PENDING: &str = "pending-restore";
const STATUS: &str = "restore-status.json";
/// What a backup leaves out: the keys stay on this computer, the rest is made again.
const LEFT_OUT: [&str; 4] = ["secrets", "jobs", "rag_chunks", "rag_index_state"];
/// The version of the application the server wrote in its backups.
const APPLICATION: &str = "0.1.0";

/// The folders of the person's data.
struct Folders {
    data: PathBuf,
    database: PathBuf,
    uploads: PathBuf,
}

fn folders(profile: &Path) -> Folders {
    let data = profile.join("data");
    Folders { database: data.join("quicknote.db"), data, uploads: profile.join("uploads") }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn fingerprint(path: &Path) -> Kept<String> {
    let mut file = File::open(path).map_err(failed)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        let read = file.read(&mut buffer).map_err(failed)?;
        if read == 0 {
            return Ok(hex(&hash.finalize()));
        }
        hash.update(&buffer[..read]);
    }
}

fn failed(error: std::io::Error) -> super::Trouble {
    refused("BACKUP_FILE_FAILED", &format!("Le fichier n'a pas pu être écrit ou lu : {error}."))
}

fn table(database: &Connection, name: &str) -> bool {
    let sql = "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?";
    database.query_row(sql, [name], |_| Ok(())).is_ok()
}

/// A database of QuickNote, whole.
fn sound(database: &Connection) -> Kept<()> {
    let damaged = || refused("BACKUP_DATABASE_INVALID", "La base de la sauvegarde est endommagée.");
    let mut check = database.prepare("PRAGMA quick_check;").map_err(|_| damaged())?;
    let said: Vec<String> = check
        .query_map([], |row| row.get(0))
        .map_err(|_| damaged())?
        .collect::<Result<_, _>>()
        .map_err(|_| damaged())?;
    if said.len() != 1 || said[0] != "ok" {
        return Err(damaged());
    }
    if ["schema_migrations", "documents", "settings", "secrets"].iter().any(|name| !table(database, name)) {
        return Err(refused(
            "BACKUP_DATABASE_INCOMPATIBLE",
            "La sauvegarde ne contient pas une base QuickNote compatible.",
        ));
    }
    Ok(())
}

fn open(path: &Path, flags: OpenFlags) -> Kept<Connection> {
    Connection::open_with_flags(path, flags | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .map_err(|_| refused("BACKUP_DATABASE_INVALID", "La base de la sauvegarde est endommagée."))
}

/// Empties what a backup leaves out, then also what it held, with these keys instead.
fn leave_out(path: &Path, keys: Option<&[(String, String, String)]>) -> Kept<()> {
    let database = open(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    sound(&database)?;
    database.execute_batch("BEGIN IMMEDIATE;")?;
    let emptied = (|| -> Kept<()> {
        for name in LEFT_OUT.into_iter().filter(|name| table(&database, name)) {
            database.execute_batch(&format!("DELETE FROM {name};"))?;
        }
        for (key, value, at) in keys.unwrap_or_default() {
            database.execute(
                "INSERT INTO secrets(key, encrypted_value, updated_at) VALUES (?, ?, ?)",
                params![key, value, at],
            )?;
        }
        Ok(())
    })();
    match emptied {
        Ok(()) => database.execute_batch("COMMIT;")?,
        Err(trouble) => {
            let _ = database.execute_batch("ROLLBACK;");
            return Err(trouble);
        }
    }
    if keys.is_none() {
        database.execute_batch("VACUUM;")?;
    }
    Ok(())
}

/// A name of file QuickNote gave, and nothing that leads elsewhere.
fn stored(name: &str) -> bool {
    let bytes = name.as_bytes();
    (1..=180).contains(&bytes.len())
        && bytes[0].is_ascii_alphanumeric()
        && bytes.iter().all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(byte))
        && Path::new(name).file_name().is_some_and(|last| last == name)
}

/// A place in the archive where a backup may put something.
fn allowed(name: &str) -> bool {
    if name.is_empty() || name.contains(['\\', '\0']) || name.starts_with('/') {
        return false;
    }
    let bytes = name.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return false;
    }
    let parts: Vec<&str> = name.split('/').collect();
    if parts.iter().any(|part| *part == "." || *part == "..") {
        return false;
    }
    if ["manifest.json", "data/quicknote.db", "data/", "uploads/"].contains(&name) {
        return true;
    }
    parts.len() == 2 && parts[0] == "uploads" && !parts[1].is_empty()
}

fn writes(path: &Path, value: &Value) -> Kept<()> {
    let half = PathBuf::from(format!(
        "{}.tmp-{}-{}",
        path.display(),
        std::process::id(),
        jiff::Timestamp::now().as_millisecond()
    ));
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(failed)?;
    }
    let text = serde_json::to_string_pretty(value).unwrap_or_default();
    std::fs::write(&half, text).map_err(failed)?;
    std::fs::rename(&half, path).map_err(failed)
}

/// Removes a folder, only inside that one.
fn remove(folder: &Path, within: &Path) -> Kept<()> {
    let inside = folder.parent().is_some_and(|parent| parent.starts_with(within)) && folder != within;
    if !inside {
        return Err(refused(
            "BACKUP_PATH_REFUSED",
            "Refus de supprimer un dossier hors du périmètre QuickNote.",
        ));
    }
    match std::fs::remove_dir_all(folder) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(failed(error)),
        _ => Ok(()),
    }
}

fn random_hex(length: usize) -> String {
    let mut bytes = vec![0; length.div_ceil(2)];
    let _ = getrandom::fill(&mut bytes);
    hex(&bytes)[..length].to_string()
}

/// A document of a manifest.
#[derive(Debug, Clone, PartialEq)]
struct Held {
    name: String,
    size: u64,
    print: String,
}

struct Manifest {
    created: String,
    application: String,
    size: u64,
    print: String,
    documents: Vec<Held>,
}

fn sha(value: &Value) -> Option<String> {
    let said = value.as_str()?.to_lowercase();
    (said.len() == 64 && said.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(said)
}

/// A whole number of bytes, as the server accepts one.
fn bytes(value: &Value) -> Option<u64> {
    let number = value.as_f64()?;
    (number.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(&number)).then_some(number as u64)
}

impl Manifest {
    fn read(value: &Value) -> Kept<Manifest> {
        if value["schemaVersion"] != VERSION {
            return Err(refused(
                "BACKUP_SCHEMA_UNSUPPORTED",
                "Ce fichier n'est pas une sauvegarde QuickNote compatible.",
            ));
        }
        let invalid = || refused("BACKUP_MANIFEST_INVALID", "Le manifeste de sauvegarde est invalide.");
        let database = &value["database"];
        let documents = value["documents"].as_array().cloned().unwrap_or_default();
        let size =
            bytes(&database["size"]).filter(|size| (1..=MOST_CONTENT).contains(size)).ok_or_else(invalid)?;
        let print = sha(&database["sha256"]).ok_or_else(invalid)?;
        if documents.len() > MOST_DOCUMENTS {
            return Err(invalid());
        }
        let mut seen = HashSet::new();
        let mut held = Vec::new();
        for document in &documents {
            let bad = || refused("BACKUP_MANIFEST_INVALID", "Le manifeste contient un document invalide.");
            let name =
                document["storedName"].as_str().filter(|name| stored(name)).ok_or_else(bad)?.to_string();
            let size = bytes(&document["size"]).filter(|size| *size <= MOST_CONTENT).ok_or_else(bad)?;
            let print = document["sha256"].as_str().map(str::to_lowercase).unwrap_or_default();
            let fits =
                print.len() == 64 && print.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
            if !fits || !seen.insert(name.clone()) {
                return Err(bad());
            }
            held.push(Held { name, size, print });
        }
        if size + held.iter().map(|held| held.size).sum::<u64>() > MOST_CONTENT {
            return Err(refused(
                "BACKUP_CONTENT_TOO_LARGE",
                "La sauvegarde décompressée dépasse la limite autorisée.",
            ));
        }
        let text = |field: &str| match &value[field] {
            Value::Null => String::new(),
            Value::String(said) => said.clone(),
            other => other.to_string(),
        };
        Ok(Manifest {
            created: text("createdAt"),
            application: text("appVersion"),
            size,
            print,
            documents: held,
        })
    }

    fn shown(&self) -> Value {
        json!({
            "schemaVersion": VERSION,
            "createdAt": self.created,
            "appVersion": self.application,
            "database": { "size": self.size, "sha256": self.print },
            "documents": self.documents.iter().map(|held| json!({
                "storedName": held.name, "size": held.size, "sha256": held.print,
            })).collect::<Vec<_>>(),
            "secretsIncluded": false,
        })
    }
}

fn fault(fault: zip::Fault) -> super::Trouble {
    refused(fault.code, fault.text)
}

impl Store {
    /// Writes a backup of everything into that file, which is only replaced once the new one is
    /// whole.
    pub fn back_up(&self, to: &Path) -> Kept<Value> {
        let work = std::env::temp_dir().join(format!("quicknote-backup-{}", random_hex(6)));
        std::fs::create_dir_all(&work).map_err(failed)?;
        let half = PathBuf::from(format!("{}.en-cours", to.display()));
        let made = self.archive(&work, &half);
        let _ = std::fs::remove_dir_all(&work);
        match made {
            Ok(manifest) => {
                std::fs::rename(&half, to).map_err(failed)?;
                Ok(manifest)
            }
            Err(trouble) => {
                let _ = std::fs::remove_file(&half);
                Err(trouble)
            }
        }
    }

    fn archive(&self, work: &Path, to: &Path) -> Kept<Value> {
        let snapshot = work.join("quicknote.db");
        let quoted = snapshot.display().to_string().replace('\'', "''");
        self.database.execute_batch(&format!("VACUUM INTO '{quoted}';"))?;
        leave_out(&snapshot, None)?;
        let (names, schema) = {
            let database = open(&snapshot, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            let mut rows = database.prepare("SELECT stored_name FROM documents ORDER BY stored_name")?;
            let names: Vec<Option<String>> =
                rows.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?;
            let schema: Option<i64> =
                database.query_row("SELECT MAX(version) AS version FROM schema_migrations", [], |row| {
                    row.get(0)
                })?;
            (names, schema.unwrap_or(0))
        };
        let mut documents = Vec::new();
        for name in names.into_iter().map(Option::unwrap_or_default) {
            let path = self.uploads.join(&name);
            if !stored(&name) || !path.is_file() {
                return Err(refused(
                    "BACKUP_DOCUMENT_FILE_MISSING",
                    "Un document local est introuvable. Réimporte-le avant la sauvegarde.",
                ));
            }
            let size = std::fs::metadata(&path).map_err(failed)?.len();
            documents.push(Held { print: fingerprint(&path)?, name, size });
        }
        let size = std::fs::metadata(&snapshot).map_err(failed)?.len();
        let manifest = json!({
            "schemaVersion": VERSION,
            "createdAt": now(),
            "appVersion": APPLICATION,
            "databaseSchemaVersion": schema,
            "database": { "size": size, "sha256": fingerprint(&snapshot)? },
            "documents": documents.iter().map(|held| json!({
                "storedName": held.name, "size": held.size, "sha256": held.print,
            })).collect::<Vec<_>>(),
            "secretsIncluded": false,
            "rebuildRequired": ["rag"],
        });
        if size + documents.iter().map(|held| held.size).sum::<u64>() > MOST_CONTENT {
            return Err(refused(
                "BACKUP_CONTENT_TOO_LARGE",
                "La sauvegarde dépasse la limite de contenu autorisée.",
            ));
        }
        let written = serde_json::to_string_pretty(&manifest).unwrap_or_default();
        let paths: Vec<(String, PathBuf)> = documents
            .iter()
            .map(|held| (format!("uploads/{}", held.name), self.uploads.join(&held.name)))
            .collect();
        let mut entries = vec![
            ("manifest.json", Source::Bytes(written.as_bytes())),
            ("data/quicknote.db", Source::File(&snapshot)),
        ];
        entries.extend(paths.iter().map(|(name, path)| (name.as_str(), Source::File(path))));
        let _ = std::fs::remove_file(to);
        zip::write(to, &entries).map_err(failed)?;
        if std::fs::metadata(to).map_err(failed)?.len() > MOST_ARCHIVE {
            return Err(refused("BACKUP_ARCHIVE_TOO_LARGE", "La sauvegarde dépasse la limite de 256 Mo."));
        }
        Ok(manifest)
    }
}

/// Checks a backup from elsewhere and sets it apart beside the data, to be put in place while
/// nothing has the data open.
pub fn stage(profile: &Path, archive: &Path) -> Kept<Value> {
    let folders = folders(profile);
    let length =
        std::fs::metadata(archive).map(|meta| if meta.is_file() { meta.len() } else { 0 }).unwrap_or(0);
    if !(1..=MOST_ARCHIVE).contains(&length) {
        return Err(refused(
            "BACKUP_ARCHIVE_TOO_LARGE",
            "Le fichier de sauvegarde est vide ou trop volumineux.",
        ));
    }
    let read = Archive::open(archive, MOST_DOCUMENTS + 3).map_err(fault)?;
    let mut seen = HashSet::new();
    let mut written = None;
    for entry in &read.entries {
        if !allowed(&entry.name) {
            return Err(refused("ZIP_PATH_INVALID", "Archive path is not allowed."));
        }
        if !seen.insert(entry.name.clone()) {
            return Err(refused("ZIP_DUPLICATE_ENTRY", "Archive contains a duplicate entry."));
        }
        if entry.name == "manifest.json" {
            if entry.size > MOST_MANIFEST {
                return Err(refused("ZIP_ENTRY_TOO_LARGE", "ZIP entry exceeds its allowed size."));
            }
            let mut text = Vec::new();
            read.read(entry).map_err(fault)?.read_to_end(&mut text).map_err(|_| broken())?;
            written = Some(text);
        }
    }
    let written = written.ok_or_else(|| refused("ZIP_MANIFEST_MISSING", "Archive manifest is missing."))?;
    let value: Value = serde_json::from_slice(&written)
        .map_err(|_| refused("BACKUP_MANIFEST_INVALID", "Le manifeste de sauvegarde est illisible."))?;
    let manifest = Manifest::read(&value)?;
    let mut expected: Vec<String> = vec!["manifest.json".into(), "data/quicknote.db".into()];
    expected.extend(manifest.documents.iter().map(|held| format!("uploads/{}", held.name)));
    if read.entries.iter().any(|entry| !entry.directory() && !expected.contains(&entry.name)) {
        return Err(refused("BACKUP_ENTRY_UNEXPECTED", "La sauvegarde contient des fichiers inconnus."));
    }
    if expected.iter().any(|name| !seen.contains(name)) {
        return Err(refused("BACKUP_ENTRY_MISSING", "La sauvegarde est incomplète."));
    }

    std::fs::create_dir_all(&folders.data).map_err(failed)?;
    let next = folders.data.join(format!("pending-restore-next-{}", random_hex(32)));
    std::fs::create_dir_all(next.join("uploads")).map_err(failed)?;
    let staged = (|| -> Kept<()> {
        let mut wanted: HashMap<String, (u64, String, PathBuf)> = HashMap::new();
        wanted.insert(
            "data/quicknote.db".into(),
            (manifest.size, manifest.print.clone(), next.join("quicknote.db")),
        );
        for held in &manifest.documents {
            let target = next.join("uploads").join(&held.name);
            wanted.insert(format!("uploads/{}", held.name), (held.size, held.print.clone(), target));
        }
        for entry in &read.entries {
            let Some((size, print, target)) = wanted.get(&entry.name) else { continue };
            if entry.size != *size {
                return Err(refused(
                    "ZIP_ENTRY_SIZE_MISMATCH",
                    "Archive entry size does not match its manifest.",
                ));
            }
            let mut from = read.read(entry).map_err(fault)?;
            let mut to = File::options().write(true).create_new(true).open(target).map_err(failed)?;
            let (mut hash, mut buffer, mut total) = (Sha256::new(), vec![0; 1 << 16], 0u64);
            loop {
                let got = from.read(&mut buffer).map_err(|_| broken())?;
                if got == 0 {
                    break;
                }
                total += got as u64;
                if total > *size {
                    return Err(refused("ZIP_ENTRY_TOO_LARGE", "Archive entry exceeds its declared size."));
                }
                hash.update(&buffer[..got]);
                to.write_all(&buffer[..got]).map_err(failed)?;
            }
            to.sync_all().map_err(failed)?;
            if total != *size || hex(&hash.finalize()) != *print {
                return Err(refused("ZIP_INTEGRITY_FAILED", "Archive entry integrity check failed."));
            }
        }
        let database = next.join("quicknote.db");
        let mut names = {
            let read = open(&database, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            sound(&read)?;
            let mut rows = read.prepare("SELECT stored_name FROM documents ORDER BY stored_name")?;
            let names: Vec<Option<String>> =
                rows.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?;
            names.into_iter().map(Option::unwrap_or_default).collect::<Vec<_>>()
        };
        let mut listed: Vec<String> = manifest.documents.iter().map(|held| held.name.clone()).collect();
        names.sort();
        listed.sort();
        if names != listed {
            return Err(refused(
                "BACKUP_DOCUMENT_INDEX_MISMATCH",
                "Les documents du manifeste ne correspondent pas à la base.",
            ));
        }
        leave_out(&database, None)?;
        let mut kept = manifest.shown();
        kept["database"] = json!({ "size": std::fs::metadata(&database).map_err(failed)?.len(), "sha256": fingerprint(&database)? });
        writes(&next.join("restore-request.json"), &kept)?;
        let pending = folders.data.join(PENDING);
        if pending.exists() {
            remove(&pending, &folders.data)?;
        }
        std::fs::rename(&next, &pending).map_err(failed)?;
        let _ = std::fs::remove_file(folders.data.join(STATUS));
        Ok(())
    })();
    if let Err(trouble) = staged {
        if next.exists() {
            let _ = remove(&next, &folders.data);
        }
        return Err(trouble);
    }
    Ok(json!({
        "ok": true,
        "staged": true,
        "requiresRestart": true,
        "createdAt": manifest.created,
        "documentCount": manifest.documents.len(),
        "secretsPreserved": true,
    }))
}

fn broken() -> super::Trouble {
    refused("ZIP_ARCHIVE_INVALID", "Ce fichier n'est pas une archive lisible.")
}

fn shift(from: &Path, to: &Path) -> std::io::Result<bool> {
    if !from.exists() {
        return Ok(false);
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::rename(from, to).map(|()| true)
}

/// The keys of this computer, to keep across a restore.
fn keys(database: &Path) -> Kept<Vec<(String, String, String)>> {
    if !database.exists() {
        return Ok(Vec::new());
    }
    let read = open(database, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    if !table(&read, "secrets") {
        return Ok(Vec::new());
    }
    let mut rows = read.prepare("SELECT key, encrypted_value, updated_at FROM secrets ORDER BY key")?;
    let keys =
        rows.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?.collect::<Result<_, _>>()?;
    Ok(keys)
}

/// Puts in place a backup set apart, if there is one. Nothing may have the data open. What it
/// replaces is kept in `data/restore-rollbacks`, and how it went in `data/restore-status.json`.
pub fn apply(profile: &Path) -> Value {
    let folders = folders(profile);
    let pending = folders.data.join(PENDING);
    let marker = pending.join("restore-request.json");
    if !marker.exists() {
        return json!({ "applied": false, "reason": "none" });
    }
    let status = folders.data.join(STATUS);
    let (database, uploads) = (pending.join("quicknote.db"), pending.join("uploads"));
    let instant = now().replace([':', '.'], "-");
    let rollback = folders.data.join("restore-rollbacks").join(&instant);
    let (old_database, old_uploads) = (rollback.join("quicknote.db"), rollback.join("uploads"));
    let mut moved = [false; 4];
    let journals = ["-wal", "-shm"].map(|end| {
        (
            PathBuf::from(format!("{}{end}", folders.database.display())),
            PathBuf::from(format!("{}{end}", old_database.display())),
        )
    });
    let applied = (|| -> Kept<Value> {
        let text = std::fs::read(&marker).map_err(failed)?;
        let value: Value = serde_json::from_slice(&text)
            .map_err(|_| refused("BACKUP_MANIFEST_INVALID", "Le manifeste de sauvegarde est illisible."))?;
        let manifest = Manifest::read(&value)?;
        if !database.exists() || !uploads.exists() {
            return Err(refused("BACKUP_STAGE_INCOMPLETE", "La restauration préparée est incomplète."));
        }
        let changed = |path: &Path, size: u64, print: &str| -> Kept<bool> {
            let length = std::fs::metadata(path).map(|meta| meta.len()).ok();
            Ok(length != Some(size) || fingerprint(path)? != print)
        };
        if changed(&database, manifest.size, &manifest.print)? {
            return Err(refused("BACKUP_STAGE_INTEGRITY_FAILED", "La base préparée a été modifiée."));
        }
        for held in &manifest.documents {
            let path = uploads.join(&held.name);
            if !path.exists() || changed(&path, held.size, &held.print)? {
                return Err(refused("BACKUP_STAGE_INTEGRITY_FAILED", "Un document préparé a été modifié."));
            }
        }
        let (kept, preserved) = match keys(&folders.database) {
            Ok(kept) => (kept, true),
            Err(_) => (Vec::new(), false),
        };
        leave_out(&database, Some(&kept))?;
        std::fs::create_dir_all(&rollback).map_err(failed)?;
        moved[0] = shift(&folders.database, &old_database).map_err(failed)?;
        for (from, to) in &journals {
            shift(from, to).map_err(failed)?;
        }
        moved[1] = shift(&folders.uploads, &old_uploads).map_err(failed)?;
        std::fs::create_dir_all(&folders.data).map_err(failed)?;
        std::fs::rename(&database, &folders.database).map_err(failed)?;
        moved[2] = true;
        if let Some(parent) = folders.uploads.parent() {
            std::fs::create_dir_all(parent).map_err(failed)?;
        }
        std::fs::rename(&uploads, &folders.uploads).map_err(failed)?;
        moved[3] = true;
        remove(&pending, &folders.data)?;
        schema::forget(&folders.database);
        writes(
            &status,
            &json!({
                "schemaVersion": VERSION,
                "applied": true,
                "appliedAt": now(),
                "backupCreatedAt": manifest.created,
                "documentCount": manifest.documents.len(),
                "secretsPreserved": preserved,
                "rollbackDirectory": instant,
            }),
        )?;
        Ok(
            json!({ "applied": true, "documentCount": manifest.documents.len(), "secretsPreserved": preserved }),
        )
    })();
    let trouble = match applied {
        Ok(done) => return done,
        Err(trouble) => trouble,
    };
    let undone = (|| -> std::io::Result<()> {
        if moved[2] && folders.database.exists() {
            std::fs::remove_file(&folders.database)?;
        }
        if moved[0] && old_database.exists() {
            std::fs::rename(&old_database, &folders.database)?;
            // With its journal, which may hold its last changes.
            for (back, aside) in &journals {
                shift(aside, back)?;
            }
        }
        if moved[3] && folders.uploads.exists() {
            std::fs::remove_dir_all(&folders.uploads)?;
        }
        if moved[1] && old_uploads.exists() {
            std::fs::rename(&old_uploads, &folders.uploads)?;
        }
        Ok(())
    })();
    schema::forget(&folders.database);
    if let Err(error) = undone {
        let _ = writes(
            &status,
            &json!({
                "schemaVersion": VERSION, "applied": false, "failedAt": now(),
                "code": "BACKUP_ROLLBACK_FAILED", "message": error.to_string(),
            }),
        );
        return json!({ "applied": false, "reason": "rollback-failed" });
    }
    let _ = writes(
        &status,
        &json!({
            "schemaVersion": VERSION, "applied": false, "failedAt": now(),
            "code": trouble.code, "message": trouble.text,
        }),
    );
    let _ = std::fs::rename(
        &marker,
        format!("{}.failed-{}", marker.display(), jiff::Timestamp::now().as_millisecond()),
    );
    json!({ "applied": false, "reason": "restore-failed", "code": trouble.code })
}

/// How the last restore went.
pub fn status(profile: &Path) -> Value {
    let path = folders(profile).data.join(STATUS);
    let Ok(text) = std::fs::read(&path) else { return json!({ "ok": true, "lastRestore": null }) };
    let Ok(value) = serde_json::from_slice::<Value>(&text) else {
        return json!({ "ok": true, "lastRestore": {
            "applied": false, "appliedAt": null, "failedAt": null, "backupCreatedAt": null,
            "documentCount": 0, "secretsPreserved": true, "code": "BACKUP_STATUS_INVALID",
        } });
    };
    let or_null = |field: &str| {
        if value[field].is_null() || value[field] == "" { Value::Null } else { value[field].clone() }
    };
    json!({ "ok": true, "lastRestore": {
        "applied": value["applied"] == true,
        "appliedAt": or_null("appliedAt"),
        "failedAt": or_null("failedAt"),
        "backupCreatedAt": or_null("backupCreatedAt"),
        "documentCount": value["documentCount"].as_f64().filter(|count| count.is_finite()).map_or(0, |count| count as u64),
        "secretsPreserved": value["secretsPreserved"] != false,
        "code": or_null("code"),
    } })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_places_of_a_backup_are_allowed() {
        for name in ["manifest.json", "data/quicknote.db", "data/", "uploads/", "uploads/doc-1-0a1b2c3d.pdf"]
        {
            assert!(allowed(name), "{name}");
        }
        for name in [
            "../x",
            "uploads/../data/quicknote.db",
            "/etc",
            "C:/x",
            "uploads\\x",
            "uploads/a/b",
            "autre.txt",
            "uploads/",
            "uploads/.",
        ] {
            assert!(!allowed(name) || name == "uploads/", "{name}");
        }
        assert!(stored("doc-1-0a1b2c3d.pdf") && !stored(".cache") && !stored("a/b") && !stored(""));
    }
}
