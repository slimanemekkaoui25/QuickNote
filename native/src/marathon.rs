//! The marathon: questions or cards on a subject, three at a time, until the person stops. The next
//! ones are written while the last ones are being answered.

use std::time::{Duration, Instant};

use cpui::Color;
use serde_json::Value;

use crate::api::{Answered, Ask, Course, Difficulty, Item, Kind, Marathons, Trouble, Wish};
use crate::board::{Board, Did};
use crate::look;
use crate::table::{Table, Way};

/// How many questions are written at a time.
pub const BATCH: usize = 3;
/// The most the server keeps in one marathon.
const MOST: usize = 600;
/// How many questions asked are named to the AI, for it not to ask them again.
const SEEN: usize = 50;
/// How often the time spent is saved when nothing else is.
const CHECKPOINT: Duration = Duration::from_secs(15);

/// What the next marathon is about.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Form {
    pub kind: Kind,
    pub subject: String,
    pub topic: String,
    pub difficulty: Difficulty,
}

impl Form {
    fn of(course: &Course) -> Form {
        let (subject, topic) = (course.subject.clone(), course.topic.clone());
        Form { kind: course.kind, subject, topic, difficulty: course.difficulty }
    }

    pub fn ready(&self) -> bool {
        !self.subject.trim().is_empty() && !self.topic.trim().is_empty()
    }
}

#[derive(Default)]
pub struct Marathon {
    pub form: Form,
    /// What the server keeps. `None` until it was read.
    kept: Option<Marathons>,
    /// Why the questions could not be written, or the last progress not saved.
    trouble: Option<String>,
    unsaved: Option<String>,
    /// The marathon left unfinished goes on as soon as it is read.
    wanted: bool,
    /// The page about the AI was asked for.
    pub(crate) to_the_ai: bool,
    /// How many saves the server has not answered: until then this window knows better.
    saving: usize,
    /// The questions being written: for which marathon, and which batch.
    writing: Option<(String, usize)>,
    pub(crate) run: Option<Run>,
    asks: Vec<Ask>,
}

/// The marathon on screen.
pub struct Run {
    pub(crate) course: Course,
    pub(crate) items: Vec<Item>,
    /// The time spent before this one was taken up, and since when it goes on.
    before: u64,
    pub(crate) since: Instant,
    pub(crate) flipped: bool,
    pub(crate) board: Board,
    pub(crate) table: Table,
    saved: Instant,
}

impl Run {
    fn new(course: Course, items: Vec<Item>) -> Run {
        let now = Instant::now();
        Run {
            before: course.elapsed_seconds,
            course,
            items,
            since: now,
            flipped: false,
            board: Board::default(),
            table: Table::default(),
            saved: now,
        }
    }

    pub fn course(&self) -> &Course {
        &self.course
    }

    pub fn flipped(&self) -> bool {
        self.flipped
    }

    pub fn elapsed(&self) -> u64 {
        self.before + self.since.elapsed().as_secs()
    }

    fn last(&self) -> bool {
        self.course.current_index + 1 >= self.items.len()
    }

    fn item(&self) -> Option<&Item> {
        self.items.get(self.course.current_index)
    }

    /// The answer to the question on screen, and whether it was right once corrected.
    pub fn answer(&self) -> (Option<usize>, Option<bool>) {
        let Some(item) = self.item() else { return (None, None) };
        let Some(answer) = self.course.answers.get(&item.id) else { return (None, None) };
        let selected = item.choices.iter().position(|choice| choice.id == answer.selected_choice_id);
        (selected, answer.validated.then_some(answer.correct))
    }

    fn select(&mut self, choice: usize) -> bool {
        let (selected, mark) = self.answer();
        let Some(item) = self.items.get(self.course.current_index) else { return false };
        let Some(chosen) = item.choices.get(choice) else { return false };
        if mark.is_some() || selected == Some(choice) {
            return false;
        }
        let answer = Answered { selected_choice_id: chosen.id.clone(), ..Answered::default() };
        self.course.answers.insert(item.id.clone(), answer);
        self.board.picked();
        true
    }

