//! A message of the chat answered, from what it asks to what is kept: what the server did, step by
//! step, so that the conversation, the supports and what is noted of the student are the same.

pub mod method;
mod prompt;
mod study;
pub mod topic;

pub use study::{batch, derive};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::ai::wire::Stop;
use crate::ai::{Heard, Model, Reply, Request, Said, Task, window};
use crate::api::{Provider, Trouble};
use crate::search::evidence::{as_documents, compact, told as evidence_told, validated};
use crate::search::meaning::Meaning;
use crate::search::{self, Asked as Looked, Control, Found};
use crate::spot;
use crate::store::loose::{clean, length, list, pattern, text, trim};
use crate::store::{Again, Chat, Course, KEPT, Kept, Made, Store, chat_name, history, tidied};
use crate::talk::{Choice, Discovery, Failure, Message, Speech, Tool, Word};
use crate::tutor::critic::{self, Held};
use crate::tutor::{self, Turn, intent, manner_told, policy_told};
use crate::writing::{self, Work, prompts, subject};
use prompt::{Scored, System};

/// The longest message.
const LONGEST: usize = 6000;

/// What the turn needs of the application.
pub struct Means<'m> {
    pub store: &'m Store,
    pub model: &'m Model,
    pub meaning: &'m mut Meaning,
    pub stop: &'m Stop,
    /// Whether an AI can read pages as pictures.
    pub seeing: bool,
    /// Has a document read again: by its text, or as pictures, looking for what is given.
    pub reread: &'m mut Rereading<'m>,
}

/// Has a document read again, by its text or as pictures looking for what is given.
pub type Rereading<'r> = dyn FnMut(&str, Option<&str>) -> Result<(), Failure> + 'r;

/// The answer as it is kept, and the documents written for it.
#[derive(Debug)]
pub struct Answered {
    pub message: Message,
    pub saved: Vec<String>,
}

