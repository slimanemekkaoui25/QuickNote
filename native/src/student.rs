//! What the page Profil élève edits of the student's profile. The rest of it, such as the exam or
//! the specialties, goes back to the server as it came.

use serde_json::{Map, Value, json};

/// How many subjects can come first.
pub const PRIORITIES: usize = 3;

pub const LEVELS: [(&str, &str); 7] = [
    ("6e", "6e"),
    ("5e", "5e"),
    ("4e", "4e"),
    ("3e", "3e"),
    ("2nde", "Seconde"),
    ("1re", "Première"),
    ("terminale", "Terminale"),
];

pub const PATHWAYS: [(&str, &str); 3] = [
    ("general", "Voie générale"),
    ("technological", "Voie technologique"),
    ("professional", "Voie professionnelle"),
];

pub const GOALS: [(&str, &str); 6] = [
    ("understand", "Mieux comprendre"),
    ("improve-grades", "Améliorer mes notes"),
    ("catch-up", "Rattraper mon retard"),
    ("homework", "Préparer mes devoirs"),
    ("exam-prep", "Préparer un examen"),
    ("regular-study", "Travailler régulièrement"),
];

const MIDDLE_SCHOOL: [&str; 16] = [
    "Français",
    "Mathématiques",
    "Histoire-Géographie",
    "EMC",
    "Anglais",
    "Espagnol",
    "Allemand",
    "Italien",
    "Physique-Chimie",
    "SVT",
    "Technologie",
    "Arts plastiques",
    "Éducation musicale",
    "EPS",
    "Latin",
    "Grec ancien",
];

const HIGH_SCHOOL: [&str; 14] = [
    "Français",
    "Mathématiques",
    "Histoire-Géographie",
    "EMC",
    "Anglais",
    "Espagnol",
    "Allemand",
    "Italien",
    "Physique-Chimie",
    "SVT",
    "SES",
    "SNT",
    "EPS",
    "Enseignement scientifique",
];

const GENERAL: [&str; 12] = [
    "Mathématiques",
    "Physique-Chimie",
    "SVT",
    "SES",
    "HGGSP",
    "HLP",
    "LLCER Anglais",
    "LLCER Espagnol",
    "NSI",
    "Sciences de l’ingénieur",
    "Arts",
    "Biologie-écologie",
];
const TECHNOLOGICAL: [&str; 4] =
    ["Droit et économie", "Management", "Sciences de gestion", "Sciences et technologies"];
const PROFESSIONAL: [&str; 3] =
    ["Enseignement professionnel", "Prévention santé environnement", "Économie-gestion"];

/// Every subject, for a course of any level.
pub fn subjects() -> Vec<&'static str> {
    let mut all: Vec<&str> = Vec::new();
    let philosophy: &[&str] = &["Philosophie"];
    for list in [&MIDDLE_SCHOOL[..], &HIGH_SCHOOL, &GENERAL, philosophy, &TECHNOLOGICAL, &PROFESSIONAL] {
        for subject in list {
            if !all.contains(subject) {
                all.push(subject);
            }
        }
    }
    all
}

/// The part of the profile the page shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Draft {
    pub first_name: String,
    pub school: String,
    pub level: String,
    pub pathway: String,
    pub goal: String,
    pub subjects: Vec<String>,
    pub priorities: Vec<String>,
    /// The subjects it came with, still offered once dropped.
    known: Vec<String>,
}

impl Draft {
    pub fn read(profile: Option<&Value>) -> Draft {
        let text = |part: &str, name: &str| {
            let value = profile.and_then(|profile| profile[part][name].as_str());
            value.unwrap_or_default().to_string()
        };
        let list = |name: &str| {
            let values = profile.and_then(|profile| profile["education"][name].as_array());
            values.into_iter().flatten().filter_map(Value::as_str).map(String::from).collect::<Vec<_>>()
        };
        let subjects = list("subjects");
        let mut priorities = list("prioritySubjects");
        priorities.retain(|first| subjects.contains(first));
        let mut known = subjects.clone();
        known.extend(list("customSubjects"));
        Draft {
            first_name: text("identity", "firstName"),
            school: text("identity", "schoolName"),
            level: text("education", "level"),
            pathway: text("education", "pathway"),
            goal: text("goals", "primaryGoal"),
            subjects,
            priorities,
            known,
        }
    }

    /// `profile` with these answers in it, or a new one.
    pub fn write(&self, profile: Option<&Value>) -> Value {
        let mut out = profile.cloned().filter(Value::is_object).unwrap_or_else(|| {
            // What the first steps of the web app start from.
            json!({ "preferences": {
                "weeklyStudyTime": "2-4h",
                "sessionMinutes": 25,
                "preferredFormats": ["revision-sheet", "quiz", "flashcards"],
                "coachingStyle": "guided",
            }})
        });
        let mut put = |part: &str, name: &str, value: Value| {
            if !out[part].is_object() {
                out[part] = Value::Object(Map::new());
            }
            out[part][name] = value;
        };
        put("identity", "firstName", self.first_name.trim().into());
        put("identity", "schoolName", self.school.trim().into());
        put("education", "level", self.level.clone().into());
        put("education", "pathway", if self.branches() { self.pathway.clone().into() } else { Value::Null });
        put("education", "subjects", self.subjects.clone().into());
        put("education", "prioritySubjects", self.priorities.clone().into());
        put("goals", "primaryGoal", self.goal.clone().into());
        out
    }

