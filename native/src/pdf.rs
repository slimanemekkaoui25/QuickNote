//! The text of a PDF, read by PDFium, the reader of Chrome.
//!
//! PDFium is a library of its own, `pdfium.dll`. It reads files that come from anywhere, in code
//! that is not Rust: it runs in a process of its own, this program started again with
//! [`READING`], which a broken or hostile file can only bring down with itself.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// What the program is started with to read a PDF given on its input, with the library after it.
pub const READING: &str = "--lire-pdf";

/// How long a PDF may take to be read.
const PATIENCE: Duration = Duration::from_secs(60);

/// What PDFium read, page by page, or why it could not.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Reading {
    Pages(Vec<String>),
    /// Protected by a password.
    Locked,
    /// Not a PDF it can open.
    Unreadable,
}

/// Where `pdfium.dll` is: where it was told, beside the program, in `native/runtime` of the
/// project, else in an older Python of the project, which brings one.
pub fn library(told: Option<PathBuf>, code: &Path) -> Option<PathBuf> {
    const NAME: &str = "pdfium.dll";
    let within = ["Lib", "site-packages", "pypdfium2_raw", NAME];
    let beside = std::env::current_exe().ok().and_then(|program| Some(program.parent()?.join(NAME)));
    let runtime = std::env::var_os("QUICKNOTE_OCR_RUNTIME_DIR").map(PathBuf::from);
    let runtime =
        runtime.map(|folder| within.iter().fold(folder.join("python"), |path, part| path.join(part)));
    let ours = [".ocr-runtime-package/python", ".ocr-runtime-build/python", ".venv-paddleocr"]
        .map(|folder| within.iter().fold(code.join(folder), |path, part| path.join(part)));
    // Kept in the project for development and packaging; not in Git.
    let kept = code.join("native").join("runtime").join(NAME);
    told.into_iter()
        .chain(beside)
        .chain(runtime)
        .chain([kept])
        .chain(ours)
        .find(|path| path.is_absolute() && path.is_file())
}

/// Reads this PDF with that library, from `program` started again. Nothing when it could not be
/// asked, crashed or took too long; `stop` gives up at once.
pub fn read(program: &Path, library: &Path, pdf: &[u8], stop: &dyn Fn() -> bool) -> Option<Reading> {
    let mut command = Command::new(program);
    command.arg(READING).arg(library);
    serde_json::from_slice(&apart(command, pdf, stop)?).ok()
}

/// A page of this PDF drawn by Windows, `width` pixels wide, as a PNG: from `program` started again,
/// like the reading. Nothing when it has no such page, crashed or took too long.
pub fn draw(program: &Path, pdf: &Path, page: u32, width: u32, stop: &dyn Fn() -> bool) -> Option<Vec<u8>> {
    let mut command = Command::new(program);
    command.arg(crate::ocr::DRAWING).arg(pdf).arg(page.to_string()).arg(width.to_string());
    Some(apart(command, &[], stop)?).filter(|png| png.starts_with(b"\x89PNG"))
}

/// What `command` writes once it ended well, given `input`. Stopped when `stop` says so or after
/// [`PATIENCE`].
fn apart(mut command: Command, input: &[u8], stop: &dyn Fn() -> bool) -> Option<Vec<u8>> {
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().ok()?;
    let mut sent = child.stdin.take()?;
    let given = input.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = sent.write_all(&given);
    });
    let mut output = child.stdout.take()?;
    let collector = std::thread::spawn(move || {
        let mut said = Vec::new();
        let _ = output.read_to_end(&mut said);
        said
    });
    let begun = Instant::now();
    let ended = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if stop() || begun.elapsed() > PATIENCE => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(15)),
            Err(_) => break false,
        }
    };
    let _ = writer.join();
    let said = collector.join().ok()?;
    ended.then_some(said)
}

/// In the process started to read: the PDF on the input, what was read on the output.
pub fn serve(library: &Path) -> std::process::ExitCode {
    let mut pdf = Vec::new();
    if std::io::stdin().read_to_end(&mut pdf).is_err() {
        return std::process::ExitCode::FAILURE;
    }
    let Some(reading) = pdfium::read(library, &pdf) else { return std::process::ExitCode::FAILURE };
    let said = serde_json::to_vec(&reading).unwrap_or_default();
    let mut out = std::io::stdout().lock();
    match out.write_all(&said).and_then(|()| out.flush()) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(_) => std::process::ExitCode::FAILURE,
    }
}

