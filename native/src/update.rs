//! Updates of the installed app. The latest release of the project holds a sheet, signed with the
//! key of QuickNote, naming the installer of the newest version, its size and its fingerprint. The
//! sheet is believed only if the key signed it and its version is newer than this one; the
//! installer only if it is exactly the one the sheet names. It runs silently once the person says
//! so and the window has closed. The data, kept elsewhere, are never touched.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use ureq::Body;
use ureq::http::Response;

use crate::ai::wire::{Fault, Wire};

/// The name of the sheet in every release.
pub const SHEET: &str = "quicknote-mise-a-jour.json";
/// The version of this program.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The latest release of the project. A plain link, not the API of GitHub: that one allows so few
/// questions an hour to a whole school behind one address.
const ADDRESS: &str = "https://github.com/slimanemekkaoui25/QuickNote/releases/latest/download/";
/// The public half of the key that signs the sheets: ECDSA P-256, as Windows writes it.
const KEY: &str =
    "RUNTMSAAAAD8idwx/gpRlia9q/iqmqAyr8/36fcKTEaSVP48MQDUOF8XC21VUs3+uZ/xcnfkk8jev3zgZ6ERYNcmLn0Lojto";
/// The prefix of an installer's name, its version after.
const SETUP: &str = "QuickNote-Rust-Setup-";
/// Nothing bigger is taken for an installer, nor for a sheet.
const LARGEST: u64 = 200 * 1024 * 1024;
const SHEET_LARGEST: u64 = 64 * 1024;
/// The first look, once the window has settled, then how often while it stays open.
const FIRST: Duration = Duration::from_secs(20);
const EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// How long nothing may come.
const PATIENCE: Duration = Duration::from_secs(30);
/// How many times an address may send elsewhere: GitHub sends once, to where its files are.
const HOPS: usize = 5;
/// Written beside the program by a version started after an update: the installer, waiting for
/// it, then knows the new version opens, and else puts the former back.
pub const STARTED: &str = "demarrage.ok";

/// Where the updates come from, and where they wait.
#[derive(Debug, Clone)]
pub struct Source {
    /// Where the sheet and the installers are, ending with a slash.
    pub address: String,
    pub key: Vec<u8>,
    pub folder: PathBuf,
}

impl Source {
    /// The project's, for the installed app only. Another is believed only on this computer, with
    /// its own key and folder: the tests name one.
    pub fn find(told: impl Fn(&str) -> Option<String>) -> Option<Source> {
        if let Some(address) = told("QUICKNOTE_UPDATE_ADDRESS") {
            if !local(&address) {
                return None;
            }
            let key = STANDARD.decode(told("QUICKNOTE_UPDATE_KEY")?.trim()).ok()?;
            let folder = PathBuf::from(told("QUICKNOTE_UPDATE_FOLDER")?);
            let address = if address.ends_with('/') { address } else { format!("{address}/") };
            return Some(Source { address, key, folder });
        }
        if !installed() {
            return None;
        }
        let local = std::env::var_os("LOCALAPPDATA")?;
        let folder = Path::new(&local).join("QuickNote Rust").join("mises-a-jour");
        Some(Source { address: ADDRESS.into(), key: STANDARD.decode(KEY).ok()?, folder })
    }
}

fn local(address: &str) -> bool {
    ["http://127.0.0.1:", "http://localhost:", "http://[::1]:"].iter().any(|start| address.starts_with(start))
}

/// Whether this program is the one the installer put: it leaves its uninstaller beside it.
pub fn installed() -> bool {
    beside("Desinstaller.exe").is_some_and(|path| path.is_file())
}

fn beside(name: &str) -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.join(name))
}

/// What a signed sheet says.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Sheet {
    pub version: String,
    pub file: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Deserialize)]
struct Envelope {
    sheet: String,
    signature: String,
}