    fn validate(&mut self) -> bool {
        let Some(item) = self.items.get(self.course.current_index) else { return false };
        let answer = self.course.answers.get_mut(&item.id);
        let Some(answer) = answer.filter(|answer| !answer.validated) else { return false };
        answer.validated = true;
        answer.correct = answer.selected_choice_id == item.correct_choice_id;
        self.board.judged(answer.correct);
        true
    }

    /// Turns the card over. Returns whether its answer was seen for the first time.
    fn flip(&mut self) -> bool {
        let Some(id) = self.item().map(|item| item.id.clone()) else { return false };
        self.flipped = !self.flipped;
        let fresh = self.flipped && !self.course.revealed_ids.contains(&id);
        if fresh {
            self.course.revealed_ids.push(id);
        }
        fresh
    }

    /// Goes to the next question, which must be there.
    fn turn(&mut self, animations: bool) {
        if animations && self.course.kind == Kind::Flashcards {
            self.table.leave(self.flipped, Way::Up);
        }
        self.course.current_index += 1;
        self.flipped = false;
        self.table.renew();
        self.board.turned(1.0);
        let index = self.course.current_index;
        self.course.ready_batch_index =
            self.course.ready_batch_index.filter(|batch| index < batch.saturating_sub(1) * BATCH);
    }
}

/// What this window shows of the questions. `None` if one cannot be answered.
fn readable(kind: Kind, items: &[Value]) -> Option<Vec<Item>> {
    let read = |value: &Value| {
        let item: Item = serde_json::from_value(value.clone()).ok()?;
        let whole = match kind {
            Kind::Quiz => item.choices.iter().any(|choice| choice.id == item.correct_choice_id),
            Kind::Flashcards => !item.front.is_empty() && !item.back.is_empty(),
            Kind::Written => false,
        };
        (whole && !item.id.is_empty()).then_some(item)
    };
    items.iter().map(read).collect()
}

/// Adds the questions just written to a marathon.
fn extend(course: &mut Course, batch: usize, items: Vec<Value>) {
    for item in items {
        if course.items.iter().all(|known| known["id"] != item["id"]) {
            course.items.push(item);
        }
    }
    course.next_batch_index = course.next_batch_index.max(batch + 1);
    course.ready_batch_index = (batch > 1).then_some(batch);
}

