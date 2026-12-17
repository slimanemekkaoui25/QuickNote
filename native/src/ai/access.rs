//! Which AI answers: what is saved in Paramètres, with its key opened, or what is being tried there.

use std::path::Path;

use ureq::http::Uri;

use super::{Model, name, wire};
use crate::api::{Access, Provider, Secret, Trouble};
use crate::store::{Kept, Store, refused};
use crate::vault;

const GEMINI: &str = "https://generativelanguage.googleapis.com/v1beta/models";

impl Access {
    /// What works without changing anything.
    pub fn usual() -> Access {
        let text = String::from;
        Access {
            provider: Provider::Gemini,
            gemini_model: text("gemini-3-flash-preview"),
            open_ai_model: text("gpt-4o-mini"),
            open_ai_base_url: text("https://api.openai.com/v1"),
            open_code_model: text("gpt-5.4-mini"),
            open_code_base_url: text("https://opencode.ai/zen/v1"),
            nvidia_nim_model: text("meta/llama-3.3-70b-instruct"),
            nvidia_nim_base_url: text("https://integrate.api.nvidia.com/v1"),
            ollama_model: text("llama3.1"),
            ollama_base_url: text("http://localhost:11434"),
            ..Access::default()
        }
    }
}

/// The AI chosen in Paramètres.
pub fn saved(store: &Store, profile: &Path) -> Kept<Model> {
    model(store, profile, store.access()?)
}

/// The one being set there. What is left empty is as it was saved.
pub fn tried(store: &Store, profile: &Path, draft: &Access) -> Kept<Model> {
    let (mut draft, mut kept) = (draft.clone(), store.access()?);
    kept.provider = draft.provider;
    if draft.model().trim().is_empty() {
        *draft.model() = kept.model().clone();
    }
    if let (Some(address), Some(kept)) = (draft.address(), kept.address())
        && address.trim().is_empty()
    {
        *address = kept.clone();
    }
    let (provider, private) = (draft.provider, draft.allow_private_provider_endpoints);
    if let Some(address) = draft.address() {
        check(address.trim(), provider, private)?;
    }
    model(store, profile, draft)
}

fn model(store: &Store, profile: &Path, mut access: Access) -> Kept<Model> {
    let provider = access.provider;
    let address = access.address().map_or(GEMINI, |address| address.trim().trim_end_matches('/')).to_string();
    let given = access.key().map(|(key, _)| key.trim().to_string());
    let key = match given {
        Some(given) if given.is_empty() => match store.sealed(provider)? {
            Some(sealed) => open(profile, &sealed)?,
            None => String::new(),
        },
        given => given.unwrap_or_default(),
    };
    // Elsewhere than at OpenCode's, what speaks as it does may want none.
    let wants = match provider {
        Provider::Ollama => false,
        Provider::OpenCode => wire::host(&address) == "opencode.ai",
        _ => true,
    };
    if wants && key.is_empty() {
        let name = name(provider).to_uppercase().replace('-', "_");
        let text = "Il manque la clé de ton IA. Donne-la dans Paramètres.";
        return Err(refused(&format!("MISSING_{name}_API_KEY"), text));
    }
    Ok(Model::new(provider, access.model().trim(), Secret(key), &address))
}

/// The key saved for Gemini and the model chosen for it, whatever AI answers in the Chat: the
/// server read pictures with Gemini whenever it had a key.
pub fn gemini_key(store: &Store, profile: &Path) -> Option<(String, String)> {
    let model = store.access().ok()?.gemini_model.trim().to_string();
    let key = open(profile, &store.sealed(Provider::Gemini).ok()??).ok()?;
    let key = key.trim().to_string();
    (!key.is_empty()).then_some((key, model))
}

fn open(profile: &Path, sealed: &str) -> Kept<String> {
    let opened = vault::open(profile).and_then(|master| vault::read(&master, sealed));
    opened.ok_or_else(|| {
        refused(
            "SECRET_DECRYPTION_FAILED",
            "La clé de ton IA ne se lit pas ici. Donne-la à nouveau dans Paramètres.",
        )
    })
}

/// Refuses an address that aims at another program or another computer of the student's without being
/// told that it may.
fn check(address: &str, provider: Provider, private: bool) -> Result<(), Trouble> {
    let refused = |code, text: &str| Err(refused(code, text));
    let parsed: Option<Uri> = address.parse().ok();
    let known = parsed.filter(|address| {
        matches!(address.scheme_str(), Some("http" | "https"))
            && address.host().is_some_and(|host| !host.is_empty())
    });
    let Some(parsed) = known else {
        return refused("INVALID_AI_PROVIDER_URL", "Cette adresse n'est pas une adresse de service valide.");
    };
    if parsed.authority().is_some_and(|authority| authority.as_str().contains('@')) {
        let text = "L'adresse du service ne doit pas contenir d'identifiant ou de mot de passe.";
        return refused("AI_PROVIDER_URL_CREDENTIALS_DENIED", text);
    }
    let host = wire::host(address);
    let here = local(&host);
    if (here || near(&host)) && !(here && provider == Provider::Ollama) && !private {
        let text = "Cette adresse vise un service privé ou une machine du réseau local. Autorise \
                    explicitement cet accès avant de continuer.";
        return refused("PRIVATE_AI_PROVIDER_URL_CONFIRMATION_REQUIRED", text);
    }
    Ok(())
}

