//! How the files of this computer are doing, and the cleaning the person can ask for, as the server
//! did them: files no document names any more are put aside for 30 days, then thrown away, and the
//! works the server finished a month ago are forgotten.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use jiff::{Timestamp, ToSpan};
use rusqlite::params;
use serde_json::{Value, json};

use super::{Kept, Store, now, refused, stamp};

const VERSION: &str = "local-data-health.v1";
const KEPT_DAYS: i64 = 30;
const LOW_DISK: u64 = 100 * 1024 * 1024;
const LAST: &str = "local-data-maintenance.v1";

/// The files being imported here: each is in the folder before its document is in the database.
static IMPORTING: AtomicUsize = AtomicUsize::new(0);

/// The folder of the profile where a file being brought in is kept until it is in the library.
pub const WAITING: &str = "imports-en-cours";

/// Held while a file is imported here: no cleaning takes its file meanwhile.
pub struct Importing(());

impl Importing {
    pub fn begin() -> Importing {
        IMPORTING.fetch_add(1, Ordering::SeqCst);
        Importing(())
    }

    /// How many files are being imported here.
    pub fn count() -> usize {
        IMPORTING.load(Ordering::SeqCst)
    }
}

impl Drop for Importing {
    fn drop(&mut self) {
        IMPORTING.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A file QuickNote named itself: `doc-<instant>-<8 hexadecimals>.<extension>`.
fn ours(name: &str) -> bool {
    let Some(rest) = name.get(..4).filter(|start| start.eq_ignore_ascii_case("doc-")).map(|_| &name[4..])
    else {
        return false;
    };
    let Some((instant, rest)) = rest.split_once('-') else { return false };
    let Some((hex, extension)) = rest.split_once('.') else { return false };
    !instant.is_empty()
        && instant.bytes().all(|byte| byte.is_ascii_digit())
        && hex.len() == 8
        && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
        && (1..=12).contains(&extension.len())
        && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

/// A batch of files put aside: `<instant of 13 figures>-<8 hexadecimals>`.
fn batch(name: &str) -> Option<i64> {
    let (instant, hex) = name.split_once('-')?;
    let fits = instant.len() == 13
        && instant.bytes().all(|byte| byte.is_ascii_digit())
        && hex.len() == 8
        && hex.bytes().all(|byte| byte.is_ascii_hexdigit());
    fits.then(|| instant.parse().ok()).flatten()
}

/// The size of a file itself, not of what a link leads to.
fn size(path: &Path) -> u64 {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => meta.len(),
        _ => 0,
    }
}

fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(['\0', '/', '\\'])
        && Path::new(name).file_name().is_some_and(|last| last == name)
}

/// The files of a folder that are files themselves, in the order the system gives them.
fn entries(folder: &Path) -> Option<Vec<(String, PathBuf, bool)>> {
    let read = std::fs::read_dir(folder).ok()?;
    Some(
        read.flatten()
            .map(|entry| {
                let kind = entry.file_type().ok();
                let file = kind.is_some_and(|kind| kind.is_file() && !kind.is_symlink());
                (entry.file_name().to_string_lossy().into_owned(), entry.path(), file)
            })
            .collect(),
    )
}

struct Uploads {
    available: bool,
    documents: usize,
    referenced: usize,
    invalid: usize,
    missing: usize,
    cleanup: Vec<PathBuf>,
    cleanup_bytes: u64,
    unmanaged: usize,
    bytes: u64,
}

struct Aside {
    total: usize,
    bytes: u64,
    expired: Vec<PathBuf>,
    expired_bytes: u64,
    folders: BTreeSet<PathBuf>,
}

/// What the disk holding the files still has, as the system says it.
#[cfg(windows)]
pub(crate) fn disk(path: &Path) -> Option<(u64, u64)> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let (mut free, mut total) = (0u64, 0u64);
    // SAFETY: the name ends with a zero, and both numbers live until the call returns.
    let done = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) };
    (done != 0).then_some((free, total))
}

#[cfg(not(windows))]
pub(crate) fn disk(_: &Path) -> Option<(u64, u64)> {
    None
}

