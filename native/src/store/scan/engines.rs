//! The engines that read pictures, each a program apart: the OCR of Windows, which is this program
//! started again, and PP-StructureV3 once installed, with a Python of its own. What they answer is
//! put in the shape the server's engines gave, and each page judged as the server judged it.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use crate::store::loose::{amount, figure, length, text, trim, truthy};
use crate::store::number;
use crate::store::quality::evaluate;

/// Why an engine gave nothing: what the server kept of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Fault {
    pub code: String,
    pub message: String,
}

impl Fault {
    pub fn new(code: &str, message: &str) -> Fault {
        Fault { code: code.into(), message: message.into() }
    }

    pub fn cancelled(&self) -> bool {
        self.code == CANCELLED
    }
}

pub const CANCELLED: &str = "OCR_CANCELLED";

/// PP-StructureV3 as it was installed from Paramètres.
#[derive(Debug, Clone)]
pub struct Structure {
    pub python: PathBuf,
    pub script: PathBuf,
    pub models: PathBuf,
    pub marker: PathBuf,
}

impl Structure {
    /// Where it is when installed in that folder, to be read by that script.
    pub fn in_folder(folder: &Path, script: PathBuf) -> Structure {
        Structure {
            python: folder.join("python").join("python.exe"),
            script,
            models: folder.join("modeles"),
            marker: folder.join("installation.json"),
        }
    }

    /// Only once its installation ended, the last thing written being its marker.
    pub fn ready(&self) -> bool {
        cfg!(windows) && self.marker.exists() && self.python.exists() && self.script.exists()
    }
}

#[derive(Debug, Clone)]
pub enum Engine {
    Windows(PathBuf),
    Structure(Structure),
}

impl Engine {
    pub fn id(&self) -> &'static str {
        match self {
            Engine::Windows(_) => "windows-ocr",
            Engine::Structure(_) => "pp-structure",
        }
    }

    pub fn ready(&self) -> bool {
        match self {
            Engine::Windows(program) => cfg!(windows) && program.exists(),
            Engine::Structure(structure) => structure.ready(),
        }
    }
}

/// What an engine is asked to read.
pub struct Asked<'a> {
    pub file: &'a Path,
    pub work: &'a Path,
    /// The pages, all of them when none.
    pub pages: &'a [u64],
    pub page_count: usize,
    pub timeout: Duration,
    pub stop: &'a dyn Fn() -> bool,
}

/// PP-StructureV3 takes a while to load its models, and a page with formulas a minute or more on a
/// small PC: what is given to the other engines would end a scan of a few pages halfway.
const STARTUP: Duration = Duration::from_secs(2 * 60);
const PER_PAGE: Duration = Duration::from_secs(5 * 60);
const LONGEST: Duration = Duration::from_secs(3 * 60 * 60);

