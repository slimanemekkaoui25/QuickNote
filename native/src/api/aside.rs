//! What the AI writes here and not on the server any more: the answers of the chat, the batches of a
//! marathon and the supports made from a course. Each by a thread of its own, with its own way into
//! the folder. The server still reads documents again and prepares them for the search.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Document, Foreman, GLANCE, Item, Mark, Provider, Trouble};
use crate::ai::Model;
use crate::ai::wire::Stop;
use crate::answer::{Means, answer, batch, derive};
use crate::reading::{Progress, Stage};
use crate::search::meaning::Meaning;
use crate::store::{Store, chat_name};
use crate::talk::{Failure, Message, Speech, Word};
use crate::writing::essays::judged;

/// Where Ollama is when nothing else is said.
const OLLAMA: &str = "http://localhost:11434";

/// All a thread needs to answer apart.
#[derive(Clone)]
pub(super) struct Aside {
    pub(super) profile: PathBuf,
    pub(super) zone: jiff::tz::TimeZone,
    pub(super) foreman: Foreman,
    pub(super) preparing: Arc<Mutex<HashMap<String, bool>>>,
}

fn sure<T>(kept: Result<T, Trouble>) -> Result<T, Failure> {
    kept.map_err(|trouble| Failure::from(Some(trouble)))
}

fn aborted() -> Failure {
    Failure {
        code: "AI_REQUEST_ABORTED".into(),
        status: 499,
        text: "Génération annulée avant la sauvegarde.".into(),
        ..Failure::default()
    }
}

impl Aside {
    fn store(&self) -> Result<Store, Failure> {
        sure(Store::open(&self.profile)).map(|store| store.within(self.zone.clone()))
    }

    /// The AI chosen in Paramètres.
    fn model(&self, store: &Store) -> Result<Model, Failure> {
        sure(crate::ai::access::saved(store, &self.profile))
    }

    /// The small AI that reads meanings: Ollama, where Paramètres says it is.
    fn meaning(store: &Store, stop: &Stop) -> Meaning {
        let address = store.access().map(|access| access.ollama_base_url).unwrap_or_default();
        let address = match address.trim() {
            "" => OLLAMA,
            address => address,
        };
        Meaning::new(address, stop)
    }

    /// Has the server prepare a new document for the search.
    fn prepare(&self, document: &str) {
        self.foreman.prepare(document, &self.preparing);
    }

    /// What a message comes to, told as it comes; the last word is given back.
    pub(super) fn reply(&self, speech: &Speech, stop: &Stop, tell: &mut dyn FnMut(Word)) -> Word {
        match self.replied(speech, stop, tell) {
            Ok(message) => Word::Done(Box::new(message)),
            Err(_) if stop() => Word::Hushed,
            Err(failure) => Word::Failed(failure),
        }
    }

    fn replied(&self, speech: &Speech, stop: &Stop, tell: &mut dyn FnMut(Word)) -> Result<Message, Failure> {
        let store = self.store()?;
        if speech.fresh {
            sure(store.new_chat())?;
        }
        let model = self.model(&store)?;
        let mut meaning = Aside::meaning(&store, stop);
        // Pages are read as pictures by Gemini, whichever AI answers.
        let seeing = matches!(store.sealed(Provider::Gemini), Ok(Some(_)));
        let mut reread = |id: &str, looking: Option<&str>| self.reread(id, looking, stop);
        let mut means =
            Means { store: &store, model: &model, meaning: &mut meaning, stop, seeing, reread: &mut reread };
        // What comes faster than the eye follows is passed on together.
        let (mut words, mut told) = (String::new(), Instant::now());
        let mut heard = |word: Word| match word {
            Word::More(more) => {
                words.push_str(&more);
                if told.elapsed() >= GLANCE {
                    told = Instant::now();
                    tell(Word::More(std::mem::take(&mut words)));
                }
            }
            word => {
                if !words.is_empty() {
                    tell(Word::More(std::mem::take(&mut words)));
                }
                tell(word);
            }
        };
        let request = format!("native-{}", chat_name());
        let answered = answer(&mut means, speech, &request, &mut heard);
        if !words.is_empty() {
            tell(Word::More(words));
        }
        let answered = answered?;
        for document in &answered.saved {
            self.prepare(document);
        }
        Ok(answered.message)
    }

