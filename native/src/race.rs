//! How the marathon looks: the page where it is prepared or taken up, and the questions one by one.

use std::time::Duration;

use cpui::accesskit::Role;
use cpui::{Easing, Frame, Key, Motion, Rect, Sizing, Ui};

use crate::api::{Difficulty, Kind, Past};
use crate::board::{Asked, Board};
use crate::card::Flashcard;
use crate::controls::{self, ASIDE, Look, RAIL, choices, field, line, many};
use crate::icons::Icon;
use crate::look;
use crate::marathon::{BATCH, Marathon};
use crate::ocean::Ocean;
use crate::pomodoro::{Pomodoro, clock};
use crate::table::Shown;

/// Between the card and the buttons, for the edges of the next ones.
const BENEATH: f32 = 50.0;

impl Marathon {
    pub fn paint(&mut self, tag: u32, frame: &mut Frame<'_>, rect: Rect, ocean: &Ocean) {
        let Some(run) = &mut self.run else { return };
        match run.course.kind {
            Kind::Quiz | Kind::Written => run.board.paint(tag, frame, rect),
            Kind::Flashcards => run.table.paint(tag, frame, rect, ocean),
        }
    }

    /// Declares the marathon under way, over the sea.
    pub fn play(&mut self, ui: &mut Ui<'_>, ocean: &Ocean, pomodoro: &mut Pomodoro, animations: bool) {
        self.foresee();
        self.checkpoint();
        // What is typed in the panel of the Pomodoro is not an answer.
        if !pomodoro.open() {
            self.keys(ui, animations);
        }
        let Some(run) = &self.run else { return };
        // The time goes on alone: the window is drawn again when the second changes, no sooner.
        let into = Duration::from_nanos(run.since.elapsed().subsec_nanos().into());
        ui.request_repaint_after(Duration::from_secs(1) - into + Duration::from_millis(4));
        let (kind, begun) = (run.course.kind, !run.items.is_empty());
        progress(ui, if begun { (run.course.current_index % BATCH + 1) as f32 / BATCH as f32 } else { 0.0 });
        let cards = begun && kind == Kind::Flashcards;
        if !cards {
            ocean.set_card(None);
        }
        let mut stopped = false;
        ui.row().fill().pl(40).pr(40.0 - RAIL).gap(controls::GAP).justify_center().items_center().children(
            |ui| {
                stopped = self.aside(ui, pomodoro);
                if cards {
                    self.cards(ui, ocean, animations);
                } else if begun {
                    self.question(ui, animations);
                } else {
                    first(ui, kind);
                }
            },
        );
        if let Some(run) = self.run.as_ref().filter(|_| cards) {
            run.table.sky(ui);
        }
        if stopped {
            self.stop();
            ui.clear_focus();
            ui.request_repaint();
        }
    }

    fn keys(&mut self, ui: &mut Ui<'_>, animations: bool) {
        let Some(run) = self.run.as_mut().filter(|run| !run.items.is_empty()) else { return };
        if run.course.kind == Kind::Quiz {
            if let Some(did) = Board::keys(ui) {
                self.act(did, animations);
            }
            return;
        }
        run.table.keys(ui, run.flipped);
        if ui.key_pressed(Key::Enter) && run.flipped {
            self.next(animations);
        } else if ui.key_pressed(Key::Enter) || ui.key_pressed(Key::Space) {
            self.flip();
        }
    }

    /// The column on the left: the time, and where the person is. Returns whether they stop.
    fn aside(&self, ui: &mut Ui<'_>, pomodoro: &mut Pomodoro) -> bool {
        let Some(run) = &self.run else { return false };
        let course = &run.course;
        let begun = !run.items.is_empty();
        let mut stopped = false;
        ui.column().w(ASIDE).gap(14).children(|ui| {
            ui.column().w_fill().px(14).gap(14).children(|ui| {
                let title = ui.text(&course.topic).font(look::display()).line_clamp(4);
                title.text_size(23).line_height(30).aria_role(Role::Heading);
                ui.text(clock(run.elapsed())).mono().text_size(42).line_height(50);
                if begun {
                    let (what, so_far) = if course.kind == Kind::Quiz {
                        let done = course.answers.values().filter(|answer| answer.validated);
                        let right = done.clone().filter(|answer| answer.correct).count();
                        ("Question", format!("{} sur {}", many(right, "juste"), done.count()))
                    } else {
                        ("Carte", many(course.revealed_ids.len(), "carte vue"))
                    };
                    fact(ui, &format!("{what} {}", course.current_index + 1), &so_far);
                }
                // Its line is kept while nothing is being written, for the buttons to stay in place.
                ui.column().w_fill().h(22).children(|ui| {
                    if begun && self.waiting() {
                        ui.text("La suite se prépare").muted().text_size(14).line_height(22);
                    }
                });
            });
            pomodoro.show(ui, false);
            let label = if begun { "Arrêter la session" } else { "Annuler" };
            stopped = controls::button(ui, label, Icon::Cross, Look::Outlined);
        });
        stopped
    }

