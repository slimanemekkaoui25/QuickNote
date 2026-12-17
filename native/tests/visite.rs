//! A tour of the cases no other test shows, for the gallery of every screen: what is drawn while
//! a screen waits for what it shows, a page pushed past its top, the cards being written, a
//! passage copied. Its pictures are kept with `CAPTURES=<folder>`.

mod common;

use std::time::{Duration, Instant};

use common::{Ai, Profile, SIZE, Window};
use cpui::Key;
use quicknote_native::app::{QuickNote, Screen};

/// What a screen shows before what it waits for came: the last picture before it did.
fn waiting(screen: Screen, name: &str, here: impl Fn(&mut QuickNote) -> bool) {
    let profile = Profile::seeded(&format!("visite-{name}"), 0);
    let mut window = Window::bare(screen, Some(profile.place()), false, 1.0, SIZE);
    let begun = Instant::now();
    let mut kept = false;
    while !here(&mut window.app) && begun.elapsed() < Duration::from_secs(20) {
        window.frame();
        if !here(&mut window.app) {
            window.capture(&format!("squelette-{name}"));
            kept = true;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(kept, "{name} came before anything was drawn");
    drop(window);
}

#[test]
fn every_screen_waits_with_a_skeleton() {
    waiting(Screen::Home, "accueil", |app| app.home.today().is_some() || app.home.trouble().is_some());
    waiting(Screen::Courses, "cours", |app| !app.courses.documents().is_empty());
    waiting(Screen::Chat, "chat", |app| app.chat.talk().is_some());
    waiting(Screen::Settings, "parametres", |app| app.settings.health().is_some());
    waiting(Screen::Marathon, "marathon", |app| {
        app.marathon.kept().is_some() || app.marathon.trouble().is_some()
    });
    waiting(Screen::Corrections, "relire", |app| app.corrections.queue().is_some());
}

fn says(window: &Window, words: &str) -> bool {
    window.names().iter().any(|name| name.contains(words))
}

fn until(window: &mut Window, what: &str, done: &dyn Fn(&Window) -> bool) {
    let begun = Instant::now();
    while !done(window) {
        assert!(begun.elapsed() < Duration::from_secs(40), "{what}: {:#?}", window.names());
        window.settle();
    }
}

/// Cards made from a course are waited for as questions are, and their failure said there; the
/// page fits the smallest window.
#[test]
fn cards_are_waited_for_too() {
    let ai = Ai::new();
    *ai.plays.about.lock().unwrap() = "la photosynthèse".into();
    let set = |slow: u64, fails: bool| {
        ai.plays.slow.store(slow, std::sync::atomic::Ordering::SeqCst);
        ai.plays.fails.store(fails, std::sync::atomic::Ordering::SeqCst);
    };
    for (size, name) in [(SIZE, ""), ((980.0, 640.0), "-petit")] {
        let profile = Profile::seeded(&format!("visite-cartes{name}"), 0);
        profile.sheet_and_photo();
        let mut window = Window::open(Some(profile.place_with(&ai)), false, 1.0, size);
        window.wait("the documents", |app| !app.courses.documents().is_empty());
        // In the smallest window it is below the edge: found as a student would.
        window.click_on("Rechercher dans les documents");
        window.type_text("photosynthèse");
        window.wait("the search", |app| app.courses.documents().len() == 1);
        window.click_on("La photosynthèse");
        window.wait("the course", |app| app.reader.as_ref().is_some_and(|reader| reader.reading().is_some()));
        window.click_on("S'entraîner");
        window.capture(&format!("cartes-0-entrainement{name}"));
        set(0, true);
        let cards = window.find_last("Créer").expect("the cards line");
        window.click(cards);
        until(&mut window, "the failure", &|window| says(window, "Les flashcards n'ont pas pu être écrites"));
        window.capture(&format!("cartes-2-echec{name}"));
        set(3000, false);
        window.click_on("Réessayer");
        assert!(says(&window, "Tes flashcards s'écrivent"), "{:#?}", window.names());
        window.capture(&format!("cartes-1-attente{name}"));
        window.click_on("Arrêter");
        window.capture(&format!("cartes-3-arret{name}"));
        until(&mut window, "the stop", &|window| !says(window, "Arrêt en cours"));
        window.capture(&format!("cartes-4-arretees{name}"));
        drop(window);
    }
}

/// A page held past its top, the wheel still pushing it.
#[test]
fn a_page_held_past_its_top() {
    let profile = Profile::seeded("visite-elastique", 0);
    let mut window = Window::open(Some(profile.place()), true, 1.0, SIZE);
    window.wait("the documents", |app| !app.courses.documents().is_empty());
    window.click_on("Paramètres");
    window.click_on("Apparence");
    window.settle();
    for _ in 0..3 {
        window.context.input.pointer = Some((700.0, 400.0));
        window.context.input.scroll = -120.0;
        window.frame();
    }
    window.frame();
    window.capture("elastique-tire");
    drop(window);
}

/// A passage chosen and copied: the bar goes and the window says it was.
#[test]
fn a_passage_is_copied() {
    let (profile, ai) = (Profile::seeded("visite-copie", 0), Ai::new());
    *ai.plays.says.lock().unwrap() =
        "**Une dérivée mesure une pente.** Elle dit de combien une fonction monte quand x avance un peu."
            .into();
    let mut window = Window::open_on(Screen::Chat, Some(profile.place_with(&ai)), false, 1.0, SIZE);
    window.wait("the chat", |app| app.chat.talk().is_some());
    window.type_text("C'est quoi une dérivée ?");
    window.press(Key::Enter);
    window.wait("the answer", |app| {
        app.chat.talk().is_some_and(|talk| talk.messages.len() == 2) && !app.chat.answering()
    });
    window.capture("chat-gras");
    let (left, top) = {
        let tree = window.context.accessibility();
        let named = |node: &cpui::accesskit::Node| {
            node.label().is_some_and(|name| name.starts_with("Une dérivée mesure une pente"))
        };
        let found = tree.nodes.iter().filter(|(_, node)| named(node)).filter_map(|(_, node)| node.bounds());
        let mut found = found;
        let bounds = found.find(|bounds| bounds.x0 > 340.0).expect("the answer");
        (bounds.x0 as f32, bounds.y0 as f32)
    };
    let line = top + 12.0;
    window.point((left + 2.0, line));
    window.context.input.pressed = true;
    window.context.input.down = true;
    window.frame();
    window.context.input.pointer = Some((left + 200.0, line));
    window.frame();
    window.capture("selection-1-glisse");
    window.context.input.released = true;
    window.context.input.down = false;
    window.frame();
    window.settle();
    window.capture("selection-2-barre");
    window.press(Key::Copy);
    window.settle();
    assert!(says(&window, "Passage copié"), "Ctrl+C copies it: {:#?}", window.names());
    // The one over the passage, not the one under the answer.
    let copy = {
        let tree = window.context.accessibility();
        let named = |node: &cpui::accesskit::Node| node.label() == Some("Copier");
        let found = tree.nodes.iter().filter(|(_, node)| named(node)).filter_map(|(_, node)| node.bounds());
        let top = found.min_by(|a, b| a.y0.total_cmp(&b.y0)).expect("the bar");
        (((top.x0 + top.x1) / 2.0) as f32, ((top.y0 + top.y1) / 2.0) as f32)
    };
    window.click(copy);
    window.capture("selection-3-copie");
    assert!(says(&window, "Passage copié"), "{:#?}", window.names());
    drop(window);
}
