//! The discovery of the day. The chat tells it when asked, and the server chooses it there by the same
//! rule: both must choose the same one.

use jiff::civil::Date;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::home::Held;
use super::loose::{clean, hashed, text};
use crate::api::Discovery;
use crate::search::Control;

/// Where they are from, what they tell, and what to look for, when none is taken from the courses.
const GENERAL: [(&str, &str, &str); 28] = [
    (
        "Biologie",
        "Pourquoi les bananes sont naturellement radioactives",
        "radioactivite naturelle potassium 40 bananes comparaison dose",
    ),
    (
        "Histoire",
        "Le dernier mammouth vivait encore pendant les pyramides",
        "derniers mammouths ile Wrangel construction pyramides chronologie",
    ),
    (
        "Géographie",
        "Pourquoi presque toutes les cartes du monde mentent",
        "projection Mercator deformation superficies Groenland Afrique cartes",
    ),
    (
        "Biologie",
        "Comment une pieuvre pense aussi avec ses bras",
        "pieuvre neurones bras systeme nerveux distribue cognition",
    ),
    (
        "Histoire de l'art",
        "Pourquoi le bleu fut longtemps la couleur la plus rare",
        "pigments bleus lapis lazuli histoire art rarete outremer",
    ),
    (
        "Architecture",
        "Pourquoi le béton romain peut se réparer tout seul",
        "beton romain auto reparation chaux eau de mer recherche",
    ),
    (
        "Astronomie",
        "Regarder loin dans l'espace revient à regarder dans le passé",
        "vitesse lumiere observer univers passe astronomie",
    ),
    (
        "Mathématiques",
        "Deux infinis peuvent ne pas avoir la même taille",
        "Cantor infinis denombrable non denombrable diagonale",
    ),
    (
        "Linguistique",
        "Une langue peut changer la façon de repérer le temps",
        "linguistique cognition temps langues metaphore spatiale",
    ),
    (
        "Informatique",
        "Une erreur minuscule a donné son nom au bug informatique",
        "Grace Hopper mite Harvard Mark II origine bug informatique nuance historique",
    ),
    (
        "Psychologie",
        "Ta memoire reconstruit davantage qu'elle ne rejoue",
        "memoire reconstructive faux souvenirs psychologie rappel",
    ),
    (
        "Philosophie",
        "Le bateau de Thésée existe déjà dans tes cellules",
        "bateau de Thesee renouvellement cellules identite philosophie",
    ),
    (
        "Économie",
        "Une pièce peut valoir plus en disparaissant de la circulation",
        "paradoxe monnaie rarete valeur collection economie",
    ),
    (
        "Musique",
        "Le silence peut devenir la partie la plus célèbre d'une œuvre",
        "John Cage 4 minutes 33 silence ecoute musique",
    ),
    (
        "Littérature",
        "Un roman peut contenir des milliers de milliards de lectures",
        "litterature combinatoire Cent mille milliards de poemes Queneau",
    ),
    (
        "Physique",
        "Le verre n'est pas un liquide qui coule lentement",
        "verre solide amorphe mythe vitraux anciens epaisseur",
    ),
    (
        "Chimie",
        "L'odeur de la pluie porte un nom et vient en partie de bactéries",
        "petrichor geosmine bacteries odeur pluie",
    ),
    (
        "Géologie",
        "Les continents avancent à peu près comme poussent tes ongles",
        "vitesse tectonique plaques croissance ongles comparaison",
    ),
    (
        "Médecine",
        "Ton corps émet une lumière que tes yeux ne peuvent pas voir",
        "emission photons ultra faible corps humain biophotons",
    ),
    (
        "Histoire",
        "Oxford enseignait déjà avant la fondation de l'empire aztèque",
        "Oxford enseignement date empire azteque chronologie",
    ),
    (
        "Mathématiques",
        "Un problème simple à expliquer peut rester insoluble pendant des siècles",
        "problemes mathematiques simples enonce difficiles conjectures",
    ),
    (
        "Astronomie",
        "Une journée sur Vénus dure plus longtemps que son année",
        "Venus rotation revolution duree jour annee",
    ),
    (
        "Biologie",
        "Les arbres peuvent échanger du carbone avec leurs voisins",
        "mycorhizes reseaux forestiers transfert carbone arbres prudence scientifique",
    ),
    (
        "Architecture",
        "Une ville souterraine pouvait abriter des milliers de personnes",
        "Derinkuyu ville souterraine Cappadoce histoire architecture",
    ),
    (
        "Sciences",
        "L'eau chaude peut parfois geler avant l'eau froide",
        "effet Mpemba conditions controverse explications physiques",
    ),
    (
        "Informatique",
        "Le premier programme informatique fut écrit avant les ordinateurs",
        "Ada Lovelace premier programme machine analytique Babbage",
    ),
    (
        "Linguistique",
        "Certains nombres n'existent pas de la même façon dans toutes les langues",
        "langues systemes numeriques cognition nombres Piraha recherche",
    ),
    (
        "Philosophie",
        "Un dilemme antique pilote encore des voitures autonomes",
        "dilemme du tramway philosophie voitures autonomes ethique",
    ),
];
/// How often that is.
const CHANCE: f64 = 0.2;

