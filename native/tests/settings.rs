//! « Paramètres », over a folder made for the test.

mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::{Profile, SIZE, Window};
use cpui::Key;
use quicknote_native::api::Setting;
use quicknote_native::app::{QuickNote, Screen};
use quicknote_native::settings::Category;

fn open(profile: &Profile, animations: bool, size: (f32, f32)) -> Window {
    let mut window = Window::open(Some(profile.place()), animations, 1.0, size);
    window.wait("the documents", |app| !app.courses.documents().is_empty());
    window
}

/// The settings, on the page of this name.
fn settings(window: &mut Window, page: &str) {
    window.click_on("Paramètres");
    assert!(matches!(window.app.screen, Screen::Settings));
    window.click_on(page);
    window.wait("the settings", |app| app.settings.quiet());
}

fn quiet(app: &mut QuickNote) -> bool {
    app.settings.quiet()
}

/// Off, on again, and kept once the window is closed.
#[test]
fn the_switches_act_at_once_and_stay() {
    let profile = Profile::seeded("switches", 0);
    // Set by the app of today, and shown nowhere here: it has to survive.
    profile.sounds_on();
    let mut window = open(&profile, true, SIZE);
    assert!(!window.names().iter().any(|name| name == "Animations"), "only in the settings");
    window.capture("parametres-barre");
    settings(&mut window, "Apparence");
    window.capture("apparence-1");
    assert!(window.app.switches().animations && window.app.switches().sea);

    window.click_on("Animations");
    assert!(!window.app.switches().animations, "before the server has answered");
    window.wait("the save", quiet);
    window.capture("apparence-2");
    window.click_on("Océan animé");
    assert!(window.app.switches().sea, "held back while nothing moves");
    window.click_on("Animations");
    assert!(window.app.switches().animations, "on again without opening the window again");
    window.click_on("Océan animé");
    window.click_on("Lumière des réponses");
    // The words of a line work as well as its switch.
    let (_, y) = window.find("Économie de ressources").unwrap();
    window.click((620.0, y));
    let switches = window.app.switches();
    assert!(switches.animations && !switches.sea && !switches.light && switches.saving);
    // Closed before the last answers came.
    drop(window);
    let kept = profile.settings_said();
    for line in [
        "interfaceAnimationsEnabled true",
        "backgroundVideoEnabled false",
        "celebrationEffectsEnabled false",
        "resourceSaverEnabled true",
        "interfaceSoundsEnabled true",
    ] {
        assert!(kept.lines().any(|kept| kept == line), "{line} is not in\n{kept}");
    }

    let mut window = open(&profile, true, SIZE);
    window.wait("the settings", |app| !app.switches().sea);
    assert!(window.app.switches().saving && window.app.switches().animations);
}

/// What the window was started without stays off, and the page shows what is saved.
#[test]
fn a_window_started_still_stays_still() {
    let profile = Profile::seeded("held", 0);
    let mut window = open(&profile, false, SIZE);
    settings(&mut window, "Apparence");
    assert!(!window.app.switches().animations);
    assert!(window.app.settings.interface().get(Setting::Animations));
    assert!(window.names().iter().any(|name| name == "Coupées à l'ouverture de cette fenêtre"));
}

/// A change needs no server. One that cannot be saved is taken back.
#[test]
fn a_change_is_saved_or_taken_back() {
    let profile = Profile::seeded("taken-back", 0);
    let mut window = open(&profile, false, SIZE);
    settings(&mut window, "Apparence");
    window.click_on("Océan animé");
    window.wait("the save", quiet);
    assert!(!window.app.settings.interface().get(Setting::Sea));

    profile.refuse_settings();
    window.click_on("Océan animé");
    window.wait("the refusal", quiet);
    assert!(!window.app.settings.interface().get(Setting::Sea), "shown as it is saved");
    window.capture("apparence-refus");
    drop(window);
    assert!(profile.settings_said().contains("backgroundVideoEnabled false"));
}

