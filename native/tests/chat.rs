//! The chat, with an AI played by the test.

mod common;

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use common::{Ai, Profile, SENTENCES, SIZE, Window, pdf};
use cpui::Key;
use quicknote_native::app::{QuickNote, Screen};
use quicknote_native::server::Place;
use quicknote_native::store::Store;
use quicknote_native::talk::Wanted;

const ANSWER: &str = "## La limite\n\nUne **limite** dit vers quoi tend $f(x)$ quand $x$ approche de $a$ :\n\n\
    $$\\lim_{x \\to a} f(x) = \\ell$$\n\n1. On regarde la courbe.\n2. On lit la valeur.\n   - à gauche\n   - à droite\n\n\
    | Fonction | Limite en 0 |\n|---|---:|\n| $\\frac{\\sin x}{x}$ | 1 |\n| $e^x$ | 1 |\n\n\
    > Le taux d'accroissement est une limite.\n\n```python\nprint(1 / 3)\n```\n\nVoir https://www.exemple.fr/limites pour la suite.";

fn read(app: &mut QuickNote) -> bool {
    matches!(app.screen, Screen::Chat) && app.chat.talk().is_some()
}

fn open_at(place: Place, size: (f32, f32)) -> Window {
    let mut window = Window::open_on(Screen::Chat, Some(place), false, 1.0, size);
    window.wait("the chat", read);
    window
}

fn messages(app: &QuickNote) -> usize {
    app.chat.talk().map_or(0, |talk| talk.messages.len())
}

fn ask(window: &mut Window, text: &str) {
    window.type_text(text);
    window.press(Key::Enter);
}

fn answered(window: &mut Window, count: usize) {
    window.wait("the answer", |app| messages(app) == count && !app.chat.answering());
}

fn said(window: &Window, words: &str) -> bool {
    window.names().iter().any(|name| name.contains(words))
}

/// Where something said in the thread is: the list on the left may hold the same words.
fn height(window: &Window, words: &str) -> f64 {
    let tree = window.context.accessibility();
    let named =
        |node: &cpui::accesskit::Node| node.label().or(node.value()).is_some_and(|name| name.contains(words));
    let mut found = tree.nodes.iter().filter(|(_, node)| named(node)).filter_map(|(_, node)| node.bounds());
    found.find(|bounds| bounds.x0 > 340.0).unwrap_or_else(|| panic!("no « {words} »")).y0
}

#[test]
fn an_answer_is_read_while_it_is_written_and_kept() {
    let (profile, ai) = (Profile::seeded("chat-nominal", 0), Ai::new());
    *ai.plays.says.lock().unwrap() = ANSWER.into();
    ai.plays.pace.store(25, Ordering::SeqCst);
    let mut window = open_at(profile.place_with(&ai), SIZE);
    window.capture("chat-vide");
    ask(&mut window, "Explique-moi les limites");
    assert_eq!(window.app.chat.draft, "");
    window.wait("the first words", |app| app.chat.written().contains("courbe"));
    assert!(window.app.chat.answering(), "shown before it is over");
    window.capture("chat-en-cours");
    answered(&mut window, 2);
    window.capture("chat-reponse");
    assert_eq!(window.app.chat.talk().unwrap().conversations.len(), 1);

    // Another window finds it again.
    drop(window);
    let window = open_at(profile.place_with(&ai), SIZE);
    assert!(said(&window, "Une limite dit vers quoi tend") && said(&window, "Explique-moi les limites"));
    window.capture("chat-rouvert");
}

/// Only what is under the last word changes, until the window is full.
#[test]
fn nothing_jumps_while_an_answer_comes() {
    let (profile, ai) = (Profile::seeded("chat-still", 0), Ai::new());
    *ai.plays.says.lock().unwrap() = "Une réponse courte, en **une** phrase.".into();
    ai.plays.pace.store(60, Ordering::SeqCst);
    let mut window = open_at(profile.place_with(&ai), SIZE);
    for (count, text) in [(2, "Première question"), (4, "Deuxième question")] {
        ask(&mut window, text);
        window.wait("the first words", |app| !app.chat.written().is_empty());
        let top = height(&window, "Première question");
        answered(&mut window, count);
        assert_eq!(height(&window, "Première question"), top);
    }
    window.capture("chat-deux");

    // The server keeps what was written on several lines as one: it is shown so from the start.
    let mut window = {
        drop(window);
        open_at(profile.place_with(&ai), SIZE)
    };
    window.click_on("Nouvelle conversation");
    window.wait("an empty page", |app| messages(app) == 0);
    window.type_text("Un  début");
    window.context.input.shift = true;
    window.press(Key::Enter);
    window.press(Key::Enter);
    window.context.input.shift = false;
    ask(&mut window, "et une fin");
    window.wait("the first words", |app| !app.chat.written().is_empty());
    window.capture("chat-lignes-1");
    let places = |window: &Window| (height(window, "Un début et une fin"), height(window, "Une réponse"));
    let before = places(&window);
    answered(&mut window, 2);
    window.capture("chat-lignes-2");
    assert_eq!(places(&window), before);
}

