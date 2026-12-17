//! « Intelligence artificielle », with made-up keys and an AI played by the test. No test here
//! leaves this computer.

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use common::{Ai, Profile, SIZE, Window};
use cpui::Key;
use quicknote_native::app::{QuickNote, Screen};
use quicknote_native::settings::Category;

const KEY: &str = "cle-inventee";
const SEALED: &str = "quicknote-native-key.bin";

fn open(profile: &Profile, size: (f32, f32)) -> Window {
    let mut window = Window::open(Some(profile.place()), false, 1.0, size);
    window.wait("the documents", |app| !app.courses.documents().is_empty());
    window.click_on("Paramètres");
    window.click_on("Intelligence artificielle");
    window.wait("the page", |app| app.settings.mind.saved().is_some() && quiet(app));
    window
}

fn quiet(app: &mut QuickNote) -> bool {
    app.settings.quiet()
}

fn said(window: &Window, words: &str) -> bool {
    window.names().iter().any(|name| name.contains(words))
}

/// Replaces what a field holds.
fn write(window: &mut Window, field: &str, text: &str) {
    window.click_on(field);
    window.press(Key::SelectAll);
    window.type_text(text);
    window.settle();
}

fn choose(window: &mut Window, list: &str, entry: &str) {
    window.click_on(list);
    window.settle();
    window.click_on(entry);
    window.settle();
}

/// OpenAI, at the address of the AI played by the test.
fn at_the_test(window: &mut Window, ai: &Ai) {
    choose(window, "Fournisseur IA", "OpenAI");
    write(window, "Adresse du service", &format!("{}/v1", ai.address));
    write(window, "Clé API", KEY);
}

/// Answers the system's file dialog the last click opened.
fn answer_dialog(window: &mut Window, path: PathBuf) {
    let out = window.dialog.take().expect("a file is asked for");
    window.context.input.file_dialog = Some((out, vec![path]));
    window.frame();
    window.settle();
}

fn save(window: &mut Window) {
    window.click_on("Enregistrer");
    window.wait("the save", quiet);
}

fn test(window: &mut Window) -> Result<String, String> {
    window.click_on("Tester");
    window.wait("the answer of the AI", |app| app.settings.mind.tested().is_some());
    let answer = window.app.settings.mind.tested().unwrap();
    answer.map(|reached| reached.model.clone()).map_err(String::from)
}

/// Whether these bytes are in any file of the folder.
fn found(folder: &Path, what: &[u8]) -> Vec<String> {
    let mut held = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            held.extend(found(&path, what));
        } else if let Ok(bytes) = std::fs::read(&path)
            && bytes.windows(what.len()).any(|part| part == what)
        {
            held.push(path.display().to_string());
        }
    }
    held
}

/// Given once, the key works at once, the next day, and after a server that died.
#[test]
fn a_key_given_here_is_kept_and_used() {
    let (profile, ai) = (Profile::seeded("ai-key", 0), Ai::new());
    let mut window = open(&profile, SIZE);
    window.capture("ia-1");
    assert!(!profile.path().join(SEALED).exists(), "nothing is written before a key is given");
    at_the_test(&mut window, &ai);
    assert!(!said(&window, KEY), "shown as dots");
    window.capture("ia-2");

    // Refused as the app of today does, and nothing is put aside for it.
    save(&mut window);
    assert!(window.app.settings.mind.trouble().is_some_and(|text| text.contains("réseau local")));
    assert!(!profile.path().join(SEALED).exists());
    window.capture("ia-refus");
    window.click_on("Services privés ou réseau local");
    window.wait("the models", |app| app.settings.mind.models().is_some());
    assert!(said(&window, "3 modèles détectés"));
    choose(&mut window, "Modèle", "factice-2");
    window.capture("ia-3");
    assert_eq!(test(&mut window), Ok("factice-2".into()), "before it is saved");
    save(&mut window);
    assert_eq!(window.app.settings.mind.trouble(), None);
    assert!(said(&window, "Enregistré") && !said(&window, "Modifications"));
    assert!(window.app.settings.mind.saved().unwrap().access.open_ai_api_key_set);
    window.capture("ia-4");
    // Then the page is still: the models are asked for once more, with the key now kept.
    let listed = ai.plays.listed.load(Ordering::SeqCst);
    for _ in 0..25 {
        std::thread::sleep(Duration::from_millis(100));
        window.settle();
    }
    assert_eq!(ai.plays.listed.load(Ordering::SeqCst), listed + 1);
    assert!(said(&window, "3 modèles détectés") && !window.frame(), "nothing moves");
    drop(window);
    assert_eq!(found(profile.path(), KEY.as_bytes()), Vec::<String>::new(), "in the open nowhere");

    // Another day. The key comes from the folder: nobody types it again.
    ai.plays.keys.lock().unwrap().clear();
    let mut window = open(&profile, SIZE);
    assert_eq!(window.app.settings.mind.saved().unwrap().access.open_ai_model, "factice-2");
    assert_eq!(test(&mut window), Ok("factice-2".into()));
    let keys = ai.plays.keys.lock().unwrap().clone();
    assert!(!keys.is_empty() && keys.iter().all(|key| key == &format!("Bearer {KEY}")), "{keys:?}");

    window.capture("ia-5");

    // What it is for.
    window.click_on("Marathon");
    window.wait("the page", |app| app.marathon.kept().is_some());
    write(&mut window, "Matière", "Mathématiques");
    write(&mut window, "Sujet précis", "Dérivées");
    window.click_on("Commencer");
    window.wait("three questions", |app| app.marathon.run().is_some_and(|run| run.course().items.len() == 3));
}

