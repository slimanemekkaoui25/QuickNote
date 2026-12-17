//! The reminders, over a folder made for the test. Nothing shows near the clock, except in the test
//! that has to be asked for.

mod common;

use std::time::Duration;

use common::{Profile, SIZE, Window};
use cpui::Key;
use quicknote_native::api::Reminder;
use quicknote_native::app::{QuickNote, Screen, Wish};
use quicknote_native::home::Home;
use quicknote_native::tray::Signal;

/// On a server that believes it is this hour, whatever the one of this computer.
fn open(profile: &Profile, hour: i32) -> Window {
    let utc = jiff::Timestamp::now().to_zoned(jiff::tz::TimeZone::UTC).hour();
    let ahead = (hour - i32::from(utc) + 11).rem_euclid(24) - 11;
    let mut place = profile.place();
    // In these names, `-3` is three hours ahead.
    place.settings.push(("TZ", if ahead == 0 { "UTC".into() } else { format!("Etc/GMT{:+}", -ahead) }));
    let mut window = Window::open_on(Screen::Home, Some(place), false, 1.0, SIZE);
    window.wait("the day", at_home);
    window
}

fn at_home(app: &mut QuickNote) -> bool {
    matches!(app.screen, Screen::Home) && app.home.today().is_some()
}

fn playing(app: &mut QuickNote) -> bool {
    matches!(app.screen, Screen::Study(..))
}

/// What the server has to remind of now, if anything.
fn check(window: &mut Window) -> Option<Reminder> {
    assert_eq!(window.app.follow(Signal::Check), None, "the window is left where it is");
    // Asked after it, so answered after it.
    window.app.home = Home::default();
    window.app.home.refresh();
    window.wait("the day", |app| app.home.today().is_some());
    window.app.reminded.clone()
}

/// A subject left aside: said once a day, and it opens a marathon on it.
#[test]
fn a_subject_left_aside_is_reminded_once_a_day() {
    let profile = Profile::seeded("remind-subject", 0);
    profile.priority(8);
    let mut window = open(&profile, 12);
    let reminder = check(&mut window).expect("a reminder");
    assert_eq!(reminder.title, "Maths : c'est le moment de réviser");
    assert_eq!((reminder.subject.as_deref(), &reminder.document), (Some("Maths"), &None));
    window.app.reminded = None;
    assert_eq!(check(&mut window), None, "once a day");

    window.app.reminded = Some(reminder);
    assert_eq!(window.app.follow(Signal::Reminder), Some(Wish::Show));
    window.settle();
    assert!(matches!(window.app.screen, Screen::Marathon));
    assert_eq!(window.app.marathon.form.subject, "Maths");
    window.capture("rappel-marathon");
}

/// Cards to review: the notification opens them, and only them.
#[test]
fn the_cards_of_the_day_open_from_the_notification() {
    let profile = Profile::seeded("remind-due", 0);
    profile.priority(8);
    let mut window = open(&profile, 12);
    window.click_on("Mes cours");
    window.wait("the documents", |app| !app.courses.documents().is_empty());
    window.click_on("Dérivées et intégrales");
    window.wait("the deck", |app| matches!(&app.screen, Screen::Deck(deck) if deck.loaded()));
    window.click_on("Mélanger les cartes");
    window.click_on("Commencer");
    window.wait("the session", playing);
    for key in ["\"", "&", "\""] {
        window.press(Key::Space);
        window.type_text(key);
        window.settle();
    }
    window.wait("the end", |app| app.study().is_some_and(|study| study.finished()));
    assert_eq!(check(&mut window), None, "reviewed today already");
    drop(window);
    profile.days_gone(1 as i64);

    let mut window = open(&profile, 12);
    let reminder = check(&mut window).expect("a reminder");
    assert_eq!(reminder.title, "Maths : 1 carte à revoir");
    assert_eq!(reminder.body, "Dans « Dérivées et intégrales »");
    window.click_on("Paramètres");
    assert_eq!(window.app.follow(Signal::Reminder), Some(Wish::Show));
    window.wait("the session", playing);
    assert_eq!(window.study().session().item_order, ["c2"]);
}

