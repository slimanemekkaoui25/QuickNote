//! « Intelligence artificielle », in Paramètres: which AI answers, its model, its key and where it is.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use cpui::{Color, Ui};

use crate::api::{Access, Ask, Provider, Reached, Saved, Trouble};
use crate::controls::{self, FIELD, Look, field, line, many};
use crate::look;
use crate::settings::{act, save_bar, switch, waiting};

/// How long nothing changes before the models are asked for again.
const PAUSE: Duration = Duration::from_millis(500);
/// The longest key and the longest address the server takes.
const KEY: usize = 4096;
const ADDRESS: usize = 2048;

const PROVIDERS: [(Provider, &str); 5] = [
    (Provider::Gemini, "Google Gemini"),
    (Provider::OpenAi, "OpenAI"),
    (Provider::OpenCode, "OpenCode"),
    (Provider::NvidiaNim, "NVIDIA NIM"),
    (Provider::Ollama, "Ollama"),
];

/// What QuickNote knows to work, the first one advised.
fn known(provider: Provider) -> &'static [&'static str] {
    match provider {
        Provider::Gemini => &["gemini-3-flash-preview", "gemini-2.5-flash", "gemini-2.5-pro"],
        Provider::OpenAi => &["gpt-4o-mini", "gpt-4o", "gpt-4.1-mini"],
        Provider::OpenCode => &["gpt-5.4-mini", "gpt-5.4", "claude-sonnet-4.5"],
        Provider::NvidiaNim => &["meta/llama-3.3-70b-instruct", "nvidia/llama-3.1-nemotron-70b-instruct"],
        Provider::Ollama => &["llama3.1", "qwen2.5", "mistral"],
    }
}

/// What the list of models depends on.
#[derive(Clone, PartialEq)]
struct Source {
    provider: Provider,
    key: String,
    set: bool,
    address: String,
    /// Whether it may be one nearby: nothing is asked there otherwise.
    private: bool,
}

impl Source {
    fn of(access: &mut Access) -> Source {
        let (key, set) = access.key().map(|(key, set)| (key.trim().to_string(), set)).unwrap_or_default();
        let address = access.address().map(|address| address.trim().to_string()).unwrap_or_default();
        let private = !address.is_empty() && access.allow_private_provider_endpoints;
        Source { provider: access.provider, key, set, address, private }
    }

    /// Whether the provider has what it needs to answer.
    fn ready(&self) -> bool {
        let open = matches!(self.provider, Provider::Ollama | Provider::OpenCode);
        let placed = self.provider == Provider::Gemini || !self.address.is_empty();
        placed && (open || self.set || !self.key.is_empty())
    }
}

#[derive(Default)]
enum Listing {
    #[default]
    Idle,
    Asked,
    Failed,
}

/// What came of « Tester ».
enum Test {
    Asked,
    Well(Reached),
    Wrong(String),
}

#[derive(Default)]
pub struct Page {
    saved: Option<Saved>,
    unread: Option<String>,
    draft: Access,
    /// What was sent and not answered yet, or nothing in it when it was a reset.
    sent: Option<Option<Access>>,
    trouble: Option<String>,
    said_at: Option<Instant>,

    /// Counts the questions to an AI: an answer to a former one is of no use.
    turn: u64,
    /// What the models were last asked for, or are about to be.
    source: Option<Source>,
    due: Option<Instant>,
    listing: Listing,
    listed_by: u64,
    models: HashMap<Provider, Vec<String>>,
    test: Option<Test>,
    tested_by: u64,
    /// The answer to « Tester » just came: it has to be in view, whole, above the bar that saves.
    bring: u8,
    asks: Vec<Ask>,
}

impl Page {
    pub fn refresh(&mut self) {
        self.asks.push(Ask::ReadAccess);
        if matches!(self.listing, Listing::Failed) {
            // What did not answer may have been started since.
            self.source = None;
        }
    }

    pub fn take_asks(&mut self) -> Vec<Ask> {
        std::mem::take(&mut self.asks)
    }

    pub fn saved(&self) -> Option<&Saved> {
        self.saved.as_ref()
    }

    pub fn trouble(&self) -> Option<&str> {
        self.trouble.as_deref()
    }

    /// The models the chosen provider says it has.
    pub fn models(&self) -> Option<&Vec<String>> {
        self.models.get(&self.draft.provider)
    }