/// A folder of the app of today: opening it changes nothing, giving a key puts the others aside.
#[test]
fn keys_of_another_version_are_put_aside_only_by_a_new_one() {
    let (profile, ai) = (Profile::seeded("ai-locked", 0), Ai::new());
    profile.sealed_keys();
    let window = open(&profile, SIZE);
    assert!(window.app.settings.mind.saved().unwrap().locked);
    assert!(said(&window, "clés protégées par l'application actuelle") && !said(&window, "Clé enregistrée"));
    window.capture("ia-ancienne-1");
    drop(window);
    assert!(profile.settings_said().contains("secrets 4"), "only looked at");

    let mut window = open(&profile, SIZE);
    choose(&mut window, "Fournisseur IA", "NVIDIA NIM");
    save(&mut window);
    assert_eq!(window.app.settings.mind.trouble(), Some("Colle d'abord la clé de ce fournisseur."));
    at_the_test(&mut window, &ai);
    window.click_on("Services privés ou réseau local");
    save(&mut window);
    assert_eq!(window.app.settings.mind.trouble(), None);
    assert!(!window.app.settings.mind.saved().unwrap().locked);
    assert_eq!(test(&mut window), Ok("gpt-4o-mini".into()));
    window.capture("ia-ancienne-2");
    drop(window);
    assert!(profile.settings_said().contains("secrets 1"));
    let aside = profile.path().join("data").join("recovery-backups");
    assert_eq!(std::fs::read_dir(aside).unwrap().count(), 1, "the others can still be found");

    // Once more: the new start is not taken for another change of key.
    let mut window = open(&profile, SIZE);
    assert_eq!(test(&mut window), Ok("gpt-4o-mini".into()));
}

/// A copy of the folder on another computer, where Windows does not open the key.
#[test]
fn a_key_windows_does_not_open_is_asked_again() {
    let (profile, ai) = (Profile::seeded("ai-moved", 0), Ai::new());
    let mut window = open(&profile, SIZE);
    at_the_test(&mut window, &ai);
    window.click_on("Services privés ou réseau local");
    save(&mut window);
    drop(window);
    std::fs::write(profile.path().join(SEALED), "d'un autre ordinateur").unwrap();
    let mut window = open(&profile, SIZE);
    assert!(window.app.settings.mind.saved().unwrap().locked);
    write(&mut window, "Clé API", KEY);
    save(&mut window);
    assert_eq!(test(&mut window), Ok("gpt-4o-mini".into()));
    assert!(profile.path().join(format!("{SEALED}.illisible-1.bak")).exists());
}

