//! Documents read, brought in and written.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{Ai, Profile, SENTENCES, SIZE, Window, pdf};
use cpui::{Key, Shortcut};
use quicknote_native::api::Ask;
use quicknote_native::app::{QuickNote, Screen};
use quicknote_native::reader::Reader;
use quicknote_native::reading::Work;

fn seeded(name: &str) -> Profile {
    let profile = Profile::seeded(name, 0);
    profile.sheet_and_photo();
    profile
}

fn open_at(profile: &Profile, size: (f32, f32)) -> Window {
    let mut window = Window::open(Some(profile.place()), false, 1.0, size);
    window.wait("the documents", |app| !app.courses.documents().is_empty());
    window
}

fn reader(app: &mut QuickNote) -> &mut Reader {
    assert!(matches!(app.screen, Screen::Reader));
    app.reader.as_mut().expect("a document is open")
}

fn read(window: &mut Window, name: &str) {
    window.click_on(name);
    window.wait("the document", |app| reader(app).reading().is_some());
}

fn says(window: &Window, words: &str) -> bool {
    window.names().iter().any(|name| name.contains(words))
}

fn press_with(window: &mut Window, shortcut: Shortcut) {
    window.context.input.shortcuts.push(shortcut);
    window.frame();
}

/// Saves a copy of the document under that name.
fn save_as(window: &mut Window, profile: &Profile, name: &str) -> PathBuf {
    save_with(window, profile, "Enregistrer", name)
}

fn save_with(window: &mut Window, profile: &Profile, button: &str, name: &str) -> PathBuf {
    let to = profile.path().join(name);
    window.click_on(button);
    let id = window.dialog.take().expect("the system asks where");
    window.context.input.file_dialog = Some((id, vec![to.clone()]));
    window.frame();
    let begun = Instant::now();
    while !says(window, "est enregistré") {
        assert!(begun.elapsed() < Duration::from_secs(20), "{:#?}", window.names());
        window.settle();
    }
    to
}

#[test]
fn a_sheet_is_read_with_its_sources() {
    let profile = seeded("sheet");
    let mut window = open_at(&profile, SIZE);
    read(&mut window, "La photosynthèse");
    assert!(says(&window, "transforme la lumière en matière"));
    window.capture("cours-1-texte");

    window.click_on("Sources, 2");
    window.capture("cours-2-sources");
    assert!(says(&window, "Wikipédia"));
    // One of them is a course of the student: it opens, and the way back leads here.
    window.click_on("Les feuilles, page 1");
    window.wait("the source", |app| {
        reader(app).reading().is_some_and(|r| r.document.name.contains("feuilles"))
    });
    window.click_on("Cours précédent");
    window.wait("the sheet", |app| reader(app).reading().is_some_and(|r| r.document.name.contains("photo")));
    window.click_on("S'entraîner");
    window.capture("cours-3-entrainement");
    window.click_on("Outils");
    window.capture("cours-4-outils");
    let copy = save_as(&mut window, &profile, "Copie");
    assert!(std::fs::read_to_string(copy.with_extension("md")).unwrap().contains("**photosynthèse**"));
    window.click_on("Mes cours");
    assert!(matches!(window.app.screen, Screen::Courses));
}

