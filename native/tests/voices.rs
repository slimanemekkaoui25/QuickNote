//! The AIs asked from here: the requests sent and what is made of the answers. Every one of them is
//! played by the test.

mod common;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use common::played::{Line, Played, events, rows, whole};
use quicknote_native::ai::wire::Stop;
use quicknote_native::ai::{Heard, Model, Request, Said, Task};
use quicknote_native::api::{Provider, Secret};
use serde_json::json;

fn never() -> Stop {
    Arc::new(|| false)
}

fn request(task: Task) -> Request {
    let messages = vec![
        Said::by_student("  Qu'est-ce qu'une dérivée ?  "),
        Said::by_ai("Une limite."),
        Said::by_student("   "),
        Said::by_student("Laquelle ? « f'(x) »"),
    ];
    let system = " Tu es QuickNote.\n\nSois bref. ".to_string();
    Request { system, messages, temperature: 0.3, most: None, web: false, task }
}

/// What ends a piece is part of the text: the paragraph that follows is another one.
#[test]
fn spaces_at_the_end_of_a_piece_are_kept() {
    let piece = |text: &str| json!({ "candidates": [{ "content": { "parts": [{ "text": text }] } }] });
    let last = json!({ "candidates": [{ "content": { "parts": [{ "text": "texte.\n" }] }, "finishReason": "STOP" }] });
    let played = Played::new(&[events(&[piece("Un titre\n\n"), piece("Un "), last])]);
    let key = Secret("cle-inventee".into());
    let model = Model::new(Provider::Gemini, "g", key, &played.address);
    let reply = model.tell(&request(Task::Conversation), &never(), &mut |_| {}).unwrap();
    assert_eq!(reply.text, "Un titre\n\nUn texte.");
}

/// A stream that stops after its first words, without Gemini saying why, is not kept as the
/// answer: it is asked for again whole, and what was shown is replaced.
#[test]
fn a_gemini_stream_cut_short_is_asked_for_again() {
    let piece = |text: &str| json!({ "candidates": [{ "content": { "parts": [{ "text": text }] } }] });
    let whole_answer = json!({
        "candidates": [{ "content": { "parts": [{ "text": "**Verdict** : Peu rentable." }] }, "finishReason": "STOP" }],
    });
    let played = Played::new(&[events(&[piece("**Verdict")]), whole(200, whole_answer)]);
    let model = Model::new(Provider::Gemini, "g", Secret("cle-inventee".into()), &played.address);
    let mut heard = Vec::new();
    let reply = model
        .tell(&request(Task::Conversation), &never(), &mut |said| {
            heard.push(match said {
                Heard::More(more) => format!("+{more}"),
                Heard::Instead(instead) => format!("={instead}"),
            })
        })
        .unwrap();
    assert_eq!(reply.text, "**Verdict** : Peu rentable.");
    assert_eq!(heard, ["+**Verdict", "=**Verdict** : Peu rentable."]);
}

fn ollama(address: &str) -> Model {
    Model::new(Provider::Ollama, "factice", Secret::default(), address)
}

/// Ollama thinks for as long as someone listens: leaving has to be felt at once.
#[test]
fn nobody_waits_for_an_answer_given_up() {
    let line = json!({ "message": { "content": "La " }, "done": false });
    for begun in [false, true] {
        // Either nothing comes at all, or a word then nothing.
        let text = if begun { format!("{line}\n") } else { String::new() };
        let played = Played::new(&[Line { text, breaks: true, waits: Duration::from_secs(20), ..rows(&[]) }]);
        let given_up = Arc::new(AtomicBool::new(false));
        let (stop, later) = (given_up.clone(), given_up.clone());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            later.store(true, Ordering::SeqCst);
        });
        let from = Instant::now();
        let stop: Stop = Arc::new(move || stop.load(Ordering::SeqCst));
        let reply = ollama(&played.address).tell(&request(Task::Conversation), &stop, &mut |_| {});
        assert_eq!(reply.unwrap_err().code, "AI_REQUEST_ABORTED");
        assert!(from.elapsed() < Duration::from_secs(2), "{:?}", from.elapsed());
        while !played.left.load(Ordering::SeqCst) {
            assert!(from.elapsed() < Duration::from_secs(5), "the AI was not told");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(played.asked().len(), 1, "not asked again");
    }
}

#[test]
fn an_ai_that_says_nothing_is_not_waited_for_without_end() {
    let silent = Line { breaks: true, waits: Duration::from_secs(20), ..rows(&[]) };
    let played = Played::new(&[silent]);
    let model = Model { patience: Duration::from_millis(500), ..ollama(&played.address) };
    let begun = Instant::now();
    let failure = model.ask(&request(Task::Conversation), &never()).unwrap_err();
    assert_eq!((failure.code.as_str(), failure.status), ("OLLAMA_REQUEST_TIMEOUT", 504));
    assert_eq!(failure.provider, "ollama");
    assert!(begun.elapsed() < Duration::from_secs(3));

    // Nobody at that address.
    let failure = ollama("http://127.0.0.1:9").ask(&request(Task::Conversation), &never()).unwrap_err();
    assert_eq!(failure.code, "AI_PROVIDER_UNREACHABLE");
}

/// A key goes nowhere else than where it was told to.
#[test]
fn a_key_does_not_follow_elsewhere() {
    let elsewhere = Played::new(&[]);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let here = format!("http://{}", listener.local_addr().unwrap());
    let to = elsewhere.address.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _ = stream.read(&mut [0; 4096]);
            let _ = write!(
                stream,
                "HTTP/1.1 307 -\r\nLocation: {to}/v1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
        }
    });
    let model = Model::new(Provider::OpenAi, "m", Secret("cle-inventee".into()), &here);
    assert!(model.ask(&request(Task::Conversation), &never()).is_err());
    assert!(elsewhere.asked().is_empty());
}