/// From nothing to a profile the server accepts, then one change that keeps the rest.
#[test]
fn a_student_introduces_themself() {
    let profile = Profile::seeded("student", 0);
    let mut window = open(&profile, false, SIZE);
    settings(&mut window, "Profil élève");
    window.capture("profil-1");
    window.click_on("Prénom");
    window.type_text("Léa");
    window.click_on("Enregistrer");
    assert!(window.names().iter().any(|name| name == "Il manque ton niveau scolaire."));
    window.capture("profil-2");
    window.click_on("Niveau scolaire");
    window.click_on("Première");
    window.click_on("Voie");
    window.capture("profil-3");
    window.click_on("Voie générale");
    window.click_on("Objectif principal");
    window.click_on("Préparer un examen");
    for subject in ["Matières : Mathématiques", "Matières : NSI"] {
        scroll_to(&mut window, subject);
        window.click_on(subject);
    }
    scroll_to(&mut window, "Matières prioritaires : NSI");
    window.click_on("Matières prioritaires : NSI");
    window.capture("profil-4");
    window.click_on("Enregistrer");
    window.wait("the profile", |app| app.settings.quiet() && app.settings.profile().is_some());
    window.capture("profil-5");
    let saved = window.app.settings.profile().unwrap().clone();
    assert_eq!(saved["education"]["prioritySubjects"][0], "NSI");
    assert_eq!(saved["education"]["pathway"], "general");
    drop(window);

    let mut window = open(&profile, false, (980.0, 640.0));
    settings(&mut window, "Profil élève");
    window.capture("profil-petit");
    window.click_on("Prénom");
    window.press(Key::SelectAll);
    window.type_text("Zoé");
    window.click_on("Annuler");
    assert!(!window.names().iter().any(|name| name == "Enregistrer"), "nothing left to save");
    window.click_on("Prénom");
    window.press(Key::SelectAll);
    window.type_text("Zoé");
    window.click_on("Enregistrer");
    window.wait("the new name", |app| app.settings.quiet());
    let after = window.app.settings.profile().unwrap();
    assert_eq!(after["identity"]["firstName"], "Zoé");
    assert_eq!(after["education"], saved["education"]);
}

/// Brings a control into view with the wheel, as far as the page goes.
fn scroll_to(window: &mut Window, name: &str) {
    let mut before = None;
    for _ in 0..40 {
        let (_, y) = window.find(name).unwrap_or_else(|| panic!("no « {name} » in {:#?}", window.names()));
        if (40.0..640.0).contains(&y) || before == Some(y) {
            return;
        }
        before = Some(y);
        window.context.input.pointer = Some((800.0, 300.0));
        window.context.input.scroll = if y > 400.0 { 120.0 } else { -120.0 };
        window.frame();
        window.settle();
    }
    panic!("« {name} » does not come into view");
}

/// Answers the system's file dialog the last click opened.
fn choose(window: &mut Window, path: PathBuf) {
    let out = window.dialog.take().expect("a file is asked for");
    window.context.input.file_dialog = Some((out, vec![path]));
    window.frame();
    window.settle();
}