#[test]
fn nothing_is_said_too_early_nor_too_late() {
    let profile = Profile::seeded("remind-hours", 0);
    profile.priority(18);
    for hour in [17, 22] {
        let mut window = open(&profile, hour);
        assert_eq!(check(&mut window), None, "at {hour} h");
    }
    let mut window = open(&profile, 18);
    assert!(check(&mut window).is_some(), "neither of them used up the day");
}

/// What it was about is gone, or nothing is known of it any more: the home, rather than nothing.
#[test]
fn a_notification_always_leads_somewhere() {
    let profile = Profile::seeded("remind-gone", 0);
    let mut window = open(&profile, 12);
    window.click_on("Paramètres");
    assert_eq!(window.app.follow(Signal::Reminder), Some(Wish::Show));
    window.wait("the day", at_home);
    assert_eq!(window.app.follow(Signal::Open), Some(Wish::Show));
    assert_eq!(window.app.follow(Signal::Quit), Some(Wish::Quit));
}

fn show(window: &mut Window, name: &str) {
    for _ in 0..30 {
        if window.find(name).is_some_and(|(_, y)| (40.0..790.0).contains(&y)) {
            return;
        }
        window.context.input.pointer = Some((800.0, 300.0));
        window.context.input.scroll = 200.0;
        window.frame();
        window.settle();
    }
    panic!("« {name} » does not come into view");
}

fn reminders(window: &mut Window) -> quicknote_native::api::Reminders {
    window.wait("the reminders", |app| {
        app.settings.reminders.quiet() && app.settings.reminders.shown().is_some()
    });
    *window.app.settings.reminders.shown().unwrap()
}

/// Every change is kept at once, and one that cannot be is taken back.
#[test]
fn the_settings_are_kept_at_once() {
    const HOUR: &str = "Heure du rappel";
    const AWAY: &str = "Même quand la fenêtre est fermée";
    let profile = Profile::seeded("remind-settings", 0);
    profile.priority(18);
    let mut window = open(&profile, 12);
    assert!(!window.app.put_away(), "closing closes");
    window.click_on("Paramètres");
    window.wait("the profile", |app| app.settings.profile().is_some());
    reminders(&mut window);
    assert!(window.find(AWAY).is_none(), "nothing is near the clock in this window");
    window.app.settings.reminders.near_clock = true;
    window.settle();
    show(&mut window, AWAY);
    window.capture("rappels-1");
    window.click_on(HOUR);
    window.capture("rappels-heures");
    window.click_on("20 h");
    window.click_on(AWAY);
    let kept = reminders(&mut window);
    assert_eq!((kept.enabled, kept.hour, kept.background), (true, 20, true));
    assert!(window.find("Enregistrer").is_none(), "nothing waits to be saved");
    assert!(window.app.put_away(), "closing leaves it near the clock");
    drop(window);

    let mut window = open(&profile, 12);
    let read = reminders(&mut window);
    assert_eq!(read, kept, "known without opening the settings");
    window.click_on("Paramètres");
    window.wait("the profile", |app| app.settings.profile().is_some());
    show(&mut window, "Rappel de révision");
    profile.refuse_settings();
    window.click_on("Rappel de révision");
    assert_eq!(reminders(&mut window), kept, "taken back");
    assert!(window.names().iter().any(|name| name.contains("le disque est plein")), "{:#?}", window.names());
    window.capture("rappels-refus");
}

/// A true notification of Windows, for someone to look at and click on:
/// `cargo test --release --test reminders -- --ignored --nocapture`.
#[cfg(windows)]
#[test]
#[ignore = "shows a notification and waits for it to be clicked on"]
fn a_true_notification() {
    use quicknote_native::tray::{Tray, raise};
    let folder = std::env::temp_dir();
    let every = Duration::from_millis(200);
    let tray = Tray::open(&folder, every, cpui::Waker::new(|| {})).expect("an icon");
    assert!(raise(&folder), "found again by its folder");
    tray.say("Mathématiques : 3 cartes à revoir", "Dans « Dérivées et intégrales »");
    let begun = std::time::Instant::now();
    while begun.elapsed() < Duration::from_secs(60) {
        match tray.next() {
            Some(Signal::Reminder) => return,
            Some(signal) => println!("{signal:?} after {:?}", begun.elapsed()),
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    panic!("nobody clicked");
}