    /// Nothing is on its way to the server.
    pub fn quiet(&self) -> bool {
        self.sent.is_none()
    }

    /// The answer to « Tester », once there is one.
    pub fn tested(&self) -> Option<Result<&Reached, &str>> {
        match self.test.as_ref()? {
            Test::Asked => None,
            Test::Well(reached) => Some(Ok(reached)),
            Test::Wrong(text) => Some(Err(text)),
        }
    }

    fn dirty(&self) -> bool {
        self.saved.as_ref().is_some_and(|saved| self.draft != saved.access)
    }

    pub fn read(&mut self, answer: Result<Saved, Trouble>) {
        match answer {
            Ok(saved) => {
                // What is being written is not replaced under the person's hands.
                if !self.dirty() && self.sent.is_none() {
                    self.draft = saved.access.clone();
                }
                (self.saved, self.unread) = (Some(saved), None);
            }
            Err(trouble) => self.unread = Some(trouble.text),
        }
    }

    pub fn answered(&mut self, answer: Result<Saved, Trouble>) {
        let sent = self.sent.take();
        match answer {
            Ok(saved) => {
                // A reset takes everything back, a save only what did not change since.
                if sent.flatten().is_none_or(|sent| sent == self.draft) {
                    self.draft = saved.access.clone();
                    self.said_at = Some(Instant::now());
                }
                self.source = None;
                self.saved = Some(saved);
            }
            Err(trouble) => self.trouble = Some(explain(trouble)),
        }
    }

    pub fn listed(&mut self, turn: u64, answer: Result<Vec<String>, Trouble>) {
        if turn != self.listed_by {
            return;
        }
        let provider = self.source.as_ref().map_or(self.draft.provider, |source| source.provider);
        self.listing = match answer {
            Ok(models) => {
                self.models.insert(provider, models);
                Listing::Idle
            }
            Err(_) => {
                self.models.remove(&provider);
                Listing::Failed
            }
        };
    }

    pub fn tried(&mut self, turn: u64, answer: Result<Reached, Trouble>) {
        if turn == self.tested_by {
            // Once for its line as it was, once for what it became.
            self.bring = 2;
            self.test = Some(match answer {
                Ok(reached) => Test::Well(reached),
                Err(trouble) => Test::Wrong(explain(trouble)),
            });
        }
    }

    fn next(&mut self) -> u64 {
        self.turn += 1;
        self.turn
    }

    fn locked(&self) -> bool {
        self.saved.as_ref().is_some_and(|saved| saved.locked)
    }

    /// Asks for the models once what they depend on has stopped changing.
    fn follow(&mut self, ui: &mut Ui<'_>, writing: bool) {
        if self.sent.is_some() {
            return;
        }
        let source = Source::of(&mut self.draft);
        if self.source.as_ref() != Some(&source) {
            if self.source.is_some() {
                self.models.remove(&source.provider);
            }
            // The answer on its way is about something else.
            self.listed_by = self.next();
            self.listing = Listing::Idle;
            let useful = source.ready() && !self.locked();
            self.due = useful.then(|| Instant::now() + PAUSE);
            self.source = Some(source);
        }
        // An address half written is somewhere else: no key goes there.
        let Some(due) = self.due.filter(|_| !writing) else { return };
        let left = due.saturating_duration_since(Instant::now());
        if !left.is_zero() {
            return ui.request_repaint_after(left);
        }
        self.due = None;
        self.listing = Listing::Asked;
        self.listed_by = self.next();
        self.asks.push(Ask::Models(self.listed_by, Box::new(self.draft.clone())));
        ui.request_repaint();
    }

