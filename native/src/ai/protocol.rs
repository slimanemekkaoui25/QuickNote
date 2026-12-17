//! How each AI wants to be spoken to, and how it answers.

use std::io::BufRead;

use serde::Serialize;
use serde_json::{Value, json};

use super::{Request, Task, window};
use crate::store::loose;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Protocol {
    Gemini,
    /// What OpenAI has now, with `instructions` apart.
    Responses,
    /// What Anthropic has, also used by OpenCode.
    Messages,
    /// What everyone else copied from OpenAI.
    ChatCompletions,
    OllamaChat,
}

/// What came of an answer so far.
#[derive(Debug, Default, Clone)]
pub struct Told {
    pub text: String,
    /// How much was read and written, as the provider counts it.
    pub usage: Value,
    /// Why it ended, in the words of the provider.
    pub ended: Vec<String>,
    /// The whole of its last message, when it says something more.
    pub last: Value,
}

/// What an answer being written is stopped by.
#[derive(Debug)]
pub enum Broken {
    Line(std::io::Error),
    /// Something that is not what this protocol says.
    Unclear,
    /// The provider says what is wrong, or nothing.
    Refused(String),
}

impl Protocol {
    pub fn name(self) -> &'static str {
        match self {
            Protocol::Gemini => "gemini",
            Protocol::Responses => "responses",
            Protocol::Messages => "messages",
            Protocol::ChatCompletions => "chat-completions",
            Protocol::OllamaChat => "ollama-chat",
        }
    }

    /// Where to ask, from where the provider is.
    pub fn address(self, base: &str, model: &str, streaming: bool) -> String {
        let base = base.trim_end_matches('/');
        match self {
            Protocol::Gemini => {
                let way = if streaming { "streamGenerateContent?alt=sse" } else { "generateContent" };
                format!("{base}/{}:{way}", crate::api::escape(model))
            }
            Protocol::Responses => format!("{base}/responses"),
            Protocol::Messages => format!("{base}/messages"),
            Protocol::ChatCompletions => format!("{base}/chat/completions"),
            Protocol::OllamaChat => format!("{base}/api/chat"),
        }
    }

    pub fn headers(self, key: &str) -> Vec<(&'static str, String)> {
        match self {
            Protocol::Gemini => vec![("x-goog-api-key", key.into())],
            Protocol::Messages => {
                vec![("x-api-key", key.into()), ("anthropic-version", "2023-06-01".into())]
            }
            Protocol::OllamaChat => Vec::new(),
            _ if key.is_empty() => Vec::new(),
            _ => vec![("Authorization", format!("Bearer {key}"))],
        }
    }

    pub fn body(self, base: &str, model: &str, request: &Request, web: bool, streaming: bool) -> Value {
        let system = loose::trim(&request.system);
        let said = request.messages.iter().filter_map(|said| {
            let text = loose::trim(&said.text);
            (!text.is_empty()).then_some((said.by_ai, text))
        });
        let turn = |(by_ai, text): (bool, &str)| json!({ "role": if by_ai { "assistant" } else { "user" }, "content": text });
        let warmth = crate::store::number((request.temperature.clamp(0.0, 2.0) * 1000.0).round() / 1000.0);
        let mut body = match self {
            Protocol::Gemini => {
                let contents: Vec<_> = said
                    .map(|(by_ai, text)| {
                        json!({ "role": if by_ai { "model" } else { "user" }, "parts": [{ "text": text }] })
                    })
                    .collect();
                let mut body = json!({ "contents": contents, "generationConfig": { "temperature": warmth } });
                if !system.is_empty() {
                    body["systemInstruction"] = json!({ "parts": [{ "text": system }] });
                }
                if web {
                    body["tools"] = json!([{ "google_search": {} }]);
                }
                if let Some(most) = request.most {
                    body["generationConfig"]["maxOutputTokens"] = most.into();
                }
                return body;
            }
            Protocol::Responses => {
                let mut body = json!({ "input": said.map(turn).collect::<Vec<_>>() });
                if !system.is_empty() {
                    body["instructions"] = system.into();
                }
                if web {
                    body["tools"] = json!([{ "type": "web_search" }]);
                }
                if let Some(most) = request.most {
                    body["max_output_tokens"] = most.into();
                }
                body
            }
            Protocol::Messages => {
                let mut body =
                    json!({ "messages": said.map(turn).collect::<Vec<_>>(), "temperature": warmth });
                if !system.is_empty() {
                    body["system"] = system.into();
                }
                if let Some(most) = request.most {
                    body["max_tokens"] = most.into();
                }
                body
            }
            Protocol::ChatCompletions | Protocol::OllamaChat => {
                let first = (!system.is_empty()).then(|| json!({ "role": "system", "content": system }));
                let messages: Vec<_> = first.into_iter().chain(said.map(turn)).collect();
                if self == Protocol::ChatCompletions {
                    let mut body = json!({ "messages": messages, "temperature": warmth });
                    if let Some(most) = request.most {
                        body["max_tokens"] = most.into();
                    }
                    if streaming {
                        body["stream_options"] = json!({ "include_usage": true });
                    }
                    body
                } else {
                    let opened = window::opened(base, model, &messages, request.most);
                    let mut options = json!({ "temperature": warmth, "num_ctx": opened });
                    if let Some(most) = request.most {
                        options["num_predict"] = most.into();
                    }
                    let mut body = json!({
                        "messages": messages, "stream": streaming, "keep_alive": "30m", "options": options,
                    });
                    if request.task == Task::Structured {
                        body["format"] = "json".into();
                    }
                    body
                }
            }
        };
        body["model"] = model.into();
        if streaming {
            body["stream"] = true.into();
        }
        body
    }

    /// Reads an answer that came whole.
    pub fn read(self, answer: Value) -> Told {
        let texts = |parts: &Value, kind: Option<&str>| -> Vec<String> {
            let parts = parts.as_array().into_iter().flatten();
            let parts = parts.filter(|part| kind.is_none_or(|kind| part["type"] == kind));
            parts.filter_map(|part| part["text"].as_str().map(String::from)).collect()
        };
        let text = match self {
            Protocol::Gemini => {
                let candidates = answer["candidates"].as_array().into_iter().flatten();
                let parts = candidates.flat_map(|candidate| texts(&candidate["content"]["parts"], None));
                parts.collect::<Vec<_>>().join("\n")
            }
            Protocol::Responses => match answer["output_text"].as_str() {
                Some(text) => text.into(),
                None => {
                    let output = answer["output"].as_array().into_iter().flatten();
                    let parts = output.flat_map(|output| texts(&output["content"], Some("output_text")));
                    parts.collect::<Vec<_>>().join("\n")
                }
            },
            Protocol::Messages => texts(&answer["content"], Some("text")).join("\n"),
            Protocol::ChatCompletions => {
                let choice = &answer["choices"][0];
                let content = loose::either(
                    &json!({ "a": choice["message"]["content"], "b": choice["text"] }),
                    &["a", "b"],
                );
                match content.as_array() {
                    Some(parts) => {
                        let part = |part: &Value| {
                            part.as_str().or(part["text"].as_str()).unwrap_or_default().to_string()
                        };
                        parts.iter().map(part).collect::<Vec<_>>().join("\n")
                    }
                    None => loose::text(&content),
                }
            }
            Protocol::OllamaChat => {
                let said = &answer["message"]["content"];
                loose::text(if loose::truthy(said) { said } else { &answer["response"] })
            }
        };
        let usage = match self {
            Protocol::Gemini => answer["usageMetadata"].clone(),
            Protocol::OllamaChat => Value::Null,
            _ => answer["usage"].clone(),
        };
        let text = text.trim_end_matches(loose::space).to_string();
        Told { text, usage, ended: Vec::new(), last: answer }
    }

    /// Reads an answer as it is written, and says each word of it.
    pub fn listen(self, from: impl BufRead, mut say: impl FnMut(&str)) -> Result<Told, (Told, Broken)> {
        let mut told = Told::default();
        let mut each = |event: &str, data: &str, told: &mut Told| {
            if data.trim().is_empty() || data == "[DONE]" {
                return Ok(());
            }
            let data: Value = serde_json::from_str(data).map_err(|_| Broken::Unclear)?;
            let more = self.hear(event, data, told)?;
            if !more.is_empty() {
                told.text.push_str(&more);
                say(&more);
            }
            Ok(())
        };
        let done = match self {
            Protocol::OllamaChat => lines(from, |line| each("", line, &mut told)),
            _ => events(from, |event, data| each(event, data, &mut told)),
        };
        if let Err(broken) = done {
            return Err((told, broken));
        }
        // Gemini always says why it stopped: a stream cut before that is not a whole answer.
        if self == Protocol::Gemini && told.ended.is_empty() {
            return Err((told, Broken::Refused(String::new())));
        }
        if told.text.trim().is_empty() && self == Protocol::Responses && !told.last.is_null() {
            told.text = self.read(told.last.clone()).text;
        }
        told.text.truncate(told.text.trim_end_matches(loose::space).len());
        Ok(told)
    }

    /// What one event adds to the text.
    fn hear(self, event: &str, data: Value, told: &mut Told) -> Result<String, Broken> {
        let kind = data["type"].as_str().filter(|kind| !kind.is_empty()).unwrap_or(event).to_string();
        match self {
            Protocol::Gemini => {
                let candidates = data["candidates"].as_array().into_iter().flatten();
                let ended = candidates.map(|candidate| loose::text(&candidate["finishReason"]));
                told.ended.extend(ended.filter(|reason| !reason.is_empty()));
                if loose::truthy(&data["usageMetadata"]) {
                    told.usage = data["usageMetadata"].clone();
                }
                // Its spaces matter: what follows comes in another event.
                let candidates = data["candidates"].as_array().into_iter().flatten();
                let parts =
                    candidates.filter_map(|candidate| candidate["content"]["parts"].as_array()).flatten();
                Ok(parts.filter_map(|part| part["text"].as_str()).collect())
            }
            Protocol::Responses => {
                match kind.as_str() {
                    "response.output_text.delta" => {
                        return Ok(data["delta"].as_str().unwrap_or_default().into());
                    }
                    "response.completed" | "response.incomplete" => {
                        let last = match loose::truthy(&data["response"]) {
                            true => data["response"].clone(),
                            false => data,
                        };
                        if loose::truthy(&last["usage"]) {
                            told.usage = last["usage"].clone();
                        }
                        if kind == "response.incomplete" || last["status"] == "incomplete" {
                            let reason =
                                last["incomplete_details"]["reason"].as_str().unwrap_or("incomplete");
                            told.ended.push(reason.into());
                        }
                        told.last = last;
                    }
                    "error" | "response.failed" => return Err(Broken::Refused(refusal(&data))),
                    _ => {}
                }
                Ok(String::new())
            }
            Protocol::Messages => {
                if let Some(usage) = data["usage"].as_object() {
                    if told.usage.is_null() {
                        told.usage = json!({});
                    }
                    for (name, count) in usage {
                        told.usage[name] = count.clone();
                    }
                }
                let reason = loose::text(&data["delta"]["stop_reason"]);
                if !reason.is_empty() {
                    told.ended.push(reason);
                }
                if kind == "error" {
                    return Err(Broken::Refused(refusal(&data)));
                }
                let spoken = kind == "content_block_delta" && data["delta"]["type"] == "text_delta";
                Ok(data["delta"]["text"].as_str().filter(|_| spoken).unwrap_or_default().into())
            }
            Protocol::ChatCompletions => {
                if loose::truthy(&data["usage"]) {
                    told.usage = data["usage"].clone();
                }
                if loose::truthy(&data["error"]) {
                    return Err(Broken::Refused(refusal(&data)));
                }
                let choice = &data["choices"][0];
                let reason = loose::text(&choice["finish_reason"]);
                if !reason.is_empty() {
                    told.ended.push(reason);
                }
                Ok(match &choice["delta"]["content"] {
                    Value::Array(parts) => parts.iter().filter_map(|part| part["text"].as_str()).collect(),
                    said => loose::text(said),
                })
            }
            Protocol::OllamaChat => {
                if loose::truthy(&data["error"]) {
                    return Err(Broken::Refused(refusal(&data)));
                }
                let said = &data["message"]["content"];
                let more = loose::text(if loose::truthy(said) { said } else { &data["response"] });
                if loose::truthy(&data["done"]) {
                    let reason = loose::text(&data["done_reason"]);
                    if !reason.is_empty() {
                        told.ended.push(reason);
                    }
                    told.last = data;
                }
                Ok(more)
            }
        }
    }
}

