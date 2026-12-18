//! What QuickNote's server says, and the thread that talks to it. Requests run one after the
//! other, in the order the window made them, so an answer can never overtake the one before it.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cpui::{Bitmap, Waker};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ai::Model;
use crate::ai::wire::Stop;
use crate::doubt::{Bench, Doubt, Verdict, Zone};
use crate::reading::{Job, Page, Progress, Reading, Stage, Version, Work};
use crate::server::Place;
use crate::store::{Cards, Day, Nudge, Store, resisting};
use crate::talk::{self, Failure, Speech, Talk, Turn, Word};
use crate::{paper, picture};

mod aside;

/// How many rows « Afficher plus » adds.
pub const PAGE: usize = 80;
/// How long an answer may take, and how long when it carries every document.
const LONG: Duration = Duration::from_secs(600);
/// How wide a page of a PDF is drawn for the correction screen, as the server drew it.
const PAGE_WIDTH: u32 = 1500;
/// How often an answer being written is shown at most.
const GLANCE: Duration = Duration::from_millis(40);

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Document {
    pub id: String,
    pub name: String,
    pub subject: Option<String>,
    pub folder_id: Option<String>,
    pub page_count: Option<u32>,
    pub source: Option<String>,
    pub generated_by_ai: bool,
    pub artifact_type: Option<String>,
    pub extraction_status: Option<String>,
    pub rag_status: Option<String>,
    pub rag_stale: bool,
    pub learning_interactive: bool,
    pub learning_item_count: usize,
}

impl Document {
    /// Whether it was written here, by the student or by QuickNote, rather than brought in.
    pub fn written(&self) -> bool {
        let course = self.artifact_type.as_deref() == Some("manual-course");
        course || self.generated_by_ai || self.source.as_deref() == Some("ai")
    }

    /// Whether it is played rather than read: a deck of flashcards, a quiz or written questions.
    pub fn playable(&self) -> bool {
        self.learning_interactive
            && matches!(self.artifact_type.as_deref(), Some("flashcards" | "quiz" | "written"))
    }
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Count {
    pub value: String,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Library {
    pub total: usize,
    pub formats: Vec<Count>,
    pub folders: Vec<Count>,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PageInfo {
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Documents {
    pub count: usize,
    pub items: Vec<Document>,
    pub page_info: PageInfo,
    pub library: Library,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Folder {
    pub id: String,
    pub name: String,
}

/// The one thing the server proposes to do today.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Step {
    pub kind: String,
    pub label: String,
    pub description: String,
    /// The page of the web app that does it.
    pub href: String,
    /// What to say in the chat for it to be done.
    pub prompt: Option<String>,
    /// The document it is about.
    #[serde(skip)]
    pub document: Option<String>,
}

/// Something the person does not know well yet.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Notion {
    pub topic: String,
    pub subject: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Today {
    pub step: Step,
    /// What the step is about.
    pub document: Option<Document>,
    /// What QuickNote has to tell today.
    pub discovery: Option<Discovery>,
    /// How many days in a row something was reviewed.
    pub streak: usize,
    pub documents: usize,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Discovery {
    pub title: String,
    pub description: String,
}

/// When to remind of a subject that matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
pub struct Reminders {
    pub enabled: bool,
    pub hour: u8,
    /// Also once the window is closed.
    pub background: bool,
}

/// The reminder of the day, which the server gives once.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Reminder {
    pub title: String,
    pub body: String,
    /// What opens it: the cards of the day of a document, or else a marathon on a subject.
    pub document: Option<Document>,
    pub subject: Option<String>,
}

/// Which documents to list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Query {
    pub text: String,
    /// `.pdf`, or nothing for all of them.
    pub format: String,
    /// A folder's id, `none` for the documents without one, or nothing for all of them.
    pub folder: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Rating {
    Again,
    Hard,
    Known,
}

/// A flashcard, a question of a quiz or a written one: each leaves the fields of the others empty.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Item {
    pub id: String,
    pub front: String,
    pub back: String,
    pub takeaway: String,
    pub question: String,
    pub choices: Vec<Choice>,
    pub correct_choice_id: String,
    pub explanation: String,
    /// What a written answer is expected to say.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<Point>,
    pub source_refs: Vec<String>,
}

/// One thing a written answer is expected to say, and where the course says it.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Point {
    pub id: String,
    pub text: String,
    /// Word for word what the course says.
    pub quote: String,
    /// The same with what is around it in the course.
    pub passage: String,
    pub page: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    pub id: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Snapshot {
    pub items: Vec<Item>,
}

/// What was chosen for a question, and whether it was right once corrected.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Answered {
    pub selected_choice_id: String,
    pub validated: bool,
    pub correct: bool,
    /// What was written, when there was no choice to take.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub essay: Option<Essay>,
}

/// A written answer, and what became of each point expected in it once corrected.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Essay {
    pub text: String,
    pub marks: Vec<Mark>,
    /// The points the student says were there after all.
    pub claimed: Vec<String>,
    pub judge: Judge,
    /// Whether what it says of the student was noted: it does not change any more.
    pub counted: bool,
}

impl Essay {
    /// Whether that point counts as said.
    pub fn has(&self, point: &str) -> bool {
        let right = |mark: &Mark| mark.point == point && mark.verdict == Worth::Right;
        self.claimed.iter().any(|claimed| claimed == point) || self.marks.iter().any(right)
    }

    /// How many points count as said.
    pub fn found(&self, points: &[Point]) -> usize {
        points.iter().filter(|point| self.has(&point.id)).count()
    }
}

/// Who corrected a written answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Judge {
    #[default]
    Ai,
    /// The student, with the course beside.
    Student,
    /// Nobody: there was nothing to correct.
    Nobody,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Worth {
    Right,
    Unsure,
    Wrong,
    #[default]
    Missed,
}

/// What became of a point expected in a written answer.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Mark {
    pub point: String,
    pub verdict: Worth,
    /// The words of the answer it is about, as they were written.
    pub extract: String,
    /// What the course says instead of them.
    pub word: String,
    /// Why, in a sentence.
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct State {
    pub current_index: usize,
    pub revealed_item_ids: Vec<String>,
    pub ratings: HashMap<String, Rating>,
    pub answers: HashMap<String, Answered>,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Score {
    pub correct: usize,
    pub total: usize,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Outcome {
    pub evidence_type: String,
    pub band: String,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Assessment {
    pub status: String,
    pub outcome: Outcome,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Session {
    pub id: String,
    /// « flashcards », « quiz » or « written ».
    pub kind: String,
    pub document_id: String,
    pub status: String,
    pub item_order: Vec<String>,
    pub state: State,
    pub snapshot: Snapshot,
    pub score: Score,
    pub revision: u64,
    pub updated_at: String,
    pub completed_at: Option<String>,
    pub assessment: Assessment,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Sessions {
    pub resumable: Option<Session>,
    pub items: Vec<Session>,
}

/// A deck of flashcards or a quiz, and what was done with it so far.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DeckContent {
    pub cards: Vec<Item>,
    pub sessions: Sessions,
    /// The version its changes are written over.
    pub version: u64,
    /// The same on paper, in Markdown.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Strategy {
    Resume,
    Restart,
    /// Only the cards or questions that come back today.
    Due,
    /// Only the questions missed in that finished session.
    Mistakes(String),
}

/// What a person does in a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Reveal,
    Rate(Rating),
    /// Takes the choice of that id, which can still change.
    Select(String),
    /// Corrects the choice taken, for good.
    Validate,
    /// Keeps what is written so far.
    Write(String),
    /// Keeps the correction of what is written: one of something else is refused.
    Correct(Essay),
    /// Counts a point as said, or not any more.
    Claim(String),
    /// Back to what was written, to write it better.
    Rewrite,
    Previous,
    Next,
    Finish,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Quiz,
    Flashcards,
    /// Questions answered in writing, which a marathon does not ask.
    Written,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Difficulty {
    Easy,
    #[default]
    Medium,
    Hard,
}

/// A marathon: questions without an end, written three at a time. The window says where it is, and
/// the server keeps what it is told.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Course {
    pub id: String,
    pub kind: Kind,
    pub subject: String,
    pub topic: String,
    pub difficulty: Difficulty,
    /// « active » or « paused ».
    pub status: String,
    /// As the server wrote them, with what this window does not show.
    pub items: Vec<Value>,
    pub current_index: usize,
    pub answers: HashMap<String, Answered>,
    pub revealed_ids: Vec<String>,
    pub next_batch_index: usize,
    pub ready_batch_index: Option<usize>,
    pub elapsed_seconds: u64,
    pub created_at: String,
}

/// A marathon of the past.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Past {
    pub id: String,
    pub kind: Kind,
    pub subject: String,
    pub topic: String,
    pub answered_count: usize,
    pub correct_count: usize,
    pub revealed_count: usize,
    pub elapsed_seconds: u64,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Streak {
    pub current: usize,
    /// A day of this computer, « 2026-12-31 ».
    pub last_date: Option<String>,
}

/// The marathons kept so far, and the one to go on with.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Marathons {
    pub active_session: Option<Course>,
    pub history: Vec<Past>,
    pub streak: Streak,
    pub best_subject: String,
}

/// What to write questions about.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Wish {
    pub kind: Kind,
    pub subject: String,
    pub topic: String,
    pub difficulty: Difficulty,
    pub batch_index: usize,
    /// The last questions asked, not to be asked again.
    pub seen_prompts: Vec<String>,
}

/// The settings of the interface, as saved. The ones this window does not follow are left out: the
/// server keeps what it is not told.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Interface {
    pub interface_animations_enabled: bool,
    pub background_video_enabled: bool,
    pub reduce_motion_enabled: bool,
    pub resource_saver_enabled: bool,
    pub celebration_effects_enabled: bool,
}

impl Default for Interface {
    fn default() -> Interface {
        Interface {
            interface_animations_enabled: true,
            background_video_enabled: true,
            reduce_motion_enabled: false,
            resource_saver_enabled: false,
            celebration_effects_enabled: true,
        }
    }
}

/// One switch of the page Apparence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    Animations,
    Sea,
    Light,
    Saver,
}

impl Interface {
    pub fn get(&self, setting: Setting) -> bool {
        match setting {
            // Two settings of the web app say the same thing here: either one stops what moves.
            Setting::Animations => self.interface_animations_enabled && !self.reduce_motion_enabled,
            Setting::Sea => self.background_video_enabled,
            Setting::Light => self.celebration_effects_enabled,
            Setting::Saver => self.resource_saver_enabled,
        }
    }

    pub fn set(&mut self, setting: Setting, on: bool) {
        match setting {
            Setting::Animations => {
                self.interface_animations_enabled = on;
                self.reduce_motion_enabled &= !on;
            }
            Setting::Sea => self.background_video_enabled = on,
            Setting::Light => self.celebration_effects_enabled = on,
            Setting::Saver => self.resource_saver_enabled = on,
        }
    }
}