    pub fn show(&mut self, ui: &mut Ui<'_>) {
        if self.saved.is_none() {
            if waiting(ui, self.unread.as_deref(), "Chargement de tes accès…") {
                self.unread = None;
                self.refresh();
            }
            return;
        }
        let (before, locked) = (self.draft.clone(), self.locked());
        if locked {
            ui.column().w_fill().pt(24).children(|ui| {
                let text = "Ce dossier contient des clés protégées par l'application actuelle, que cette \
                            version ne peut pas lire. Colle à nouveau la tienne : en enregistrant, les \
                            anciennes seront mises de côté dans ce dossier.";
                ui.text(text).text_color(look::UNSURE).line_height(23);
            });
        }
        controls::group(ui, "Fournisseur et modèle");
        let note = match self.draft.provider {
            Provider::Ollama => "Le traitement reste sur cet ordinateur",
            _ => "Seuls la demande et les extraits utiles lui sont transmis",
        };
        line(ui, "Fournisseur IA", note, |ui| {
            ui.select(&mut self.draft.provider, &PROVIDERS).w(FIELD).aria_label("Fournisseur IA").response()
        });
        let (offered, note) = (self.offered(), self.listing_note());
        line(ui, "Modèle", &note, |ui| {
            ui.combobox(self.draft.model(), &offered).w(FIELD).aria_label("Modèle").response()
        });

        controls::group(ui, "Accès");
        if let Some((key, set)) = self.draft.key() {
            let (empty, note) = match set && !locked {
                true => ("Clé enregistrée", "Laisse vide pour la garder"),
                false => ("Colle ta clé ici", "Windows la protège avant qu'elle soit enregistrée ici"),
            };
            secret(ui, "Clé API", note, key, empty);
        }
        let mut writing = false;
        if let Some(address) = self.draft.address() {
            writing = field(ui, "Adresse du service", "", address, "https://…", ADDRESS);
            let on = self.draft.allow_private_provider_endpoints;
            let note = "Autorise une adresse qui vise une autre machine ou application";
            if let Some(on) = switch(ui, "Services privés ou réseau local", note, on, true) {
                self.draft.allow_private_provider_endpoints = on;
            }
        }
        self.connection(ui);

        controls::group(ui, "Réinitialisation");
        let note = "Efface les clés enregistrées, garde les cours et conversations";
        if act(ui, "Réglages IA par défaut", note, "Réinitialiser", Look::Danger, self.sent.is_none()) {
            ui.open_dialog("reset access");
        }
        if self.draft != before {
            (self.trouble, self.said_at, self.test) = (None, None, None);
            self.tested_by = self.next();
            ui.request_repaint();
        }
        self.follow(ui, writing);
        let dialog = ui.alert_dialog("reset access", "Réinitialiser les réglages IA ?").description(
            "Les clés enregistrées dans ce dossier seront effacées. Tu devras les coller à nouveau pour \
             utiliser une IA en ligne.",
        );
        if dialog.cancel("Annuler").confirm("Effacer les clés").danger().confirmed() {
            self.sent = Some(None);
            self.asks.push(Ask::ResetAccess);
            (self.trouble, self.test) = (None, None);
        }
    }

    fn connection(&mut self, ui: &mut Ui<'_>) {
        let (locked, asked) = (self.locked(), matches!(self.test, Some(Test::Asked)));
        let ready = !locked && Source::of(&mut self.draft).ready();
        let (note, color): (String, Color) = match &self.test {
            Some(Test::Well(reached)) => {
                (format!("{} a répondu en {}", reached.model, spent(reached.latency_ms)), look::GOOD)
            }
            Some(Test::Wrong(text)) => (text.clone(), look::BAD),
            _ if locked => ("Enregistre d'abord ta clé".into(), look::SOFT),
            _ => ("Envoie un mot au modèle choisi pour vérifier l'accès".into(), look::SOFT),
        };
        let (clicked, whole) = line(ui, "Connexion", "", |ui| {
            ui.row().gap(20).items_center().children(|ui| {
                ui.column().w(FIELD).items_end().children(|ui| {
                    ui.text(&note).text_color(color).text_size(14).line_height(20);
                });
                let label = if asked { "Test en cours…" } else { "Tester" };
                let free = ready && !asked;
                let button = ui.row().disabled(!free).opacity(if free { 1.0 } else { 0.5 });
                button.children(|ui| controls::press(ui, label, None, Look::Small).clicked()) && free
            })
        });
        if self.bring > 0 {
            self.bring -= 1;
            ui.scroll_into_view(&whole);
            ui.request_repaint();
        }
        if clicked {
            self.tested_by = self.next();
            self.test = Some(Test::Asked);
            self.asks.push(Ask::Try(self.tested_by, Box::new(self.draft.clone())));
            ui.request_repaint();
        }
    }