/// What a message of the chat comes to. Each step is told as it begins, and the words as they come.
pub fn answer(
    means: &mut Means,
    speech: &Speech,
    request: &str,
    tell: &mut dyn FnMut(Word),
) -> Result<Answered, Failure> {
    tell(Word::Phase("accepted".into()));
    let store = means.store;
    let message = bounded(&speech.message)?;
    let chat = sure(store.chat())?;
    let shown = history(&chat);
    let messages = list(&shown["messages"]).to_vec();
    if speech.discovery.is_none() && method::wanted(speech.tool, &chat.messages) {
        let again = speech.tool != Some(Tool::Method);
        let control = Control::read(&json!(speech.sources)).told();
        return method::judge(means, chat, &message, control, again, tell);
    }
    let profile = sure(store.profile())?;
    let intent = match speech.tool {
        Some(tool) => sure(intent::chosen(&text(&json!(tool))))?,
        None => sure(intent::of(&message))?,
    };
    sure(store.intent_seen(&intent, chat.id.as_deref(), None, request))?;
    let at = instant();
    let control = Control::read(&json!(speech.sources));
    let discovery = speech.discovery.is_some();
    let mut turn = Turn {
        message: &message,
        intent: &intent,
        subject: None,
        topic: None,
        found: &json!({}),
        profile: &profile,
        history: &messages,
        practice: tutor::practice::Wish::default(),
        at: &at,
    };
    let mut talk = Talk { means, chat, message: &message, control: &control, at: &at };

    if intent["requiresClarification"] == true && !discovery {
        let hint = text(&intent["targetHint"]);
        turn.topic = Some(&hint).filter(|hint| !hint.is_empty()).map(String::as_str);
        let plan = sure(tutor::plan(&turn))?;
        tell(Word::Phase("clarification".into()));
        let catalog = sure(talk.means.store.courses())?;
        let scored: Vec<Scored> = catalog.iter().map(Scored::course).collect();
        let subject = prompt::subject_of(&scored, &message, None);
        return talk.clarified(subject.as_deref(), &intent, &plan, tell);
    }

    // What is looked for, among which documents.
    let chosen = match speech.discovery {
        Some(kind) => sure(talk.means.store.discovery(&control, kind == Discovery::Daily))?,
        None => Value::Null,
    };
    let general = chosen["sourceMode"] == "general";
    let courses = |store: &Store| if general { Ok(Vec::new()) } else { sure(store.courses()) };
    let mut catalog = courses(talk.means.store)?;
    let scored: Vec<Scored> = catalog.iter().map(Scored::course).collect();
    let subject = Some(text(&chosen["subject"]))
        .filter(|subject| !subject.is_empty())
        .or_else(|| prompt::subject_of(&scored, &message, None));
    let query =
        Some(text(&chosen["query"])).filter(|query| !query.is_empty()).unwrap_or_else(|| message.clone());
    tell(Word::Phase("analysis".into()));
    let looked = Looked {
        message: &message,
        query: &query,
        subject: subject.as_deref(),
        control: &control,
        history: &messages,
        profile: &profile,
    };
    let first = sure(search::find(talk.means.store, talk.means.meaning, &catalog, &looked))?;
    if !first.candidates.is_empty() {
        tell(Word::Phase("ocr".into()));
        let query = if first.query.is_empty() { &query } else { &first.query };
        reread(talk.means, query, subject.as_deref(), &first.candidates)?;
        catalog = courses(talk.means.store)?;
    }
    let mut found = sure(search::find(talk.means.store, talk.means.meaning, &catalog, &looked))?;
    if !chosen.is_null() {
        let field = |name: &str| super_held(&chosen[name]);
        found.summary["discovery"] = json!({
            "id": chosen["id"],
            "mode": chosen["mode"],
            "sourceMode": chosen["sourceMode"],
            "title": chosen["title"],
            "topic": chosen["topic"],
            "subject": field("subject"),
            "documentId": field("documentId"),
            "documentName": field("documentName"),
            "pageNumber": field("pageNumber"),
        });
    }
    tell(Word::Phase("selection".into()));
    if let Ok(choice) = Choice::deserialize(&found.summary) {
        tell(Word::Choice(Box::new(choice)));
    }

    let asked = topic::of_message(&message);
    let topic = match text(&chosen["topic"]) {
        topic if !topic.is_empty() => topic,
        _ => topic::resolved(&asked, &found.packet, &found.summary, &messages),
    };
    turn.subject = subject.as_deref();
    turn.topic = Some(&topic);
    turn.found = &found.summary;
    let plan = sure(tutor::plan(&turn))?;

    // From here on, as the agent of the server: among all the documents.
    let all = sure(talk.means.store.courses())?;
    let subject = subject.or_else(|| {
        let scored: Vec<Scored> = all.iter().map(Scored::course).collect();
        prompt::subject_of(&scored, &message, None)
    });
    if plan.turn["action"] == "clarify" {
        return talk.clarified(subject.as_deref(), &intent, &plan, tell);
    }
    let topic = topic::resolved(&asked, &found.packet, &found.summary, &messages);
    let teaching = policy_told(&plan.turn["pedagogy"]);
    let manner = manner_told(&plan.manner);
    let manner = match discovery {
        true => [manner, prompt::discovery(&chosen)]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n"),
        false => manner,
    };
    let documents = as_documents(&found.packet);
    let given = Given {
        subject: subject.as_deref(),
        topic: &topic,
        found: &found,
        documents: &documents,
        catalog: &all,
        plan: &plan,
        teaching: &teaching,
        manner: &manner,
    };
    let execution = &plan.turn["execution"];
    if plan.turn["action"] == "respond" && execution["handler"] == "sendChatMessage" {
        tell(Word::Phase("generation".into()));
        let mode = if discovery { "discovery".to_string() } else { text(&execution["mode"]) };
        let said = talk.converse(&given, (&message, &mode), true, tell)?;
        tell(Word::Phase("validation".into()));
        return Ok(Answered { message: shown_message(&said), saved: Vec::new() });
    }
    talk.written(&given, &intent, tell)
}

