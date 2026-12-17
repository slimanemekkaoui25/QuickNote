//! The quiz: one question at a time, four choices, the correction at once. Like the flashcards it
//! moves first, and lists in order what the server has to record.

use cpui::{Color, Frame, Key, Rect, Ui};

use crate::api::{Action, Answered, Item, Session, Trouble};
use crate::board::{Asked, Board, Did, color};
use crate::controls::{self, RAIL};
use crate::look;
use crate::results::{Line, Results};
use crate::session::{self, Exit, segments};

pub struct Quiz {
    title: String,
    questions: Vec<Item>,
    /// The session as this screen has it, a moment ahead of the server.
    session: Session,
    finishing: bool,
    /// What the server has still to be told, oldest first.
    outbox: Vec<Action>,
    /// Why an answer was not saved. Nothing more is accepted until the session is reloaded.
    trouble: Option<String>,
    results: Option<Results>,
    board: Board,
}

impl Quiz {
    /// `None` when the server sent no question, or one that cannot be answered.
    pub fn new(title: &str, session: Session) -> Option<Quiz> {
        let question = |id: &String| {
            let item = session.snapshot.items.iter().find(|item| item.id == *id)?;
            item.choices.iter().any(|choice| choice.id == item.correct_choice_id).then(|| item.clone())
        };
        let questions: Vec<Item> = session.item_order.iter().map(question).collect::<Option<_>>()?;
        if session.state.current_index >= questions.len() {
            return None;
        }
        Some(Quiz {
            title: title.into(),
            questions,
            session,
            finishing: false,
            outbox: Vec::new(),
            trouble: None,
            results: None,
            board: Board::default(),
        })
    }

    fn index(&self) -> usize {
        self.session.state.current_index
    }

    fn question(&self) -> &Item {
        &self.questions[self.index()]
    }

    fn last(&self) -> bool {
        self.index() + 1 == self.questions.len()
    }

    fn answer(&self, index: usize) -> Option<&Answered> {
        self.session.state.answers.get(&self.questions[index].id)
    }

    /// Whether question `index` was answered right, once corrected.
    pub fn mark(&self, index: usize) -> Option<bool> {
        self.answer(index).filter(|answer| answer.validated).map(|answer| answer.correct)
    }

    pub fn marks(&self) -> Vec<Option<bool>> {
        (0..self.questions.len()).map(|i| self.mark(i)).collect()
    }

    /// The choice taken for the question on screen.
    pub fn selected(&self) -> Option<usize> {
        let answer = self.answer(self.index())?;
        self.question().choices.iter().position(|choice| choice.id == answer.selected_choice_id)
    }

    fn bars(&self) -> Vec<Option<Color>> {
        self.marks().into_iter().map(|mark| mark.map(color)).collect()
    }

