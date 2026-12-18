//! Written questions, corrected by an AI the test plays. With `CAPTURES=<folder>` it also keeps a
//! picture of each step.

mod common;

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use common::{Ai, Profile, SIZE, Window, rows};
use cpui::Key;
use quicknote_native::api::Worth;
use quicknote_native::app::{QuickNote, Screen};
use quicknote_native::written::Written;
use serde_json::{Value, json};

const TITLE: &str = "Questions écrites - La photosynthèse";
const ANSWER: &str = "C'est quand la plante utilise la lumière pour transformer l'eau et le CO2 en \
                      sucre. Elle rejette du dioxyde de carbone.";

fn ready(app: &mut QuickNote) -> bool {
    matches!(&app.screen, Screen::Deck(deck) if deck.loaded())
}

fn page(profile: &Profile, ai: &Ai, animations: bool, size: (f32, f32)) -> Window {
    let mut window = Window::open(Some(profile.place_with(ai)), animations, 1.0, size);
    window.wait("the documents", |app| !app.courses.documents().is_empty());
    // In the smallest window it is below the edge: found as a student would.
    window.click_on("Rechercher dans les documents");
    window.type_text("écrites");
    window.wait("the search", |app| app.courses.documents().len() == 1);
    window.click_on(TITLE);
    window.wait("the questions", ready);
    window
}

/// The questions begun, in their order.
fn begun(profile: &Profile, ai: &Ai, animations: bool, size: (f32, f32)) -> Window {
    let mut window = page(profile, ai, animations, size);
    window.click_on("Mélanger les questions");
    window.click_on("Commencer");
    window.wait("the first question", |app| app.written().is_some());
    window.settle();
    window
}

fn written(window: &mut Window) -> &mut Written {
    window.app.written().expect("written questions are open")
}

fn says(window: &Window, text: &str) -> bool {
    window.names().iter().any(|name| name.contains(text))
}

fn until(window: &mut Window, done: &dyn Fn(&mut Window) -> bool) {
    let begun = Instant::now();
    while !done(window) {
        assert!(begun.elapsed() < Duration::from_secs(40), "{:#?}", window.names());
        window.settle();
    }
}

/// Past the time where a second click is taken for the same one.
fn unhurried(window: &mut Window) {
    std::thread::sleep(Duration::from_millis(380));
    window.frame();
}

fn verdicts(points: &[(&str, &str, &str, &str, &str)]) -> String {
    let one = |(id, verdict, extract, word, reason): &(&str, &str, &str, &str, &str)| json!({ "id": id, "verdict": verdict, "extract": extract, "word": word, "reason": reason });
    json!({ "points": points.iter().map(one).collect::<Vec<_>>() }).to_string()
}

fn mixed() -> String {
    verdicts(&[
        ("p1", "juste", "utilise la lumière", "", ""),
        ("p2", "oublié", "", "dans les chloroplastes", "Ta réponse ne dit pas où ça se passe."),
        ("p3", "imprécis", "sucre", "glucose", "Tu as écrit « sucre ». Le cours dit « glucose »."),
        ("p4", "juste", "l'eau et le CO2", "", ""),
        ("p5", "faux", "dioxyde de carbone", "dioxygène", "Le dioxyde de carbone, elle l'absorbe."),
    ])
}

fn replies(ai: &Ai, text: &str) {
    *ai.plays.replies.lock().unwrap() = text.into();
}