/// What one turn goes on with.
struct Talk<'t, 'm> {
    means: &'t mut Means<'m>,
    chat: Chat,
    message: &'t str,
    control: &'t Control,
    at: &'t str,
}

/// What was found and decided for the answer.
struct Given<'g> {
    subject: Option<&'g str>,
    topic: &'g str,
    found: &'g Found,
    documents: &'g [Value],
    catalog: &'g [Course],
    plan: &'g tutor::Plan,
    teaching: &'g str,
    manner: &'g str,
}

/// A message added to the conversation, with its answer.
#[derive(Default)]
struct Exchange<'e> {
    answer: &'e str,
    subject: Option<&'e str>,
    sources: Vec<Value>,
    artifacts: Vec<Value>,
    saved: Vec<Value>,
    tools: Vec<Value>,
    summary: Value,
    plan: Option<&'e tutor::Plan>,
    route: Value,
    critique: Value,
}

impl Talk<'_, '_> {
    /// Asks what is meant before anything else.
    fn clarified(
        &mut self,
        subject: Option<&str>,
        intent: &Value,
        plan: &tutor::Plan,
        tell: &mut dyn FnMut(Word),
    ) -> Result<Answered, Failure> {
        if (self.means.stop)() {
            return Err(stopped("Clarification annulée avant la sauvegarde."));
        }
        let said = text(&plan.turn["clarification"]["message"]);
        tell(Word::Phase("clarification".into()));
        tell(Word::More(said.clone()));
        let critique = critic::structured("clarification", 0, &Value::Null, [0, length(&said)], self.at);
        let tools = vec![json!({ "name": "requestClarification", "intent": intent["legacyIntent"] })];
        let exchange =
            Exchange { answer: &said, subject, tools, plan: Some(plan), critique, ..Exchange::default() };
        let kept = self.exchange(exchange)?;
        Ok(Answered { message: shown_message(&kept), saved: Vec::new() })
    }

    /// The message and its answer, kept at the end of the conversation.
    fn exchange(&mut self, exchange: Exchange) -> Result<Value, Failure> {
        let answer = tidied(exchange.answer);
        if answer.is_empty() {
            return Err(Failure {
                code: "EMPTY_AGENT_RESPONSE".into(),
                status: 500,
                text: "Réponse agent vide.".into(),
                ..Failure::default()
            });
        }
        let subject = exchange.subject;
        let asked = asked_text(subject, self.message);
        let user = json!({
            "id": chat_name(),
            "role": "user",
            "mode": "agent",
            "subject": subject,
            "text": asked,
            "contextControl": self.control.told(),
            "createdAt": instant(),
        });
        let plan = exchange.plan;
        let assistant = json!({
            "id": chat_name(),
            "role": "assistant",
            "mode": "agent",
            "subject": subject,
            "text": answer,
            "sources": exchange.sources,
            "artifacts": exchange.artifacts,
            "savedDocuments": exchange.saved,
            "toolCalls": exchange.tools,
            "contextSummary": exchange.summary,
            "tutorTurnPlan": plan.map(|plan| &plan.turn),
            "tutorExperiencePlan": plan.map(|plan| &plan.manner),
            "modelRoute": exchange.route,
            "responseCritique": exchange.critique,
            "createdAt": instant(),
        });
        let mut messages = std::mem::take(&mut self.chat.messages);
        messages.push(user);
        messages.push(assistant.clone());
        self.keep(messages)?;
        Ok(assistant)
    }

    fn keep(&mut self, mut messages: Vec<Value>) -> Result<(), Failure> {
        let over = messages.len().saturating_sub(KEPT);
        messages.drain(..over);
        let id = sure(self.means.store.save_chat(self.chat.id.as_deref(), &messages))?;
        self.chat = Chat { id: Some(id), messages };
        Ok(())
    }