    fn listing_note(&self) -> String {
        match (&self.listing, self.models()) {
            (Listing::Asked, _) => "Chargement des modèles disponibles…".into(),
            (Listing::Failed, _) if self.draft.provider == Provider::Ollama => {
                "Ollama ne répond pas à cette adresse : est-il lancé ?".into()
            }
            (Listing::Failed, _) => "La liste de ce fournisseur n'a pas pu être lue".into(),
            (_, Some(models)) => many(models.len(), "modèle détecté"),
            _ => "Modèles connus de QuickNote".into(),
        }
    }

    /// The models to choose among: those the provider has, then those QuickNote knows.
    fn offered(&mut self) -> Vec<(String, String)> {
        let current = self.draft.model().clone();
        let found = self.models();
        let known = known(self.draft.provider);
        let mut offered: Vec<(String, String)> = Vec::new();
        let first = found.into_iter().flatten().map(String::as_str);
        for model in first.chain(known.iter().copied()).chain([current.as_str()]) {
            if model.is_empty() || offered.iter().any(|(id, _)| id == model) {
                continue;
            }
            // What cannot hold a conversation is of no use, unless it is what was chosen.
            if model != current && mute(model) {
                continue;
            }
            let missing = found.is_some_and(|found| !found.iter().any(|one| one == model));
            let word = match missing {
                true => " (non détecté)",
                false if known.first() == Some(&model) => " (conseillé)",
                false => "",
            };
            offered.push((model.into(), format!("{model}{word}")));
        }
        offered
    }

    /// What is not saved yet, under the page.
    pub fn save_bar(&mut self, ui: &mut Ui<'_>) {
        let (dirty, saving) = (self.dirty(), self.sent.is_some());
        let did = save_bar(ui, dirty, saving, self.said_at, self.trouble.as_deref());
        if did.cancel
            && let Some(saved) = &self.saved
        {
            self.draft = saved.access.clone();
            (self.trouble, self.test) = (None, None);
            self.tested_by = self.next();
            ui.clear_focus();
        }
        if did.save {
            self.save();
        }
    }

    fn save(&mut self) {
        let wanting = self.locked() && self.draft.provider != Provider::OpenCode;
        if wanting && self.draft.key().is_some_and(|(key, _)| key.trim().is_empty()) {
            self.trouble = Some("Colle d'abord la clé de ce fournisseur.".into());
            return;
        }
        self.trouble = None;
        self.sent = Some(Some(self.draft.clone()));
        self.asks.push(Ask::SaveAccess(Box::new(self.draft.clone())));
    }
}

/// A line whose field shows dots.
fn secret(ui: &mut Ui<'_>, title: &str, note: &str, text: &mut String, empty: &str) {
    line(ui, title, note, |ui| {
        ui.column().w(FIELD).children(|ui| {
            let input = ui.text_input(text).placeholder(empty).unframed().max_length(KEY).password();
            let focused = input.aria_label(title).w_fill().response().focused();
            let lit = if focused { 0.8 } else { 0.22 };
            ui.row().w_fill().h(1).bg(look::CREAM.alpha(lit)).children(|_| {});
        });
    });
}

/// « 0,4 s ».
fn spent(milliseconds: u64) -> String {
    format!("{:.1} s", milliseconds.max(100) as f64 / 1000.0).replace('.', ",")
}

/// Models that listen, draw or compare, and do not talk.
fn mute(model: &str) -> bool {
    const WORDS: &str = " embed embedding minilm bge whisper tts speech transcribe transcription dall image imagen moderation rerank veo ";
    let name = model.to_lowercase();
    name.split(['-', '_', '/', '.', ':']).any(|part| WORDS.contains(&format!(" {part} ")))
}

