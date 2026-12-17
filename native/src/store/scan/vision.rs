//! Gemini, when a key is given: it reads a page the engines read badly, and writes the formulas of
//! a picture in LaTeX. Both as the server asked them, with the same words.

use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use base64::Engine as _;
use regex::Regex;
use serde_json::{Value, json};

use crate::ai::wire::{Fault as Broken, Stop, Wire};
use crate::store::loose::{cut, length, trim};

/// Gemini as given in Paramètres.
#[derive(Clone)]
pub struct Gemini {
    pub key: String,
    /// The one that writes the formulas in LaTeX: the model chosen in Paramètres.
    pub model: String,
    /// The one that reads the pictures.
    pub vision: String,
    pub address: String,
    pub patience: Duration,
}

/// Nobody waits for the answer any more.
#[derive(Debug, PartialEq)]
pub struct Stopped;

pub const ADDRESS: &str = "https://generativelanguage.googleapis.com/v1beta/models";
pub const VISION: &str = "gemini-2.5-flash";
const LARGEST: u64 = 4 * 1024 * 1024;

/// What Gemini read of a picture.
pub struct Seen {
    pub text: String,
    pub confidence: f64,
}

fn prompt() -> String {
    [
        "Tu es un extracteur de texte OCR expert. Extrais TOUT le texte visible de cette image/document en français.",
        "",
        "Règles STRICTES:",
        "1. Conserve la structure du document: titres, sous-titres, paragraphes, listes, tableaux.",
        "2. Utilise le format Markdown pour structurer le résultat:",
        "   - # pour les titres principaux",
        "   - ## pour les sous-titres",
        "   - | ... | pour les tableaux",
        "   - - pour les listes",
        "3. Convertis TOUTES les formules mathématiques en LaTeX:",
        "   - Formules inline: $formule$",
        "   - Formules en bloc: $$formule$$",
        "4. Si un schéma ou graphique est présent, décris-le entre [SCHEMA: description].",
        "",
        "5. Ne commente pas, n'ajoute rien. Extrais UNIQUEMENT le contenu visible.",
        "6. Si le texte est manuscrit, fais de ton mieux pour le déchiffrer et signale [manuscrit] au début.",
        "7. Signale les passages illisibles avec [illisible].",
        "",
        "Réponds UNIQUEMENT avec le texte extrait, sans introduction ni conclusion.",
    ]
    .join("\n")
}

const LATEX: &str = "Tu es un expert en conversion de texte mathématique OCR en LaTeX propre.

Règles STRICTES:
1. Garde le texte non-mathématique IDENTIQUE, caractère par caractère.
2. Convertis UNIQUEMENT les expressions mathématiques en LaTeX:
   - Formules inline: $formule$
   - Formules en bloc (sur leur propre ligne): $$formule$$
3. Exemples de conversions:
   - 'f(x) = 2x + 3' → '$f(x) = 2x + 3$'
   - 'x² + y² = r²' → '$x^2 + y^2 = r^2$'
   - '√(x+1)' → '$\\sqrt{x+1}$'
   - 'sin(α) + cos(β)' → '$\\sin(\\alpha) + \\cos(\\beta)$'
   - 'lim x→∞' → '$\\lim_{x \\to \\infty}$'
   - '∫ f(x)dx' → '$\\int f(x) \\, dx$'
   - '∑ n=1 à n' → '$\\sum_{n=1}^{n}$'
   - 'a/b' (fraction) → '$\\frac{a}{b}$'
4. N'ajoute AUCUN commentaire, AUCUNE explication.
5. Retourne UNIQUEMENT le texte corrigé.";

fn mime(file: &Path) -> &'static str {
    let end = file.extension().map(|end| end.to_string_lossy().to_lowercase()).unwrap_or_default();
    match end.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// The text of all the parts of all the answers.