    fn question(&mut self, ui: &mut Ui<'_>, animations: bool) {
        let (onward, notice) = (self.onward("Continuer"), self.notice());
        let Some(run) = &mut self.run else { return };
        run.board.stir(ui, animations);
        let (selected, mark) = run.answer();
        let (label, ready) = if mark.is_some() { onward } else { ("Valider", selected.is_some()) };
        let index = run.course.current_index;
        let asked = Asked {
            item: &run.items[index],
            index,
            selected,
            mark,
            streak: 0,
            open: true,
            bars: None,
            previous: false,
            label,
            ready,
            notice: notice.as_ref().map(|(text, color)| (text.as_str(), *color)),
        };
        if let Some(did) = run.board.show(ui, &asked, animations) {
            self.act(did, animations);
            ui.request_repaint();
        }
    }

    fn cards(&mut self, ui: &mut Ui<'_>, ocean: &Ocean, animations: bool) {
        let (onward, notice) = (self.onward("Carte suivante"), self.notice());
        let Some(run) = &mut self.run else { return };
        let index = run.course.current_index;
        let item = &run.items[index];
        let card =
            Flashcard { front: item.front.clone(), back: item.back.clone(), takeaway: item.takeaway.clone() };
        // A marathon has no last card: there are always some left under this one.
        let shown = Shown { card: &card, index, flipped: run.flipped, left: BATCH };
        run.table.stir(ui, animations);
        run.table.prepare(ui, ocean, Some(&shown));
        let (mut flipped, mut gone) = (false, false);
        ui.column().w_fill().max_w(controls::COLUMN + RAIL).pr(RAIL).children(|ui| {
            flipped = run.table.show(ui, ocean, &shown, animations);
            ui.row().w_fill().pt(BENEATH).gap(24).items_center().children(|ui| {
                ui.column().w_fill().children(|ui| {
                    if let Some((text, color)) = &notice {
                        ui.text(text).text_color(*color).text_size(14).line_height(20).line_clamp(2);
                    }
                });
                if run.flipped {
                    gone = controls::go(ui, onward.0, Some(Icon::ArrowRight), onward.1);
                } else {
                    flipped |= controls::go(ui, "Voir la réponse", Some(Icon::Eye), true);
                }
            });
        });
        if flipped {
            self.flip();
        } else if gone {
            self.next(animations);
        }
        if flipped || gone {
            ui.request_repaint();
        }
    }

    /// Declares the page where a marathon is prepared or taken up.
    pub fn show(&mut self, ui: &mut Ui<'_>, pomodoro: &mut Pomodoro) {
        ui.row().fill().pl(40).pr(40.0 - RAIL).children(|ui| {
            controls::centered(ui, |ui| {
                ui.row().w_fill().gap(controls::GAP).justify_center().items_start().children(|ui| {
                    ui.column().w(ASIDE).pt(8).children(|ui| self.rhythm(ui, pomodoro));
                    ui.column().w_fill().max_w(controls::COLUMN).children(|ui| self.page(ui));
                });
            });
        });
    }

