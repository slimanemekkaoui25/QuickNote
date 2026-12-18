//! The person's own database, read and written here rather than through the server. What the server
//! keeps in memory, the documents, it is told of when it changes here.

pub mod backup;
mod chats;
mod citations;
mod discoveries;
mod documents;
mod events;
pub mod filing;
mod home;
pub mod import;
pub mod indexing;
mod keys;
mod learning;
pub(crate) mod loose;
mod made;
mod marathons;
mod markdown;
mod mastery;
mod measured;
mod notions;
mod passages;
mod profile;
pub mod projection;
mod quality;
mod reminders;
mod rereading;
mod reviews;
pub mod scan;
pub mod schema;
mod sessions;
mod settings;
mod shape;
mod supports;
mod upkeep;
pub(crate) use upkeep::disk;
pub use upkeep::{Importing, WAITING};
mod vectors;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, Zoned};
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{Value, json};

use crate::api::Trouble;

pub use chats::{Chat, KEPT, chat_name, history};
pub use documents::Cards;
pub use home::{Day, resisting};
pub(crate) use learning::{content, written as learnt};
pub use made::Made;
pub(crate) use markdown::tidied;
pub use measured::Measured;
pub(crate) use notions::{alphabetical, among, plain, words};
pub use reminders::Nudge;
pub(crate) use reminders::contains as named;
pub use rereading::Again;
pub(crate) use sessions::LONGEST as LONGEST_ANSWER;
pub use vectors::{Course, Filed, Piece};

/// The shape of the tables this version knows. The server brings a folder to it when it starts.
pub use schema::SCHEMA;

/// The code of what the database itself refuses.
const BROKEN: &str = "DATABASE_ERROR";

pub type Kept<T> = Result<T, Trouble>;

pub struct Store {
    database: Connection,
    /// The files of the documents.
    uploads: PathBuf,
    /// Where the person is: a day begins at midnight there.
    zone: TimeZone,
}

impl Store {
    /// Opens the database of this folder, made or brought up to date first.
    pub fn open(profile: &Path) -> Kept<Store> {
        let file = profile.join("data/quicknote.db");
        schema::prepare(&file)?;
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let database = Connection::open_with_flags(&file, flags)?;
        // The server writes in it too: each one waits for the other.
        database.busy_timeout(Duration::from_secs(5))?;
        database.execute_batch("PRAGMA foreign_keys = ON;")?;
        // To look for a word whatever its accents and capitals: SQLite only knows those of English.
        let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
        database.create_scalar_function("plain", 1, flags, |given| {
            Ok(notions::plain(&given.get::<Option<String>>(0)?.unwrap_or_default()))
        })?;
        let schema: i64 =
            database.query_row("SELECT MAX(version) FROM schema_migrations", [], |row| row.get(0))?;
        if schema != SCHEMA {
            return Err(refused(
                "DATABASE_SCHEMA_UNKNOWN",
                "Tes données viennent d'une autre version de QuickNote, que celle-ci ne sait pas lire.",
            ));
        }
        Ok(Store { database, uploads: profile.join("uploads"), zone: TimeZone::system() })
    }

    pub fn within(self, zone: TimeZone) -> Store {
        Store { zone, ..self }
    }

    fn here(&self) -> Zoned {
        Timestamp::now().to_zoned(self.zone.clone())
    }

    /// The day of an instant as it is written in the database.
    fn day(&self, at: &str) -> Option<Date> {
        Some(at.parse::<Timestamp>().ok()?.to_zoned(self.zone.clone()).date())
    }

    /// Does all of `work` or nothing, while the server waits to write. What was written before a
    /// refusal stays.
    fn writing<T>(&self, work: impl FnOnce() -> Kept<T>) -> Kept<T> {
        let all = Transaction::new_unchecked(&self.database, TransactionBehavior::Immediate)?;
        let done = work();
        if !matches!(&done, Err(trouble) if trouble.code == BROKEN) {
            all.commit()?;
        }
        done
    }

    /// A setting as it was saved, or nothing when it never was or cannot be read.
    fn setting(&self, key: &str) -> Kept<Option<Value>> {
        let find = "SELECT value_json FROM settings WHERE key = ?";
        let mut find = self.database.prepare_cached(find)?;
        let text: Option<String> = find.query_row([key], |row| row.get(0)).optional()?;
        Ok(text.and_then(|text| serde_json::from_str(&text).ok()))
    }

    fn set(&self, key: &str, value: &Value) -> Kept<()> {
        let save = "INSERT INTO settings(key, value_json, updated_at) VALUES (?, ?, ?)
            ON CONFLICT(key) DO UPDATE SET
                value_json = excluded.value_json, updated_at = excluded.updated_at";
        self.database.prepare_cached(save)?.execute((key, value.to_string(), now()))?;
        Ok(())
    }
}

/// This instant, as the server writes it.
fn now() -> String {
    stamp(Timestamp::now())
}

fn stamp(at: Timestamp) -> String {
    at.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

/// How many days in a row are among these, up to today or yesterday.
fn streak(days: &HashSet<Date>, today: Date) -> usize {
    let before = |day: Date| day.yesterday().ok();
    let last = if days.contains(&today) { Some(today) } else { before(today) };
    std::iter::successors(last, |day| before(*day)).take_while(|day| days.contains(day)).count()
}

pub(crate) fn refused(code: &str, text: &str) -> Trouble {
    Trouble { code: code.into(), text: text.into() }
}

/// The field if it is there and is yes or no. One that is something else is refused.
fn switch(input: &Value, field: &str) -> Result<Option<bool>, ()> {
    match input.get(field) {
        None => Ok(None),
        Some(Value::Bool(on)) => Ok(Some(*on)),
        Some(_) => Err(()),
    }
}

/// A number as it would be written by hand: `12`, not `12.0`.
pub(crate) fn number(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() < 9e15 { json!(value as i64) } else { json!(value) }
}

impl From<rusqlite::Error> for Trouble {
    fn from(error: rusqlite::Error) -> Trouble {
        refused(BROKEN, &format!("Tes données ne répondent pas : {error}."))
    }
}
