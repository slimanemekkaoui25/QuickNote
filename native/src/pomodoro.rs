//! The Pomodoro: time to work, then time to rest, one after the other until it is stopped. It goes on
//! whatever screen is shown.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use cpui::accesskit::Role;
use cpui::{Align, Font, FontWeight, Rect, Response, Side, Ui};
use serde::{Deserialize, Serialize};

use crate::controls::{self, Look, outline};
use crate::icons::Icon;
use crate::look;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Focus,
    Rest,
}

impl Phase {
    fn other(self) -> Phase {
        match self {
            Phase::Focus => Phase::Rest,
            Phase::Rest => Phase::Focus,
        }
    }
}

/// How long each lasts, in minutes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Durations {
    focus_minutes: u64,
    break_minutes: u64,
}

impl Default for Durations {
    fn default() -> Durations {
        Durations { focus_minutes: 25, break_minutes: 5 }
    }
}

const SHORTEST: u64 = 1;
const LONGEST: u64 = 180;

impl Durations {
    fn of(&self, phase: Phase) -> Duration {
        let minutes = match phase {
            Phase::Focus => self.focus_minutes,
            Phase::Rest => self.break_minutes,
        };
        Duration::from_secs(minutes.clamp(SHORTEST, LONGEST) * 60)
    }
}

#[derive(Default)]
pub struct Pomodoro {
    durations: Durations,
    phase: Phase,
    /// When this phase ends, while it runs.
    until: Option<Instant>,
    /// What is left of it, once paused.
    left: Option<Duration>,
    /// Its panel is open: what is typed is for it.
    open: bool,
    /// Where the durations are kept.
    file: Option<PathBuf>,
}

