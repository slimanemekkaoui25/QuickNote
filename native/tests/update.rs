//! The updates, against a small server on this computer: the sheets are signed by the scripts the
//! releases are made with, with a key made for the test.

mod common;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use common::{Profile, SIZE, Window};
use quicknote_native::update::{self, Found, SHEET, Source, State, VERSION};

/// What the server answers: a body, or another address.
#[derive(Clone)]
enum Answer {
    Body(Vec<u8>),
    Elsewhere(String),
}

/// Serves these paths until the test ends.
fn serve(answers: HashMap<String, Answer>) -> (String, Arc<Mutex<HashMap<String, Answer>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://127.0.0.1:{}/", listener.local_addr().unwrap().port());
    let answers = Arc::new(Mutex::new(answers));
    let served = answers.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            reader.read_line(&mut first).unwrap_or_default();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or_default() <= 2 {
                    break;
                }
            }
            let path = first.split(' ').nth(1).unwrap_or("/").trim_start_matches('/').to_string();
            let answer = served.lock().unwrap().get(&path).cloned();
            let mut stream = stream;
            let _ = match answer {
                Some(Answer::Body(body)) => {
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&body))
                }
                Some(Answer::Elsewhere(to)) => {
                    let head = format!(
                        "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    stream.write_all(head.as_bytes())
                }
                None => stream
                    .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
            };
        }
    });
    (address, answers)
}

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("quicknote-maj-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn script(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("installer").join(name)
}

fn powershell(script: &Path, arguments: &[&str]) {
    let done = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(script)
        .args(arguments)
        .output()
        .unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}

/// A key made by the script of the releases, in a folder of the test.
fn key(at: &Path) -> (PathBuf, Vec<u8>) {
    powershell(&script("cle.ps1"), &["-Folder", &at.display().to_string()]);
    let public = std::fs::read_to_string(at.join("cle-publique.txt")).unwrap();
    (at.join("cle-privee.bin"), STANDARD.decode(public.trim()).unwrap())
}

/// An installer of that version, and its sheet signed by the script of the releases.
fn release(at: &Path, private: &Path, version: &str) -> (String, Vec<u8>, Vec<u8>) {
    let name = format!("QuickNote-Rust-Setup-{version}.exe");
    let made = at.join(format!("release-{version}"));
    std::fs::create_dir_all(&made).unwrap();
    let setup: Vec<u8> = (0..300_000u32).map(|n| (n * 7 + version.len() as u32) as u8).collect();
    std::fs::write(made.join(&name), &setup).unwrap();
    let path = made.join(&name).display().to_string();
    powershell(&script("publier.ps1"), &["-Key", &private.display().to_string(), "-Setup", &path]);
    (name, setup, std::fs::read(made.join(SHEET)).unwrap())
}

fn source(address: &str, key: &[u8], kept: &Path) -> Source {
    Source { address: address.into(), key: key.to_vec(), folder: kept.to_path_buf() }
}

fn look(source: &Source, fetch: bool) -> Result<Found, quicknote_native::ai::wire::Fault> {
    update::look(source, fetch, &(Arc::new(|| false) as Arc<dyn Fn() -> bool + Send + Sync>))
}