/// What to tell the person about a provider that does not answer.
fn explain(trouble: Trouble) -> String {
    let code = trouble.code.as_str();
    let refused = ["AI_PROVIDER_ERROR", "AI_CONNECTION_FAILED"].contains(&code);
    let text = if code.contains("TIMEOUT") {
        "Ce fournisseur met trop de temps à répondre. Réessaie dans un instant."
    } else if code.ends_with("UNREACHABLE") {
        "Rien ne répond à cette adresse. Vérifie-la, ainsi que ta connexion."
    } else if code == "GEMINI_API_KEY_INVALID" {
        "Gemini refuse cette clé. Vérifie que tu l'as copiée en entier."
    } else if code.starts_with("MISSING_") {
        "Il manque la clé de ce fournisseur."
    } else if refused || code.ends_with("REQUEST_FAILED") {
        "Ce fournisseur a refusé la demande. Vérifie la clé, l'adresse et le modèle."
    } else {
        return trouble.text;
    };
    text.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(access: Access, locked: bool) -> Saved {
        Saved { access, locked }
    }

    fn page(locked: bool) -> Page {
        let mut page = Page::default();
        let access = Access { gemini_model: "g".into(), gemini_api_key_set: locked, ..Access::default() };
        page.read(Ok(saved(access, locked)));
        page
    }

    #[test]
    fn a_key_is_gone_from_the_page_once_saved() {
        let mut page = page(false);
        assert!(!page.dirty());
        page.draft.gemini_api_key.0 = "made-up".into();
        assert!(page.dirty());
        page.save();
        let asks = page.take_asks();
        let [Ask::SaveAccess(sent)] = &asks[..] else { panic!("{asks:?}") };
        assert_eq!(sent.gemini_api_key.0, "made-up");
        let access = Access { gemini_model: "g".into(), gemini_api_key_set: true, ..Access::default() };
        page.answered(Ok(saved(access, false)));
        assert!(page.draft.gemini_api_key.0.is_empty() && !page.dirty() && page.quiet());
    }

    /// Allowing an address nearby asks for the models that were refused before.
    #[test]
    fn what_the_models_depend_on_is_whole() {
        let mut access =
            Access { provider: Provider::OpenAi, open_ai_base_url: "http://x".into(), ..Access::default() };
        let before = Source::of(&mut access);
        access.allow_private_provider_endpoints = true;
        assert!(before != Source::of(&mut access));
        access.provider = Provider::Gemini;
        assert!(!Source::of(&mut access).private);
    }

    /// Refused, or changed meanwhile: what was typed stays.
    #[test]
    fn what_was_typed_is_not_lost() {
        let mut page = page(false);
        page.draft.gemini_api_key.0 = "made-up".into();
        page.save();
        page.answered(Err(Trouble { code: "X".into(), text: "Non.".into() }));
        assert!(page.dirty() && page.trouble() == Some("Non."));
        page.save();
        page.draft.gemini_api_key.0.push('!');
        page.answered(Ok(saved(Access::default(), false)));
        assert_eq!(page.draft.gemini_api_key.0, "made-up!");
        page.read(Ok(saved(Access::default(), false)));
        assert_eq!(page.draft.gemini_api_key.0, "made-up!");
    }

    /// Keys nobody can read here are not put aside for nothing.
    #[test]
    fn a_locked_folder_wants_a_key_first() {
        let mut page = page(true);
        page.draft.gemini_model = "autre".into();
        page.save();
        assert!(page.take_asks().is_empty() && page.trouble().is_some());
        page.draft.provider = Provider::Ollama;
        page.save();
        assert_eq!(page.take_asks().len(), 1, "Ollama has no key");
    }

    #[test]
    fn the_models_say_what_they_are() {
        let mut page = page(false);
        page.draft.provider = Provider::Ollama;
        page.draft.ollama_model = "llama3.1".into();
        let found = ["llama3.2:3b", "nomic-embed-text", "mistral"].map(String::from).to_vec();
        page.models.insert(Provider::Ollama, found);
        let offered: Vec<String> = page.offered().into_iter().map(|(_, name)| name).collect();
        let expected = ["llama3.2:3b", "mistral", "llama3.1 (non détecté)", "qwen2.5 (non détecté)"];
        assert_eq!(offered, expected);
        assert!(mute("gemini-2.5-flash-image") && mute("text-embedding-3-small") && !mute("gpt-4o-mini"));
    }

    #[test]
    fn only_what_can_answer_is_asked() {
        let ready = |access: &mut Access| Source::of(access).ready();
        let mut access = Access::default();
        assert!(!ready(&mut access), "Gemini wants a key");
        access.gemini_api_key.0 = " k ".into();
        assert!(ready(&mut access));
        access.provider = Provider::OpenAi;
        access.open_ai_api_key_set = true;
        assert!(!ready(&mut access), "nowhere to ask");
        access.open_ai_base_url = "https://example.org/v1".into();
        assert!(ready(&mut access));
    }

    #[test]
    fn times_are_read_in_french() {
        assert_eq!([spent(4), spent(432), spent(12_340)], ["0,1 s", "0,4 s", "12,3 s"]);
    }
}