/// From the list to the results: corrected, discussed, written again, passed, then taken up with
/// what was incomplete.
#[test]
fn an_answer_is_corrected_and_discussed() {
    let (profile, ai) = (Profile::seeded("written", 0), Ai::new());
    profile.essays();
    let window = page(&profile, &ai, false, SIZE);
    window.capture("ecrit-1-page");
    assert!(says(&window, "2 questions à expliquer avec tes mots"));
    assert!(!says(&window, "Modifier les"), "a point cannot be changed without its place in the course");
    drop(window);

    let mut window = begun(&profile, &ai, false, SIZE);
    window.capture("ecrit-2-vide");
    window.click_on("Corriger");
    assert_eq!(ai.asked(), 0, "nothing to correct yet");
    // Anywhere on the sheet.
    let (_, y) = window.find("Ta réponse").unwrap();
    window.click((440.0, y));
    window.type_text(ANSWER);
    window.settle();
    assert_eq!(written(&mut window).draft(), ANSWER);
    window.capture("ecrit-3-reponse");

    replies(&ai, &mixed());
    ai.plays.slow.store(1200, Ordering::SeqCst);
    window.click_on("Corriger");
    assert!(written(&mut window).reading() && says(&window, "L'IA compare ta réponse à ton cours"));
    window.capture("ecrit-4-lecture");
    window.wait("the correction", |app| app.written().unwrap().corrected().is_some());
    window.capture("ecrit-5-corrige");
    ai.plays.slow.store(0, Ordering::SeqCst);
    let asked = ai.plays.asked.lock().unwrap().last().unwrap().clone();
    assert!(asked.contains("l'eau et le CO2") && asked.contains("Grâce à l'énergie lumineuse"));
    assert_eq!(written(&mut window).points(), (2, 5));
    assert!(says(&window, "2 points sur 5") && says(&window, "Elle fabrique du glucose : À préciser"));
    assert!(says(&window, "Ta réponse ne dit pas où ça se passe."), "what is missing is shown first");

    // The last word is the student's, and can be taken back.
    window.click_on("Elle rejette du dioxygène : Faux");
    window.capture("ecrit-6-faux");
    assert!(says(&window, "Le dioxyde de carbone, elle l'absorbe."));
    window.click_on("Elle fabrique du glucose : À préciser");
    window.click_on("Je l'avais dit, compter ce point");
    window.capture("ecrit-7-compte");
    assert!(says(&window, "3 points sur 5") && says(&window, "Elle fabrique du glucose : Compté par toi"));
    window.click_on("Annuler");
    assert!(says(&window, "2 points sur 5"));

    // Written better, over what was there.
    unhurried(&mut window);
    window.click_on("Réécrire");
    assert!(written(&mut window).corrected().is_none());
    window.type_text(" Tout se passe dans les chloroplastes.");
    let better = format!("{ANSWER} Tout se passe dans les chloroplastes.");
    assert_eq!(written(&mut window).draft(), better, "from where it stopped");
    let right = |id| (id, "juste", "", "", "");
    replies(&ai, &verdicts(&["p1", "p2", "p3", "p4", "p5"].map(right)));
    window.context.input.command = true;
    window.press(Key::Enter);
    window.context.input.command = false;
    window.wait("the second correction", |app| app.written().unwrap().corrected().is_some());
    window.capture("ecrit-8-tout-juste");
    assert!(says(&window, "5 points sur 5"));
    window.press(Key::Enter);
    window.settle();
    assert_eq!(written(&mut window).session().state.current_index, 1);

    window.click_on("Je ne sais pas");
    window.settle();
    window.capture("ecrit-9-passe");
    assert!(says(&window, "Voilà ce qu'il fallait dire") && says(&window, "À apprendre"));
    unhurried(&mut window);
    window.click_on("Voir mes résultats");
    window.wait("the results", |app| app.written().is_some_and(|written| written.finished()));
    window.capture("ecrit-10-resultats");
    assert!(says(&window, "5 points sur 7") && says(&window, "Il manquait : "));
    let events = rows(&profile, "learning_events", "rowid");
    let answered: Vec<&Value> =
        events.iter().filter(|event| event["event_type"] == "practice.quiz.answered").collect();
    assert_eq!(answered.len(), 2, "each question counts once, as it was left");
    assert_eq!(answered[0]["payload_json"]["points"], json!({ "found": 5, "total": 5 }));

    window.click_on("Réécrire ma réponse incomplète");
    window.wait("what was incomplete", |app| app.written().is_some_and(|written| !written.finished()));
    assert_eq!(written(&mut window).session().item_order, ["w2"]);
    window.click_on("Quitter");
    window.wait("the page", ready);
    window.capture("ecrit-11-tentatives");
    assert!(says(&window, "5/7 points trouvés") && says(&window, "Reprendre à la question 1"));
}

