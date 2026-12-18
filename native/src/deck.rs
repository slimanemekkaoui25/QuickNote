//! A deck or a quiz before it is played: go on where the last session stopped, start over, look at the
//! scores so far.

use std::path::PathBuf;
use std::sync::Arc;

use cpui::accesskit::Role;
use cpui::{CursorIcon, Easing, Frame, Motion, Rect, Sizing, Ui};

use crate::api::{DeckContent, Document, Session, Strategy, Trouble};
use crate::card::{self, Flashcard, SMALL, SMALL_RADIUS};
use crate::controls::{self, ASIDE, Look, RAIL};
use crate::icons::Icon;
use crate::look;
use crate::ocean::Ocean;
use crate::reader::{ask_paper, paper_place};
use crate::rework::{Done, Rework};
use crate::session::segments;
use crate::warp::{Picture, Pose, Warp};

const FAN: u32 = 1;
/// How many cards the fan shows.
const SHOWN: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    Back,
    Play(Strategy),
    Retry,
    /// Writes down its questions or its cards.
    Save,
    /// What was being written is given up, and whether it was to go somewhere else.
    Free(bool),
    /// Puts it on paper, in that file.
    Paper(PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Home,
    Chat,
    Courses,
    /// The document it was made of.
    Reader,
    /// The texts to read again.
    Corrections,
}

impl Origin {
    pub fn name(self) -> &'static str {
        match self {
            Origin::Home => "Accueil",
            Origin::Chat => "Chat",
            Origin::Courses => "Mes cours",
            Origin::Reader => "Le cours",
            Origin::Corrections => "Textes à relire",
        }
    }
}

pub struct Deck {
    pub document: Document,
    content: Option<Result<DeckContent, Trouble>>,
    pub shuffle: bool,
    /// Where it was opened from, and the way out leads back.
    pub origin: Origin,
    /// A session is being opened.
    opening: bool,
    trouble: Option<String>,
    /// Its questions or its cards, being written.
    pub rework: Option<Rework>,
    fan: Vec<Arc<Picture>>,
    fan_scale: f32,
    spread: f32,
    warp: Warp,
}

impl Deck {
    pub fn new(document: Document) -> Deck {
        Deck {
            document,
            content: None,
            shuffle: true,
            origin: Origin::Courses,
            opening: false,
            trouble: None,
            rework: None,
            fan: Vec::new(),
            fan_scale: 0.0,
            spread: 0.0,
            warp: Warp::default(),
        }
    }

    pub fn filled(&mut self, content: Result<DeckContent, Trouble>) {
        self.content = Some(content);
        self.fan.clear();
    }

    /// Whether leaving would lose something.
    pub fn busy(&self) -> bool {
        self.rework.as_ref().is_some_and(Rework::busy)
    }

    /// Writes its questions or its cards.
    pub fn edit(&mut self) {
        if let Some(Ok(content)) = &self.content {
            self.rework = Some(Rework::new(self.quiz(), &content.cards, content.version));
        }
    }

    /// They were written down, or not. Returns whether to read it again.
    pub fn rewritten(&mut self, answer: Result<(), Trouble>) -> bool {
        match (&mut self.rework, answer) {
            (Some(rework), Err(trouble)) => rework.refused(&trouble),
            // Someone else's change: what is being written stays.
            (Some(rework), Ok(())) if !rework.saving() => {}
            (_, Err(trouble)) => self.trouble = Some(trouble.text),
            (_, Ok(())) => {
                (self.rework, self.content, self.trouble) = (None, None, None);
                return true;
            }
        }
        false
    }

    pub fn quiz(&self) -> bool {
        self.document.artifact_type.as_deref() == Some("quiz")
    }

    /// Whether its questions are answered in writing.
    fn written(&self) -> bool {
        self.document.artifact_type.as_deref() == Some("written")
    }

    pub fn loaded(&self) -> bool {
        self.content.is_some()
    }

    /// What it says on paper.
    pub fn text(&self) -> Option<&str> {
        Some(&self.content.as_ref()?.as_ref().ok()?.text)
    }

    /// The version of what is shown.
    pub fn version(&self) -> Option<u64> {
        Some(self.content.as_ref()?.as_ref().ok()?.version)
    }

    pub fn resumable(&self) -> Option<&Session> {
        self.content.as_ref()?.as_ref().ok()?.sessions.resumable.as_ref()
    }

    /// The session asked for could not be opened.
    pub fn refused(&mut self, text: String) {
        self.opening = false;
        self.trouble = Some(text);
    }

