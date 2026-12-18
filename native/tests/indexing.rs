//! A document made ready to be looked for here: its passages, their figures, its notions and their
//! states, and nothing asked again that did not change. Ollama is played by the test.

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::Profile;
use cpui::Waker;
use quicknote_native::ai::wire::Stop;
use quicknote_native::api::{Ask, Desk, Event};
use quicknote_native::reading::{Stage, Work};
use quicknote_native::search::figures::Ollama;
use quicknote_native::store::Store;
use rusqlite::Connection;
use serde_json::{Value, json};

/// What the played Ollama does.
#[derive(Default)]
struct Played {
    /// Whether it has the small AI, refuses the figures, or says nothing that can be read.
    missing: Mutex<bool>,
    refusing: Mutex<bool>,
    figures: AtomicUsize,
    texts: AtomicUsize,
    pulls: AtomicUsize,
}

/// Figures of a text that only depend on it, with all their decimals.
fn figures_of(said: &str) -> Vec<f64> {
    let hash = quicknote_native::sha1::digest(said.as_bytes());
    hash[..7].iter().map(|byte| (f64::from(*byte) - 127.5) / 37.3).collect()
}

fn ollama() -> (String, Arc<Played>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let played = Arc::new(Played::default());
    let shared = played.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let played = shared.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                reader.read_line(&mut first).unwrap();
                let mut length = 0;
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).unwrap();
                    if header.trim().is_empty() {
                        break;
                    }
                    if let Some(value) = header.to_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let body: Value = serde_json::from_slice(&body).unwrap_or_default();
                let path = first.split(' ').nth(1).unwrap_or_default().to_string();
                let (status, said) = match path.as_str() {
                    "/api/tags" if *played.missing.lock().unwrap() => {
                        (200, json!({ "models": [{ "name": "autre" }] }))
                    }
                    "/api/tags" => {
                        (200, json!({ "models": [{ "name": "llama3" }, { "model": "all-minilm:latest" }] }))
                    }
                    "/api/pull" => {
                        played.pulls.fetch_add(1, Ordering::SeqCst);
                        *played.missing.lock().unwrap() = false;
                        (200, json!({ "status": "success" }))
                    }
                    "/api/embed" if *played.refusing.lock().unwrap() => {
                        (500, json!({ "error": "modèle surchargé" }))
                    }
                    "/api/embed" => {
                        played.figures.fetch_add(1, Ordering::SeqCst);
                        let texts = body["input"].as_array().cloned().unwrap_or_default();
                        played.texts.fetch_add(texts.len(), Ordering::SeqCst);
                        let all: Vec<Vec<f64>> =
                            texts.iter().map(|said| figures_of(said.as_str().unwrap())).collect();
                        (200, json!({ "model": "all-minilm", "embeddings": all }))
                    }
                    _ => (404, json!({ "error": "not found" })),
                };
                let said = said.to_string();
                let mut stream = stream;
                let head = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    said.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(said.as_bytes());
            });
        }
    });
    (address, played)
}

/// Every row of what making ready writes, less the instants, each value with its kind.
fn rows(profile: &Profile) -> Vec<(String, Vec<String>)> {
    let database = Connection::open(profile.path().join("data/quicknote.db")).unwrap();
    let tables = [
        "rag_chunks",
        "rag_index_state",
        "curriculum_nodes",
        "curriculum_node_sources",
        "curriculum_assertions",
        "curriculum_projection_state",
    ];
    tables
        .iter()
        .map(|table| {
            let mut columns = database.prepare(&format!("PRAGMA table_info({table})")).unwrap();
            let columns: Vec<String> =
                columns.query_map([], |row| row.get(1)).unwrap().map(Result::unwrap).collect();
            let shown: Vec<String> = columns
                .iter()
                .filter(|name| !["created_at", "updated_at"].contains(&name.as_str()))
                .map(|name| format!("typeof({name}) || ':' || quote({name})"))
                .collect();
            let find = format!("SELECT {} FROM {table} ORDER BY 1", shown.join(" || ' | ' || "));
            let mut find = database.prepare(&find).unwrap();
            let all = find.query_map([], |row| row.get(0)).unwrap().map(Result::unwrap).collect();
            (table.to_string(), all)
        })
        .collect()
}