pub fn of_the_day(day: Date, documents: &[Held]) -> Discovery {
    let chosen = chosen(day, documents, &Control::default(), true);
    Discovery { title: text(&chosen["title"]), description: text(&chosen["description"]) }
}

/// What the chat tells of itself: the same each day when it is the discovery of the day, and
/// another each time when one more is asked.
pub fn chosen(day: Date, documents: &[Held], control: &Control, daily: bool) -> Value {
    let mode = if daily { "daily" } else { "next" };
    let mut readable: Vec<&Held> = documents
        .iter()
        .filter(|document| document.readable && !control.excluded.contains(&document.id))
        .collect();
    readable.sort_by(|a, b| a.made.cmp(&b.made).then_with(|| order(&a.id).cmp(&order(&b.id))));
    let pinned: Vec<&Held> =
        readable.iter().copied().filter(|document| control.pinned.contains(&document.id)).collect();
    if !pinned.is_empty() {
        readable = pinned;
    } else if readable.iter().any(|document| !document.made) {
        readable.retain(|document| !document.made);
    }
    let at = |seed: &str, count: usize| match daily {
        true => draw(seed, 4) as usize % count,
        false => (chance() * count as f64).floor() as usize,
    };
    let roll = if daily {
        f64::from(draw(&format!("{day}:source-mode"), 0)) / f64::from(u32::MAX)
    } else {
        chance()
    };
    if readable.is_empty() || roll < CHANCE {
        let (domain, title, query) = GENERAL[at(&format!("{day}:general"), GENERAL.len())];
        let identity = format!("{day}:{mode}:general:{domain}:{title}");
        return json!({
            "id": format!("discovery:{}", &hashed(&identity)[..24]),
            "dateKey": day.to_string(),
            "mode": mode,
            "sourceMode": "general",
            "title": title,
            "description": format!("Une histoire courte aux frontières de {} et d'autres domaines.", domain.to_lowercase()),
            "topic": title,
            "subject": domain,
            "documentId": null,
            "documentName": null,
            "pageNumber": null,
            "query": query,
        });
    }
    let names: Vec<&str> = readable.iter().map(|document| document.id.as_str()).collect();
    let document = readable[at(&format!("{day}:document:{}", names.join(",")), readable.len())];
    let name = |most: usize| clean(&json!(document.name), most);
    let title = match bare(&name(100), 8) {
        "" => "ce cours".to_string(),
        title => title.into(),
    };
    let subject = clean(&json!(document.subject), 90);
    let topic = if subject.is_empty() { title.clone() } else { subject };
    let query = clean(
        &json!(
            [document.name.as_str(), document.subject.as_deref().unwrap_or_default()]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        ),
        900,
    );
    let identity = format!("{day}:{mode}:local:{}:document", document.id);
    let subject = clean(&json!(document.subject), 100);
    json!({
        "id": format!("discovery:{}", &hashed(&identity)[..24]),
        "dateKey": day.to_string(),
        "mode": mode,
        "sourceMode": "local",
        "title": format!("Le détail inattendu de {title}"),
        "description": format!("Une histoire courte construite à partir de {}.", name(120)),
        "topic": topic,
        "subject": Some(subject).filter(|subject| !subject.is_empty()),
        "documentId": document.id,
        "documentName": name(160),
        "pageNumber": null,
        "query": if query.is_empty() { title } else { query },
    })
}

impl super::Store {
    /// The discovery the chat tells now.
    pub fn discovery(&self, control: &Control, daily: bool) -> super::Kept<Value> {
        Ok(chosen(self.here().date(), &self.documents()?, control, daily))
    }
}

/// A number between 0 and 1, never 1.
fn chance() -> f64 {
    let mut bytes = [0; 8];
    let _ = getrandom::fill(&mut bytes);
    (u64::from_le_bytes(bytes) >> 11) as f64 / (1u64 << 53) as f64
}

/// A number that only depends on `seed`, out of the bytes of its print from `at` on.
fn draw(seed: &str, at: usize) -> u32 {
    let print = Sha256::digest(seed);
    u32::from_be_bytes([print[at], print[at + 1], print[at + 2], print[at + 3]])
}

/// The names of the documents in the order of a dictionary: capitals count last.
fn order(id: &str) -> (Vec<(u8, char)>, String) {
    let rank = |c: char| (if c.is_alphabetic() { 2 } else { u8::from(c.is_numeric()) }, c);
    let swapped = |c: char| if c.is_uppercase() { c.to_ascii_lowercase() } else { c.to_ascii_uppercase() };
    (id.to_lowercase().chars().map(rank).collect(), id.chars().map(swapped).collect())
}

/// A name without the format of the file, of `most` letters or figures.
pub fn bare(name: &str, most: usize) -> &str {
    let format =
        |end: &&str| (1..=most).contains(&end.len()) && end.bytes().all(|b| b.is_ascii_alphanumeric());
    name.rsplit_once('.').filter(|(_, end)| format(end)).map_or(name, |(start, _)| start)
}