fn said(answer: &Value) -> String {
    let parts = answer["candidates"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|candidate| candidate["content"]["parts"].as_array().cloned().unwrap_or_default());
    let texts: Vec<String> = parts.filter_map(|part| part["text"].as_str().map(String::from)).collect();
    trim(&texts.join("\n")).to_string()
}

static LATEX_WRITTEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\$[^$]+\$").expect("known"));
static TITLED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^#{1,3}\s").expect("known"));

impl Gemini {
    /// Asks, and the text of the answer when it is one. `Err` only when nobody waits any more.
    fn ask(&self, model: &str, body: &Value, stop: &Stop) -> Result<Option<String>, Stopped> {
        let wire = Wire { stop: stop.clone(), patience: self.patience };
        let address = format!("{}/{}:generateContent", self.address.trim_end_matches('/'), encoded(model));
        let answer = wire.ask(&address, &[("x-goog-api-key", &self.key)], Some(body));
        let mut answer = match answer {
            Ok(answer) => answer,
            Err(Broken::Stopped) => return Err(Stopped),
            Err(_) => return Ok(None),
        };
        if !answer.status().is_success() {
            return Ok(None);
        }
        let read: Option<Value> = answer.body_mut().with_config().limit(64 << 20).read_json().ok();
        if stop() {
            return Err(Stopped);
        }
        Ok(read.map(|answer| said(&answer)))
    }

    /// What Gemini reads in this picture, with how sure the server took it to be. `Err` when
    /// nobody waits any more.
    pub fn read(&self, file: &Path, stop: &Stop) -> Result<Option<Seen>, Stopped> {
        let Ok(about) = std::fs::metadata(file) else { return Ok(None) };
        if !about.is_file() || about.len() > LARGEST {
            return Ok(None);
        }
        let Ok(bytes) = std::fs::read(file) else { return Ok(None) };
        if bytes.len() as u64 > LARGEST {
            return Ok(None);
        }
        let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
        let body = json!({
            "contents": [{ "parts": [
                { "text": prompt() },
                { "inlineData": { "mimeType": mime(file), "data": data } },
            ] }],
            "generationConfig": { "maxOutputTokens": 8192, "temperature": 0.1 },
        });
        let Some(said) = self.ask(&self.vision, &body, stop)?.filter(|said| !said.is_empty()) else {
            return Ok(None);
        };
        let mut confidence: f64 = 0.7;
        if TITLED.is_match(&said) {
            confidence += 0.1;
        }
        if LATEX_WRITTEN.is_match(&said) {
            confidence += 0.05;
        }
        let long = length(&said);
        if long > 500 {
            confidence += 0.1;
        }
        if long > 2000 {
            confidence += 0.05;
        }
        Ok(Some(Seen { text: said, confidence: confidence.min(1.0) }))
    }

    /// The text with its formulas written in LaTeX, or as it was when that fails or loses too much.
    /// `Err` when nobody waits any more.
    pub fn latex(&self, said: &str, stop: &Stop) -> Result<String, Stopped> {
        if said.is_empty() || length(said) < 50 || LATEX_WRITTEN.is_match(said) || !mathematical(said) {
            return Ok(said.to_string());
        }
        let model = if self.model.trim().is_empty() { VISION } else { self.model.trim() };
        let asked = format!(
            "Convertis les formules mathématiques en LaTeX dans ce texte OCR:\n\n{}",
            cut(said, 8000)
        );
        let body = json!({
            "systemInstruction": { "parts": [{ "text": LATEX }] },
            "contents": [{ "parts": [{ "text": asked }] }],
            "generationConfig": { "maxOutputTokens": 8192, "temperature": 0.05 },
        });
        Ok(match self.ask(model, &body, stop)? {
            Some(written) if !written.is_empty() && length(&written) as f64 >= length(said) as f64 * 0.5 => {
                written
            }
            _ => said.to_string(),
        })
    }
}

/// What Gemini transcribed of a whole document, and the model that did.
pub struct Transcribed {
    pub text: String,
    pub model: String,
}

