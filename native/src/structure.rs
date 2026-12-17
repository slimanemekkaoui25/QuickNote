//! PP-StructureV3, installed on demand from « Paramètres », never with the app: it keeps the
//! tables and the formulas of a page, where the OCR of Windows only reads its lines. It is a Python
//! program; it gets a Python of its own, in the profile folder.
//!
//! Everything comes from where its makers publish it, and nothing is kept that was not tried:
//! Python from python.org and pip from the Python packaging authority, each checked by its SHA-256;
//! the packages from PyPI, through pip, each pinned to its SHA-256 in
//! `server/ocr/pp-structure-requirements.txt`; the models from the servers of PaddlePaddle, through
//! paddlex, each file then checked against `server/ocr/pp-structure-models.json`.
//!
//! It is made in a folder beside its own, renamed only once complete: a folder there is a whole
//! installation, and anything given up on the way leaves nothing behind.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::ai::wire::{Stop, Wire};

/// Something to download, and the only bytes accepted for it.
#[derive(Debug, Clone, Copy)]
pub struct Fetch {
    pub address: &'static str,
    pub sha256: &'static str,
    pub size: u64,
}

pub const PYTHON: Fetch = Fetch {
    address: "https://www.python.org/ftp/python/3.12.10/python-3.12.10-embed-amd64.zip",
    sha256: "4acbed6dd1c744b0376e3b1cf57ce906f9dc9e95e68824584c8099a63025a3c3",
    size: 11_133_606,
};
pub const PIP: Fetch = Fetch {
    address: "https://bootstrap.pypa.io/pip/zipapp/pip-26.3.1.pyz",
    sha256: "a1e3e6878955272f7daf728958b7a7f63b0439e5e1197c42aa5c1f0424eacf29",
    size: 1_891_848,
};
/// What pip brings, the wheels of the list, as measured when it was tried.
const PACKAGES: u64 = 265_000_000;
/// What the models take once unpacked, as the list of their files says.
const MODELS: u64 = 1_742_000_000;
/// What is downloaded in all, and what it all takes on the disk.
pub const DOWNLOAD: u64 = 2_020_000_000;
pub const DISK: u64 = 2_950_000_000;
/// What the disk must still have, for the installation and what it unpacks on the way.
const ROOM: u64 = 3_600_000_000;

const REQUIREMENTS: &str = "server/ocr/pp-structure-requirements.txt";
const MANIFEST: &str = "server/ocr/pp-structure-models.json";
const SCRIPT: &str = "server/ocr_structure.py";
const MARKER: &str = "installation.json";
/// Where paddlex keeps its models, under the folder it is told.
const MODEL_FOLDER: &str = "official_models";

/// Where the downloads come from. Elsewhere only for the tests and for trying without downloading
/// it all again.
#[derive(Debug, Clone)]
pub struct Sources {
    /// An address, or a file on this computer.
    pub python: String,
    pub pip: String,
    /// A folder of wheels to take the packages from, in place of PyPI.
    pub wheels: Option<PathBuf>,
    /// A folder of models already unpacked, copied in place of downloading them.
    pub models: Option<PathBuf>,
}

impl Default for Sources {
    fn default() -> Sources {
        Sources { python: PYTHON.address.into(), pip: PIP.address.into(), wheels: None, models: None }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Python,
    Packages,
    Models,
    Check,
}

impl Step {
    pub fn said(self) -> &'static str {
        match self {
            Step::Python => "Téléchargement de Python",
            Step::Packages => "Téléchargement de Paddle",
            Step::Models => "Téléchargement des modèles",
            Step::Check => "Vérification des modèles",
        }
    }
}

/// How far the installation is: the step, and the share of the whole that is done.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Progress {
    pub step: Step,
    pub share: f32,
}