#[test]
fn stopping_gives_the_message_back_and_keeps_nothing() {
    let (profile, ai) = (Profile::seeded("chat-stop", 0), Ai::new());
    *ai.plays.says.lock().unwrap() = "mot ".repeat(200);
    ai.plays.pace.store(40, Ordering::SeqCst);
    let mut window = open_at(profile.place_with(&ai), SIZE);
    ask(&mut window, "Raconte");
    window.wait("the first words", |app| !app.chat.written().is_empty());
    window.click_on("Arrêter la réponse");
    assert_eq!(window.app.chat.draft, "Raconte");
    window.capture("chat-arrete");
    // The next one waits for the first to be given up, and is the only one kept.
    *ai.plays.says.lock().unwrap() = "Voilà.".into();
    window.press(Key::Enter);
    answered(&mut window, 2);
    assert_eq!(window.app.chat.talk().unwrap().messages[1].text, "Voilà.");
}

#[test]
fn a_failure_is_said_and_tried_again() {
    let (profile, ai) = (Profile::seeded("chat-fail", 0), Ai::new());
    *ai.plays.says.lock().unwrap() = "Voilà.".into();
    ai.plays.fails.store(true, Ordering::SeqCst);
    let mut window = open_at(profile.place_with(&ai), SIZE);
    ask(&mut window, "Raconte");
    window.wait("the failure", |app| app.chat.failure().is_some());
    assert_eq!(messages(&window.app), 0);
    window.click_on("Détails techniques");
    window.capture("chat-panne");
    window.click_on("Modifier");
    assert_eq!(window.app.chat.draft, "Raconte");
    window.press(Key::Enter);
    window.wait("the failure", |app| app.chat.failure().is_some());
    ai.plays.fails.store(false, Ordering::SeqCst);
    window.click_on("Réessayer");
    answered(&mut window, 2);
}

/// A formula never closed: the check asks the AI to put it right.
const UNCLOSED: &str = "La dérivée de la fonction carré est $f'(x) = 2x et elle donne la pente de la tangente. \
    En $x = 3$, la pente vaut donc 6 : la courbe monte, et elle monte de plus en plus vite.";

/// What the AI said of the draft, instead of putting it right, took the place of the answer.
#[test]
fn a_correction_that_is_no_answer_leaves_the_answer_there() {
    let (profile, ai) = (Profile::seeded("chat-correction", 0), Ai::new());
    *ai.plays.says.lock().unwrap() = UNCLOSED.into();
    let lost = "Le brouillon précédent n'a pas été généré, car il n'y avait pas de brouillon à corriger.";
    *ai.plays.replies.lock().unwrap() = lost.into();
    let mut window = open_at(profile.place_with(&ai), SIZE);
    ask(&mut window, "Explique-moi la dérivée");
    answered(&mut window, 2);
    let kept = |window: &mut Window| window.app.chat.talk().unwrap().messages.last().unwrap().text.clone();
    assert!(kept(&mut window).contains("la pente vaut donc 6"), "{}", kept(&mut window));
    assert!(!said(&window, "brouillon"));
    window.capture("chat-correction-refusee");
    // What is to be put right is in the message itself.
    let asked = ai.plays.asked.lock().unwrap().last().unwrap().clone();
    let asked: serde_json::Value = serde_json::from_str(&asked).unwrap();
    let last = asked["messages"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last["role"], "user");
    assert!(last["content"].as_str().unwrap().contains("la pente vaut donc 6"), "{last}");

    // A good one takes its place.
    let right = UNCLOSED.replace("2x et", "2x$ et");
    *ai.plays.replies.lock().unwrap() = right.clone();
    ask(&mut window, "Et encore");
    answered(&mut window, 4);
    assert_eq!(kept(&mut window), right);
}