impl Store {
    fn database_file(&self) -> PathBuf {
        PathBuf::from(self.database.path().unwrap_or_default())
    }

    /// Where the files no document names are put aside.
    fn aside_folder(&self) -> PathBuf {
        self.database_file().parent().map(|data| data.join("orphan-quarantine")).unwrap_or_default()
    }

    fn uploads(&self) -> Kept<Uploads> {
        let mut rows = self.database.prepare("SELECT stored_name FROM documents ORDER BY created_at ASC")?;
        let names: Vec<Option<String>> = rows.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?;
        let mut found = Uploads {
            available: false,
            documents: names.len(),
            referenced: 0,
            invalid: 0,
            missing: 0,
            cleanup: Vec::new(),
            cleanup_bytes: 0,
            unmanaged: 0,
            bytes: 0,
        };
        let mut named = HashSet::new();
        for name in names.into_iter().map(Option::unwrap_or_default) {
            if !safe_name(&name) {
                found.invalid += 1;
                continue;
            }
            if size(&self.uploads.join(&name)) < 1 {
                found.missing += 1;
            }
            named.insert(name);
        }
        let folder = std::fs::symlink_metadata(&self.uploads);
        found.available = folder.is_ok_and(|meta| meta.is_dir());
        if !found.available {
            return Ok(found);
        }
        for (name, path, file) in entries(&self.uploads).unwrap_or_default() {
            if !file {
                found.unmanaged += 1;
                continue;
            }
            let bytes = size(&path);
            found.bytes += bytes;
            if named.contains(&name) {
                found.referenced += 1;
            } else if name == "documents.json"
                || name.starts_with("documents.json.pre-sqlite-")
                || !ours(&name)
            {
                found.unmanaged += 1;
            } else {
                found.cleanup.push(path);
                found.cleanup_bytes += bytes;
            }
        }
        Ok(found)
    }

    fn put_aside(&self, at: Timestamp) -> Aside {
        let folder = self.aside_folder();
        let cutoff = at.as_millisecond() - KEPT_DAYS * 24 * 60 * 60 * 1000;
        let mut found =
            Aside { total: 0, bytes: 0, expired: Vec::new(), expired_bytes: 0, folders: BTreeSet::new() };
        for (name, path, _) in entries(&folder).unwrap_or_default() {
            let kind = std::fs::symlink_metadata(&path);
            let Some(made) = batch(&name).filter(|_| kind.is_ok_and(|kind| kind.is_dir())) else { continue };
            for (name, file, plain) in entries(&path).unwrap_or_default() {
                if !plain || !ours(&name) {
                    continue;
                }
                let bytes = size(&file);
                found.total += 1;
                found.bytes += bytes;
                if made < cutoff {
                    found.expired.push(file);
                    found.expired_bytes += bytes;
                    found.folders.insert(path.clone());
                }
            }
        }
        found
    }

    fn sound(&self) -> Value {
        let checked = || -> Kept<(bool, usize)> {
            let mut check = self.database.prepare("PRAGMA quick_check;")?;
            let said: Vec<String> = check.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?;
            let mut keys = self.database.prepare("PRAGMA foreign_key_check;")?;
            let broken = keys.query_map([], |_| Ok(()))?.count();
            Ok((said.len() == 1 && said[0] == "ok", broken))
        };
        match checked() {
            Ok((quick, broken)) => {
                json!({ "ok": quick && broken == 0, "quickCheck": quick, "foreignKeyViolations": broken })
            }
            Err(_) => json!({
                "ok": false, "quickCheck": false, "foreignKeyViolations": null,
                "errorCode": "DATABASE_CHECK_FAILED",
            }),
        }
    }

    fn works(&self, at: Timestamp) -> Kept<Value> {
        let cutoff = stamp(at - (KEPT_DAYS * 24).hours());
        let count = |status: &str| -> Kept<i64> {
            let sql = "SELECT COUNT(*) FROM jobs WHERE status = ?";
            Ok(self.database.query_row(sql, [status], |row| row.get(0))?)
        };
        let expired: i64 = self.database.query_row(
            "SELECT COUNT(*) FROM jobs WHERE status IN ('succeeded', 'failed', 'cancelled')
               AND completed_at IS NOT NULL AND completed_at < ?",
            [&cutoff],
            |row| row.get(0),
        )?;
        Ok(json!({
            "active": count("pending")? + count("running")?,
            "failed": count("failed")?,
            "expiredTerminal": expired,
            "retentionDays": KEPT_DAYS,
        }))
    }

