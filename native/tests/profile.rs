//! The screens, over a folder made for the test.

mod common;

use common::{Profile, SIZE, Window};
use cpui::Key;
use quicknote_native::api::{Desk, Rating, Session};
use quicknote_native::app::{QuickNote, Screen};
use quicknote_native::study::Study;

const DECK: &str = "Dérivées et intégrales";

fn open(profile: &Profile) -> Window {
    let mut window = Window::open(Some(profile.place()), false, 1.0, SIZE);
    window.wait("the documents", |app| !app.courses.documents().is_empty());
    window
}

fn playing(app: &mut QuickNote) -> bool {
    matches!(app.screen, Screen::Study(..))
}

fn ready(app: &mut QuickNote) -> bool {
    matches!(&app.screen, Screen::Deck(deck) if deck.loaded())
}

fn session(window: &mut Window) -> Session {
    window.study().session().clone()
}

fn finished(app: &mut QuickNote) -> bool {
    app.study().is_some_and(|study: &mut Study| study.finished())
}

/// A deck is opened, left half way, taken up after the window closed, and finished. The spaced
/// repetition then holds every card.
#[test]
fn a_deck_from_the_list_to_the_schedule() {
    let profile = Profile::seeded("deck", 0);
    let mut window = open(&profile);
    window.capture("cours-1");
    window.click_on(DECK);
    window.wait("the deck", ready);
    window.capture("paquet-1");
    // The words of the setting work as well as its box.
    let (_, y) = window.find("Mélanger les cartes").unwrap();
    for x in [460.0, 700.0] {
        window.click((x, y));
    }
    window.click_on("Mélanger les cartes");
    window.click_on("Commencer");
    window.wait("the session", playing);
    assert_eq!(session(&mut window).item_order, ["c1", "c2", "c3"], "dealt in order once unshuffled");

    // Faster than the server answers: the answer is shown, then rated, in one go.
    window.press(Key::Space);
    window.type_text("\"");
    window.press(Key::Space);
    window.type_text("&");
    window.settle();
    window.capture("session-1");
    assert_eq!(window.study().trouble(), None);
    drop(window);
    assert_eq!(profile.reviews_said(), "c1 1 0 1\nc2 1 0 1\n", "saved although the window closed at once");

    let mut window = open(&profile);
    window.click_on(DECK);
    window.wait("the deck", ready);
    window.capture("paquet-2");
    window.click_on("Reprendre à la carte 3");
    window.wait("the session", playing);
    let resumed = session(&mut window);
    assert_eq!(resumed.state.current_index, 2);
    assert_eq!(resumed.state.ratings["c1"], Rating::Known);
    assert_eq!(resumed.state.ratings["c2"], Rating::Again);
    window.press(Key::Space);
    window.type_text("é");
    window.wait("the end", finished);
    window.capture("fin-1");
    assert_eq!(session(&mut window).score.correct, 1);
    assert_eq!(profile_reviews(window, &profile), "c1 1 0 1\nc2 1 0 1\nc3 1 0 1\n");

    let mut window = open(&profile);
    window.click_on(DECK);
    window.wait("the deck", ready);
    window.capture("paquet-3");
    let Screen::Deck(deck) = &window.app.screen else { panic!("the deck is shown") };
    assert!(deck.resumable().is_none(), "nothing is left unfinished");
    assert!(window.names().iter().any(|name| name.contains("1/3 cartes acquises")));
}

fn profile_reviews(window: Window, profile: &Profile) -> String {
    drop(window);
    profile.reviews_said()
}

/// Another window moved the session on: the answer is refused, said, and the cards reloaded.
#[test]
fn an_answer_the_server_refuses_is_not_counted() {
    let profile = Profile::seeded("conflict", 0);
    let mut window = open(&profile);
    window.click_on(DECK);
    window.wait("the deck", ready);
    window.click_on("Mélanger les cartes");
    window.click_on("Commencer");
    window.wait("the session", playing);
    profile.moved_elsewhere();
    window.press(Key::Space);
    window.type_text("\"");
    window.wait("the refusal", |app| app.study().is_some_and(|study| study.trouble().is_some()));
    window.capture("refus");
    let flipped = window.study().flipped();
    window.press(Key::Space);
    assert_eq!(window.study().flipped(), flipped, "nothing more until the cards are reloaded");
    window.click_on("Recharger les cartes");
    window.wait("the session again", |app| app.study().is_some_and(|study| study.trouble().is_none()));
    assert!(session(&mut window).state.ratings.is_empty(), "the lost answer is gone from the screen");
    window.press(Key::Space);
    window.type_text("\"");
    window.settle();
    assert_eq!(profile_reviews(window, &profile), "c1 1 0 1\n");
}

