//! The dates of the reviews, against those of ts-fsrs 5.4.2 (no fuzz, no short-term steps), the
//! library of the first versions. `fsrs-reference.jsonl` holds 120 made-up series of 14 reviews, one
//! per line, each review as [instant, grade, due, stability, difficulty, elapsed days, scheduled
//! days, reps, lapses, last review], the instants in milliseconds.

use jiff::Timestamp;
use quicknote_native::fsrs::{Card, Grade, review};
use serde_json::Value;

#[test]
fn cards_come_back_when_the_library_says() {
    let reference = include_str!("fsrs-reference.jsonl");
    let mut reviews = 0;
    for (series, line) in reference.lines().enumerate() {
        let steps: Vec<Vec<Value>> = serde_json::from_str(line).unwrap();
        let mut card: Option<Card> = None;
        for (at, step) in steps.iter().enumerate() {
            let moment = |value: &Value| Timestamp::from_millisecond(value.as_i64().unwrap()).unwrap();
            let whole = |value: &Value| value.as_i64().unwrap();
            let grade = [Grade::Again, Grade::Hard, Grade::Good][whole(&step[1]) as usize - 1];
            let ours = review(card.as_ref(), moment(&step[0]), grade).unwrap();
            let expected = Card {
                due: moment(&step[2]),
                stability: step[3].as_f64().unwrap(),
                difficulty: step[4].as_f64().unwrap(),
                elapsed_days: whole(&step[5]),
                scheduled_days: whole(&step[6]),
                reps: whole(&step[7]) as u64,
                lapses: whole(&step[8]) as u64,
                last_review: moment(&step[9]),
            };
            assert_eq!(ours, expected, "series {series}, review {}", at + 1);
            card = Some(ours);
            reviews += 1;
        }
    }
    assert_eq!(reviews, 120 * 14);
}