/// The sheet in these bytes, if the key signed it and what it says holds together.
pub fn read(key: &[u8], bytes: &[u8]) -> Option<Sheet> {
    let envelope: Envelope = serde_json::from_slice(bytes).ok()?;
    let signature = STANDARD.decode(envelope.signature.trim()).ok()?;
    if !verify(key, envelope.sheet.as_bytes(), &signature) {
        return None;
    }
    let sheet: Sheet = serde_json::from_str(&envelope.sheet).ok()?;
    let named = sheet.file.strip_prefix(SETUP).and_then(|rest| rest.strip_suffix(".exe"));
    let hex = sheet.sha256.len() == 64
        && sheet.sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    let sound = parts(&sheet.version).is_some() && named == Some(sheet.version.as_str());
    (sound && hex && (1..=LARGEST).contains(&sheet.size)).then_some(sheet)
}

/// The three numbers of a version, written plainly.
fn parts(version: &str) -> Option<[u64; 3]> {
    let parts: Vec<&str> = version.split('.').collect();
    let plain = |part: &&str| !part.is_empty() && part.len() <= 9 && part.bytes().all(|b| b.is_ascii_digit());
    if parts.len() != 3 || !parts.iter().all(plain) {
        return None;
    }
    Some([parts[0].parse().ok()?, parts[1].parse().ok()?, parts[2].parse().ok()?])
}

/// Whether `version` comes after `than`, number by number: 0.0.10 after 0.0.9.
pub fn newer(version: &str, than: &str) -> bool {
    matches!((parts(version), parts(than)), (Some(version), Some(than)) if version > than)
}

/// Whether the key signed this message: the signature of its SHA-256, r then s, as Windows makes it.
#[cfg(windows)]
pub fn verify(key: &[u8], message: &[u8], signature: &[u8]) -> bool {
    use windows_sys::Win32::Security::Cryptography::{
        BCRYPT_ECCPUBLIC_BLOB, BCRYPT_ECDSA_P256_ALGORITHM, BCRYPT_ECDSA_PUBLIC_P256_MAGIC,
        BCryptCloseAlgorithmProvider, BCryptDestroyKey, BCryptImportKeyPair, BCryptOpenAlgorithmProvider,
        BCryptVerifySignature,
    };
    let magic = key.get(..4).map(|magic| u32::from_le_bytes([magic[0], magic[1], magic[2], magic[3]]));
    let length = key.get(4..8).map(|length| u32::from_le_bytes([length[0], length[1], length[2], length[3]]));
    if key.len() != 72
        || magic != Some(BCRYPT_ECDSA_PUBLIC_P256_MAGIC)
        || length != Some(32)
        || signature.len() != 64
    {
        return false;
    }
    let digest = Sha256::digest(message);
    // SAFETY: every handle is opened here and closed before leaving; the lengths are those of the
    // slices handed over.
    unsafe {
        let mut algorithm = std::ptr::null_mut();
        if BCryptOpenAlgorithmProvider(&mut algorithm, BCRYPT_ECDSA_P256_ALGORITHM, std::ptr::null(), 0) != 0
        {
            return false;
        }
        let mut handle = std::ptr::null_mut();
        let imported = BCryptImportKeyPair(
            algorithm,
            std::ptr::null_mut(),
            BCRYPT_ECCPUBLIC_BLOB,
            &mut handle,
            key.as_ptr(),
            key.len() as u32,
            0,
        );
        let right = imported == 0
            && BCryptVerifySignature(
                handle,
                std::ptr::null(),
                digest.as_ptr(),
                digest.len() as u32,
                signature.as_ptr(),
                signature.len() as u32,
                0,
            ) == 0;
        if imported == 0 {
            BCryptDestroyKey(handle);
        }
        BCryptCloseAlgorithmProvider(algorithm, 0);
        right
    }
}

#[cfg(not(windows))]
pub fn verify(_: &[u8], _: &[u8], _: &[u8]) -> bool {
    false
}

/// What a look found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// Nothing newer: no sheet, or one about this version or an older one.
    Nothing,
    /// A sheet, or the installer it names, that does not pass: left aside.
    Refused,
    /// Newer, not fetched.
    Newer(Sheet),
    /// Newer, fetched and checked.
    Ready(Sheet, PathBuf),
}