#[test]
fn the_library_is_searched_sorted_and_tidied() {
    let profile = Profile::seeded("library", 90);
    let mut window = open(&profile);
    let count = |app: &QuickNote| app.courses.documents().len();
    assert_eq!(count(&window.app), 80, "a page at a time");

    window.click_on("Rechercher dans les documents");
    window.type_text("intégrales");
    window.wait("the search", |app| app.courses.documents().len() == 1);
    window.capture("cours-recherche");
    // The buttons of a row come with the pointer: the edge of the last one lights up.
    let edge = |window: &Window| {
        let (x, y) = window.find("Supprimer").unwrap();
        (0..8).map(|dy| window.light((x, y - 22.0 + dy as f32))).max().unwrap()
    };
    let before = edge(&window);
    window.point(window.find(DECK).unwrap());
    assert!(edge(&window) > before + 15, "{before} then {}", edge(&window));
    window.capture("cours-survol");

    // Renamed without touching its format.
    window.click_on("Renommer");
    window.capture("cours-renommer");
    window.press(Key::SelectAll);
    window.type_text("Intégrales simples");
    window.press(Key::Enter);
    window.wait("the new name", |app| {
        app.courses.documents().iter().any(|d| d.name == "Intégrales simples.md")
    });

    window.click_on("Déplacer");
    window.capture("cours-deplacer");
    window.click_on("Français");
    let french = window.app.courses.folders().iter().find(|f| f.name == "Français").unwrap().id.clone();
    window.wait("the move", |app| {
        app.courses.documents().iter().any(|d| d.folder_id.as_ref() == Some(&french))
    });

    window.point(window.find("Intégrales simples").unwrap());
    window.click_on("Supprimer");
    window.capture("cours-supprimer");
    window.click_on("Annuler");
    assert_eq!(count(&window.app), 1, "nothing is deleted without a yes");

    window.click_on("Nouveau dossier");
    window.type_text("Physique");
    window.press(Key::Enter);
    window.wait("the folder", |app| app.courses.folders().iter().any(|f| f.name == "Physique"));
    window.capture("cours-dossiers");

    // A folder goes without its documents, and the list falls back to all of them.
    assert!(window.names().iter().any(|name| name == "Sans dossier, 93"));
    window.click_on("Français, 1");
    window.wait("the folder's documents", |app| !app.courses.documents().is_empty());
    window.click_on("Supprimer ce dossier");
    window.click_on("Supprimer");
    window.wait("the folder to go", |app| app.courses.folders().iter().all(|f| f.name != "Français"));
    window.wait("every document", |app| app.courses.documents().iter().any(|d| d.folder_id.is_none()));
    assert!(window.names().iter().any(|name| name == "Sans dossier, 94"));

    window.point(window.find("Intégrales simples").unwrap());
    window.click_on("Supprimer");
    window.click_on("Supprimer");
    window.wait("the document to go", |app| app.courses.documents().is_empty());
    window.capture("cours-supprime");
    drop(window);
    let window = open(&profile);
    assert!(window.names().iter().any(|name| name == "Tous, 93"), "gone for good, and nothing else with it");
}

/// The longest card the server accepts is read to its end.
#[test]
fn a_very_long_card_scrolls() {
    let profile = Profile::seeded("long", 0);
    let mut window = Window::open(Some(profile.place()), false, 1.0, (980.0, 640.0));
    window.wait("the documents", |app| !app.courses.documents().is_empty());
    window.capture("cours-petit");
    window.click_on("Cartes très longues");
    window.wait("the deck", ready);
    window.capture("paquet-petit");
    window.click_on("Commencer");
    window.wait("the session", playing);
    window.settle();
    window.press(Key::Space);
    window.settle();
    window.capture("longue-1");
    let (_, hidden) = window.study().hidden();
    assert!(hidden > 0.0, "it does not fit");
    for _ in 0..40 {
        window.press(Key::Down);
    }
    window.settle();
    window.capture("longue-2");
}

#[test]
#[ignore = "a measurement"]
fn how_long_until_the_documents() {
    let profile = Profile::seeded("timing", 300);
    for _ in 0..4 {
        let begun = std::time::Instant::now();
        let mut window = Window::open(Some(profile.place()), false, 1.0, SIZE);
        while window.app.courses.documents().is_empty() {
            window.frame();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        println!("documents after {} ms", begun.elapsed().as_millis());
        let begun = std::time::Instant::now();
        drop(window);
        println!("closed in {} ms", begun.elapsed().as_millis());
    }
}

/// A folder the app of today has open: the window opens all the same and says what is wrong.
#[test]
fn a_folder_that_cannot_be_opened_is_said() {
    let profile = Profile::seeded("broken", 0);
    std::fs::write(profile.path().join("lockfile"), "").unwrap();
    let mut window = Window::open(Some(profile.place()), false, 1.0, SIZE);
    window.wait("the message", |app| app.courses.trouble().is_some());
    window.capture("panne");
    assert!(window.names().iter().any(|name| name == "Tes documents n'ont pas pu être chargés."));
    window.click_on("Réessayer");
    window.wait("the message again", |app| app.courses.trouble().is_some());
}

/// A copied folder has keys of AI providers nobody can read here: the documents open all the same.
#[test]
fn an_unreadable_key_does_not_hide_the_documents() {
    let profile = Profile::seeded("secret", 0);
    profile.sealed_keys();
    let begun = std::time::Instant::now();
    let mut window = open(&profile);
    assert!(begun.elapsed() < std::time::Duration::from_secs(10), "after {:?}", begun.elapsed());
    // Sealed with a key this folder does not keep.
    assert!(quicknote_native::vault::open(profile.path()).is_none(), "the key is indeed unreadable");
    window.click_on(DECK);
    window.wait("the deck", ready);
    window.click_on("Commencer");
    window.wait("the session", playing);
    window.press(Key::Space);
    window.type_text("\"");
    window.settle();
    assert_eq!(window.study().trouble(), None);
}

#[test]
fn a_window_closed_while_it_opens_goes_at_once() {
    let profile = Profile::seeded("closed", 0);
    let desk = Desk::open(profile.place(), cpui::Waker::new(|| ()));
    std::thread::sleep(std::time::Duration::from_millis(60));
    let begun = std::time::Instant::now();
    drop(desk);
    assert!(begun.elapsed() < std::time::Duration::from_secs(3), "after {:?}", begun.elapsed());
}