/// Why it could not: as the server told it. `status` is the one the server gave it.
pub struct Refusal {
    pub code: String,
    pub message: String,
    pub status: u16,
}

impl Refusal {
    fn new(code: &str, message: &str, status: u16) -> Refusal {
        Refusal { code: code.into(), message: message.into(), status }
    }

    /// The server asked the next model after these.
    fn passes_on(&self) -> bool {
        [429, 500, 502, 503].contains(&self.status)
    }
}

impl Gemini {
    /// Has a whole document transcribed by the first of `models` that does it, the next one asked only
    /// when one is busy or broken, as the server did. `Err(None)` when nobody waits any more.
    pub fn transcribe(
        &self,
        models: &[String],
        (system, user): (&str, &str),
        (mime, data): (&str, &str),
        patience: Duration,
        stop: &Stop,
    ) -> Result<Transcribed, Option<Refusal>> {
        let body = json!({
            "systemInstruction": { "parts": [{ "text": system }] },
            "contents": [{
                "role": "user",
                "parts": [
                    { "text": user },
                    { "inlineData": { "mimeType": mime, "data": data } },
                ],
            }],
            "generationConfig": { "maxOutputTokens": 8192, "temperature": 0.05 },
        });
        let wire = Wire { stop: stop.clone(), patience };
        let mut last = None;
        for model in models {
            let address =
                format!("{}/{}:generateContent", self.address.trim_end_matches('/'), encoded(model));
            let refused = match wire.ask(&address, &[("x-goog-api-key", &self.key)], Some(&body)) {
                Err(Broken::Stopped) => return Err(None),
                Err(Broken::Late) => {
                    let seconds = (patience.as_millis() as f64 / 1000.0).round();
                    let message = format!("Le fournisseur IA n'a pas répondu après {seconds} s.");
                    Refusal::new("GEMINI_VISION_TIMEOUT", &message, 504)
                }
                Err(Broken::Unreached) => {
                    Refusal::new("GEMINI_VISION_FAILED", "Gemini Vision n'a pas pu lire ce document.", 0)
                }
                Ok(mut answer) => {
                    let status = answer.status().as_u16();
                    let read: Option<Value> =
                        answer.body_mut().with_config().limit(64 << 20).read_json().ok();
                    if stop() {
                        return Err(None);
                    }
                    if !(200..300).contains(&status) {
                        let given = read.as_ref().and_then(|read| read["error"]["message"].as_str());
                        let message = given.filter(|given| !given.is_empty());
                        let message = message.unwrap_or("Gemini Vision n'a pas pu lire ce document.");
                        Refusal::new("GEMINI_VISION_FAILED", message, if status == 0 { 502 } else { status })
                    } else {
                        let text = read.as_ref().map(said).unwrap_or_default();
                        if text.is_empty() {
                            Refusal::new(
                                "GEMINI_VISION_EMPTY",
                                "Gemini Vision a répondu sans texte exploitable.",
                                502,
                            )
                        } else {
                            return Ok(Transcribed {
                                text: crate::store::shape::tidy(&text),
                                model: model.clone(),
                            });
                        }
                    }
                }
            };
            if !refused.passes_on() {
                return Err(Some(refused));
            }
            last = Some(refused);
        }
        Err(last)
    }
}

/// `encodeURIComponent`.
fn encoded(name: &str) -> String {
    let kept = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte);
    name.bytes()
        .map(|byte| if kept(byte) { (byte as char).to_string() } else { format!("%{byte:02X}") })
        .collect()
}

