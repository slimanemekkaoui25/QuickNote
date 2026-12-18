//! The end of a session: the score, what it means, and every card or question with its answer.

use cpui::accesskit::Role;
use cpui::{Color, Font, FontKind, Frame, Rect, Sizing, StrokeStyle, Ui};

use crate::api::Session;
use crate::controls::{self, Look, RAIL};
use crate::icons::Icon;
use crate::look;
use crate::rich::{Paragraph, Setting, lay, spoken};
use crate::session::{Exit, segments};
use crate::written::score;

/// The first tag of the entries, one after the other.
const ENTRY: u32 = 1000;
const QUESTION: Setting = Setting { kind: FontKind::Ui, size: 17.0, line_height: 24.0, balance: false };
const ANSWER: Setting = Setting { kind: FontKind::Ui, size: 15.0, line_height: 22.0, balance: false };
/// Where the question starts, after the number, and the answers, after the labels of cards and of
/// questions.
const INDENT: f32 = 48.0;
const LABEL: (f32, f32) = (88.0, 122.0);
const BETWEEN: f32 = 6.0;

/// What the results say of one card or question.
pub struct Line {
    pub good: bool,
    pub color: Color,
    pub question: String,
    /// What each answer is, the answer, and its colour.
    pub answers: Vec<(&'static str, String, Color)>,
}

struct Entry {
    question: Paragraph,
    answers: Vec<Paragraph>,
    spoken: String,
}

impl Entry {
    fn height(&self) -> f32 {
        let answers: f32 = self.answers.iter().map(|answer| answer.height + BETWEEN).sum();
        (20.0 + 4.0 + self.question.height + 12.0 + answers - BETWEEN + 20.0).ceil()
    }
}

pub struct Results {
    title: String,
    sentence: &'static str,
    /// Questions, with choices or written, rather than cards.
    quiz: bool,
    written: bool,
    lines: Vec<Line>,
    /// The width and scale the entries are laid out for.
    made_for: (f32, f32),
    entries: Vec<Entry>,
}

impl Results {
    pub fn new(session: &Session, lines: Vec<Line>) -> Results {
        let written = session.kind == "written";
        let quiz = written || session.kind == "quiz";
        let good = lines.iter().filter(|line| line.good).count();
        let what = match (quiz, good > 1) {
            (true, true) => "bonnes réponses",
            (true, false) => "bonne réponse",
            (false, true) => "cartes acquises",
            (false, false) => "carte acquise",
        };
        let title = match written {
            true => score(session.score.correct, session.score.total),
            false => format!("{good} {what} sur {}", lines.len()),
        };
        let sentence = sentence(session);
        Results { title, sentence, quiz, written, lines, made_for: (0.0, 0.0), entries: Vec::new() }
    }

    fn label(&self) -> f32 {
        if self.quiz { LABEL.1 } else { LABEL.0 }
    }

    fn arrange(&mut self, width: f32, scale: f32) {
        if self.made_for == (width, scale) {
            return;
        }
        self.made_for = (width, scale);
        let (room, label) = (width - INDENT, self.label());
        let mut texts = Vec::new();
        for line in &self.lines {
            texts.push((&*line.question, QUESTION, room));
            texts.extend(line.answers.iter().map(|(_, text, _)| (&**text, ANSWER, room - label)));
        }
        let mut laid = lay(&texts, scale).unwrap_or_default().into_iter();
        self.entries.clear();
        let name = if self.quiz { "Question" } else { "Carte" };
        for (i, line) in self.lines.iter().enumerate() {
            let Some(question) = laid.next() else { return };
            let answers = laid.by_ref().take(line.answers.len()).collect();
            let mut words = format!("{name} {} : {}", i + 1, spoken(&line.question));
            for (label, text, _) in &line.answers {
                words += &match label.is_empty() {
                    true => format!(", {}", spoken(text)),
                    false => format!(". {label} : {}", spoken(text)),
                };
            }
            self.entries.push(Entry { question, answers, spoken: words });
        }
    }