/// Reads the sheet, and fetches what it names when `fetch`. An error only when it could not be
/// reached, or was stopped.
pub fn look(
    source: &Source,
    fetch: bool,
    stop: &Arc<dyn Fn() -> bool + Send + Sync>,
) -> Result<Found, Fault> {
    let wire = Wire { stop: stop.clone(), patience: PATIENCE };
    let answer = get(&wire, source, &format!("{}{SHEET}", source.address))?;
    if answer.status() == 404 {
        return Ok(Found::Nothing);
    }
    if answer.status() != 200 {
        return Err(Fault::Unreached);
    }
    let mut bytes = Vec::new();
    let mut reader = answer.into_body().into_reader().take(SHEET_LARGEST + 1);
    reader.read_to_end(&mut bytes).map_err(|error| wire.broken(error))?;
    let Some(sheet) = read(&source.key, &bytes).filter(|_| bytes.len() as u64 <= SHEET_LARGEST) else {
        return Ok(Found::Refused);
    };
    if !newer(&sheet.version, VERSION) {
        tidy(&source.folder, None);
        return Ok(Found::Nothing);
    }
    let target = source.folder.join(&sheet.file);
    if checked(&target, &sheet) {
        tidy(&source.folder, Some(&target));
        return Ok(Found::Ready(sheet, target));
    }
    if !fetch {
        return Ok(Found::Newer(sheet));
    }
    let fetched = download(&wire, source, &sheet, &target)?;
    tidy(&source.folder, fetched.then_some(&target));
    Ok(if fetched { Found::Ready(sheet, target) } else { Found::Refused })
}

/// The answer at this address, following where it sends: never from a secure address to another
/// kind, and on this computer only for the tests.
fn get(wire: &Wire, source: &Source, address: &str) -> Result<Response<Body>, Fault> {
    let agent = format!("QuickNote/{VERSION}");
    let mut at = address.to_string();
    for _ in 0..HOPS {
        let answer = wire.ask(&at, &[("User-Agent", &agent)], None)?;
        if !matches!(answer.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
            return Ok(answer);
        }
        let next = answer.headers().get("location").and_then(|value| value.to_str().ok()).unwrap_or_default();
        let allowed = next.starts_with("https://") || (local(&source.address) && local(next));
        if !allowed {
            return Err(Fault::Unreached);
        }
        at = next.to_string();
    }
    Err(Fault::Unreached)
}

/// Fetches the installer beside, then keeps it only if it is the one the sheet names.
fn download(wire: &Wire, source: &Source, sheet: &Sheet, target: &Path) -> Result<bool, Fault> {
    std::fs::create_dir_all(&source.folder).map_err(|_| Fault::Unreached)?;
    let answer = get(wire, source, &format!("{}{}", source.address, sheet.file))?;
    if answer.status() != 200 {
        return Ok(false);
    }
    let partial = target.with_extension("partiel");
    let mut file = std::fs::File::create(&partial).map_err(|_| Fault::Unreached)?;
    let mut reader = answer.into_body().into_reader().take(sheet.size + 1);
    let (mut hash, mut size, mut buffer) = (Sha256::new(), 0u64, vec![0; 64 * 1024]);
    loop {
        let read = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) => {
                drop(file);
                let _ = std::fs::remove_file(&partial);
                return Err(wire.broken(error));
            }
        };
        hash.update(&buffer[..read]);
        size += read as u64;
        if file.write_all(&buffer[..read]).is_err() {
            drop(file);
            let _ = std::fs::remove_file(&partial);
            return Err(Fault::Unreached);
        }
    }
    let written = file.sync_all().is_ok();
    drop(file);
    if !written || size != sheet.size || hex(&hash.finalize()) != sheet.sha256 {
        let _ = std::fs::remove_file(&partial);
        return Ok(false);
    }
    Ok(std::fs::rename(&partial, target).is_ok())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Whether this file is the installer the sheet names, byte for byte.
pub fn checked(path: &Path, sheet: &Sheet) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else { return false };
    if file.metadata().map(|data| data.len()).ok() != Some(sheet.size) {
        return false;
    }
    let (mut hash, mut buffer) = (Sha256::new(), vec![0; 64 * 1024]);
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => hash.update(&buffer[..read]),
            Err(_) => return false,
        }
    }
    hex(&hash.finalize()) == sheet.sha256
}