    /// Has the AI answer in the conversation: what the server's chat did. Kept, unless it is only
    /// asked for what it says.
    fn converse(
        &mut self,
        given: &Given,
        (message, mode): (&str, &str),
        kept: bool,
        tell: &mut dyn FnMut(Word),
    ) -> Result<Value, Failure> {
        let message = bounded_chat(message)?;
        let passages: Vec<Scored> = given.documents.iter().map(Scored::passage).collect();
        let subject = prompt::subject_of(&passages, &message, given.subject);
        let candidates: Vec<&Course> =
            given.catalog.iter().filter(|course| given.found.candidates.contains(&course.id)).collect();
        let unread = prompt::unread(&candidates, &message, subject.as_deref());
        let system = prompt::system(&System {
            mode,
            documents: given.documents,
            catalog: given.catalog,
            unread: &unread,
            known: &given.found.told,
            teaching: given.teaching,
            manner: given.manner,
        });
        let user = json!({
            "id": chat_name(),
            "role": "user",
            "mode": mode,
            "subject": subject,
            "text": asked_text(subject.as_deref(), &message),
            "contextControl": self.control.told(),
            "createdAt": instant(),
        });
        let unreadable = |said: &Value| said["role"] == "assistant" && says_unreadable(&text(&said["text"]));
        let mut pending: Vec<Value> = self
            .chat
            .messages
            .iter()
            .filter(|said| given.documents.is_empty() || !unreadable(said))
            .cloned()
            .collect();
        pending.push(user);
        pending.drain(..pending.len().saturating_sub(KEPT));
        let said = |message: &Value| {
            let content = text(&message["text"]);
            if message["role"] == "user" { Said::by_student(&content) } else { Said::by_ai(&content) }
        };
        let temperature = match mode {
            "exercise" | "revise" => 0.3,
            "discovery" => 0.85,
            _ => 0.7,
        };
        if kept {
            tell(Word::Phase("generation".into()));
        }
        let (model, stop) = (self.means.model, self.means.stop);
        let request = Request {
            system,
            messages: pending.iter().map(said).collect(),
            temperature,
            task: Task::Conversation,
            ..Request::default()
        };
        let mut hear = |heard: Heard| {
            tell(match heard {
                Heard::More(more) => Word::More(more.into()),
                Heard::Instead(instead) => Word::Instead(instead.into()),
            })
        };
        let mut first = model.tell(&request, stop, &mut hear)?;
        if stop() {
            return Err(stopped("Génération annulée avant la sauvegarde."));
        }
        if kept {
            tell(Word::Phase("validation".into()));
        }
        let kind = if mode == "discovery" { "discovery" } else { "chat" };
        let held = Held { kind, manner: &given.plan.manner, packet: &given.found.packet, at: self.at };
        // The places it shows of the courses are no part of what is looked over.
        let mut places = Vec::new();
        first.text = spot::lift(&first.text, &mut places);
        let repair = |mut request: Request| {
            request.messages.iter_mut().for_each(|said| said.text = spot::restore(&said.text, &places));
            let mut again = model.ask(&request, stop)?;
            again.text = spot::lift(&again.text, &mut places);
            Ok(again)
        };
        let reviewed = critic::review(&first, held, repair, &request)?;
        if reviewed.replaced {
            tell(Word::Instead(reviewed.text.clone()));
        }
        let reply = merged(&first, reviewed.again);
        // Measured on the reply itself: a repair sends the model another, unrelated prompt.
        let usage = match model.provider {
            Provider::Ollama => window::filled(&model.address, &model.name, &first.last, stop),
            _ => None,
        };
        if stop() {
            return Err(stopped("Génération annulée avant la sauvegarde."));
        }
        let (said, spots) = spot::settle(&tidied(&reviewed.text), &places);
        let assistant = json!({
            "id": chat_name(),
            "role": "assistant",
            "mode": mode,
            "text": said,
            "spots": spots,
            "sources": sources(&given.found.packet),
            "contextSummary": given.found.summary,
            "tutorTurnPlan": given.plan.turn,
            "tutorExperiencePlan": given.plan.manner,
            "modelRoute": reply.route,
            "responseCritique": reviewed.critique,
            "contextUsage": usage,
            "createdAt": instant(),
        });
        if kept {
            pending.push(assistant.clone());
            self.keep(pending)?;
        }
        Ok(assistant)
    }