/// Everything a release can be, with one key and one server.
#[cfg(windows)]
#[test]
fn only_a_signed_newer_installer_is_kept() {
    let at = folder("signe");
    let (private, public) = key(&at.join("cle"));
    let (name, setup, sheet) = release(&at, &private, "9.9.9");
    let (address, answers) = serve(HashMap::from([
        (SHEET.to_string(), Answer::Body(sheet.clone())),
        (name.clone(), Answer::Body(setup.clone())),
    ]));
    let kept = at.join("telecharges");

    // Found but not fetched, when the person wants to be asked.
    let source = source(&address, &public, &kept);
    assert!(matches!(look(&source, false), Ok(Found::Newer(found)) if found.version == "9.9.9"));
    assert!(!kept.join(&name).exists());

    // Fetched and checked.
    let Ok(Found::Ready(found, path)) = look(&source, true) else { panic!("the release is taken") };
    assert_eq!((found.version.as_str(), found.size), ("9.9.9", setup.len() as u64));
    assert_eq!(std::fs::read(&path).unwrap(), setup);
    assert_eq!(path, kept.join(&name));
    // Looked at again, it is not fetched twice.
    let mut answers_now = answers.lock().unwrap();
    answers_now.remove(&name);
    drop(answers_now);
    assert!(matches!(look(&source, true), Ok(Found::Ready(..))));

    // An installer that is not the one the sheet names is thrown away.
    std::fs::remove_file(&path).unwrap();
    let mut other = setup.clone();
    other[1000] ^= 1;
    answers.lock().unwrap().insert(name.clone(), Answer::Body(other));
    assert_eq!(look(&source, true), Ok(Found::Refused));
    let left: Vec<_> = std::fs::read_dir(&kept).unwrap().flatten().map(|entry| entry.file_name()).collect();
    assert!(left.is_empty(), "{left:?}");
    // Nor one cut short.
    answers.lock().unwrap().insert(name.clone(), Answer::Body(setup[..1000].to_vec()));
    assert_eq!(look(&source, true), Ok(Found::Refused));

    // A sheet changed after it was signed.
    let text = String::from_utf8(sheet.clone()).unwrap();
    let changed = text.replace(&format!("\\\"size\\\":{}", setup.len()), "\\\"size\\\":1000");
    assert_ne!(changed, text);
    answers.lock().unwrap().insert(SHEET.to_string(), Answer::Body(changed.into_bytes()));
    assert_eq!(look(&source, true), Ok(Found::Refused));

    // A sheet signed with another key.
    let (stranger, _) = key(&at.join("autre-cle"));
    let (_, _, forged) = release(&at.join("autre"), &stranger, "9.9.9");
    answers.lock().unwrap().insert(SHEET.to_string(), Answer::Body(forged));
    assert_eq!(look(&source, true), Ok(Found::Refused));

    // The same version, or none: nothing to do, and an installer left over goes.
    std::fs::write(kept.join("QuickNote-Rust-Setup-0.0.0.exe"), b"old").unwrap();
    let (_, _, same) = release(&at, &private, VERSION);
    answers.lock().unwrap().insert(SHEET.to_string(), Answer::Body(same));
    assert_eq!(look(&source, true), Ok(Found::Nothing));
    assert!(!kept.join("QuickNote-Rust-Setup-0.0.0.exe").exists());
    answers.lock().unwrap().remove(SHEET);
    assert_eq!(look(&source, true), Ok(Found::Nothing));

    // Sent elsewhere on this computer, as GitHub sends to where its files are.
    answers.lock().unwrap().insert(SHEET.to_string(), Answer::Elsewhere(format!("{address}ailleurs.json")));
    answers.lock().unwrap().insert("ailleurs.json".to_string(), Answer::Body(sheet));
    answers.lock().unwrap().insert(name.clone(), Answer::Body(setup.clone()));
    assert!(matches!(look(&source, true), Ok(Found::Ready(..))));
    // Never from there to a plain address elsewhere.
    answers.lock().unwrap().insert(SHEET.to_string(), Answer::Elsewhere("http://example.com/x.json".into()));
    assert!(look(&source, true).is_err());

    let _ = std::fs::remove_dir_all(&at);
}

/// Away from the network: an error, which the app keeps to itself unless asked.
#[test]
fn nothing_answers() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://127.0.0.1:{}/", listener.local_addr().unwrap().port());
    drop(listener);
    let at = folder("hors-ligne");
    assert!(look(&source(&address, &[0; 72], &at), true).is_err());
    let _ = std::fs::remove_dir_all(&at);
}

/// The app run from the build folder is not installed: it never looks.
#[test]
fn only_the_installed_app_looks() {
    assert!(!update::installed());
    assert!(Source::find(|_| None).is_none());
}

/// In the window: looked for from « À propos », then the quiet line that restarts into it.
#[cfg(windows)]
#[test]
fn a_ready_version_is_offered() {
    let at = folder("fenetre");
    let (private, public) = key(&at.join("cle"));
    let (name, setup, sheet) = release(&at, &private, "9.9.9");
    let (address, _answers) =
        serve(HashMap::from([(SHEET.to_string(), Answer::Body(sheet)), (name, Answer::Body(setup))]));
    let profile = Profile::seeded("mise-a-jour", 0);
    let mut place = profile.place();
    place.settings.push(("QUICKNOTE_UPDATE_ADDRESS", address));
    place.settings.push(("QUICKNOTE_UPDATE_KEY", STANDARD.encode(&public)));
    place.settings.push(("QUICKNOTE_UPDATE_FOLDER", at.join("telecharges").display().to_string()));
    let mut window = Window::open(Some(place), false, 1.0, SIZE);
    window.click_on("Paramètres");
    window.click_on("À propos");
    window.settle();
    assert!(window.find("Mises à jour automatiques").is_some());
    window.click_on("Rechercher maintenant");
    window.wait("the release", |app| {
        app.settings.updates.as_ref().is_some_and(|updates| updates.state() == State::Ready("9.9.9".into()))
    });
    window.settle();
    assert!(window.names().iter().any(|name| name == "La version 9.9.9 est prête"), "{:?}", window.names());
    window.capture("a-propos-mise-a-jour");
    window.click_on("Accueil");
    window.settle();
    assert!(window.names().iter().any(|name| name == "QuickNote 9.9.9 est prêt"));
    assert!(window.find("Plus tard").is_some());
    assert!(window.find("Redémarrer").is_some());
    window.capture("mise-a-jour-prete");
    drop(window);
    let _ = std::fs::remove_dir_all(&at);
}