/// The weight of each step in the whole: its bytes, the checking counted as a tenth of the models.
fn share(step: Step, done: f64) -> f32 {
    let weights = [PYTHON.size + PIP.size, PACKAGES, MODELS, MODELS / 10];
    let at = step as usize;
    let before: u64 = weights[..at].iter().sum();
    let whole: u64 = weights.iter().sum();
    ((before as f64 + weights[at] as f64 * done.clamp(0.0, 1.0)) / whole as f64) as f32
}

pub fn folder(profile: &Path) -> PathBuf {
    profile.join("ocr").join("pp-structure")
}

fn unfinished(profile: &Path) -> PathBuf {
    profile.join("ocr").join("pp-structure.partiel")
}

/// What the installation takes on the disk, once it is complete.
/// What it takes of memory at its peak, measured on a page of formulas and on a table: 4.7 Go,
/// as Windows counts them.
pub const MEMORY: u64 = 47 * (1 << 30) / 10;

/// The memory of this PC, when Windows says it.
pub fn memory() -> Option<u64> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        // SAFETY: the status is as long as it says, and only written to.
        if unsafe { GlobalMemoryStatusEx(&mut status) } != 0 {
            return Some(status.ullTotalPhys);
        }
    }
    None
}

/// Too little memory for it to read without the PC slowing down to a crawl.
pub fn short_of_memory(memory: Option<u64>) -> bool {
    memory.is_some_and(|memory| memory < 2 * MEMORY - MEMORY / 4)
}

/// Takes away an installation that never ended, if one was left.
pub fn forget_unfinished(profile: &Path) {
    let unfinished = unfinished(profile);
    if unfinished.exists() {
        let _ = std::fs::remove_dir_all(unfinished);
    }
}

pub fn installed(profile: &Path) -> Option<u64> {
    let marker = fs::read(folder(profile).join(MARKER)).ok()?;
    let marker: Value = serde_json::from_slice(&marker).ok()?;
    marker["bytes"].as_u64()
}