    fn rhythm(&self, ui: &mut Ui<'_>, pomodoro: &mut Pomodoro) {
        ui.column().w_fill().px(14).pb(22).gap(18).children(|ui| {
            let title = ui.text("Ton rythme").font(look::display()).aria_role(Role::Heading);
            title.text_size(24).line_height(32);
            let Some(kept) = self.kept() else { return };
            let days = match kept.streak.current {
                0 => "Pas encore de série".into(),
                days => format!("{} d'affilée", many(days, "jour")),
            };
            let today = jiff::Zoned::now().date();
            let last = kept.streak.last_date.as_deref().and_then(|day| last_day(day, today));
            let last =
                last.map_or("Une session par jour suffit".into(), |day| format!("Dernière session {day}"));
            fact(ui, &days, &last);
            if !kept.best_subject.is_empty() && !kept.best_subject.starts_with("pas assez") {
                fact(ui, &kept.best_subject, "Ton meilleur sujet");
            }
        });
        pomodoro.show(ui, false);
    }

    fn page(&mut self, ui: &mut Ui<'_>) {
        let title = ui.text("Marathon").font(look::display()).aria_role(Role::Heading);
        title.text_size(52).line_height(60);
        ui.column().w_fill().pt(8).children(|ui| {
            let lead = "Des questions qui s'adaptent à tes réponses, jusqu'à ce que tu t'arrêtes";
            ui.text(lead).muted().text_size(17).line_height(26);
        });
        // The session to take up comes over the rest, which would jump if it was shown before.
        let Some(kept) = self.kept() else {
            let width = controls::column_width(ui);
            ui.column().w_fill().pt(40).children(|ui| {
                crate::skeleton::list(ui, width, 4, "Chargement de tes sessions…");
            });
            return;
        };
        let left = kept.active_session.as_ref();
        let resumed = left.is_some_and(|course| {
            let what = if course.kind == Kind::Quiz { "question" } else { "carte" };
            let number = (course.current_index + 1).min(course.items.len().max(1));
            let after = duration(course.elapsed_seconds);
            let detail = format!("Reprendre à la {what} {number}, {}, après {after}", course.subject);
            controls::resume(ui, &course.topic, &detail, |_| {})
        });
        let main = left.is_none();
        let started = self.prepare(ui, main);
        if let Some(kept) = self.kept() {
            let active = kept.active_session.as_ref().map(|course| &course.id);
            history(ui, kept.history.iter().filter(|past| Some(&past.id) != active).take(5));
        }
        if resumed {
            self.resume();
        } else if started {
            self.start();
        }
        if resumed || started {
            ui.clear_focus();
            ui.request_repaint();
        }
    }

    fn prepare(&mut self, ui: &mut Ui<'_>, main: bool) -> bool {
        controls::group(ui, "Nouvelle session");
        let (form, mut started) = (&mut self.form, false);
        field(ui, "Matière", "", &mut form.subject, "Mathématiques, histoire…", 120);
        field(ui, "Sujet précis", "", &mut form.topic, "Suites, Révolution, pH…", 180);
        line(ui, "Mode", "", |ui| {
            let kinds = [(Kind::Quiz, "QCM"), (Kind::Flashcards, "Flashcards")];
            choices(ui, "Mode", &mut form.kind, &kinds)
        });
        line(ui, "Difficulté", "", |ui| {
            use Difficulty::*;
            let levels = [(Easy, "Facile"), (Medium, "Moyen"), (Hard, "Difficile")];
            choices(ui, "Difficulté", &mut form.difficulty, &levels)
        });
        let (ready, notice, keyless) = (self.form.ready(), self.notice(), self.keyless());
        ui.row().w_fill().pt(24).gap(32).items_center().children(|ui| {
            ui.column().w_fill().min_h(48).justify_center().children(|ui| {
                if let Some((text, color)) = &notice {
                    ui.text(text).text_color(*color).text_size(14).line_height(20);
                } else if !ready {
                    let hint = "Renseigne une matière et un sujet précis pour démarrer";
                    ui.text(hint).muted().text_size(14).line_height(20);
                }
            });
            if keyless && controls::press(ui, "Ouvrir les réglages IA", None, Look::Outlined).clicked() {
                self.to_the_ai = true;
                ui.request_repaint();
            }
            let look = if main { Look::Filled } else { Look::Outlined };
            let button = ui.row().disabled(!ready).opacity(if ready { 1.0 } else { 0.4 });
            let pressed = button.children(|ui| controls::button(ui, "Commencer", Icon::Play, look));
            started = pressed && ready;
        });
        started
    }
}