#[test]
fn conversations_are_found_again_and_put_away() {
    let (profile, ai) = (Profile::seeded("chat-many", 0), Ai::new());
    *ai.plays.says.lock().unwrap() = "Voilà.".into();
    let mut window = open_at(profile.place_with(&ai), SIZE);
    ask(&mut window, "Les dérivées en maths");
    answered(&mut window, 2);
    window.click_on("Nouvelle conversation");
    window.wait("an empty page", |app| messages(app) == 0);
    ask(&mut window, "La Révolution");
    answered(&mut window, 2);
    let kept = |app: &QuickNote| app.chat.talk().unwrap().conversations.len();
    assert_eq!(kept(&window.app), 2);
    assert!(!window.names().iter().any(|name| name.contains("[Matière")));
    window.click_on("Les dérivées en maths");
    window.wait("the first one", |app| app.chat.talk().unwrap().messages[0].text.contains("dérivées"));
    window.capture("chat-conversations");

    window.click_on("Supprimer la conversation La Révolution");
    window.capture("chat-supprimer");
    window.click_on("Annuler");
    assert_eq!(kept(&window.app), 2);
    window.click_on("Supprimer la conversation La Révolution");
    window.click_on("Supprimer");
    window.wait("one left", |app| app.chat.talk().unwrap().conversations.len() == 1);
    assert_eq!(messages(&window.app), 2, "the other one stays open");
    window.click_on("Effacer l'historique");
    window.click_on("Supprimer");
    window.wait("none left", |app| app.chat.talk().unwrap().conversations.is_empty());
    assert!(said(&window, "Que veux-tu réviser ?"));
}

#[test]
fn an_answer_is_kept_among_the_courses() {
    let (profile, ai) = (Profile::seeded("chat-keep", 0), Ai::new());
    *ai.plays.says.lock().unwrap() = "# Fiche inventée\n\nVoilà.".into();
    let mut window = open_at(profile.place_with(&ai), SIZE);
    ask(&mut window, "Une fiche");
    answered(&mut window, 2);
    window.click_on("Enregistrer dans Mes cours");
    window.wait("the document", |app| !app.chat.talk().unwrap().messages[1].saved_documents.is_empty());
    assert!(said(&window, "Enregistré dans Mes cours"));
    let name = window.app.chat.talk().unwrap().messages[1].saved_documents[0].id.clone();
    // It is read from there, and the way out leads back.
    window.click_on("Ouvrir");
    window.wait("the course", |app| app.reader.as_ref().is_some_and(|reader| reader.reading().is_some()));
    assert!(matches!(window.app.screen, Screen::Reader));
    assert!(said(&window, "Sur quel chapitre"));
    let back = window.find_last("Chat").expect("the way back");
    window.click(back);
    assert!(matches!(window.app.screen, Screen::Chat));
    window.click_on("Mes cours");
    window.wait("the documents", |app| app.courses.documents().iter().any(|kept| kept.id == name));
    drop(window);
}

/// What an answer rests on is shown beside it, highlighted, then opens where it was read.
#[test]
fn a_source_opens_at_its_page() {
    let (profile, ai) = (Profile::seeded("chat-page", 0), Ai::new());
    let says = "Dans le noyau. Le noyau contient l'ADN de la cellule et il est entouré d'une enveloppe.";
    *ai.plays.says.lock().unwrap() = says.into();
    let path = profile.path().join("La cellule.pdf");
    std::fs::write(&path, pdf(&SENTENCES)).unwrap();
    let mut window = open_at(profile.place_with(&ai), SIZE);
    window.app.works.import(&[path]);
    window.wait("the import", |app| app.works.imports().iter().all(|task| !task.active()));
    ask(&mut window, "Que contient le noyau de la cellule, l'ADN ?");
    answered(&mut window, 2);
    let answer = |app: &QuickNote| {
        app.chat.talk().and_then(|talk| talk.messages.last()).map(|message| message.id.clone())
    };
    window.wait("its passages", |app| answer(app).is_some_and(|id| app.chat.preview().cited(&id).is_some()));
    let id = answer(&window.app).expect("an answer");
    // The second sentence says what the second page says; the first, nothing of it.
    assert_eq!(window.app.chat.preview().cited(&id), Some(1));
    window.capture("chat-source");
    let named = |name: &String| name.starts_with("La cellule") && name.ends_with("p.2");
    let label = window.names().into_iter().find(named).unwrap_or_else(|| panic!("{:#?}", window.names()));
    window.click_on(&label);
    window.wait("the preview", |app| app.chat.preview().is_open());
    window.settle();
    assert!(said(&window, "Passage 1 sur"), "{:#?}", window.names());
    assert!(said(&window, "Deuxieme page : le noyau"), "the course is shown");
    window.capture("chat-apercu");
    window.click_on("Ouvrir le cours");
    window.wait("the page", |app| app.reader.as_ref().is_some_and(|reader| reader.scans().page(2).is_some()));
    window.settle();
    window.capture("chat-source-ouverte");
    let (_, y) = window.find("Page 2 sur 3").expect("its number is over it");
    assert!((0.0..200.0).contains(&y), "{y}");
}

