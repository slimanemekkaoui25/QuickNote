//! The quiz, over a folder made for the test. With `CAPTURES=<folder>` it also keeps a picture of
//! each step.

mod common;

use std::time::Duration;

use common::{Profile, SIZE, Window};
use cpui::Key;
use quicknote_native::app::{QuickNote, Screen};

const QUIZ: &str = "Quiz sur la Révolution";
const SHUFFLE: &str = "Mélanger les questions et les réponses";

fn ready(app: &mut QuickNote) -> bool {
    matches!(&app.screen, Screen::Deck(deck) if deck.loaded())
}

fn finished(app: &mut QuickNote) -> bool {
    app.quiz().is_some_and(|quiz| quiz.finished())
}

/// The window with the page of the quiz in front.
fn page(profile: &Profile, animations: bool, size: (f32, f32)) -> Window {
    scaled(profile, animations, size, 1.0)
}

fn scaled(profile: &Profile, animations: bool, size: (f32, f32), scale: f32) -> Window {
    let mut window = Window::open(Some(profile.place()), animations, scale, size);
    window.wait("the documents", |app| !app.courses.documents().is_empty());
    window.click_on(QUIZ);
    window.wait("the quiz", ready);
    window
}

/// The quiz begun, its questions in order.
fn begun(profile: &Profile, animations: bool, size: (f32, f32)) -> Window {
    let mut window = page(profile, animations, size);
    window.click_on(SHUFFLE);
    window.click_on("Commencer");
    window.wait("the questions", |app| app.quiz().is_some());
    assert_eq!(window.quiz().session().item_order, ["q1", "q2", "q3", "q4"]);
    window
}

fn at(window: &mut Window) -> usize {
    window.quiz().session().state.current_index
}

fn said(window: &Window, text: &str) -> bool {
    window.names().iter().any(|name| name.contains(text))
}

/// Answers the question on screen from the keyboard.
fn answer(window: &mut Window, digit: &str) {
    window.type_text(digit);
    window.press(Key::Enter);
    window.press(Key::Enter);
}

/// Begun with the mouse, left half way, taken up after the window closed, finished from the
/// keyboard, then played again with the mistakes alone.
#[test]
fn a_quiz_from_the_list_to_the_mistakes() {
    let profile = Profile::seeded("quiz", 0);
    let window = page(&profile, false, SIZE);
    window.capture("qcm-page-1");
    assert!(said(&window, "4 questions pour vérifier tes acquis"));
    drop(window);

    let mut window = begun(&profile, false, SIZE);
    window.capture("qcm-question");
    window.click_on("Valider");
    assert_eq!(window.quiz().marks()[0], None, "nothing to correct yet");
    window.click_on("2. 1792");
    window.click_on("1. 1789");
    assert_eq!(window.quiz().selected(), Some(0), "a choice can change until it is corrected");
    window.capture("qcm-choisi");
    window.click_on("Valider");
    assert_eq!(window.quiz().marks()[0], Some(true));
    window.capture("qcm-juste");
    assert!(said(&window, "C'est juste") && said(&window, "Le 14 juillet 1789."));
    window.type_text("é");
    assert_eq!(window.quiz().selected(), Some(0), "and not afterwards");
    std::thread::sleep(Duration::from_millis(400));
    window.click_on("Question suivante");
    window.click_on("3. 1{,}2 %");
    window.click_on("Valider");
    assert_eq!(window.quiz().marks()[1], Some(false));
    window.capture("qcm-faux");
    assert!(said(&window, "Pas tout à fait"));
    window.press(Key::Right);
    window.type_text("&");
    window.settle();
    window.capture("qcm-longue-question");
    drop(window);
    let kept = "restart | active | 1/4 | q1-0 juste | q2-2 faux | q3-0 choisi | q4 -\n";
    assert_eq!(profile.answers_said(), kept, "saved although the window closed at once");

    let mut window = page(&profile, false, SIZE);
    window.capture("qcm-page-2");
    assert!(said(&window, "1 juste sur 2, tes réponses sont enregistrées"));
    window.click_on(SHUFFLE);
    window.click_on("Reprendre à la question 3");
    window.wait("the questions", |app| app.quiz().is_some());
    assert_eq!((at(&mut window), window.quiz().selected()), (2, Some(0)));
    window.press(Key::Enter);
    window.press(Key::Enter);
    answer(&mut window, "'");
    window.wait("the results", finished);
    window.capture("qcm-resultats");
    assert_eq!(window.quiz().session().score.correct, 2);
    assert!(said(&window, "2 bonnes réponses sur 4") && said(&window, "À revoir"));

    window.click_on("Revoir mes 2 erreurs");
    window.wait("the mistakes", |app| app.quiz().is_some_and(|quiz| !quiz.finished()));
    assert_eq!(window.quiz().session().item_order, ["q2", "q4"], "only what was missed");
    answer(&mut window, "&");
    window.type_text("&");
    window.press(Key::Enter);
    window.settle();
    window.capture("qcm-affilee");
    assert!(said(&window, "2 d'affilée"));
    window.press(Key::Enter);
    window.wait("the results", finished);
    window.capture("qcm-tout-juste");
    assert!(!said(&window, "Revoir m"), "nothing was missed this time");
    window.click_on("Retour");
    window.wait("the page", ready);
    window.capture("qcm-page-3");
    assert!(said(&window, "2/4 bonnes réponses") && said(&window, "2/2 bonnes réponses"));
}