/// Putting a backup back leaves the key, which is not in it. A reset takes it away.
#[test]
fn a_backup_leaves_the_key_and_a_reset_takes_it() {
    let (profile, ai) = (Profile::seeded("ai-reset", 0), Ai::new());
    let mut window = open(&profile, SIZE);
    at_the_test(&mut window, &ai);
    window.click_on("Services privés ou réseau local");
    save(&mut window);

    let archive = profile.path().join("copie.quicknote");
    window.click_on("Données locales");
    window.wait("the files", quiet);
    window.click_on("Créer l'archive");
    answer_dialog(&mut window, archive.clone());
    window.wait("the backup", quiet);
    window.click_on("Choisir un fichier");
    answer_dialog(&mut window, archive);
    window.click_on("Restaurer");
    window.wait("the restore", |app| {
        app.settings.notice().is_some_and(|said| said.contains("restaurée")) && quiet(app)
    });
    window.click_on("Intelligence artificielle");
    window.wait("the page", |app| app.settings.mind.saved().is_some() && quiet(app));
    ai.plays.keys.lock().unwrap().clear();
    assert_eq!(test(&mut window), Ok("gpt-4o-mini".into()));
    assert!(ai.plays.keys.lock().unwrap().iter().all(|key| key == &format!("Bearer {KEY}")));

    for _ in 0..30 {
        window.context.input.pointer = Some((700.0, 300.0));
        window.context.input.scroll = 120.0;
        window.frame();
    }
    window.settle();
    window.click_on("Réinitialiser");
    window.capture("ia-effacer");
    window.click_on("Annuler");
    window.settle();
    assert!(window.app.settings.mind.saved().unwrap().access.open_ai_api_key_set);
    window.click_on("Réinitialiser");
    window.click_on("Effacer les clés");
    window.wait("the reset", quiet);
    let saved = window.app.settings.mind.saved().unwrap();
    assert!(!saved.access.open_ai_api_key_set && !saved.locked);
    assert_eq!(saved.access.gemini_model, "gemini-3-flash-preview", "the first settings");
    drop(window);
    assert!(profile.settings_said().contains("secrets 0"));
}

/// A wrong key, then nothing at that address: each says so in words, and nothing is lost.
#[test]
fn what_goes_wrong_is_explained() {
    let (profile, ai) = (Profile::seeded("ai-wrong", 0), Ai::new());
    let mut window = open(&profile, SIZE);
    at_the_test(&mut window, &ai);
    window.click_on("Services privés ou réseau local");
    write(&mut window, "Clé API", "fausse");
    let wrong = test(&mut window).unwrap_err();
    assert!(wrong.contains("a refusé la demande"), "{wrong}");
    window.capture("ia-cle-refusee");
    let (_, y) = window.find(&wrong).unwrap();
    let (_, bar) = window.find("Enregistrer").unwrap();
    assert!(y + 20.0 < bar - 38.0, "the whole message is above the bar: {y} and {bar}");
    write(&mut window, "Adresse du service", "http://127.0.0.1:9/v1");
    let wrong = test(&mut window).unwrap_err();
    assert!(wrong.contains("Rien ne répond"), "{wrong}");
    window.click_on("Annuler");
    window.settle();
    assert!(window.find("Enregistrer").is_none(), "nothing left to save");
}

/// No key goes to an address that is still being written.
#[test]
fn nothing_is_sent_to_half_an_address() {
    let (profile, ai) = (Profile::seeded("ai-address", 0), Ai::new());
    let mut window = open(&profile, SIZE);
    choose(&mut window, "Fournisseur IA", "Ollama");
    window.click_on("Adresse du service");
    window.press(Key::SelectAll);
    window.type_text(&ai.address);
    for _ in 0..12 {
        std::thread::sleep(Duration::from_millis(100));
        window.settle();
    }
    assert_eq!(ai.plays.listed.load(Ordering::SeqCst), 0, "still being written");
    window.press(Key::Tab);
    window.wait("the models", |app| app.settings.mind.models().is_some());
    assert!(said(&window, "3 modèles détectés") && window.find("Clé API").is_none());
    window.capture("ia-ollama");
    choose(&mut window, "Modèle", "autre:3b");
    save(&mut window);
}

#[test]
fn it_fits_the_smallest_window() {
    let profile = Profile::seeded("ai-small", 0);
    let mut window = open(&profile, (980.0, 640.0));
    assert!(matches!(window.app.screen, Screen::Settings));
    assert_eq!(window.app.settings.category(), Category::Mind);
    window.capture("ia-petit-1");
    choose(&mut window, "Fournisseur IA", "Ollama");
    window.capture("ia-petit-2");
    for _ in 0..30 {
        window.context.input.pointer = Some((700.0, 300.0));
        window.context.input.scroll = 120.0;
        window.frame();
    }
    window.settle();
    window.capture("ia-petit-3");
}