    /// Returns how the person goes on, if they do.
    pub fn show(&mut self, ui: &mut Ui<'_>, bars: &[Option<Color>]) -> Option<Exit> {
        self.arrange(controls::column_width(ui), ui.scale_factor());
        let mut exit = None;
        let page = ui.column().w_fill().h_fill().max_w(controls::COLUMN + RAIL);
        page.children(|ui| {
            controls::centered(ui, |ui| {
                let title = ui.text(&self.title).font(look::display()).aria_role(Role::Heading);
                title.text_size(48).line_height(58);
                ui.column().w_fill().pt(28).children(|ui| segments(ui, bars, None));
                if !self.sentence.is_empty() {
                    ui.column().w_fill().pt(24).children(|ui| {
                        ui.text(self.sentence).muted().text_size(17).line_height(26);
                    });
                }
                ui.row().w_fill().pt(28).gap(12).items_center().children(|ui| exit = self.again(ui));
                let groups =
                    if self.quiz { ["À revoir", "Réussies"] } else { ["À retravailler", "Acquises"] };
                for (name, good) in groups.into_iter().zip([false, true]) {
                    if !self.lines.iter().any(|line| line.good == good) {
                        continue;
                    }
                    controls::group(ui, name);
                    for (i, entry) in self.entries.iter().enumerate() {
                        if self.lines[i].good != good {
                            continue;
                        }
                        let area = ui.custom_area(ENTRY + i as u32, Sizing::FILL, entry.height());
                        area.revision(0)
                            .aria_role(Role::Article)
                            .aria_label(&entry.spoken)
                            .pointer_events_none();
                    }
                }
            })
        });
        exit
    }

    /// The ways on. What was missed comes first, where it can be asked again alone.
    fn again(&self, ui: &mut Ui<'_>) -> Option<Exit> {
        let missed = self.lines.iter().filter(|line| !line.good).count();
        if !self.quiz || missed == 0 {
            return controls::button(ui, "Recommencer", Icon::Play, Look::Filled).then_some(Exit::Restart);
        }
        let label: String = match (self.written, missed) {
            (false, 1) => "Revoir mon erreur".into(),
            (false, _) => format!("Revoir mes {missed} erreurs"),
            (true, 1) => "Réécrire ma réponse incomplète".into(),
            (true, _) => format!("Réécrire mes {missed} réponses incomplètes"),
        };
        let mistakes = controls::button(ui, &label, Icon::Play, Look::Filled);
        let restart = controls::press(ui, "Recommencer", None, Look::Outlined).clicked();
        mistakes.then_some(Exit::Mistakes).or(restart.then_some(Exit::Restart))
    }

    pub fn paint(&self, tag: u32, frame: &mut Frame<'_>, rect: Rect) {
        let Some(i) = tag.checked_sub(ENTRY).map(|i| i as usize) else { return };
        let (Some(entry), Some(line)) = (self.entries.get(i), self.lines.get(i)) else { return };
        let clip = frame.bounds();
        let tile = Rect::new(rect.x + 0.5, rect.y + 20.5, 31.0, 31.0);
        frame.stroke_rounded(tile, 6.0, StrokeStyle::new(1.0), line.color.alpha(0.55), clip);
        let (font, number) = (Font::mono(14.0), (i + 1).to_string());
        let x = tile.x + (tile.w - frame.measure(font, &number)) / 2.0;
        frame.text(font, (x, tile.y + 20.5), &number, line.color, clip);
        let mut y = rect.y + 24.0;
        entry.question.draw(frame, (rect.x + INDENT, y), look::CREAM, clip);
        y += entry.question.height + 12.0;
        for ((label, _, color), answer) in line.answers.iter().zip(&entry.answers) {
            frame.text(Font::ui(14.0), (rect.x + INDENT, y + 16.0), label, look::SOFT, clip);
            answer.draw(frame, (rect.x + INDENT + self.label(), y), *color, clip);
            y += answer.height + BETWEEN;
        }
        frame.rect(Rect::new(rect.x, rect.bottom() - 1.0, rect.w, 1.0), look::CREAM.alpha(0.08));
    }
}

/// What the result means, in the same words as the rest of QuickNote.
fn sentence(session: &Session) -> &'static str {
    let assessment = &session.assessment;
    if assessment.status != "complete" {
        return "";
    }
    match (assessment.outcome.evidence_type.as_str(), assessment.outcome.band.as_str()) {
        (_, "needs-support") if session.kind == "written" => {
            "Relis d'abord ce qui manquait, puis réécris tes réponses sans regarder le cours."
        }
        (_, "developing") if session.kind == "written" => {
            "Une bonne partie y est. Réécris les réponses incomplètes pour retrouver ce qui manque."
        }
        (_, "secure") if session.kind == "written" => {
            "Tu sais l'expliquer avec tes mots. Ces questions reviendront plus tard, pour vérifier que \
             ça tient."
        }
        ("exposure-only", _) => {
            "Les cartes ont été parcourues. Un QCM court permettra maintenant de vérifier ce que tu \
             peux rappeler sans aide."
        }
        (_, "needs-support") => {
            "Revois d'abord les réponses incorrectes, puis refais un test plus court et plus guidé."
        }
        (_, "developing") => {
            "La notion progresse. Reprends les erreurs avant de passer à des questions plus difficiles."
        }
        (_, "secure") => {
            "Le rappel est solide sur cette tentative. La prochaine étape peut demander davantage de \
             transfert et de justification."
        }
        _ => "",
    }
}