/// Takes it away, and what was left of an installation given up.
pub fn remove(profile: &Path) -> Result<(), String> {
    for place in [unfinished(profile), folder(profile)] {
        match fs::remove_dir_all(&place) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return Err(format!("PP-StructureV3 n'a pas pu être supprimé : {error}."));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Why the installation stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Halt {
    Stopped,
    Failed(String),
}

impl From<io::Error> for Halt {
    fn from(error: io::Error) -> Halt {
        Halt::Failed(format!("Un fichier n'a pas pu être écrit : {error}."))
    }
}

type Done<T> = Result<T, Halt>;

/// Installs it all, telling how far it is. Returns what it takes on the disk. Whatever stops it
/// leaves nothing: neither a half installation nor its downloads.
pub fn install(
    profile: &Path,
    code: &Path,
    sources: &Sources,
    stop: &Stop,
    tell: &dyn Fn(Progress),
) -> Done<u64> {
    let (place, end) = (unfinished(profile), folder(profile));
    let _ = fs::remove_dir_all(&place);
    if let Some(free) = free(profile).filter(|free| *free < ROOM) {
        return Err(Halt::Failed(format!(
            "Il faut environ {} libres sur le disque, il n'en reste que {}.",
            gigabytes(ROOM),
            gigabytes(free)
        )));
    }
    let made = (|| {
        fs::create_dir_all(&place)?;
        let size = build(&place, code, sources, stop, tell)?;
        let _ = fs::remove_dir_all(&end);
        fs::rename(&place, &end)?;
        Ok(size)
    })();
    if made.is_err() {
        let _ = fs::remove_dir_all(&place);
    }
    made
}

fn build(place: &Path, code: &Path, sources: &Sources, stop: &Stop, tell: &dyn Fn(Progress)) -> Done<u64> {
    let downloads = place.join("telechargements");
    fs::create_dir_all(&downloads)?;

    // Python, unpacked, and told where its packages are: the embedded one reads no other setting.
    let python = place.join("python");
    let both = PYTHON.size + PIP.size;
    let archive = downloads.join("python.zip");
    fetch(&sources.python, &PYTHON, &archive, stop, &|done| {
        tell(Progress { step: Step::Python, share: share(Step::Python, done as f64 / both as f64) });
    })?;
    unpack(&archive, &python)?;
    fs::write(python.join("python312._pth"), "python312.zip\n.\nLib\\site-packages\nimport site\n")?;
    let pip = downloads.join("pip.pyz");
    fetch(&sources.pip, &PIP, &pip, stop, &|done| {
        let done = PYTHON.size + done;
        tell(Progress { step: Step::Python, share: share(Step::Python, done as f64 / both as f64) });
    })?;

    // The packages, each only as the list pins it.
    let requirements = code.join(REQUIREMENTS);
    let wanted = fs::read_to_string(&requirements)
        .map_err(|_| Halt::Failed("La liste des paquets de PP-StructureV3 est introuvable.".into()))?;
    let count = wanted.lines().filter(|line| line.contains("--hash=sha256:")).count().max(1);
    let executable = python.join("python.exe");
    let mut command = Command::new(&executable);
    command.arg("-I").arg("-u").arg(&pip).arg("install");
    command.args(["--disable-pip-version-check", "--no-warn-script-location", "--no-input"]);
    command.args(["--require-hashes", "--no-deps", "--only-binary=:all:", "--progress-bar", "off"]);
    command.arg("--no-cache-dir").arg("--target").arg(python.join("Lib").join("site-packages"));
    command.arg("-r").arg(&requirements);
    if let Some(wheels) = &sources.wheels {
        command.arg("--no-index").arg("--find-links").arg(wheels);
    }
    let collected = Arc::new(AtomicU64::new(0));
    let counted = collected.clone();
    run(
        command,
        stop,
        Some(Box::new(move |line: &str| {
            if line.starts_with("Collecting ") || line.starts_with("Processing ") {
                counted.fetch_add(1, Ordering::SeqCst);
            }
        })),
        &|| {
            let done = collected.load(Ordering::SeqCst) as f64 / count as f64;
            // Unpacking after the last one comes takes a while too.
            tell(Progress { step: Step::Packages, share: share(Step::Packages, done * 0.9) });
        },
    )
    .map_err(|halt| failed(halt, "Les paquets de PP-StructureV3 n'ont pas pu être installés"))?;

    // The models, brought by paddlex from the servers of PaddlePaddle as it reads a first page.
    let models = place.join("modeles");
    let unpacked = models.join(MODEL_FOLDER);
    if let Some(from) = &sources.models {
        copy(from, &unpacked)?;
    }
    let mut command = Command::new(&executable);
    command.arg("-I").arg("-u").arg(code.join(SCRIPT)).arg("--prepare");
    command.env("PADDLE_PDX_CACHE_HOME", &models).env("PADDLE_PDX_MODEL_SOURCE", "bos");
    let watched = models.clone();
    run(command, stop, None, &|| {
        let done = weight(&watched) as f64 / MODELS as f64;
        tell(Progress { step: Step::Models, share: share(Step::Models, done.min(0.99)) });
    })
    .map_err(|halt| failed(halt, "Les modèles de PP-StructureV3 n'ont pas pu être téléchargés"))?;

    // Only the files that were tried.
    let manifest = fs::read(code.join(MANIFEST))
        .map_err(|_| Halt::Failed("La liste des modèles de PP-StructureV3 est introuvable.".into()))?;
    let manifest: Value = serde_json::from_slice(&manifest)
        .map_err(|_| Halt::Failed("La liste des modèles de PP-StructureV3 est illisible.".into()))?;
    check(&unpacked, &manifest, stop, &|done| {
        tell(Progress { step: Step::Check, share: share(Step::Check, done) });
    })?;

    for spent in [downloads, models.join("temp"), models.join("locks"), models.join("func_ret")] {
        let _ = fs::remove_dir_all(spent);
    }
    let size = weight(place);
    let marker = json!({
        "schemaVersion": "pp-structure-install.v1",
        "python": "3.12.10",
        "paddleocr": "3.5.0",
        "paddlepaddle": "3.2.2",
        "bytes": size,
    });
    fs::write(place.join(MARKER), serde_json::to_vec_pretty(&marker).unwrap_or_default())?;
    tell(Progress { step: Step::Check, share: 1.0 });
    Ok(size)
}

fn failed(halt: Halt, what: &str) -> Halt {
    match halt {
        Halt::Stopped => Halt::Stopped,
        Halt::Failed(why) => Halt::Failed(format!("{what} : {why}")),
    }
}

/// Downloads to `to`, and keeps it only if it is exactly what was tried.
fn fetch(from: &str, wanted: &Fetch, to: &Path, stop: &Stop, tell: &dyn Fn(u64)) -> Done<()> {
    let refused =
        || Halt::Failed(format!("Le fichier téléchargé de {} n'est pas celui attendu.", host(from)));
    let mut hash = Sha256::new();
    let mut out = File::create(to)?;
    let mut done = 0u64;
    let mut copy_from = |reader: &mut dyn Read| -> Done<()> {
        let mut buffer = vec![0; 1 << 16];
        let mut told = Instant::now();
        loop {
            if stop() {
                return Err(Halt::Stopped);
            }
            let read = reader.read(&mut buffer).map_err(|_| unreached(from))?;
            if read == 0 {
                return Ok(());
            }
            done += read as u64;
            // A file that grows past its size is not the one expected: no need to wait for its end.
            if done > wanted.size {
                return Err(refused());
            }
            hash.update(&buffer[..read]);
            out.write_all(&buffer[..read])?;
            if told.elapsed() > Duration::from_millis(150) {
                tell(done);
                told = Instant::now();
            }
        }
    };
    if from.starts_with("https://") {
        let wire = Wire { stop: stop.clone(), patience: Duration::from_secs(60) };
        let answer = wire.ask(from, &[], None).map_err(|fault| match fault {
            crate::ai::wire::Fault::Stopped => Halt::Stopped,
            _ => unreached(from),
        })?;
        if answer.status() != 200 {
            return Err(unreached(from));
        }
        copy_from(&mut answer.into_body().into_reader())?;
    } else {
        copy_from(&mut File::open(from).map_err(|_| unreached(from))?)?;
    }
    out.flush()?;
    let print: String = hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    if done != wanted.size || print != wanted.sha256 {
        return Err(refused());
    }
    tell(done);
    Ok(())
}

fn host(address: &str) -> String {
    let host = crate::ai::wire::host(address);
    if host.is_empty() { "ce fichier".into() } else { host }
}

fn unreached(address: &str) -> Halt {
    Halt::Failed(format!("{} ne répond pas : vérifie ta connexion à Internet.", host(address)))
}

/// Unpacks an archive whose names stay within `to`.
fn unpack(archive: &Path, to: &Path) -> Done<()> {
    let broken = || Halt::Failed("L'archive de Python est illisible.".into());
    let opened = crate::zip::Archive::open(archive, 10_000).map_err(|_| broken())?;
    for entry in &opened.entries {
        let name = Path::new(&entry.name);
        let inside = name.components().all(|part| matches!(part, Component::Normal(_)));
        if !inside {
            return Err(broken());
        }
        let target = to.join(name);
        if entry.directory() {
            fs::create_dir_all(&target)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut reader = opened.read(entry).map_err(|_| broken())?;
        io::copy(&mut reader, &mut File::create(&target)?).map_err(|_| broken())?;
    }
    Ok(())
}

/// What a line of a program's output is told to.
type Listen = Box<dyn FnMut(&str) + Send>;

/// Runs a program of the installation to its end, without a window, telling meanwhile; stopped as
/// soon as nobody wants it any more.
fn run(mut command: Command, stop: &Stop, mut listen: Option<Listen>, tell: &dyn Fn()) -> Done<()> {
    // Nothing set on this computer for Python or pip changes what is installed.
    for (name, _) in std::env::vars_os() {
        let name = name.to_string_lossy().to_uppercase();
        if name.starts_with("PIP_") || name.starts_with("PYTHON") {
            command.env_remove(&name);
        }
    }
    command.env("PIP_CONFIG_FILE", "NUL").env("PYTHONIOENCODING", "utf-8");
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child: Child =
        command.spawn().map_err(|error| Halt::Failed(format!("Python ne démarre pas : {error}.")))?;
    let out = child.stdout.take();
    let reading = std::thread::spawn(move || {
        let mut last = String::new();
        for line in out.map(BufReader::new).into_iter().flat_map(BufRead::lines).map_while(Result::ok) {
            if let Some(listen) = &mut listen {
                listen(&line);
            }
            if !line.trim().is_empty() {
                last = line;
            }
        }
        last
    });
    let err = child.stderr.take();
    let complaining = std::thread::spawn(move || {
        let mut said = String::new();
        if let Some(mut err) = err {
            let _ = err.read_to_string(&mut said);
        }
        said
    });
    let status = loop {
        if stop() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Halt::Stopped);
        }
        if let Some(status) = child.try_wait()? {
            break status;
        }
        tell();
        std::thread::sleep(Duration::from_millis(200));
    };
    let last = reading.join().unwrap_or_default();
    let said = complaining.join().unwrap_or_default();
    // The script of the models says on its last line whether it went well.
    let answered: Option<Value> = serde_json::from_str(&last).ok();
    let refused = answered.as_ref().is_some_and(|answer| answer["ok"] == json!(false));
    if status.success() && !refused {
        return Ok(());
    }
    let why = answered
        .and_then(|answer| answer["error"].as_str().map(String::from))
        .or_else(|| said.lines().rev().find(|line| !line.trim().is_empty()).map(String::from))
        .unwrap_or_else(|| format!("le programme s'est arrêté ({status})"));
    Err(Halt::Failed(why.chars().take(300).collect()))
}

/// Copies a folder, for the models given at hand.
fn copy(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// What a folder holds, in bytes.
fn weight(folder: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(folder) else { return 0 };
    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => weight(&entry.path()),
            Ok(_) => entry.metadata().map_or(0, |meta| meta.len()),
            Err(_) => 0,
        })
        .sum()
}