impl Setting {
    fn body(self, on: bool) -> Value {
        match self {
            Setting::Animations if on => {
                json!({ "interfaceAnimationsEnabled": true, "reduceMotionEnabled": false })
            }
            Setting::Animations => json!({ "interfaceAnimationsEnabled": false }),
            Setting::Sea => json!({ "backgroundVideoEnabled": on }),
            Setting::Light => json!({ "celebrationEffectsEnabled": on }),
            Setting::Saver => json!({ "resourceSaverEnabled": on }),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Provider {
    #[default]
    Gemini,
    #[serde(rename = "openai")]
    OpenAi,
    #[serde(rename = "opencode")]
    OpenCode,
    NvidiaNim,
    /// On this computer.
    Ollama,
}

/// The key of a provider, shown nowhere, not even in the message of a crash.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_empty() { "no key" } else { "a key" })
    }
}

/// Which AI answers, and how it is reached. The server never gives a key back: it says whether it has
/// one, and an empty one leaves it as it is.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Access {
    pub provider: Provider,
    pub gemini_model: String,
    pub gemini_api_key: Secret,
    pub gemini_api_key_set: bool,
    pub open_ai_model: String,
    pub open_ai_base_url: String,
    pub open_ai_api_key: Secret,
    pub open_ai_api_key_set: bool,
    pub open_code_model: String,
    pub open_code_base_url: String,
    pub open_code_api_key: Secret,
    pub open_code_api_key_set: bool,
    pub nvidia_nim_model: String,
    pub nvidia_nim_base_url: String,
    pub nvidia_nim_api_key: Secret,
    pub nvidia_nim_api_key_set: bool,
    pub ollama_model: String,
    pub ollama_base_url: String,
    /// Another address than a public one, or Ollama's on this computer.
    pub allow_private_provider_endpoints: bool,
}

impl Access {
    pub fn model(&mut self) -> &mut String {
        match self.provider {
            Provider::Gemini => &mut self.gemini_model,
            Provider::OpenAi => &mut self.open_ai_model,
            Provider::OpenCode => &mut self.open_code_model,
            Provider::NvidiaNim => &mut self.nvidia_nim_model,
            Provider::Ollama => &mut self.ollama_model,
        }
    }

    /// Where the provider is, when it can be elsewhere.
    pub fn address(&mut self) -> Option<&mut String> {
        match self.provider {
            Provider::Gemini => None,
            Provider::OpenAi => Some(&mut self.open_ai_base_url),
            Provider::OpenCode => Some(&mut self.open_code_base_url),
            Provider::NvidiaNim => Some(&mut self.nvidia_nim_base_url),
            Provider::Ollama => Some(&mut self.ollama_base_url),
        }
    }

    /// The key being given, when the provider wants one, and whether the server already has one.
    pub fn key(&mut self) -> Option<(&mut String, bool)> {
        match self.provider {
            Provider::Gemini => Some((&mut self.gemini_api_key.0, self.gemini_api_key_set)),
            Provider::OpenAi => Some((&mut self.open_ai_api_key.0, self.open_ai_api_key_set)),
            Provider::OpenCode => Some((&mut self.open_code_api_key.0, self.open_code_api_key_set)),
            Provider::NvidiaNim => Some((&mut self.nvidia_nim_api_key.0, self.nvidia_nim_api_key_set)),
            Provider::Ollama => None,
        }
    }

    /// The same, less the keys.
    fn bare(&self) -> Access {
        let none = Secret::default;
        Access {
            gemini_api_key: none(),
            open_ai_api_key: none(),
            open_code_api_key: none(),
            nvidia_nim_api_key: none(),
            ..self.clone()
        }
    }
}

/// The access to the AI, as saved.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Saved {
    pub access: Access,
    /// This folder holds keys that cannot be read here, and no AI answers until they are replaced.
    pub locked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Reached {
    pub model: String,
    pub latency_ms: u64,
}

/// How the files on this computer are doing.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Health {
    pub status: String,
    pub repairable: bool,
    pub documents: HeldDocuments,
    pub files: HeldFiles,
    pub jobs: HeldJobs,
    pub storage: Storage,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct HeldDocuments {
    pub total: usize,
    pub missing: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HeldFiles {
    pub quarantine_candidates: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HeldJobs {
    pub expired_terminal: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Storage {
    pub total_bytes: u64,
}

/// What can be done to everything at once, from the page Données locales.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Upkeep {
    Check,
    Clean,
    /// Into this file.
    BackUp(PathBuf),
    /// From this file. The server starts again to put it in place.
    Restore(PathBuf),
    Erase,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Done {
    Checked(Health),
    Cleaned { files: usize, jobs: usize, health: Health },
    BackedUp,
    Restored { documents: usize },
    Erased,
}

/// A change to the library. The lists are read again after each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    NewFolder(String),
    RenameFolder(String, String),
    DeleteFolder(String),
    Rename(String, String),
    /// To a folder, or out of them all.
    Move(String, Option<String>),
    Delete(String),
}

/// A page of a document as it is, to be drawn that wide at most, in dots of the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub document: String,
    pub page: u32,
    pub width: u32,
    /// How far it was turned to be read, in degrees.
    pub turned: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    ReadToday,
    /// The folders, and a page of documents from `cursor` on.
    Library {
        serial: u64,
        query: Query,
        cursor: Option<String>,
    },
    Change(Change),
    Deck(String),
    Open {
        document: String,
        strategy: Strategy,
        shuffle: bool,
    },
    Act {
        session: String,
        action: Action,
    },
    ReadInterface,
    SaveInterface(Setting, bool),
    ReadReminders,
    /// Only what changes.
    SaveReminders(Value),
    /// Takes the reminder of the day, if it is time: it must then be shown, the server gives it once.
    Remind,
    ReadProfile,
    /// The whole profile, with what this window does not show.
    SaveProfile(Value),
    Upkeep(Upkeep),
    ReadAccess,
    SaveAccess(Box<Access>),
    /// Back to the first settings, without any key.
    ResetAccess,
    /// The models this access gives, saved or not.
    Models(u64, Box<Access>),
    /// Has the AI say one word.
    Try(u64, Box<Access>),
    ReadMarathons,
    SaveMarathon(Box<Course>),
    /// More questions for that marathon, which take a minute or more to be written. Everything else
    /// goes on meanwhile.
    Write {
        marathon: String,
        wish: Wish,
    },
    /// The conversations, after what is done to them. Numbered: only the last answer counts.
    Talk(u64, Turn),
    /// A message, numbered too. Its answer comes word by word, while everything else goes on.
    Say(u64, Box<Speech>),
    /// Has an answer kept among the documents.
    Keep(String),
    /// The documents to choose sources from.
    Sources(u64, String),
    /// A document with its text.
    Read(String),
    /// The passages a message rests on, as they are in their courses.
    Quotes(String, Vec<crate::talk::Wanted>),
    Versions(String),
    /// What a course says from now on, over the version it was written from.
    SaveText {
        document: String,
        text: String,
        version: u64,
    },
    /// What a file says, page by page, over that version of it.
    SavePages {
        document: String,
        pages: Vec<Page>,
        version: u64,
    },
    /// Has the AI compare an answer with the course, under a number of the window's.
    Correct(u64, Box<Item>, String),
    /// The questions of a quiz or the cards of a deck, over that version of it.
    SaveCards {
        document: String,
        quiz: bool,
        items: Vec<Item>,
        version: u64,
    },
    /// Back to what a course said before, as a new version.
    Bring {
        document: String,
        back: String,
        version: u64,
    },
    /// A course to write from nothing.
    Create {
        title: String,
        subject: String,
    },
    /// A copy of the file itself, there.
    Copy(String, PathBuf),
    /// The text of a course in a file, there: it was never one.
    Export(String, PathBuf),
    /// The same as a PDF.
    Paper {
        title: String,
        note: String,
        text: String,
        to: PathBuf,
    },
    Picture(Wanted),
    /// The documents with passages that were hard to read.
    Doubts,
    /// Those passages, for one of them.
    Bench(String),
    /// What is being written for a passage, kept until it is decided.
    Jot {
        zone: String,
        text: String,
    },
    Judge {
        zone: String,
        verdict: Verdict,
        text: String,
    },
    /// A passage that was decided is open again.
    Reopen(String),
    /// What takes the server a while, under a number of the window's.
    Work(u64, Work),
    /// What the server was doing when it was last closed.
    Works,
    /// The engine that reads pictures, and whether PP-StructureV3 is installed.
    ReadLens,
    /// Pictures are read by that engine from now on.
    ChooseLens(Lens),
    /// Installs PP-StructureV3, by a thread of its own: `Event::Installing` says how far it is.
    Install,
    /// Gives the installation up.
    StopInstall,
    /// Takes PP-StructureV3 away: Windows reads again.
    Uninstall,
}

/// The engine that reads pictures and scanned PDFs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lens {
    /// The OCR of Windows: already there, quick, the lines only.
    #[default]
    Windows,
    /// PP-StructureV3: installed on demand, slow, the tables and formulas too.
    Structure,
}

impl Lens {
    pub fn id(self) -> &'static str {
        match self {
            Lens::Windows => "windows",
            Lens::Structure => "pp-structure",
        }
    }

    fn of(id: &str) -> Lens {
        if id == Lens::Structure.id() { Lens::Structure } else { Lens::Windows }
    }
}

/// How pictures are read here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Lenses {
    pub chosen: Lens,
    /// What PP-StructureV3 takes on the disk, once installed.
    pub installed: Option<u64>,
    /// It is being installed.
    pub installing: bool,
}

/// Why something did not work, in words for the person who asked for it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Trouble {
    pub code: String,
    pub text: String,
}

impl Trouble {
    fn new(text: impl Into<String>) -> Trouble {
        Trouble { code: String::new(), text: text.into() }
    }
}

impl From<Failure> for Trouble {
    fn from(failure: Failure) -> Trouble {
        Trouble { code: failure.code, text: failure.text }
    }
}

type Answer<T> = Result<T, Trouble>;

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The server answers, or cannot start.
    Started(Answer<()>),
    Today(Answer<Today>),
    Library {
        serial: u64,
        more: bool,
        answer: Answer<(Documents, Vec<Folder>)>,
    },
    Changed(Change, Answer<()>),
    Deck(String, Answer<DeckContent>),
    Opened(String, Answer<Session>),
    Acted(Action, String, Answer<Session>),
    /// What became of each point of the answer sent under that number.
    Corrected(u64, Answer<Vec<Mark>>),
    Interface(Answer<Interface>),
    InterfaceSaved(Setting, Answer<Interface>),
    Reminders(Answer<Reminders>),
    RemindersSaved(Answer<Reminders>),
    Remind(Answer<Option<Reminder>>),
    /// What is known of the student, or nothing yet.
    Profile(Answer<Option<Value>>),
    ProfileSaved(Answer<Option<Value>>),
    Upkeep(Upkeep, Answer<Done>),
    Access(Answer<Saved>),
    AccessSaved(Answer<Saved>),
    Models(u64, Answer<Vec<String>>),
    Tried(u64, Answer<Reached>),
    Marathons(Answer<Marathons>),
    MarathonSaved(Answer<Marathons>),
    /// The questions asked for, under the marathon and the number of their batch.
    Written {
        marathon: String,
        batch: usize,
        answer: Answer<Vec<Value>>,
    },
    Talk(u64, Answer<Talk>),
    Said(u64, Word),
    Kept(String, Answer<Document>),
    Sources(u64, Answer<Documents>),
    Read(String, Answer<Box<Reading>>),
    Quotes(String, Answer<crate::talk::Quotes>),
    Versions(String, Answer<Vec<Version>>),
    /// What a document says was changed, or not.
    Rewritten(String, Answer<()>),
    Created(Answer<Document>),
    Copied(PathBuf, Answer<()>),
    Picture(Wanted, Answer<Bitmap>),
    Doubts(Answer<Vec<Doubt>>),
    Bench(String, Answer<Box<Bench>>),
    /// What became of a passage.
    Judged(String, Answer<Box<Zone>>),
    Work(u64, Stage),
    Works(Vec<Job>),
    /// The folder was caught up once opened: the places to correct, the search and the notions.
    CaughtUp,
    Lenses(Answer<Lenses>),
    Installing(crate::structure::Progress),
    /// The installation is over, or was given up: then with the code `STOPPED`.
    Installed(Answer<Lenses>),
    /// The search of the chat is up to date with that document, or could not be.
    Prepared(String),
}

