//! The example's session as a person goes through it. With `CAPTURES=<folder>` it also keeps a
//! picture of each step.

mod common;

use std::time::{Duration, Instant};

use common::{SIZE, Window};
use cpui::Key;
use quicknote_native::api::Rating;

fn open(animations: bool, scale: f32) -> Window {
    Window::open(None, animations, scale, SIZE)
}

/// The ratings given so far, in order.
fn marks(window: &mut Window) -> Vec<Rating> {
    window.study().marks().into_iter().flatten().collect()
}

#[test]
fn a_whole_session() {
    let mut session = open(true, 1.5);
    session.capture("1-question");
    assert!(!session.study().flipped());
    session.study().rate(Rating::Known, true);
    assert!(marks(&mut session).is_empty(), "no rating before the answer is seen");

    session.press(Key::Space);
    std::thread::sleep(Duration::from_millis(180));
    session.frame();
    session.capture("2-tourne");
    session.settle();
    assert!(session.study().flipped());
    session.capture("3-reponse");

    session.study().rate(Rating::Known, true);
    session.frame();
    std::thread::sleep(Duration::from_millis(430));
    session.frame();
    session.capture("4-depart");
    session.settle();
    assert_eq!(marks(&mut session), [Rating::Known]);

    let others = [Rating::Hard, Rating::Again, Rating::Known, Rating::Known];
    for (i, rating) in others.into_iter().enumerate() {
        session.capture(&format!("5-question-{}", i + 2));
        session.press(Key::Space);
        session.settle();
        session.capture(&format!("5-reponse-{}", i + 2));
        session.study().rate(rating, true);
        session.settle();
    }
    assert!(session.study().finished());
    assert_eq!(marks(&mut session).len(), 5);
    session.capture("6-fin");
    session.press(Key::Space);
    assert!(session.study().finished(), "nothing left to turn");
}

#[test]
fn the_mouse_turns_the_card_and_rates_it() {
    let mut session = open(true, 1.0);
    let card = (800.0, 300.0);
    session.click(card);
    assert!(session.study().flipped(), "a click shows the answer");
    session.click(card);
    assert!(!session.study().flipped(), "another one the question");
    session.click_on("Acquis");
    assert_eq!(marks(&mut session), [Rating::Known], "an answer seen once can be rated from either side");
    assert!(!session.study().flipped(), "the next card shows its question");
    session.click_on("Voir la réponse");
    assert!(session.study().flipped(), "the button turns the card too");
    session.press(Key::Space);
    assert!(!session.study().flipped(), "and Space, with no button left to take it");
    session.press(Key::Left);
    session.settle();
    session.press(Key::Right);
    session.settle();
    assert_eq!(session.study().session().state.current_index, 1, "back to a rated card, and on again");
    session.press(Key::Right);
    assert_eq!(session.study().session().state.current_index, 1, "but not past one to rate");
}

/// Not a check: prints what a frame costs while everything moves.
/// `cargo test --release -- --ignored --nocapture`
#[test]
#[ignore = "a measurement"]
fn what_a_frame_costs() {
    let mut session = open(true, 1.0);
    let report = |name: &str, session: &mut Window| {
        session.frames.clear();
        let begun = Instant::now();
        while begun.elapsed() < Duration::from_millis(620) {
            session.frame();
            std::thread::sleep(Duration::from_millis(3));
        }
        session.frames.sort();
        let at = |share: f32| {
            session.frames[(session.frames.len() as f32 * share) as usize].as_secs_f32() * 1000.0
        };
        println!("{name}: median {:.1} ms, p95 {:.1} ms, {} frames", at(0.5), at(0.95), session.frames.len());
    };
    report("still, sea moving", &mut session);
    session.study().flip();
    report("card turning", &mut session);
    session.study().rate(Rating::Known, true);
    report("card leaving, with the light", &mut session);
    report("next card, waves moving", &mut session);
    report("next card, waves moving", &mut session);
    let (cost, slowed) = session.app.ocean_cost();
    println!("one sea frame with the card: {:.1} ms, slowed {slowed} times", cost.as_secs_f32() * 1000.0);
}

#[test]
fn without_animations_everything_is_immediate_and_still() {
    let mut session = open(false, 1.0);
    session.press(Key::Space);
    session.frame();
    assert!(!session.frame(), "nothing left to animate after the card turned");
    session.study().rate(Rating::Again, false);
    session.frame();
    assert!(!session.frame(), "and nothing after it was rated");
}

/// The cards are in the middle of a large window, and stay where they are once turned.
#[test]
fn the_deck_is_in_the_middle_and_does_not_move() {
    let mut session = Window::open(None, false, 1.0, (1707.0, 967.0));
    let edges = |session: &Window| {
        let quit = session.find("Quitter les cartes").unwrap().1 - 22.0;
        (quit, session.find("Est-ce que tu le savais ?"))
    };
    let (top, none) = edges(&session);
    assert!(none.is_none());
    session.press(Key::Space);
    session.settle();
    let (after, _) = edges(&session);
    assert_eq!(top, after, "turning the card moves nothing");
    let bottom = session.find("Acquis").unwrap().1.max(session.find("Difficile").unwrap().1);
    let height = 967.0 / session.context.zoom();
    assert!(top > 80.0 && bottom < height - 80.0, "{top} to {bottom} of {height}");
}