/// One press of Enter is one step, whatever has the focus.
#[test]
fn enter_never_skips_a_correction() {
    let profile = Profile::seeded("enter", 0);
    let mut window = begun(&profile, false, SIZE);
    // The choice just clicked keeps the focus.
    window.click_on("1. 1789");
    window.press(Key::Enter);
    window.settle();
    assert_eq!((at(&mut window), window.quiz().marks()[0]), (0, Some(true)), "corrected, and still there");
    window.press(Key::Enter);
    window.settle();
    assert_eq!(at(&mut window), 1);
    // So does the button, which says something else once clicked.
    window.type_text("1");
    window.click_on("Valider");
    assert_eq!((at(&mut window), window.quiz().marks()[1]), (1, Some(true)));
    window.press(Key::Enter);
    window.settle();
    assert_eq!((at(&mut window), window.quiz().marks()[2]), (2, None));
    // A double click on it corrects, no more.
    window.type_text("1");
    let button = window.find("Valider").unwrap();
    window.context.input.pointer = Some(button);
    for _ in 0..2 {
        window.frame();
        window.context.input.pressed = true;
        window.frame();
        window.context.input.released = true;
        window.frame();
    }
    assert_eq!((at(&mut window), window.quiz().marks()[2]), (2, Some(true)));
    // Back, and on again, with the arrows.
    for (key, index) in [(Key::Left, 1), (Key::Left, 0), (Key::Right, 1), (Key::Right, 2), (Key::Right, 3)] {
        window.press(key);
        assert_eq!(at(&mut window), index);
    }
    window.press(Key::Right);
    assert_eq!(at(&mut window), 3, "not past a question to answer");
    assert_eq!(window.quiz().trouble(), None);
}

/// Another window moved the session on: the answer is refused, said, and the quiz reloaded.
#[test]
fn an_answer_the_server_refuses_is_not_counted() {
    let profile = Profile::seeded("quiz-conflict", 0);
    let mut window = begun(&profile, false, SIZE);
    profile.moved_elsewhere();
    window.type_text("1");
    window.wait("the refusal", |app| app.quiz().is_some_and(|quiz| quiz.trouble().is_some()));
    window.capture("qcm-refus");
    window.press(Key::Enter);
    assert_eq!(window.quiz().marks()[0], None, "nothing more until it is reloaded");
    window.click_on("Recharger le QCM");
    window.wait("the quiz again", |app| app.quiz().is_some_and(|quiz| quiz.trouble().is_none()));
    assert_eq!(window.quiz().selected(), None, "the lost answer is gone from the screen");
    answer(&mut window, "1");
    window.settle();
    drop(window);
    assert_eq!(profile.answers_said(), "restart | active | 1/4 | q1-0 juste | q2 - | q3 - | q4 -\n");
}

/// The verdict opens under the question without moving it, and comes in view by itself when the
/// window is too low for both.
#[test]
fn the_verdict_is_seen_and_nothing_above_it_moves() {
    let profile = Profile::seeded("quiz-low", 0);
    let mut window = begun(&profile, false, SIZE);
    let question = |window: &Window| window.find("1. 1789").unwrap();
    let before = question(&window);
    window.type_text("1");
    window.press(Key::Enter);
    window.settle();
    assert_eq!(question(&window), before);
    drop(window);

    let profile = Profile::seeded("quiz-lowest", 0);
    drop(begun(&profile, false, SIZE));
    let mut window = page(&profile, false, (980.0, 640.0));
    window.capture("qcm-petit-page");
    window.click_on("Reprendre à la question 1");
    window.wait("the questions", |app| app.quiz().is_some());
    window.capture("qcm-petit-question");
    window.type_text("1");
    window.press(Key::Enter);
    window.settle();
    window.capture("qcm-petit-juste");
    let (_, y) = window.find("Le 14 juillet 1789.").unwrap();
    assert!((0.0..640.0).contains(&y), "the explanation is at {y}");
    for digit in ["3", "3"] {
        window.press(Key::Enter);
        window.type_text(digit);
        window.settle();
        window.press(Key::Enter);
        window.settle();
        let number = at(&mut window) + 1;
        window.capture(&format!("qcm-petit-{number}"));
    }
    // The longest question, choice and explanation the server accepts.
    window.press(Key::Enter);
    window.settle();
    window.capture("qcm-petit-longue-1");
    for _ in 0..12 {
        window.press(Key::Down);
    }
    window.type_text("2");
    window.settle();
    window.capture("qcm-petit-longue-2");
    window.press(Key::Enter);
    window.settle();
    window.capture("qcm-petit-longue-3");
    let (_, y) = window.find("Pas tout à fait").unwrap();
    assert!((0.0..240.0).contains(&y), "a long explanation is read from its start, at {y}");
    window.press(Key::Enter);
    window.wait("the results", finished);
    window.capture("qcm-petit-resultats");
}