    /// Declares the screen. The choice is made once: the next ones wait for the server.
    pub fn show(&mut self, ui: &mut Ui<'_>, ocean: &Ocean, animations: bool) -> Option<Choice> {
        if let Some(rework) = &mut self.rework {
            let name = display_name(&self.document.name);
            return match ui.key("rework", |ui| rework.show(ui, name))? {
                Done::Save => Some(Choice::Save),
                Done::Left(called) => {
                    self.rework = None;
                    Some(Choice::Free(called))
                }
            };
        }
        if let Some(to) = paper_place(ui) {
            return Some(Choice::Paper(to));
        }
        let mut choice = None;
        ui.row().fill().pl(40).pr(40.0 - RAIL).children(|ui| {
            controls::centered(ui, |ui| {
                ui.row().w_fill().gap(controls::GAP).justify_center().items_start().children(|ui| {
                    // As far down as the middle of the title.
                    ui.column().w(ASIDE).pt(8).gap(8).children(|ui| {
                        let back = self.origin.name();
                        if controls::button(ui, back, Icon::ArrowLeft, Look::Outlined) {
                            choice = Some(Choice::Back);
                        }
                        let some = matches!(&self.content, Some(Ok(content)) if !content.cards.is_empty());
                        let label =
                            if self.quiz() { "Modifier les questions" } else { "Modifier les cartes" };
                        // The points of a written question come with their place in the course.
                        let some = some && !self.written();
                        if some && !self.opening && controls::button(ui, label, Icon::Pen, Look::Outlined) {
                            self.edit();
                            ui.request_repaint();
                        }
                    });
                    ui.column().w_fill().max_w(controls::COLUMN).children(|ui| {
                        self.heading(ui);
                        choice = choice.take().or(self.body(ui, ocean, animations));
                    });
                });
            });
        });
        choice
    }

    fn heading(&self, ui: &mut Ui<'_>) {
        let name = display_name(&self.document.name).to_string();
        let long = name.chars().count() > 34;
        let title = ui.text(&name).font(look::display()).aria_role(Role::Heading);
        let (size, line) = if long { (38, 46) } else { (52, 60) };
        title.text_size(size).line_height(line);
        ui.column().w_fill().pt(12).children(|ui| {
            ui.text(description(&self.document)).muted().text_size(17).line_height(26);
        });
        if let Some(text) = &self.trouble {
            ui.column().w_fill().pt(20).children(|ui| ui.text(text).text_color(look::BAD).response());
        }
    }

    fn body(&mut self, ui: &mut Ui<'_>, ocean: &Ocean, animations: bool) -> Option<Choice> {
        let content = match &self.content {
            None => {
                let what = match (self.quiz(), self.written()) {
                    (true, _) => "Chargement du QCM…",
                    (_, true) => "Chargement des questions…",
                    _ => "Chargement des cartes…",
                };
                let width = controls::column_width(ui);
                ui.column().w_fill().pt(40).children(|ui| crate::skeleton::text(ui, width, 8, what));
                return None;
            }
            Some(Err(trouble)) => {
                let text = trouble.text.clone();
                let mut again = false;
                ui.column().w_fill().pt(40).gap(18).children(|ui| {
                    ui.text(text).text_color(look::BAD);
                    again = controls::button(ui, "Réessayer", Icon::Play, Look::Outlined);
                });
                return again.then_some(Choice::Retry);
            }
            Some(Ok(content)) => content.clone(),
        };
        let mut choice = None;
        let resumable = content.sessions.resumable.as_ref();
        if let Some(session) = resumable
            && resume(ui, session)
        {
            choice = Some(Choice::Play(Strategy::Resume));
        }
        let again = resumable.is_some() || content.sessions.items.iter().any(|s| s.status == "completed");
        let (quiz, written) = (self.quiz(), self.written());
        if !quiz && !written {
            self.prepare(&content, ui.scale_factor(), ocean);
        }
        if self.start(ui, content.cards.len(), again, resumable.is_none(), animations) {
            choice = Some(Choice::Play(Strategy::Restart));
        }
        controls::group(ui, "Réglages");
        let shuffle = match (quiz, written) {
            (true, _) => "Mélanger les questions et les réponses",
            (_, true) => "Mélanger les questions",
            _ => "Mélanger les cartes",
        };
        let (_, setting) = ui.row().w_fill().h(72).children_with_response(|ui| {
            ui.text(shuffle).text_size(16);
            ui.spacer();
            // As wide as what is drawn, like the switches of the settings.
            ui.row().w(18).children(|ui| {
                ui.checkbox(&mut self.shuffle, "").aria_label(shuffle);
            });
        });
        if setting.hovered() {
            ui.set_cursor(CursorIcon::Pointer);
        }
        if setting.clicked() {
            self.shuffle = !self.shuffle;
        }
        let asked = quiz || written;
        let note = if asked { "Les questions, puis le corrigé" } else { "Chaque carte avec sa réponse" };
        let (save, _) = controls::line(ui, "Enregistrer en PDF", note, |ui| {
            controls::press(ui, "Créer le PDF", None, Look::Small).clicked()
        });
        if save {
            ask_paper(ui, &self.document);
        }
        attempts(ui, &content.sessions.items);
        if self.opening {
            return None;
        }
        self.opening = choice.is_some();
        choice
    }

