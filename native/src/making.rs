//! The page shown while questions or cards are written from a course: a sheet that writes
//! itself, again and again, until they are ready.

use std::time::{Duration, Instant};

use cpui::{Rect, Ui};

use crate::api::Kind;
use crate::controls;
use crate::look;

/// How often the sheet moves on: enough to look smooth, little for a modest computer.
pub const FRAME: Duration = Duration::from_millis(33);

/// A question: its line grows, then its four choices.
const QUESTION: u64 = 900;
/// The line of a question, then the choices one after the other.
const LINE: u64 = 550;
const CHOICE: u64 = 75;
/// Once they are all written, the right choices are marked one by one.
const MARK: u64 = 160;
const HOLD: u64 = 900;
const FADE: u64 = 400;
const QUESTIONS: usize = 4;
const QUIZ: u64 = QUESTIONS as u64 * QUESTION + QUESTIONS as u64 * MARK + HOLD + FADE;

/// A card: its word, the line under it, then the two lines of what it means.
const CARD: u64 = 2600;

/// The sheet of a QCM and the card of flashcards.
const SHEET: (f32, f32) = (280.0, 196.0);

/// From 0 to 1 between `start` and `start + length`, slowing down at the end.
pub fn grown(t: u64, start: u64, length: u64) -> f32 {
    if t <= start {
        return 0.0;
    }
    let x = ((t - start) as f32 / length.max(1) as f32).min(1.0);
    1.0 - (1.0 - x).powi(3)
}

/// How long the drawing has been going, or all of it written when it does not move.
fn moment(since: Instant, moving: bool, cycle: u64) -> u64 {
    match moving {
        true => since.elapsed().as_millis() as u64 % cycle,
        // Everything written, before it fades.
        false => cycle - FADE - 1,
    }
}

/// The right choice of each question, the same every time.
const RIGHT: [usize; QUESTIONS] = [1, 3, 0, 2];
/// How long each question line is, as a share of the sheet.
const LENGTHS: [f32; QUESTIONS] = [0.78, 0.62, 0.86, 0.7];

/// The drawing, moving when `moving`.
pub fn drawing(ui: &mut Ui<'_>, kind: Kind, since: Instant, moving: bool) {
    let (w, h) = SHEET;
    let quiz = kind != Kind::Flashcards;
    let cycle = if quiz { QUIZ } else { CARD };
    let t = moment(since, moving, cycle);
    let shown = 1.0 - grown(t, cycle - FADE, FADE);
    ui.canvas(w, h)
        .aria_label(match kind {
            Kind::Quiz => "Un QCM en train de s'écrire",
            Kind::Written => "Des questions en train de s'écrire",
            Kind::Flashcards => "Des cartes en train de s'écrire",
        })
        .paint(|p| {
            let ink = look::CREAM.alpha(0.58 * shown);
            let faint = look::SOFT.alpha(0.55 * shown);
            if quiz {
                let sheet = Rect::new(0.0, 0.0, w, h);
                p.rounded(sheet, 14.0, look::CREAM.alpha(0.05));
                controls::outline(p, sheet, 14.0, look::CREAM.alpha(0.1));
                let room = w - 48.0;
                for (i, length) in LENGTHS.iter().enumerate() {
                    let begin = i as u64 * QUESTION;
                    let y = 26.0 + i as f32 * 42.0;
                    let line = room * length * grown(t, begin, LINE);
                    if line > 0.5 {
                        p.rounded(Rect::new(24.0, y, line, 6.0), 3.0, ink);
                    }
                    if kind == Kind::Written {
                        // The lines to answer on.
                        for c in 0..2 {
                            let line = room * grown(t, begin + LINE + c as u64 * CHOICE * 2, 300);
                            let rule = Rect::new(24.0, y + 16.0 + c as f32 * 9.0, line, 1.0);
                            p.rect(rule, faint.alpha(0.4 * shown));
                        }
                        continue;
                    }
                    let marked = QUESTIONS as u64 * QUESTION + i as u64 * MARK;
                    for c in 0..4 {
                        let seen = grown(t, begin + LINE + c as u64 * CHOICE, 220);
                        if seen <= 0.0 {
                            continue;
                        }
                        let centre = (29.0 + c as f32 * 30.0, y + 20.0);
                        p.circle(centre, 4.5, 1.2, faint.alpha(0.55 * shown * seen));
                        let right = grown(t, marked, MARK + 120);
                        if c == RIGHT[i] && right > 0.0 {
                            p.circle(centre, 1.6 * right, 3.2 * right, look::GOOD.alpha(shown * right));
                        }
                    }
                }
            } else {
                // Two cards already written under the one being written.
                for (step, alpha) in [(16.0, 0.025), (8.0, 0.04)] {
                    let card = Rect::new(step, step, w - 16.0, h - 16.0);
                    p.rounded(card, 14.0, look::CREAM.alpha(alpha));
                    controls::outline(p, card, 14.0, look::CREAM.alpha(0.06));
                }
                let card = Rect::new(0.0, 0.0, w - 16.0, h - 16.0);
                p.rounded(card, 14.0, look::SEA);
                p.rounded(card, 14.0, look::CREAM.alpha(0.05));
                controls::outline(p, card, 14.0, look::CREAM.alpha(0.1));
                let middle = card.w / 2.0;
                let word = 120.0 * grown(t, 0, 500);
                if word > 0.5 {
                    p.rounded(
                        Rect::new(middle - word / 2.0, 52.0, word, 9.0),
                        4.5,
                        look::CREAM.alpha(0.7 * shown),
                    );
                }
                let rule = (card.w - 64.0) * grown(t, 500, 300);
                if rule > 0.5 {
                    p.rect(Rect::new(middle - rule / 2.0, 86.0, rule, 1.0), look::CREAM.alpha(0.12 * shown));
                }
                for (i, (length, start)) in [(150.0, 800), (104.0, 1250)].into_iter().enumerate() {
                    let line = length * grown(t, start, 450);
                    if line > 0.5 {
                        p.rounded(
                            Rect::new(middle - length / 2.0, 108.0 + i as f32 * 20.0, line, 6.0),
                            3.0,
                            ink,
                        );
                    }
                }
            }
        });
    if moving {
        ui.request_repaint_after(FRAME);
    }
}

/// « 12 s », « 1 min 05 ».
pub fn lasted(since: Instant) -> String {
    let seconds = since.elapsed().as_secs();
    match seconds {
        0..60 => format!("{seconds} s"),
        _ => format!("{} min {:02}", seconds / 60, seconds % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_grows_once_and_stays() {
        assert_eq!(grown(0, 100, 200), 0.0);
        assert_eq!(grown(100, 100, 200), 0.0);
        let half = grown(200, 100, 200);
        assert!(half > 0.5 && half < 1.0, "it slows down at the end: {half}");
        assert_eq!(grown(300, 100, 200), 1.0);
        assert_eq!(grown(10_000, 100, 200), 1.0);
    }

    #[test]
    fn without_animations_everything_is_written() {
        let t = moment(Instant::now(), false, QUIZ);
        assert_eq!(grown(t, QUIZ - FADE, FADE), 0.0, "not faded");
        let last = (QUESTIONS as u64 - 1) * QUESTION + LINE + 3 * CHOICE + 220;
        assert!(t >= last && t >= QUESTIONS as u64 * QUESTION + QUESTIONS as u64 * MARK + 120);
    }
}