/// Questions made from a course are waited for on a page of their own, which opens them once
/// they are written. A failure is said there and tried again from there; left meanwhile, the
/// work goes on and the page can be found again.
#[test]
fn a_quiz_is_waited_for_on_its_own_page() {
    let (profile, ai) = (seeded("making"), Ai::new());
    let set = |slow: u64, fails: bool| {
        ai.plays.slow.store(slow, std::sync::atomic::Ordering::SeqCst);
        ai.plays.fails.store(fails, std::sync::atomic::Ordering::SeqCst);
    };
    let until = |window: &mut Window, done: &dyn Fn(&Window) -> bool| {
        let begun = Instant::now();
        while !done(window) {
            assert!(begun.elapsed() < Duration::from_secs(40), "{:#?}", window.names());
            window.settle();
        }
    };
    *ai.plays.about.lock().unwrap() = "la photosynthèse".into();
    let mut window = Window::open(Some(profile.place_with(&ai)), false, 1.0, SIZE);
    window.wait("the documents", |app| !app.courses.documents().is_empty());
    read(&mut window, "La photosynthèse");
    window.click_on("S'entraîner");
    set(0, true);
    window.click_on("Créer");
    until(&mut window, &|window| says(window, "Le QCM n'a pas pu être écrit"));
    window.capture("qcm-echec");

    set(2500, false);
    window.click_on("Réessayer");
    assert!(says(&window, "Ton QCM s'écrit") && says(&window, "À partir de « La photosynthèse »"));
    window.capture("qcm-attente");
    window.click_on("Revenir au cours");
    assert!(!says(&window, "Ton QCM s'écrit"));
    window.click_on("Suivre");
    assert!(says(&window, "Ton QCM s'écrit"));
    until(&mut window, &|window| matches!(window.app.screen, Screen::Deck(_)));
}

#[test]
fn a_photo_is_shown_upright_and_its_text_beside() {
    let profile = seeded("photo");
    let mut window = open_at(&profile, SIZE);
    read(&mut window, "Photo du cahier");
    window.wait("the page", |app| reader(app).scans().page(1).is_some());
    let picture = reader(&mut window.app).scans().page(1).unwrap().as_ref().unwrap().clone();
    // Lying on its side in the file, 900 by 1200 once upright.
    let (w, h) = picture.size();
    assert!((h as f32 / w as f32 - 4.0 / 3.0).abs() < 0.01, "{w} by {h}");
    // The title is at the top: its ink is there, and nothing at the bottom.
    let ink = |from: f32, to: f32| {
        let rows = (h as f32 * from) as u32..(h as f32 * to) as u32;
        let dots = rows.flat_map(|y| (0..w).map(move |x| (y * w + x) as usize * 4));
        dots.filter(|at| picture.rgba()[at + 2] < 120 && picture.rgba()[*at] < 90).count()
    };
    assert!(ink(0.03, 0.10) > 200 && ink(0.7, 1.0) == 0, "{} {}", ink(0.03, 0.10), ink(0.7, 1.0));
    window.capture("cours-5-photo");
    window.click_on("Texte");
    window.capture("cours-6-texte-lu");
    assert!(says(&window, "Les plantes captent"), "{:#?}", window.names());
    window.click_on("Outils");
    let copy = save_as(&mut window, &profile, "Copie.jpg");
    let original = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/photo.jpg")).unwrap();
    assert_eq!(std::fs::read(copy).unwrap(), original);
}

/// What an AI writes down of a page: Markdown, shown as such and no longer sign by sign.
#[test]
fn a_page_written_down_by_the_ai_is_set() {
    const PAGE: &str = "[manuscrit] Cahier de maths\nPremière Rappels\n\n# Chapitre 1 : Second degré\n\n## Formes :\n\
        - Factorisée : $f(x) = a(x - x_1)(x - x_2)$\n- Développée : $f(x) = ax^2 + bx + c$\n\
        - Canonique : $f(x) = a(x - \\alpha)^2 + \\beta$ où $\\alpha = \\frac{-b}{2a}$ et $\\beta = f(\\alpha)$\n\n\
        Sommet de la parabole $(\\alpha ; \\beta)$\n\n## Discriminant : $\\Delta = b^2 - 4ac$\n\n\
        Si $\\Delta$ est :\n- $< 0$ ; il n'y a pas de solutions réels\n\
        - $= 0$ ; $x$ n'a qu'une valeur $x_0 = \\frac{-b}{2a}$\n\
        - $> 0$ ; il y a 2 solutions réels distinctes $x = \\frac{-b \\pm \\sqrt{\\Delta}}{2a}$\n\n\
        ## Le produit et la somme ($P$ et $S$) :\n\
        $P = \\frac{c}{a}$ et $S = \\frac{-b}{a}$ d'où $f(x) = x^2 - Sx + P$";
    let profile = seeded("page-set");
    let page = "UPDATE documents SET extracted_text = ?1, payload_json = json_set(payload_json,
        '$.extractedText', ?1, '$.pages[0].text', ?1) WHERE id = 'photo'";
    assert_eq!(profile.database().execute(page, [PAGE]).unwrap(), 1);
    let mut window = open_at(&profile, SIZE);
    read(&mut window, "Photo du cahier");
    window.click_on("Texte");
    window.capture("cours-20-page-mise-en-forme");
    assert!(says(&window, "Chapitre 1 : Second degré") && says(&window, "Première Rappels"));
    for mark in ["# Chapitre", "- Factorisée", "$f(x)"] {
        assert!(!says(&window, mark), "« {mark} » is still there: {:#?}", window.names());
    }
    // Its words are chosen as before, and what is corrected is still what was written down.
    drag(&mut window, "Cahier de maths", 180.0);
    assert!(window.find("Expliquer").is_some(), "{:#?}", window.names());
    window.press(Key::Escape);
    window.click_on("Corriger le texte");
    window.settle();
    window.capture("cours-21-page-corriger");
    assert_eq!(reader(&mut window.app).written(), Some(PAGE));
}