/// The last questions asked, on one line each.
fn seen(items: &[Item]) -> Vec<String> {
    let prompt = |item: &Item| {
        let text = if item.question.is_empty() { &item.front } else { &item.question };
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    items[items.len().saturating_sub(SEEN)..].iter().map(prompt).filter(|text| !text.is_empty()).collect()
}

const LOCKED: &str = "Ta clé d'IA ne peut pas être lue ici : colle-la à nouveau dans les Paramètres.";
const KEYLESS: &str = "Aucune IA n'est prête : il manque sa clé. Ajoute-la dans les Paramètres.";

/// What to tell the person when no question could be written.
fn explain(trouble: Trouble) -> String {
    match trouble.code.as_str() {
        "SECRET_DECRYPTION_FAILED" | "INVALID_ENCRYPTED_SECRET" => LOCKED.into(),
        "MISSING_AI_CONFIG" => KEYLESS.into(),
        code if code.starts_with("MISSING_") && code.ends_with("_API_KEY") => KEYLESS.into(),
        _ => trouble.text,
    }
}

impl Marathon {
    pub fn refresh(&mut self) {
        self.wanted = false;
        self.asks.push(Ask::ReadMarathons);
    }

    pub fn take_asks(&mut self) -> Vec<Ask> {
        std::mem::take(&mut self.asks)
    }

    /// Goes straight on with the marathon left unfinished, which the server says where it is.
    pub fn take_up(&mut self) {
        self.refresh();
        (self.kept, self.wanted) = (None, true);
    }

    /// To be called while the marathon is on screen.
    pub fn go_on(&mut self) {
        if self.wanted && self.kept.is_some() {
            self.wanted = false;
            self.resume();
        }
    }

    /// Prepares a marathon on this, for the person to start.
    pub fn suggest(&mut self, subject: String, topic: String) {
        self.form = Form { subject, topic, ..Form::default() };
        self.refresh();
    }

    pub fn run(&self) -> Option<&Run> {
        self.run.as_ref()
    }

    pub fn kept(&self) -> Option<&Marathons> {
        self.kept.as_ref()
    }

    pub fn trouble(&self) -> Option<&str> {
        self.trouble.as_deref()
    }

    /// Whether the page about the AI is where this gets solved.
    pub fn keyless(&self) -> bool {
        self.trouble().is_some_and(|text| [LOCKED, KEYLESS].contains(&text))
    }

    pub fn unsaved(&self) -> Option<&str> {
        self.unsaved.as_deref()
    }

    /// What went wrong, the most pressing first.
    pub fn notice(&self) -> Option<(String, Color)> {
        let unsaved = self.unsaved.as_ref().map(|text| (text.clone(), look::UNSURE));
        self.trouble.as_ref().map(|text| (text.clone(), look::BAD)).or(unsaved)
    }

    /// Whether more questions are being written for the marathon on screen.
    pub fn waiting(&self) -> bool {
        self.run.as_ref().zip(self.writing.as_ref()).is_some_and(|(run, (id, _))| run.course.id == *id)
    }

    /// What the button that goes on says, and whether it can.
    pub fn onward(&self, ready: &'static str) -> (&'static str, bool) {
        let last = self.run.as_ref().is_some_and(Run::last);
        match (last && self.waiting(), last && self.trouble.is_some()) {
            (true, _) => ("Préparation…", false),
            (_, true) => ("Réessayer", true),
            _ => (ready, true),
        }
    }

    pub fn read(&mut self, answer: Result<Marathons, Trouble>) {
        match answer {
            Ok(kept) => {
                if self.kept.is_none()
                    && self.form == Form::default()
                    && let Some(course) = &kept.active_session
                {
                    self.form = Form::of(course);
                }
                self.unsaved = None;
                self.keep(kept);
            }
            Err(trouble) => {
                self.unsaved = Some(trouble.text);
                self.kept.get_or_insert_default();
            }
        }
    }

    pub fn saved(&mut self, answer: Result<Marathons, Trouble>) {
        self.saving = self.saving.saturating_sub(1);
        match answer {
            Ok(kept) => {
                self.unsaved = None;
                self.keep(kept);
            }
            Err(trouble) => self.unsaved = Some(trouble.text),
        }
    }

    fn keep(&mut self, kept: Marathons) {
        if self.saving == 0 {
            self.kept = Some(kept);
        }
    }

    /// Questions came, or not. They may be for a marathon stopped meanwhile.
    pub fn written(&mut self, marathon: &str, batch: usize, answer: Result<Vec<Value>, Trouble>) {
        if self.writing.as_ref().is_some_and(|(id, index)| id == marathon && *index == batch) {
            self.writing = None;
        }
        let Some(run) = self.run.as_mut().filter(|run| run.course.id == marathon) else {
            return self.written_late(marathon, batch, answer);
        };
        let read = answer.and_then(|items| match readable(run.course.kind, &items) {
            Some(read) if !read.is_empty() => Ok(items),
            _ => Err(Trouble {
                code: String::new(),
                text: "Les questions reçues sont incomplètes. Réessaie dans un instant.".into(),
            }),
        });
        match read {
            Ok(items) => {
                extend(&mut run.course, batch, items);
                run.items = readable(run.course.kind, &run.course.items).unwrap_or_default();
                self.trouble = None;
                self.save("active");
            }
            Err(trouble) => {
                self.trouble = Some(explain(trouble));
                if run.items.is_empty() {
                    self.run = None;
                }
            }
        }
    }

    /// They took a minute to write: the marathon finds them when it is taken up again.
    fn written_late(&mut self, marathon: &str, batch: usize, answer: Result<Vec<Value>, Trouble>) {
        let paused = self.kept.as_mut().and_then(|kept| kept.active_session.as_mut());
        let Some(course) = paused.filter(|course| course.id == marathon) else { return };
        let Ok(items) = answer else { return };
        if readable(course.kind, &items).is_some() {
            extend(course, batch, items);
            course.status = "paused".into();
            let course = course.clone();
            self.send(course);
        }
    }

    fn send(&mut self, course: Course) {
        self.saving += 1;
        self.asks.push(Ask::SaveMarathon(Box::new(course)));
    }

    /// Tells the server where the marathon on screen is.
    fn save(&mut self, status: &str) {
        let Some(run) = self.run.as_mut().filter(|run| !run.items.is_empty()) else { return };
        run.course.status = status.into();
        run.course.elapsed_seconds = run.elapsed();
        run.saved = Instant::now();
        let course = run.course.clone();
        self.send(course);
    }

    /// Saves the time spent, now and then.
    pub fn checkpoint(&mut self) {
        if self.run.as_ref().is_some_and(|run| run.saved.elapsed() >= CHECKPOINT) {
            self.save("active");
        }
    }

    /// Has the next questions written. After a failure only the person asks again.
    fn write(&mut self) {
        let Some(run) = &self.run else { return };
        let course = &run.course;
        if course.items.len() + BATCH > MOST {
            self.trouble = Some(format!(
                "Un marathon s'arrête à {MOST} questions. Commences-en un autre pour continuer."
            ));
            return;
        }
        let wish = Wish {
            kind: course.kind,
            subject: course.subject.clone(),
            topic: course.topic.clone(),
            difficulty: course.difficulty,
            batch_index: course.next_batch_index,
            seen_prompts: seen(&run.items),
        };
        self.trouble = None;
        self.writing = Some((course.id.clone(), wish.batch_index));
        self.asks.push(Ask::Write { marathon: course.id.clone(), wish });
    }

    pub fn start(&mut self) {
        if !self.form.ready() {
            return;
        }
        let now = jiff::Timestamp::now();
        let Form { kind, subject, topic, difficulty } = self.form.clone();
        let course = Course {
            id: format!("marathon-{}", now.as_millisecond()),
            kind,
            subject: subject.trim().into(),
            topic: topic.trim().into(),
            difficulty,
            next_batch_index: 1,
            created_at: now.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string(),
            ..Course::default()
        };
        self.run = Some(Run::new(course, Vec::new()));
        self.write();
    }

    /// Takes up the marathon left unfinished.
    pub fn resume(&mut self) {
        let Some(mut course) = self.kept.as_ref().and_then(|kept| kept.active_session.clone()) else {
            return;
        };
        let Some(items) = readable(course.kind, &course.items) else {
            self.trouble = Some("Ce marathon est incomplet et ne peut pas être repris.".into());
            return;
        };
        self.trouble = None;
        self.form = Form::of(&course);
        course.current_index = course.current_index.min(items.len().saturating_sub(1));
        let written = items.len().div_ceil(BATCH).max(1);
        course.next_batch_index = course.next_batch_index.max(written + 1);
        self.run = Some(Run::new(course, items));
        self.save("active");
    }

    /// Keeps the marathon for later. Without a question yet, there is nothing to keep.
    pub fn stop(&mut self) {
        self.save("paused");
        let Some(run) = self.run.take() else { return };
        self.trouble = None;
        if !run.items.is_empty() {
            self.kept.get_or_insert_default().active_session = Some(run.course);
        }
    }

    /// Asks ahead of time, so that the questions follow each other.
    pub fn foresee(&mut self) {
        let Some(run) = &self.run else { return };
        if self.waiting() || self.trouble.is_some() {
            return;
        }
        let index = run.course.current_index;
        let left = run.items.len().saturating_sub(index + 1);
        if run.items.is_empty() || (index % BATCH >= 1 && left <= 2) {
            self.write();
        }
    }

    pub fn next(&mut self, animations: bool) {
        let waiting = self.waiting();
        let Some(run) = &mut self.run else { return };
        if !run.last() {
            run.turn(animations);
            self.save("active");
        } else if !waiting {
            self.write();
        }
    }

    pub fn act(&mut self, did: Did, animations: bool) {
        let Some(run) = &mut self.run else { return };
        let changed = match did {
            Did::Select(choice) => run.select(choice),
            Did::Go if run.answer().1.is_some() => return self.next(animations),
            Did::Go => run.validate(),
            Did::Previous => false,
        };
        if changed {
            self.save("active");
        }
    }

    pub fn flip(&mut self) {
        if self.run.as_mut().is_some_and(Run::flip) {
            self.save("active");
        }
    }

    pub fn light(&self) -> Option<(Color, f32)> {
        self.run.as_ref()?.board.tide.light()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn questions(batch: usize) -> Vec<Value> {
        let item = |n: usize| {
            let id = format!("marathon:quiz:{batch}:{n}");
            let choice = |c: usize| json!({ "id": format!("{id}:choice:{c}"), "text": format!("{c}") });
            json!({
                "id": id, "question": format!("Question  {batch}\n{n} ?"),
                "choices": (1..=4).map(choice).collect::<Vec<_>>(),
                "correctChoiceId": format!("{id}:choice:2"), "explanation": "Parce que.",
                "sourceRefs": [], "unknown": { "kept": true },
            })
        };
        (1..=3).map(item).collect()
    }

    fn trouble(code: &str) -> Trouble {
        Trouble { code: code.into(), text: "Non.".into() }
    }

    fn form() -> Form {
        Form { subject: " Maths ".into(), topic: "Suites".into(), ..Form::default() }
    }

    /// A marathon with its first questions there.
    fn begun() -> Marathon {
        let mut marathon = Marathon { form: form(), ..Marathon::default() };
        marathon.start();
        let name = id(&marathon);
        marathon.written(&name, 1, Ok(questions(1)));
        marathon.take_asks();
        marathon
    }

    fn index(marathon: &Marathon) -> usize {
        marathon.run().unwrap().course.current_index
    }

    fn id(marathon: &Marathon) -> String {
        marathon.run().unwrap().course.id.clone()
    }

    fn answer(marathon: &mut Marathon, choice: usize) {
        for did in [Did::Select(choice), Did::Go, Did::Go] {
            marathon.act(did, false);
        }
    }

    fn wishes(asks: &[Ask]) -> Vec<&Wish> {
        let mut wishes = Vec::new();
        for ask in asks {
            if let Ask::Write { wish, .. } = ask {
                wishes.push(wish);
            }
        }
        wishes
    }

    #[test]
    fn the_next_questions_are_asked_for_once_and_ahead() {
        let mut marathon = begun();
        marathon.foresee();
        assert!(marathon.take_asks().is_empty(), "not from the first question");
        answer(&mut marathon, 1);
        marathon.foresee();
        marathon.foresee();
        let asks = marathon.take_asks();
        let wish = wishes(&asks);
        assert_eq!((wish.len(), wish[0].batch_index), (1, 2));
        assert_eq!(wish[0].seen_prompts[0], "Question 1 1 ?");
        assert_eq!(wish[0].subject, "Maths");
        answer(&mut marathon, 0);
        answer(&mut marathon, 1);
        assert_eq!((index(&marathon), marathon.onward("Continuer")), (2, ("Préparation…", false)));
        let name = id(&marathon);
        marathon.written(&name, 2, Ok(questions(2)));
        assert_eq!(marathon.run().unwrap().course.ready_batch_index, Some(2));
        marathon.act(Did::Go, false);
        assert_eq!((index(&marathon), marathon.run().unwrap().course.ready_batch_index), (3, None));
        let right = marathon.run().unwrap().course.answers.values().filter(|answer| answer.correct);
        assert_eq!(right.count(), 2);
    }

    #[test]
    fn after_a_failure_only_the_person_asks_again() {
        let mut marathon = begun();
        answer(&mut marathon, 1);
        marathon.foresee();
        let name = id(&marathon);
        marathon.written(&name, 2, Err(trouble("")));
        marathon.take_asks();
        marathon.foresee();
        assert!(marathon.take_asks().is_empty());
        answer(&mut marathon, 1);
        marathon.act(Did::Select(1), false);
        marathon.act(Did::Go, false);
        assert_eq!(marathon.onward("Continuer"), ("Réessayer", true));
        marathon.take_asks();
        marathon.act(Did::Go, false);
        assert_eq!(wishes(&marathon.take_asks()).len(), 1);
        assert!(marathon.trouble().is_none() && marathon.waiting());
    }

    #[test]
    fn questions_that_come_once_stopped_are_kept() {
        let mut marathon = begun();
        answer(&mut marathon, 1);
        marathon.foresee();
        let name = id(&marathon);
        marathon.stop();
        marathon.take_asks();
        // Taken up again before they came: they are waited for, not asked for twice.
        marathon.resume();
        marathon.foresee();
        assert!(marathon.waiting() && wishes(&marathon.take_asks()).is_empty());
        marathon.stop();
        marathon.take_asks();
        marathon.written(&name, 2, Ok(questions(2)));
        let asks = marathon.take_asks();
        let [Ask::SaveMarathon(course)] = &asks[..] else { panic!("{asks:?}") };
        assert_eq!((course.items.len(), course.status.as_str(), course.next_batch_index), (6, "paused", 3));
        // An older answer of the server does not take them away.
        marathon.saving = 2;
        marathon.saved(Ok(Marathons::default()));
        assert_eq!(marathon.kept().unwrap().active_session.as_ref().unwrap().items.len(), 6);
    }

    #[test]
    fn a_first_failure_goes_back_to_the_page() {
        for (code, word) in [("SECRET_DECRYPTION_FAILED", "clé"), ("MISSING_AI_CONFIG", "clé"), ("X", "Non.")]
        {
            let mut marathon = Marathon::default();
            marathon.start();
            assert!(marathon.run().is_none(), "nothing to ask about");
            marathon.form = form();
            marathon.start();
            let name = id(&marathon);
            marathon.written(&name, 1, Err(trouble(code)));
            assert!(marathon.run().is_none() && marathon.trouble().unwrap().contains(word));
            assert_eq!(marathon.keyless(), word == "clé");
            assert_eq!(marathon.form.topic, "Suites");
            assert!(
                marathon.take_asks().iter().all(|ask| matches!(ask, Ask::Write { .. })),
                "nothing to save"
            );
        }
    }

    #[test]
    fn what_is_sent_back_is_what_was_received() {
        let mut marathon = begun();
        marathon.act(Did::Select(0), false);
        let asks = marathon.take_asks();
        let [Ask::SaveMarathon(course)] = &asks[..] else { panic!("{asks:?}") };
        assert_eq!(course.items, questions(1));
        marathon.act(Did::Select(0), false);
        assert!(marathon.take_asks().is_empty(), "the same choice again changes nothing");
        // Questions that cannot be answered are refused whole.
        let name = id(&marathon);
        marathon.written(&name, 2, Ok(vec![json!({ "id": "x", "question": "?" })]));
        assert!(marathon.trouble().is_some() && marathon.run().unwrap().items.len() == 3);
    }
}