/// Takes away the installers that are not the one kept, and what was left half fetched.
fn tidy(folder: &Path, kept: Option<&Path>) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let ours = name.starts_with(SETUP) && (name.ends_with(".exe") || name.ends_with(".partiel"));
        if ours && Some(path.as_path()) != kept {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Where the looks have got to, as the window shows it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum State {
    #[default]
    Unknown,
    Looking,
    Current,
    /// Newer, waiting for a word to be fetched.
    Newer(String),
    Fetching(String),
    Ready(String),
    /// Not reached: said only after a look the person asked for.
    Unreached,
    Refused,
}

#[derive(Default)]
struct Shared {
    state: State,
    ready: Option<(Sheet, PathBuf)>,
    /// The person asked to restart into the new version.
    restart: bool,
}

enum Order {
    Look { fetch: bool, asked: bool },
}

/// The looks, on a thread of their own, for as long as a copy of this is kept.
#[derive(Clone)]
pub struct Updates {
    source: Source,
    shared: Arc<Mutex<Shared>>,
    orders: Sender<Order>,
}

impl Updates {
    pub fn start(source: Source, waker: cpui::Waker) -> Updates {
        let (orders, heard) = mpsc::channel();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let updates = Updates { source, shared, orders };
        let (source, shared) = (updates.source.clone(), updates.shared.clone());
        std::thread::spawn(move || {
            // Nothing stops a look: it ends with its patience, or with the program.
            let stop: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(|| false);
            let mut wait = FIRST;
            loop {
                let (fetch, asked) = match heard.recv_timeout(wait) {
                    Ok(Order::Look { fetch, asked }) => (fetch, asked),
                    Err(RecvTimeoutError::Timeout) => (automatic(&source.folder), false),
                    Err(RecvTimeoutError::Disconnected) => return,
                };
                wait = EVERY;
                let set = |state: State| {
                    shared.lock().unwrap_or_else(PoisonError::into_inner).state = state;
                    waker.wake();
                };
                let before = shared.lock().unwrap_or_else(PoisonError::into_inner).state.clone();
                if matches!(before, State::Ready(_)) {
                    continue;
                }
                set(State::Looking);
                if fetch {
                    // What the sheet names is only known once read: the version shows meanwhile.
                    if let Ok(Found::Newer(sheet)) = look(&source, false, &stop) {
                        set(State::Fetching(sheet.version));
                    }
                }
                let state = match look(&source, fetch, &stop) {
                    Ok(Found::Nothing) => State::Current,
                    Ok(Found::Refused) => State::Refused,
                    Ok(Found::Newer(sheet)) => State::Newer(sheet.version),
                    Ok(Found::Ready(sheet, path)) => {
                        let version = sheet.version.clone();
                        shared.lock().unwrap_or_else(PoisonError::into_inner).ready = Some((sheet, path));
                        State::Ready(version)
                    }
                    // Away from the network the app says nothing, unless it was asked.
                    Err(_) if asked => State::Unreached,
                    Err(_) => before,
                };
                set(state);
            }
        });
        updates
    }

    pub fn state(&self) -> State {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner).state.clone()
    }

    /// Whether a newer version is fetched as soon as it is found.
    pub fn automatic(&self) -> bool {
        automatic(&self.source.folder)
    }

    pub fn set_automatic(&self, on: bool) {
        let _ = std::fs::create_dir_all(&self.source.folder);
        let _ = std::fs::write(self.source.folder.join("reglages.json"), format!("{{\"automatic\":{on}}}"));
    }

    /// Looks now, as the person asked.
    pub fn look_now(&self) {
        let _ = self.orders.send(Order::Look { fetch: self.automatic(), asked: true });
    }

    /// Fetches the newer version found.
    pub fn fetch_now(&self) {
        let _ = self.orders.send(Order::Look { fetch: true, asked: true });
    }

    /// Keeps the installer fetched to run once the window has closed, and asks the window to close.
    pub fn restart(&self) {
        let mut shared = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(ready) = shared.ready.clone() {
            *CHOSEN.lock().unwrap_or_else(PoisonError::into_inner) = Some(ready);
            shared.restart = true;
        }
    }

    /// Whether the person asked to restart, once.
    pub fn take_restart(&self) -> bool {
        std::mem::take(&mut self.shared.lock().unwrap_or_else(PoisonError::into_inner).restart)
    }
}