    /// Writes a support, keeps it among the courses, and tells it in the conversation.
    fn written(
        &mut self,
        given: &Given,
        intent: &Value,
        tell: &mut dyn FnMut(Word),
    ) -> Result<Answered, Failure> {
        let former = text(&intent["legacyIntent"]);
        let structured = ["quiz", "flashcards", "exercise_set"].contains(&former.as_str());
        tell(Word::Phase("generation".into()));
        let execution = &given.plan.turn["execution"];
        let handler = text(&execution["handler"]);
        let (model, stop, at) = (self.means.model, self.means.stop, self.at);
        let found = given.found;
        let work = Work {
            subject: given.subject.unwrap_or_default(),
            topic: given.topic,
            teaching: given.teaching,
            manner: given.manner,
            courses: &found.whole,
            documents: given.documents.len(),
        };
        let held = |kind| Held { kind, manner: &given.plan.manner, packet: &found.packet, at };
        let mut packet = found.packet.clone();
        let mut hear = |heard: Heard| match heard {
            Heard::More(_) if structured => {}
            Heard::More(more) => tell(Word::More(more.into())),
            Heard::Instead(instead) => tell(Word::Instead(instead.into())),
        };
        let (kind, made) = match handler.as_str() {
            "generateRevisionSheet" => (
                "revision_sheet",
                writing::told(model, &prompts::sheet(&work), held("revision-sheet"), stop, &mut hear)?,
            ),
            "generateExplanation" => (
                "mini_course",
                writing::told(model, &prompts::explanation(&work), held("explanation"), stop, &mut hear)?,
            ),
            "generateExercises" => {
                packet = compact(&found.packet);
                let courses = evidence_told(&packet);
                let work = Work { courses: &courses, documents: as_documents(&packet).len(), ..work };
                let practice = given.plan.practice();
                (former.as_str(), writing::exercises(model, &work, (practice, &[]), stop, at)?)
            }
            "sendChatMessage" => {
                let message = format!("Résume clairement et utilement: {}", self.message);
                let said = self.converse(given, (&message, "free"), false, &mut |word| match word {
                    Word::More(_) if structured => {}
                    word => tell(word),
                })?;
                let route = said["modelRoute"].clone();
                let made = writing::Written {
                    markdown: text(&said["text"]),
                    critique: said["responseCritique"].clone(),
                    reply: Reply { route, ..Reply::default() },
                    ..writing::Written::default()
                };
                ("summary", made)
            }
            _ => {
                let text = "Le plan du tuteur ne correspond à aucun outil disponible.";
                return Err(Failure {
                    code: "TUTOR_HANDLER_UNAVAILABLE".into(),
                    status: 500,
                    text: text.into(),
                    ..Failure::default()
                });
            }
        };
        let documents = as_documents(&packet);
        let names: Vec<String> = given.documents.iter().map(|document| text(&document["name"])).collect();
        let subjects: Vec<String> = list(&sure(self.means.store.profile())?["education"]["subjects"])
            .iter()
            .map(text)
            .filter(|subject| !subject.is_empty())
            .collect();
        let content = if made.learning.is_null() { "" } else { made.markdown.as_str() };
        let names = names.join(" ");
        let support = subject::of(
            (given.subject, &[self.message, &names]),
            (given.topic, content),
            &subjects,
            model,
            stop,
        );
        if stop() {
            return Err(stopped("Génération annulée avant la sauvegarde."));
        }
        tell(Word::Phase("validation".into()));
        let title = topic::title(kind, support.as_deref(), given.topic);
        let local = canonical(&packet, &documents);
        let mut references: Vec<Value> = local
            .iter()
            .map(|source| {
                let label = match text(&source["sourceRef"]) {
                    label if !label.is_empty() => json!(label),
                    _ => match source["pageNumber"].as_f64().filter(|page| *page != 0.0) {
                        Some(_) => json!(format!(
                            "{}, p.{}",
                            text(&source["documentName"]),
                            text(&source["pageNumber"])
                        )),
                        None => source["documentName"].clone(),
                    },
                };
                json!({
                    "documentId": source["documentId"],
                    "documentName": source["documentName"],
                    "label": label,
                    "pageNumber": source["pageNumber"],
                    "evidenceIds": source["evidenceIds"],
                })
            })
            .collect();
        references.extend(on_the_web(&made.items));
        references.truncate(12);
        tell(Word::Phase("saving".into()));
        let support_made = Made {
            kind,
            title: &title,
            markdown: &made.markdown,
            sources: references,
            tags: &["Généré par IA"],
            subject: support.as_deref(),
            source: None,
            learning: &made.learning,
        };
        let (_, document) = sure(self.means.store.keep_made(&support_made))?;
        let answer =
            format!("{}\n\n---\n\nSauvegardé dans Mes cours avec le tag **Généré par IA**.", made.markdown);
        let mut call = json!({ "name": handler, "intent": former, "artifactType": kind });
        let practice = &given.plan.practice()["id"];
        if handler == "generateExercises" && practice.as_str().is_some_and(|id| !id.is_empty()) {
            call["practicePlanId"] = practice.clone();
        }
        let artifacts = vec![
            json!({ "type": kind, "title": title, "documentId": document["id"], "tag": "Généré par IA" }),
        ];
        let saved = vec![text(&document["id"])];
        let exchange = Exchange {
            answer: &answer,
            subject: given.subject,
            sources: local,
            artifacts,
            saved: vec![document],
            tools: vec![call],
            summary: found.summary.clone(),
            plan: Some(given.plan),
            route: made.reply.route.clone(),
            critique: made.critique.clone(),
        };
        let kept = self.exchange(exchange)?;
        Ok(Answered { message: shown_message(&kept), saved })
    }
}

