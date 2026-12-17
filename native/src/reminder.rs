//! « Rappels », on the page of the student: one notification a day about a subject that matters.
//! Saved at once, unlike the profile around it.

use cpui::Ui;
use serde_json::{Value, json};

use crate::api::{Ask, Reminders, Trouble};
use crate::controls::{self, FIELD, line};
use crate::settings::{switch, waiting};

/// The hours offered. The server sends nothing from 22 h on.
const HOURS: [u8; 9] = [7, 8, 12, 16, 17, 18, 19, 20, 21];

#[derive(Default)]
pub struct Panel {
    /// As shown, ahead of the server while something is being saved.
    shown: Option<Reminders>,
    /// As the server last said.
    saved: Reminders,
    /// How many changes are on their way.
    sending: usize,
    unread: Option<String>,
    /// Why the last change was not saved, until it is said.
    pub trouble: Option<String>,
    /// Whether QuickNote can stay near the clock once its window is closed.
    pub near_clock: bool,
    asks: Vec<Ask>,
}

impl Panel {
    pub fn refresh(&mut self) {
        self.asks.push(Ask::ReadReminders);
    }

    pub fn take_asks(&mut self) -> Vec<Ask> {
        std::mem::take(&mut self.asks)
    }

    pub fn quiet(&self) -> bool {
        self.sending == 0
    }

    pub fn shown(&self) -> Option<&Reminders> {
        self.shown.as_ref()
    }

    /// Whether closing the window leaves QuickNote near the clock.
    pub fn stays(&self) -> bool {
        self.near_clock && self.shown.is_some_and(|shown| shown.enabled && shown.background)
    }

    pub fn read(&mut self, answer: Result<Reminders, Trouble>) {
        match answer {
            Ok(read) => {
                (self.saved, self.unread) = (read, None);
                if self.sending == 0 {
                    self.shown = Some(read);
                }
            }
            Err(trouble) => self.unread = Some(trouble.text),
        }
    }

    pub fn answered(&mut self, answer: Result<Reminders, Trouble>) {
        self.sending = self.sending.saturating_sub(1);
        match answer {
            Ok(saved) => self.saved = saved,
            Err(trouble) => self.trouble = Some(trouble.text),
        }
        if self.sending == 0 {
            self.shown = Some(self.saved);
        }
    }

    fn save(&mut self, next: Reminders, patch: Value) {
        (self.shown, self.trouble) = (Some(next), None);
        self.sending += 1;
        self.asks.push(Ask::SaveReminders(patch));
    }

    /// `chosen`: whether a subject matters more than the others.
    pub fn show(&mut self, ui: &mut Ui<'_>, chosen: bool) {
        controls::group(ui, "Rappels");
        let Some(shown) = self.shown else {
            if waiting(ui, self.unread.as_deref(), "Chargement des rappels…") {
                self.unread = None;
                self.refresh();
            }
            return;
        };
        let note = if chosen {
            "Une notification par jour, à tour de rôle sur tes matières prioritaires"
        } else {
            "Choisis d'abord une matière prioritaire"
        };
        if let Some(enabled) = switch(ui, "Rappel de révision", note, shown.enabled, true) {
            self.save(Reminders { enabled, ..shown }, json!({ "enabled": enabled }));
            ui.request_repaint();
        }
        if shown.enabled {
            let mut hours = HOURS.to_vec();
            if !hours.contains(&shown.hour) {
                hours.push(shown.hour);
                hours.sort_unstable();
            }
            let hours: Vec<_> = hours.into_iter().map(|hour| (hour, format!("{hour} h"))).collect();
            let mut hour = shown.hour;
            let note = "Rien après 22 h, ni les jours où la matière est déjà révisée";
            line(ui, "À partir de", note, |ui| {
                ui.select(&mut hour, &hours).w(FIELD).aria_label("Heure du rappel").response()
            });
            if hour != shown.hour {
                self.save(Reminders { hour, ..shown }, json!({ "hour": hour }));
                ui.request_repaint();
            }
            if self.near_clock {
                let title = "Même quand la fenêtre est fermée";
                let note = "QuickNote reste près de l'horloge, un clic sur son icône le rouvre";
                if let Some(background) = switch(ui, title, note, shown.background, true) {
                    self.save(Reminders { background, ..shown }, json!({ "background": background }));
                    ui.request_repaint();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON: Reminders = Reminders { enabled: true, hour: 18, background: true };

    /// Two changes in a row: the first answer does not undo the second on screen, and a refusal
    /// goes back to what is saved.
    #[test]
    fn what_is_shown_waits_for_the_last_answer() {
        let mut panel = Panel::default();
        panel.read(Ok(ON));
        panel.save(Reminders { hour: 20, ..ON }, json!({ "hour": 20 }));
        panel.save(Reminders { hour: 20, background: false, ..ON }, json!({ "background": false }));
        panel.answered(Ok(Reminders { hour: 20, ..ON }));
        assert!(!panel.shown().unwrap().background && !panel.quiet());
        panel.answered(Err(Trouble { text: "Non".into(), ..Trouble::default() }));
        assert_eq!(panel.shown(), Some(&Reminders { hour: 20, ..ON }));
        assert_eq!(panel.trouble.as_deref(), Some("Non"));
    }

    #[test]
    fn it_stays_near_the_clock_only_to_remind() {
        let mut panel = Panel { near_clock: true, ..Panel::default() };
        assert!(!panel.stays(), "nothing is known yet");
        panel.read(Ok(ON));
        assert!(panel.stays());
        panel.read(Ok(Reminders { enabled: false, ..ON }));
        assert!(!panel.stays());
        (panel.near_clock, panel.shown) = (false, Some(ON));
        assert!(!panel.stays(), "without an icon, a hidden window could not be reached");
    }
}