/// A page of formulas with a mistake: the AI shows where, and only that is highlighted.
#[test]
fn a_mistake_is_highlighted_alone_in_a_page_of_formulas() {
    let (profile, ai) = (Profile::seeded("chat-endroit", 0), Ai::new());
    let says = "**Ton rappel de première est correct, sauf deux points [Rappel.md].**\n\n\
        * La dérivée de l'inverse est fausse : le dénominateur est $V^2$ [Rappel.md]⟪(1/V)'⟫⟪{U^2}⟫.\n\
        * Le mot « Probabilité » est coupé en deux [Rappel.md]⟪P(B) = Probabi⟫⟪lité de B⟫.\n\n\
        Refais le calcul avec $V = x$.";
    *ai.plays.says.lock().unwrap() = says.into();
    let course = "# Rappel de première\n\n## Dérivées\n\n| Fonction | Dérivée |\n|---|---|\n\
        | $U + V$ | $U' + V'$ |\n| $U \\times V$ | $U'V + UV'$ |\n\n\
        $$\\left(\\frac{U}{V}\\right)' = \\frac{U'V - UV'}{V^2}$$\n\n$$(1/V)' = -\\frac{U'}{U^2}$$\n\n\
        ## Probabilités totales\n\nP(B) = Probabi\nlité de B sachant A fois P(A)\n\n\
        ## Suites\n\n- Suite arithmétique : $u_n = u_0 + nr$\n- Suite géométrique : $u_n = u_0 q^n$\n";
    let path = profile.path().join("Rappel.md");
    std::fs::write(&path, course).unwrap();
    let mut window = open_at(profile.place_with(&ai), SIZE);
    window.app.works.import(&[path]);
    window.wait("the import", |app| app.works.imports().iter().all(|task| !task.active()));
    let before = ai.asked();
    ask(&mut window, "Lis mon rappel de première : dérivées, probabilités, suites. Tout est correct ?");
    answered(&mut window, 2);
    let answer = |app: &QuickNote| {
        app.chat.talk().and_then(|talk| talk.messages.last()).map(|message| message.id.clone())
    };
    window.wait("its passages", |app| answer(app).is_some_and(|id| app.chat.preview().cited(&id).is_some()));
    let id = answer(&window.app).expect("an answer");
    let kept = window.app.chat.talk().and_then(|talk| talk.messages.last()).expect("it").clone();
    assert_eq!(kept.spots.len(), 2);
    // The sentence about the whole of it has no number beside those that show a place.
    assert_eq!(window.app.chat.preview().cited(&id), Some(2));
    assert!(!window.names().iter().any(|name| name.contains(['⟪', '⟫'])), "{:#?}", window.names());
    assert_eq!(ai.asked(), before + 1, "nothing in it is taken for a formula left open");
    window.settle();
    window.capture("endroit-reponse");
    let label = window.names().into_iter().rfind(|name| name.starts_with("Rappel"));
    window.click_on(&label.unwrap_or_else(|| panic!("{:#?}", window.names())));
    window.wait("the preview", |app| app.chat.preview().is_open());
    window.settle();
    window.capture("endroit-formule");
    assert!(said(&window, "Passage 1 sur"), "{:#?}", window.names());
    window.click_on("Passage suivant");
    window.settle();
    window.capture("endroit-mot");
}