/// Reads with this engine: its pages, judged.
pub fn read(engine: &Engine, asked: &Asked<'_>) -> Result<Value, Fault> {
    if (asked.stop)() {
        return Err(Fault::new(CANCELLED, "OCR cancelled."));
    }
    let file = absolute(asked.file);
    let pages = asked.pages.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
    match engine {
        Engine::Windows(program) => {
            let mut command = Command::new(program);
            command.arg("--lire-image").arg(&file).arg("--travail").arg(absolute(asked.work));
            if !pages.is_empty() {
                command.arg("--pages").arg(&pages);
            }
            let said = run(command, asked.timeout, asked.stop).map_err(|ended| match ended {
                Ended::Stopped => Fault::new(CANCELLED, "OCR cancelled."),
                Ended::Late => Fault::new("OCR_TIMEOUT", "Windows OCR took too long."),
                Ended::Unstarted => Fault::new("OCR_WINDOWS_UNAVAILABLE", "Windows OCR could not start."),
            })?;
            let parsed = serde_json::from_str::<Value>(trim(&String::from_utf8_lossy(&said)))
                .ok()
                .map(as_javascript)
                .filter(Value::is_object)
                .ok_or_else(|| Fault::new("OCR_ENGINE_FAILED", "Windows OCR gave no answer."))?;
            refusal(&parsed, "Windows OCR failed.")?;
            Ok(judged(normalized(&parsed, "windows-ocr")))
        }
        Engine::Structure(structure) => {
            let mut command = Command::new(&structure.python);
            command.arg("-I").arg(&structure.script).arg(&file).arg("--work-dir").arg(absolute(asked.work));
            if !pages.is_empty() {
                command.arg("--pages").arg(&pages);
            }
            // Nothing is fetched while reading: the models were all brought at installation.
            command.env_clear();
            for name in ["SYSTEMROOT", "TEMP", "TMP"] {
                command.env(name, std::env::var_os(name).unwrap_or_default());
            }
            command
                .env("PYTHONIOENCODING", "utf-8")
                .env("PADDLE_PDX_CACHE_HOME", &structure.models)
                .env("PADDLE_PDX_DISABLE_MODEL_SOURCE_CHECK", "True")
                .env("HF_HUB_OFFLINE", "1")
                .env("QUICKNOTE_OCR_OFFLINE", "1");
            let count = if asked.pages.is_empty() { asked.page_count.max(1) } else { asked.pages.len() };
            let timeout = LONGEST.min(asked.timeout.max(STARTUP + PER_PAGE * count as u32));
            let said = run(command, timeout, asked.stop).map_err(|ended| match ended {
                Ended::Stopped => Fault::new(CANCELLED, "OCR cancelled."),
                Ended::Late => Fault::new("OCR_TIMEOUT", "PP-StructureV3 took too long."),
                Ended::Unstarted => {
                    Fault::new("OCR_PP_STRUCTURE_NOT_INSTALLED", "PP-StructureV3 could not start.")
                }
            })?;
            let said = String::from_utf8_lossy(&said);
            let last = trim(&said).split('\n').next_back().unwrap_or_default().trim_end_matches('\r');
            let parsed = serde_json::from_str::<Value>(last)
                .ok()
                .map(as_javascript)
                .filter(Value::is_object)
                .ok_or_else(|| Fault::new("OCR_ENGINE_FAILED", "PP-StructureV3 gave no answer."))?;
            refusal(&parsed, "PP-StructureV3 failed.")?;
            let mut read = normalized(&parsed, "pp-structure");
            // Its pages are laid out already: their tables and formulas are kept as written.
            for page in read["pages"].as_array_mut().into_iter().flatten() {
                page["layoutType"] = json!("structured");
            }
            Ok(judged(read))
        }
    }
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// An answer that says why it read nothing, other than finding no text.
fn refusal(parsed: &Value, otherwise: &str) -> Result<(), Fault> {
    let code = text(&parsed["code"]);
    if parsed["ok"] == false && !code.is_empty() && code != "OCR_NO_USABLE_TEXT" {
        let said = text(&parsed["error"]);
        return Err(Fault { code, message: if said.is_empty() { otherwise.into() } else { said } });
    }
    Ok(())
}

/// `String(value)`, for what is there.
fn written(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Number(_) if value.as_f64() == Some(0.0) => "0".into(),
        Value::Bool(false) => "false".into(),
        Value::Object(_) => "[object Object]".into(),
        Value::Array(items) => items.iter().map(written).collect::<Vec<_>>().join(","),
        value => text(value),
    }
}

/// `String(first ?? second ?? "")`.
fn first_of(first: &Value, second: &Value) -> String {
    if first.is_null() { written(second) } else { written(first) }
}

/// `Number.isFinite(Number(value)) ? Number(value) : null` for that field.
fn counted(object: &Value, field: &str) -> Value {
    figure(object, field).map_or(Value::Null, number)
}

fn with(object: &Value, fields: Value) -> Value {
    let mut kept: Map<String, Value> = object.as_object().cloned().unwrap_or_default();
    kept.extend(fields.as_object().cloned().unwrap_or_default());
    Value::Object(kept)
}

fn block(block: &Value, page: f64, engine: &str) -> Value {
    let engine_ = if truthy(&block["engine"]) { written(&block["engine"]) } else { engine.to_string() };
    let provenance = match block["provenance"].as_array() {
        Some(provenance) => provenance.iter().map(|item| json!(written(item))).collect(),
        None => vec![json!(engine_)],
    };
    let alternatives: Vec<Value> = block["alternatives"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|alternative| {
            let engine = if truthy(&alternative["engine"]) {
                json!(written(&alternative["engine"]))
            } else {
                Value::Null
            };
            with(
                alternative,
                json!({
                    "text": trim(&text(&alternative["text"])),
                    "score": counted(alternative, "score"),
                    "engine": engine,
                }),
            )
        })
        .filter(|alternative| alternative["text"] != "")
        .collect();
    let page = amount(&block["pageNumber"]).filter(|number| *number != 0.0).unwrap_or(page).max(1.0);
    with(
        block,
        json!({
            "text": trim(&text(&block["text"])),
            "rawText": trim(&first_of(&block["rawText"], &block["text"])),
            "normalizedText": trim(&first_of(&block["normalizedText"], &block["text"])),
            "score": counted(block, "score"),
            "box": if block["box"].is_array() { block["box"].clone() } else { Value::Null },
            "pageNumber": number(page),
            "engine": engine_,
            "provenance": provenance,
            "alternatives": alternatives,
        }),
    )
}