    /// The panel that starts the deck over, with its cards fanned out.
    fn start(&mut self, ui: &mut Ui<'_>, count: usize, again: bool, main: bool, animations: bool) -> bool {
        let mut started = false;
        let (quiz, plural) = (self.quiz() || self.written(), if count > 1 { "s" } else { "" });
        let (mode, title, how) = if self.written() {
            (
                "Mode réponse écrite",
                format!("{count} question{plural} à expliquer avec tes mots"),
                "L'IA compare ta réponse à ton cours et montre ce qui manque. Le dernier mot est pour toi.",
            )
        } else if quiz {
            (
                "Mode QCM",
                format!("{count} question{plural} pour vérifier tes acquis"),
                "Chaque réponse est corrigée immédiatement avec une explication.",
            )
        } else {
            (
                "Mode flashcards",
                format!("{count} carte{plural} à parcourir à ton rythme"),
                "Retourne chaque carte après avoir cherché la réponse de tête, puis dis si tu savais.",
            )
        };
        let (fill, edge) = (look::CREAM.alpha(0.045), look::CREAM.alpha(0.16));
        ui.column().w_fill().pt(40).children(|ui| {
            let panel = ui
                .row()
                .w_fill()
                .min_h(if quiz { 0 } else { 304 })
                .rounded(16)
                .bg(fill)
                .border(1, edge)
                .overflow_hidden();
            let (_, panel) = panel.children_with_response(|ui| {
                let width = if quiz { Sizing::FILL } else { Sizing::Percent(0.44) };
                ui.column().w(width).pl(32).pr(if quiz { 32 } else { 0 }).pt(28).pb(28).gap(8).children(
                    |ui| {
                        ui.text(mode).muted().text_size(14);
                        ui.text(&title).font(look::display()).text_size(28).line_height(36);
                        ui.text(how).muted().line_height(23);
                        ui.column().pt(12).children(|ui| {
                            let label = if again { "Recommencer" } else { "Commencer" };
                            let look = if main { Look::Filled } else { Look::Outlined };
                            started = controls::button(ui, label, Icon::Play, look);
                        });
                    },
                );
                if quiz {
                    return;
                }
                let revision = u64::from(self.spread.to_bits()) ^ (u64::from(self.fan_scale.to_bits()) << 32);
                let fan = ui.custom_area(FAN, Sizing::FILL, Sizing::FILL);
                fan.revision(revision ^ self.fan.len() as u64).pointer_events_none();
            });
            let open = if panel.hovered() && animations { 1.0 } else { 0.0 };
            let slow = Motion::new(0.55).easing(Easing::CubicBezier(0.2, 0.0, 0.0, 1.0));
            self.spread = ui.animate_with("fan", open, slow);
        });
        started
    }

    fn prepare(&mut self, content: &DeckContent, scale: f32, ocean: &Ocean) {
        if !self.fan.is_empty() && self.fan_scale == scale {
            return;
        }
        self.fan_scale = scale;
        let shown = content.cards.len().min(SHOWN);
        let middle = shown / 2;
        self.fan = (0..shown)
            .filter_map(|i| {
                let item = &content.cards[i];
                let card = Flashcard { front: item.front.clone(), ..Flashcard::default() };
                let picture = card::small(&card, i + 1, i == middle, scale).ok()?;
                let water = i != middle;
                Some(Arc::new(if water { ocean.compose(&picture, SMALL_RADIUS * scale) } else { picture }))
            })
            .collect();
    }

    pub fn paint(&mut self, tag: u32, frame: &mut Frame<'_>, rect: Rect) {
        if tag != FAN {
            return;
        }
        let middle = self.fan.len() / 2;
        let center = (rect.x + rect.w * 0.46, rect.y + 52.0 + SMALL.1 / 2.0);
        // The one in the middle lies over the others.
        let order =
            (0..self.fan.len()).filter(|&i| i != middle).chain((middle < self.fan.len()).then_some(middle));
        for i in order {
            let offset = i as f32 - middle as f32;
            let open = self.spread;
            let pose = Pose {
                roll: offset * (7.0 + open),
                shift: (offset * (50.0 + 8.0 * open), offset * offset * (7.0 + open) - 8.0 * open),
                ..Pose::FLAT
            };
            self.warp.draw(frame, &self.fan[i], center, pose);
        }
    }
}