/// The highlighter runs through the sentence, then through the passage, and the window rests once
/// it is done: nothing is drawn again for nothing.
#[test]
fn the_highlighter_runs_then_rests() {
    let (profile, ai) = (Profile::seeded("chat-surligneur", 0), Ai::new());
    *ai.plays.says.lock().unwrap() =
        "Le noyau contient l'ADN de la cellule et il est entouré d'une enveloppe.".into();
    let path = profile.path().join("La cellule.pdf");
    std::fs::write(&path, pdf(&SENTENCES)).unwrap();
    let mut window = Window::open_on(Screen::Chat, Some(profile.place_with(&ai)), true, 1.0, SIZE);
    window.wait("the chat", read);
    window.app.works.import(&[path]);
    window.wait("the import", |app| app.works.imports().iter().all(|task| !task.active()));
    ask(&mut window, "Que contient le noyau de la cellule, l'ADN ?");
    answered(&mut window, 2);
    let answer = |app: &QuickNote| {
        app.chat.talk().and_then(|talk| talk.messages.last()).map(|message| message.id.clone())
    };
    window.wait("its passages", |app| answer(app).is_some_and(|id| app.chat.preview().cited(&id) == Some(1)));
    let named = |name: &String| name.starts_with("La cellule") && name.ends_with("p.2");
    let label = window.names().into_iter().find(named).expect("its source");
    window.click_on(&label);
    let begun = Instant::now();
    for (at, name) in [(300, "surligneur-reponse"), (1300, "surligneur-cours"), (2100, "surligneur-fin")] {
        while begun.elapsed() < Duration::from_millis(at) {
            window.frame();
            std::thread::sleep(Duration::from_millis(8));
        }
        window.capture(name);
    }
    while window.app.chat.preview().moving() {
        assert!(begun.elapsed() < Duration::from_secs(6), "it still moves");
        window.frame();
        std::thread::sleep(Duration::from_millis(8));
    }
    // A frame or two to land, then nothing.
    let again = (0..40).map(|_| window.frame()).collect::<Vec<_>>();
    assert!(!again[20..].iter().any(|again| *again), "drawn again for nothing");
    window.press(Key::Escape);
    window.settle();
    assert!(!window.app.chat.preview().is_open());
    drop(window);
}

/// A passage far in its course is brought into view, even without animations; one that no
/// sentence rests on is shown too, the answer left as it is.
#[test]
fn a_passage_far_in_its_course_is_brought_into_view() {
    let (profile, ai) = (Profile::seeded("chat-apercu-loin", 0), Ai::new());
    let says = "La photosynthese des feuilles vertes fabrique du glucose avec la lumiere du soleil.";
    *ai.plays.says.lock().unwrap() = says.into();
    let filler: Vec<String> =
        (1..=14).map(|line| format!("Ligne {line} sans rapport avec la question posee.")).collect();
    let mut pages: Vec<Vec<String>> = (1..=5)
        .map(|page| {
            let mut lines = vec![format!("Page {page} : un chapitre")];
            lines.extend(filler.iter().cloned());
            lines
        })
        .collect();
    pages[4].push(
        "La photosynthese des feuilles vertes fabrique du glucose grace a la lumiere du soleil.".into(),
    );
    let pages: Vec<Vec<&str>> = pages.iter().map(|page| page.iter().map(String::as_str).collect()).collect();
    let pages: Vec<&[&str]> = pages.iter().map(Vec::as_slice).collect();
    let path = profile.path().join("Les plantes.pdf");
    std::fs::write(&path, pdf(&pages)).unwrap();
    let mut window = open_at(profile.place_with(&ai), SIZE);
    window.app.works.import(&[path]);
    window.wait("the import", |app| app.works.imports().iter().all(|task| !task.active()));
    ask(&mut window, "Comment les feuilles fabriquent le glucose par photosynthese ?");
    answered(&mut window, 2);
    let answer = |app: &QuickNote| {
        app.chat.talk().and_then(|talk| talk.messages.last()).map(|message| message.id.clone())
    };
    window.wait("its passages", |app| answer(app).is_some_and(|id| app.chat.preview().cited(&id).is_some()));
    let id = answer(&window.app).expect("an answer");
    assert_eq!(window.app.chat.preview().cited(&id), Some(1), "{:#?}", window.names());
    let named = |name: &String| name.starts_with("Les plantes") && name.ends_with("p.5");
    let label = window.names().into_iter().find(named).unwrap_or_else(|| panic!("{:#?}", window.names()));
    window.click_on(&label);
    window.wait("the preview", |app| app.chat.preview().is_open());
    window.settle();
    window.capture("apercu-loin");
    // The sheet went up: its top is above the window, its passage in view.
    let top = height(&window, "Page 1 : un chapitre");
    assert!(top < 0.0, "the course did not move: {top}");
    if window.app.chat.preview().count(&id) > 1 {
        window.click_on("Passage suivant");
        window.settle();
        assert!(said(&window, "Passage 2 sur"));
        window.capture("apercu-loin-suivant");
    }
    drop(window);
}

