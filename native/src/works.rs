//! What the server does on its own time: the files being brought in, the questions being made. It
//! belongs to the window, not to a screen: leaving one stops nothing.

use std::path::{Path, PathBuf};

use crate::api::{Ask, Document, Kind, Trouble};
use crate::deck::display_name;
use crate::reading::{Job, Progress, Stage, Work};

/// What can be brought in, as the server knows it.
pub const FORMATS: [&str; 16] = [
    "pdf", "txt", "md", "png", "jpg", "jpeg", "webp", "doc", "docx", "ppt", "pptx", "xls", "xlsx", "odt",
    "ods", "odp",
];
/// How many files at once, and how heavy each.
pub const MOST: usize = 12;
const HEAVIEST: u64 = 10 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    /// Sent, or behind another.
    Waiting,
    Going(Progress),
    Done(Option<Document>),
    Failed(Trouble),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Task {
    pub ticket: u64,
    pub work: Work,
    pub name: String,
    pub state: State,
    /// Its number for the server, once it has one, to take it up again.
    job: Option<String>,
    /// The file it came from, to send it again.
    file: Option<PathBuf>,
    stopping: bool,
}

impl Task {
    pub fn active(&self) -> bool {
        matches!(self.state, State::Waiting | State::Going(_))
    }

    /// Whether it was asked to stop and has not yet.
    pub fn stopping(&self) -> bool {
        self.stopping && self.active()
    }

    /// Whether it brings a file in.
    pub fn import(&self) -> bool {
        self.file.is_some() || matches!(self.work, Work::Import(_) | Work::Follow(_))
    }

    /// Whether trying again may change something.
    pub fn retries(&self) -> bool {
        matches!(&self.state, State::Failed(trouble) if trouble.code != REFUSED)
    }

    /// How far it is, in words.
    pub fn says(&self) -> String {
        match &self.state {
            _ if self.stopping && self.active() => "Arrêt en cours…".into(),
            State::Waiting => "En attente".into(),
            State::Going(progress) => match (progress.current_page, progress.total_pages) {
                (Some(page), Some(pages)) if pages > 1 => format!("Lecture de la page {page} sur {pages}"),
                _ => {
                    let said = progress.message.as_deref().filter(|said| !said.is_empty());
                    said.unwrap_or("En cours…").trim_end_matches('.').into()
                }
            },
            State::Done(_) => "Terminé".into(),
            State::Failed(trouble) => trouble.text.clone(),
        }
    }

    /// How much of it is done, when its pages are counted.
    pub fn share(&self) -> Option<f32> {
        let State::Going(progress) = &self.state else { return None };
        let (page, pages) = (progress.current_page? as f32, progress.total_pages? as f32);
        (pages > 1.0).then(|| (page / pages).clamp(0.0, 1.0))
    }
}

/// What changed because of a work that ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum News {
    /// There are other documents now, or they are not what they were.
    Library,
    /// That document was read again, or is ready for the search again.
    Document(String),
}

/// This file was refused before it was sent.
const REFUSED: &str = "REFUSED_HERE";

#[derive(Default)]
pub struct Works {
    tasks: Vec<Task>,
    /// What the server goes on with after a file, which nobody asked for: its end is only news.
    quiet: Vec<u64>,
    last: u64,
    /// How many files came in since there was none to wait for.
    added: usize,
    asks: Vec<Ask>,
    dropped: Vec<u64>,
    /// What to say once, wherever the person is, and whether it went well.
    notices: Vec<(String, bool)>,
}

impl Works {
    pub fn take_asks(&mut self) -> Vec<Ask> {
        std::mem::take(&mut self.asks)
    }