/// The window's end of the thread.
pub struct Desk {
    asks: Option<Sender<Ask>>,
    events: Receiver<Event>,
    thread: Option<JoinHandle<()>>,
    closing: Arc<Closing>,
}

/// What the thread has to know about the window going away.
#[derive(Default)]
struct Closing {
    begun: AtomicBool,
    /// What was asked to be written down and is not yet.
    unsaved: AtomicUsize,
    /// The last message whose answer nobody waits for: neither for the ones before.
    hushed: AtomicU64,
    /// The last correction nobody waits for, neither for the ones before.
    uncorrected: AtomicU64,
    /// The works nobody wants any more, until they are stopped.
    dropped: Mutex<HashSet<u64>>,
}

/// What a lock keeps, even after a thread failed with it.
fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

fn write_down(to: &Path, bytes: &[u8]) -> Answer<()> {
    let failure = |error| Trouble::new(format!("Le fichier n'a pas pu être enregistré : {error}."));
    std::fs::write(to, bytes).map_err(failure)
}

impl Closing {
    /// Whether that work was given up, told once.
    fn gives_up(&self, ticket: u64) -> bool {
        held(&self.dropped).remove(&ticket)
    }
}

impl Ask {
    fn saves(&self) -> bool {
        match self {
            Ask::Act { .. } | Ask::Change(_) | Ask::SaveInterface(..) | Ask::SaveProfile(_) => true,
            Ask::SaveMarathon(_) | Ask::SaveAccess(_) | Ask::ResetAccess | Ask::SaveReminders(_) => true,
            Ask::Upkeep(upkeep) => *upkeep != Upkeep::Check,
            Ask::Library { .. } | Ask::Deck(_) | Ask::Open { .. } => false,
            Ask::ReadInterface | Ask::ReadProfile | Ask::ReadMarathons | Ask::Write { .. } => false,
            Ask::ReadReminders | Ask::Remind => false,
            Ask::ReadToday | Ask::ReadAccess | Ask::Models(..) | Ask::Try(..) => false,
            Ask::Talk(_, turn) => *turn != Turn::Read,
            Ask::Say(..) | Ask::Keep(_) | Ask::Sources(..) => false,
            Ask::Create { .. } | Ask::Copy(..) | Ask::Export(..) | Ask::Paper { .. } => true,
            Ask::Read(_) | Ask::Versions(_) | Ask::Picture(_) | Ask::Work(..) | Ask::Works => false,
            Ask::Quotes(..) | Ask::Correct(..) => false,
            Ask::SaveText { .. } | Ask::SavePages { .. } | Ask::Bring { .. } => true,
            Ask::SaveCards { .. } => true,
            Ask::Jot { .. } | Ask::Judge { .. } | Ask::Reopen(_) => true,
            Ask::Doubts | Ask::Bench(_) => false,
            Ask::ChooseLens(_) | Ask::Uninstall => true,
            Ask::ReadLens | Ask::Install | Ask::StopInstall => false,
        }
    }

    /// Whether it is written down by a thread of its own: a long course takes a few seconds.
    fn saves_apart(&self) -> bool {
        matches!(self, Ask::Paper { .. })
    }
}