#[test]
fn a_photo_is_read_by_the_ai() {
    let profile = seeded("vision");
    let mut window = open_at(&profile, SIZE);
    read(&mut window, "Photo du cahier");
    window.click_on("Outils");
    window.capture("cours-14-outils-photo");
    window.click_on("Analyser");
    let begun = Instant::now();
    while !says(&window, "Il faut une clé Gemini") {
        assert!(begun.elapsed() < Duration::from_secs(20), "{:#?}", window.names());
        window.settle();
    }
    window.capture("cours-15-sans-cle");
    drop(window);

    // With a key, and Gemini played by the test.
    common::Gemini::key(&profile);
    let gemini = common::Gemini::answering(|body, _| {
        let parts = body["contents"][0]["parts"].as_array().cloned().unwrap_or_default();
        let pages = parts
            .iter()
            .any(|part| part["text"].as_str().is_some_and(|text| text.contains("=== PAGE n ===")));
        let mime = parts.iter().find_map(|part| part["inlineData"]["mimeType"].as_str());
        let text = match mime {
            _ if pages => {
                "=== PAGE 2 ===\nLe dessin montre le noyau et ses pores, avec une longue légende.".into()
            }
            Some(mime) => format!("Le schéma montre une feuille éclairée ({mime})."),
            None => "Rien à lire.".into(),
        };
        common::Gemini::said(&text)
    });
    let mut place = profile.place();
    place.settings.push(("QUICKNOTE_GEMINI_ADDRESS", gemini.address.clone()));
    let mut window = Window::open(Some(place), false, 1.0, SIZE);
    window.wait("the documents", |app| !app.courses.documents().is_empty());
    read(&mut window, "Photo du cahier");
    window.click_on("Outils");
    window.click_on("Analyser");
    window.wait("the new text", |app| {
        reader(app).reading().is_some_and(|reading| reading.extracted_text.contains("feuille éclairée"))
    });
    assert_eq!(reader(&mut window.app).reading().unwrap().sheets.len(), 1);
    window.click_on("Texte");
    assert!(says(&window, "Le schéma montre"), "{:#?}", window.names());
    window.capture("cours-16-relue");

    // A course of three pages keeps them all, and each one its own reading.
    let path = profile.path().join("La cellule.pdf");
    std::fs::write(&path, pdf(&SENTENCES)).unwrap();
    window.click_on("Mes cours");
    window.settle();
    window.click_on("Importer");
    let id = window.dialog.take().expect("the system asks for files");
    window.context.input.file_dialog = Some((id, vec![path]));
    window.frame();
    window.wait("the file", |app| {
        app.courses.documents().iter().any(|d| d.name == "La cellule.pdf")
            && app.works.imports().iter().all(|task| !task.active())
    });
    window.click_on("Ouvrir");
    window.wait("the course", |app| reader(app).reading().is_some_and(|r| r.sheets.len() == 3));
    window.click_on("Outils");
    window.click_on("Analyser");
    window.wait("its new text", |app| {
        reader(app).reading().is_some_and(|reading| reading.extracted_text.contains("ses pores"))
    });
    let sheets = &reader(&mut window.app).reading().unwrap().sheets;
    let has = |at: usize, words: &str| sheets[at].page.text.contains(words);
    assert_eq!(sheets.len(), 3);
    assert!(has(1, "ses pores") && !has(0, "ses pores") && !has(2, "ses pores"));
    window.click_on("Texte");
    assert!(says(&window, "Page 3 sur 3"), "{:#?}", window.names());
    window.capture("cours-16-trois-pages");
}

