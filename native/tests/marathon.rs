//! The marathon, its questions written by an AI the test plays. With `CAPTURES=<folder>` it also
//! keeps a picture of each step.

mod common;

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use common::{Ai, Profile, SIZE, Window};
use cpui::Key;
use quicknote_native::app::{QuickNote, Screen};
use quicknote_native::marathon::Run;
use quicknote_native::settings::Category;

const LOW: (f32, f32) = (980.0, 640.0);
const LARGE: (f32, f32) = (1707.0, 967.0);

fn said(window: &Window, text: &str) -> bool {
    window.names().iter().any(|name| name.contains(text))
}

/// The window with the page of the marathon in front.
fn page(place: quicknote_native::server::Place, animations: bool, size: (f32, f32), scale: f32) -> Window {
    let mut window = Window::open(Some(place), animations, scale, size);
    window.wait("the documents", |app| !app.courses.documents().is_empty());
    window.click_on("Marathon");
    window.wait("the sessions", |app| app.marathon.kept().is_some());
    window
}

fn fill(window: &mut Window, cards: bool) {
    window.click_on("Matière");
    window.type_text("Mathématiques");
    window.click_on("Sujet précis");
    window.type_text("Dérivées");
    if cards {
        window.click_on("Flashcards");
    }
    window.settle();
}

fn has(app: &QuickNote, count: usize) -> bool {
    app.marathon.run().is_some_and(|run| run.course().items.len() == count)
}

fn begin(window: &mut Window, cards: bool) {
    fill(window, cards);
    window.click_on("Commencer");
    window.wait("the first questions", |app| has(app, 3));
}

fn run(window: &Window) -> &Run {
    window.app.marathon.run().expect("a marathon is under way")
}

fn at(window: &Window) -> usize {
    run(window).course().current_index
}

/// The key of the right answer to the question on screen.
fn right(window: &Window) -> &'static str {
    let course = run(window).course();
    let item = &course.items[course.current_index];
    let choices = item["choices"].as_array().unwrap();
    let place = choices.iter().position(|choice| choice["id"] == item["correctChoiceId"]).unwrap();
    ["1", "2", "3", "4"][place]
}

fn answer(window: &mut Window, good: bool) {
    let key = match (right(window), good) {
        (key, true) => key,
        ("1", false) => "2",
        _ => "1",
    };
    window.type_text(key);
    window.press(Key::Enter);
    window.settle();
}

/// From the empty page to the sixth question, left with the button, taken up and left by closing.
#[test]
fn a_quiz_marathon_from_start_to_stop() {
    let (profile, ai) = (Profile::seeded("marathon", 0), Ai::new());
    let mut window = page(profile.place_with(&ai), false, SIZE, 1.0);
    window.capture("marathon-page-vide");
    assert!(said(&window, "Pas encore de série") && said(&window, "Une session par jour suffit"));
    assert!(said(&window, "Renseigne une matière et un sujet précis pour démarrer"));
    window.click_on("Commencer");
    assert!(window.app.marathon.run().is_none(), "nothing to ask about yet");
    ai.plays.slow.store(600, Ordering::SeqCst);
    fill(&mut window, false);
    window.capture("marathon-page-remplie");
    window.click_on("Commencer");
    assert!(said(&window, "QuickNote prépare tes premières questions…"));
    window.capture("marathon-attente");
    window.wait("the first questions", |app| has(app, 3));
    assert!(said(&window, "Question 1 : Question factice 1.1"), "{:#?}", window.names());
    assert_eq!(ai.asked(), 1);
    window.capture("marathon-question");
    answer(&mut window, true);
    assert!(said(&window, "C'est juste") && said(&window, "Explication factice 1.1."));
    assert!(said(&window, "1 juste sur 1"));
    window.capture("marathon-juste");
    // Sooner than that it would be the second half of a double click.
    std::thread::sleep(Duration::from_millis(400));
    window.click_on("Continuer");
    assert_eq!(at(&window), 1);
    assert!(said(&window, "La suite se prépare"), "asked for ahead of time");
    answer(&mut window, false);
    window.capture("marathon-faux");
    window.press(Key::Enter);
    answer(&mut window, true);
    window.wait("the next questions", |app| has(app, 6));
    assert_eq!(ai.asked(), 2);
    assert!(ai.plays.asked.lock().unwrap()[1].contains("Question factice 1.1"), "not to be asked again");
    assert!(!said(&window, "La suite se prépare"));
    window.press(Key::Enter);
    assert!(said(&window, "Question 4 : Question factice 2.1"));
    window.type_text("1");
    window.click_on("Arrêter la session");
    window.wait("the page again", |app| {
        app.marathon.run().is_none() && app.marathon.kept().is_some_and(|kept| !kept.history.is_empty())
    });
    window.capture("marathon-page-reprise");
    assert!(said(&window, "1 jour d'affilée") && said(&window, "Dernière session aujourd'hui"));
    drop(window);
    let kept = "quiz | paused | 4/6 | 2 sur 3, 0 vues\n3 réponses\n";
    assert_eq!(profile.marathons_said(), kept);

    let mut window = page(profile.place_with(&ai), false, SIZE, 1.0);
    assert!(window.names().iter().any(|name| name.starts_with("Reprendre à la question 4, Mathématiques")));
    window.click_on("Dérivées");
    assert_eq!((at(&window), run(&window).answer()), (3, (Some(0), None)), "the choice made is still there");
    answer(&mut window, true);
    window.press(Key::Enter);
    drop(window);
    let kept = "quiz | paused | 5/6 | 3 sur 4, 0 vues\n4 réponses\n";
    assert_eq!(profile.marathons_said(), kept, "closing the window keeps it too");
}