/// What tells a text of mathematics: two of these at least.
static MATHEMATICS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"(?-u:\b)[0-9]+\s*[×x]\s*[0-9]+",
        r"(?-u:\b)[0-9]+\s*[÷/]\s*[0-9]+",
        r"(?-u:\b)[0-9]+\s*²|³|⁴|⁵|⁶|⁷|⁸|⁹",
        r"√\s*[0-9]+",
        r"[a-zA-Z]\s*[=<>≤≥≠]\s*[a-zA-Z0-9]",
        r"(?-u:\b)(?i-u:sin|cos|tan|ln|log|exp|lim)(?-u:\b)",
        r"[∫∑∏∂∇Δ∞±∓×÷≈≡≠≤≥∈∉⊂⊃∪∩→←⇒⇐⇔]",
        r"(?-u:\b)[0-9]+\s*/\s*[0-9]+(?-u:\b)",
        r"[αβγδεζηθικλμνξπρστυφχψωΓΔΘΛΞΠΣΦΨΩ]",
        r"(?-u:\b)(?i-u:f)\s*\(\s*(?i-u:x)\s*\)",
        r"(?-u:\b)(?i-u:d[xy]|dx|dy|dt)(?-u:\b)",
    ]
    .iter()
    .map(|expression| Regex::new(expression).expect("a known expression"))
    .collect()
});

pub fn mathematical(said: &str) -> bool {
    MATHEMATICS.iter().map(|expression| expression.find_iter(said).count()).sum::<usize>() >= 2
}

/// Whether Gemini may read: a key, and not told not to.
pub fn usable(gemini: Option<&Gemini>, disabled: bool) -> bool {
    gemini.is_some_and(|gemini| !gemini.key.trim().is_empty()) && !disabled
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::Arc;

    /// A Gemini that answers once with that text, and the body it was asked.
    fn answering(said: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/v1beta/models", listener.local_addr().unwrap());
        let served = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut long = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                    long = value.trim().parse().unwrap();
                }
                if line == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0; long];
            std::io::Read::read_exact(&mut reader, &mut body).unwrap();
            let answer =
                json!({ "candidates": [{ "content": { "parts": [{ "text": said }] } }] }).to_string();
            let mut stream = stream;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{answer}",
                answer.len()
            )
            .unwrap();
            String::from_utf8(body).unwrap()
        });
        (address, served)
    }

    fn gemini(address: String) -> Gemini {
        Gemini {
            key: "k".into(),
            model: String::new(),
            vision: VISION.into(),
            address,
            patience: Duration::from_secs(10),
        }
    }

    #[test]
    fn mathematics_is_told_from_prose() {
        assert!(mathematical("Soit f(x) = 2x + 3 et sin(a)"));
        assert!(!mathematical("La photosynthèse produit du glucose et du dioxygène."));
    }

    #[test]
    fn a_picture_is_read_and_formulas_written_in_latex() {
        let stop: Stop = Arc::new(|| false);
        let folder = std::env::temp_dir().join(format!("quicknote-vision-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let picture = folder.join("page.png");
        std::fs::write(&picture, b"\x89PNG not really").unwrap();
        let (address, asked) = answering("# Titre\nLa photosynthèse $x^2$");
        let seen = gemini(address).read(&picture, &stop).unwrap().unwrap();
        assert_eq!(seen.text, "# Titre\nLa photosynthèse $x^2$");
        assert!((seen.confidence - 0.85).abs() < 1e-9);
        let asked: Value = serde_json::from_str(&asked.join().unwrap()).unwrap();
        assert_eq!(asked["contents"][0]["parts"][1]["inlineData"]["mimeType"], "image/png");

        let raw = "On pose f(x) = 2x + 3 et on cherche sin(a) pour la suite du calcul demandé.";
        let (address, _) =
            answering("On pose $f(x) = 2x + 3$ et on cherche $\\sin(a)$ pour la suite du calcul demandé.");
        let written = gemini(address).latex(raw, &stop).unwrap();
        assert!(written.contains("$f(x) = 2x + 3$"));
        // Too short an answer keeps the text as it was.
        let (address, _) = answering("$x$");
        assert_eq!(gemini(address).latex(raw, &stop).unwrap(), raw);
        let _ = std::fs::remove_dir_all(folder);
    }
}