impl Desk {
    pub fn open(place: Place, waker: Waker) -> Desk {
        let (asks, asked) = channel::<Ask>();
        let (answers, events) = channel();
        let closing = Arc::new(Closing::default());
        let known = closing.clone();
        let thread = std::thread::Builder::new().name("serveur".into()).spawn(move || {
            let tell = Tell { answers, waker };
            let mut worker = Worker {
                place,
                lock: None,
                store: None,
                revisions: HashMap::new(),
                closing: known.clone(),
                tell: tell.clone(),
                writing: Arc::default(),
                talking: Arc::default(),
                importer: None,
                preparing: Arc::default(),
                installing: Arc::default(),
            };
            let started = worker.start();
            tell.say(Event::Started(started));
            // Goes on until the window closes, then only through what it had left to save.
            for ask in asked {
                let (saves, apart) = (ask.saves(), ask.saves_apart());
                if !saves && known.begun.load(Ordering::SeqCst) {
                    continue;
                }
                let event = worker.answer(ask);
                // Otherwise its thread says when it is done.
                let over = !apart || event.is_some();
                if let Some(event) = event {
                    tell.say(event);
                }
                if saves && over {
                    known.unsaved.fetch_sub(1, Ordering::SeqCst);
                }
                // A folder never opened keeps nothing: the closed window would wait for nothing.
                if known.begun.load(Ordering::SeqCst) && worker.lock.is_none() {
                    break;
                }
            }
            let begun = Instant::now();
            // What is written apart, a course kept for one, is let finish.
            while known.unsaved.load(Ordering::SeqCst) > 0 && worker.lock.is_some() && begun.elapsed() < LONG
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            // An installation stops with the window: its Python would otherwise go on downloading
            // with nothing left to show it, and leave its half-made folder behind.
            let installing = worker.installing.clone();
            while held(&installing).is_some() && begun.elapsed() < LONG {
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        Desk { asks: Some(asks), events, thread: thread.ok(), closing }
    }

    pub fn ask(&self, ask: Ask) {
        if let Some(asks) = &self.asks {
            if ask.saves() {
                self.closing.unsaved.fetch_add(1, Ordering::SeqCst);
            }
            let _ = asks.send(ask);
        }
    }

    /// Stops the answer to that message, at the latest when the server says again that it is there.
    pub fn hush(&self, message: u64) {
        self.closing.hushed.fetch_max(message, Ordering::SeqCst);
    }

    /// Stops that correction.
    pub fn stop_correcting(&self, ticket: u64) {
        self.closing.uncorrected.fetch_max(ticket, Ordering::SeqCst);
    }

    /// Stops that work, or does not begin it.
    pub fn give_up(&self, ticket: u64) {
        held(&self.closing.dropped).insert(ticket);
    }

    pub fn next(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }
}

impl Drop for Desk {
    /// The last answers given are saved before the server stops.
    fn drop(&mut self) {
        self.asks = None;
        self.closing.begun.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// How the threads speak to the window.
#[derive(Clone)]
struct Tell {
    answers: Sender<Event>,
    waker: Waker,
}

impl Tell {
    fn say(&self, event: Event) {
        // The window may be gone.
        let _ = self.answers.send(event);
        self.waker.wake();
    }
}

struct Worker {
    place: Place,
    /// The folder, kept for this window alone for as long as it is open.
    lock: Option<File>,
    /// The database, for what does not go through the server any more.
    store: Option<Store>,
    /// Where each session is. One that failed is forgotten until it is opened again, so that
    /// what was asked after the failure is not recorded out of order.
    revisions: HashMap<String, u64>,
    closing: Arc<Closing>,
    tell: Tell,
    /// Held while questions are written for a marathon: the next ones wait for them.
    writing: Arc<Mutex<()>>,
    /// Held for as long as an answer is being written: the next message waits for it to stop.
    talking: Arc<Mutex<()>>,
    /// The thread that brings files in.
    importer: Option<Sender<(u64, PathBuf)>>,
    /// The documents being brought up to date in the search, and whether they changed since.
    preparing: Arc<Mutex<HashMap<String, bool>>>,
    /// Says to give up the installation of PP-StructureV3, while it goes on.
    installing: Arc<Mutex<Option<Arc<AtomicBool>>>>,
}

impl Worker {
    /// Opens the folder: kept for this window alone, a backup chosen before put in place, the
    /// database made or brought up to date. What the former versions left half done is taken up,
    /// and the search caught up, by threads of their own.
    fn start(&mut self) -> Answer<()> {
        self.store = None;
        let first = self.lock.is_none();
        if first {
            self.lock = Some(self.place.hold().map_err(Trouble::new)?);
        }
        crate::store::backup::apply(&self.place.profile);
        let store = Store::open(&self.place.profile)?.within(self.place.zone());
        if first {
            for (name, file) in store.interrupted().unwrap_or_default() {
                if Waiting::keep_named(&self.place.profile, &file, &name) {
                    let _ = std::fs::remove_file(&file);
                }
            }
        }
        self.store = Some(store);
        if first {
            self.catch_up();
        }
        Ok(())
    }

    /// What the server did a second after it started: the places to correct found in each
    /// document, then the search and the notions prepared for those that are behind. One at a
    /// time, after what the window asks first.
    fn catch_up(&self) {
        let foreman = self.foreman();
        let preparing = self.preparing.clone();
        let _ = std::thread::Builder::new().name("rattrapage".into()).spawn(move || {
            std::thread::sleep(Duration::from_secs(1));
            foreman.catch_up(&preparing);
        });
    }

    fn foreman(&self) -> Foreman {
        Foreman { closing: self.closing.clone(), tell: self.tell.clone(), place: self.place.clone() }
    }

    /// `None` when the answer comes later, by itself.
    fn answer(&mut self, ask: Ask) -> Option<Event> {
        Some(match ask {
            Ask::Write { marathon, wish } => {
                let Err(trouble) = self.write(&marathon, &wish) else { return None };
                Event::Written { marathon, batch: wish.batch_index, answer: Err(trouble) }
            }
            Ask::Models(turn, access) => {
                let tell = move |answer| Event::Models(turn, answer);
                let asked = self.mind(&access, |model, stop| model.names(stop), tell);
                let Err(trouble) = asked else { return None };
                Event::Models(turn, Err(trouble))
            }
            Ask::Try(turn, access) => {
                let tell = move |answer| Event::Tried(turn, answer);
                let asked = self.mind(&access, |model, stop| model.greet(stop), tell);
                let Err(trouble) = asked else { return None };
                Event::Tried(turn, Err(trouble))
            }
            Ask::Talk(serial, turn) => Event::Talk(serial, self.talk(&turn)),
            Ask::Say(message, speech) => {
                let Err(trouble) = self.say(message, *speech) else { return None };
                Event::Said(message, Word::Failed(Some(trouble).into()))
            }
            Ask::Keep(message) => {
                let Err(trouble) = self.keep(&message) else { return None };
                Event::Kept(message, Err(trouble))
            }
            Ask::Sources(serial, text) => {
                let query = Query { text, ..Query::default() };
                Event::Sources(serial, self.library(&query, None).map(|(documents, _)| documents))
            }
            Ask::Read(document) => {
                let answer = self.kept().and_then(|store| store.reading(&document)).map(Box::new);
                Event::Read(document, answer)
            }
            Ask::Quotes(message, wanted) => {
                Event::Quotes(message, self.kept().and_then(|store| store.quotes(&wanted)))
            }
            Ask::Versions(document) => {
                let versions = self.kept().and_then(|store| store.versions(&document));
                Event::Versions(document, versions)
            }
            Ask::SaveText { document, text, version } => {
                let saved = self.kept().and_then(|store| store.write_text(&document, &text, version));
                self.rewritten(document, saved)
            }
            Ask::SavePages { document, pages, version } => {
                let saved = self.kept().and_then(|store| store.write_pages(&document, &pages, version));
                self.rewritten(document, saved)
            }
            Ask::SaveCards { document, quiz, items, version } => {
                let kind = if quiz { "quiz" } else { "flashcards" };
                let content = json!({ "kind": kind, "items": items });
                let saved = self.kept().and_then(|store| store.write_cards(&document, &content, version));
                self.rewritten(document, saved)
            }
            Ask::Bring { document, back, version } => {
                let saved = self.kept().and_then(|store| store.bring_back(&document, &back, version));
                self.rewritten(document, saved)
            }
            Ask::Create { title, subject } => {
                let created = self.kept().and_then(|store| store.create(&title, &subject));
                if let Ok(document) = &created {
                    self.prepare(&document.id);
                }
                Event::Created(created)
            }
            Ask::Copy(document, to) => {
                let failure =
                    |error| Trouble::new(format!("Le fichier n'a pas pu être enregistré : {error}."));
                let file = self.kept().and_then(|store| store.original(&document));
                let copied = file.and_then(|file| std::fs::copy(file, &to).map_err(failure));
                Event::Copied(to, copied.map(|_| ()))
            }
            Ask::Export(text, to) => {
                let written = write_down(&to, text.as_bytes());
                Event::Copied(to, written)
            }
            Ask::Paper { title, note, text, to } => {
                // A long course takes a few seconds.
                let (closing, tell, file) = (self.closing.clone(), self.tell.clone(), to.clone());
                let thread = std::thread::Builder::new().name("papier".into()).spawn(move || {
                    let drawn = paper::pdf(&title, &note, &text);
                    let drawn = drawn
                        .map_err(|error| Trouble::new(format!("Le PDF n'a pas pu être fait : {error}.")));
                    let written = drawn.and_then(|pdf| write_down(&file, &pdf));
                    closing.unsaved.fetch_sub(1, Ordering::SeqCst);
                    tell.say(Event::Copied(file, written));
                });
                let Err(error) = thread else { return None };
                self.closing.unsaved.fetch_sub(1, Ordering::SeqCst);
                Event::Copied(to, Err(Trouble::new(error.to_string())))
            }
            Ask::Picture(wanted) => {
                let Err(trouble) = self.picture(&wanted) else { return None };
                Event::Picture(wanted, Err(trouble))
            }
            Ask::Doubts => Event::Doubts(self.kept().and_then(Store::doubts)),
            Ask::Bench(document) => {
                let answer = self.kept().and_then(|store| store.bench(&document)).map(Box::new);
                Event::Bench(document, answer)
            }
            Ask::Jot { zone, text } => {
                let trouble = self.kept().and_then(|store| store.jot(&zone, &text)).err()?;
                Event::Judged(zone, Err(trouble))
            }
            Ask::Judge { zone, verdict, text } => {
                let judged = self.kept().and_then(|store| store.judge(&zone, verdict, &text));
                if let Ok((_, Some(changed))) = &judged {
                    self.prepare(changed);
                }
                Event::Judged(zone, judged.map(|(zone, _)| Box::new(zone)))
            }
            Ask::Reopen(zone) => {
                let answer = self.kept().and_then(|store| store.reopen(&zone)).map(Box::new);
                Event::Judged(zone, answer)
            }
            Ask::Work(ticket, work) => {
                let Err(trouble) = self.work(ticket, work) else { return None };
                Event::Work(ticket, Stage::Failed(None, trouble))
            }
            // The files left aside when the window closed, by this version or a former one.
            Ask::Works => {
                let _ = self.up();
                Event::Works(Waiting::left(&self.place.profile))
            }
            Ask::ReadToday => Event::Today(self.today()),
            Ask::ReadAccess => Event::Access(self.access()),
            Ask::SaveAccess(access) => Event::AccessSaved(self.save_access(&access)),
            Ask::ResetAccess => {
                let reset = self.kept().and_then(Store::clear_access);
                Event::AccessSaved(reset.and_then(|_| self.access()))
            }
            Ask::ReadMarathons => Event::Marathons(self.kept().and_then(Store::marathons).and_then(known)),
            Ask::SaveMarathon(course) => Event::MarathonSaved(self.save_marathon(&course)),
            Ask::Library { serial, query, cursor } => {
                let more = cursor.is_some();
                Event::Library { serial, more, answer: self.library(&query, cursor) }
            }
            Ask::Change(change) => {
                let answer = self.change(&change);
                Event::Changed(change, answer)
            }
            Ask::Deck(document) => {
                let answer = self.deck(&document);
                Event::Deck(document, answer)
            }
            Ask::Open { document, strategy, shuffle } => {
                let answer = self.open(&document, &strategy, shuffle);
                Event::Opened(document, answer)
            }
            Ask::Correct(ticket, item, text) => {
                let Err(trouble) = self.correct(ticket, *item, text) else { return None };
                Event::Corrected(ticket, Err(trouble))
            }
            Ask::Act { session, action } => {
                let answer = self.act(&session, &action);
                Event::Acted(action, session, answer)
            }
            Ask::ReadLens => Event::Lenses(self.lenses()),
            Ask::ChooseLens(lens) => Event::Lenses(self.choose_lens(lens)),
            Ask::Install => {
                let Err(trouble) = self.install() else { return None };
                Event::Installed(Err(trouble))
            }
            Ask::StopInstall => {
                if let Some(stop) = held(&self.installing).as_ref() {
                    stop.store(true, Ordering::SeqCst);
                }
                return None;
            }
            Ask::Uninstall => Event::Lenses(self.uninstall()),
            Ask::ReadInterface => Event::Interface(self.kept().and_then(Store::interface).and_then(known)),
            Ask::SaveInterface(setting, on) => {
                let saved = self.kept().and_then(|store| store.save_interface(&setting.body(on)));
                Event::InterfaceSaved(setting, saved.and_then(known))
            }
            Ask::ReadReminders => Event::Reminders(self.kept().and_then(Store::reminders).and_then(known)),
            Ask::SaveReminders(patch) => {
                let saved = self.kept().and_then(|store| store.save_reminders(&patch));
                Event::RemindersSaved(saved.and_then(known))
            }
            Ask::Remind => Event::Remind(self.remind()),
            Ask::ReadProfile => Event::Profile(self.kept().and_then(Store::profile).and_then(known)),
            Ask::SaveProfile(profile) => {
                let saved = self.kept().and_then(|store| store.save_profile(&profile));
                Event::ProfileSaved(saved.and_then(known))
            }
            Ask::Upkeep(upkeep) => {
                let answer = self.upkeep(&upkeep);
                Event::Upkeep(upkeep, answer)
            }
        })
    }

    fn today(&mut self) -> Answer<Today> {
        let Day { mut today, sure } = self.kept()?.today()?;
        if !sure {
            // Without what resists the student, there is still something to propose.
            let known = self.kept()?.resisting().ok();
            today.step = known.as_ref().and_then(resisting).unwrap_or(today.step);
        }
        today.document = today.step.document.clone().and_then(|id| self.playable(&id));
        Ok(today)
    }

    /// The document, if this version can open it.
    fn playable(&mut self, id: &str) -> Option<Document> {
        let document = self.kept().and_then(|store| store.brief(id)).ok()?;
        Some(document).filter(Document::playable)
    }

    fn remind(&mut self) -> Answer<Option<Reminder>> {
        let Some(nudge) = self.kept()?.next_reminder()? else { return Ok(None) };
        let Nudge { title, body, document, subject } = nudge;
        let document = document.and_then(|id| self.playable(&id));
        Ok(Some(Reminder { title, body, document, subject }))
    }

    fn save_marathon(&mut self, course: &Course) -> Answer<Marathons> {
        let body = serde_json::to_value(course).map_err(|error| Trouble::new(error.to_string()))?;
        known(self.kept()?.save_marathon(&body)?)
    }

    fn access(&mut self) -> Answer<Saved> {
        let access = serde_json::from_value(self.kept()?.saved_access()?)
            .map_err(|error| Trouble::new(error.to_string()))?;
        Ok(Saved { access, locked: self.locked()? })
    }

    /// The key that seals those of the AI providers, kept in the folder, if this account opens it:
    /// the server was given the same one.
    fn master(&self) -> Option<Vec<u8>> {
        crate::vault::open(&self.place.profile)
    }

    /// Whether the folder holds a key the server cannot open: it then refuses everything that goes to
    /// an AI, even to one that needs no key.
    fn locked(&mut self) -> Answer<bool> {
        let master = self.master();
        self.kept()?.locked(master.as_deref())
    }

    /// The first key given here has the server start again with one that Windows protects. Nothing
    /// before that changes the keys of a folder another version may be using.
    fn save_access(&mut self, access: &Access) -> Answer<Saved> {
        let body = |access: &Access| {
            serde_json::to_value(access).map(Some).map_err(|error| Trouble::new(error.to_string()))
        };
        self.up()?;
        let keeps = crate::vault::open(&self.place.profile).is_some();
        if !keeps || self.locked()? {
            // What would be refused is refused before anything is put aside.
            self.kept()?.prepared_access(&body(&access.bare())?.unwrap_or_default())?;
            self.renew_key()?;
        }
        let master = self.master();
        self.kept()?.save_access(&body(access)?.unwrap_or_default(), master.as_deref())?;
        self.access()
    }

    /// A new key, that Windows protects, for the keys of the AI providers. Those another key sealed
    /// cannot be read any more: they are put aside in `data/recovery-backups`, as the server did.
    fn renew_key(&mut self) -> Answer<()> {
        let mut key = vec![0u8; crate::vault::SIZE];
        getrandom::fill(&mut key)
            .map_err(|error| Trouble::new(format!("Aucune clé n'a pu être tirée : {error}.")))?;
        let sealed = crate::vault::seal(&key)
            .map_err(|error| Trouble::new(format!("Windows n'a pas pu protéger la clé : {error}.")))?;
        let data = self.place.profile.join("data");
        self.kept()?.put_keys_aside(&data)?;
        crate::vault::keep(&self.place.profile, &sealed).map_err(Trouble::new)?;
        Ok(())
    }

    fn lenses(&mut self) -> Answer<Lenses> {
        let chosen = Lens::of(&self.kept()?.ocr_engine()?);
        let installed = crate::structure::installed(&self.place.profile);
        let installing = held(&self.installing).is_some();
        if !installing {
            // Left half-made by a window closed or a PC turned off in the middle.
            crate::structure::forget_unfinished(&self.place.profile);
        }
        // Chosen and taken away since, by hand: Windows reads, as the server does.
        let chosen = if installed.is_none() { Lens::Windows } else { chosen };
        Ok(Lenses { chosen, installed, installing })
    }

    fn choose_lens(&mut self, lens: Lens) -> Answer<Lenses> {
        if lens == Lens::Structure && crate::structure::installed(&self.place.profile).is_none() {
            return Err(Trouble::new("Installe d'abord PP-StructureV3."));
        }
        self.kept()?.save_ocr_engine(lens.id())?;
        self.lenses()
    }

    fn uninstall(&mut self) -> Answer<Lenses> {
        if held(&self.installing).is_some() {
            return Err(Trouble::new("Attends la fin de l'installation, ou annule-la."));
        }
        self.kept()?.save_ocr_engine(Lens::Windows.id())?;
        crate::structure::remove(&self.place.profile).map_err(Trouble::new)?;
        self.lenses()
    }

    /// Installs PP-StructureV3 by a thread of its own, given up when asked or when the window closes.
    fn install(&mut self) -> Answer<()> {
        let stopped = Arc::new(AtomicBool::new(false));
        {
            let mut installing = held(&self.installing);
            if installing.is_some() {
                return Err(Trouble::new("PP-StructureV3 est déjà en cours d'installation."));
            }
            *installing = Some(stopped.clone());
        }
        let closing = self.closing.clone();
        let stop: Stop =
            Arc::new(move || stopped.load(Ordering::SeqCst) || closing.begun.load(Ordering::SeqCst));
        // Elsewhere only to try it without downloading it all again.
        let mut sources = crate::structure::Sources::default();
        if let Some(python) = told(&self.place, "QUICKNOTE_PP_STRUCTURE_PYTHON") {
            sources.python = python;
        }
        if let Some(pip) = told(&self.place, "QUICKNOTE_PP_STRUCTURE_PIP") {
            sources.pip = pip;
        }
        sources.wheels = told(&self.place, "QUICKNOTE_PP_STRUCTURE_WHEELS").map(PathBuf::from);
        sources.models = told(&self.place, "QUICKNOTE_PP_STRUCTURE_MODELS").map(PathBuf::from);
        let (profile, code) = (self.place.profile.clone(), self.place.code.clone());
        let (installing, tell) = (self.installing.clone(), self.tell.clone());
        let thread = std::thread::Builder::new().name("pp-structure".into()).spawn(move || {
            let said = crate::structure::install(&profile, &code, &sources, &stop, &|progress| {
                tell.say(Event::Installing(progress));
            });
            *held(&installing) = None;
            let answer = match said {
                Ok(bytes) => Ok(Lenses { chosen: Lens::Windows, installed: Some(bytes), installing: false }),
                Err(crate::structure::Halt::Stopped) => {
                    Err(Trouble { code: "STOPPED".into(), text: "Installation annulée.".into() })
                }
                Err(crate::structure::Halt::Failed(text)) => Err(Trouble::new(text)),
            };
            tell.say(Event::Installed(answer));
        });
        if let Err(error) = thread {
            *held(&self.installing) = None;
            return Err(Trouble::new(error.to_string()));
        }
        Ok(())
    }

    /// Has questions written by a thread of their own, that nothing waits for: neither the answers
    /// to save meanwhile nor the window when it closes.
    fn write(&mut self, marathon: &str, wish: &Wish) -> Answer<()> {
        // One marathon's questions after the other's: none is given up for the next.
        let (writing, closing) = (self.writing.clone(), self.closing.clone());
        let stop: Stop = Arc::new(move || closing.begun.load(Ordering::SeqCst));
        let (aside, tell) = (self.aside()?, self.tell.clone());
        let (marathon, batch) = (marathon.to_string(), wish.batch_index);
        let wish = serde_json::to_value(wish).map_err(|error| Trouble::new(error.to_string()))?;
        let thread = std::thread::Builder::new().name("marathon".into()).spawn(move || {
            let _alone = writing.lock().unwrap_or_else(PoisonError::into_inner);
            let answer = aside.batch(&wish, &stop);
            tell.say(Event::Written { marathon, batch, answer });
        });
        thread.map(|_| ()).map_err(|error| Trouble::new(error.to_string()))
    }

    /// Has an answer compared with the course by a thread of its own. It only says what it found: the
    /// window keeps it, if it still waits for it.
    fn correct(&mut self, ticket: u64, item: Item, text: String) -> Answer<()> {
        let (aside, closing, tell) = (self.aside()?, self.closing.clone(), self.tell.clone());
        let stop: Stop = Arc::new(move || {
            closing.uncorrected.load(Ordering::SeqCst) >= ticket || closing.begun.load(Ordering::SeqCst)
        });
        let thread = std::thread::Builder::new().name("correction".into()).spawn(move || {
            let answer = aside.correct(&item, &text, &stop);
            if !stop() {
                tell.say(Event::Corrected(ticket, answer));
            }
        });
        thread.map(|_| ()).map_err(|error| Trouble::new(error.to_string()))
    }

    fn talk(&mut self, turn: &Turn) -> Answer<Talk> {
        #[derive(Deserialize, Default)]
        #[serde(rename_all = "camelCase", default)]
        struct History {
            conversation_id: Option<String>,
            messages: Vec<talk::Message>,
            context_control: talk::Sources,
        }
        let store = self.kept()?;
        match turn {
            Turn::Read => {}
            Turn::New => drop(store.new_chat()?),
            Turn::Open(id) => store.open_chat(id)?,
            Turn::Delete(id) => store.delete_chat(id)?,
            Turn::DeleteAll => store.delete_chats()?,
        }
        let history = History::deserialize(crate::store::history(&store.chat()?)).unwrap_or_default();
        let conversations = store.conversations()?.into_iter();
        let conversations = conversations.filter_map(|kept| talk::Conversation::deserialize(kept).ok());
        let conversations = conversations.filter(|kept| kept.message_count > 0).collect();
        let History { conversation_id: id, messages, context_control: sources } = history;
        Ok(Talk { id, messages, sources, conversations })
    }

    /// Has a message answered by a thread of its own, which the other requests do not wait for.
    fn say(&mut self, message: u64, speech: Speech) -> Answer<()> {
        let aside = self.aside()?;
        let (closing, talking, tell) = (self.closing.clone(), self.talking.clone(), self.tell.clone());
        let thread = std::thread::Builder::new().name("réponse".into()).spawn(move || {
            let _alone = talking.lock().unwrap_or_else(PoisonError::into_inner);
            let useless: Stop = Arc::new(move || {
                closing.hushed.load(Ordering::SeqCst) >= message || closing.begun.load(Ordering::SeqCst)
            });
            let last = match useless() {
                true => Word::Hushed,
                false => aside.reply(&speech, &useless, &mut |word| tell.say(Event::Said(message, word))),
            };
            tell.say(Event::Said(message, last));
        });
        thread.map(|_| ()).map_err(|error| Trouble::new(error.to_string()))
    }

    /// What a document says was changed, or not.
    fn rewritten(&mut self, document: String, saved: Answer<()>) -> Event {
        if saved.is_ok() {
            self.prepare(&document);
        }
        Event::Rewritten(document, saved)
    }

    /// Brings the search of the chat up to date with a document that changed, by a thread of its
    /// own. When that cannot be, it is caught up the next time the folder is opened.
    fn prepare(&mut self, document: &str) {
        if self.closing.begun.load(Ordering::SeqCst) {
            return;
        }
        self.foreman().prepare(document, &self.preparing);
    }

    /// What a thread needs to have the AI write apart.
    fn aside(&mut self) -> Answer<aside::Aside> {
        Ok(aside::Aside {
            profile: self.place.profile.clone(),
            zone: self.place.zone(),
            foreman: self.foreman(),
            preparing: self.preparing.clone(),
        })
    }

    /// Reads and shrinks a page by a thread of its own: a photo takes a moment, a page of a PDF is
    /// drawn first.
    fn picture(&mut self, wanted: &Wanted) -> Answer<()> {
        let (tell, wanted) = (self.tell.clone(), wanted.clone());
        let page = self.kept()?.page_to_show(&wanted.document, wanted.page);
        let program = told(&self.place, "QUICKNOTE_PDF_READER")
            .map(PathBuf::from)
            .or_else(|| std::env::current_exe().ok());
        let closing = self.closing.clone();
        let thread = std::thread::Builder::new().name("page".into()).spawn(move || {
            let stop = || closing.begun.load(Ordering::SeqCst);
            let bytes = page.and_then(|(file, pdf)| match pdf {
                false => std::fs::read(&file)
                    .map_err(|_| Trouble::new("Le fichier de ce document est introuvable.")),
                true => program
                    .as_ref()
                    .and_then(|program| crate::pdf::draw(program, &file, wanted.page, PAGE_WIDTH, &stop))
                    .ok_or_else(|| Trouble::new("Cette page ne peut pas être affichée.")),
            });
            let drawn = bytes.and_then(|bytes| {
                let drawn = picture::open(&bytes, wanted.turned, wanted.width);
                drawn.ok_or_else(|| Trouble::new("Cette page ne peut pas être affichée."))
            });
            tell.say(Event::Picture(wanted, drawn));
        });
        thread.map(|_| ()).map_err(|error| Trouble::new(error.to_string()))
    }

    /// Does something long by a thread of its own, and tells how far it is.
    fn work(&mut self, ticket: u64, work: Work) -> Answer<()> {
        let foreman = self.foreman();
        // A file this program was bringing in when its window closed: brought in again.
        let work = match work {
            Work::Follow(job) | Work::Again(job) if job.starts_with(Waiting::MARK) => {
                match Waiting::file(&self.place.profile, &job) {
                    Some(file) => Work::Import(file),
                    None => {
                        self.tell.say(Event::Work(ticket, Stage::Cancelled));
                        return Ok(());
                    }
                }
            }
            work => work,
        };
        let thread = match work {
            Work::Import(file) => {
                if let Some(files) = &self.importer
                    && files.send((ticket, file.clone())).is_ok()
                {
                    return Ok(());
                }
                let (files, queue) = channel();
                let _ = files.send((ticket, file));
                self.importer = Some(files);
                let preparing = self.preparing.clone();
                std::thread::Builder::new().name("import".into()).spawn(move || {
                    for (ticket, file) in queue {
                        foreman.import(ticket, &file, &preparing);
                    }
                })
            }
            Work::Derive(document, kind) => {
                let aside = self.aside()?;
                let format = json!(kind).as_str().unwrap_or("quiz").to_string();
                std::thread::Builder::new()
                    .name("support".into())
                    .spawn(move || aside.derive(ticket, &document, &format))
            }
            Work::Vision(document) => {
                let preparing = self.preparing.clone();
                std::thread::Builder::new()
                    .name("lecture-ia".into())
                    .spawn(move || foreman.vision(ticket, &document, &preparing))
            }
            Work::Reextract(document) => {
                let preparing = self.preparing.clone();
                std::thread::Builder::new()
                    .name("relecture".into())
                    .spawn(move || foreman.reextract(ticket, &document, &preparing))
            }
            Work::Reindex(document) => std::thread::Builder::new()
                .name("recherche".into())
                .spawn(move || foreman.reindex(ticket, &document)),
            // Begun by the server of a former version, which is not there any more.
            Work::Again(_) | Work::Follow(_) => {
                let text = "Ce traitement venait d'une ancienne version de QuickNote : relance-le depuis le document.";
                self.tell.say(Event::Work(ticket, Stage::Failed(None, Trouble::new(text))));
                return Ok(());
            }
        };
        thread.map(|_| ()).map_err(|error| Trouble::new(error.to_string()))
    }

    /// Keeps an answer of the chat in the courses, once the answer being written is: it is kept in the
    /// same conversation.
    fn keep(&mut self, message: &str) -> Answer<()> {
        let (aside, talking, tell) = (self.aside()?, self.talking.clone(), self.tell.clone());
        let id = message.to_string();
        let thread = std::thread::Builder::new().name("garder".into()).spawn(move || {
            let kept = {
                let _alone = talking.lock().unwrap_or_else(PoisonError::into_inner);
                aside.keep(&id)
            };
            tell.say(Event::Kept(id, kept));
        });
        thread.map(|_| ()).map_err(|error| Trouble::new(error.to_string()))
    }

    /// Asks something of the AI being set, from a thread of its own.
    fn mind<T: 'static>(
        &mut self,
        access: &Access,
        ask: impl FnOnce(&Model, &Stop) -> Result<T, Failure> + Send + 'static,
        event: impl FnOnce(Answer<T>) -> Event + Send + 'static,
    ) -> Answer<()> {
        let profile = self.place.profile.clone();
        let model = crate::ai::access::tried(self.kept()?, &profile, access)?;
        let (closing, tell) = (self.closing.clone(), self.tell.clone());
        let thread = std::thread::Builder::new().name("ia".into()).spawn(move || {
            let stop: Stop = Arc::new(move || closing.begun.load(Ordering::SeqCst));
            tell.say(event(ask(&model, &stop).map_err(Trouble::from)));
        });
        thread.map(|_| ()).map_err(|error| Trouble::new(error.to_string()))
    }

    fn library(&mut self, query: &Query, cursor: Option<String>) -> Answer<(Documents, Vec<Folder>)> {
        let store = self.kept()?;
        Ok((store.library(query, cursor.as_deref(), PAGE)?, store.folders()?))
    }

    fn change(&mut self, change: &Change) -> Answer<()> {
        let store = self.kept()?;
        match change {
            Change::NewFolder(name) => store.create_folder(name),
            Change::RenameFolder(id, name) => store.rename_folder(id, name),
            Change::DeleteFolder(id) => store.delete_folder(id),
            Change::Move(id, folder) => store.put_in(id, folder.as_deref()),
            Change::Delete(id) => store.delete(id),
            Change::Rename(id, name) => {
                store.rename(id, name)?;
                // The search knows it by its name too.
                self.prepare(id);
                Ok(())
            }
        }
    }

    fn deck(&mut self, document: &str) -> Answer<DeckContent> {
        let store = self.kept()?;
        let Cards { content, version, text } = store.cards(document)?;
        let sessions = known(store.sessions(document)?)?;
        let cards = known::<Option<Snapshot>>(content)?.unwrap_or_default().items;
        Ok(DeckContent { cards, sessions, version, text })
    }

    fn open(&mut self, document: &str, strategy: &Strategy, shuffle: bool) -> Answer<Session> {
        let opened = self.kept()?.open_session(document, strategy, shuffle)?;
        self.follow(opened)
    }

    fn act(&mut self, session: &str, action: &Action) -> Answer<Session> {
        let Some(revision) = self.revisions.remove(session) else {
            return Err(Trouble::new("La réponse précédente n'a pas été enregistrée."));
        };
        let moved = self.kept()?.act(session, revision, action)?;
        self.follow(moved)
    }

    /// Remembers where the session is now.
    fn follow(&mut self, session: Value) -> Answer<Session> {
        let session: Session = known(session)?;
        self.revisions.insert(session.id.clone(), session.revision);
        Ok(session)
    }

    fn upkeep(&mut self, upkeep: &Upkeep) -> Answer<Done> {
        match upkeep {
            Upkeep::Check => known(self.kept()?.health()?).map(Done::Checked),
            Upkeep::Clean => {
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct Actions {
                    orphan_files_quarantined: usize,
                    jobs_purged: usize,
                }
                #[derive(Deserialize)]
                struct Cleaned {
                    health: Health,
                    actions: Actions,
                }
                let done: Cleaned = known(self.kept()?.clean(&json!({ "confirmed": true }))?)?;
                let Actions { orphan_files_quarantined: files, jobs_purged: jobs } = done.actions;
                Ok(Done::Cleaned { files, jobs, health: done.health })
            }
            Upkeep::BackUp(to) => self.kept()?.back_up(to).map(|_| Done::BackedUp),
            Upkeep::Restore(from) => self.restore(from).map(|documents| Done::Restored { documents }),
            Upkeep::Erase => {
                // Only in a folder the server agreed to work in, and while it is stopped: it keeps
                // some of what is forgotten in mind.
                self.up()?;
                self.revisions.clear();
                self.store = None;
                halt_preparations();
                let forgotten = Store::open(&self.place.profile).and_then(|store| store.forget_everything());
                HALTED.store(false, Ordering::SeqCst);
                self.start()?;
                forgotten?;
                Ok(Done::Erased)
            }
        }
    }

    /// Returns how many documents the backup held.
    fn restore(&mut self, from: &Path) -> Answer<usize> {
        #[derive(Deserialize, Default)]
        #[serde(rename_all = "camelCase", default)]
        struct Last {
            applied: bool,
            document_count: usize,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Status {
            last_restore: Option<Last>,
        }
        File::open(from)
            .map_err(|error| Trouble::new(format!("Cette sauvegarde ne s'ouvre pas : {error}.")))?;
        // Only in a folder the server agreed to work in.
        self.up()?;
        let profile = self.place.profile.clone();
        crate::store::backup::stage(&profile, from).map_err(no_backup)?;
        // Put in place while nothing has the data open; what it replaces is kept on the side.
        self.revisions.clear();
        self.store = None;
        halt_preparations();
        crate::store::backup::apply(&profile);
        HALTED.store(false, Ordering::SeqCst);
        self.start()?;
        // What the backup holds is caught up as when the folder is opened.
        self.catch_up();
        let status: Status = known(crate::store::backup::status(&profile))?;
        let last = status.last_restore.unwrap_or_default();
        if !last.applied {
            return Err(Trouble::new(
                "La sauvegarde n'a pas pu être mise en place. Tes données sont restées comme avant.",
            ));
        }
        Ok(last.document_count)
    }

    /// The database, once the folder is open.
    fn kept(&mut self) -> Answer<&Store> {
        if self.store.is_none() {
            self.up()?;
        }
        if self.store.is_none() {
            self.store = Some(Store::open(&self.place.profile)?.within(self.place.zone()));
        }
        self.store.as_ref().ok_or_else(|| unreached(None))
    }

    /// Opens the folder, unless it is already.
    fn up(&mut self) -> Answer<()> {
        match self.lock.is_none() {
            true => self.start(),
            false => Ok(()),
        }
    }
}

/// The search preparations that have the database open, and whether they must stop at once: a
/// backup is being put in place, or everything forgotten.
static READYING: AtomicUsize = AtomicUsize::new(0);
static HALTED: AtomicBool = AtomicBool::new(false);

/// One of [`READYING`], for as long as it is held.
struct Readying;

impl Readying {
    fn begin() -> Readying {
        READYING.fetch_add(1, Ordering::SeqCst);
        Readying
    }
}

impl Drop for Readying {
    fn drop(&mut self) {
        READYING.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Stops the search preparations and waits a little for them to let the database go.
fn halt_preparations() {
    HALTED.store(true, Ordering::SeqCst);
    let begun = Instant::now();
    // A file being brought in is let finish too: its document would point to a file put away.
    let busy = || READYING.load(Ordering::SeqCst) > 0 || crate::store::Importing::count() > 0;
    while busy() && begun.elapsed() < Duration::from_secs(30) {
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Sees to a long work of the server from a thread of its own.
#[derive(Clone)]
struct Foreman {
    closing: Arc<Closing>,
    tell: Tell,
    place: Place,
}

impl Foreman {
    /// Has a document prepared for the search by a thread of its own, once more if it changed again
    /// meanwhile.
    fn prepare(&self, document: &str, preparing: &Arc<Mutex<HashMap<String, bool>>>) {
        // Changed again while it is being prepared: once more after that.
        if held(preparing).insert(document.into(), true).is_some() {
            return;
        }
        let (id, known, foreman) = (document.to_string(), preparing.clone(), self.clone());
        let thread = std::thread::Builder::new().name("recherche".into()).spawn(move || {
            loop {
                held(&known).insert(id.clone(), false);
                let before = foreman.index(&id);
                let mut known = held(&known);
                // One that was already going on may have read the former text.
                let again = before == Some(true) || known.get(&id) == Some(&true);
                if before.is_none() || !again {
                    known.remove(&id);
                    break;
                }
            }
            foreman.tell.say(Event::Prepared(id));
        });
        if thread.is_err() {
            held(preparing).remove(document);
        }
    }

    /// The places to correct found again in every document, then the search and the notions
    /// prepared for those that are behind, as the server did once started.
    fn catch_up(&self, preparing: &Arc<Mutex<HashMap<String, bool>>>) {
        // Counted among the preparations: a backup is not put in place while it has the database
        // open.
        let _open = Readying::begin();
        let gone = || self.closing.begun.load(Ordering::SeqCst) || HALTED.load(Ordering::SeqCst);
        if gone() {
            return;
        }
        let Ok(store) = Store::open(&self.place.profile).map(|store| store.within(self.place.zone())) else {
            return;
        };
        let threshold = crate::store::scan::threshold(self.told("QUICKNOTE_OCR_CORRECTION_THRESHOLD"));
        for id in store.document_ids().unwrap_or_default() {
            if gone() {
                return;
            }
            let _ = store.find_to_correct(&id, threshold);
        }
        let model = crate::search::figures::Setup::read(
            &store.access().map(|access| access.ollama_base_url).unwrap_or_default(),
            |name| self.told(name),
        )
        .model;
        let behind = store.behind(&model).unwrap_or_default();
        // The notions first: they are drawn here at once, while the search may wait for Ollama.
        for id in &behind {
            if gone() {
                return;
            }
            if let Ok(document) = store.whole(id) {
                store.project(&document, false);
            }
        }
        drop(store);
        for id in behind {
            if gone() {
                return;
            }
            // One the window is already preparing is left to it.
            if held(preparing).contains_key(&id) {
                continue;
            }
            self.index(&id);
        }
        self.tell.say(Event::CaughtUp);
    }

    /// Has a document prepared for the search here, as the server did in its queue. Says whether that
    /// had begun before, or nothing when it could not be done.
    fn index(&self, document: &str) -> Option<bool> {
        let closing = self.closing.clone();
        let stop: Stop = Arc::new(move || closing.begun.load(Ordering::SeqCst));
        self.ready(document, &stop).ok().map(|_| false)
    }

    /// Prepares a document for the search when it is asked for, and tells how it went.
    fn reindex(&self, ticket: u64, document: &str) {
        let say = |stage| self.tell.say(Event::Work(ticket, stage));
        if self.closing.gives_up(ticket) {
            return say(Stage::Cancelled);
        }
        let message = Some("Préparation de la recherche.".to_string());
        say(Stage::Going(String::new(), Progress { message, ..Progress::default() }));
        let (closing, given_up) = (self.closing.clone(), Arc::new(AtomicBool::new(false)));
        let seen = given_up.clone();
        let stop: Stop = Arc::new(move || {
            if closing.gives_up(ticket) {
                seen.store(true, Ordering::SeqCst);
            }
            seen.load(Ordering::SeqCst) || closing.begun.load(Ordering::SeqCst)
        });
        let done = self.ready(document, &stop);
        if self.closing.begun.load(Ordering::SeqCst) {
            return;
        }
        match done {
            _ if given_up.load(Ordering::SeqCst) || self.closing.gives_up(ticket) => say(Stage::Cancelled),
            Ok(said) if said["ok"] == false => {
                let told = |field: &str| said[field].as_str().unwrap_or_default().to_string();
                say(Stage::Failed(None, Trouble { code: told("code"), text: told("error") }));
            }
            Ok(_) => say(Stage::Done { document: None, next: None }),
            Err(trouble) => say(Stage::Failed(None, trouble)),
        }
    }

    /// Cuts a document into passages, has Ollama give their figures and draws what it teaches.
    /// What went wrong on the way is kept with the document, as the server keeps it.
    fn ready(&self, document: &str, stop: &Stop) -> Answer<Value> {
        let _open = Readying::begin();
        if HALTED.load(Ordering::SeqCst) {
            return Err(Trouble::new("La recherche sera préparée plus tard."));
        }
        let given = stop.clone();
        let stop: Stop = Arc::new(move || HALTED.load(Ordering::SeqCst) || given());
        let stop = &stop;
        let store = Store::open(&self.place.profile)?.within(self.place.zone());
        let saved = store.access().map(|access| access.ollama_base_url).unwrap_or_default();
        let setup = crate::search::figures::Setup::read(&saved, |name| self.told(name));
        let ollama = crate::search::figures::Ollama::with(&setup, stop);
        let mut figures = |texts: &[String]| ollama.figures(texts);
        Ok(store.make_ready(document, &setup.model, &mut figures, true))
    }

    /// A setting given to the server, else to this program.
    fn told(&self, name: &str) -> Option<String> {
        told(&self.place, name)
    }

    /// Brings a file in here, or has the server do it when it wants its OCR. The search is then
    /// prepared for it, as the server did after each import.
    fn import(&self, ticket: u64, file: &Path, preparing: &Arc<Mutex<HashMap<String, bool>>>) {
        let say = |stage| self.tell.say(Event::Work(ticket, stage));
        if self.closing.gives_up(ticket) {
            return say(Stage::Cancelled);
        }
        // Kept aside until it is in, to be taken up again if the window closes first.
        let waiting = Waiting::keep(&self.place.profile, file);
        let file = waiting.as_ref().map_or(file, |waiting| waiting.file.as_path());
        let importing = crate::store::Importing::begin();
        let message = Some("Fichier pris en compte.".to_string());
        say(Stage::Going(String::new(), Progress { message, ..Progress::default() }));
        // Asked once: the answer is kept.
        let stopped = Arc::new(AtomicBool::new(false));
        let brought = self.brought(ticket, file, &stopped);
        drop(importing);
        if self.closing.begun.load(Ordering::SeqCst) && brought.is_err() {
            // Left as it is, for the next opening.
            std::mem::forget(waiting);
            return;
        }
        drop(waiting);
        if stopped.load(Ordering::SeqCst) || self.closing.gives_up(ticket) {
            return say(Stage::Cancelled);
        }
        match brought {
            Ok(document) => {
                let id = document.id.clone();
                say(Stage::Done { document: Some(document), next: None });
                self.prepare(&id, preparing);
            }
            Err(trouble) => say(Stage::Failed(None, trouble)),
        }
    }

    fn brought(&self, ticket: u64, file: &Path, stopped: &Arc<AtomicBool>) -> Answer<Document> {
        let closing = self.closing.clone();
        let given_up = move || closing.gives_up(ticket);
        self.reading(Some(ticket), given_up, stopped, |store, read, scanner| {
            store.import(file, read, scanner)
        })
    }

    /// Reads a stored document again here, as the server did when asked to, then finds its places
    /// to correct again and writes back what the student corrected in it.
    fn reextract(&self, ticket: u64, document: &str, preparing: &Arc<Mutex<HashMap<String, bool>>>) {
        let say = |stage| self.tell.say(Event::Work(ticket, stage));
        if self.closing.gives_up(ticket) {
            return say(Stage::Cancelled);
        }
        let importing = crate::store::Importing::begin();
        let message = Some("Nouvelle extraction du document.".to_string());
        say(Stage::Going(String::new(), Progress { message, ..Progress::default() }));
        let stopped = Arc::new(AtomicBool::new(false));
        let closing = self.closing.clone();
        let given_up = move || closing.gives_up(ticket);
        let done = self.reread(Some(ticket), document, given_up, &stopped);
        drop(importing);
        if self.closing.begun.load(Ordering::SeqCst) {
            return;
        }
        match done {
            _ if stopped.load(Ordering::SeqCst) || self.closing.gives_up(ticket) => say(Stage::Cancelled),
            Ok(reread) => {
                say(Stage::Done { document: Some(reread.document), next: None });
                self.prepare(document, preparing);
            }
            Err(trouble) => say(Stage::Failed(None, trouble)),
        }
    }

    /// Reads a document again: what is read, then its places to correct.
    pub(crate) fn reread(
        &self,
        ticket: Option<u64>,
        document: &str,
        given_up: impl Fn() -> bool + Send + Sync + 'static,
        stopped: &Arc<AtomicBool>,
    ) -> Answer<crate::store::import::Reread> {
        let threshold = crate::store::scan::threshold(self.told("QUICKNOTE_OCR_CORRECTION_THRESHOLD"));
        self.reading(ticket, given_up, stopped, |store, read, scanner| {
            let reread = store.reextract(document, read, scanner)?;
            store.reread_corrections(document, threshold)?;
            Ok(reread)
        })
    }

    /// Has Gemini read a whole document here, as the server did when asked to, then finds its places
    /// to correct again and writes back what the student corrected in it.
    fn vision(&self, ticket: u64, document: &str, preparing: &Arc<Mutex<HashMap<String, bool>>>) {
        let say = |stage| self.tell.say(Event::Work(ticket, stage));
        if self.closing.gives_up(ticket) {
            return say(Stage::Cancelled);
        }
        let importing = crate::store::Importing::begin();
        let message = Some("Lecture du document avec Vision IA.".to_string());
        say(Stage::Going(String::new(), Progress { message, ..Progress::default() }));
        let stopped = Arc::new(AtomicBool::new(false));
        let closing = self.closing.clone();
        let done = self.seen(document, "", move || closing.gives_up(ticket), &stopped);
        drop(importing);
        if self.closing.begun.load(Ordering::SeqCst) {
            return;
        }
        match done {
            _ if stopped.load(Ordering::SeqCst) || self.closing.gives_up(ticket) => say(Stage::Cancelled),
            Ok(read) => {
                say(Stage::Done { document: Some(read), next: None });
                self.prepare(document, preparing);
            }
            Err(trouble) => say(Stage::Failed(None, trouble)),
        }
    }

    /// Has Gemini read a whole document, then its places to correct.
    pub(crate) fn seen(
        &self,
        document: &str,
        prompt: &str,
        given_up: impl Fn() -> bool + Send + Sync + 'static,
        stopped: &Arc<AtomicBool>,
    ) -> Answer<Document> {
        let store = Store::open(&self.place.profile)?.within(self.place.zone());
        let (closing, seen) = (self.closing.clone(), stopped.clone());
        let stop: crate::ai::wire::Stop = Arc::new(move || {
            seen.load(Ordering::SeqCst) || closing.begun.load(Ordering::SeqCst) || {
                let now = HALTED.load(Ordering::SeqCst) || given_up();
                seen.fetch_or(now, Ordering::SeqCst) || now
            }
        });
        let gemini = self.gemini(&store);
        let chosen = gemini.as_ref().map(|gemini| gemini.model.trim().to_string()).unwrap_or_default();
        let chosen = Some(chosen)
            .filter(|model| !model.is_empty())
            .or_else(|| self.told("GEMINI_MODEL").map(|model| model.trim().to_string()))
            .filter(|model| !model.is_empty())
            .unwrap_or_else(|| "gemini-3-flash-preview".into());
        let fallbacks: Vec<String> = self
            .told("GEMINI_FALLBACK_MODELS")
            .unwrap_or_default()
            .split(',')
            .map(|model| model.trim().to_string())
            .filter(|model| !model.is_empty())
            .collect();
        let fallbacks = if fallbacks.is_empty() {
            vec!["gemini-2.5-flash".to_string(), "gemini-2.5-flash-lite".to_string()]
        } else {
            fallbacks
        };
        let mut models: Vec<String> = Vec::new();
        for model in std::iter::once(chosen).chain(fallbacks) {
            if !models.contains(&model) {
                models.push(model);
            }
        }
        let reading = crate::store::scan::WholeReading {
            gemini: gemini.as_ref(),
            models,
            patience: crate::store::scan::vision_patience(
                self.told("AI_REQUEST_TIMEOUT_MS"),
                self.told("AI_VISION_TIMEOUT_MS"),
            ),
            disabled: self.vision_off(&store),
            stop,
        };
        let read = store.vision_read(document, prompt, &reading)?;
        let threshold = crate::store::scan::threshold(self.told("QUICKNOTE_OCR_CORRECTION_THRESHOLD"));
        store.reread_corrections(document, threshold)?;
        store.brief(&read.id)
    }

    /// What reads a file here, its OCR included. It stops when the window closes, when everything
    /// is being forgotten or a backup put in place, or when it is given up.
    fn reading<T>(
        &self,
        ticket: Option<u64>,
        given_up: impl Fn() -> bool + Send + Sync + 'static,
        stopped: &Arc<AtomicBool>,
        work: impl FnOnce(
            &Store,
            &dyn Fn(&[u8]) -> Option<crate::pdf::Reading>,
            &crate::store::scan::Scanner<'_>,
        ) -> Answer<T>,
    ) -> Answer<T> {
        let store = Store::open(&self.place.profile)?.within(self.place.zone());
        let library = crate::pdf::library(self.told("QUICKNOTE_PDFIUM").map(PathBuf::from), &self.place.code);
        let program =
            self.told("QUICKNOTE_PDF_READER").map(PathBuf::from).or_else(|| std::env::current_exe().ok());
        let (closing, stopped) = (self.closing.clone(), stopped.clone());
        // Also when the window closes: what the OCR reads is not left to go on alone.
        let stop: crate::ai::wire::Stop = Arc::new(move || {
            // Nor when everything is being forgotten or a backup put in place: it would write in
            // what is taken away.
            // Stopped then, it is told as stopped, not as failed.
            stopped.load(Ordering::SeqCst) || closing.begun.load(Ordering::SeqCst) || {
                let now = HALTED.load(Ordering::SeqCst) || given_up();
                stopped.fetch_or(now, Ordering::SeqCst) || now
            }
        });
        let halted = stop.clone();
        let read = |bytes: &[u8]| crate::pdf::read(program.as_ref()?, library.as_ref()?, bytes, &|| halted());
        let windows = self.told("QUICKNOTE_WINDOWS_OCR").map(PathBuf::from).or_else(|| program.clone());
        let folder = self.told("QUICKNOTE_PP_STRUCTURE_DIR").map(PathBuf::from);
        let folder = folder.unwrap_or_else(|| crate::structure::folder(&self.place.profile));
        let script = self.place.code.join("server").join("ocr_structure.py");
        let structure = crate::store::scan::Structure::in_folder(&folder, script);
        // Gemini switched off in Paramètres reads nothing, as for the server.
        let off = self.vision_off(&store);
        let setting = |name: &str| match name {
            "QUICKNOTE_DISABLE_VISION_OCR" if off => Some("1".into()),
            _ => self.told(name),
        };
        // Told only of a work the window follows.
        let told = |message: &str| {
            let Some(ticket) = ticket else { return };
            let message = Some(message.to_string());
            self.tell.say(Event::Work(
                ticket,
                Stage::Going(String::new(), Progress { message, ..Progress::default() }),
            ));
        };
        let scanner = crate::store::scan::Scanner {
            windows,
            structure: Some(structure),
            gemini: self.gemini(&store),
            setting: &setting,
            stop,
            told: &told,
        };
        work(&store, &read, &scanner)
    }

    /// Whether Gemini is not to read documents: switched off in Paramètres, or told so.
    fn vision_off(&self, store: &Store) -> bool {
        let told = self.told("QUICKNOTE_DISABLE_VISION_OCR").as_deref() == Some("1");
        told || store.saved_access().is_ok_and(|access| access["geminiVisionEnabled"] == false)
    }

    /// Gemini, when a key is given for it, to read what the OCR read badly.
    fn gemini(&self, store: &Store) -> Option<crate::store::scan::Gemini> {
        let (key, model) = crate::ai::access::gemini_key(store, &self.place.profile)?;
        let patience = self.told("AI_REQUEST_TIMEOUT_MS").and_then(|ms| ms.trim().parse::<f64>().ok());
        let patience = patience
            .filter(|ms| ms.is_finite() && *ms > 0.0)
            .map_or(90_000.0, |ms| ms.round().clamp(1_000.0, 180_000.0));
        let vision = self.told("QUICKNOTE_VISION_MODEL").filter(|model| !model.trim().is_empty());
        Some(crate::store::scan::Gemini {
            key,
            model,
            vision: vision.unwrap_or_else(|| crate::store::scan::VISION_MODEL.into()),
            address: self.gemini_address(),
            patience: Duration::from_millis(patience as u64),
        })
    }

    /// Google's, or a Gemini played on this computer by the tests: never another one, which would
    /// be given the key.
    fn gemini_address(&self) -> String {
        let played = self.told("QUICKNOTE_GEMINI_ADDRESS").map(|address| address.trim().to_string());
        let here = |address: &String| {
            let rest = address.strip_prefix("http://").unwrap_or_default();
            let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
            if host.contains('@') {
                return false;
            }
            let host = host.rsplit_once(':').map_or(host, |(host, _)| host);
            ["127.0.0.1", "localhost"].contains(&host)
        };
        played.filter(here).unwrap_or_else(|| crate::store::scan::GEMINI_ADDRESS.into())
    }
}

/// The same, from the database.
/// What the place says of that setting, or else this computer.
fn told(place: &Place, name: &str) -> Option<String> {
    // The last one counts, as for the server.
    let told = place.settings.iter().rfind(|(named, _)| *named == name);
    told.map(|(_, value)| value.clone()).or_else(|| std::env::var(name).ok())
}

fn known<T: DeserializeOwned>(value: Value) -> Answer<T> {
    serde_json::from_value(value).map_err(|_| unclear())
}

fn unclear() -> Trouble {
    Trouble::new("QuickNote a répondu quelque chose que cette version ne comprend pas.")
}

/// The server explains in English what is wrong with a file that is no archive at all.
fn no_backup(trouble: Trouble) -> Trouble {
    // What it checks itself is said in French, under a code of its own.
    if trouble.code.is_empty() || trouble.code.starts_with("BACKUP_") {
        return trouble;
    }
    Trouble { text: "Ce fichier n'est pas une sauvegarde QuickNote, ou il est abîmé.".into(), ..trouble }
}

/// What to say when the server did not say anything itself.
fn unreached(trouble: Option<Trouble>) -> Trouble {
    trouble.unwrap_or_else(|| Trouble::new("QuickNote ne répond pas. Réessaie dans un instant."))
}

/// Percent-encodes everything a part of an address may not hold.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// A file being brought in, kept aside in the profile until it is in the library: an import the
/// window closed on is taken up again at the next opening, as the server took up its own.
struct Waiting {
    folder: PathBuf,
    file: PathBuf,
}

impl Waiting {
    /// How the works list names them, beside the server's jobs.
    const MARK: &'static str = "ici:";

    fn all(profile: &Path) -> PathBuf {
        profile.join(crate::store::WAITING)
    }

    /// A copy of the file put aside, or the one already aside when it is taken up again.
    fn keep(profile: &Path, file: &Path) -> Option<Waiting> {
        let all = Waiting::all(profile);
        if let Some(folder) = file.parent().filter(|folder| folder.parent() == Some(all.as_path())) {
            return Some(Waiting { folder: folder.to_path_buf(), file: file.to_path_buf() });
        }
        let (folder, file) = Waiting::aside(profile, file, file.file_name()?)?;
        Some(Waiting { folder, file })
    }

    /// A file a former version was bringing in, put aside under its own name to be brought in
    /// here: it is found again with the others left.
    fn keep_named(profile: &Path, file: &Path, name: &str) -> bool {
        // Only its name, never a folder it would name.
        let name: String =
            name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
        let name = name.trim().trim_start_matches('.');
        !name.is_empty() && Waiting::aside(profile, file, std::ffi::OsStr::new(name)).is_some()
    }

    /// A copy of `file` in a folder of its own among those put aside, under `name`.
    fn aside(profile: &Path, file: &Path, name: &std::ffi::OsStr) -> Option<(PathBuf, PathBuf)> {
        let all = Waiting::all(profile);
        let mut name_ = [0u8; 8];
        getrandom::fill(&mut name_).ok()?;
        let named: String = name_.iter().map(|byte| format!("{byte:02x}")).collect();
        let folder = all.join(named);
        std::fs::create_dir_all(&folder).ok()?;
        let kept = folder.join(name);
        // Under another name until it is whole: a copy cut short is never taken up.
        let copying = folder.join(".copie");
        match std::fs::copy(file, &copying).and_then(|_| std::fs::rename(&copying, &kept)) {
            Ok(()) => Some((folder, kept)),
            Err(_) => {
                let _ = std::fs::remove_dir_all(&folder);
                None
            }
        }
    }

    /// The files left aside when the window closed, as works to go on with.
    fn left(profile: &Path) -> Vec<Job> {
        let Ok(folders) = std::fs::read_dir(Waiting::all(profile)) else { return Vec::new() };
        let mut left = Vec::new();
        for folder in folders.flatten().filter(|entry| entry.path().is_dir()) {
            let id = format!("{}{}", Waiting::MARK, folder.file_name().to_string_lossy());
            match Waiting::file(profile, &id) {
                Some(file) => {
                    let name = file.file_name().map(|name| name.to_string_lossy().into_owned());
                    let progress = Progress { document_name: name, ..Progress::default() };
                    let kind = "document-upload".into();
                    left.push(Job {
                        id,
                        kind,
                        status: "pending".into(),
                        progress: Some(progress),
                        ..Job::default()
                    });
                }
                // Half made: nothing to take up.
                None => {
                    let _ = std::fs::remove_dir_all(folder.path());
                }
            }
        }
        left
    }

    /// The file kept under that name, if it is still there.
    fn file(profile: &Path, id: &str) -> Option<PathBuf> {
        let name = id.strip_prefix(Waiting::MARK)?;
        if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let mut files = std::fs::read_dir(Waiting::all(profile).join(name)).ok()?.flatten();
        let file = files.next()?.path();
        let whole = file.file_name().is_some_and(|name| !name.to_string_lossy().starts_with('.'));
        (whole && file.is_file() && files.next().is_none()).then_some(file)
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_keep_what_was_typed() {
        assert_eq!(escape("dérivée & co/1"), "d%C3%A9riv%C3%A9e%20%26%20co%2F1");
    }

    /// The web app has two settings for what is one switch here.
    #[test]
    fn animations_turned_on_really_move() {
        let mut saved: Interface = serde_json::from_str(r#"{"reduceMotionEnabled":true}"#).unwrap();
        assert!(!saved.get(Setting::Animations));
        saved.set(Setting::Animations, true);
        assert!(saved.get(Setting::Animations));
        let body = Setting::Animations.body(true);
        assert_eq!(body, json!({ "interfaceAnimationsEnabled": true, "reduceMotionEnabled": false }));
        saved.set(Setting::Animations, false);
        assert!(!saved.get(Setting::Animations) && saved.get(Setting::Sea));
    }

    /// Only what the server calls them: a name it does not know would be ignored without a word.
    #[test]
    fn an_access_speaks_the_words_of_the_server() {
        let names = ["gemini", "openai", "opencode", "nvidia-nim", "ollama"];
        for name in names {
            let provider: Provider = serde_json::from_value(json!(name)).unwrap();
            assert_eq!(serde_json::to_value(provider).unwrap(), name);
        }
        let key = || Secret("made-up".into());
        let access = Access { open_ai_api_key: key(), nvidia_nim_api_key: key(), ..Access::default() };
        let body = serde_json::to_value(&access).unwrap();
        for name in [
            "geminiModel",
            "geminiApiKey",
            "openAiModel",
            "openAiBaseUrl",
            "openAiApiKey",
            "openCodeModel",
            "openCodeBaseUrl",
            "openCodeApiKey",
            "nvidiaNimModel",
            "nvidiaNimBaseUrl",
            "nvidiaNimApiKey",
            "ollamaModel",
            "ollamaBaseUrl",
            "allowPrivateProviderEndpoints",
            "provider",
            "nvidiaNimApiKeySet",
        ] {
            assert!(body.get(name).is_some(), "{name} is not in {body}");
        }
        assert_eq!(body["openAiApiKey"], "made-up");
        assert!(!format!("{access:?}").contains("made-up"), "never in a message");
        assert_eq!(serde_json::to_value(access.bare()).unwrap()["openAiApiKey"], "");
    }

    #[test]
    fn unknown_and_missing_fields_are_fine() {
        let session: Session = serde_json::from_str(
            r#"{"id":"s","revision":3,"later":1,"state":{"currentIndex":1,"ratings":{"a":"known"}}}"#,
        )
        .unwrap();
        assert_eq!((session.revision, session.state.current_index), (3, 1));
        assert_eq!(session.state.ratings["a"], Rating::Known);
    }
}