#[test]
fn a_marathon_of_cards() {
    let (profile, ai) = (Profile::seeded("marathon-cards", 0), Ai::new());
    let mut window = page(profile.place_with(&ai), false, SIZE, 1.0);
    begin(&mut window, true);
    window.capture("marathon-carte");
    assert!(said(&window, "Question : Recto factice 1.1. Afficher la réponse"));
    window.press(Key::Enter);
    window.settle();
    assert!(run(&window).flipped() && said(&window, "1 carte vue"));
    window.capture("marathon-carte-verso");
    // Back to the question and over again counts once.
    window.press(Key::Space);
    window.settle();
    window.click_on("Voir la réponse");
    assert_eq!(run(&window).course().revealed_ids.len(), 1);
    window.click_on("Carte suivante");
    assert_eq!((at(&window), run(&window).flipped()), (1, false));
    window.wait("the next cards", |app| has(app, 6));
    for _ in 0..5 {
        window.press(Key::Enter);
    }
    assert_eq!((at(&window), run(&window).flipped()), (3, true));
    window.click_on("Arrêter la session");
    window.settle();
    drop(window);
    assert_eq!(profile.marathons_said(), "flashcards | paused | 4/6 | 0 sur 0, 4 vues\n4 réponses\n");
}

/// The AI fails: the first time there is nothing to show, later the person asks again.
#[test]
fn a_failure_is_said_and_asked_again_by_hand() {
    let (profile, ai) = (Profile::seeded("marathon-failure", 0), Ai::new());
    ai.plays.fails.store(true, Ordering::SeqCst);
    let mut window = page(profile.place_with(&ai), false, LOW, 1.0);
    fill(&mut window, false);
    window.click_on("Commencer");
    window.wait("the failure", |app| app.marathon.trouble().is_some());
    window.capture("marathon-panne-page");
    assert_eq!(window.app.marathon.form.topic, "Dérivées", "nothing to type again");
    ai.plays.fails.store(false, Ordering::SeqCst);
    window.click_on("Commencer");
    window.wait("the first questions", |app| has(app, 3));
    answer(&mut window, true);
    ai.plays.fails.store(true, Ordering::SeqCst);
    window.press(Key::Enter);
    window.wait("the failure", |app| app.marathon.trouble().is_some());
    let asked = ai.asked();
    answer(&mut window, true);
    window.press(Key::Enter);
    answer(&mut window, true);
    window.capture("marathon-panne");
    assert_eq!(ai.asked(), asked, "nothing is asked again by itself");
    ai.plays.fails.store(false, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(400));
    window.click_on("Réessayer");
    window.wait("the next questions", |app| has(app, 6));
    window.press(Key::Enter);
    assert_eq!(at(&window), 3);
}