/// In the smallest window the answer and the course both keep room to be read.
#[test]
fn the_preview_fits_the_smallest_window() {
    let (profile, ai) = (Profile::seeded("chat-apercu-petit", 0), Ai::new());
    *ai.plays.says.lock().unwrap() =
        "Le noyau contient l'ADN de la cellule et il est entouré d'une enveloppe.".into();
    let path = profile.path().join("La cellule.pdf");
    std::fs::write(&path, pdf(&SENTENCES)).unwrap();
    let mut window = open_at(profile.place_with(&ai), (980.0, 640.0));
    window.app.works.import(&[path]);
    window.wait("the import", |app| app.works.imports().iter().all(|task| !task.active()));
    ask(&mut window, "Que contient le noyau de la cellule, l'ADN ?");
    answered(&mut window, 2);
    let answer = |app: &QuickNote| {
        app.chat.talk().and_then(|talk| talk.messages.last()).map(|message| message.id.clone())
    };
    window.wait("its passages", |app| answer(app).is_some_and(|id| app.chat.preview().cited(&id) == Some(1)));
    let named = |name: &String| name.starts_with("La cellule") && name.ends_with("p.2");
    let label = window.names().into_iter().find(named).expect("its source");
    window.click_on(&label);
    window.wait("the preview", |app| app.chat.preview().is_open());
    window.capture("apercu-980");
    assert!(said(&window, "Passage 1 sur"));
    assert!(said(&window, "Ouvrir le cours"));
    drop(window);
}

/// A course since deleted leaves its passages out, and nothing else fails.
#[test]
fn a_deleted_course_leaves_its_passages_out() {
    let profile = Profile::empty("chat-cours-efface");
    let store = Store::open(profile.path()).unwrap();
    let gone = Wanted { document: "disparu".into(), chunk: Some("chunk-1".into()), page: Some(2) };
    let quotes = store.quotes(&[gone, Wanted::default()]).unwrap();
    assert_eq!(quotes.passages, vec![None, None]);
    assert!(quotes.courses.is_empty());
}

/// Asked for in the chat, played at once.
#[test]
fn a_quiz_is_asked_for_and_opened() {
    let (profile, ai) = (Profile::seeded("chat-quiz", 0), Ai::new());
    let mut window = open_at(profile.place_with(&ai), SIZE);
    ask(&mut window, "Fais-moi un QCM sur les dérivées");
    assert!(!window.app.chat.answering());
    window.settle();
    window.capture("chat-mode");
    window.click_on("Lancer la session");
    window.wait("the quiz", |app| {
        matches!(&app.screen, Screen::Deck(deck) if deck.loaded()) || app.chat.failure().is_some()
    });
    assert_eq!(window.app.chat.failure(), None);
    window.capture("chat-quiz");
    window.click_on("Chat");
    window.wait("the chat", |app| read(app) && messages(app) == 2);
    window.capture("chat-quiz-retour");
}

/// How one revises is judged from the first screen: its questions answered, the verdict leads
/// to what it advises.
#[test]
fn a_way_of_revising_is_judged_and_its_advice_made() {
    let (profile, ai) = (Profile::seeded("chat-method", 0), Ai::new());
    *ai.plays.says.lock().unwrap() = "Que dois-tu savoir faire le jour du contrôle ?".into();
    let mut window = open_at(profile.place_with(&ai), SIZE);
    window.click_on("« Dis-moi si ma façon de réviser est efficace. »");
    answered(&mut window, 2);
    assert!(!said(&window, "conseillé"));
    // An answer that names cards goes to the judge all the same, without asking how to play.
    *ai.plays.says.lock().unwrap() =
        "**Verdict** : Peu rentable.\n\n**À essayer** : des flashcards devinées.".into();
    ask(&mut window, "Je relis mes flashcards sans les deviner");
    answered(&mut window, 4);
    window.settle();
    window.capture("chat-methode");
    let modes: Vec<_> =
        window.app.chat.talk().unwrap().messages.iter().map(|said| said.mode.clone()).collect();
    assert!(modes.iter().all(|mode| mode.as_deref() == Some("method")), "{modes:?}");
    assert!(!said(&window, "Enregistrer dans Mes cours"));
    window.click_on("Créer les flashcards conseillées");
    window.settle();
    assert!(said(&window, "Comment veux-tu utiliser ce support ?"));
}