    fn disk(&self) -> Value {
        let target = if self.uploads.exists() { self.uploads.clone() } else { self.uploads.join("..") };
        match disk(&target) {
            Some((free, total)) => json!({
                "ok": free >= LOW_DISK, "freeBytes": free, "totalBytes": total, "lowSpace": free < LOW_DISK,
            }),
            None => json!({
                "ok": false, "freeBytes": null, "totalBytes": null, "lowSpace": null,
                "errorCode": "DISK_CHECK_FAILED",
            }),
        }
    }

    /// How the files of this computer are doing.
    pub fn health(&self) -> Kept<Value> {
        let at = Timestamp::now();
        let database = self.sound();
        let uploads = self.uploads()?;
        let aside = self.put_aside(at);
        let jobs = self.works(at)?;
        let disk = self.disk();
        let file = self.database_file();
        let (base, journal) = (size(&file), size(&PathBuf::from(format!("{}-wal", file.display()))));
        let critical = database["ok"] != true || uploads.missing > 0 || uploads.invalid > 0;
        let repairable =
            !uploads.cleanup.is_empty() || !aside.expired.is_empty() || jobs["expiredTerminal"] != 0;
        let attention = repairable || uploads.unmanaged > 0 || disk["lowSpace"] == true;
        let last: Option<String> = self
            .database
            .query_row("SELECT value_json FROM app_state WHERE key = ?", [LAST], |row| row.get(0))
            .ok();
        let last = last.and_then(|last| serde_json::from_str::<Value>(&last).ok()).unwrap_or(Value::Null);
        let mut database = database;
        database["sizeBytes"] = json!(base);
        database["walBytes"] = json!(journal);
        Ok(json!({
            "ok": !critical,
            "schemaVersion": VERSION,
            "status": if critical { "degraded" } else if attention { "attention" } else { "healthy" },
            "generatedAt": stamp(at),
            "repairable": repairable,
            "database": database,
            "documents": {
                "total": uploads.documents, "missing": uploads.missing, "invalidStoredNames": uploads.invalid,
            },
            "files": {
                "uploadsAvailable": uploads.available,
                "referenced": uploads.referenced,
                "cleanupCandidates": uploads.cleanup.len(),
                "quarantineCandidates": uploads.cleanup.len(),
                "quarantineCandidateBytes": uploads.cleanup_bytes,
                "quarantined": aside.total,
                "expiredQuarantine": aside.expired.len(),
                "reclaimableBytes": aside.expired_bytes,
                "unmanaged": uploads.unmanaged,
            },
            "jobs": jobs,
            "storage": {
                "databaseBytes": base,
                "walBytes": journal,
                "uploadsBytes": uploads.bytes,
                "quarantineBytes": aside.bytes,
                "totalBytes": base + journal + uploads.bytes + aside.bytes,
            },
            "disk": disk,
            "lastMaintenance": last,
        }))
    }