fn documents(profile: &Profile) -> Vec<String> {
    let database = Connection::open(profile.path().join("data/quicknote.db")).unwrap();
    let mut find = database.prepare("SELECT id FROM documents ORDER BY created_at, id").unwrap();
    find.query_map([], |row| row.get(0)).unwrap().map(Result::unwrap).collect()
}

fn here(profile: &Profile, address: &str, documents: &[String], force: bool) -> Vec<Value> {
    let store = Store::open(profile.path()).unwrap();
    let stop: Stop = Arc::new(|| false);
    let ollama = Ollama::new(address, &stop);
    let mut figures = |texts: &[String]| ollama.figures(texts);
    documents.iter().map(|document| store.make_ready(document, "all-minilm", &mut figures, force)).collect()
}

#[test]
fn a_document_is_made_ready_once() {
    let (address, played) = ollama();
    let profile = Profile::seeded("indexing", 0);
    // A sheet with its sources and a page read by the computer.
    profile.sheet_and_photo();
    let documents = documents(&profile);
    assert!(documents.len() >= 4, "{documents:?}");
    let told = here(&profile, &address, &documents, true);
    assert!(played.figures.load(Ordering::SeqCst) > 0);
    assert!(told.iter().all(|said| said["skipped"] != true), "{told:?}");
    let rows_before = rows(&profile);
    assert!(rows_before[0].1.len() >= documents.len(), "passages were filed");
    assert!(rows_before[2].1.len() > documents.len(), "notions were drawn");

    // Made ready again, nothing that did not change is asked again.
    let before = played.texts.load(Ordering::SeqCst);
    let again = here(&profile, &address, &documents, false);
    assert_eq!(played.texts.load(Ordering::SeqCst), before);
    assert!(
        again.iter().all(|said| said["skipped"] == true && said["curriculum"]["skipped"] == true),
        "{again:?}"
    );
    assert_eq!(rows(&profile), rows_before);
}

#[test]
fn the_search_is_brought_up_to_date_here_when_asked() {
    let (address, played) = ollama();
    let profile = Profile::seeded("indexing-asked", 0);
    let mut place = profile.place();
    place.settings.push(("OLLAMA_EMBEDDING_BASE_URL", address));
    let desk = Desk::open(place, Waker::new(|| ()));
    let document = documents(&profile)[0].clone();
    let state = || {
        let database = Connection::open(profile.path().join("data/quicknote.db")).unwrap();
        let state = "SELECT status, coalesce(error_code, '') FROM rag_index_state WHERE document_id = ?";
        database.query_row(state, [&document], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
    };
    let asked = |ticket: u64| {
        desk.ask(Ask::Work(ticket, Work::Reindex(document.clone())));
        let (mut going, begun) = (false, Instant::now());
        loop {
            match desk.next() {
                Some(Event::Work(told, Stage::Going(..))) if told == ticket => going = true,
                Some(Event::Work(told, stage)) if told == ticket => return (going, stage),
                Some(_) => {}
                None => std::thread::sleep(Duration::from_millis(10)),
            }
            assert!(begun.elapsed() < Duration::from_secs(60), "the search never ended");
        }
    };

    // Without the small AI, which the tests never let Ollama fetch: it is not said to be done.
    *played.missing.lock().unwrap() = true;
    let (going, stage) = asked(1);
    let Stage::Failed(None, trouble) = stage else { panic!("{stage:?}") };
    assert!(going && trouble.text.contains("all-minilm"), "{trouble:?}");
    assert_eq!(state().unwrap(), ("failed".into(), "RAG_EMBEDDING_MODEL_MISSING".into()));
    assert_eq!(played.pulls.load(Ordering::SeqCst), 0);
    let store = Store::open(profile.path()).unwrap();
    let shown = || store.reading(&document).unwrap();
    assert_eq!(shown().document.rag_status.as_deref(), Some("failed"), "to be asked again");

    *played.missing.lock().unwrap() = false;
    let (_, stage) = asked(2);
    assert!(matches!(stage, Stage::Done { .. }), "{stage:?}");
    assert_eq!(state().unwrap(), ("indexed".into(), String::new()));
    assert!(played.figures.load(Ordering::SeqCst) > 0);
    assert_eq!((shown().document.rag_status.as_deref(), shown().rag_last_error), (Some("indexed"), None));

    // Given up before it began.
    desk.give_up(3);
    assert!(matches!(asked(3).1, Stage::Cancelled));
}