#[cfg(windows)]
mod pdfium {
    use std::ffi::{c_int, c_ulong, c_void};
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LoadLibraryExW,
    };

    use super::Reading;

    type Handle = *mut c_void;

    /// What PDFium says when a password is wanted.
    const LOCKED: c_ulong = 4;
    /// The most characters read from one page.
    const MOST: c_int = 1 << 20;

    /// The functions of the library, found by name.
    struct Pdfium {
        init: unsafe extern "C" fn(),
        destroy: unsafe extern "C" fn(),
        open: unsafe extern "C" fn(*const c_void, c_int, *const i8) -> Handle,
        error: unsafe extern "C" fn() -> c_ulong,
        count: unsafe extern "C" fn(Handle) -> c_int,
        page: unsafe extern "C" fn(Handle, c_int) -> Handle,
        text: unsafe extern "C" fn(Handle) -> Handle,
        characters: unsafe extern "C" fn(Handle) -> c_int,
        read: unsafe extern "C" fn(Handle, c_int, c_int, *mut u16) -> c_int,
        close_text: unsafe extern "C" fn(Handle),
        close_page: unsafe extern "C" fn(Handle),
        close: unsafe extern "C" fn(Handle),
    }

    impl Pdfium {
        /// Loaded from this very file, never looked for elsewhere.
        fn load(library: &Path) -> Option<Pdfium> {
            let wide: Vec<u16> = library.as_os_str().encode_wide().chain([0]).collect();
            let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS;
            // SAFETY: a path ended by a zero, and no handle given.
            let module = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), flags) };
            if module.is_null() {
                return None;
            }
            macro_rules! found {
                ($name:literal, $kind:ty) => {{
                    // SAFETY: a name ended by a zero, in a module that is loaded and stays so.
                    let function = unsafe { GetProcAddress(module, concat!($name, "\0").as_ptr()) }?;
                    // SAFETY: the signature PDFium gives this function in its headers.
                    unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, $kind>(function) }
                }};
            }
            Some(Pdfium {
                init: found!("FPDF_InitLibrary", unsafe extern "C" fn()),
                destroy: found!("FPDF_DestroyLibrary", unsafe extern "C" fn()),
                open: found!(
                    "FPDF_LoadMemDocument",
                    unsafe extern "C" fn(*const c_void, c_int, *const i8) -> Handle
                ),
                error: found!("FPDF_GetLastError", unsafe extern "C" fn() -> c_ulong),
                count: found!("FPDF_GetPageCount", unsafe extern "C" fn(Handle) -> c_int),
                page: found!("FPDF_LoadPage", unsafe extern "C" fn(Handle, c_int) -> Handle),
                text: found!("FPDFText_LoadPage", unsafe extern "C" fn(Handle) -> Handle),
                characters: found!("FPDFText_CountChars", unsafe extern "C" fn(Handle) -> c_int),
                read: found!(
                    "FPDFText_GetText",
                    unsafe extern "C" fn(Handle, c_int, c_int, *mut u16) -> c_int
                ),
                close_text: found!("FPDFText_ClosePage", unsafe extern "C" fn(Handle)),
                close_page: found!("FPDF_ClosePage", unsafe extern "C" fn(Handle)),
                close: found!("FPDF_CloseDocument", unsafe extern "C" fn(Handle)),
            })
        }
    }

    pub fn read(library: &Path, pdf: &[u8]) -> Option<Reading> {
        let pdfium = Pdfium::load(library)?;
        let size = c_int::try_from(pdf.len()).ok()?;
        // SAFETY: the calls PDFium documents, in their order, each thing closed once; the bytes
        // outlive the document, which is closed before they are let go.
        unsafe {
            (pdfium.init)();
            let document = (pdfium.open)(pdf.as_ptr().cast(), size, std::ptr::null());
            if document.is_null() {
                let locked = (pdfium.error)() == LOCKED;
                (pdfium.destroy)();
                return Some(if locked { Reading::Locked } else { Reading::Unreadable });
            }
            let mut pages = Vec::new();
            for at in 0..(pdfium.count)(document).max(0) {
                let page = (pdfium.page)(document, at);
                if page.is_null() {
                    pages.push(String::new());
                    continue;
                }
                let text = (pdfium.text)(page);
                let mut said = String::new();
                if !text.is_null() {
                    let count = (pdfium.characters)(text).clamp(0, MOST);
                    let mut units = vec![0u16; count as usize + 1];
                    let written = (pdfium.read)(text, 0, count, units.as_mut_ptr());
                    // What it wrote ends with a zero.
                    units.truncate((written.max(1) - 1) as usize);
                    said = String::from_utf16_lossy(&units);
                    (pdfium.close_text)(text);
                }
                (pdfium.close_page)(page);
                pages.push(said);
            }
            (pdfium.close)(document);
            (pdfium.destroy)();
            Some(Reading::Pages(pages))
        }
    }
}

#[cfg(not(windows))]
mod pdfium {
    use std::path::Path;

    use super::Reading;

    pub fn read(_library: &Path, _pdf: &[u8]) -> Option<Reading> {
        None
    }
}