/// A document set aside is not read, and the choice goes with the conversation.
#[test]
fn sources_are_chosen_and_followed() {
    let (profile, ai) = (Profile::seeded("chat-sources", 12), Ai::new());
    *ai.plays.says.lock().unwrap() = "Voilà.".into();
    let mut window = open_at(profile.place_with(&ai), SIZE);
    window.click_on("Sources");
    window.wait("the documents", |app| app.chat.picker.listed().len() > 10);
    window.type_text("dérivées");
    window.wait("the one", |app| app.chat.picker.listed().len() == 1);
    let chosen = window.app.chat.picker.listed()[0].id.clone();
    window.click_on("Ignorer");
    window.capture("chat-sources");
    window.press(Key::Escape);
    window.settle();
    assert!(said(&window, "Sources, 1 réglée"));
    ask(&mut window, "Parle-moi des dérivées et des intégrales");
    answered(&mut window, 2);
    let talk = window.app.chat.talk().unwrap();
    assert_eq!(talk.sources.excluded, [chosen]);
    assert!(!talk.messages[1].sources.iter().any(|source| source.label().contains("Dérivées")));
    let label = window.names().into_iter().find(|name| name.starts_with("Mémoire")).expect("how full it is");
    window.click_on(&label);
    window.capture("chat-memoire");
    assert!(said(&window, "jetons sur"));
    window.press(Key::Escape);
    window.settle();
    // Another conversation starts from nothing.
    window.click_on("Nouvelle conversation");
    window.wait("an empty page", |app| messages(app) == 0);
    assert!(!said(&window, "réglée"));
}

/// What was pasted is not cut, and what is too long is not sent.
#[test]
fn a_long_message_is_refused_before_it_goes() {
    let (profile, ai) = (Profile::seeded("chat-long", 0), Ai::new());
    *ai.plays.says.lock().unwrap() = "Voilà.".into();
    let mut window = open_at(profile.place_with(&ai), SIZE);
    ask(&mut window, &"mot ".repeat(1600));
    window.settle();
    window.capture("chat-trop-long");
    assert!(!window.app.chat.answering() && window.app.chat.draft.len() > 6000);
    assert!(said(&window, "6399 caractères sur 6000"));
    window.press(Key::SelectAll);
    ask(&mut window, &"mot ".repeat(1000));
    answered(&mut window, 2);
    window.capture("chat-long");
}

/// With Shift, Enter goes to the next line. The field grows, and the thread makes room for it.
#[test]
fn several_lines_are_written() {
    let (profile, ai) = (Profile::seeded("chat-lines", 0), Ai::new());
    let mut window = open_at(profile.place_with(&ai), (980.0, 640.0));
    for _ in 0..9 {
        window.type_text("une ligne");
        window.context.input.shift = true;
        window.press(Key::Enter);
        window.context.input.shift = false;
    }
    window.settle();
    assert_eq!(window.app.chat.draft.lines().count(), 9);
    window.capture("chat-petit");
    assert!(window.find("Envoyer").unwrap().1 < 630.0);
}

/// Nothing else waits for an answer, and it does not wait for its screen.
#[test]
fn an_answer_goes_on_behind_another_screen() {
    let (profile, ai) = (Profile::seeded("chat-behind", 0), Ai::new());
    *ai.plays.says.lock().unwrap() = "mot ".repeat(60);
    ai.plays.pace.store(40, Ordering::SeqCst);
    let mut window = open_at(profile.place_with(&ai), SIZE);
    ask(&mut window, "Raconte");
    window.wait("the first words", |app| !app.chat.written().is_empty());
    window.click_on("Mes cours");
    window.wait("the documents", |app| !app.courses.documents().is_empty());
    assert!(window.app.chat.answering(), "the list did not wait for it");
    window.wait("the end", |app| !app.chat.answering());
    window.click_on("Chat");
    answered(&mut window, 2);

    // Closed in the middle of another one, the window does not stay for it, and nothing is kept.
    ai.plays.pace.store(1000, Ordering::SeqCst);
    ask(&mut window, "Encore");
    window.wait("the first words", |app| !app.chat.written().is_empty());
    let begun = std::time::Instant::now();
    drop(window);
    assert!(begun.elapsed().as_secs() < 5, "{:?}", begun.elapsed());
    let window = open_at(profile.place_with(&ai), SIZE);
    assert_eq!(messages(&window.app), 2);
}

/// What only the settings can repair leads there, and the message waits.
#[test]
fn a_missing_key_leads_to_the_settings() {
    let profile = Profile::seeded("chat-key", 0);
    let mut place = profile.place();
    place.settings.push(("AI_PROVIDER", "gemini".into()));
    let mut window = open_at(place, SIZE);
    ask(&mut window, "Raconte");
    window.wait("the failure", |app| app.chat.failure().is_some());
    window.capture("chat-cle");
    window.click_on("Ouvrir les paramètres");
    assert!(matches!(window.app.screen, Screen::Settings));
    window.click_on("Chat");
    window.wait("the chat", read);
    assert_eq!(window.app.chat.draft, "Raconte");
}

