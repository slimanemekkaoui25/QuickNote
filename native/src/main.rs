#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::time::Duration;

use cpui::{Appearance, Bitmap, Options};
use quicknote_native::app::{QuickNote, Screen};
use quicknote_native::server::Place;
use quicknote_native::{look, sample, tray};

/// How often to see whether there is something to remind.
const REMINDING: Duration = Duration::from_secs(5 * 60);
/// The folder of its data in `%APPDATA%`, once installed.
/// A build for a trial names another, so as to leave the real one alone.
const DATA: &str = match option_env!("QUICKNOTE_DONNEES") {
    Some(name) => name,
    None => "QuickNote Rust",
};

/// `--profil <dossier>` opens the documents kept in that folder. Without it the window shows an
/// example and starts no server. `--sans-animations` and `--ocean-fixe` hold whatever the settings
/// of the profile say.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arguments: Vec<_> = std::env::args_os().collect();
    // Started again to read a PDF, apart: nothing else.
    if arguments.get(1).is_some_and(|argument| argument == quicknote_native::pdf::READING) {
        let library = arguments.get(2).ok_or("--lire-pdf attend la bibliothèque")?;
        let code = quicknote_native::pdf::serve(std::path::Path::new(library));
        std::process::exit(if code == std::process::ExitCode::SUCCESS { 0 } else { 1 });
    }
    // Started again to read a picture or a scanned PDF with the OCR of Windows, apart too.
    if arguments.get(1).is_some_and(|argument| argument == quicknote_native::ocr::READING) {
        let rest: Vec<String> =
            arguments[2..].iter().map(|argument| argument.to_string_lossy().into()).collect();
        let code = quicknote_native::ocr::serve(&rest);
        std::process::exit(if code == std::process::ExitCode::SUCCESS { 0 } else { 1 });
    }
    // Started again to draw a page of a PDF for the correction screen.
    if arguments.get(1).is_some_and(|argument| argument == quicknote_native::ocr::DRAWING) {
        let rest: Vec<String> =
            arguments[2..].iter().map(|argument| argument.to_string_lossy().into()).collect();
        let code = quicknote_native::ocr::draw(&rest);
        std::process::exit(if code == std::process::ExitCode::SUCCESS { 0 } else { 1 });
    }
    let flag = |name: &str| arguments.iter().any(|argument| argument == name);
    // Opened by the installer after an update, which waits to hear that this version opens.
    if flag("--apres-mise-a-jour") {
        quicknote_native::update::started_after_update();
    }
    let profile = arguments.iter().position(|argument| argument == "--profil");
    // Its own folder by default, apart from the old app's `%APPDATA%\quicknote`: the screens of
    // the demonstration only when asked for.
    let folder = match profile {
        Some(at) => {
            Some(std::path::PathBuf::from(arguments.get(at + 1).ok_or("--profil attend un dossier")?))
        }
        None if flag("--demo") => None,
        None => {
            let roaming = std::env::var_os("APPDATA").ok_or("Le dossier APPDATA est introuvable.")?;
            Some(std::path::Path::new(&roaming).join(DATA))
        }
    };
    let place = match folder {
        Some(folder) => {
            let folder = std::path::absolute(folder)?;
            // Perhaps near the clock, without its window: started again, it comes back.
            if tray::raise(&folder) {
                return Ok(());
            }
            Some(Place::find(folder)?)
        }
        None => None,
    };
    let screen = if place.is_some() { Screen::Home } else { sample::screen() };
    let mut app = QuickNote::new(place, screen, sample::photograph()?);
    app.held.animations = !flag("--sans-animations");
    app.held.sea = !flag("--ocean-fixe");
    let every = std::env::var("QUICKNOTE_REMINDER_INTERVAL_MS").ok().and_then(|every| every.parse().ok());
    app.reminding = Some(every.map_or(REMINDING, Duration::from_millis));
    let theme = look::theme(app.held.animations);
    let options = Options::new("QuickNote")
        .size(look::WINDOW.0 as u32, look::WINDOW.1 as u32)
        .min_size(980, 640)
        .centered()
        .icon(Bitmap::from_webp(include_bytes!("../quicknote.webp"))?)
        .appearance(Appearance::Dark)
        .themes(theme, theme)
        .fonts(look::fonts());
    let ran = cpui::run(options, app);
    // The window closed: the newer version chosen, if one was, is put in place now.
    quicknote_native::update::after_quit();
    Ok(ran?)
}
