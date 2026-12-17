//! A made-up series, so that no one's own courses are needed to try the screen.

use cpui::{Bitmap, ImageError};

use crate::api::{Document, Item, Session, Snapshot};
use crate::app::Screen;
use crate::card::Flashcard;
use crate::deck::Deck;
use crate::session::Play;
use crate::study::Study;

/// The cards as a session that starts now, kept nowhere.
pub fn session() -> Session {
    let items: Vec<Item> = cards()
        .into_iter()
        .enumerate()
        .map(|(i, card)| Item {
            id: i.to_string(),
            front: card.front,
            back: card.back,
            takeaway: card.takeaway,
            ..Item::default()
        })
        .collect();
    Session {
        id: "exemple".into(),
        status: "active".into(),
        item_order: items.iter().map(|item| item.id.clone()).collect(),
        snapshot: Snapshot { items },
        ..Session::default()
    }
}

pub fn screen() -> Screen {
    let study = Study::new(TITLE, session()).expect("the example is complete");
    Screen::Study(Play::Cards(study), Deck::new(Document::default()))
}

pub const TITLE: &str = "Flashcards - Maths - Dérivées et intégrales";

pub fn cards() -> Vec<Flashcard> {
    let card = |front: &str, back: &str, takeaway: &str| Flashcard {
        front: front.into(),
        back: back.into(),
        takeaway: takeaway.into(),
    };
    vec![
        card(
            "Qu'est-ce que le nombre dérivé de $f$ en $a$ ?",
            r"La limite du taux d'accroissement : $$f'(a) = \lim_{h \to 0} \frac{f(a+h) - f(a)}{h}$$",
            r"C'est la **pente de la tangente** à la courbe au point d'abscisse $a$.",
        ),
        card(
            r"Quelle est la dérivée de $\frac{u}{v}$ ?",
            r"$$\left(\frac{u}{v}\right)' = \frac{u'v - uv'}{v^2}$$",
            r"Il faut que $v$ ne s'annule pas, et le signe *moins* ne se met pas n'importe où.",
        ),
        card(
            r"Comment calculer $\int_0^1 x^2\,dx$ ?",
            r"On prend une primitive : $$\int_0^1 x^2\,dx = \left[\frac{x^3}{3}\right]_0^1 = \frac{1}{3}$$",
            "Une primitive, puis la valeur en haut **moins** la valeur en bas.",
        ),
        card(
            "Qu'est-ce qu'un antécédent ?",
            "Le nom ou pronom complété par une proposition relative.",
            "Le pronom relatif reprend cet antécédent.",
        ),
        card(
            "Donne la formule du binôme et la valeur absolue de $x$.",
            "$$(a+b)^n = \\sum_{k=0}^{n} \\binom{n}{k} a^k b^{n-k}$$\n$$|x| = \\begin{cases} x & \\text{si } x \\geq 0 \\\\ -x & \\text{sinon} \\end{cases}$$",
            r"Avec $n = 2$ on retrouve $a^2 + 2ab + b^2$.",
        ),
    ]
}

pub fn photograph() -> Result<Bitmap, ImageError> {
    Bitmap::from_webp(include_bytes!("../ocean-poster.webp"))
}