    /// Puts aside the files no document names, throws away those put aside a month ago, forgets
    /// the works finished a month ago and tidies the database.
    pub fn clean(&self, input: &Value) -> Kept<Value> {
        if input["confirmed"] != true {
            return Err(refused(
                "DATA_MAINTENANCE_CONFIRMATION_REQUIRED",
                "Confirme la maintenance locale avant de continuer.",
            ));
        }
        if self.health()?["database"]["ok"] != true {
            return Err(refused(
                "DATA_MAINTENANCE_DATABASE_UNSAFE",
                "La base locale semble endommagée. Restaure une sauvegarde avant toute maintenance.",
            ));
        }
        // A file being imported is in the folder before its document is in the database: it is not
        // forgotten for all that.
        let sql =
            "SELECT COUNT(*) FROM jobs WHERE category = 'documents' AND status IN ('pending', 'running')";
        let busy: i64 = self.database.query_row(sql, [], |row| row.get(0))?;
        if busy > 0 || IMPORTING.load(Ordering::SeqCst) > 0 {
            return Err(refused(
                "DATA_MAINTENANCE_BUSY",
                "Un document est en cours d'import ou de lecture. Relance le nettoyage quand il sera terminé.",
            ));
        }
        let uploads = self.uploads()?;
        let aside = self.put_aside(Timestamp::now());
        let mut errors: Vec<&str> = Vec::new();
        let (mut moved, mut purged, mut reclaimed) = (0, 0, 0u64);
        let folder = self.aside_folder();
        let mut put = None;
        if !uploads.cleanup.is_empty() {
            let mut hex = [0u8; 4];
            getrandom::fill(&mut hex).map_err(|_| unavailable())?;
            let name: String = hex.iter().map(|byte| format!("{byte:02x}")).collect();
            let here = folder.join(format!("{}-{name}", Timestamp::now().as_millisecond()));
            std::fs::create_dir_all(&folder)
                .and_then(|()| std::fs::create_dir(&here))
                .map_err(|_| unavailable())?;
            put = Some(here);
        }
        for file in &uploads.cleanup {
            let name = file.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
            let plain = std::fs::symlink_metadata(file).is_ok_and(|meta| meta.is_file());
            let moving = match &put {
                Some(here) if file.parent() == Some(&self.uploads) && ours(&name) && plain => {
                    std::fs::rename(file, here.join(&name)).is_ok()
                }
                _ => false,
            };
            match moving {
                true => moved += 1,
                false => errors.push("ORPHAN_QUARANTINE_FAILED"),
            }
        }
        if let Some(here) = &put
            && moved == 0
        {
            let _ = std::fs::remove_dir(here);
        }
        for file in &aside.expired {
            let name = file.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
            let meta = std::fs::symlink_metadata(file);
            let inside = file.parent().and_then(Path::parent) == Some(folder.as_path());
            let bytes = meta.as_ref().map_or(0, |meta| meta.len());
            match inside
                && ours(&name)
                && meta.is_ok_and(|meta| meta.is_file())
                && std::fs::remove_file(file).is_ok()
            {
                true => (purged, reclaimed) = (purged + 1, reclaimed + bytes),
                false => errors.push("QUARANTINE_PURGE_FAILED"),
            }
        }
        for emptied in &aside.folders {
            if emptied.parent() == Some(folder.as_path())
                && std::fs::read_dir(emptied).is_ok_and(|mut left| left.next().is_none())
            {
                let _ = std::fs::remove_dir(emptied);
            }
        }
        let cutoff = stamp(Timestamp::now() - (KEPT_DAYS * 24).hours());
        let tidied = || -> Kept<usize> {
            let gone = self.database.execute(
                "DELETE FROM jobs WHERE status IN ('succeeded', 'failed', 'cancelled')
                   AND completed_at IS NOT NULL AND completed_at < ?",
                [&cutoff],
            )?;
            self.database.execute_batch("PRAGMA optimize;")?;
            Ok(gone)
        };
        let (jobs, optimized) = match tidied() {
            Ok(gone) => (gone, true),
            Err(_) => {
                errors.push("DATABASE_OPTIMIZE_FAILED");
                (0, false)
            }
        };
        let checkpoint = self.database.query_row("PRAGMA wal_checkpoint(PASSIVE);", [], |row| {
            Ok(json!({
                "busy": row.get::<_, i64>(0)?, "logFrames": row.get::<_, i64>(1)?,
                "checkpointedFrames": row.get::<_, i64>(2)?,
            }))
        });
        let checkpoint = checkpoint.unwrap_or_else(|_| {
            errors.push("DATABASE_CHECKPOINT_FAILED");
            json!({ "busy": null, "logFrames": null, "checkpointedFrames": null })
        });
        let done = now();
        let actions = json!({
            "orphanFilesQuarantined": moved,
            "quarantineFilesPurged": purged,
            "bytesReclaimed": reclaimed,
            "jobsPurged": jobs,
            "databaseOptimized": optimized,
            "checkpoint": checkpoint,
        });
        let mut seen = HashSet::new();
        errors.retain(|error| seen.insert(*error));
        let state =
            json!({ "completedAt": done, "ok": errors.is_empty(), "actions": actions, "errors": errors });
        let written = self.database.execute(
            "INSERT INTO app_state(key, value_json, updated_at) VALUES (?, ?, ?)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
            params![LAST, state.to_string(), done],
        );
        if written.is_err() && seen.insert("MAINTENANCE_STATE_WRITE_FAILED") {
            errors.push("MAINTENANCE_STATE_WRITE_FAILED");
        }
        Ok(json!({
            "ok": errors.is_empty(),
            "partial": !errors.is_empty(),
            "schemaVersion": VERSION,
            "actions": actions,
            "errors": errors,
            "health": self.health()?,
        }))
    }
}