    /// What is not wanted any more.
    pub fn take_dropped(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.dropped)
    }

    pub fn take_notices(&mut self) -> Vec<(String, bool)> {
        std::mem::take(&mut self.notices)
    }

    /// The files being brought in, and those that could not be.
    pub fn imports(&self) -> Vec<Task> {
        self.tasks.iter().filter(|task| task.import()).cloned().collect()
    }

    /// Puts away the files that came in: they are in the list now.
    pub fn tidy(&mut self) {
        self.tasks.retain(|task| !(task.import() && matches!(task.state, State::Done(_))));
    }

    pub fn find(&self, work: &Work) -> Option<&Task> {
        self.tasks.iter().find(|task| task.work == *work)
    }

    fn begin(&mut self, work: Work) -> u64 {
        self.last += 1;
        self.asks.push(Ask::Work(self.last, work));
        self.last
    }

    fn add(&mut self, work: Work, name: String, file: Option<PathBuf>) {
        let ticket = self.begin(work.clone());
        let state = State::Waiting;
        self.tasks.push(Task { ticket, work, name, state, job: None, file, stopping: false });
    }

    /// Asks for something about a document, unless it is already being done.
    pub fn ask(&mut self, work: Work) {
        if self.find(&work).is_some_and(Task::active) {
            return;
        }
        self.tasks.retain(|task| task.work != work);
        self.add(work, String::new(), None);
    }

    /// Brings files in. What cannot be is said at once, with its reason.
    pub fn import(&mut self, files: &[PathBuf]) {
        if files.len() > MOST {
            self.notices.push((format!("{MOST} fichiers à la fois : les autres n'ont pas été pris"), false));
        }
        for file in files.iter().take(MOST) {
            let name = file.file_name().unwrap_or_default().to_string_lossy().to_string();
            match refused(file) {
                None => self.add(Work::Import(file.clone()), name, Some(file.clone())),
                Some(text) => {
                    self.last += 1;
                    let trouble = Trouble { code: REFUSED.into(), text: text.into() };
                    let (ticket, work) = (self.last, Work::Import(file.clone()));
                    let state = State::Failed(trouble);
                    let file = Some(file.clone());
                    self.tasks.push(Task { ticket, work, name, state, job: None, file, stopping: false });
                }
            }
        }
    }

    /// Goes on with what the server was doing when it was last closed.
    pub fn found(&mut self, jobs: Vec<Job>) {
        for job in jobs.into_iter().filter(|job| job.kind == "document-upload") {
            if self.tasks.iter().all(|task| task.job.as_ref() != Some(&job.id)) {
                let name = job.progress.and_then(|progress| progress.document_name);
                self.add(Work::Follow(job.id), name.unwrap_or_else(|| "Document".into()), None);
            }
        }
    }

    pub fn told(&mut self, ticket: u64, stage: Stage) -> Option<News> {
        if let Some(at) = self.quiet.iter().position(|quiet| *quiet == ticket) {
            if matches!(stage, Stage::Going(..)) {
                return None;
            }
            self.quiet.remove(at);
            return Some(News::Library);
        }
        let at = self.tasks.iter().position(|task| task.ticket == ticket)?;
        let task = &mut self.tasks[at];
        let news = match stage {
            Stage::Going(job, progress) => {
                task.job = Some(job).filter(|job| !job.is_empty());
                task.state = State::Going(progress);
                return None;
            }
            Stage::Done { document, next } => {
                let import = task.import();
                let news = match &task.work {
                    Work::Reextract(id) | Work::Reindex(id) | Work::Vision(id) => News::Document(id.clone()),
                    _ => News::Library,
                };
                let name = document.as_ref().map(|document| display_name(&document.name));
                let said = match (&task.work, name) {
                    (Work::Derive(..), Some(name)) => Some(format!("« {name} » est prêt dans tes cours")),
                    (Work::Reextract(_) | Work::Vision(_), _) => Some("Le document a été relu".into()),
                    (Work::Reindex(_), _) => Some("La recherche est à jour".into()),
                    _ => None,
                };
                self.notices.extend(said.map(|said| (said, true)));
                task.state = State::Done(document);
                self.added += usize::from(import);
                if let Some(next) = next {
                    let ticket = self.begin(Work::Follow(next));
                    self.quiet.push(ticket);
                }
                Some(news)
            }
            Stage::Failed(job, mut trouble) => {
                if trouble.code == "VISION_NOT_CONFIGURED" {
                    trouble.text = "Il faut une clé Gemini : ajoute-la dans Paramètres, \
                                    Intelligence artificielle"
                        .into();
                }
                let said = match task.import() {
                    true => format!("« {} » n'a pas pu être importé", task.name),
                    false => trouble.text.clone(),
                };
                self.notices.push((said, false));
                task.job = job;
                task.state = State::Failed(trouble);
                // Why is kept with the document.
                match &task.work {
                    Work::Reindex(id) => Some(News::Document(id.clone())),
                    _ => None,
                }
            }
            Stage::Cancelled => {
                self.tasks.remove(at);
                None
            }
        };
        if self.added > 0 && !self.tasks.iter().any(|task| task.import() && task.active()) {
            let added = std::mem::take(&mut self.added);
            let said = match added {
                1 => "Document ajouté à tes cours".into(),
                _ => format!("{added} documents ajoutés à tes cours"),
            };
            self.notices.push((said, true));
        }
        news
    }

    /// Stops a work, or puts away one that failed.
    pub fn leave(&mut self, ticket: u64) {
        let Some(at) = self.tasks.iter().position(|task| task.ticket == ticket) else { return };
        if self.tasks[at].active() {
            self.tasks[at].stopping = true;
            self.dropped.push(ticket);
        } else {
            self.tasks.remove(at);
        }
    }

    pub fn retry(&mut self, ticket: u64) {
        let Some(at) = self.tasks.iter().position(|task| task.ticket == ticket) else { return };
        // Where the server left it, or else from the file again.
        let work = match (&self.tasks[at].job, &self.tasks[at].file) {
            (Some(job), _) => Work::Again(job.clone()),
            (None, Some(file)) => Work::Import(file.clone()),
            (None, None) => self.tasks[at].work.clone(),
        };
        let ticket = self.begin(work);
        let task = &mut self.tasks[at];
        (task.ticket, task.state, task.job) = (ticket, State::Waiting, None);
    }
}