/// Everything is put in a file, erased, and brought back. Keys of AI providers are not in it.
#[test]
fn a_backup_brings_everything_back() {
    let profile = Profile::seeded("backup", 2);
    profile.sealed_keys();
    let mut window = open(&profile, false, SIZE);
    settings(&mut window, "Données locales");
    assert!(window.app.settings.health().is_some_and(|health| health.documents.total == 6));
    window.capture("donnees-1");

    let archive = profile.path().join("ailleurs").join("ma sauvegarde");
    std::fs::create_dir_all(archive.parent().unwrap()).unwrap();
    window.click_on("Créer l'archive");
    choose(&mut window, archive.clone());
    window.wait("the backup", quiet);
    assert_eq!(window.app.settings.notice(), Some("ma sauvegarde.quicknote est enregistré."));
    let archive = archive.with_extension("quicknote");
    assert!(std::fs::metadata(&archive).unwrap().len() > 1000);
    assert_eq!(std::fs::read_dir(archive.parent().unwrap()).unwrap().count(), 1, "nothing left half made");

    // A file that is no backup changes nothing.
    let wrong = archive.with_file_name("autre.quicknote");
    std::fs::write(&wrong, "pas une sauvegarde").unwrap();
    window.click_on("Choisir un fichier");
    choose(&mut window, wrong);
    window.capture("donnees-restaurer");
    window.click_on("Restaurer");
    window.wait("the refusal", quiet);
    window.capture("donnees-refus");
    window.wait("the same documents", |app| app.courses.documents().len() == 6);
    let said = "Ce fichier n'est pas une sauvegarde QuickNote, ou il est abîmé.";
    assert_eq!(window.app.settings.notice(), Some(said));

    scroll_to(&mut window, "Tout effacer");
    window.click_on("Tout effacer");
    window.capture("donnees-effacer");
    window.click_on("Annuler");
    window.settle();
    assert_eq!(window.app.courses.documents().len(), 6, "nothing is erased without a yes");
    window.click_on("Tout effacer");
    window.click_on("Effacer définitivement");
    window.wait("the end of it", |app| app.settings.quiet() && app.settings.notice().is_some());
    window.wait("nothing", |app| app.courses.documents().is_empty() && app.settings.quiet());

    scroll_to(&mut window, "Choisir un fichier");
    window.click_on("Choisir un fichier");
    choose(&mut window, archive);
    window.click_on("Restaurer");
    window.wait("the documents again", |app| app.courses.documents().len() == 6 && app.settings.quiet());
    assert_eq!(window.app.settings.notice(), Some("Sauvegarde restaurée, avec 6 documents."));
    assert_eq!(window.app.settings.category(), Category::Files);
    window.capture("donnees-2");
    window.click_on("Mes cours");
    window.click_on("Dérivées et intégrales");
    window.wait("the deck", |app| matches!(&app.screen, Screen::Deck(deck) if deck.loaded()));
    window.capture("paquet-barre");
    drop(window);
    // Saved, put back and erased here.
}

/// Restoring keeps the keys of this computer, which nobody here can read.
#[test]
fn restoring_and_saving_leave_the_keys_alone() {
    let profile = Profile::seeded("keys", 0);
    profile.sealed_keys();
    let mut window = open(&profile, false, SIZE);
    settings(&mut window, "Données locales");
    let archive = profile.path().join("copie.quicknote");
    window.click_on("Créer l'archive");
    choose(&mut window, archive.clone());
    window.wait("the backup", quiet);
    window.click_on("Choisir un fichier");
    choose(&mut window, archive);
    window.click_on("Restaurer");
    window.wait("the restore", |app| app.settings.notice().is_some_and(|said| said.contains("restaurée")));
    window.click_on("Apparence");
    window.click_on("Océan animé");
    window.wait("the save", quiet);
    drop(window);
    assert!(profile.settings_said().contains("secrets 4"));
}

#[test]
fn the_page_about_fits_the_smallest_window() {
    let profile = Profile::seeded("about", 0);
    let mut window = open(&profile, true, (980.0, 640.0));
    settings(&mut window, "À propos");
    let column = window.find("Données locales");
    window.click_on("Données locales");
    assert_eq!(window.find("Profil élève").map(|at| at.0), column.map(|at| at.0));
    window.click_on("À propos");
    assert_eq!(window.find("Données locales"), column, "the column stays in place from page to page");
    std::thread::sleep(Duration::from_millis(300));
    window.settle();
    window.capture("a-propos-petit");
    window.click_on("Apparence");
    std::thread::sleep(Duration::from_millis(300));
    window.settle();
    window.capture("apparence-petit");
}

/// A folder that cannot be opened: the page says so instead of showing made-up settings.
#[test]
fn settings_that_cannot_be_read_are_not_invented() {
    let profile = Profile::seeded("unread", 0);
    std::fs::write(profile.path().join("lockfile"), "").unwrap();
    let mut window = Window::open(Some(profile.place()), false, 1.0, SIZE);
    window.wait("the message", |app| app.courses.trouble().is_some());
    window.click_on("Paramètres");
    window.click_on("Apparence");
    window.settle();
    assert!(window.names().iter().any(|name| name == "Tes réglages n'ont pas pu être chargés."));
    assert!(window.find("Océan animé").is_none());
    window.capture("apparence-panne");
}

/// What the app reads pictures with: the engine chosen while it is installed, then Windows, which
/// takes over a page read badly.
fn engine(profile: &Profile) -> serde_json::Value {
    let chosen = profile.store().ocr_engine().unwrap();
    let installed = quicknote_native::structure::installed(profile.path()).is_some();
    let chosen = if chosen == "pp-structure" && installed { "pp-structure" } else { "windows" };
    let order =
        if chosen == "pp-structure" { vec!["pp-structure", "windows-ocr"] } else { vec!["windows-ocr"] };
    serde_json::json!({ "chosen": chosen, "order": order })
}

