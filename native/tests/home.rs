//! The first screen, over a folder made for the test.

mod common;

use common::{Ai, Profile, SIZE, Window};
use cpui::Key;
use quicknote_native::api::Rating;
use quicknote_native::app::{QuickNote, Screen};
use quicknote_native::server::Place;

const DECK: &str = "Dérivées et intégrales";

fn open_at(place: Place, size: (f32, f32), animations: bool) -> Window {
    let mut window = Window::open_on(Screen::Home, Some(place), animations, 1.0, size);
    window.wait("the day", at_home);
    window
}

fn open(profile: &Profile) -> Window {
    open_at(profile.place(), SIZE, false)
}

fn at_home(app: &mut QuickNote) -> bool {
    matches!(app.screen, Screen::Home) && (app.home.today().is_some() || app.home.trouble().is_some())
}

fn playing(app: &mut QuickNote) -> bool {
    matches!(app.screen, Screen::Study(..))
}

fn ready(app: &mut QuickNote) -> bool {
    matches!(&app.screen, Screen::Deck(deck) if deck.loaded())
}

fn finished(app: &mut QuickNote) -> bool {
    app.study().is_some_and(|study| study.finished())
}

fn said(window: &Window, words: &str) -> bool {
    window.names().iter().any(|name| name.contains(words))
}

/// Opens the deck from the list and starts it from the first card.
fn play(window: &mut Window) {
    window.click_on("Mes cours");
    window.wait("the documents", |app| !app.courses.documents().is_empty());
    window.click_on(DECK);
    window.wait("the deck", ready);
    window.click_on("Mélanger les cartes");
    for start in ["Commencer", "Recommencer"] {
        if window.find(start).is_some() {
            window.click_on(start);
        }
    }
    window.wait("the session", playing);
}

/// The keys of « Revoir » and « Acquis ».
const AGAIN: &str = "&";
const KNOWN: &str = "\"";

fn rate(window: &mut Window, keys: &[&str]) {
    for key in keys {
        window.press(Key::Space);
        window.type_text(key);
        window.settle();
    }
}

/// Leaves by the way out of a session or of a deck, down to the list.
fn home(window: &mut Window) {
    for way in ["Retour", "Quitter les cartes", "Mes cours"] {
        if window.find("Accueil").is_none() && window.find(way).is_some() {
            window.click_on(way);
        }
    }
    window.click_on("Accueil");
    window.wait("the day", at_home);
}

/// A card forgotten yesterday comes back today, alone, in one click, and then the home moves on.
#[test]
fn the_cards_of_the_day_are_one_click_away() {
    let profile = Profile::seeded("home-due", 0);
    let mut window = open(&profile);
    window.capture("accueil-1");
    play(&mut window);
    rate(&mut window, &[KNOWN, AGAIN, KNOWN]);
    window.wait("the end", finished);
    home(&mut window);
    assert!(!said(&window, "Réviser 1 carte"), "not the same day");
    drop(window);
    profile.days_gone(1 as i64);

    let mut window = open(&profile);
    assert!(said(&window, "À revoir aujourd'hui dans Dérivées et intégrales"));
    window.capture("accueil-2");
    window.click_on("Réviser 1 carte");
    window.wait("the session", playing);
    assert_eq!(window.study().session().item_order, ["c2"], "only the one to review");
    rate(&mut window, &[KNOWN]);
    window.wait("the end", finished);
    window.click_on("Retour");
    window.wait("the day", at_home);
    window.wait("the next thing to do", |app| {
        app.home.today().is_some_and(|today| !today.step.href.contains("due"))
    });
    assert!(!said(&window, "Réviser 1 carte") && !said(&window, "$"));
    window.capture("accueil-3");
    // What the server has in mind then is a formula, for the chat.
    assert!(window.app.home.today().unwrap().step.prompt.is_some());
    assert!(said(&window, "Revoir une notion qui te résiste"));
}