/// Nothing answers where Ollama should be, as on most computers.
#[test]
fn without_ollama_the_search_says_what_it_still_does() {
    let profile = seeded("no-ollama");
    let mut window = open_at(&profile, SIZE);
    read(&mut window, "La photosynthèse");
    let id = reader(&mut window.app).document().id.clone();
    window.click_on("Outils");
    for button in ["Actualiser", "Réessayer"] {
        window.click_on(button);
        let work = Work::Reindex(id.clone());
        window.wait("the search", |app| app.works.find(&work).is_some_and(|task| !task.active()));
        window.settle();
        assert!(says(&window, "Ollama ne répond pas"), "{:#?}", window.names());
        assert!(!says(&window, "La recherche est à jour") && !says(&window, "Terminé"));
    }
    window.capture("cours-22-recherche-sans-ollama");
    window.click_on("Mes cours");
    window.wait("its line", |app| {
        let known = app.courses.documents().iter().find(|document| document.id == id);
        known.is_some_and(|document| document.rag_status.as_deref() == Some("words"))
    });
    window.settle();
    assert!(!says(&window, "Recherche à relancer"), "{:#?}", window.names());
    window.capture("cours-23-liste-sans-ollama");

    // Opened another day, nothing is asked any more, and the same is said.
    drop(window);
    let mut window = open_at(&profile, SIZE);
    read(&mut window, "La photosynthèse");
    window.click_on("Outils");
    assert!(says(&window, "Ollama ne répond pas") && says(&window, "Actualiser"));
}

#[test]
fn a_course_on_paper_can_be_read_again() {
    let profile = seeded("paper");
    let mut window = open_at(&profile, SIZE);
    read(&mut window, "La photosynthèse");
    window.click_on("Outils");
    window.capture("cours-17-outils-fiche");
    let paper = save_with(&mut window, &profile, "Créer le PDF", "Fiche d'été");
    // The format is added, and the file is a true one: brought in, its words are found.
    assert!(!paper.exists());
    let paper = paper.with_extension("pdf");
    if let Ok(folder) = std::env::var("CAPTURES") {
        std::fs::copy(&paper, Path::new(&folder).join("fiche.pdf")).unwrap();
    }
    window.click_on("Mes cours");
    window.context.input.dropped = vec![paper];
    window.frame();
    let name = "Fiche d'été.pdf";
    window.wait("the file", |app| {
        app.courses.documents().iter().any(|d| d.name == name)
            && app.works.imports().iter().all(|task| !task.active())
    });
    window.click_on("Ouvrir");
    window.wait("the document", |app| reader(app).reading().is_some());
    let text = reader(&mut window.app).reading().unwrap().extracted_text.clone();
    for words in
        ["transforme la lumière en matière", "dans les chloroplastes", "Dioxyde de carbone, Dioxygène"]
    {
        assert!(text.contains(words), "« {words} » in {text}");
    }
}