/// An address as the server keeps it, or why it is refused: `name` says whose it is.
pub fn validated(address: &str, name: &str, private: bool, loopback: bool) -> Result<String, Trouble> {
    let invalid = || refused("INVALID_AI_PROVIDER_URL", &format!("URL invalide pour {name}."));
    let parsed: Uri = address.parse().map_err(|_| invalid())?;
    let scheme = parsed
        .scheme_str()
        .map(str::to_lowercase)
        .filter(|scheme| ["http", "https"].contains(&scheme.as_str()));
    let (Some(scheme), Some(authority)) = (scheme, parsed.authority()) else { return Err(invalid()) };
    if authority.as_str().contains('@') {
        let text = format!("L'adresse de {name} ne doit pas contenir d'identifiant ou de mot de passe.");
        return Err(refused("AI_PROVIDER_URL_CREDENTIALS_DENIED", &text));
    }
    let host = authority.host().to_lowercase();
    if host.is_empty() {
        return Err(invalid());
    }
    let bare = host.trim_matches(['[', ']']);
    if (local(bare) || near(bare)) && !(loopback && local(bare)) && !private {
        let text = "Cette adresse vise un service privé ou une machine du réseau local. Autorise \
                    explicitement cet accès avant de continuer.";
        return Err(refused("PRIVATE_AI_PROVIDER_URL_CONFIRMATION_REQUIRED", text));
    }
    let usual = if scheme == "https" { 443 } else { 80 };
    let port =
        parsed.port_u16().filter(|port| *port != usual).map_or(String::new(), |port| format!(":{port}"));
    let query = parsed.query().map_or(String::new(), |query| format!("?{query}"));
    let whole = format!("{scheme}://{host}{port}{}{query}", parsed.path());
    Ok(whole.trim_end_matches('/').to_string())
}

fn four(host: &str) -> Option<[u8; 4]> {
    host.parse::<std::net::Ipv4Addr>().ok().map(|address| address.octets())
}

/// This computer itself.
fn local(host: &str) -> bool {
    let named = host == "localhost" || host.ends_with(".localhost") || host == "::1";
    named || four(host).is_some_and(|[first, ..]| first == 127)
}

/// One nearby, or nowhere on the Internet.
fn near(host: &str) -> bool {
    if let Some(four) = four(host) {
        return matches!(
            four,
            [0 | 10, ..]
                | [100, 64..=127, ..]
                | [169, 254, ..]
                | [172, 16..=31, ..]
                | [192, 168, ..]
                | [198, 18 | 19, ..]
        );
    }
    let six = host.contains(':');
    let begins = |with: &[&str]| with.iter().any(|with| host.starts_with(with));
    host.ends_with(".local")
        || host == "::"
        || six && begins(&["fc", "fd", "fe8", "fe9", "fea", "feb", "::ffff:"])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_of_the_house_is_asked_about() {
        let code = |address: &str, provider, private| check(address, provider, private).map_err(|no| no.code);
        let ask = Err("PRIVATE_AI_PROVIDER_URL_CONFIRMATION_REQUIRED".to_string());
        let remote = Provider::OpenAi;
        assert_eq!(code("https://api.openai.com/v1", remote, false), Ok(()));
        for near in ["127.0.0.1:8080", "192.168.1.20", "10.0.0.1", "[::1]:80", "[fd00::1]", "nas.local"] {
            assert_eq!(code(&format!("http://{near}/v1"), remote, false), ask, "{near}");
            assert_eq!(code(&format!("http://{near}/v1"), remote, true), Ok(()), "{near}");
        }
        // Not those that only begin the same.
        assert_eq!(code("https://fdroid.org/v1", remote, false), Ok(()));
        assert_eq!(code("http://localhost:11434", Provider::Ollama, false), Ok(()));
        assert_eq!(code("http://192.168.1.20:11434", Provider::Ollama, false), ask);
        for wrong in ["", "ftp://x.fr", "x.fr/v1", "http://"] {
            assert_eq!(code(wrong, remote, true), Err("INVALID_AI_PROVIDER_URL".into()), "{wrong}");
        }
        let code = code("https://moi:secret@x.fr/v1", remote, true);
        assert_eq!(code, Err("AI_PROVIDER_URL_CREDENTIALS_DENIED".into()));
    }
}