/// A key this window cannot read, then none at all: each says what it is about.
#[test]
fn without_a_readable_key_it_says_so() {
    for (script, words) in [("sealed", "ne peut pas être lue ici"), ("", "Aucune IA n'est prête")] {
        let profile = Profile::seeded(&format!("marathon-key-{}", script.len()), 0);
        if !script.is_empty() {
            profile.sealed_keys();
        }
        let mut window = page(profile.place(), false, SIZE, 1.0);
        fill(&mut window, false);
        window.click_on("Commencer");
        window.wait("the refusal", |app| app.marathon.trouble().is_some());
        window.capture(&format!("marathon-cle-{}", script.len()));
        assert!(said(&window, words), "{:?}", window.app.marathon.trouble());
        // Where it gets solved is one click away.
        window.click_on("Ouvrir les réglages IA");
        window.wait("the page about the AI", |app| app.settings.mind.saved().is_some());
        assert_eq!(window.app.settings.category(), Category::Mind);
        assert_eq!(window.app.settings.mind.saved().unwrap().locked, !script.is_empty());
    }
}

/// Stopped while questions are written: they are there when it is taken up again.
#[test]
fn stopped_during_the_writing_nothing_is_lost() {
    let (profile, ai) = (Profile::seeded("marathon-stop", 0), Ai::new());
    let mut window = page(profile.place_with(&ai), false, SIZE, 1.0);
    begin(&mut window, false);
    ai.plays.slow.store(1500, Ordering::SeqCst);
    answer(&mut window, true);
    window.press(Key::Enter);
    window.settle();
    window.click_on("Arrêter la session");
    // Another one begins meanwhile: it waits for its turn, and nothing is refused.
    window.click_on("Commencer");
    window.wait("the other marathon", |app| has(app, 3));
    assert_eq!(window.app.marathon.trouble(), None);
    window.click_on("Arrêter la session");
    window.settle();
    drop(window);
    let kept = profile.marathons_said();
    assert!(kept.contains("quiz | paused | 2/6 | 1 sur 1") && kept.contains("quiz | paused | 1/3"), "{kept}");

    let mut window = page(profile.place_with(&ai), false, LARGE, 1.0);
    assert!(said(&window, "Sessions passées"));
    window.capture("marathon-page-passees");
    window.click_on("Dérivées");
    answer(&mut window, true);
    window.press(Key::Enter);
    window.settle();
    window.click_on("Arrêter la session");
    window.wait("the late questions", |app| {
        let left = app.marathon.kept().and_then(|kept| kept.active_session.as_ref());
        left.is_some_and(|course| course.items.len() == 6)
    });
    window.click_on("Dérivées");
    assert!(has(&window.app, 6));
}

/// The window closes at once, whatever is being written.
#[test]
fn closing_does_not_wait_for_the_ai() {
    let (profile, ai) = (Profile::seeded("marathon-close", 0), Ai::new());
    let mut window = page(profile.place_with(&ai), false, SIZE, 1.0);
    begin(&mut window, false);
    ai.plays.slow.store(30_000, Ordering::SeqCst);
    answer(&mut window, true);
    window.press(Key::Enter);
    let begun = Instant::now();
    while ai.asked() < 2 {
        assert!(begun.elapsed() < Duration::from_secs(10), "the AI was never asked");
        window.frame();
        std::thread::sleep(Duration::from_millis(10));
    }
    let begun = Instant::now();
    drop(window);
    println!("closed in {:?}", begun.elapsed());
    assert!(begun.elapsed() < Duration::from_secs(3), "closed in {:?}", begun.elapsed());
    assert_eq!(profile.marathons_said(), "quiz | paused | 2/3 | 1 sur 1, 0 vues\n1 réponses\n");
}

/// Only the clock moves, and once a second.
#[test]
fn without_animations_only_the_time_goes_on() {
    let (profile, ai) = (Profile::seeded("marathon-still", 0), Ai::new());
    let mut window = page(profile.place_with(&ai), false, SIZE, 1.0);
    begin(&mut window, false);
    answer(&mut window, true);
    std::thread::sleep(Duration::from_millis(300));
    window.settle();
    let mut waited = Vec::new();
    for _ in 0..3 {
        let out = window.context.frame(&mut window.target, &mut window.app);
        assert!(!out.repaint, "still moving");
        let pause = out.wake.expect("the clock asks for its next second") - Instant::now();
        waited.push(pause);
        std::thread::sleep(pause);
    }
    assert!(waited[1..].iter().all(|pause| *pause > Duration::from_millis(900)), "{waited:?}");
    assert!(run(&window).elapsed() >= 2);
}