fn page(page: &Value, at: usize, engine: &str) -> Value {
    let given = (at + 1) as f64;
    let number_ = amount(&page["pageNumber"]).filter(|number| *number != 0.0).unwrap_or(given).max(1.0);
    let blocks: Vec<Value> = page["blocks"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|one| block(one, number_, engine))
        .filter(|block| block["text"] != "" || !block["box"].is_null())
        .collect();
    let said = text(&page["text"]);
    let lines = || blocks.iter().map(|block| text(&block["text"])).collect::<Vec<_>>().join("\n");
    let said = trim(&if said.is_empty() { lines() } else { said }).to_string();
    let engine_ = if truthy(&page["engine"]) { written(&page["engine"]) } else { engine.to_string() };
    let method = ["extractionMethod", "engine"].iter().map(|field| &page[*field]).find(|value| truthy(value));
    let method = method.map_or(engine.to_string(), written);
    let rotation = figure(page, "rotation").map_or(json!(0), number);
    with(
        page,
        json!({
            "pageNumber": number(number_),
            "text": said,
            "textLength": length(&said),
            "blocks": blocks,
            "confidence": counted(page, "confidence"),
            "engine": engine_,
            "extractionMethod": method,
            "imageWidth": counted(page, "imageWidth"),
            "imageHeight": counted(page, "imageHeight"),
            "rotation": rotation,
        }),
    )
}

/// What an engine answered, in the shape the server gave to all of them.
pub fn normalized(result: &Value, engine: &str) -> Value {
    let pages: Vec<Value> = result["pages"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(at, one)| page(one, at, engine))
        .collect();
    let texts: Vec<String> =
        pages.iter().map(|page| text(&page["text"])).filter(|said| !said.is_empty()).collect();
    let said = text(&result["text"]);
    let said = trim(&if said.is_empty() { texts.join("\n\n") } else { said }).to_string();
    let count = (pages.len() as f64)
        .max(if truthy(&result["pageCount"]) {
            amount(&result["pageCount"]).unwrap_or(f64::NAN)
        } else {
            0.0
        })
        .max(if said.is_empty() { 0.0 } else { 1.0 });
    let blocks: Vec<Value> =
        pages.iter().flat_map(|page| page["blocks"].as_array().cloned().unwrap_or_default()).collect();
    let some_blocks =
        pages.iter().any(|page| page["blocks"].as_array().is_some_and(|blocks| !blocks.is_empty()));
    let code = if truthy(&result["code"]) {
        result["code"].clone()
    } else if said.is_empty() {
        json!("OCR_NO_USABLE_TEXT")
    } else {
        Value::Null
    };
    let lasted =
        if truthy(&result["durationMs"]) { amount(&result["durationMs"]).unwrap_or(0.0) } else { 0.0 };
    with(
        result,
        json!({
            "ok": result["ok"] != false && (!said.is_empty() || some_blocks),
            "code": code,
            "engine": if truthy(&result["engine"]) { written(&result["engine"]) } else { engine.to_string() },
            "offline": result["offline"] != false,
            "text": said,
            "blocks": blocks,
            "pages": pages,
            "pageCount": number(count),
            "durationMs": number(crate::store::loose::round(lasted).max(0.0)),
        }),
    )
}

/// The text of a page on its plain lines: a table or a formula written out would look like
/// suspicious characters.
fn plain_lines(page: &Value) -> String {
    let lines: Vec<String> = page["blocks"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|block| trim(&text(&block["text"])).to_string())
        .filter(|line| !line.is_empty())
        .collect();
    if lines.is_empty() { text(&page["text"]) } else { lines.join("\n") }
}