fn unavailable() -> super::Trouble {
    refused("DATA_QUARANTINE_UNAVAILABLE", "La zone de récupération locale n'est pas disponible.")
}

/// What « Tout effacer » empties, in the order the server did: the documents and all that was
/// drawn from them, what is known of the student, the chats, then the settings and the keys.
const FORGOTTEN: [&str; 19] = [
    "documents",
    "document_folders",
    "rag_chunks",
    "rag_index_state",
    "curriculum_assertions",
    "curriculum_node_sources",
    "curriculum_projection_state",
    "curriculum_nodes",
    "learner_projection_errors",
    "learner_misconceptions",
    "learner_model_targets",
    "learner_projection_state",
    "review_cards",
    "review_schedule_state",
    "learning_events",
    "marathon_sessions",
    "messages",
    "conversations",
    "settings",
];

const FORGOTTEN_SETTINGS: [&str; 7] =
    ["student-profile", "ui", "ocr", "review-reminders", "review-reminder-state", "ai", "secret-recovery"];

const FORGOTTEN_KEYS: [&str; 4] =
    ["ai.geminiApiKey", "ai.openAiApiKey", "ai.openCodeApiKey", "ai.nvidiaNimApiKey"];

impl Store {
    /// Forgets everything the person put in or that was learnt of them, and their files. Only while
    /// nothing else has the data open: the server keeps some of it in mind.
    pub fn forget_everything(&self) -> Kept<()> {
        let mut rows = self.database.prepare("SELECT stored_name FROM documents")?;
        let names: Vec<Option<String>> = rows.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?;
        drop(rows);
        self.database.execute_batch("BEGIN IMMEDIATE;")?;
        let emptied = (|| -> Kept<()> {
            for table in FORGOTTEN.iter().filter(|table| **table != "settings") {
                self.database.execute_batch(&format!("DELETE FROM {table};"))?;
            }
            for key in FORGOTTEN_SETTINGS {
                self.database.execute("DELETE FROM settings WHERE key = ?", [key])?;
            }
            for key in FORGOTTEN_KEYS {
                self.database.execute("DELETE FROM secrets WHERE key = ?", [key])?;
            }
            Ok(())
        })();
        match emptied {
            Ok(()) => self.database.execute_batch("COMMIT;")?,
            Err(trouble) => {
                let _ = self.database.execute_batch("ROLLBACK;");
                return Err(trouble);
            }
        }
        for name in names.into_iter().flatten().filter(|name| safe_name(name)) {
            let _ = std::fs::remove_file(self.uploads.join(name));
        }
        // Nor a file kept aside to be brought in at the next opening.
        let _ = std::fs::remove_dir_all(self.uploads.with_file_name(WAITING));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_files_quicknote_named_are_its_own() {
        assert!(ours("doc-1765790000000-0a1b2c3d.pdf"));
        assert!(ours("DOC-1-ABCDEF12.JPEG"));
        for name in
            ["doc-1-0a1b2c3.pdf", "doc--0a1b2c3d.pdf", "doc-1-0a1b2c3d.", "doc-1-0a1b2c3d.p_f", "notes.pdf"]
        {
            assert!(!ours(name), "{name}");
        }
        assert_eq!(batch("1765790000000-0a1b2c3d"), Some(1_765_790_000_000));
        assert_eq!(batch("176579000000-0a1b2c3d"), None);
    }
}
