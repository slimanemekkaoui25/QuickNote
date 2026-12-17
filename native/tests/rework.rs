//! The questions of a quiz and the cards of a deck, written one by one. With `CAPTURES=<folder>` it
//! also keeps a picture of each step.

mod common;

use std::time::{Duration, Instant};

use common::{Profile, SIZE, Window};
use cpui::Key;
use quicknote_native::app::{QuickNote, Screen};
use quicknote_native::deck::Deck;
use quicknote_native::rework::Rework;
use quicknote_native::store::Store;
use serde_json::json;

const QUIZ: &str = "Quiz sur la Révolution";
const CARDS: &str = "Dérivées et intégrales";

fn deck(app: &mut QuickNote) -> &mut Deck {
    let Screen::Deck(deck) = &mut app.screen else { panic!("no deck in front") };
    deck
}

fn rework(window: &mut Window) -> &mut Rework {
    deck(&mut window.app).rework.as_mut().expect("nothing is being written")
}

fn open(profile: &Profile, name: &str, size: (f32, f32)) -> Window {
    let mut window = Window::open(Some(profile.place()), false, 1.0, size);
    window.wait("the documents", |app| !app.courses.documents().is_empty());
    window.click_on(name);
    window.wait("the deck", |app| deck(app).loaded());
    window
}

fn write(window: &mut Window, field: &str, text: &str) {
    window.click_on(field);
    window.press(Key::SelectAll);
    window.type_text(text);
}

fn says(window: &Window, words: &str) -> bool {
    window.names().iter().any(|name| name.contains(words))
}

fn saved(window: &mut Window) {
    window.click_on("Enregistrer");
    window.wait("the deck again", |app| deck(app).rework.is_none() && deck(app).loaded());
}

#[test]
fn a_question_is_changed_added_and_played() {
    let profile = Profile::seeded("rework-quiz", 0);
    let mut window = open(&profile, QUIZ, SIZE);
    window.capture("modifier-1-quiz");
    window.click_on("Modifier les questions");
    let count = rework(&mut window).items().len();
    window.capture("modifier-2-question");
    write(&mut window, "Question", "En quelle année est prise la Bastille ?");
    write(&mut window, "Réponse C", "En 1815");
    window.click_on("C est la bonne réponse");
    let first = rework(&mut window).items()[0].clone();
    assert_eq!(first.question, "En quelle année est prise la Bastille ?");
    assert_eq!(first.correct_choice_id, first.choices[2].id);

    window.click_on("Ajouter une question");
    window.capture("modifier-3-a-ecrire");
    assert!(says(&window, "Question 2 : il manque l'énoncé"), "{:#?}", window.names());
    window.click_on("Enregistrer");
    assert!(deck(&mut window.app).rework.is_some(), "nothing is kept half written");
    write(&mut window, "Question", "Qui est roi en 1789 ?");
    for (letter, name) in [("A", "Louis XIV"), ("B", "Louis XV"), ("C", "Louis XVI"), ("D", "Louis XVIII")] {
        write(&mut window, &format!("Réponse {letter}"), name);
    }
    window.click_on("C est la bonne réponse");
    write(&mut window, "Explication", "Louis XVI règne depuis 1774.");
    window.capture("modifier-4-ecrite");
    saved(&mut window);

    // Read again from the server.
    window.click_on("Modifier les questions");
    let items = rework(&mut window).items().to_vec();
    assert_eq!((items.len(), items[0].choices[2].text.as_str()), (count + 1, "En 1815"));
    assert_eq!(items[1].question, "Qui est roi en 1789 ?");
    assert_eq!(items[1].correct_choice_id, items[1].choices[2].id);
    window.click_on("Annuler");
    assert!(deck(&mut window.app).rework.is_none());
    window.click_on("Commencer");
    window.wait("the questions", |app| app.quiz().is_some());
    assert_eq!(window.quiz().session().item_order.len(), count + 1);
}

#[test]
fn cards_are_put_in_order_and_taken_away() {
    let profile = Profile::seeded("rework-cards", 0);
    let mut window = open(&profile, CARDS, (980.0, 640.0));
    window.click_on("Modifier les cartes");
    window.capture("modifier-5-carte-petit");
    let before = rework(&mut window).items().to_vec();
    window.click_on("Descendre");
    let third = window.names().into_iter().find(|name| name.starts_with("3. ")).unwrap();
    window.click_on(&third);
    window.click_on("Supprimer");
    saved(&mut window);
    window.click_on("Modifier les cartes");
    let ids: Vec<_> = rework(&mut window).items().iter().map(|item| item.id.clone()).collect();
    let mut wanted: Vec<_> = before.iter().map(|item| item.id.clone()).collect();
    wanted.swap(0, 1);
    wanted.remove(2);
    assert_eq!(ids, wanted);
}

#[test]
fn what_was_written_is_not_lost_without_a_word() {
    let profile = Profile::seeded("rework-leave", 0);
    let mut window = open(&profile, CARDS, SIZE);
    window.click_on("Modifier les cartes");
    write(&mut window, "Recto", "Perdu");
    window.click_on("Chat");
    window.click_on("Continuer d'écrire");
    assert_eq!(rework(&mut window).items()[0].front, "Perdu");
    // Another window changes it meanwhile.
    let document = deck(&mut window.app).document.id.clone();
    let mut items = rework(&mut window).items().to_vec();
    items[0].front = "Ailleurs".into();
    let elsewhere = Store::open(profile.path()).unwrap();
    elsewhere.write_cards(&document, &json!({ "kind": "flashcards", "items": items }), 1).unwrap();
    let begun = Instant::now();
    while !says(&window, "a changé entre-temps") {
        assert!(begun.elapsed() < Duration::from_secs(20), "{:#?}", window.names());
        window.click_on("Enregistrer");
        window.settle();
    }
    assert_eq!(rework(&mut window).items()[0].front, "Perdu", "what was written is still there");
    window.click_on("Annuler");
    window.click_on("Abandonner");
    window.wait("the other change", |app| deck(app).version() == Some(2));
    window.click_on("Modifier les cartes");
    assert_eq!(rework(&mut window).items()[0].front, "Ailleurs");
    write(&mut window, "Verso", "Perdu aussi");
    window.click_on("Chat");
    window.click_on("Abandonner");
    assert!(matches!(window.app.screen, Screen::Chat));
}

#[test]
fn a_quiz_goes_on_paper() {
    let profile = Profile::seeded("rework-paper", 0);
    let mut window = open(&profile, QUIZ, SIZE);
    window.click_on("Créer le PDF");
    let id = window.dialog.take().expect("the system asks where");
    let to = profile.path().join("quiz.pdf");
    window.context.input.file_dialog = Some((id, vec![to.clone()]));
    window.frame();
    let begun = Instant::now();
    while !says(&window, "« quiz.pdf » est enregistré") {
        assert!(begun.elapsed() < Duration::from_secs(20), "{:#?}", window.names());
        window.settle();
    }
    assert!(std::fs::read(&to).unwrap().starts_with(b"%PDF-"));
    if let Ok(folder) = std::env::var("CAPTURES") {
        std::fs::copy(&to, format!("{folder}/quiz.pdf")).unwrap();
    }
}