/// « 24:59 »
pub fn clock(seconds: u64) -> String {
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

impl Pomodoro {
    /// With the durations chosen the last time, if they can be read.
    pub fn new(file: Option<PathBuf>) -> Pomodoro {
        let read = file.as_ref().and_then(|file| std::fs::read(file).ok());
        let durations = read.and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        Pomodoro { durations, file, ..Pomodoro::default() }
    }

    fn keep(&self) {
        if let Some(file) = &self.file
            && let Ok(text) = serde_json::to_vec(&self.durations)
        {
            // The timer goes on with them either way.
            let _ = std::fs::write(file, text);
        }
    }

    pub fn started(&self) -> bool {
        self.until.is_some() || self.left.is_some()
    }

    pub fn open(&self) -> bool {
        self.open
    }

    /// Goes to the phase of that moment, however long the window slept.
    fn catch_up(&mut self, now: Instant) {
        while let Some(until) = self.until.filter(|until| *until <= now) {
            self.phase = self.phase.other();
            self.until = Some(until + self.durations.of(self.phase));
        }
    }

    fn left(&self, now: Instant) -> Duration {
        match self.until {
            Some(until) => until.saturating_duration_since(now),
            None => self.left.unwrap_or(self.durations.of(self.phase)),
        }
    }

    /// Starts it, or pauses it.
    fn toggle(&mut self, now: Instant) {
        let left = self.left(now);
        (self.until, self.left) = match self.until {
            Some(_) => (None, Some(left)),
            None => (Some(now + left), None),
        };
    }

    /// Back to the start of `phase`, stopped.
    fn reset(&mut self, phase: Phase) {
        (self.phase, self.until, self.left) = (phase, None, None);
    }

    /// The button with the time left, and the panel it opens.
    pub fn show(&mut self, ui: &mut Ui<'_>, small: bool) {
        let now = Instant::now();
        self.catch_up(now);
        let left = self.left(now);
        let shown = clock(left.as_secs() + u64::from(left.subsec_nanos() > 0));
        if self.until.is_some() {
            // Once a second is enough to see it go.
            ui.request_repaint_after(Duration::from_nanos(left.subsec_nanos().into()) + TICK);
        }
        let trigger = button(ui, &shown, small);
        let (side, align) = if small { (Side::Bottom, Align::Start) } else { (Side::Right, Align::End) };
        let panel = ui.popover(&trigger).side(side).align(align).w(360);
        self.open = panel.children(|ui| self.panel(ui, &shown, now)).is_some();
    }

    fn panel(&mut self, ui: &mut Ui<'_>, shown: &str, now: Instant) {
        ui.column().w_fill().p(8).gap(18).children(|ui| {
            ui.column().w_fill().gap(2).children(|ui| {
                ui.text("Pomodoro").muted().text_size(14);
                ui.text(shown).mono().text_size(36).line_height(44);
            });
            let mut phase = self.phase;
            let phases = [(Phase::Focus, "Focus"), (Phase::Rest, "Repos")];
            if controls::choices(ui, "Moment", &mut phase, &phases) {
                self.reset(phase);
            }
            let before = self.durations;
            ui.column().w_fill().gap(10).children(|ui| {
                minutes(ui, "Durée du focus", &mut self.durations.focus_minutes);
                minutes(ui, "Durée du repos", &mut self.durations.break_minutes);
            });
            if self.durations != before {
                self.keep();
            }
            ui.row().w_fill().gap(10).children(|ui| {
                let (label, icon) = match (self.until, self.left) {
                    (Some(_), _) => ("Mettre en pause", Icon::Pause),
                    (None, Some(_)) => ("Reprendre", Icon::Play),
                    (None, None) => ("Démarrer", Icon::Play),
                };
                if controls::button(ui, label, icon, Look::Small) {
                    self.toggle(now);
                    ui.request_repaint();
                }
                if self.started() && controls::press(ui, "Réinitialiser", None, Look::Small).clicked() {
                    self.reset(self.phase);
                    ui.request_repaint();
                }
            });
        });
    }
}

/// So that the next frame falls just after the second, and not just before.
const TICK: Duration = Duration::from_millis(4);

fn minutes(ui: &mut Ui<'_>, label: &str, value: &mut u64) {
    ui.row().w_fill().gap(10).items_center().children(|ui| {
        ui.text(label).muted().text_size(14);
        ui.spacer();
        ui.row().w(148).children(|ui| {
            ui.number_input(value, SHORTEST..=LONGEST).aria_label(format_args!("{label}, en minutes"));
        });
        ui.text("min").muted().text_size(14);
    });
}

fn button(ui: &mut Ui<'_>, time: &str, small: bool) -> Response {
    let (height, pad, size) = if small { (36.0, 12.0, 14.0) } else { (44.0, 18.0, 15.0) };
    let (font, mono) = (Font::ui(size).weight(FontWeight(500)), Font::mono(size));
    let start = pad + 28.0;
    let named = if small { start } else { start + ui.font_system().measure(font, "Pomodoro") + 10.0 };
    let width = (named + ui.font_system().measure(mono, time) + pad).ceil();
    let button = ui.canvas(width, height).focusable().rounded(8).aria_role(Role::Button);
    let button = button.aria_label("Pomodoro").aria_description(time).paint(|p| {
        let (whole, state) = (Rect::new(0.0, 0.0, width, height), p.response());
        let lit = state.hovered() || state.pressed();
        p.rounded(whole, 8.0, look::CREAM.alpha(if lit { 0.07 } else { 0.03 }));
        outline(p, whole, 8.0, look::CREAM.alpha(if lit { 0.5 } else { 0.24 }));
        Icon::Clock.paint(p, Rect::new(pad, (height - 18.0) / 2.0, 18.0, 18.0), look::CREAM);
        let y = height / 2.0 - size * 0.67;
        if !small {
            p.text(font, (start, y), "Pomodoro", look::CREAM);
        }
        p.text(mono, (named, y), time, look::CREAM);
    });
    controls::feel(ui, &button);
    button
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_and_rest_follow_each_other_even_asleep() {
        let begun = Instant::now();
        let after = |minutes: u64| begun + Duration::from_secs(minutes * 60 + 1);
        let mut pomodoro = Pomodoro::default();
        pomodoro.toggle(begun);
        for (minutes, phase, left) in [(24, Phase::Focus, 1), (26, Phase::Rest, 4), (31, Phase::Focus, 24)] {
            pomodoro.catch_up(after(minutes));
            assert_eq!(pomodoro.phase, phase, "after {minutes} minutes");
            assert_eq!(pomodoro.left(after(minutes)).as_secs(), left * 60 - 1);
        }
        // Two whole rounds with the computer asleep.
        pomodoro.catch_up(after(91));
        assert_eq!((pomodoro.phase, pomodoro.left(after(91)).as_secs()), (Phase::Focus, 24 * 60 - 1));
    }

    #[test]
    fn a_pause_keeps_what_is_left() {
        let begun = Instant::now();
        let later = begun + Duration::from_secs(600);
        let mut pomodoro = Pomodoro::default();
        assert!(!pomodoro.started());
        pomodoro.toggle(begun);
        pomodoro.toggle(begun + Duration::from_secs(60));
        pomodoro.catch_up(later);
        assert_eq!(pomodoro.left(later).as_secs(), 24 * 60);
        pomodoro.toggle(later);
        assert_eq!(pomodoro.left(later + Duration::from_secs(60)).as_secs(), 23 * 60);
        pomodoro.reset(Phase::Rest);
        assert_eq!((pomodoro.started(), pomodoro.left(later).as_secs()), (false, 5 * 60));
    }

    #[test]
    fn durations_are_kept_and_nonsense_is_not_followed() {
        let file = std::env::temp_dir().join(format!("quicknote-pomodoro-{}.json", std::process::id()));
        let mut pomodoro = Pomodoro::new(Some(file.clone()));
        pomodoro.durations.focus_minutes = 50;
        pomodoro.keep();
        assert_eq!(Pomodoro::new(Some(file.clone())).durations.focus_minutes, 50);
        std::fs::write(&file, r#"{"focusMinutes":0,"breakMinutes":99999}"#).unwrap();
        let read = Pomodoro::new(Some(file.clone())).durations;
        assert_eq!([read.of(Phase::Focus), read.of(Phase::Rest)].map(|d| d.as_secs()), [60, 180 * 60]);
        std::fs::write(&file, "autre chose").unwrap();
        assert_eq!(Pomodoro::new(Some(file.clone())).durations, Durations::default());
        std::fs::remove_file(file).unwrap();
    }
}