/// Questions or cards made of a document.
pub fn derive(document: &str, kind: Kind) -> Work {
    Work::Derive(document.into(), kind)
}

/// Why a file cannot be brought in.
fn refused(file: &Path) -> Option<&'static str> {
    let format = file.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    if file.is_dir() {
        return Some("C'est un dossier : choisis les fichiers qu'il contient.");
    }
    if !FORMATS.contains(&format.as_str()) {
        return Some(
            "Ce format n'est pas accepté : il faut un PDF, une image, un texte ou un fichier Office.",
        );
    }
    match std::fs::metadata(file) {
        Ok(known) if known.len() > HEAVIEST => Some("Ce fichier dépasse 10 Mo."),
        Ok(known) if known.len() == 0 => Some("Ce fichier est vide."),
        Ok(_) => None,
        Err(_) => Some("Ce fichier ne s'ouvre pas."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(text: &str) -> Trouble {
        Trouble { code: String::new(), text: text.into() }
    }

    fn works() -> (Works, PathBuf) {
        // One file for each test: they run side by side, and one deletes its own.
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let at = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let file = std::env::temp_dir().join(format!("quicknote-works-{}-{at}.md", std::process::id()));
        std::fs::write(&file, "# Cours").unwrap();
        (Works::default(), file)
    }

    #[test]
    fn a_file_comes_in_and_is_prepared_quietly() {
        let (mut works, file) = works();
        works.import(std::slice::from_ref(&file));
        assert_eq!(works.take_asks(), [Ask::Work(1, Work::Import(file.clone()))]);
        let pages = Progress { current_page: Some(2), total_pages: Some(8), ..Progress::default() };
        assert_eq!(works.told(1, Stage::Going("j".into(), pages)), None);
        let task = &works.imports()[0];
        assert_eq!((task.says().as_str(), task.share()), ("Lecture de la page 2 sur 8", Some(0.25)));
        let done = Stage::Done { document: Some(Document::default()), next: Some("r".into()) };
        assert_eq!(works.told(1, done), Some(News::Library));
        assert!(matches!(works.imports()[0].state, State::Done(Some(_))), "to be opened from its line");
        works.tidy();
        assert!(works.imports().is_empty() && works.take_notices()[0].0.starts_with("Document ajouté"));
        assert_eq!(works.take_asks(), [Ask::Work(2, Work::Follow("r".into()))]);
        assert_eq!(works.told(2, Stage::Going("r".into(), Progress::default())), None);
        // Even a search that could not be prepared changes what its line says.
        assert_eq!(works.told(2, Stage::Failed(None, failed("non"))), Some(News::Library));
        assert!(works.imports().is_empty());
    }

    #[test]
    fn what_failed_is_taken_up_where_it_was_left() {
        let (mut works, file) = works();
        works.import(std::slice::from_ref(&file));
        works.told(1, Stage::Failed(Some("j".into()), failed("Illisible.")));
        assert!(works.imports()[0].retries() && works.imports()[0].says() == "Illisible.");
        works.take_asks();
        works.retry(1);
        assert_eq!(works.take_asks(), [Ask::Work(2, Work::Again("j".into()))]);
        assert!(works.imports()[0].active(), "still the import of a file");
        // Never received by the server: sent again.
        works.told(2, Stage::Failed(None, failed("QuickNote ne répond pas.")));
        works.retry(2);
        assert_eq!(works.take_asks(), [Ask::Work(3, Work::Import(file))]);
        works.leave(3);
        assert_eq!((works.take_dropped(), works.imports()[0].says().as_str()), (vec![3], "Arrêt en cours…"));
        assert_eq!(works.told(3, Stage::Cancelled), None);
        assert!(works.imports().is_empty() && works.take_notices().iter().all(|(_, well)| !well));
    }

    /// A document read again here, or by Gemini, has no number of the server: asked again as it was,
    /// it is done here again.
    #[test]
    fn what_failed_here_is_asked_again_as_it_was() {
        let (mut works, _) = works();
        for work in [Work::Reextract("d".into()), Work::Vision("d".into())] {
            works.ask(work.clone());
            let [Ask::Work(ticket, _)] = works.take_asks()[..] else { panic!("one ask") };
            // Begun here, without a number of the server.
            works.told(ticket, Stage::Going(String::new(), Default::default()));
            works.told(ticket, Stage::Failed(None, failed("Gemini ne répond pas.")));
            assert!(works.find(&work).unwrap().retries());
            works.retry(ticket);
            assert_eq!(works.take_asks(), [Ask::Work(ticket + 1, work.clone())]);
            assert!(works.find(&work).unwrap().active());
        }
    }

    /// What went wrong is kept with the document: it is read again to say so.
    #[test]
    fn a_search_that_could_not_be_prepared_is_not_said_up_to_date() {
        let mut works = Works::default();
        let work = Work::Reindex("d".into());
        works.ask(work.clone());
        let news = works.told(1, Stage::Failed(None, failed("Ollama ne répond pas.")));
        assert_eq!(news, Some(News::Document("d".into())));
        assert_eq!(works.take_notices(), [("Ollama ne répond pas.".into(), false)]);
        works.retry(1);
        assert_eq!(works.told(2, Stage::Done { document: None, next: None }), news);
        assert_eq!(works.take_notices(), [("La recherche est à jour".into(), true)]);
    }

    #[test]
    fn what_cannot_come_in_says_why_and_is_not_sent() {
        let (mut works, file) = works();
        let other = file.with_extension("exe");
        works.import(&[other, std::env::temp_dir(), file.with_extension("absent.pdf")]);
        assert!(works.take_asks().is_empty());
        let says: Vec<_> = works.imports().iter().map(Task::says).collect();
        assert!(says[0].contains("format") && says[1].contains("dossier") && says[2].contains("ouvre"));
        assert!(works.imports().iter().all(|task| !task.retries()));
        works.leave(1);
        assert_eq!(works.imports().len(), 2);
        works.import(&vec![file; 13]);
        assert_eq!((works.take_asks().len(), works.take_notices().len()), (12, 1));
    }

    #[test]
    fn the_same_thing_is_not_asked_twice() {
        let mut works = Works::default();
        let work = derive("d", Kind::Quiz);
        works.ask(work.clone());
        works.ask(work.clone());
        assert_eq!(works.take_asks().len(), 1);
        works.told(1, Stage::Done { document: None, next: None });
        works.ask(work.clone());
        assert_eq!(works.take_asks().len(), 1);
        assert!(works.find(&work).unwrap().active() && works.imports().is_empty());
    }
}
