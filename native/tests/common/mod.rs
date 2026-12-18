//! The window without a window: drawn in memory, driven as a person does.
#![allow(dead_code)] // Each test file uses its own part.

mod made;
pub mod played;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpui::accesskit::{Action, Node};
use cpui::{Context, Key, Offscreen};
use quicknote_native::app::{QuickNote, Screen};
use quicknote_native::controls::Switches;
use quicknote_native::quiz::Quiz;
use quicknote_native::server::Place;
use quicknote_native::study::Study;
use quicknote_native::{look, sample};
use rusqlite::{Connection, types::ValueRef};
use serde_json::{Value, json};

pub const SIZE: (f32, f32) = (1320.0, 830.0);

pub struct Window {
    pub app: QuickNote,
    pub context: Context,
    pub target: Offscreen,
    pub frames: Vec<Duration>,
    /// The file dialog asked for and not answered yet.
    pub dialog: Option<cpui::Id>,
}

impl Window {
    pub fn open(place: Option<Place>, animations: bool, scale: f32, size: (f32, f32)) -> Window {
        let screen = if place.is_some() { Screen::Courses } else { sample::screen() };
        Window::open_on(screen, place, animations, scale, size)
    }

    pub fn open_on(
        screen: Screen,
        place: Option<Place>,
        animations: bool,
        scale: f32,
        size: (f32, f32),
    ) -> Window {
        let mut window = Window::bare(screen, place, animations, scale, size);
        window.settle();
        window
    }

    /// Before anything was drawn: what it waits for is not there yet.
    pub fn bare(
        screen: Screen,
        place: Option<Place>,
        animations: bool,
        scale: f32,
        size: (f32, f32),
    ) -> Window {
        let mut app = QuickNote::new(place, screen, sample::photograph().unwrap());
        app.held = Switches { animations, ..Switches::default() };
        let target = Offscreen::with_fonts(size.0, size.1, scale, &look::fonts()).unwrap();
        let context = Context::new(look::theme(animations));
        Window { app, context, target, frames: Vec::new(), dialog: None }
    }

    pub fn study(&mut self) -> &mut Study {
        self.app.study().expect("a session is open")
    }

    pub fn quiz(&mut self) -> &mut Quiz {
        self.app.quiz().expect("a quiz is open")
    }

    pub fn frame(&mut self) -> bool {
        let begun = Instant::now();
        let out = self.context.frame(&mut self.target, &mut self.app);
        self.frames.push(begun.elapsed());
        if let Some((id, _)) = out.file_dialog {
            self.dialog = Some(id);
        }
        out.repaint
    }

    pub fn settle(&mut self) {
        for i in 0..400 {
            let again = self.frame();
            // The sea arrives from its own thread.
            std::thread::sleep(Duration::from_millis(if i < 3 { 50 } else { 4 }));
            if !again && i > 3 {
                break;
            }
        }
    }