/// Windows reads until PP-StructureV3 is installed. Then it can be chosen, the server reads with
/// it, and taking it away gives the reading back to Windows.
#[test]
fn the_engine_that_reads_pictures_is_chosen_here() {
    let profile = Profile::seeded("lens", 0);
    let mut window = open(&profile, false, SIZE);
    settings(&mut window, "Lecture des images");
    window.wait("the engines", |app| app.settings.quiet());
    window.settle();
    assert!(window.names().iter().any(|name| name == "Installer PP-StructureV3"));
    window.capture("lecture-des-images");

    // Not installed: it cannot be chosen.
    window.click_on("PP-StructureV3");
    window.wait("nothing sent", |app| app.settings.quiet());
    assert_eq!(engine(&profile)["chosen"], "windows");

    // Installed, as the installer leaves it once complete.
    let folder = profile.path().join("ocr").join("pp-structure");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("installation.json"), br#"{"bytes": 2869392487}"#).unwrap();
    window.click_on("Apparence");
    settings(&mut window, "Lecture des images");
    window.click_on("PP-StructureV3");
    window.wait("the choice saved", |app| app.settings.quiet());
    let chosen = engine(&profile);
    assert_eq!(chosen["chosen"], "pp-structure");
    assert_eq!(chosen["order"][0], "pp-structure");
    assert_eq!(chosen["order"][1], "windows-ocr", "Windows takes over a page it reads badly");
    window.settle();
    assert!(window.names().iter().any(|name| name == "2,7 Go"), "{:#?}", window.names());
    window.capture("lecture-installe");

    // Taken away: Windows reads again.
    window.click_on("Supprimer");
    window.settle();
    let confirm = window.find_last("Supprimer").expect("the dialog");
    window.click(confirm);
    window.wait("removed", |app| app.settings.quiet());
    assert!(!folder.exists());
    assert_eq!(engine(&profile)["chosen"], "windows");
    window.settle();
    assert!(window.names().iter().any(|name| name == "Installer PP-StructureV3"));
}

/// An installation that cannot download says why, and leaves nothing behind.
#[test]
fn an_installation_that_fails_says_why_and_leaves_nothing() {
    let profile = Profile::seeded("lens-failed", 0);
    let mut place = profile.place();
    place
        .settings
        .push(("QUICKNOTE_PP_STRUCTURE_PYTHON", profile.path().join("absent.zip").display().to_string()));
    let mut window = Window::open(Some(place), false, 1.0, SIZE);
    window.wait("the documents", |app| !app.courses.documents().is_empty());
    settings(&mut window, "Lecture des images");
    window.click_on("Installer");
    window.settle();
    window.click_on("Installer");
    window.wait("the failure", |app| app.settings.quiet() && !app.settings.lens_installing());
    window.settle();
    let names = window.names();
    assert!(names.iter().any(|name| name.contains("ne répond pas")), "{names:#?}");
    assert!(!profile.path().join("ocr").join("pp-structure.partiel").exists());
    assert!(!profile.path().join("ocr").join("pp-structure").exists());
    assert_eq!(engine(&profile)["chosen"], "windows");
}

/// The whole installation from this window, from copies of what it downloads: run it with
/// `QUICKNOTE_PP_STRUCTURE_{PYTHON,PIP,WHEELS,MODELS}` naming them, and `--ignored`.
#[test]
#[ignore = "needs about 2 GB of copies at hand, and three minutes"]
fn pp_structure_is_installed_from_here_and_then_reads() {
    let profile = Profile::seeded("lens-whole", 0);
    let mut window = open(&profile, false, SIZE);
    settings(&mut window, "Lecture des images");
    window.click_on("Installer");
    window.settle();
    window.click_on("Installer");
    window.wait("the packages", |app| app.settings.lens_progress().is_some_and(|share| share > 0.05));
    window.settle();
    window.capture("lecture-installation");
    let begun = std::time::Instant::now();
    while window.app.settings.lens_installing() {
        assert!(begun.elapsed() < Duration::from_secs(900), "still installing");
        std::thread::sleep(Duration::from_millis(500));
        window.settle();
    }
    window.wait("the choice", |app| app.settings.quiet());
    window.settle();
    window.capture("lecture-installee");
    assert!(
        window.names().iter().any(|name| name.starts_with("PP-StructureV3 est installé")),
        "{:#?}",
        window.names()
    );
    assert_eq!(engine(&profile)["chosen"], "pp-structure");
}