/// The cards were reviewed elsewhere meanwhile: it is said over the deck, and the way out is home.
#[test]
fn nothing_left_to_review_is_said() {
    let profile = Profile::seeded("home-late", 0);
    let mut window = open(&profile);
    play(&mut window);
    rate(&mut window, &[AGAIN, KNOWN, KNOWN]);
    window.wait("the end", finished);
    drop(window);
    profile.days_gone(1 as i64);
    let mut window = open(&profile);
    // As another window would have left it.
    profile.forget();
    window.click_on("Réviser 1 carte");
    window.wait("the deck", ready);
    assert!(said(&window, "n'est à réviser aujourd'hui"));
    window.capture("accueil-rien");
    window.click_on("Accueil");
    window.wait("the day", at_home);
}

#[test]
fn a_session_left_half_way_goes_on() {
    let profile = Profile::seeded("home-resume", 0);
    let mut window = open(&profile);
    play(&mut window);
    rate(&mut window, &[KNOWN]);
    home(&mut window);
    window.capture("accueil-reprendre");
    window.click_on("Reprendre Dérivées et intégrales");
    window.wait("the session", playing);
    let state = window.study().session().state.clone();
    assert_eq!((state.current_index, state.ratings["c1"]), (1, Rating::Known));
    window.click_on("Quitter les cartes");
    window.wait("the day", at_home);
}

#[test]
fn a_marathon_left_half_way_goes_on() {
    let (profile, ai) = (Profile::seeded("home-marathon", 0), Ai::new());
    let mut window = open_at(profile.place_with(&ai), SIZE, false);
    window.click_on("Faire un marathon");
    window.wait("the page", |app| app.marathon.kept().is_some());
    for (field, text) in [("Matière", "Mathématiques"), ("Sujet précis", "Dérivées")] {
        window.click_on(field);
        window.press(Key::SelectAll);
        window.type_text(text);
    }
    window.settle();
    window.click_on("Commencer");
    window.wait("the questions", |app| app.marathon.run().is_some_and(|run| !run.course().items.is_empty()));
    let id = window.app.marathon.run().unwrap().course().id.clone();
    window.click_on("Arrêter la session");
    window.settle();
    home(&mut window);
    window.capture("accueil-marathon");
    window.click_on("Reprendre Dérivées");
    window.wait("the marathon", |app| app.marathon.run().is_some());
    assert_eq!(window.app.marathon.run().unwrap().course().id, id, "without another click");
}

/// What is missed again and again is explained in the chat, in a conversation of its own.
#[test]
fn a_notion_that_resists_is_explained() {
    let (profile, ai) = (Profile::seeded("home-weak", 0), Ai::new());
    *ai.plays.says.lock().unwrap() = "Voilà.".into();
    let mut window = open_at(profile.place_with(&ai), SIZE, false);
    for _ in 0..3 {
        play(&mut window);
        rate(&mut window, &[AGAIN, AGAIN, AGAIN]);
        window.wait("the end", finished);
        home(&mut window);
    }
    let step = window.app.home.today().unwrap().step.clone();
    let prompt = step.prompt.expect("something to ask");
    window.capture("accueil-notion");
    let shown = if step.label.contains('$') { "Revoir une notion qui te résiste" } else { &step.label };
    window.click_on(shown);
    let talked = |count: usize| {
        move |app: &mut QuickNote| app.chat.talk().is_some_and(|talk| talk.messages.len() == count)
    };
    window.wait("the answer", talked(2));
    assert!(window.app.chat.talk().unwrap().messages[0].text.ends_with(prompt.trim()));
    window.capture("accueil-notion-chat");

    // What the student asks next from here is another conversation.
    home(&mut window);
    window.click_on("Poser une question");
    window.wait("an empty page", talked(0));
    window.type_text("Et sinon ?");
    window.press(Key::Enter);
    window.wait("the answer", talked(2));
    assert_eq!(window.app.chat.talk().unwrap().conversations.len(), 2);
    home(&mut window);
    let told = window.app.home.today().unwrap().discovery.clone().expect("a discovery");
    window.click_on(&format!("Découverte du jour : {}", told.title));
    window.wait("the discovery", |app| {
        app.chat.talk().is_some_and(|talk| talk.messages.last().is_some_and(|last| last.discovery()))
    });
    window.capture("accueil-decouverte");
}