/// Each model file, as its list says it must be.
fn check(models: &Path, manifest: &Value, stop: &Stop, tell: &dyn Fn(f64)) -> Done<()> {
    let listed = manifest["models"].as_object().cloned().unwrap_or_default();
    let total = manifest["bytes"].as_u64().unwrap_or(MODELS).max(1);
    let wrong = |name: &str| Halt::Failed(format!("Le modèle {name} téléchargé n'est pas celui attendu."));
    let mut done = 0u64;
    let mut told = Instant::now();
    for (model, files) in &listed {
        for (name, wanted) in files.as_object().into_iter().flatten() {
            let path = models.join(model).join(name);
            let size = fs::metadata(&path).map(|meta| meta.len()).map_err(|_| wrong(model))?;
            if Some(size) != wanted["size"].as_u64() {
                return Err(wrong(model));
            }
            let mut file = File::open(&path).map_err(|_| wrong(model))?;
            let mut hash = Sha256::new();
            let mut buffer = vec![0; 1 << 20];
            loop {
                if stop() {
                    return Err(Halt::Stopped);
                }
                let read = file.read(&mut buffer).map_err(|_| wrong(model))?;
                if read == 0 {
                    break;
                }
                hash.update(&buffer[..read]);
                done += read as u64;
                if told.elapsed() > Duration::from_millis(150) {
                    tell(done as f64 / total as f64);
                    told = Instant::now();
                }
            }
            let print: String = hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
            if Some(print.as_str()) != wanted["sha256"].as_str() {
                return Err(wrong(model));
            }
        }
    }
    if listed.is_empty() {
        return Err(Halt::Failed("La liste des modèles de PP-StructureV3 est vide.".into()));
    }
    Ok(())
}

