//! What is known of the student.

use serde_json::{Map, Value, json};

use super::loose::{amount, clean, round};
use super::{Kept, Store, now, number, refused};

const KEY: &str = "student-profile";
const VERSION: &str = "student-profile.v1";
const LEVELS: [&str; 7] = ["6e", "5e", "4e", "3e", "2nde", "1re", "terminale"];
const PATHWAYS: [&str; 3] = ["general", "technological", "professional"];
const GOALS: [&str; 6] =
    ["understand", "improve-grades", "catch-up", "homework", "exam-prep", "regular-study"];
const WEEKS: [&str; 5] = ["under-2h", "2-4h", "4-7h", "7h-plus", "variable"];
const MINUTES: [f64; 4] = [15.0, 25.0, 45.0, 60.0];
const FORMATS: [&str; 5] = ["revision-sheet", "course", "quiz", "flashcards", "exercises"];
const STYLES: [&str; 4] = ["concise", "detailed", "guided", "challenging"];

impl Store {
    /// The profile, or null before there is one.
    pub fn profile(&self) -> Kept<Value> {
        let kept = self.setting(KEY)?.filter(|profile| profile["schemaVersion"] == VERSION);
        Ok(kept.unwrap_or_default())
    }

    pub fn save_profile(&self, input: &Value) -> Kept<Value> {
        let refusal = "Le profil élève contient des informations invalides.";
        let profile = checked(input, &now()).ok_or_else(|| refused("INVALID_STUDENT_PROFILE", refusal))?;
        self.set(KEY, &profile)?;
        Ok(profile)
    }
}

/// The profile as it is kept, or nothing if something in it is missing or wrong.
fn checked(input: &Value, now: &str) -> Option<Value> {
    let [identity, education, goals, preferences] =
        ["identity", "education", "goals", "preferences"].map(|part| &input[part]);

    let first_name = some(clean(&identity["firstName"], 60))?;
    let level = known(&education["level"], 20, &LEVELS)?;
    let pathway = some(clean(&education["pathway"], 30));
    let needed = level == "1re" || level == "terminale";
    if pathway.as_deref().map_or(needed, |pathway| !PATHWAYS.contains(&pathway)) {
        return None;
    }
    let subjects = list(&education["subjects"], 24, 80);
    let first = list(&education["prioritySubjects"], 4, 80);
    if subjects.is_empty() || first.len() > 3 || first.iter().any(|subject| !subjects.contains(subject)) {
        return None;
    }
    let average = match &goals["targetAverage"] {
        Value::Null => None,
        Value::String(text) if text.is_empty() => None,
        wanted => {
            let average = amount(wanted).filter(|average| (0.0..=20.0).contains(average))?;
            Some(round(average * 10.0) / 10.0)
        }
    };
    let exam_date = some(clean(&goals["examDate"], 10));
    if exam_date.as_deref().is_some_and(|date| !dated(date)) {
        return None;
    }
    let minutes = amount(&preferences["sessionMinutes"]).filter(|minutes| MINUTES.contains(minutes))?;
    let formats = list(&preferences["preferredFormats"], 5, 30);
    if formats.is_empty() || formats.iter().any(|format| !FORMATS.contains(&format.as_str())) {
        return None;
    }

    Some(json!({
        "schemaVersion": VERSION,
        "identity": filled([
            ("firstName", Some(json!(first_name))),
            ("schoolName", some(clean(&identity["schoolName"], 140)).map(Value::from)),
            ("academy", some(clean(&identity["academy"], 120)).map(Value::from)),
        ]),
        "education": filled([
            ("level", Some(json!(level))),
            ("pathway", pathway.map(Value::from)),
            ("specialties", Some(json!(list(&education["specialties"], 12, 80)))),
            ("subjects", Some(json!(subjects))),
            ("prioritySubjects", Some(json!(first))),
            ("customSubjects", Some(json!(list(&education["customSubjects"], 8, 80)))),
        ]),
        "goals": filled([
            ("primaryGoal", Some(json!(known(&goals["primaryGoal"], 40, &GOALS)?))),
            ("targetAverage", average.map(number)),
            ("exam", some(clean(&goals["exam"], 120)).map(Value::from)),
            ("examDate", exam_date.map(Value::from)),
        ]),
        "preferences": {
            "weeklyStudyTime": known(&preferences["weeklyStudyTime"], 30, &WEEKS)?,
            "sessionMinutes": number(minutes),
            "preferredFormats": formats,
            "coachingStyle": known(&preferences["coachingStyle"], 30, &STYLES)?,
        },
        "onboardingCompletedAt": now,
        "updatedAt": now,
    }))
}

fn some(text: String) -> Option<String> {
    Some(text).filter(|text| !text.is_empty())
}

fn known(value: &Value, most: usize, names: &[&str]) -> Option<String> {
    Some(clean(value, most)).filter(|name| names.contains(&name.as_str()))
}

/// The different names of a list, whatever their capitals.
fn list(value: &Value, most: usize, longest: usize) -> Vec<String> {
    let mut seen = Vec::new();
    let mut names = Vec::new();
    for name in value.as_array().into_iter().flatten().map(|item| clean(item, longest)) {
        let key = name.to_lowercase();
        if names.len() < most && !name.is_empty() && !seen.contains(&key) {
            seen.push(key);
            names.push(name);
        }
    }
    names
}

/// Whether it looks like `2027-06-15`.
fn dated(date: &str) -> bool {
    let shape = |(i, c): (usize, char)| if i == 4 || i == 7 { c == '-' } else { c.is_ascii_digit() };
    date.chars().count() == 10 && date.chars().enumerate().all(shape)
}

/// An object without the fields that say nothing.
fn filled<const N: usize>(fields: [(&str, Option<Value>); N]) -> Map<String, Value> {
    fields.into_iter().filter_map(|(name, value)| Some((name.to_string(), value?))).collect()
}
