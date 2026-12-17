//! An AI played by the test: it says what it is told to, and remembers what it was asked.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// What one connection answers, and how long it keeps the last of it.
#[derive(Clone)]
pub struct Line {
    pub status: u16,
    pub kind: &'static str,
    pub text: String,
    /// The connection is dropped in the middle.
    pub breaks: bool,
    pub waits: Duration,
}

pub fn whole(status: u16, body: Value) -> Line {
    let (kind, waits) = ("application/json", Duration::ZERO);
    Line { status, kind, text: body.to_string(), breaks: false, waits }
}

pub fn events(data: &[Value]) -> Line {
    let text = data.iter().map(|data| format!("data: {data}\r\n\r\n")).collect();
    Line { kind: "text/event-stream", text, ..whole(200, Value::Null) }
}

/// With the name of each, as those who use it send it.
pub fn named(data: &[Value]) -> Line {
    let each = |data: &Value| format!("event: {}\ndata: {data}\n\n", data["type"].as_str().unwrap());
    Line { text: data.iter().map(each).collect(), ..events(&[]) }
}

pub fn rows(data: &[Value]) -> Line {
    let text = data.iter().map(|data| format!("{data}\n")).collect();
    Line { kind: "application/x-ndjson", text, ..whole(200, Value::Null) }
}

/// An AI that says what it is told to, and remembers what it was asked.
pub struct Played {
    pub address: String,
    pub asked: Arc<Mutex<Vec<Value>>>,
    pub lines: Arc<Mutex<VecDeque<Line>>>,
    /// Someone left before the end.
    pub left: Arc<AtomicBool>,
}

impl Played {
    pub fn new(lines: &[Line]) -> Played {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (asked, left) = (Arc::default(), Arc::new(AtomicBool::new(false)));
        let lines = Arc::new(Mutex::new(VecDeque::from(lines.to_vec())));
        let played = Played { address, asked, lines, left };
        let (asked, lines, left) = (played.asked.clone(), played.lines.clone(), played.left.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if Played::answer(stream, &asked, &lines).is_none() {
                    left.store(true, Ordering::SeqCst);
                }
            }
        });
        played
    }

    fn answer(mut stream: TcpStream, asked: &Mutex<Vec<Value>>, lines: &Mutex<VecDeque<Line>>) -> Option<()> {
        let mut reader = BufReader::new(stream.try_clone().ok()?);
        let (mut first, mut length, mut keys) = (String::new(), 0, Vec::new());
        reader.read_line(&mut first).ok()?;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).ok()?;
            let Some((name, value)) = line.trim().split_once(": ") else { break };
            match name.to_lowercase().as_str() {
                "content-length" => length = value.parse().ok()?,
                "authorization" | "x-api-key" | "x-goog-api-key" | "anthropic-version" => {
                    keys.push(format!("{}: {value}", name.to_lowercase()));
                }
                _ => {}
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).ok()?;
        keys.sort();
        let body: Value = serde_json::from_slice(&body).unwrap_or_default();
        let path = first.trim_end_matches("HTTP/1.1\r\n").trim();
        asked.lock().unwrap().push(json!({ "path": path, "keys": keys, "body": body }));
        let gone = || whole(500, json!({ "error": "rien de prévu" }));
        let line = lines.lock().unwrap().pop_front().unwrap_or_else(gone);
        let (text, length) = match line.breaks {
            true => (&line.text[..], line.text.len() + 100),
            false => (&line.text[..], line.text.len()),
        };
        let Line { status, kind, .. } = line;
        write!(
            stream,
            "HTTP/1.1 {status} -\r\nContent-Type: {kind}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{text}"
        )
        .ok()?;
        let begun = Instant::now();
        while begun.elapsed() < line.waits {
            // Nothing is read again: either silence, or the end.
            stream.set_read_timeout(Some(Duration::from_millis(20))).ok()?;
            match reader.read(&mut [0]) {
                Ok(0) => return None,
                Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => return None,
                _ => {}
            }
        }
        Some(())
    }

    pub fn asked(&self) -> Vec<Value> {
        self.asked.lock().unwrap().clone()
    }
}