/// What a provider says is wrong, or nothing.
pub fn refusal(answer: &Value) -> String {
    let error = &answer["error"];
    let said = [&error["message"], error, &answer["response"]["error"]["message"], &answer["message"]];
    let said = said.into_iter().filter_map(Value::as_str).map(str::trim);
    said.filter(|said| !said.is_empty()).map(String::from).next().unwrap_or_default()
}

/// One message on each line.
fn lines(mut from: impl BufRead, mut each: impl FnMut(&str) -> Result<(), Broken>) -> Result<(), Broken> {
    let mut line = Vec::new();
    loop {
        line.clear();
        if from.read_until(b'\n', &mut line).map_err(Broken::Line)? == 0 {
            return Ok(());
        }
        each(String::from_utf8_lossy(&line).trim())?;
    }
}

/// Events: a name perhaps, some lines of data, then an empty line.
fn events(
    mut from: impl BufRead,
    mut each: impl FnMut(&str, &str) -> Result<(), Broken>,
) -> Result<(), Broken> {
    let (mut line, mut name, mut data) = (Vec::new(), String::new(), Vec::<String>::new());
    loop {
        line.clear();
        let over = from.read_until(b'\n', &mut line).map_err(Broken::Line)? == 0;
        let text = String::from_utf8_lossy(&line);
        let text = text.trim_end_matches(['\n', '\r']);
        if text.is_empty() {
            if !data.is_empty() {
                each(&name, &data.join("\n"))?;
            }
            (name, data) = (String::new(), Vec::new());
            if over {
                return Ok(());
            }
        } else if let Some((field, value)) = text.split_once(':') {
            let value = value.strip_prefix(' ').unwrap_or(value);
            match field {
                "event" => name = value.into(),
                "data" => data.push(value.into()),
                _ => {}
            }
        }
    }
}