/// While there is nothing to answer yet.
fn first(ui: &mut Ui<'_>, kind: Kind) {
    let what = if kind == Kind::Quiz { "questions" } else { "cartes" };
    ui.column().w_fill().max_w(controls::COLUMN + RAIL).pr(RAIL).gap(10).children(|ui| {
        let text = ui.text(format_args!("QuickNote prépare tes premières {what}…"));
        text.font(look::display()).text_size(28).line_height(38);
        ui.text("Cela peut prendre une minute ou deux, selon l'IA choisie").muted();
    });
}

/// The line at the very top of the window: how far in these three questions.
fn progress(ui: &mut Ui<'_>, share: f32) {
    let smooth = Motion::new(0.5).easing(Easing::CubicBezier(0.2, 0.0, 0.0, 1.0));
    let share = ui.animate_with("progress", share, smooth);
    let line = ui.row().absolute().top(0).left(0).h(2).w(Sizing::Percent(share)).bg(look::CREAM);
    line.children(|_| {});
}

/// Something to know, and a word about it.
fn fact(ui: &mut Ui<'_>, strong: &str, note: &str) {
    ui.column().w_fill().gap(2).children(|ui| {
        ui.text(strong).text_size(16).line_height(24);
        ui.text(note).muted().text_size(14).line_height(20);
    });
}

fn history<'p>(ui: &mut Ui<'_>, sessions: impl Iterator<Item = &'p Past>) {
    let mut sessions = sessions.peekable();
    if sessions.peek().is_none() {
        return;
    }
    controls::group(ui, "Sessions passées");
    for past in sessions {
        let (day, spent) = (local_day(&past.updated_at), duration(past.elapsed_seconds));
        let score = match past.kind {
            Kind::Quiz | Kind::Written => format!("{}/{}", past.correct_count, past.answered_count),
            Kind::Flashcards => {
                format!("{} vue{}", past.revealed_count, controls::plural(past.revealed_count))
            }
        };
        let note = format!("{}, {day}, {spent}", past.subject);
        ui.key(&past.id, |ui| {
            line(ui, &past.topic, &note, |ui| ui.text(&score).mono().muted().response());
        });
    }
}

/// « 45 s », « 3 min 20 s », « 12 min »
fn duration(seconds: u64) -> String {
    match (seconds / 60, seconds % 60) {
        (0, rest) => format!("{rest} s"),
        (minutes, rest) if minutes < 10 && rest > 0 => format!("{minutes} min {rest} s"),
        (minutes, _) => format!("{minutes} min"),
    }
}

/// « 12 juillet »
fn day_and_month(day: jiff::civil::Date) -> String {
    const MONTHS: [&str; 12] = [
        "janvier",
        "février",
        "mars",
        "avril",
        "mai",
        "juin",
        "juillet",
        "août",
        "septembre",
        "octobre",
        "novembre",
        "décembre",
    ];
    format!("{} {}", day.day(), MONTHS[day.month() as usize - 1])
}

/// The day of the server's UTC date on this computer's clock.
fn local_day(written: &str) -> String {
    let Ok(instant) = written.parse::<jiff::Timestamp>() else { return "date inconnue".into() };
    day_and_month(instant.to_zoned(jiff::tz::TimeZone::system()).date())
}

/// « aujourd'hui », « hier », then the date, for a day written « 2026-12-31 ».
fn last_day(written: &str, today: jiff::civil::Date) -> Option<String> {
    let day: jiff::civil::Date = written.parse().ok()?;
    Some(match today.since(day).ok()?.get_days() {
        0 => "aujourd'hui".into(),
        1 => "hier".into(),
        _ => format!("le {}", day_and_month(day)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_said_as_on_the_web() {
        let said = [0, 45, 200, 180, 600, 754].map(duration);
        assert_eq!(said, ["0 s", "45 s", "3 min 20 s", "3 min", "10 min", "12 min"]);
        assert_eq!([clock(0), clock(61), clock(6000)], ["00:00", "01:01", "100:00"]);
        let today = jiff::civil::date(2026, 8, 1);
        let last = |day| last_day(day, today);
        assert_eq!(last("2026-08-01").unwrap(), "aujourd'hui");
        assert_eq!(last("2026-07-31").unwrap(), "hier");
        assert_eq!(last("2025-07-12").unwrap(), "le 12 juillet");
        assert_eq!(last("demain"), None);
        assert_eq!(local_day("demain"), "date inconnue");
    }
}
