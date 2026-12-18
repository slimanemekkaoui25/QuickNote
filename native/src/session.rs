//! What flashcards, a quiz and written questions share: the column beside them, the bars over them, the light of an
//! answer, and the way the window talks to each.

use std::time::Instant;

use cpui::accesskit::Role;
use cpui::{Color, Frame, Rect, Ui};

use crate::api::{Action, Session, Trouble};
use crate::controls::{self, ASIDE, Look};
use crate::icons::Icon;
use crate::look;
use crate::ocean::Ocean;
use crate::quiz::Quiz;
use crate::study::Study;
use crate::written::Written;

/// What the person wants that the session does not do itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    Leave,
    Restart,
    /// Again, with only the questions missed.
    Mistakes,
    /// Take the session again as the server has it, after an answer was lost.
    Reload,
}

/// The session on screen.
#[allow(clippy::large_enum_variant)] // There is one at a time.
pub enum Play {
    Cards(Study),
    Quiz(Quiz),
    Written(Written),
}

impl Play {
    /// `Err` says what to tell the person when the server sent less than the session needs.
    pub fn new(title: &str, session: Session) -> Result<Play, String> {
        if session.kind == "quiz" {
            return Quiz::new(title, session).map(Play::Quiz).ok_or("Ce QCM est incomplet.".into());
        }
        if session.kind == "written" {
            let written = Written::new(title, session).map(Play::Written);
            return written.ok_or("Ces questions sont incomplètes.".into());
        }
        Study::new(title, session).map(Play::Cards).ok_or("Ce paquet de cartes est incomplet.".into())
    }

    pub fn session(&self) -> &Session {
        match self {
            Play::Cards(study) => study.session(),
            Play::Quiz(quiz) => quiz.session(),
            Play::Written(written) => written.session(),
        }
    }

    pub fn finished(&self) -> bool {
        self.session().status == "completed"
    }

    /// What to tell the server, in order. Empty afterwards.
    pub fn take_actions(&mut self) -> Vec<Action> {
        match self {
            Play::Cards(study) => study.take_actions(),
            Play::Quiz(quiz) => quiz.take_actions(),
            Play::Written(written) => written.take_actions(),
        }
    }

    /// The server's answer to an action.
    pub fn saved(&mut self, action: &Action, answer: Result<Session, Trouble>) {
        match self {
            Play::Cards(study) => study.saved(action, answer),
            Play::Quiz(quiz) => quiz.saved(action, answer),
            Play::Written(written) => written.saved(action, answer),
        }
    }

    /// The colour a result pours over the sea, and how much of it.
    pub fn light(&self) -> Option<(Color, f32)> {
        match self {
            Play::Cards(study) => study.light(),
            Play::Quiz(quiz) => quiz.light(),
            Play::Written(written) => written.light(),
        }
    }

    pub fn show(&mut self, ui: &mut Ui<'_>, ocean: &Ocean, animations: bool) -> Option<Exit> {
        match self {
            Play::Cards(study) => study.show(ui, ocean, animations),
            Play::Quiz(quiz) => {
                ocean.set_card(None);
                quiz.show(ui, animations)
            }
            Play::Written(written) => {
                ocean.set_card(None);
                written.show(ui, animations)
            }
        }
    }

    pub fn paint(&mut self, tag: u32, frame: &mut Frame<'_>, rect: Rect, ocean: &Ocean, animations: bool) {
        match self {
            Play::Cards(study) => study.paint(tag, frame, rect, ocean),
            Play::Quiz(quiz) => quiz.paint(tag, frame, rect),
            Play::Written(written) => written.paint(tag, frame, rect, animations),
        }
    }
}

const TIDE_SECONDS: f32 = 1.3;

/// The colour of the last result, rising over the sea and going away.
#[derive(Default)]
pub struct Tide(Option<(Color, Instant)>);

impl Tide {
    pub fn pour(&mut self, color: Color) {
        self.0 = Some((color, Instant::now()));
    }

    /// Forgets it once it is gone. Returns whether it still moves.
    pub fn ebb(&mut self, animations: bool) -> bool {
        self.0 = self.0.filter(|(_, since)| animations && since.elapsed().as_secs_f32() < TIDE_SECONDS);
        self.0.is_some()
    }

    pub fn light(&self) -> Option<(Color, f32)> {
        let (color, since) = self.0?;
        let t = (since.elapsed().as_secs_f32() / TIDE_SECONDS).min(1.0);
        Some((color, if t < 0.22 { t / 0.22 } else { 1.0 - (t - 0.22) / 0.78 }))
    }
}

/// One bar for each card or question: its result, a light one for the one in view, a dark one for
/// the rest.
pub fn segments(ui: &mut Ui<'_>, marks: &[Option<Color>], current: Option<usize>) {
    // With many of them the gaps would leave nothing of the bars.
    let gap = if marks.len() > 20 { 3 } else { 6 };
    ui.row().w_fill().gap(gap).children(|ui| {
        for (i, mark) in marks.iter().enumerate() {
            let color = match mark {
                Some(color) => *color,
                None if Some(i) == current => look::CREAM.alpha(0.5),
                None => look::CREAM.alpha(0.14),
            };
            ui.row().w_fill().h(6).rounded(3).bg(color).children(|_| {});
        }
    });
}

/// The column on the left: the way out, the title, where the person is and how it goes. Returns
/// whether they leave.
pub fn aside(
    ui: &mut Ui<'_>,
    leave: &str,
    title: &str,
    (number, total): (usize, usize),
    tally: &[(&str, Color, usize)],
) -> bool {
    let mut left = false;
    ui.column().w(ASIDE).gap(14).children(|ui| {
        left = controls::button(ui, leave, Icon::ArrowLeft, Look::Outlined);
        ui.column().w_fill().px(14).pt(14).gap(14).children(|ui| {
            let title = ui.text(title).font(look::display()).line_clamp(4);
            title.text_size(23).line_height(30).aria_role(Role::Heading);
            ui.row().items_baseline().gap(3).children(|ui| {
                ui.text(number).mono().text_size(42);
                ui.text(format_args!("/{total}")).mono().text_size(22).muted();
            });
            for &(name, color, count) in tally {
                let dot = if count > 0 { color } else { look::CREAM.alpha(0.25) };
                ui.row().w_fill().h(30).gap(12).children(|ui| {
                    ui.row().size(10, 10).rounded(5).bg(dot).children(|_| {});
                    ui.text(name).muted();
                    ui.spacer();
                    let number = ui.text(count).mono().text_size(18);
                    if count == 0 {
                        number.muted()
                    } else {
                        number
                    };
                });
            }
        });
    });
    left
}

/// An answer was not saved: says it, and returns whether the person takes the only way on.
pub fn lost(ui: &mut Ui<'_>, text: &str, reload: &str) -> bool {
    let mut again = false;
    let (edge, dark) = (look::UNSURE.alpha(0.5), look::VOID.alpha(0.6));
    ui.row().w_fill().p(18).gap(20).rounded(12).bg(dark).border(1, edge).children(|ui| {
        ui.column().w_fill().gap(2).children(|ui| {
            ui.text("Ta dernière réponse n'a pas été enregistrée").text_color(look::UNSURE);
            ui.text(text).muted().text_size(14);
        });
        again = controls::button(ui, reload, Icon::Play, Look::Outlined);
    });
    again
}