/// The AI does not answer, or says nothing that can be read: the answer stays, is kept although the
/// window closes, and the student can correct it alone.
#[test]
fn an_answer_survives_an_ai_that_fails() {
    let (profile, ai) = (Profile::seeded("written-fails", 0), Ai::new());
    profile.essays();
    let mut window = begun(&profile, &ai, false, SIZE);
    window.type_text("Elle utilise la lumière.");
    ai.plays.fails.store(true, Ordering::SeqCst);
    window.click_on("Corriger");
    window.wait("the failure", |app| app.written().unwrap().failed().is_some());
    window.capture("ecrit-panne");
    assert!(says(&window, "Ta réponse est gardée.") && says(&window, "Réessayer"));

    ai.plays.fails.store(false, Ordering::SeqCst);
    replies(&ai, "Très bonne réponse, 18/20");
    window.click_on("Réessayer");
    window.wait("the second failure", |app| app.written().unwrap().failed().is_some());
    assert!(written(&mut window).corrected().is_none(), "no correction is made up");
    window.type_text(" Et de l'eau.");
    drop(window);

    let mut window = page(&profile, &ai, false, SIZE);
    window.click_on("Reprendre à la question 1");
    window.wait("the question", |app| app.written().is_some());
    window.settle();
    let whole = "Elle utilise la lumière. Et de l'eau.";
    assert_eq!(written(&mut window).draft(), whole, "kept although the window closed at once");
    ai.plays.fails.store(true, Ordering::SeqCst);
    window.click_on("Corriger");
    window.wait("the failure", |app| app.written().unwrap().failed().is_some());
    window.click_on("Me corriger avec le cours");
    window.settle();
    assert!(says(&window, "Qu'est-ce que tu avais dit ?") && says(&window, "Compare avec ta copie."));
    window.capture("ecrit-seul");
    window.click_on("Je l'avais dit, compter ce point");
    assert!(says(&window, "1 point sur 5") && says(&window, "Elle utilise la lumière : Je l'avais dit"));
    drop(window);

    let mut window = page(&profile, &ai, false, SIZE);
    window.click_on("Reprendre à la question 1");
    window.wait("the correction again", |app| app.written().is_some());
    assert_eq!(written(&mut window).points(), (1, 5), "what the student said is kept too");
}