/// Reads again, before answering, the documents found that were read badly: by their text, then one
/// of them as pictures. What goes wrong there leaves them as they were.
fn reread(means: &mut Means, query: &str, subject: Option<&str>, found: &[String]) -> Result<(), Failure> {
    let store = means.store;
    for id in sure(store.to_reread(found, query, subject, Again::Text))? {
        match (means.reread)(&id, None) {
            Err(failure) if failure.code == "AI_REQUEST_ABORTED" => return Err(failure),
            _ => {}
        }
    }
    if !means.seeing {
        return Ok(());
    }
    for id in sure(store.to_reread(found, query, subject, Again::Pictures))? {
        match (means.reread)(&id, Some(query)) {
            Err(failure) if failure.code == "AI_REQUEST_ABORTED" => return Err(failure),
            _ => {}
        }
    }
    Ok(())
}

/// The sources the server gives with an answer: those of the passages, each once.
fn sources(packet: &Value) -> Vec<Value> {
    let items = list(&packet["items"]);
    let authorized = validated(list(&packet["sourceRefs"]), packet, false);
    authorized
        .iter()
        .map(|source| {
            let item = items.iter().find(|item| {
                item["documentId"] == source["documentId"] && item["pageNumber"] == source["pageNumber"]
            });
            json!({
                "id": source["documentId"],
                "name": source["documentName"],
                "pageNumber": source["pageNumber"],
                "sourceRef": source["sourceRef"],
                "subject": source["subject"],
                "sourceType": source["sourceType"],
                "quality": item.map_or(Value::Null, |item| super_held(&item["quality"])),
                "evidenceIds": source["evidenceIds"],
            })
        })
        .collect()
}

/// The sources of a support, as they are kept with it.
fn canonical(packet: &Value, _documents: &[Value]) -> Vec<Value> {
    let authorized = validated(list(&packet["sourceRefs"]), packet, false);
    authorized
        .iter()
        .map(|source| {
            json!({
                "id": source["documentId"],
                "documentId": source["documentId"],
                "name": source["documentName"],
                "documentName": source["documentName"],
                "sourceRef": source["sourceRef"],
                "pageNumber": source["pageNumber"],
                "subject": source["subject"],
                "sourceType": source["sourceType"],
                "evidenceIds": source["evidenceIds"],
            })
        })
        .collect()
}