    /// Whether this level comes in several pathways.
    pub fn branches(&self) -> bool {
        matches!(self.level.as_str(), "1re" | "terminale")
    }

    /// The subjects to choose from: those of the level, and the ones chosen before.
    pub fn offered(&self) -> Vec<String> {
        let mut offered: Vec<&str> = match self.level.as_str() {
            "" => Vec::new(),
            "6e" | "5e" | "4e" | "3e" => MIDDLE_SCHOOL.to_vec(),
            "terminale" => {
                let after = HIGH_SCHOOL.iter().copied().filter(|subject| *subject != "Français");
                std::iter::once("Philosophie").chain(after).collect()
            }
            _ => HIGH_SCHOOL.to_vec(),
        };
        if self.branches() {
            offered.extend(match self.pathway.as_str() {
                "general" => &GENERAL[..],
                "technological" => &TECHNOLOGICAL[..],
                "professional" => &PROFESSIONAL[..],
                _ => &[],
            });
        }
        offered.extend(self.known.iter().chain(&self.subjects).map(String::as_str));
        let mut out: Vec<String> = Vec::new();
        for subject in offered {
            if out.iter().all(|known| known != subject) {
                out.push(subject.into());
            }
        }
        out
    }

    /// Adds or removes a subject. One that is not studied any more does not come first either.
    pub fn choose(&mut self, subject: &str) {
        if !toggle(&mut self.subjects, subject) {
            self.priorities.retain(|first| first != subject);
        }
    }

    /// Puts a subject first or not. Returns whether there was room for it.
    pub fn prefer(&mut self, subject: &str) -> bool {
        let room = self.priorities.len() < PRIORITIES || self.priorities.iter().any(|s| s == subject);
        if room {
            toggle(&mut self.priorities, subject);
        }
        room
    }

    /// What is still missing for the server to accept it.
    pub fn missing(&self) -> Option<&'static str> {
        if self.first_name.trim().is_empty() {
            Some("Il manque ton prénom.")
        } else if self.level.is_empty() {
            Some("Il manque ton niveau scolaire.")
        } else if self.branches() && self.pathway.is_empty() {
            Some("Il manque ta voie.")
        } else if self.goal.is_empty() {
            Some("Il manque ton objectif principal.")
        } else if self.subjects.is_empty() {
            Some("Choisis au moins une matière.")
        } else {
            None
        }
    }
}

/// Returns whether `item` is now in the list.
fn toggle(list: &mut Vec<String>, item: &str) -> bool {
    if let Some(at) = list.iter().position(|known| known == item) {
        list.remove(at);
        return false;
    }
    list.push(item.into());
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile() -> Value {
        json!({
            "schemaVersion": "student-profile.v1",
            "identity": { "firstName": "Léa", "schoolName": "Lycée Test", "academy": "Rennes" },
            "education": {
                "level": "terminale", "pathway": "general", "specialties": ["NSI"],
                "subjects": ["Philosophie", "NSI", "Théâtre"],
                "prioritySubjects": ["NSI"], "customSubjects": ["Théâtre"],
            },
            "goals": { "primaryGoal": "exam-prep", "exam": "Bac", "targetAverage": 14 },
            "preferences": { "sessionMinutes": 45 },
        })
    }

    #[test]
    fn what_the_page_does_not_show_is_kept() {
        let before = profile();
        let mut draft = Draft::read(Some(&before));
        assert_eq!(draft.write(Some(&before)), before);
        draft.first_name = " Zoé ".into();
        let mut expected = before.clone();
        expected["identity"]["firstName"] = "Zoé".into();
        assert_eq!(draft.write(Some(&before)), expected);
    }

    #[test]
    fn a_dropped_subject_is_no_priority() {
        let mut draft = Draft::read(Some(&profile()));
        draft.choose("NSI");
        assert_eq!((draft.subjects.len(), draft.priorities.len()), (2, 0));
        draft.choose("NSI");
        for subject in ["NSI", "Philosophie", "Théâtre"] {
            assert!(draft.prefer(subject));
        }
        draft.choose("SVT");
        assert!(!draft.prefer("SVT"), "three at most");
        assert!(draft.prefer("NSI") && draft.prefer("SVT"));
    }

    #[test]
    fn subjects_follow_the_level() {
        let mut draft = Draft::read(Some(&profile()));
        let offered = draft.offered();
        assert!(offered.iter().any(|s| s == "Philosophie") && offered.iter().any(|s| s == "Théâtre"));
        assert!(offered.iter().all(|s| s != "Français"));
        assert_eq!(offered.iter().filter(|s| *s == "NSI").count(), 1);
        draft = Draft { level: "5e".into(), ..Draft::default() };
        assert!(draft.offered().iter().any(|s| s == "Technologie"));
        draft = Draft::read(Some(&profile()));
        draft.choose("Théâtre");
        assert!(draft.offered().iter().any(|s| s == "Théâtre"), "a wrong click can be undone");
        assert!(Draft::default().offered().is_empty());
    }

    #[test]
    fn a_new_profile_says_what_it_lacks() {
        let mut draft = Draft::read(None);
        assert!(draft.missing().is_some());
        (draft.first_name, draft.level, draft.goal) = ("Léa".into(), "1re".into(), "homework".into());
        draft.choose("SVT");
        assert_eq!(draft.missing(), Some("Il manque ta voie."));
        draft.level = "2nde".into();
        assert_eq!(draft.missing(), None);
        assert_eq!(draft.write(None)["preferences"]["sessionMinutes"], 25);
    }
}