/// A correction stopped, or left, changes nothing when it comes.
#[test]
fn a_correction_can_be_stopped() {
    let (profile, ai) = (Profile::seeded("written-stopped", 0), Ai::new());
    profile.essays();
    let mut window = begun(&profile, &ai, true, SIZE);
    window.type_text(ANSWER);
    replies(&ai, &mixed());
    ai.plays.slow.store(1500, Ordering::SeqCst);
    let button = window.find("Corriger").unwrap();
    window.context.input.pointer = Some(button);
    for _ in 0..2 {
        window.frame();
        window.context.input.pressed = true;
        window.frame();
        window.context.input.released = true;
        window.frame();
    }
    assert!(written(&mut window).reading(), "a double click does not stop what it began");
    std::thread::sleep(Duration::from_millis(700));
    window.frame();
    window.frame();
    window.capture("ecrit-lumiere");
    window.click_on("Arrêter");
    assert!(!written(&mut window).reading() && says(&window, "Corriger"));
    let begun = Instant::now();
    while begun.elapsed() < Duration::from_millis(1700) {
        window.frame();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(written(&mut window).corrected().is_none() && written(&mut window).failed().is_none());

    ai.plays.slow.store(0, Ordering::SeqCst);
    window.click_on("Corriger");
    until(&mut window, &|window| written(window).corrected().is_some());
    let marks = &written(&mut window).corrected().unwrap().marks;
    assert_eq!((marks[0].verdict, marks[4].verdict), (Worth::Right, Worth::Wrong));
    let begun = Instant::now();
    while begun.elapsed() < Duration::from_millis(1800) {
        window.frame();
    }
    window.capture("ecrit-anime");
}

/// Made from the page of a course, with what the course says under each point.
#[test]
fn questions_are_made_from_a_course() {
    let (profile, ai) = (Profile::seeded("written-made", 0), Ai::new());
    profile.sheet_and_photo();
    let mut window = Window::open(Some(profile.place_with(&ai)), false, 1.0, SIZE);
    window.wait("the documents", |app| !app.courses.documents().is_empty());
    window.click_on("La photosynthèse");
    window.wait("the course", |app| app.reader.as_ref().is_some_and(|reader| reader.reading().is_some()));
    window.click_on("S'entraîner");
    window.capture("ecrit-menu");
    let (x, _) = window.find("Créer").unwrap();
    let (_, y) = window.find("Des questions écrites").unwrap();
    let point = |text: &str, quote: &str| json!({ "text": text, "quote": quote });
    let asked = |question: &str| {
        json!({ "question": question, "points": [
            point("Elle transforme la lumière en matière", "transforme la lumière en matière"),
            point("C'est la photosynthèse", "La photosynthèse"),
            point("Elle fait de la magie", "le cours ne dit pas cela du tout"),
        ] })
    };
    ai.plays.fails.store(true, Ordering::SeqCst);
    window.click((x, y));
    until(&mut window, &|window| says(window, "Les questions n'ont pas pu être écrites"));
    ai.plays.fails.store(false, Ordering::SeqCst);
    ai.plays.slow.store(800, Ordering::SeqCst);
    let items = ["Que fait la photosynthèse ?", "Comment la plante fabrique-t-elle sa matière ?"].map(asked);
    replies(&ai, &json!({ "items": items }).to_string());
    window.click_on("Réessayer");
    assert!(says(&window, "Tes questions s'écrivent"));
    window.capture("ecrit-attente");
    until(&mut window, &|window| ready(&mut window.app));
    window.capture("ecrit-fait");
    window.click_on("Commencer");
    window.wait("the question", |app| app.written().is_some());
    let item = &written(&mut window).session().snapshot.items[0];
    let quotes: Vec<&str> = item.points.iter().map(|point| point.quote.as_str()).collect();
    assert_eq!(quotes.len(), 2, "a point the course does not say is left out: {quotes:?}");
}

/// The same in the smallest window, and with an answer as long as it can be.
#[test]
fn everything_fits_in_a_small_window() {
    let (profile, ai) = (Profile::seeded("written-small", 0), Ai::new());
    profile.essays();
    let mut window = begun(&profile, &ai, false, (980.0, 640.0));
    window.capture("ecrit-petit-vide");
    window.type_text(ANSWER);
    replies(&ai, &mixed());
    window.click_on("Corriger");
    window.wait("the correction", |app| app.written().unwrap().corrected().is_some());
    std::thread::sleep(Duration::from_millis(550));
    window.settle();
    window.capture("ecrit-petit-corrige");
    window.click_on("Réécrire");
    window.type_text(&" mot".repeat(1200));
    window.settle();
    let long = written(&mut window).draft().encode_utf16().count();
    assert!((3990..=4000).contains(&long), "{long}");
    window.capture("ecrit-petit-long");
    window.click_on("Corriger");
    window.wait("the long correction", |app| app.written().unwrap().corrected().is_some());
    window.capture("ecrit-petit-long-corrige");
}