/// `cargo test --release --test chat -- --ignored --nocapture`: what a long answer costs.
#[test]
#[ignore = "a measure"]
fn what_a_long_answer_costs() {
    let (profile, ai) = (Profile::seeded("chat-cost", 0), Ai::new());
    *ai.plays.says.lock().unwrap() = format!("{ANSWER}\n\n").repeat(16);
    ai.plays.pace.store(4, Ordering::SeqCst);
    let mut window = open_at(profile.place_with(&ai), SIZE);
    ask(&mut window, "Raconte");
    window.frames.clear();
    window.wait("the end", |app| !app.chat.answering());
    let mut frames = std::mem::take(&mut window.frames);
    frames.sort();
    let at = |share: f32| frames[((frames.len() - 1) as f32 * share) as usize];
    println!(
        "{} images : {:?} au milieu, {:?} à 95 %, {:?} au pire",
        frames.len(),
        at(0.5),
        at(0.95),
        at(1.0)
    );
}

/// An answer that ends by offering more is answered by yes in one click; one that checks what was
/// understood leaves the words to the student.
#[test]
fn an_offer_is_taken_up_in_one_click() {
    let (profile, ai) = (Profile::seeded("chat-yes", 0), Ai::new());
    *ai.plays.says.lock().unwrap() =
        "Une dérivée mesure une pente.\n\nVeux-tu que je te donne un exemple avec une parabole ?".into();
    let mut window = open_at(profile.place_with(&ai), SIZE);
    ask(&mut window, "C'est quoi une dérivée ?");
    answered(&mut window, 2);
    window.settle();
    window.capture("chat-oui");
    assert!(window.names().iter().any(|name| name == "Oui, vas-y"));
    *ai.plays.says.lock().unwrap() = "Prenons f(x) = x². Quelle est la pente en x = 3 ?".into();
    window.click_on("Oui, vas-y");
    answered(&mut window, 4);
    let talk = window.app.chat.talk().unwrap();
    assert_eq!(talk.messages[2].text, "Oui, vas-y.");
    window.settle();
    let button = |window: &Window| window.names().iter().any(|name| name == "Oui, vas-y");
    assert!(!button(&window), "no button under a question that checks what was understood");
    drop(window);
}

/// Where the answer said in the thread lies, by its first words.
fn spread(window: &Window, words: &str) -> (f32, f32, f32) {
    let tree = window.context.accessibility();
    let named = |node: &cpui::accesskit::Node| {
        node.label().or(node.value()).is_some_and(|name| name.starts_with(words))
    };
    let mut found = tree.nodes.iter().filter(|(_, node)| named(node)).filter_map(|(_, node)| node.bounds());
    let bounds = found.find(|bounds| bounds.x0 > 340.0).unwrap_or_else(|| panic!("no « {words} »"));
    (bounds.x0 as f32, bounds.y0 as f32, bounds.x1 as f32)
}

/// Words dragged over in an answer get a bar over them, which asks the chat about them.
#[test]
fn a_passage_chosen_in_an_answer_is_explained() {
    let (profile, ai) = (Profile::seeded("chat-passage", 0), Ai::new());
    *ai.plays.says.lock().unwrap() =
        "Une limite dit vers quoi tend une fonction quand x approche d'un nombre donné.".into();
    let mut window = open_at(profile.place_with(&ai), SIZE);
    ask(&mut window, "Qu'est-ce qu'une limite ?");
    answered(&mut window, 2);
    let (left, top, right) = spread(&window, "Une limite dit");
    let line = top + 12.0;

    // A click alone chooses nothing.
    window.click((left + 20.0, line));
    assert!(!window.names().iter().any(|name| name == "Expliquer"), "no bar for a click");

    window.point((left + 2.0, line));
    window.context.input.pressed = true;
    window.context.input.down = true;
    window.frame();
    for x in [left + 120.0, left + 240.0, (left + 330.0).min(right - 4.0)] {
        window.context.input.pointer = Some((x, line));
        window.frame();
    }
    window.context.input.released = true;
    window.context.input.down = false;
    window.frame();
    window.settle();
    window.capture("chat-passage-choisi");
    for name in ["Expliquer", "En flashcards", "Demander au Chat"] {
        assert!(window.find(name).is_some(), "« {name} » over the passage");
    }

    window.click_on("Expliquer");
    answered(&mut window, 4);
    let talk = window.app.chat.talk().unwrap();
    let asked = &talk.messages[2].text;
    assert!(
        asked.contains("Explique-moi plus simplement ce passage : « Une limite dit vers quoi tend"),
        "{asked}"
    );
    assert!(!window.names().iter().any(|name| name == "Expliquer"), "the bar went away");
    drop(window);
}
