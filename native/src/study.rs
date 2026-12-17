//! The flashcard session: read the question, turn the card, say whether you knew it. It moves at
//! once, and lists in order what the server has to record.

use cpui::accesskit::Role;
use cpui::{Color, Font, FontWeight, Frame, Key, Rect, Sizing, Ui};

use crate::api::{Action, Rating, Session, Trouble};
use crate::card::Flashcard;
use crate::controls::{self, Look, RAIL, outline};
use crate::icons::Icon;
use crate::look;
use crate::ocean::Ocean;
use crate::results::{Line, Results};
use crate::session::{self, Exit, Tide, segments};
use crate::table::{self, Shown, Table, Way};

/// The room of the lines over the deck, of what lies under it, and of the three answers: kept free
/// while they are not there, so that the deck never moves.
const LINES: f32 = 34.0;
const BENEATH: f32 = 50.0;
const ANSWERS: f32 = 98.0;

impl Rating {
    const ALL: [Rating; 3] = [Rating::Again, Rating::Hard, Rating::Known];

    pub fn color(self) -> Color {
        match self {
            Rating::Again => look::BAD,
            Rating::Hard => look::UNSURE,
            Rating::Known => look::GOOD,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Rating::Again => "À revoir",
            Rating::Hard => "Difficile",
            Rating::Known => "Acquis",
        }
    }

    fn way(self) -> Way {
        match self {
            Rating::Again => Way::Left,
            Rating::Hard => Way::Up,
            Rating::Known => Way::Right,
        }
    }

    fn icon(self) -> Icon {
        match self {
            Rating::Again => Icon::Cross,
            Rating::Hard => Icon::Minus,
            Rating::Known => Icon::Check,
        }
    }
}

pub struct Study {
    title: String,
    cards: Vec<Flashcard>,
    /// The session as this screen has it, a moment ahead of the server.
    session: Session,
    flipped: bool,
    /// The answer of this card was seen since it came up: it can be rated.
    seen: bool,
    finishing: bool,
    /// What the server has still to be told, oldest first.
    outbox: Vec<Action>,
    /// Why an answer was not saved. Nothing more is accepted until the session is reloaded.
    trouble: Option<String>,
    results: Option<Results>,

    table: Table,
    tide: Tide,
}

impl Study {
    /// `None` when the server sent a session without cards, or one that names cards it lacks.
    pub fn new(title: &str, session: Session) -> Option<Study> {
        let card = |id: &String| {
            let item = session.snapshot.items.iter().find(|item| item.id == *id)?;
            Some(Flashcard {
                front: item.front.clone(),
                back: item.back.clone(),
                takeaway: item.takeaway.clone(),
            })
        };
        let cards: Vec<Flashcard> = session.item_order.iter().map(card).collect::<Option<_>>()?;
        if session.state.current_index >= cards.len() {
            return None;
        }
        let mut study = Study {
            title: title.into(),
            cards,
            session,
            flipped: false,
            seen: false,
            finishing: false,
            outbox: Vec::new(),
            trouble: None,
            results: None,
            table: Table::default(),
            tide: Tide::default(),
        };
        // The window closed between the last rating and the end: nothing is left to do but that.
        if !study.finished() && study.last() && study.all_rated() {
            study.finish();
        }
        Some(study)
    }

    fn index(&self) -> usize {
        self.session.state.current_index
    }

    fn last(&self) -> bool {
        self.index() + 1 == self.cards.len()
    }

    /// What card `index` was rated, if it was.
    pub fn mark(&self, index: usize) -> Option<Rating> {
        self.session.state.ratings.get(self.session.item_order.get(index)?).copied()
    }

    pub fn marks(&self) -> Vec<Option<Rating>> {
        (0..self.cards.len()).map(|i| self.mark(i)).collect()
    }

    fn bars(&self) -> Vec<Option<Color>> {
        self.marks().into_iter().map(|mark| mark.map(Rating::color)).collect()
    }