    /// Reads a document again here, by its text or as pictures by Gemini, and waits until it is.
    /// What went wrong on the way leaves the document as it was, as the server's work did; only what
    /// the server refused before beginning is told: Gemini not to be used, or a course made here.
    fn reread(&self, document: &str, looking: Option<&str>, stop: &Stop) -> Result<(), Failure> {
        let foreman = &self.foreman;
        let (given, stopped) = (stop.clone(), Arc::new(AtomicBool::new(false)));
        let importing = crate::store::Importing::begin();
        let done = match looking {
            None => foreman.reread(None, document, move || given(), &stopped).map(|_| ()),
            Some(query) => foreman.seen(document, query, move || given(), &stopped).map(|_| ()),
        };
        drop(importing);
        if stop() || stopped.load(Ordering::SeqCst) {
            return Err(aborted());
        }
        match done {
            Ok(()) => self.prepare(document),
            Err(trouble)
                if ["VISION_DISABLED", "VISION_NOT_CONFIGURED", "OCR_NOT_APPLICABLE"]
                    .contains(&trouble.code.as_str()) =>
            {
                return Err(Failure::from(Some(trouble)));
            }
            Err(_) => {}
        }
        Ok(())
    }

    /// Keeps an answer of the chat in the courses: the document, as the courses show it.
    pub(super) fn keep(&self, message: &str) -> Result<Document, Trouble> {
        let store = self.store()?;
        let mut chat = store.chat()?;
        let (created, document) = store.keep_message(&mut chat, message)?;
        if created {
            self.prepare(&text_of(&document["id"]));
        }
        shown(&document)
    }

    /// The next batch of a marathon: the questions or the cards.
    pub(super) fn batch(&self, wish: &Value, stop: &Stop) -> Result<Vec<Value>, Trouble> {
        let store = self.store()?;
        let model = self.model(&store)?;
        let mut meaning = Aside::meaning(&store, stop);
        let done = batch(&store, &model, &mut meaning, stop, wish)?;
        Ok(done["items"].as_array().cloned().unwrap_or_default())
    }

    /// What became of each point expected in a written answer.
    pub(super) fn correct(&self, item: &Item, text: &str, stop: &Stop) -> Result<Vec<Mark>, Trouble> {
        let model = self.model(&self.store()?)?;
        Ok(judged(&model, item, text, stop)?)
    }

    /// Makes questions or cards of a course, and tells how far it is under this ticket.
    pub(super) fn derive(&self, ticket: u64, document: &str, format: &str) {
        let closing = self.foreman.closing.clone();
        let say = |stage| self.foreman.tell.say(super::Event::Work(ticket, stage));
        // Given up once is given up for good.
        let given_up = Arc::new(AtomicBool::new(false));
        let stop: Stop = Arc::new(move || {
            if closing.gives_up(ticket) {
                given_up.store(true, Ordering::SeqCst);
            }
            given_up.load(Ordering::SeqCst) || closing.begun.load(Ordering::SeqCst)
        });
        if stop() {
            return say(Stage::Cancelled);
        }
        let message = match format {
            "flashcards" => "Création des flashcards depuis le cours.",
            "written" => "Création des questions écrites depuis le cours.",
            _ => "Création du QCM depuis le cours.",
        };
        say(Stage::Going(String::new(), Progress { message: Some(message.into()), ..Progress::default() }));
        let made = self.store().and_then(|store| {
            let model = self.model(&store)?;
            derive(&store, &model, &stop, document, &json!({ "format": format }))
        });
        match made {
            Err(_) if stop() => say(Stage::Cancelled),
            Err(failure) => say(Stage::Failed(None, failure.into())),
            Ok(kept) => {
                self.prepare(&text_of(&kept["id"]));
                say(Stage::Done { document: Document::deserialize(&kept).ok(), next: None });
            }
        }
    }
}

fn text_of(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

fn shown(document: &Value) -> Result<Document, Trouble> {
    Document::deserialize(document).map_err(|error| Trouble::new(error.to_string()))
}
