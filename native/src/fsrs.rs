//! When a card comes back: FSRS-6 with its usual parameters, worked out to the last digit as the
//! library the server uses does (ts-fsrs), so that a card started there goes on here. Nothing is
//! drawn at random, and the shortest wait is a day.

use jiff::{Timestamp, ToSpan, tz::TimeZone};

const W: [f64; 21] = [
    0.212, 1.2931, 2.3065, 8.2956, 6.4133, 0.8334, 3.0194, 1e-3, 1.8722, 0.1666, 0.796, 1.4835, 0.0614,
    0.2629, 1.6483, 0.6014, 1.8729, 0.5425, 0.0912, 0.0658, 0.1542,
];
/// How likely the answer still is when the card comes back.
const RETENTION: f64 = 0.9;
const LONGEST: f64 = 36500.0;
const SHORTEST: f64 = 1e-3;

/// How well it was known.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Grade {
    Again = 1,
    Hard = 2,
    Good = 3,
}

/// What is remembered of a card once it was reviewed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Card {
    pub due: Timestamp,
    /// In days, until the answer is only as likely as `RETENTION`.
    pub stability: f64,
    /// From 1 to 10.
    pub difficulty: f64,
    pub elapsed_days: i64,
    pub scheduled_days: i64,
    pub reps: u64,
    pub lapses: u64,
    pub last_review: Timestamp,
}

/// The card after one more review, or nothing if what is known of it makes no sense. A review
/// cannot be older than the last one.
pub fn review(card: Option<&Card>, at: Timestamp, grade: Grade) -> Option<Card> {
    let at = card.map_or(at, |card| at.max(card.last_review));
    let elapsed_days = card.map_or(0, |card| days_between(card.last_review, at));
    let after = |grade| match card {
        None => Some(first(grade as i32)),
        Some(card) => again(card, elapsed_days, grade as i32),
    };
    let (forgotten, hard, good) = (after(Grade::Again)?, after(Grade::Hard)?, after(Grade::Good)?);
    // The better it was known, the later it comes back.
    let sooner = interval(forgotten.1).min(interval(hard.1));
    let middle = interval(hard.1).max(sooner + 1);
    let later = interval(good.1).max(middle + 1);
    let ((difficulty, stability), scheduled_days) = match grade {
        Grade::Again => (forgotten, sooner),
        Grade::Hard => (hard, middle),
        Grade::Good => (good, later),
    };
    Some(Card {
        due: at.checked_add((scheduled_days * 24).hours()).ok()?,
        stability,
        difficulty,
        elapsed_days,
        scheduled_days,
        reps: card.map_or(0, |card| card.reps) + 1,
        lapses: card.map_or(0, |card| card.lapses + u64::from(grade == Grade::Again)),
        last_review: at,
    })
}

/// The difficulty and the stability after the first review.
fn first(grade: i32) -> (f64, f64) {
    (first_difficulty(grade).clamp(1.0, 10.0), W[grade as usize - 1].max(0.1))
}

/// The same after any other one.
fn again(card: &Card, elapsed_days: i64, grade: i32) -> Option<(f64, f64)> {
    let (d, s) = (card.difficulty, card.stability);
    if !(d >= 1.0 && s >= SHORTEST) {
        return None;
    }
    let recall = recall(elapsed_days as f64, s);
    let stability = if grade == Grade::Again as i32 {
        let after = W[11] * d.powf(-W[12]) * ((s + 1.0).powf(W[13]) - 1.0) * ((1.0 - recall) * W[14]).exp();
        let after = round(after.clamp(SHORTEST, LONGEST));
        // Forgetting never makes it last longer.
        round(s).max(SHORTEST).min(after)
    } else {
        let penalty = if grade == Grade::Hard as i32 { W[15] } else { 1.0 };
        let gain = W[8].exp() * (11.0 - d) * s.powf(-W[9]) * (((1.0 - recall) * W[10]).exp() - 1.0) * penalty;
        round((s * (1.0 + gain)).clamp(SHORTEST, LONGEST))
    };
    let change = -W[6] * f64::from(grade - 3);
    let next = d + round(change * (10.0 - d) / 9.0);
    let difficulty = round(W[7] * first_difficulty(4) + (1.0 - W[7]) * next);
    Some((difficulty.clamp(1.0, 10.0), stability))
}

fn first_difficulty(grade: i32) -> f64 {
    round(W[4] - (f64::from(grade - 1) * W[5]).exp() + 1.0)
}

/// How fast it is forgotten.
fn factor() -> f64 {
    round((0.9_f64.ln() / -W[20]).exp() - 1.0)
}

/// How likely the answer is after that many days.
fn recall(days: f64, stability: f64) -> f64 {
    round((1.0 + factor() * days / stability).powf(-W[20]))
}

fn interval(stability: f64) -> i64 {
    let modifier = round((RETENTION.powf(1.0 / -W[20]) - 1.0) / factor());
    (stability * modifier + 0.5).floor().clamp(1.0, LONGEST) as i64
}

/// Eight digits after the point, the half upwards.
fn round(value: f64) -> f64 {
    (value * 1e8 + 0.5).floor() / 1e8
}

/// Counted from midnight to midnight, in universal time.
fn days_between(from: Timestamp, to: Timestamp) -> i64 {
    let day = |at: Timestamp| at.to_zoned(TimeZone::UTC).date();
    i64::from((day(to) - day(from)).get_days())
}