    fn all_rated(&self) -> bool {
        (0..self.cards.len()).all(|i| self.mark(i).is_some())
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    pub fn finished(&self) -> bool {
        self.session.status == "completed"
    }

    pub fn flipped(&self) -> bool {
        self.flipped
    }

    pub fn trouble(&self) -> Option<&str> {
        self.trouble.as_deref()
    }

    fn still(&self) -> bool {
        self.finished() || self.finishing || self.trouble.is_some()
    }

    /// What to tell the server, in order. Empty afterwards.
    pub fn take_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.outbox)
    }

    /// The server's answer to an action.
    pub fn saved(&mut self, action: &Action, answer: Result<Session, Trouble>) {
        match answer {
            Ok(session) if *action == Action::Finish => self.complete(session),
            Ok(_) => {}
            Err(trouble) => {
                self.trouble.get_or_insert(trouble.text);
            }
        }
    }

    /// The session is over: what it says now is the server's.
    fn complete(&mut self, session: Session) {
        self.session = session;
        self.finishing = false;
        self.results = None;
        let known = self.marks().iter().filter(|m| **m == Some(Rating::Known)).count();
        let good = known * 2 >= self.cards.len();
        self.tide.pour(if good { look::GOOD } else { look::UNSURE });
    }

    pub fn flip(&mut self) {
        if self.still() {
            return;
        }
        if !self.seen {
            self.seen = true;
            let id = self.session.item_order[self.index()].clone();
            if !self.session.state.revealed_item_ids.contains(&id) {
                self.session.state.revealed_item_ids.push(id);
                self.outbox.push(Action::Reveal);
            }
        }
        self.flipped = !self.flipped;
    }

    pub fn rate(&mut self, rating: Rating, animations: bool) {
        if self.still() || !self.seen {
            return;
        }
        if animations {
            self.tide.pour(rating.color());
            self.table.leave(self.flipped, rating.way());
        }
        let id = self.session.item_order[self.index()].clone();
        self.session.state.ratings.insert(id, rating);
        self.outbox.push(Action::Rate(rating));
        if !self.last() {
            self.turn_to(self.index() + 1);
        } else if self.all_rated() {
            self.finish();
        } else {
            self.turn_to(self.index());
        }
    }

    fn finish(&mut self) {
        self.finishing = true;
        self.outbox.push(Action::Finish);
    }

    pub fn navigate(&mut self, action: Action) {
        if self.still() {
            return;
        }
        match action {
            Action::Previous if self.index() > 0 => self.turn_to(self.index() - 1),
            Action::Next if !self.last() && self.mark(self.index()).is_some() => {
                self.turn_to(self.index() + 1);
            }
            _ => return,
        }
        self.outbox.push(action);
    }

    /// Shows the question of card `index`.
    fn turn_to(&mut self, index: usize) {
        self.session.state.current_index = index;
        (self.flipped, self.seen) = (false, false);
        self.table.renew();
    }

    fn keys(&mut self, ui: &mut Ui<'_>, animations: bool) {
        if ui.key_pressed(Key::Space) || ui.key_pressed(Key::Enter) {
            self.flip();
        }
        if ui.key_pressed(Key::Left) {
            self.navigate(Action::Previous);
        }
        if ui.key_pressed(Key::Right) {
            self.navigate(Action::Next);
        }
        if !self.still() {
            self.table.keys(ui, self.flipped);
        }
        // The digits, and what the same keys type on a French keyboard without Shift.
        let typed = ui.input().text.chars().next();
        match typed {
            Some('1' | '&') => self.rate(Rating::Again, animations),
            Some('2' | 'é') => self.rate(Rating::Hard, animations),
            Some('3' | '"') => self.rate(Rating::Known, animations),
            _ => {}
        }
    }

    /// How much of the question and of the answer does not fit on the card.
    pub fn hidden(&self) -> (f32, f32) {
        self.table.hidden()
    }

    fn aside(&self, ui: &mut Ui<'_>) -> Option<Exit> {
        let marks = self.marks();
        let tally = [Rating::Known, Rating::Hard, Rating::Again].map(|rating| {
            (rating.label(), rating.color(), marks.iter().filter(|m| **m == Some(rating)).count())
        });
        let leave = if self.finished() { "Retour" } else { "Quitter les cartes" };
        let place = (self.index() + 1, self.cards.len());
        session::aside(ui, leave, &self.title, place, &tally).then_some(Exit::Leave)
    }

    fn ratings(&mut self, ui: &mut Ui<'_>, animations: bool) {
        ui.text("Est-ce que tu le savais ?").muted();
        ui.row().w_fill().gap(12).children(|ui| {
            for (i, rating) in Rating::ALL.into_iter().enumerate() {
                let color = rating.color();
                let button = ui.canvas(Sizing::FILL, 64).focusable().rounded(10);
                let button = button.aria_role(Role::Button).aria_label(rating.label());
                let answer = button.paint(|p| {
                    let (w, h) = p.size();
                    let state = p.response();
                    let fill = if state.pressed() {
                        0.32
                    } else if state.hovered() {
                        0.26
                    } else {
                        0.17
                    };
                    p.rounded(Rect::new(0.0, 0.0, w, h), 10.0, color.alpha(fill));
                    let edge = color.alpha(if state.hovered() { 1.0 } else { 0.45 });
                    outline(p, Rect::new(0.0, 0.0, w, h), 10.0, edge);
                    let key = Rect::new(16.0, 16.0, 32.0, 32.0);
                    p.rounded(key, 6.0, look::VOID.alpha(0.45));
                    outline(p, key, 6.0, color.alpha(0.45));
                    let number = Font::mono(14.0);
                    let digit = (i + 1).to_string();
                    let x = 32.0 - p.measure(number, &digit) / 2.0;
                    p.text(number, (x, 22.5), &digit, look::CREAM);
                    p.text(Font::ui(16.0).weight(FontWeight(500)), (62.0, 21.0), rating.label(), look::CREAM);
                    rating.icon().paint(p, Rect::new(w - 38.0, 22.0, 20.0, 20.0), color);
                });
                controls::feel(ui, &answer);
                if answer.clicked() {
                    self.rate(rating, animations);
                }
            }
        });
    }

    fn actions(&mut self, ui: &mut Ui<'_>) {
        let rated = self.mark(self.index()).is_some();
        ui.row().w_fill().gap(12).children(|ui| {
            if self.index() > 0 && controls::button(ui, "Précédente", Icon::ArrowLeft, Look::Outlined) {
                self.navigate(Action::Previous);
            }
            ui.spacer();
            if rated && !self.last() && controls::button(ui, "Suivante", Icon::ArrowRight, Look::Outlined) {
                self.navigate(Action::Next);
            }
            // Reached again after going back through the cards.
            let over = rated && self.last() && self.all_rated();
            if over && controls::button(ui, "Terminer", Icon::Check, Look::Outlined) && !self.still() {
                self.finish();
            }
            if controls::button(ui, "Voir la réponse", Icon::Eye, Look::Filled) {
                self.flip();
            }
        });
    }

    /// Declares the whole screen, over the sea.
    pub fn show(&mut self, ui: &mut Ui<'_>, ocean: &Ocean, animations: bool) -> Option<Exit> {
        self.keys(ui, animations);

        if self.tide.ebb(animations) {
            ui.request_repaint();
        }
        self.table.stir(ui, animations);
        let playing = !self.still();
        let index = self.index();
        let left = self.cards.len().saturating_sub(index + 1);
        let shown = Shown { card: &self.cards[index], index, flipped: self.flipped, left };
        self.table.prepare(ui, ocean, playing.then_some(&shown));

        let mut exit = None;
        ui.row().fill().pl(40).pr(40.0 - RAIL).gap(controls::GAP).justify_center().items_center().children(
            |ui| {
                let table = LINES + table::height(ui) + BENEATH + ANSWERS;
                let over = self.finished() && !self.table.leaving();
                // Both start on the same line, unless the results have the height for themselves.
                let aside = ui.column().min_h(if over { 0.0 } else { table });
                aside.children(|ui| exit = self.aside(ui));
                // The results wait for the last card to be gone.
                if over {
                    exit = exit.or(self.results(ui));
                    return;
                }
                ui.column().w_fill().max_w(controls::COLUMN + RAIL).pr(RAIL).min_h(table).children(|ui| {
                    segments(ui, &self.bars(), playing.then(|| self.index()));
                    if let Some(text) = &self.trouble {
                        ui.column().w_fill().pt(28).children(|ui| {
                            if session::lost(ui, text, "Recharger les cartes") {
                                exit = Some(Exit::Reload);
                            }
                        });
                    }
                    if !playing {
                        return;
                    }
                    ui.column().w_fill().pt(LINES - 6.0).children(|ui| {
                        let index = self.index();
                        let left = self.cards.len().saturating_sub(index + 1);
                        let shown = Shown { card: &self.cards[index], index, flipped: self.flipped, left };
                        if self.table.show(ui, ocean, &shown, animations) {
                            self.flip();
                        }
                    });
                    ui.column().w_fill().pt(BENEATH).gap(12).children(|ui| match self.seen {
                        true => self.ratings(ui, animations),
                        false => self.actions(ui),
                    });
                });
            },
        );
        self.table.sky(ui);
        exit
    }

    fn results(&mut self, ui: &mut Ui<'_>) -> Option<Exit> {
        let bars = self.bars();
        if self.results.is_none() {
            let lines = self.cards.iter().zip(self.marks()).map(|(card, mark)| {
                let rating = mark.unwrap_or(Rating::Again);
                Line {
                    good: rating == Rating::Known,
                    color: rating.color(),
                    question: card.front.clone(),
                    answers: vec![("Réponse", card.back.clone(), look::PALE)],
                }
            });
            self.results = Some(Results::new(&self.session, lines.collect()));
        }
        self.results.as_mut()?.show(ui, &bars)
    }

    pub fn light(&self) -> Option<(Color, f32)> {
        self.tide.light()
    }

    pub fn paint(&mut self, tag: u32, frame: &mut Frame<'_>, rect: Rect, ocean: &Ocean) {
        match &self.results {
            Some(results) if self.finished() && !self.table.leaving() => results.paint(tag, frame, rect),
            _ => self.table.paint(tag, frame, rect, ocean),
        }
    }
}