/// Each page judged as the Paddle script judged its own: engines that say nothing of how good a
/// page is would see each of them taken for weak.
pub fn judged(mut result: Value) -> Value {
    for page in result["pages"].as_array_mut().into_iter().flatten() {
        let quality = evaluate(&plain_lines(page), figure(page, "confidence").unwrap_or(0.0));
        page["score"] = quality["score"].clone();
        page["level"] = quality["level"].clone();
        page["warnings"] = quality["warnings"].clone();
    }
    result
}

/// Why a program gave no answer.
#[derive(Debug, PartialEq)]
enum Ended {
    Stopped,
    Late,
    Unstarted,
}

/// What the program wrote, once it ended by itself. It is stopped when nobody waits any more,
/// when it takes too long, and with this program whatever ends it.
/// The numbers of an answer as JavaScript reads them: `60.0` is the whole number `60`.
fn as_javascript(value: Value) -> Value {
    match value {
        Value::Number(figure) if figure.is_f64() => figure.as_f64().map_or(Value::Null, crate::store::number),
        Value::Array(items) => Value::Array(items.into_iter().map(as_javascript).collect()),
        Value::Object(fields) => {
            Value::Object(fields.into_iter().map(|(name, value)| (name, as_javascript(value))).collect())
        }
        value => value,
    }
}

fn run(mut command: Command, timeout: Duration, stop: &dyn Fn() -> bool) -> Result<Vec<u8>, Ended> {
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().map_err(|_| Ended::Unstarted)?;
    let bound = bound(&child);
    let mut output = child.stdout.take().ok_or(Ended::Unstarted)?;
    let collector = std::thread::spawn(move || {
        let mut said = Vec::new();
        let _ = output.read_to_end(&mut said);
        said
    });
    let begun = Instant::now();
    let ended = loop {
        match child.try_wait() {
            Ok(Some(_)) => break None,
            Ok(None) if stop() => break Some(Ended::Stopped),
            Ok(None) if begun.elapsed() > timeout => break Some(Ended::Late),
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(_) => break Some(Ended::Unstarted),
        }
    };
    if let Some(ended) = ended {
        let _ = child.kill();
        let _ = child.wait();
        // With the programs it started, which may still hold what it writes to.
        drop(bound);
        let _ = collector.join();
        return Err(ended);
    }
    collector.join().map_err(|_| Ended::Unstarted)
}

/// Ties a program to this one: Windows ends it when this one ends, even when it is killed.
#[cfg(windows)]
fn bound(child: &std::process::Child) -> Option<Bound> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    // SAFETY: a job of its own, given a limit of the size it says, then the program while it runs;
    // the job is closed once, when it is let go.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return None;
        }
        let bound = Bound(job);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
        let limited =
            SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size);
        if limited == 0 || AssignProcessToJobObject(job, child.as_raw_handle()) == 0 {
            return None;
        }
        Some(bound)
    }
}

#[cfg(not(windows))]
fn bound(_: &std::process::Child) -> Option<()> {
    None
}

#[cfg(windows)]
struct Bound(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for Bound {
    fn drop(&mut self) {
        // SAFETY: the job made above, closed here alone.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_without_score_is_judged_on_its_lines() {
        let read =
            json!({ "pages": [{ "text": "", "blocks": [{ "text": " Bonjour ", "box": [0, 0, 5, 5] }] }] });
        let read = judged(normalized(&read, "windows-ocr"));
        let page = &read["pages"][0];
        assert_eq!(page["text"], "Bonjour");
        assert_eq!(page["blocks"][0]["provenance"], json!(["windows-ocr"]));
        assert_eq!(page["blocks"][0]["score"], Value::Null);
        assert_eq!(page["level"], "weak");
        assert_eq!(read["code"], Value::Null);
        assert_eq!(read["pageCount"], json!(1));
    }

    #[test]
    fn a_program_too_long_is_stopped() {
        let mut command = Command::new("cmd");
        command.args(["/C", "ping -n 30 127.0.0.1 > nul"]);
        let begun = Instant::now();
        assert_eq!(run(command, Duration::from_millis(300), &|| false), Err(Ended::Late));
        assert!(begun.elapsed() < Duration::from_secs(10));
        let mut command = Command::new("cmd");
        command.args(["/C", "echo ok"]);
        assert_eq!(
            trim(&String::from_utf8(run(command, Duration::from_secs(20), &|| false).unwrap()).unwrap()),
            "ok"
        );
    }
}