    /// Draws until `what` holds, which the server may take a moment to bring.
    pub fn wait(&mut self, name: &str, what: impl Fn(&mut QuickNote) -> bool) {
        let begun = Instant::now();
        while !what(&mut self.app) {
            assert!(begun.elapsed() < Duration::from_secs(40), "still waiting for {name}");
            self.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
        self.settle();
    }

    pub fn press(&mut self, key: Key) {
        self.context.input.keys.push(key);
        self.frame();
    }

    pub fn type_text(&mut self, text: &str) {
        self.context.input.text.push_str(text);
        self.frame();
    }

    pub fn point(&mut self, at: (f32, f32)) {
        self.context.input.pointer = Some(at);
        self.frame();
        self.settle();
    }

    pub fn click(&mut self, at: (f32, f32)) {
        self.context.input.pointer = Some(at);
        self.frame();
        self.context.input.pressed = true;
        self.frame();
        self.context.input.released = true;
        self.frame();
        self.settle();
    }

    /// The middle of the control named `name`, or else of the text that says it.
    pub fn find(&self, name: &str) -> Option<(f32, f32)> {
        let tree = self.context.accessibility();
        let named = || tree.nodes.iter().filter(|(_, node)| node.label().or(node.value()) == Some(name));
        let node = named()
            .find(|(_, node)| node.supports_action(Action::Click) || node.supports_action(Action::SetValue))
            .or_else(|| named().next());
        let bounds = node.and_then(|(_, node)| node.bounds())?;
        Some((((bounds.x0 + bounds.x1) / 2.0) as f32, ((bounds.y0 + bounds.y1) / 2.0) as f32))
    }

    /// The same for the last control of that name: a dialog comes after what it is over.
    pub fn find_last(&self, name: &str) -> Option<(f32, f32)> {
        let tree = self.context.accessibility();
        let named = |node: &Node| node.label() == Some(name) && node.supports_action(Action::Click);
        let (_, node) = tree.nodes.iter().rev().find(|(_, node)| named(node))?;
        let bounds = node.bounds()?;
        Some((((bounds.x0 + bounds.x1) / 2.0) as f32, ((bounds.y0 + bounds.y1) / 2.0) as f32))
    }

    pub fn names(&self) -> Vec<String> {
        let tree = self.context.accessibility();
        tree.nodes.iter().filter_map(|(_, node)| node.label().or(node.value()).map(String::from)).collect()
    }

    pub fn click_on(&mut self, name: &str) {
        let Some(at) = self.find(name) else { panic!("no « {name} » among {:#?}", self.names()) };
        self.click(at);
    }

    /// How light the window is at a point, from 0 to 255.
    pub fn light(&self, (x, y): (f32, f32)) -> u32 {
        let shot = self.target.snapshot();
        let p = shot.pixels[y as usize * shot.width as usize + x as usize];
        ((p >> 16 & 0xff) + (p >> 8 & 0xff) + (p & 0xff)) / 3
    }

    /// With `CAPTURES=<folder>`, keeps a picture of the window.
    pub fn capture(&self, name: &str) {
        let Ok(folder) = std::env::var("CAPTURES") else { return };
        let shot = self.target.snapshot();
        let header = format!("P6\n{} {}\n255\n", shot.width, shot.height);
        let mut out = header.into_bytes();
        out.extend(shot.pixels.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
        std::fs::write(format!("{folder}/{name}.ppm"), out).unwrap();
    }
}

/// A folder of made-up documents, gone with the test.
pub struct Profile(PathBuf);

impl Profile {
    /// A folder with nothing in it yet.
    pub fn empty(name: &str) -> Profile {
        let folder = std::env::temp_dir().join(format!("quicknote-native-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        Profile(folder)
    }

    pub fn seeded(name: &str, more: usize) -> Profile {
        let folder = std::env::temp_dir().join(format!("quicknote-native-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let profile = Profile(folder);
        profile.seed(more);
        profile
    }

    /// The same folder a second time.
    pub fn copy(&self, name: &str) -> Profile {
        fn copy(from: &Path, to: &Path) {
            std::fs::create_dir_all(to).unwrap();
            for entry in std::fs::read_dir(from).unwrap().map(Result::unwrap) {
                let to = to.join(entry.file_name());
                if entry.file_type().unwrap().is_dir() {
                    copy(&entry.path(), &to);
                } else {
                    std::fs::copy(entry.path(), to).unwrap();
                }
            }
        }
        let folder = std::env::temp_dir().join(format!("quicknote-native-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        copy(&self.0, &folder);
        Profile(folder)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn place(&self) -> Place {
        // Away from Ollama, whether or not it runs on this computer, and without the keys this
        // folder may hold for development: no test ever speaks to a real AI.
        let off = ["QUICKNOTE_RAG_STARTUP_REINDEX", "OLLAMA_EMBEDDING_AUTO_PULL"];
        let keys = ["GEMINI_API_KEY", "OPENAI_API_KEY", "OPENCODE_API_KEY", "NVIDIA_NIM_API_KEY"];
        let mut settings: Vec<_> = off.map(|name| (name, "false".to_string())).into();
        settings.extend(keys.map(|name| (name, String::new())));
        // The figures of the search too: a port where nothing answers, unless a test plays Ollama.
        settings.push(("OLLAMA_EMBEDDING_BASE_URL", "http://127.0.0.1:9".into()));
        // PDFs are read by the program, not by the tests that run it.
        settings.push(("QUICKNOTE_PDF_READER", env!("CARGO_BIN_EXE_quicknote-native").into()));
        Place { code: root(), profile: self.0.clone(), settings }
    }

    /// The same, with an AI played by the test.
    pub fn place_with(&self, ai: &Ai) -> Place {
        self.ai(&ai.address);
        let mut place = self.place();
        place.settings.push(("OLLAMA_BASE_URL", ai.address.clone()));
        place
    }

    /// Has the database refuse every setting from now on, as a full disk would.
    pub fn refuse_settings(&self) {
        let database = rusqlite::Connection::open(self.0.join("data/quicknote.db")).unwrap();
        let refuse = "CREATE TRIGGER refuse BEFORE INSERT ON settings
            BEGIN SELECT RAISE(ABORT, 'le disque est plein'); END";
        database.execute_batch(refuse).unwrap();
    }
}

/// Without the instants, nor the names drawn at random.
fn faceless(value: &Value) -> Value {
    let text = value.to_string();
    let mut out = String::new();
    let mut rest = text.as_str();
    while let Some(c) = rest.chars().next() {
        let hex = |text: &str| text.len() == 8 && text.bytes().all(|byte| byte.is_ascii_hexdigit());
        let name = |long: usize| rest.get(long - 8..long).is_some_and(hex);
        let length = if rest.starts_with("study-1") && name(28) {
            out.push_str("[session]");
            28
        } else if rest.starts_with("evt-1") && name(31) {
            out.push_str("[event]");
            31
        } else if rest.get(..24).is_some_and(|at| at.ends_with('Z') && at.parse::<jiff::Timestamp>().is_ok())
        {
            out.push_str("[instant]");
            24
        } else {
            out.push(c);
            c.len_utf8()
        };
        rest = &rest[length..];
    }
    serde_json::from_str(&out).unwrap()
}

/// All that a table of this folder holds, without them either.
pub fn rows(profile: &Profile, table: &str, order: &str) -> Vec<Value> {
    let database = Connection::open(profile.path().join("data/quicknote.db")).unwrap();
    let mut find = database.prepare(&format!("SELECT * FROM {table} ORDER BY {order}")).unwrap();
    let names: Vec<String> = find.column_names().into_iter().map(String::from).collect();
    let read = |row: &rusqlite::Row<'_>| {
        let mut kept = json!({});
        for (at, name) in names.iter().enumerate() {
            kept[name] = match row.get_ref(at)? {
                ValueRef::Null => Value::Null,
                ValueRef::Integer(number) => json!(number),
                ValueRef::Real(number) => json!(number),
                ValueRef::Text(text) if name.ends_with("_json") => serde_json::from_slice(text).unwrap(),
                ValueRef::Text(text) => json!(String::from_utf8_lossy(text)),
                ValueRef::Blob(_) => panic!("no such thing in {table}"),
            };
        }
        Ok(faceless(&kept))
    };
    find.query_map([], read).unwrap().collect::<Result<_, _>>().unwrap()
}

/// An AI that writes made-up questions, on this computer alone.
pub struct Ai {
    pub address: String,
    pub plays: Arc<Plays>,
}

/// What it does next, and what it was asked.
#[derive(Default)]
pub struct Plays {
    /// In milliseconds.
    pub slow: AtomicU64,
    pub fails: AtomicBool,
    /// The keys it was shown, in the order they came.
    pub keys: Mutex<Vec<String>>,
    /// How many times it was asked for its models.
    pub listed: AtomicU64,
    /// What it answers in the chat, word by word, and how long it takes for each in milliseconds.
    pub says: Mutex<String>,
    pub pace: AtomicU64,
    /// The questions it was asked to write so far.
    pub asked: Mutex<Vec<String>>,
    /// What its questions are about, when not derivatives.
    pub about: Mutex<String>,
    /// What it answers word for word, when not questions of its own.
    pub replies: Mutex<String>,
}

impl Ai {
    pub fn new() -> Ai {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let plays = Arc::new(Plays::default());
        let shared = plays.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let plays = shared.clone();
                std::thread::spawn(move || plays.answer(stream));
            }
        });
        Ai { address, plays }
    }

    pub fn asked(&self) -> usize {
        self.plays.asked.lock().unwrap().len()
    }
}

impl Plays {
    fn answer(&self, mut stream: TcpStream) -> Option<()> {
        let mut reader = BufReader::new(stream.try_clone().ok()?);
        let (mut first, mut length) = (String::new(), 0);
        reader.read_line(&mut first).ok()?;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).ok()?;
            if line.trim().is_empty() {
                break;
            }
            if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                length = value.trim().parse().ok()?;
            }
            if line.to_lowercase().starts_with("authorization:") {
                self.keys.lock().unwrap().push(line[14..].trim().to_string());
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).ok()?;
        let body = String::from_utf8(body).ok()?;
        let chat = first.starts_with("POST /api/chat ");
        if chat && body.contains(r#""stream":true"#) && !self.fails.load(Ordering::SeqCst) {
            self.asked.lock().unwrap().push(body);
            return self.speak(stream);
        }
        let (status, answer) = if chat && body.contains(r#""messages":[]"#) {
            // Only to have the model loaded.
            (200, json!({ "model": "factice", "done": true }))
        } else if chat {
            let call = {
                let mut asked = self.asked.lock().unwrap();
                asked.push(body.clone());
                asked.len()
            };
            std::thread::sleep(Duration::from_millis(self.slow.load(Ordering::SeqCst)));
            let reply = self.replies.lock().unwrap().clone();
            match self.fails.load(Ordering::SeqCst) {
                true => (500, json!({ "error": "panne factice" })),
                false if !reply.is_empty() => {
                    let message = json!({ "role": "assistant", "content": reply });
                    (200, json!({ "model": "factice", "message": message, "done": true }))
                }
                false => (200, written(call, body.contains("correctChoiceId"), &self.about.lock().unwrap())),
            }
        } else if first.starts_with("GET /api/tags ") {
            self.listed.fetch_add(1, Ordering::SeqCst);
            (
                200,
                json!({ "models": [{ "name": "factice" }, { "name": "autre:3b" }, { "name": "nomic-embed-text" }] }),
            )
        } else if first.starts_with("POST /api/show ") {
            let info = json!({ "general.architecture": "factice", "factice.context_length": 8192 });
            (200, json!({ "model_info": info }))
        } else if first.starts_with("GET /v1/models ") {
            self.listed.fetch_add(1, Ordering::SeqCst);
            (200, json!({ "data": [{ "id": "factice-1" }, { "id": "factice-2" }, { "id": "whisper-1" }] }))
        } else if first.starts_with("POST /v1/") {
            let refused = !self.keys.lock().unwrap().last().is_some_and(|key| key.ends_with("cle-inventee"));
            let call = {
                let mut asked = self.asked.lock().unwrap();
                asked.push(body.clone());
                asked.len()
            };
            let text = match body.contains("Réponds exactement par OK") {
                true => "OK".to_string(),
                false => {
                    let said = written(call, body.contains("correctChoiceId"), &self.about.lock().unwrap());
                    said["message"]["content"].as_str().unwrap().to_string()
                }
            };
            match refused {
                true => (401, json!({ "error": { "message": "bad key" } })),
                false if first.starts_with("POST /v1/responses ") => {
                    let content = json!([{ "type": "output_text", "text": text }]);
                    let output = json!([{ "type": "message", "role": "assistant", "content": content }]);
                    (200, json!({ "id": "r", "status": "completed", "output_text": text, "output": output }))
                }
                false => {
                    let message = json!({ "role": "assistant", "content": text });
                    (200, json!({ "choices": [{ "message": message, "finish_reason": "stop" }] }))
                }
            }
        } else {
            (404, json!({ "error": "rien ici" }))
        };
        let answer = answer.to_string();
        write!(
            stream,
            "HTTP/1.1 {status} -\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
            answer.len()
        )
        .ok()
    }
}

impl Plays {
    /// As Ollama does: one line for each word, then one that says it is over.
    fn speak(&self, mut stream: TcpStream) -> Option<()> {
        let head = "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nConnection: close\r\n\r\n";
        stream.write_all(head.as_bytes()).ok()?;
        let says = self.says.lock().unwrap().clone();
        for word in says.split_inclusive(' ') {
            std::thread::sleep(Duration::from_millis(self.pace.load(Ordering::SeqCst)));
            let message = json!({ "role": "assistant", "content": word });
            writeln!(stream, "{}", json!({ "model": "factice", "message": message, "done": false })).ok()?;
        }
        let message = json!({ "role": "assistant", "content": "" });
        let last = json!({
            "model": "factice", "message": message, "done": true, "done_reason": "stop",
            "prompt_eval_count": 3000, "eval_count": 200,
        });
        writeln!(stream, "{last}").ok()
    }
}

/// Three questions, or three cards, that say which call of the AI they come from.
fn written(call: usize, quiz: bool, about: &str) -> serde_json::Value {
    // In words too: questions that differ only by their numbers are the same question.
    const SAID: [&str; 10] = ["zéro", "un", "deux", "trois", "quatre", "cinq", "six", "sept", "huit", "neuf"];
    let items: Vec<_> = (1..=3)
        .map(|n| match quiz {
            true => json!({
                "question": match about {
                    "" => format!(
                        "Question factice {call}.{n} : quelle est la dérivée de $x^{n}$, série {} {} ?",
                        SAID[call % 10],
                        SAID[n]
                    ),
                    about => format!(
                        "Question factice {call}.{n} : quel est le rôle de {about}, série {} {} ?",
                        SAID[call % 10],
                        SAID[n]
                    ),
                },
                "choices": [
                    { "id": "a", "text": format!("Fausse {call}.{n} a") },
                    { "id": "b", "text": format!("Bonne {call}.{n}") },
                    { "id": "c", "text": format!("Fausse {call}.{n} c") },
                    { "id": "d", "text": format!("Fausse {call}.{n} d") },
                ],
                "correctChoiceId": "b",
                "explanation": match about {
                    "" => format!("Explication factice {call}.{n}."),
                    about => format!("Explication factice {call}.{n} sur {about}."),
                },
            }),
            false => json!({
                "front": format!("Recto factice {call}.{n}"),
                "back": format!("Verso factice {call}.{n}"),
                "takeaway": "À retenir.",
            }),
        })
        .collect();
    let text = json!({ "items": items }).to_string();
    json!({ "model": "factice", "message": { "role": "assistant", "content": text }, "done": true })
}

impl Drop for Profile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

/// A file of so many pages, each with its lines.
pub fn pdf(pages: &[&[&str]]) -> Vec<u8> {
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        String::new(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
    ];
    let mut kids = Vec::new();
    for lines in pages {
        let text: String = lines.iter().map(|line| format!("({line}) Tj 0 -28 Td ")).collect();
        let content = format!("BT /F1 18 Tf 72 760 Td {text}ET");
        objects.push(format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()));
        let content = objects.len();
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents {content} 0 R \
             /Resources << /Font << /F1 3 0 R >> >> >>"
        ));
        kids.push(format!("{} 0 R", objects.len()));
    }
    objects[1] = format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), kids.len());
    let (mut out, mut places) = (String::from("%PDF-1.4\n"), Vec::new());
    for (i, object) in objects.iter().enumerate() {
        places.push(out.len());
        out += &format!("{} 0 obj\n{object}\nendobj\n", i + 1);
    }
    let table = out.len();
    out += &format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    places.iter().for_each(|place| out += &format!("{place:010} 00000 n \n"));
    let root = format!("<< /Size {} /Root 1 0 R >>", objects.len() + 1);
    out += &format!("trailer\n{root}\nstartxref\n{table}\n%%EOF\n");
    out.into_bytes()
}