#[test]
fn a_course_is_written_then_brought_back() {
    let profile = seeded("write");
    let mut window = open_at(&profile, SIZE);
    read(&mut window, "Les feuilles");
    window.click_on("Modifier");
    window.settle();
    assert_eq!(reader(&mut window.app).written().map(str::trim), Some("# Les feuilles"));
    window.press(Key::SelectAll);
    window.type_text("# Les feuilles\n\nElles portent des **stomates**.");
    assert!(reader(&mut window.app).busy());
    window.settle();
    window.capture("cours-7-ecriture");

    // Nothing is lost in silence: the window asks first.
    window.click_on("Chat");
    assert!(says(&window, "Abandonner les modifications"));
    window.capture("cours-8-abandon");
    window.click_on("Continuer d'écrire");
    assert!(reader(&mut window.app).busy());

    press_with(&mut window, Shortcut::command('s'));
    window.wait("the new text", |app| {
        reader(app).written().is_none() && reader(app).reading().unwrap().extracted_text.contains("stomates")
    });
    assert_eq!(reader(&mut window.app).reading().unwrap().content_version, 2);
    window.click_on("Versions, 2");
    window.wait("the versions", |_| true);
    let begun = Instant::now();
    while !says(&window, "Version 1") && begun.elapsed() < Duration::from_secs(10) {
        window.settle();
    }
    window.capture("cours-9-versions");
    window.click_on("Restaurer");
    window.capture("cours-10-restaurer");
    // The button of the dialog comes after the one of the line.
    let at = window.find_last("Restaurer").unwrap();
    window.click(at);
    window.wait("the former text", |app| {
        let reading = reader(app).reading().unwrap();
        reading.content_version == 3 && !reading.extracted_text.contains("stomates")
    });
}

#[test]
fn leaving_for_good_gives_up_the_text() {
    let profile = seeded("leave");
    let mut window = open_at(&profile, (980.0, 640.0));
    read(&mut window, "Les feuilles");
    window.capture("cours-11-petit");
    window.click_on("Modifier");
    window.type_text("Perdu. ");
    window.settle();
    window.capture("cours-12-petit-ecriture");
    // Staying, then giving it up later, does not lead there.
    window.click_on("Chat");
    window.click_on("Continuer d'écrire");
    window.click_on("Annuler");
    window.click_on("Abandonner");
    assert!(matches!(window.app.screen, Screen::Reader));
    window.click_on("Modifier");
    window.type_text("Perdu. ");
    window.click_on("Chat");
    window.click_on("Abandonner");
    assert!(matches!(window.app.screen, Screen::Chat));
}

#[test]
fn a_text_changed_elsewhere_is_not_written_over() {
    let profile = seeded("conflict");
    let mut window = open_at(&profile, SIZE);
    read(&mut window, "Les feuilles");
    window.click_on("Modifier");
    window.type_text("Ici. ");
    let id = reader(&mut window.app).document().id.clone();
    // Another window changes it meanwhile.
    window.app.ask(Ask::SaveText { document: id, text: "# Ailleurs".into(), version: 1 });
    window.wait("the other text", |app| reader(app).reading().unwrap().content_version == 2);
    press_with(&mut window, Shortcut::command('s'));
    let begun = Instant::now();
    while !says(&window, "a changé entre-temps") {
        assert!(begun.elapsed() < Duration::from_secs(20), "{:#?}", window.names());
        window.settle();
    }
    assert!(reader(&mut window.app).written().unwrap().contains("Ici."), "what was written is still there");
    window.capture("cours-13-conflit");
}