/// The Python processes started from this folder that are still running.
fn pythons(folder: &std::path::Path) -> usize {
    let script = format!(
        "@(Get-Process python -ErrorAction SilentlyContinue | Where-Object {{ $_.Path -like '{}*' }}).Count",
        folder.display()
    );
    let out =
        std::process::Command::new("powershell").args(["-NoProfile", "-Command", &script]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0)
}

/// Waits until Python installs Paddle in that folder.
fn python_at_work(window: &mut Window, folder: &std::path::Path) {
    let begun = std::time::Instant::now();
    while pythons(folder) == 0 {
        assert!(begun.elapsed() < Duration::from_secs(120), "Python never started");
        assert!(window.app.settings.lens_installing(), "the installation ended before Python");
        std::thread::sleep(Duration::from_millis(300));
        window.settle();
    }
}

/// Cancelled, or the window closed, while Python installs Paddle: Python stops and nothing is left.
/// Run it with the copies `pp_structure_is_installed_from_here_and_then_reads` takes, and `--ignored`.
#[test]
#[ignore = "needs about 300 MB of copies at hand"]
fn an_installation_stops_with_its_python() {
    let profile = Profile::seeded("lens-stop", 0);
    let ocr = profile.path().join("ocr");
    let mut window = open(&profile, false, SIZE);
    settings(&mut window, "Lecture des images");
    window.click_on("Installer");
    window.settle();
    window.click_on("Installer");
    python_at_work(&mut window, &ocr);
    window.click_on("Annuler");
    window.wait("cancelled", |app| !app.settings.lens_installing());
    window.settle();
    assert!(window.names().iter().any(|name| name == "Installation annulée."), "{:#?}", window.names());
    assert_eq!(pythons(&ocr), 0);
    assert!(!ocr.join("pp-structure.partiel").exists());

    // Again, and the window closed.
    window.click_on("Installer");
    window.settle();
    window.click_on("Installer");
    python_at_work(&mut window, &ocr);
    drop(window);
    assert_eq!(pythons(&ocr), 0);
    assert!(!ocr.join("pp-structure.partiel").exists());
    assert!(!ocr.join("pp-structure").exists());
}

/// Where a heading of that name is on screen.
fn top_of(window: &Window, name: &str) -> f64 {
    let tree = window.context.accessibility();
    let mut found = tree.nodes.iter().filter(|(_, node)| node.label().or(node.value()) == Some(name));
    found.find_map(|(_, node)| node.bounds()).unwrap_or_else(|| panic!("no « {name} »")).y0
}

/// Pushed past its top, the page gives a little and comes back; without animations it does not.
#[test]
fn a_page_pushed_past_its_top_gives_and_comes_back() {
    let profile = Profile::seeded("elastic", 0);
    for animations in [true, false] {
        let mut window = open(&profile, animations, SIZE);
        settings(&mut window, "Apparence");
        window.settle();
        let rest = top_of(&window, "Chaque changement s'applique et s'enregistre aussitôt");
        for _ in 0..3 {
            window.context.input.pointer = Some((700.0, 400.0));
            window.context.input.scroll = -120.0;
            window.frame();
        }
        window.frame();
        let pushed = top_of(&window, "Chaque changement s'applique et s'enregistre aussitôt");
        match animations {
            true => assert!(pushed > rest + 20.0, "{rest} then {pushed}"),
            false => assert_eq!(pushed, rest),
        }
        let begun = std::time::Instant::now();
        while top_of(&window, "Chaque changement s'applique et s'enregistre aussitôt") != rest {
            assert!(begun.elapsed() < Duration::from_secs(5), "never back");
            window.frame();
            std::thread::sleep(Duration::from_millis(16));
        }
    }
}