fn automatic(folder: &Path) -> bool {
    let read = std::fs::read(folder.join("reglages.json")).ok();
    let said = read.and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    said.and_then(|said| said.get("automatic").and_then(serde_json::Value::as_bool)).unwrap_or(true)
}

/// The installer the person chose to run once the window has closed.
static CHOSEN: Mutex<Option<(Sheet, PathBuf)>> = Mutex::new(None);

/// The restart was given up, the window staying open: a later close only closes.
pub fn forget() {
    CHOSEN.lock().unwrap_or_else(PoisonError::into_inner).take();
}

/// Runs the installer chosen, if one was, after the window has closed: silently, in its mode for
/// updates, which waits for this program to end, then opens the new version.
pub fn after_quit() {
    let Some((sheet, path)) = CHOSEN.lock().unwrap_or_else(PoisonError::into_inner).take() else { return };
    // Checked once more: it waited in a folder of the person's.
    if checked(&path, &sheet) {
        run(&path);
    }
}

#[cfg(windows)]
fn run(path: &Path) {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::{
        CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS,
    };
    let alone = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
    // Into the folder of this program, wherever it was put: NSIS wants it last, and bare.
    let folder = std::env::current_exe().ok().and_then(|program| Some(program.parent()?.to_path_buf()));
    let start = |flags: u32| {
        let mut command = std::process::Command::new(path);
        command.args(["/S", "/MISEAJOUR"]).creation_flags(flags);
        if let Some(folder) = &folder {
            command.raw_arg(format!("/D={}", folder.display()));
        }
        command.spawn()
    };
    // Out of a job that would end it with this program, where Windows allows it.
    if start(alone | CREATE_BREAKAWAY_FROM_JOB).is_err() {
        let _ = start(alone);
    }
}

#[cfg(not(windows))]
fn run(_: &Path) {}

/// Started by the installer after an update: says, once, that this version opens.
static AFTER_UPDATE: AtomicBool = AtomicBool::new(false);

pub fn started_after_update() {
    AFTER_UPDATE.store(true, Ordering::Relaxed);
}

/// Called with each frame: the first one drawn tells the installer waiting that all is well.
pub fn settled() {
    if AFTER_UPDATE.swap(false, Ordering::Relaxed)
        && let Some(path) = beside(STARTED)
    {
        let _ = std::fs::write(path, VERSION);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_compared_number_by_number() {
        assert!(newer("0.0.10", "0.0.9"));
        assert!(newer("1.0.0", "0.9.99"));
        assert!(!newer("0.0.1", "0.0.1"));
        assert!(!newer("0.0.1", "0.0.2"));
        for odd in ["0.0", "0.0.1.0", "0.0.+1", "0.0.a", "", "0..1", "01234567890.0.0"] {
            assert!(!newer(odd, "0.0.0"), "{odd}");
        }
    }

    #[test]
    fn only_a_local_address_is_told() {
        let told = |address: &'static str| {
            move |name: &str| match name {
                "QUICKNOTE_UPDATE_ADDRESS" => Some(address.to_string()),
                "QUICKNOTE_UPDATE_KEY" => Some(KEY.to_string()),
                "QUICKNOTE_UPDATE_FOLDER" => Some("x".to_string()),
                _ => None,
            }
        };
        let source = Source::find(told("http://127.0.0.1:9/a")).expect("on this computer");
        assert_eq!(source.address, "http://127.0.0.1:9/a/");
        assert!(Source::find(told("https://example.com/")).is_none());
        assert!(Source::find(told("http://127.0.0.1.example.com/")).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn a_wrong_key_or_signature_is_refused() {
        let key = STANDARD.decode(KEY).unwrap();
        assert!(!verify(&key, b"x", &[0; 64]));
        assert!(!verify(&key[..71], b"x", &[0; 64]));
        assert!(read(&key, br#"{"sheet":"{}","signature":"AAAA"}"#).is_none());
    }
}
