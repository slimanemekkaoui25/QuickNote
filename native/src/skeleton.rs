//! In place of what is still being read: the shape of what is coming, faintly, breathing slowly
//! while animations are on. The words it stands for are said to screen readers.

use std::cell::Cell;
use std::time::{Duration, Instant};

use cpui::{Rect, Ui};

use crate::look;

thread_local! {
    /// Whether it breathes: the animations of the window drawn on this thread, told every frame.
    static MOVING: Cell<bool> = const { Cell::new(true) };
    /// Whether what it stands for can still come: with no folder open, nothing will.
    static AWAITED: Cell<bool> = const { Cell::new(true) };
}

/// One breath, and how often it is drawn again: slow and seldom, it is only waiting.
const BREATH: f32 = 1.6;
const FRAME: Duration = Duration::from_millis(50);
/// How many breaths before it holds still: what still waits after that needs no more drawing.
const BREATHS: f32 = 2.0;

pub fn moving(moving: bool) {
    MOVING.set(moving);
}

/// Whether what is waited for can come at all: without a folder it stays still.
pub fn awaited(awaited: bool) {
    AWAITED.set(awaited);
}

/// Whether the window's animations are on, as last told.
pub fn animated() -> bool {
    MOVING.get()
}

/// How light the bars are now: a breath goes from the faintest and back to it.
fn ink(ui: &mut Ui<'_>) -> f32 {
    let shown = match MOVING.get() && AWAITED.get() {
        true => {
            let begun = ui.local_mut("skeleton", Instant::now, |begun| *begun);
            let breaths = begun.elapsed().as_secs_f32() / BREATH;
            if breaths < BREATHS {
                ui.request_repaint_after(FRAME);
            }
            0.5 - 0.5 * (breaths.min(BREATHS) * std::f32::consts::TAU).cos()
        }
        false => 0.0,
    };
    0.05 + 0.04 * shown
}

/// The widths of the lines of a paragraph, as shares of the page: never twice the same rhythm.
const RAGGED: [f32; 7] = [0.97, 0.93, 0.99, 0.88, 0.95, 0.91, 0.62];

/// A title over paragraphs, `lines` of them.
pub fn text(ui: &mut Ui<'_>, width: f32, lines: usize, said: &str) {
    let width = width.max(120.0);
    let height = 46.0 + lines as f32 * 26.0 + (lines / 4) as f32 * 14.0;
    let ink = look::CREAM.alpha(ink(ui));
    ui.canvas(width, height).aria_label(said).paint(|p| {
        p.rounded(Rect::new(0.0, 0.0, width * 0.42, 18.0), 9.0, ink);
        let mut y = 46.0;
        for line in 0..lines {
            let share = if line + 1 == lines { 0.48 } else { RAGGED[line % RAGGED.len()] };
            p.rounded(Rect::new(0.0, y, width * share, 10.0), 5.0, ink);
            y += 26.0;
            if line % 4 == 3 {
                y += 14.0;
            }
        }
    });
}

/// Lines of a list: a name and what it is, over a hairline, `rows` of them.
pub fn list(ui: &mut Ui<'_>, width: f32, rows: usize, said: &str) {
    const ROW: f32 = 68.0;
    let width = width.max(120.0);
    let a = ink(ui);
    let (ink, faint) = (look::CREAM.alpha(a), look::CREAM.alpha(a * 0.7));
    ui.canvas(width, rows as f32 * ROW).aria_label(said).paint(|p| {
        for row in 0..rows {
            let y = row as f32 * ROW;
            let share = RAGGED[(row * 3) % RAGGED.len()];
            p.rounded(Rect::new(0.0, y + 16.0, width * 0.46 * share, 12.0), 6.0, ink);
            p.rounded(Rect::new(0.0, y + 38.0, width * 0.3 * share, 9.0), 4.5, faint);
            p.rect(Rect::new(0.0, y + ROW - 1.0, width, 1.0), look::CREAM.alpha(0.06));
        }
    });
}

/// Short entries one under the other, as the list of conversations.
pub fn entries(ui: &mut Ui<'_>, width: f32, count: usize, said: &str) {
    const ENTRY: f32 = 42.0;
    let ink = look::CREAM.alpha(ink(ui));
    ui.canvas(width, count as f32 * ENTRY).aria_label(said).paint(|p| {
        for entry in 0..count {
            let share = RAGGED[(entry * 2 + 1) % RAGGED.len()] * 0.7;
            p.rounded(Rect::new(14.0, entry as f32 * ENTRY + 15.0, (width - 28.0) * share, 11.0), 5.5, ink);
        }
    });
}