fn free(profile: &Path) -> Option<u64> {
    let mut place = profile.to_path_buf();
    // The profile may not be there yet: its disk is the one of the first folder that is.
    while !place.exists() {
        place = place.parent()?.to_path_buf();
    }
    crate::store::disk(&place).map(|(free, _)| free)
}

/// As Windows counts them, in its own word.
pub fn gigabytes(bytes: u64) -> String {
    format!("{:.1} Go", bytes as f64 / 1_073_741_824.0).replace('.', ",")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn never() -> Stop {
        Arc::new(|| false)
    }

    fn folder_for(name: &str) -> PathBuf {
        let place = std::env::temp_dir().join(format!("quicknote-structure-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&place);
        fs::create_dir_all(&place).unwrap();
        place
    }

    fn sha(bytes: &[u8]) -> String {
        Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn a_download_is_kept_only_if_it_is_the_one_tried() {
        let place = folder_for("fetch");
        let (good, bad) = (place.join("bon"), place.join("mauvais"));
        fs::write(&good, b"python").unwrap();
        fs::write(&bad, b"pythoN").unwrap();
        let hashed = sha(b"python");
        let leaked: &'static str = Box::leak(hashed.into_boxed_str());
        let wanted = Fetch { address: "", sha256: leaked, size: 6 };
        let to = place.join("copie");
        assert_eq!(fetch(&good.to_string_lossy(), &wanted, &to, &never(), &|_| {}), Ok(()));
        let refused = fetch(&bad.to_string_lossy(), &wanted, &to, &never(), &|_| {});
        assert!(matches!(refused, Err(Halt::Failed(why)) if why.contains("n'est pas celui attendu")));
        let longer = Fetch { size: 5, ..wanted };
        assert!(fetch(&good.to_string_lossy(), &longer, &to, &never(), &|_| {}).is_err(), "too long");
        let stopped = fetch(&good.to_string_lossy(), &wanted, &to, &(Arc::new(|| true) as Stop), &|_| {});
        assert_eq!(stopped, Err(Halt::Stopped));
        let _ = fs::remove_dir_all(place);
    }

    #[test]
    fn an_archive_cannot_write_outside_its_folder() {
        let place = folder_for("unpack");
        let (good, bad) = (place.join("bon.zip"), place.join("mauvais.zip"));
        crate::zip::write(&good, &[("python.exe", crate::zip::Source::Bytes(b"MZ"))]).unwrap();
        crate::zip::write(&bad, &[("../dehors.txt", crate::zip::Source::Bytes(b"non"))]).unwrap();
        unpack(&good, &place.join("python")).unwrap();
        assert_eq!(fs::read(place.join("python/python.exe")).unwrap(), b"MZ");
        assert!(unpack(&bad, &place.join("autre")).is_err());
        assert!(!place.join("dehors.txt").exists());
        let _ = fs::remove_dir_all(place);
    }

    #[test]
    fn the_models_are_checked_file_by_file() {
        let place = folder_for("check");
        fs::create_dir_all(place.join("PP-LCNet/sub")).unwrap();
        fs::write(place.join("PP-LCNet/sub/inference.yml"), b"model").unwrap();
        let manifest = json!({ "bytes": 5, "models": { "PP-LCNet": {
            "sub/inference.yml": { "size": 5, "sha256": sha(b"model") } } } });
        assert_eq!(check(&place, &manifest, &never(), &|_| {}), Ok(()));
        fs::write(place.join("PP-LCNet/sub/inference.yml"), b"modeL").unwrap();
        assert!(check(&place, &manifest, &never(), &|_| {}).is_err(), "changed");
        fs::remove_file(place.join("PP-LCNet/sub/inference.yml")).unwrap();
        assert!(check(&place, &manifest, &never(), &|_| {}).is_err(), "missing");
        assert!(check(&place, &json!({ "models": {} }), &never(), &|_| {}).is_err(), "empty");
        let _ = fs::remove_dir_all(place);
    }

    #[test]
    fn a_pc_of_eight_gigabytes_or_less_is_warned() {
        let gigabytes = |n: u64| Some(n << 30);
        assert!(short_of_memory(gigabytes(4)));
        assert!(short_of_memory(gigabytes(8)), "Windows and the rest take the other half");
        assert!(short_of_memory(Some(77 * (1 << 30) / 10)), "8 Go less what the screen takes");
        assert!(!short_of_memory(gigabytes(16)));
        assert!(!short_of_memory(None), "unknown, nothing is said");
        assert!(memory().is_some_and(|memory| memory > 1 << 30), "Windows tells it here");
    }

    #[test]
    fn the_shipped_lists_pin_everything() {
        let code = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let wanted = fs::read_to_string(code.join(REQUIREMENTS)).unwrap();
        let pinned: Vec<&str> =
            wanted.lines().filter(|line| !line.is_empty() && !line.starts_with('#')).collect();
        assert!(pinned.len() > 50);
        assert!(
            pinned.iter().all(|line| line.contains("==") && line.contains("--hash=sha256:")),
            "{pinned:?}"
        );
        for named in ["paddlepaddle==3.2.2 ", "paddleocr==3.5.0 ", "tokenizers==0."] {
            assert!(pinned.iter().any(|line| line.starts_with(named)), "{named}");
        }
        let manifest: Value = serde_json::from_slice(&fs::read(code.join(MANIFEST)).unwrap()).unwrap();
        let models = manifest["models"].as_object().unwrap();
        for model in ["latin_PP-OCRv5_mobile_rec", "PP-DocLayout_plus-L", "PP-FormulaNet_plus-L"] {
            assert!(models.contains_key(model), "{model}");
        }
        let bytes: u64 = models
            .values()
            .flat_map(|files| files.as_object().unwrap().values())
            .map(|file| file["size"].as_u64().unwrap())
            .sum();
        assert_eq!(Some(bytes), manifest["bytes"].as_u64());
        assert!(bytes.abs_diff(MODELS) < MODELS / 50, "MODELS is {bytes}");
    }

    #[test]
    fn the_whole_goes_forward_step_by_step() {
        assert_eq!(share(Step::Python, 0.0), 0.0);
        assert!(share(Step::Packages, 0.0) < share(Step::Packages, 1.0));
        assert!((share(Step::Packages, 1.0) - share(Step::Models, 0.0)).abs() < 1e-6);
        assert!((share(Step::Check, 1.0) - 1.0).abs() < 1e-6);
        assert_eq!([gigabytes(DOWNLOAD), gigabytes(DISK)], ["1,9 Go", "2,7 Go"]);
    }

    #[test]
    fn nothing_is_left_of_an_installation_given_up() {
        let profile = folder_for("given-up");
        let sources =
            Sources { python: profile.join("absent.zip").to_string_lossy().into(), ..Sources::default() };
        let code = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let halted = install(&profile, code, &sources, &never(), &|_| {});
        assert!(matches!(halted, Err(Halt::Failed(_))), "{halted:?}");
        assert!(!unfinished(&profile).exists() && !folder(&profile).exists());
        assert_eq!(installed(&profile), None);
        fs::create_dir_all(folder(&profile)).unwrap();
        fs::write(folder(&profile).join(MARKER), br#"{"bytes": 12}"#).unwrap();
        assert_eq!(installed(&profile), Some(12));
        remove(&profile).unwrap();
        assert_eq!(installed(&profile), None);
        let _ = fs::remove_dir_all(profile);
    }
}