pub const SENTENCES: [&[&str]; 3] = [
    &["Premiere page : la cellule", "La cellule est la plus petite unite du vivant.", "Elle a une membrane."],
    &[
        "Deuxieme page : le noyau",
        "Le noyau contient l'ADN de la cellule.",
        "Il est entoure d'une enveloppe.",
    ],
    &[
        "Troisieme page : la mitose",
        "La mitose donne deux cellules identiques.",
        "Elle compte quatre phases.",
    ],
];

/// Gemini played on this computer: what it answers is chosen from what it is asked, and the number
/// of the question. Each question is kept, with the model it was asked of.
pub struct Gemini {
    pub address: String,
    pub asked: Arc<Mutex<Vec<(String, Value)>>>,
}

impl Gemini {
    pub fn answering(answer: impl Fn(&Value, usize) -> (u16, Value) + Send + 'static) -> Gemini {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/v1beta/models", listener.local_addr().unwrap());
        let asked: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
        let kept = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let (mut first, mut long) = (String::new(), 0);
                reader.read_line(&mut first).unwrap_or_default();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or_default() == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                        long = value.trim().parse().unwrap_or_default();
                    }
                }
                let mut body = vec![0; long];
                if reader.read_exact(&mut body).is_err() {
                    continue;
                }
                let body: Value = serde_json::from_slice(&body).unwrap_or_default();
                // POST /v1beta/models/{model}:generateContent HTTP/1.1
                let path = first.split(' ').nth(1).unwrap_or_default();
                let model = path.rsplit('/').next().unwrap_or_default().split(':').next().unwrap_or_default();
                let at = {
                    let mut asked = kept.lock().unwrap();
                    asked.push((model.replace("%2F", "/"), body.clone()));
                    asked.len()
                };
                let (status, said) = answer(&body, at);
                let said = said.to_string();
                let mut stream = stream;
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{said}",
                    said.len()
                );
            }
        });
        Gemini { address, asked }
    }

    /// What Gemini says when it read.
    pub fn said(text: &str) -> (u16, Value) {
        (200, json!({ "candidates": [{ "content": { "parts": [{ "text": text }] } }] }))
    }

    /// Gives this folder a Gemini key, as Paramètres keeps it, with a master key kept there first.
    pub fn key(profile: &Profile) {
        use quicknote_native::vault;
        if vault::open(profile.path()).is_none() {
            let master = [17u8; vault::SIZE];
            vault::keep(profile.path(), &vault::seal(&master).unwrap()).unwrap();
        }
        let master = vault::open(profile.path()).expect("the master key");
        let sealed = quicknote_native::vault::write(&master, "cle-de-test").unwrap();
        let database = Connection::open(profile.path().join("data/quicknote.db")).unwrap();
        let put = "INSERT OR REPLACE INTO secrets(key, encrypted_value, updated_at) VALUES ('ai.geminiApiKey', ?, '')";
        database.execute(put, [sealed]).unwrap();
    }
}