/// The session left unfinished: the one thing to do next.
fn resume(ui: &mut Ui<'_>, session: &Session) -> bool {
    let written = session.kind == "written";
    let quiz = written || session.kind == "quiz";
    let mark = |id: &String| {
        if quiz {
            let answer = session.state.answers.get(id).filter(|answer| answer.validated)?;
            let missed = if written { look::UNSURE } else { look::BAD };
            return Some(if answer.correct { look::GOOD } else { missed });
        }
        session.state.ratings.get(id).map(|rating| rating.color())
    };
    let marks: Vec<_> = session.item_order.iter().map(mark).collect();
    let done = marks.iter().flatten().count();
    let good = marks.iter().flatten().filter(|color| **color == look::GOOD).count();
    let plural = if good > 1 { "s" } else { "" };
    let what = if quiz { "question" } else { "carte" };
    let title = format!("Reprendre à la {what} {}", session.state.current_index + 1);
    let detail = match (quiz, done) {
        (true, 0) => "Aucune question corrigée pour l'instant".into(),
        (true, _) if written => {
            let points = crate::controls::many(session.score.correct, "point trouvé");
            format!("{points}, tes réponses sont enregistrées")
        }
        (true, _) => format!("{good} juste{plural} sur {done}, tes réponses sont enregistrées"),
        _ => format!("{good} carte{plural} acquise{plural} sur {done}, ta progression est enregistrée"),
    };
    controls::resume(ui, &title, &detail, |ui| {
        let bars = ui.column().w_fill().max_w(320).pt(10);
        bars.children(|ui| segments(ui, &marks, Some(session.state.current_index)));
    })
}

/// The last five sessions played to the end.
fn attempts(ui: &mut Ui<'_>, sessions: &[Session]) {
    let completed: Vec<_> = sessions.iter().filter(|s| s.status == "completed").take(5).collect();
    if completed.is_empty() {
        return;
    }
    controls::group(ui, "Dernières tentatives");
    let line = look::CREAM.alpha(0.08);
    for session in completed {
        let (known, total) = (session.score.correct, session.score.total);
        ui.column().w_fill().children(|ui| {
            ui.row().w_fill().h(68).children(|ui| {
                ui.column().gap(2).children(|ui| {
                    let what = match session.kind.as_str() {
                        "quiz" => "bonnes réponses",
                        "written" => "points trouvés",
                        _ => "cartes acquises",
                    };
                    ui.text(format_args!("{known}/{total} {what}")).text_size(16);
                    ui.text(local_date(session.completed_at.as_deref().unwrap_or(&session.updated_at)))
                        .muted()
                        .text_size(14);
                });
                ui.spacer();
                if total > 0 {
                    let share = (known as f32 / total as f32 * 100.0).round();
                    ui.text(format_args!("{share} %")).mono().muted();
                }
            });
            ui.row().w_fill().h(1).bg(line).children(|_| {});
        });
    }
}

/// « 12 déc. 2026, 14:55 » for the server's UTC date, on this computer's clock.
pub fn local_date(written: &str) -> String {
    const MONTHS: [&str; 12] =
        ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];
    let Ok(instant) = written.parse::<jiff::Timestamp>() else { return String::new() };
    let at = instant.to_zoned(jiff::tz::TimeZone::system());
    let month = MONTHS[at.month() as usize - 1];
    format!("{} {month} {}, {:02}:{:02}", at.day(), at.year(), at.hour(), at.minute())
}

/// The format has its own place, so the title drops it.
pub fn display_name(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((start, end)) if !start.is_empty() && extension(end) => start,
        _ => name,
    }
}

pub fn extension(end: &str) -> bool {
    (1..=5).contains(&end.len()) && end.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// « Maths, créé par QuickNote »
pub fn description(document: &Document) -> String {
    let subject = document.subject.as_deref().filter(|s| !s.is_empty()).unwrap_or("Sans matière");
    let pages = document.page_count.unwrap_or(0);
    let origin = if document.generated_by_ai || document.source.as_deref() == Some("ai") {
        "créé par QuickNote".into()
    } else if document.artifact_type.as_deref() == Some("manual-course") {
        "écrit par toi".into()
    } else if pages > 0 {
        format!("{pages} page{}", if pages > 1 { "s" } else { "" })
    } else {
        return subject.into();
    };
    format!("{subject}, {origin}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_lose_their_format_and_nothing_else() {
        let names = ["Dérivées.md", "Cours 1.2 sur la paix", ".env", "Sans format", "v2.tar.gz"];
        let shown = names.map(display_name);
        assert_eq!(shown, ["Dérivées", "Cours 1.2 sur la paix", ".env", "Sans format", "v2.tar"]);
    }

    #[test]
    fn dates_are_read_and_anything_else_is_left_out() {
        assert!(local_date("2026-07-12T13:55:07.875Z").contains("juil. 2026, "));
        assert_eq!(local_date("hier"), "");
    }
}