#[test]
fn files_are_brought_in_one_after_another() {
    let profile = seeded("import");
    let mut window = open_at(&profile, SIZE);
    let file = |name: &str, bytes: &[u8]| {
        let path = profile.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let files = vec![
        file("Été à l'école n°1.txt", "Les étés, œuvre d'un élève.\n\nFin.".as_bytes()),
        file("La cellule.pdf", &pdf(&SENTENCES)),
        file("programme.exe", b"MZ"),
    ];
    window.click_on("Importer");
    let id = window.dialog.take().expect("the system asks for files");
    window.context.input.file_dialog = Some((id, files));
    window.frame();
    window.settle();
    assert!(says(&window, "Ce format n'est pas accepté"));
    window.capture("cours-15-import");
    let there = |app: &QuickNote, name: &str| app.courses.documents().iter().any(|d| d.name == name);
    window.wait("the files", |app| there(app, "Été à l'école n°1.txt") && there(app, "La cellule.pdf"));
    window.wait("their lines", |app| app.works.imports().iter().all(|task| !task.active()));
    window.capture("cours-16-importes");
    window.click_on("Retirer");

    // Opened from its line; its pages are drawn by the server.
    let at = window.find("Ouvrir").expect("what came in opens from its line");
    window.click((at.0, at.1 + 77.0));
    window.wait("the file", |app| reader(app).reading().is_some_and(|r| r.document.name == "La cellule.pdf"));
    window.wait("its first page", |app| reader(app).scans().page(1).is_some());
    assert!(
        reader(&mut window.app).scans().page(1).unwrap().is_ok(),
        "{:?}",
        reader(&mut window.app).scans().page(1)
    );
    window.capture("cours-17-pdf");
    window.click_on("Texte");
    assert!(says(&window, "Le noyau contient l’ADN") && says(&window, "Page 3 sur 3"));
    assert!(!says(&window, "2 of 3"), "what the reading adds is not shown");
    window.capture("cours-18-pdf-texte");
    // Its words are chosen as a written course's are, with the same bar over them.
    drag(&mut window, "Le noyau contient", 180.0);
    window.capture("cours-18-pdf-passage");
    assert!(window.find("Expliquer").is_some(), "{:#?}", window.names());
    window.press(Key::Copy);
    window.settle();
    assert!(says(&window, "Passage copié"), "Ctrl+C copies it, as it did before");
    window.press(Key::Escape);
    assert!(window.find("Expliquer").is_none(), "Escape lets it go");
    window.click_on("Corriger le texte");
    window.settle();
    window.click_on("Page suivante");
    window.wait("the page beside", |app| reader(app).scans().page(2).is_some());
    window.press(Key::SelectAll);
    window.type_text("Le noyau garde l'ADN.");
    window.settle();
    window.capture("cours-19-pdf-corriger");
    press_with(&mut window, Shortcut::command('s'));
    window.wait("the corrected page", |app| {
        let sheets = reader(app).reading().map(|r| r.sheets.clone()).unwrap_or_default();
        sheets.get(1).is_some_and(|s| s.page.text == "Le noyau garde l'ADN.")
            && sheets[0].page.text.contains("membrane")
    });
}

#[test]
fn files_dropped_on_the_window_come_in() {
    let profile = seeded("drop");
    let mut window = open_at(&profile, SIZE);
    let path = profile.path().join("Dépôt.md");
    std::fs::write(&path, "# Dépôt\n\nUn **cours**.").unwrap();
    window.context.input.file_hover = true;
    window.frame();
    window.frame();
    window.capture("cours-20-depot");
    assert!(says(&window, "Dépose tes cours ici"));
    window.context.input.file_hover = false;
    window.context.input.dropped = vec![path];
    window.frame();
    window.wait("the file", |app| app.courses.documents().iter().any(|d| d.name == "Dépôt.md"));
    window.click_on("Ouvrir");
    window.wait("the document", |app| reader(app).reading().is_some());
    window.capture("cours-22-markdown");
    assert!(says(&window, "Un cours."), "read as Markdown: {:#?}", window.names());
}

#[test]
fn a_course_is_written_from_nothing() {
    let profile = seeded("create");
    let mut window = open_at(&profile, SIZE);
    window.click_on("Écrire");
    window.type_text("Les volcans");
    window.settle();
    window.capture("cours-21-creer");
    window.click_on("Matière");
    window.click_on("SVT");
    window.click_on("Créer et écrire");
    window.wait("the new course", |app| {
        matches!(app.screen, Screen::Reader) && reader(app).written().is_some()
    });
    assert!(reader(&mut window.app).written().unwrap().contains("# Les volcans"));
}

/// Not a test: how long the longest text takes. `cargo test --release -- --ignored --nocapture`.
#[test]
#[ignore = "a measure"]
fn a_very_long_course() {
    let profile = seeded("long");
    let file: PathBuf = profile.path().join("long.md");
    let part = "## Partie\n\nUne phrase assez longue pour prendre deux lignes, avec **du gras**, $x^2$ et encore des mots.\n\n- un\n- deux\n\n";
    std::fs::write(&file, part.repeat(119_000 / part.len())).unwrap();
    let mut window = open_at(&profile, SIZE);
    window.app.works.import(&[file]);
    window.wait("the import", |app| app.courses.documents().iter().any(|d| d.name == "long.md"));
    window.capture("cours-14-long");
    window.frames.clear();
    window.click_on("Ouvrir");
    window.wait("the document", |app| reader(app).reading().is_some());
    let worst = window.frames.iter().max().unwrap();
    println!("opening: {worst:?}");
    window.frames.clear();
    for _ in 0..40 {
        window.context.input.scroll = -300.0;
        window.frame();
    }
    println!("scrolling: {:?}", window.frames.iter().max().unwrap());
    window.click_on("Corriger le texte");
    window.frames.clear();
    for _ in 0..20 {
        window.type_text("a");
    }
    println!("typing: {:?}", window.frames.iter().max().unwrap());
}

/// Its pages say so little that the server looks at each as a picture, which takes it a while.
fn slow(profile: &Profile) -> PathBuf {
    let path = profile.path().join("Scan.pdf");
    std::fs::write(&path, pdf(&[&["a"], &["b"], &["c"]])).unwrap();
    path
}

fn being_read(app: &mut QuickNote) -> bool {
    let says: Vec<_> = app.works.imports().iter().map(|task| task.says()).collect();
    says.iter().any(|says| says.contains("Lecture") || says.contains("OCR"))
}

#[test]
fn an_import_is_stopped() {
    let profile = seeded("stop");
    let mut window = open_at(&profile, SIZE);
    window.app.works.import(&[slow(&profile)]);
    window.wait("the reading", being_read);
    window.capture("cours-23-lecture");
    window.click_on("Arrêter");
    window.wait("it stops", |app| app.works.imports().is_empty());
    assert!(!window.app.courses.documents().iter().any(|document| document.name == "Scan.pdf"));
}

#[test]
fn an_import_goes_on_after_the_window_closed() {
    let profile = seeded("resume");
    let mut window = open_at(&profile, SIZE);
    window.app.works.import(&[slow(&profile)]);
    window.wait("the reading", being_read);
    drop(window);
    let mut window = open_at(&profile, SIZE);
    window.wait("it is taken up", |app| app.works.imports().iter().any(|task| task.active()));
    assert!(says(&window, "Scan"), "{:#?}", window.names());
    // Really read again, not given up at once.
    window.wait("the reading goes on", being_read);
    window.capture("cours-24-reprise");
    window.click_on("Arrêter");
    window.wait("it stops", |app| app.works.imports().is_empty());
    // Kept aside by this program while it was read, not by the server.
    let waiting = profile.path().join("imports-en-cours");
    assert_eq!(std::fs::read_dir(waiting).unwrap().count(), 0, "a stopped import leaves nothing behind");
    let documents = window.app.courses.documents();
    assert!(!documents.iter().any(|document| document.name == "Scan.pdf"), "stopped, it was not kept");
}

/// What the server of a former version was bringing in when it stopped is brought in here, under
/// its name; what it says of a file outside its own folder is not believed. Its other works are
/// told as stopped, as it did itself.
#[test]
fn an_import_the_former_version_left_is_taken_up() {
    let profile = seeded("former");
    let staging = profile.path().join("uploads").join(".pending-imports");
    std::fs::create_dir_all(&staging).unwrap();
    let staged = staging.join("doc-1-abcd.md.pending");
    std::fs::write(&staged, "# Ancien\n\nLe cours que l'ancienne version importait.").unwrap();
    let elsewhere = profile.path().join("ailleurs.md");
    std::fs::write(&elsewhere, "# Ailleurs\n\nÀ laisser où il est.").unwrap();
    let database = rusqlite::Connection::open(profile.path().join("data/quicknote.db")).unwrap();
    let job = |id: &str, kind: &str, status: &str, path: &Path, name: &str| {
        let input = serde_json::json!({ "documentId": id, "file": { "path": path, "originalname": name } });
        let add = "INSERT INTO jobs(id, type, category, status, input_json, created_at, updated_at)
            VALUES (?, ?, 'documents', ?, ?, '2026-12-01T10:00:00.000Z', '2026-12-01T10:00:00.000Z')";
        database.execute(add, [id, kind, status, &input.to_string()]).unwrap();
    };
    job("j1", "document-upload", "running", &staged, "Ancien cours.md");
    job("j2", "document-upload", "pending", &elsewhere, "Ailleurs.md");
    job("j3", "curriculum-project-missing", "pending", Path::new(""), "");
    let mut window = open_at(&profile, SIZE);
    let there = |app: &QuickNote, name: &str| app.courses.documents().iter().any(|d| d.name == name);
    window.wait("the former import", |app| there(app, "Ancien cours.md"));
    window.wait("its line", |app| app.works.imports().iter().all(|task| !task.active()));
    assert!(!there(&window.app, "Ailleurs.md"), "a path the database names is not trusted");
    assert!(elsewhere.exists(), "nor taken away");
    assert!(!staged.exists(), "brought in, it is not kept twice");
    let stopped: Vec<(String, String)> = database
        .prepare("SELECT status, error_code FROM jobs ORDER BY id")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(
        stopped.iter().all(|(status, code)| status == "failed" && code == "JOB_INTERRUPTED"),
        "{stopped:?}"
    );
    drop(window);
}

/// Without the server of the former version beside it: the program alone, as it is installed.
#[test]
fn the_program_opens_a_folder_alone() {
    let profile = seeded("alone");
    let empty = profile.path().join("programme");
    std::fs::create_dir_all(&empty).unwrap();
    let place = quicknote_native::server::Place { code: empty, ..profile.place() };
    let mut window = Window::open(Some(place), false, 1.0, SIZE);
    window.wait("the documents", |app| !app.courses.documents().is_empty());
    let path = profile.path().join("Seul.md");
    std::fs::write(&path, "# Seul\n\nUn cours apporté sans serveur.").unwrap();
    window.app.works.import(&[path]);
    window.wait("the file", |app| app.courses.documents().iter().any(|d| d.name == "Seul.md"));
    drop(window);
}

/// Drags across the first line of the text that holds `words`, `length` to the right.
fn drag(window: &mut Window, words: &str, length: f32) {
    let (left, top) = {
        let tree = window.context.accessibility();
        let text = |node: &cpui::accesskit::Node| node.label().is_some_and(|name| name.contains(words));
        let bounds = tree.nodes.iter().filter(|(_, node)| text(node)).find_map(|(_, node)| node.bounds());
        let bounds = bounds.unwrap_or_else(|| panic!("no « {words} »"));
        (bounds.x0 as f32, bounds.y0 as f32)
    };
    let line = top + 14.0;
    window.point((left + 2.0, line));
    window.context.input.pressed = true;
    window.context.input.down = true;
    window.frame();
    for x in [left + length / 2.0, left + length] {
        window.context.input.pointer = Some((x, line));
        window.frame();
    }
    window.context.input.released = true;
    window.context.input.down = false;
    window.frame();
    window.settle();
}

/// Words dragged over in a course get the same bar as in the chat, which takes them there.
#[test]
fn a_passage_of_a_course_is_taken_to_the_chat() {
    let profile = seeded("course-passage");
    let mut window = open_at(&profile, SIZE);
    read(&mut window, "La photosynthèse");
    drag(&mut window, "transforme la lumière en matière", 220.0);
    window.capture("cours-passage-choisi");
    window.click_on("Demander au Chat");
    assert!(matches!(window.app.screen, Screen::Chat), "the chat opens");
    let draft = &window.app.chat.draft;
    assert!(draft.starts_with("À propos de ce passage de mon cours « La photosynthèse » : « "), "{draft}");
    drop(window);
}