/// Nothing yet: the screen still leads somewhere.
#[test]
fn a_folder_without_a_document_is_not_a_dead_end() {
    let profile = Profile::seeded("home-empty", 0);
    std::fs::remove_dir_all(profile.path().join("data")).unwrap();
    let mut window = open(&profile);
    assert!(said(&window, "Aucun pour l'instant") && !said(&window, "Faire un marathon"));
    window.capture("accueil-vide");
    window.click_on("Commencer un marathon");
    window.wait("the page", |app| app.marathon.kept().is_some());
    home(&mut window);
    window.click_on("Parcourir tes cours");
    window.wait("the courses", |app| matches!(app.screen, Screen::Courses));
    assert!(said(&window, "Aucun document ici"));
}

/// A folder that cannot be opened says why, the bar still works, and « Réessayer » asks again.
#[test]
fn a_day_that_cannot_be_read_is_said() {
    let profile = Profile::seeded("home-fail", 0);
    // The app of today has it open.
    std::fs::write(profile.path().join("lockfile"), "").unwrap();
    let mut window = open_at(profile.place(), SIZE, false);
    assert!(window.app.home.trouble().is_some_and(|trouble| trouble.contains("déjà ouvert")));
    window.capture("accueil-panne");
    window.click_on("Réessayer");
    window.wait("the same answer", |app| app.home.trouble().is_some());
    window.click_on("Paramètres");
    assert!(matches!(window.app.screen, Screen::Settings));
    drop(window);

    // Closed there, it opens here.
    std::fs::remove_file(profile.path().join("lockfile")).unwrap();
    let mut window = open(&profile);
    window.click_on("Marathon");
    home(&mut window);
    assert_eq!(window.app.home.trouble(), None);
}

#[test]
fn it_is_centred_still_and_fits() {
    let profile = Profile::seeded("home-sizes", 0);
    for (name, size) in [("petit", (980.0, 640.0)), ("moyen", SIZE), ("grand", (1707.0, 967.0))] {
        let mut window = open_at(profile.place(), size, false);
        window.capture(&format!("accueil-{name}"));
        let (_, top) = window.find("Voici par où commencer aujourd'hui").unwrap();
        // The smallest window says less, and shows it whole.
        let (last, half) =
            if name == "petit" { ("Faire un marathon", 30.0) } else { ("Parcourir tes cours", 38.0) };
        let (_, bottom) = window.find(last).unwrap();
        // The title is over the first, half a line and the end of the block under the second.
        let (above, below) = (top - 81.0, size.1 / window.context.zoom() - bottom - half);
        assert!((above - below).abs() < 50.0 && above > 30.0, "{name}: {above} above, {below} below");
        assert!(!window.frame(), "nothing moves");
    }
}

/// Everything is a little larger in a whole screen, and clicks land where things are drawn.
#[test]
fn a_whole_screen_shows_larger_things() {
    let profile = Profile::seeded("large", 0);
    let mut window = open_at(profile.place(), (1920.0, 1009.0), false);
    assert_eq!(window.context.zoom(), 1.15);
    window.capture("grand-1-accueil");
    window.click_on("Marathon");
    window.capture("grand-5-marathon");
    window.click_on("Paramètres");
    window.capture("grand-6-parametres");
    window.click_on("Mes cours");
    assert!(matches!(window.app.screen, Screen::Courses));
    window.capture("grand-2-cours");
    window.click_on("Dérivées et intégrales");
    window.wait("the deck", ready);
    window.capture("grand-3-cartes");
    window.click_on("Commencer");
    window.wait("the cards", playing);
    window.press(Key::Space);
    window.settle();
    window.capture("grand-4-reponse");
}