/// The timer goes on over the other screens, and what is typed in its panel answers nothing.
#[test]
fn the_pomodoro_follows() {
    let (profile, ai) = (Profile::seeded("marathon-pomodoro", 0), Ai::new());
    let mut window = page(profile.place_with(&ai), false, SIZE, 1.0);
    begin(&mut window, false);
    window.click_on("Pomodoro");
    window.capture("marathon-pomodoro");
    window.type_text("1");
    window.settle();
    assert_eq!(run(&window).answer(), (None, None), "the panel is open");
    window.click_on("Démarrer");
    assert!(window.app.pomodoro.started());
    window.press(Key::Escape);
    window.settle();
    assert!(!window.app.pomodoro.open());
    window.click_on("Arrêter la session");
    window.click_on("Mes cours");
    window.wait("the documents", |app| !app.courses.documents().is_empty());
    assert!(window.find("Pomodoro").is_some());
    window.capture("marathon-pomodoro-cours");
    window.click_on("Pomodoro");
    window.click_on("Réinitialiser");
    window.press(Key::Escape);
    window.settle();
    assert!(window.find("Pomodoro").is_none(), "gone once it is not used");
}

/// Over a quiz and over cards, in the smallest window, it hides nothing.
#[test]
fn the_pomodoro_leaves_the_sessions_in_view() {
    for (name, deck) in [("qcm", "Quiz sur la Révolution"), ("cartes", "Dérivées et intégrales")] {
        let profile = Profile::seeded(&format!("pomodoro-{name}"), 0);
        let mut window = page(profile.place(), false, LOW, 1.0);
        window.click_on("Pomodoro");
        window.click_on("Démarrer");
        window.press(Key::Escape);
        window.settle();
        window.click_on("Mes cours");
        window.wait("the documents", |app| !app.courses.documents().is_empty());
        window.click_on(deck);
        window.wait("the deck", |app| matches!(&app.screen, Screen::Deck(deck) if deck.loaded()));
        window.click_on("Commencer");
        window.wait("the session", |app| matches!(app.screen, Screen::Study(..)));
        window.capture(&format!("pomodoro-{name}"));
        let way_out = if name == "qcm" { "Quitter le QCM" } else { "Quitter les cartes" };
        let (timer, way_out) = (window.find("Pomodoro").unwrap(), window.find(way_out).unwrap());
        assert!(timer.1 + 18.0 < way_out.1 - 22.0 && timer.0 < 290.0, "{timer:?} over {way_out:?}");
    }
}

/// Both kinds at the sizes that leave the least and the most room, and at 150 %.
#[test]
fn it_is_whole_and_in_the_middle_at_every_size() {
    for (name, cards, size, scale) in [
        ("petit", false, LOW, 1.0),
        ("petit-cartes", true, LOW, 1.0),
        ("grand", false, LARGE, 1.0),
        ("grand-cartes", true, LARGE, 1.0),
        ("150", false, LARGE, 1.5),
    ] {
        let (profile, ai) = (Profile::seeded(&format!("marathon-size-{name}"), 0), Ai::new());
        let mut window = page(profile.place_with(&ai), false, size, scale);
        window.capture(&format!("marathon-{name}-page"));
        begin(&mut window, cards);
        window.capture(&format!("marathon-{name}-1"));
        if cards {
            window.press(Key::Enter);
            window.settle();
        } else {
            answer(&mut window, false);
        }
        window.capture(&format!("marathon-{name}-2"));
        let stop = window.find("Arrêter la session").unwrap();
        assert!(stop.1 + 22.0 < size.1, "the way out is in view");
        window.click_on("Pomodoro");
        window.capture(&format!("marathon-{name}-pomodoro"));
        window.press(Key::Escape);
        window.settle();
        window.click_on("Arrêter la session");
        window.settle();
        window.capture(&format!("marathon-{name}-reprise"));
    }
}

/// A card that goes, and the colour of an answer.
#[test]
fn it_moves_when_it_may() {
    let (profile, ai) = (Profile::seeded("marathon-motion", 0), Ai::new());
    let mut window = page(profile.place_with(&ai), true, SIZE, 1.0);
    begin(&mut window, true);
    window.press(Key::Enter);
    std::thread::sleep(Duration::from_millis(250));
    window.frame();
    window.capture("marathon-mouvement-1");
    std::thread::sleep(Duration::from_millis(600));
    window.frame();
    window.press(Key::Enter);
    std::thread::sleep(Duration::from_millis(200));
    window.frame();
    window.capture("marathon-mouvement-2");
    window.click_on("Arrêter la session");
}