    /// Right answers in a row, up to the question on screen.
    fn streak(&self) -> usize {
        (0..=self.index()).rev().take_while(|&i| self.mark(i) == Some(true)).count()
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    pub fn finished(&self) -> bool {
        self.session.status == "completed"
    }

    pub fn trouble(&self) -> Option<&str> {
        self.trouble.as_deref()
    }

    fn still(&self) -> bool {
        self.finished() || self.finishing || self.trouble.is_some()
    }

    pub fn take_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.outbox)
    }

    pub fn saved(&mut self, action: &Action, answer: Result<Session, Trouble>) {
        match answer {
            // The session is over: what it says now is the server's.
            Ok(session) if *action == Action::Finish => {
                self.session = session;
                self.finishing = false;
                self.results = None;
                let right = self.marks().iter().filter(|mark| **mark == Some(true)).count();
                let good = right * 2 >= self.questions.len();
                self.board.tide.pour(if good { look::GOOD } else { look::UNSURE });
            }
            Ok(_) => {}
            Err(trouble) => {
                self.finishing = false;
                self.trouble.get_or_insert(trouble.text);
            }
        }
    }

    pub fn light(&self) -> Option<(Color, f32)> {
        self.board.tide.light()
    }

    pub fn select(&mut self, choice: usize) {
        if self.still() || self.mark(self.index()).is_some() || self.selected() == Some(choice) {
            return;
        }
        let question = self.question();
        let (Some(choice), id) = (question.choices.get(choice), question.id.clone()) else { return };
        let choice = choice.id.clone();
        let answer = Answered { selected_choice_id: choice.clone(), ..Answered::default() };
        self.session.state.answers.insert(id, answer);
        self.outbox.push(Action::Select(choice));
        self.board.picked();
    }

    pub fn validate(&mut self) {
        if self.still() || self.mark(self.index()).is_some() {
            return;
        }
        let (id, right) = (self.question().id.clone(), self.question().correct_choice_id.clone());
        let Some(answer) = self.session.state.answers.get_mut(&id) else { return };
        answer.validated = true;
        answer.correct = answer.selected_choice_id == right;
        self.board.judged(answer.correct);
        self.outbox.push(Action::Validate);
    }

    /// The next question, or the results after the last one.
    pub fn next(&mut self) {
        if self.still() || self.mark(self.index()).is_none() {
            return;
        }
        if !self.last() {
            self.outbox.push(Action::Next);
            self.turn_to(self.index() + 1, 1.0);
        } else if self.marks().iter().all(Option::is_some) {
            self.outbox.push(Action::Finish);
            self.finishing = true;
        }
    }

    pub fn previous(&mut self) {
        if !self.still() && self.index() > 0 {
            self.outbox.push(Action::Previous);
            self.turn_to(self.index() - 1, -1.0);
        }
    }

    fn turn_to(&mut self, index: usize, side: f32) {
        self.session.state.current_index = index;
        self.board.turned(side);
    }

    fn act(&mut self, did: Did) {
        match did {
            Did::Select(choice) => self.select(choice),
            Did::Go if self.mark(self.index()).is_some() => self.next(),
            Did::Go => self.validate(),
            Did::Previous => self.previous(),
        }
    }

    fn keys(&mut self, ui: &mut Ui<'_>) {
        if let Some(did) = Board::keys(ui) {
            self.act(did);
        }
        if ui.key_pressed(Key::Left) {
            self.previous();
        }
        if ui.key_pressed(Key::Right) && !self.last() {
            self.next();
        }
    }

    /// Declares the whole screen, over the sea.
    pub fn show(&mut self, ui: &mut Ui<'_>, animations: bool) -> Option<Exit> {
        self.keys(ui);
        self.board.stir(ui, animations);

        let mut exit = None;
        ui.row().fill().pl(40).pr(40.0 - RAIL).gap(controls::GAP).justify_center().items_center().children(
            |ui| {
                let marks = self.marks();
                let count = |right| marks.iter().filter(|mark| **mark == Some(right)).count();
                let tally = [("Justes", look::GOOD, count(true)), ("Fausses", look::BAD, count(false))];
                let leave = if self.finished() { "Retour" } else { "Quitter le QCM" };
                let place = (self.index() + 1, self.questions.len());
                if session::aside(ui, leave, &self.title, place, &tally) {
                    exit = Some(Exit::Leave);
                }
                exit = exit.or(match &self.trouble {
                    _ if self.finished() => self.show_results(ui),
                    Some(text) => self.stopped(ui, text),
                    None => {
                        self.page(ui, animations);
                        None
                    }
                });
            },
        );
        exit
    }

    fn show_results(&mut self, ui: &mut Ui<'_>) -> Option<Exit> {
        let bars = self.bars();
        if self.results.is_none() {
            let lines = self.questions.iter().enumerate().map(|(i, item)| {
                let text = |id: &str| item.choices.iter().find(|choice| choice.id == id);
                let right = text(&item.correct_choice_id).map(|choice| choice.text.clone());
                let expected = ("Bonne réponse", right.unwrap_or_default(), look::PALE);
                let good = self.mark(i) == Some(true);
                let given = self.answer(i).and_then(|answer| text(&answer.selected_choice_id));
                let given = given.map_or("aucune".into(), |choice| choice.text.clone());
                let answers =
                    if good { vec![expected] } else { vec![("Ta réponse", given, look::BAD), expected] };
                Line { good, color: color(good), question: item.question.clone(), answers }
            });
            self.results = Some(Results::new(&self.session, lines.collect()));
        }
        self.results.as_mut()?.show(ui, &bars)
    }

    fn stopped(&self, ui: &mut Ui<'_>, text: &str) -> Option<Exit> {
        let mut again = false;
        ui.column().w_fill().max_w(controls::COLUMN + RAIL).pr(RAIL).gap(28).children(|ui| {
            segments(ui, &self.bars(), None);
            again = session::lost(ui, text, "Recharger le QCM");
        });
        again.then_some(Exit::Reload)
    }

    fn page(&mut self, ui: &mut Ui<'_>, animations: bool) {
        let index = self.index();
        let mark = self.mark(index);
        let label = match (mark, self.last()) {
            (None, _) => "Valider",
            (Some(_), false) => "Question suivante",
            (Some(_), true) => "Voir mes résultats",
        };
        let selected = self.selected();
        let asked = Asked {
            index,
            selected,
            mark,
            streak: self.streak(),
            open: !self.still(),
            bars: Some((self.bars(), (!self.finishing).then_some(index))),
            previous: index > 0,
            label,
            ready: selected.is_some() && !self.finishing,
            notice: None,
            item: &self.questions[index],
        };
        if let Some(did) = self.board.show(ui, &asked, animations) {
            self.act(did);
            ui.request_repaint();
        }
    }

    pub fn paint(&mut self, tag: u32, frame: &mut Frame<'_>, rect: Rect) {
        match &self.results {
            Some(results) if self.finished() => results.paint(tag, frame, rect),
            _ => self.board.paint(tag, frame, rect),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Choice, Snapshot, State};

    fn session(order: &[&str], at: usize) -> Session {
        let choice = |id: &str| Choice { id: id.into(), text: id.to_uppercase() };
        let item = |id: &&str| Item {
            id: id.to_string(),
            question: "Combien ?".into(),
            choices: ["a", "b", "c", "d"].map(choice).into(),
            correct_choice_id: "b".into(),
            explanation: "Parce que.".into(),
            ..Item::default()
        };
        Session {
            id: "s".into(),
            kind: "quiz".into(),
            status: "active".into(),
            item_order: order.iter().map(|id| id.to_string()).collect(),
            snapshot: Snapshot { items: order.iter().map(item).collect() },
            state: State { current_index: at, ..State::default() },
            ..Session::default()
        }
    }

    #[test]
    fn a_question_is_answered_once_and_in_order() {
        let mut quiz = Quiz::new("", session(&["q1", "q2"], 0)).unwrap();
        quiz.validate();
        quiz.next();
        assert!(quiz.take_actions().is_empty(), "nothing to correct, and nowhere to go");
        quiz.select(0);
        quiz.select(0);
        quiz.select(1);
        quiz.validate();
        quiz.validate();
        quiz.select(2);
        assert_eq!((quiz.selected(), quiz.mark(0)), (Some(1), Some(true)), "a correction is for good");
        quiz.next();
        quiz.select(3);
        quiz.validate();
        assert_eq!(quiz.mark(1), Some(false));
        quiz.next();
        quiz.next();
        let (a, b, d) = ("a".into(), "b".into(), "d".into());
        use Action::{Finish, Next, Select, Validate};
        let told = [Select(a), Select(b), Validate, Next, Select(d), Validate, Finish];
        assert_eq!(quiz.take_actions(), told);
    }

    #[test]
    fn only_a_complete_quiz_opens() {
        assert!(Quiz::new("", session(&[], 0)).is_none());
        assert!(Quiz::new("", session(&["q1"], 1)).is_none());
        let mut lame = session(&["q1"], 0);
        lame.snapshot.items[0].correct_choice_id = "z".into();
        assert!(Quiz::new("", lame).is_none(), "no right answer among the choices");
    }

    #[test]
    fn an_answer_that_is_lost_stops_everything() {
        let mut quiz = Quiz::new("", session(&["q1"], 0)).unwrap();
        quiz.select(1);
        quiz.validate();
        quiz.next();
        quiz.take_actions();
        let lost = Trouble { code: String::new(), text: "Trop tard.".into() };
        quiz.saved(&Action::Validate, Err(lost));
        quiz.next();
        assert!(quiz.take_actions().is_empty());
        assert_eq!(quiz.trouble(), Some("Trop tard."));
    }
}
