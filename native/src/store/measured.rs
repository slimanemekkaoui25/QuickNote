//! What the student did of late, counted from what was recorded: the judge of revision methods
//! comments on it, and never works it out itself.

use std::collections::HashSet;

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};
use serde_json::Value;

use super::{Kept, Store, stamp};

/// Over the last days: answers to questions and how many were right, cards rated and how many
/// were known, on how many days; and how many cards are late now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Measured {
    pub answered: u32,
    pub right: u32,
    pub rated: u32,
    pub known: u32,
    pub days: u32,
    pub late: u32,
    /// Where the student lives.
    pub today: Date,
}

impl Store {
    /// What was done over the last `days` days, the days counted where the student lives.
    pub fn measured(&self, days: i64) -> Kept<Measured> {
        let now = Timestamp::now();
        let since = now - SignedDuration::from_hours(24 * days);
        let find = "SELECT event_type, payload_json, occurred_at FROM learning_events
            WHERE actor = 'learner'
              AND event_type IN ('practice.quiz.answered', 'practice.flashcard.rated')
              AND occurred_at >= ?";
        let mut find = self.database.prepare_cached(find)?;
        let rows = find.query_map([stamp(since)], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
        })?;
        let today = self.here().date();
        let mut measured = Measured { answered: 0, right: 0, rated: 0, known: 0, days: 0, late: 0, today };
        let mut seen = HashSet::new();
        for row in rows {
            let (kind, payload, at) = row?;
            let right =
                serde_json::from_str::<Value>(&payload).ok().is_some_and(|said| said["correct"] == true);
            if kind == "practice.quiz.answered" {
                measured.answered += 1;
                measured.right += u32::from(right);
            } else {
                measured.rated += 1;
                measured.known += u32::from(right);
            }
            seen.extend(self.day(&at));
        }
        measured.days = seen.len() as u32;
        // The cards answered since the last look are moved on first.
        self.writing(|| self.catch_up())?;
        let late = "SELECT COUNT(*) FROM review_cards WHERE due_at < ?";
        let late: i64 = self.database.query_row(late, [stamp(now)], |row| row.get(0))?;
        measured.late = late as u32;
        Ok(measured)
    }
}
