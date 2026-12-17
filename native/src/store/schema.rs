//! The tables of the database, made or brought up to date as the server does it: the same steps, word
//! for word, each recorded with the same name and the same fingerprint.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use rusqlite::{Connection, OptionalExtension};
use sha2::{Digest, Sha256};

use super::{Kept, refused};

/// Each step, as the server has it.
const STEPS: [(i64, &str, &str); 11] = [
    (1, "initial-local-first-schema", include_str!("schema/001-initial-local-first-schema.sql")),
    (2, "interactive-study-sessions", include_str!("schema/002-interactive-study-sessions.sql")),
    (3, "remove-school-sync-integration", include_str!("schema/003-remove-school-sync-integration.sql")),
    (4, "local-vector-rag", include_str!("schema/004-local-vector-rag.sql")),
    (5, "tutor-learning-event-store", include_str!("schema/005-tutor-learning-event-store.sql")),
    (6, "curriculum-knowledge-graph", include_str!("schema/006-curriculum-knowledge-graph.sql")),
    (7, "learner-model-projection", include_str!("schema/007-learner-model-projection.sql")),
    (8, "today-and-marathon-sessions", include_str!("schema/008-today-and-marathon-sessions.sql")),
    (9, "document-summary-pagination", include_str!("schema/009-document-summary-pagination.sql")),
    (10, "manual-ocr-corrections", include_str!("schema/010-manual-ocr-corrections.sql")),
    (11, "review-schedule", include_str!("schema/011-review-schedule.sql")),
];

/// The last step: the shape of the tables this version reads.
pub const SCHEMA: i64 = STEPS[STEPS.len() - 1].0;

/// A step as the server reads it: its file may have come back from Git with other ends of lines.
fn sql(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// What the server records of a step, to refuse one that changed since.
fn fingerprint(version: i64, name: &str, sql: &str) -> String {
    let hash = Sha256::digest(format!("{version}\0{name}\0{sql}").as_bytes());
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The fingerprint of each step, as the server records it.
pub fn fingerprints() -> Vec<(i64, &'static str, String)> {
    STEPS
        .iter()
        .map(|(version, name, text)| (*version, *name, fingerprint(*version, name, &sql(text))))
        .collect()
}

/// The step the tables are at: none in a database just made.
fn version(database: &Connection) -> Kept<i64> {
    let find = "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'schema_migrations'";
    if database.query_row(find, [], |row| row.get::<_, i64>(0))? == 0 {
        return Ok(0);
    }
    Ok(database.query_row("SELECT COALESCE(MAX(version), 0) FROM schema_migrations", [], |row| row.get(0))?)
}

/// The databases prepared since this program started: the server, too, does it once.
static PREPARED: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Default::default);

/// To prepare this database again next time, once another took its place.
pub fn forget(file: &Path) {
    if let Ok(mut prepared) = PREPARED.lock() {
        prepared.remove(file);
    }
}

/// Makes the database of this folder if there is none, and brings its tables up to date, once for
/// as long as this program runs. One that already held something is first copied beside itself, as
/// the server does before a change.
pub fn prepare(file: &Path) -> Kept<()> {
    let existed = file.exists();
    if existed && PREPARED.lock().is_ok_and(|prepared| prepared.contains(file)) {
        return Ok(());
    }
    prepare_now(file, existed)?;
    if let Ok(mut prepared) = PREPARED.lock() {
        prepared.insert(file.to_path_buf());
    }
    Ok(())
}

fn prepare_now(file: &Path, existed: bool) -> Kept<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder).map_err(|error| {
            refused("DATABASE_ERROR", &format!("Le dossier de tes données ne se crée pas : {error}."))
        })?;
    }
    let database = Connection::open(file)?;
    database.busy_timeout(std::time::Duration::from_secs(5))?;
    database.execute_batch("PRAGMA foreign_keys = ON;")?;
    database.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
    database.execute_batch("PRAGMA synchronous = NORMAL;")?;
    if existed && version(&database)? < SCHEMA {
        let millis = jiff::Timestamp::now().as_millisecond();
        let copy = format!("{}.pre-v{SCHEMA}-{millis}-{}.bak", file.display(), std::process::id());
        database.execute("VACUUM INTO ?", [copy])?;
    }
    migrate(&database)
}

/// Every step again, in one go: they only add what is missing, and keep every row.
fn migrate(database: &Connection) -> Kept<()> {
    database.execute_batch("BEGIN IMMEDIATE;")?;
    let done = steps(database);
    let end = if done.is_ok() { "COMMIT;" } else { "ROLLBACK;" };
    let ended = database.execute_batch(end);
    done?;
    Ok(ended?)
}

fn steps(database: &Connection) -> Kept<()> {
    // Spaced as the server writes it: SQLite keeps the text of a table as it was given.
    database.execute_batch(concat!(
        "CREATE TABLE IF NOT EXISTS schema_migrations (\n",
        "      version INTEGER PRIMARY KEY,\n",
        "      name TEXT NOT NULL,\n",
        "      checksum TEXT,\n",
        "      applied_at TEXT NOT NULL\n",
        "    );",
    ))?;
    let mut columns = database.prepare("PRAGMA table_info(schema_migrations)")?;
    let named = columns.query_map([], |row| row.get::<_, String>(1))?.collect::<Result<Vec<_>, _>>()?;
    if !named.iter().any(|name| name == "checksum") {
        database.execute_batch("ALTER TABLE schema_migrations ADD COLUMN checksum TEXT;")?;
    }
    let other = || {
        refused(
            "DATABASE_SCHEMA_UNKNOWN",
            "Tes données viennent d'une autre version de QuickNote, que celle-ci ne sait pas lire.",
        )
    };
    let find = "SELECT name, checksum FROM schema_migrations WHERE version = ?";
    for (version, name, print) in fingerprints() {
        let known: Option<(String, Option<String>)> =
            database.query_row(find, [version], |row| Ok((row.get(0)?, row.get(1)?))).optional()?;
        if let Some((known_name, known_print)) = &known
            && (*known_name != name || known_print.as_ref().is_some_and(|known| *known != print))
        {
            return Err(other());
        }
        database.execute_batch(&sql(STEPS[version as usize - 1].2))?;
        if known.is_some() {
            database
                .execute("UPDATE schema_migrations SET checksum = ? WHERE version = ?", (&print, version))?;
        } else {
            let record = "INSERT INTO schema_migrations(version, name, checksum, applied_at)
                VALUES (?, ?, ?, datetime('now'))";
            database.execute(record, (version, name, &print))?;
        }
    }
    if version(database)? > SCHEMA {
        return Err(other());
    }
    Ok(())
}