/// In a large window the question and its choices are in the middle, before and after.
#[test]
fn the_question_is_in_the_middle_of_a_large_window() {
    let profile = Profile::seeded("quiz-large", 0);
    let mut window = begun(&profile, false, (2560.0, 1400.0));
    window.capture("qcm-grand-question");
    // The bars are above the question as far as these spaces say, and the button ends the rest.
    let bars = window.find("1. 1789").unwrap().1 - 34.0 - 34.0 - 46.0 - 36.0 - 6.0;
    let bottom = window.find("Valider").unwrap().1 + 24.0;
    let below = 1400.0 / window.context.zoom() - bottom;
    assert!((bars - below).abs() < 3.0, "{bars} above, {below} below");
    window.type_text("2");
    window.press(Key::Enter);
    window.settle();
    window.capture("qcm-grand-faux");
    assert_eq!(window.find("Question suivante").unwrap().1 + 24.0, bottom);
}

/// The same on a screen at 150 %. The quiz was begun in another window.
#[test]
fn a_dense_screen_shows_it_whole() {
    let profile = Profile::seeded("quiz-dense", 0);
    drop(begun(&profile, false, SIZE));
    let mut window = scaled(&profile, false, (1707.0, 967.0), 1.5);
    window.click_on("Reprendre à la question 1");
    window.wait("the questions", |app| app.quiz().is_some());
    answer(&mut window, "1");
    window.settle();
    window.capture("qcm-150-question");
    answer(&mut window, "1");
    window.press(Key::Left);
    window.settle();
    window.capture("qcm-150-juste");
    assert!(said(&window, "2 d'affilée"));
    window.press(Key::Right);
    window.type_text("3");
    window.press(Key::Enter);
    window.settle();
    window.capture("qcm-150-faux");
}

/// Nothing is drawn again once the answer is there: the computer rests.
#[test]
fn without_animations_everything_is_immediate_and_still() {
    let profile = Profile::seeded("quiz-still", 0);
    let mut window = begun(&profile, false, SIZE);
    for step in ["chosen", "corrected", "followed"] {
        match step {
            "chosen" => window.type_text("2"),
            _ => window.press(Key::Enter),
        }
        window.frame();
        // What the server answers is another reason to draw: wait for it to have come.
        std::thread::sleep(Duration::from_millis(300));
        window.settle();
        assert!(!window.frame(), "still moving once {step}");
    }
    assert_eq!(at(&mut window), 1);
}

/// What moves after a mistake: the light, the shake, then the right answer a moment later.
#[test]
fn a_mistake_in_motion() {
    let profile = Profile::seeded("quiz-motion", 0);
    let mut window = begun(&profile, true, SIZE);
    window.settle();
    window.type_text("2");
    window.settle();
    window.press(Key::Enter);
    for (i, pause) in [60, 120, 160, 160, 200].into_iter().enumerate() {
        std::thread::sleep(Duration::from_millis(pause));
        window.frame();
        window.capture(&format!("qcm-anime-{}", i + 1));
    }
    window.settle();
    window.capture("qcm-anime-fin");
    window.press(Key::Enter);
    std::thread::sleep(Duration::from_millis(60));
    window.frame();
    window.capture("qcm-anime-suite");
    assert_eq!(at(&mut window), 1);
}

/// Not a check: prints what a frame costs while a mistake is corrected.
/// `cargo test --release -- --ignored --nocapture`
#[test]
#[ignore = "a measurement"]
fn what_a_correction_costs() {
    let profile = Profile::seeded("quiz-cost", 0);
    let mut window = begun(&profile, true, SIZE);
    window.type_text("2");
    window.settle();
    for (name, key) in
        [("at rest", None), ("a correction", Some(Key::Enter)), ("the next one", Some(Key::Enter))]
    {
        window.frames.clear();
        if let Some(key) = key {
            window.press(key);
        }
        for _ in 0..50 {
            window.frame();
            std::thread::sleep(Duration::from_millis(8));
        }
        window.frames.sort();
        let ms = |share: f32| window.frames[(50.0 * share) as usize].as_secs_f32() * 1000.0;
        println!("{name}: {:.1} ms in the middle, {:.1} ms at worst", ms(0.5), ms(0.98));
    }
}