/// The pages of the web the questions name.
fn on_the_web(items: &[Value]) -> Vec<Value> {
    let mut references: Vec<String> = Vec::new();
    for item in items {
        for reference in list(&item["sourceRefs"]).iter().filter_map(Value::as_str) {
            if !reference.is_empty() && !references.iter().any(|known| known == reference) {
                references.push(reference.into());
            }
        }
    }
    references.truncate(12);
    let web = |reference: &&String| {
        pattern!(r"(?i)^https?://").is_match(reference) || pattern!(r"(?i)\bhttps?://").is_match(reference)
    };
    references
        .iter()
        .filter(web)
        .map(|reference| json!({ "label": reference, "sourceType": "web" }))
        .collect()
}

/// The first answer, or the one that put it right, with all those asked.
fn merged(first: &Reply, again: Option<Reply>) -> Reply {
    let Some(mut again) = again else { return first.clone() };
    let mut tried = first.tried.clone();
    tried.extend(std::mem::take(&mut again.tried));
    let mut seen = std::collections::HashSet::new();
    tried.retain(|name| seen.insert(name.clone()));
    Reply { tried, ..again }
}

/// Whether an answer said the documents could not be read: false once one is.
fn says_unreadable(said: &str) -> bool {
    let said = crate::store::plain(said);
    [r"pas.*contenu.*lisible", r"pas.*texte.*extrait", r"besoin.*enonce", r"incapable.*lire"]
        .iter()
        .any(|rule| regex::Regex::new(&format!("(?-s){rule}")).is_ok_and(|rule| rule.is_match(&said)))
}

fn asked_text(subject: Option<&str>, message: &str) -> String {
    match subject.filter(|subject| !subject.is_empty()) {
        Some(subject) => format!("[Matière: {subject}] {message}"),
        None => message.into(),
    }
}

/// The message on one line, if it is not too long.
fn bounded(message: &str) -> Result<String, Failure> {
    let said = clean(&json!(message), usize::MAX);
    if said.is_empty() {
        return Err(refusal("EMPTY_AGENT_MESSAGE", 400, "Le message ne peut pas être vide."));
    }
    if length(&said) > LONGEST {
        let text = "Message trop long. Ajoute le contenu comme document puis pose une question ciblée.";
        return Err(refusal("AGENT_MESSAGE_TOO_LONG", 413, text));
    }
    Ok(said)
}

fn bounded_chat(message: &str) -> Result<String, Failure> {
    let said = trim(message).to_string();
    if said.is_empty() {
        return Err(refusal("EMPTY_MESSAGE", 400, "Le message ne peut pas être vide."));
    }
    if length(&said) > LONGEST {
        let text = "Message trop long. Dépose le contenu comme document puis pose une question ciblée.";
        return Err(refusal("MESSAGE_TOO_LONG", 413, text));
    }
    Ok(said)
}

fn refusal(code: &str, status: u16, text: &str) -> Failure {
    Failure { code: code.into(), status, text: text.into(), ..Failure::default() }
}

fn stopped(text: &str) -> Failure {
    refusal("AI_REQUEST_ABORTED", 499, text)
}

fn sure<T>(kept: Kept<T>) -> Result<T, Failure> {
    kept.map_err(|trouble: Trouble| Failure::from(Some(trouble)))
}

fn super_held(value: &Value) -> Value {
    crate::store::loose::held(value)
}

/// The answer as the chat shows it.
fn shown_message(kept: &Value) -> Message {
    let mut message = Message::deserialize(kept).unwrap_or_default();
    message.role = "assistant".into();
    message
}

/// Now, as the server writes it.
fn instant() -> String {
    jiff::Timestamp::now().strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}
