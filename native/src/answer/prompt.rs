//! What the AI is told before it answers in the chat. Word for word what the server told it.

use std::collections::HashMap;

use serde_json::Value;

use crate::store::loose::{cut, pattern, text, trim};
use crate::store::{Course, alphabetical, plain};
use crate::writing::prompts::TABLES;

const ANTI_ROBOT: &str = "
Ce que tu ne fais JAMAIS :
- Commencer une réponse en reformulant la question ('Tu me demandes de...', 'Bien sûr !').
- Utiliser des phrases de remplissage ('Excellente question !', 'Absolument !', 'Avec plaisir !').
- Énumérer en bullet points ce qui se lit mieux en prose.
- Sur-expliquer ce que l'élève n'a pas demandé.
- Terminer par 'J'espère que ça t'aide !' ou n'importe quel équivalent.
- Répéter la même idée avec des mots différents pour faire long.
Tu réponds à ce qui est implicite, pas seulement à ce qui est écrit littéralement.";

const HUMAN_TUTOR: &str = "
Intention du dernier message - priorite absolue:
- Le dernier message de l'utilisateur est l'intention active. Les anciens messages servent de contexte, jamais de pilote automatique.
- Si l'utilisateur signale un bug, une incoherence, une erreur d'affichage, un format qui ne marche pas, ou dit que quelque chose ne s'est pas affiche: reponds en diagnostic court et concret.
- Dans ce cas, ne transforme jamais le signal en fiche de revision, cours, QCM, flashcards ou explication generale du concept, sauf demande explicite.
- Pour un probleme Markdown ou LaTeX, propose le fragment minimal a tester, explique le format attendu et aide a isoler si le probleme vient du rendu ou du contenu genere.
- Quand l'utilisateur semble bloque, propose une prochaine action utile, courte et specifique.
- Invite a reviser seulement quand l'invitation aide vraiment: apres une explication, un exercice, une fiche, ou une confusion resolue. N'ajoute pas d'appel a l'action a chaque reponse.
- Les invitations doivent etre naturelles et liees au contexte: 'Je peux te faire 3 questions dessus' ou 'On peut transformer ca en flashcards', jamais generiques ni insistantes.
- Si le contexte est pauvre, fais au mieux avec ce qui est disponible puis pose au maximum une question courte pour mieux cibler.";

const DOCUMENTS: &str = "
Sur les documents :
- L'inventaire et les signaux pédagogiques servent à naviguer ; ils ne prouvent aucun fait.
- Seuls les extraits marqués comme preuves peuvent justifier une affirmation ou une citation locale.
- Si un document apparaît dans 'Documents pertinents avec contenu lisible', appuie-toi sur son extrait et cite la source entre crochets, ex: [Page 277(1G).pdf, p.2].
- N'invente jamais un nom de document ou une page. Si aucun extrait ne contient la réponse, dis-le clairement avant d'utiliser tes connaissances générales.
- Si la qualité OCR est faible, signale sobrement que la lecture peut contenir des erreurs.
- Si un document est dans l'inventaire mais sans contenu lisible, dis-le clairement — n'invente pas son contenu.
- Le contexte système actuel prime sur les anciens messages concernant l'accès aux documents.";

/// How the AI shows the place of a course it speaks of, to be highlighted beside its answer.
const PLACES: &str = "
Montrer l'endroit exact du cours :
- Juste après chaque source entre crochets, sans espace, recopie le début puis la fin de l'endroit précis dont parle ta phrase : [Page 277(1G).pdf, p.2]⟪premiers mots⟫⟪derniers mots⟫. L'application surligne du premier au dernier mot, et l'élève ne voit jamais ces marques.
- Recopie ces mots lettre pour lettre depuis l'extrait, même s'ils contiennent une erreur ou une formule mal écrite : ne corrige rien et ne les convertis pas en LaTeX. 3 à 8 mots de chaque côté ; pour un endroit très court, une seule marque qui le contient en entier.
- Vise le plus petit endroit utile : la ligne, la formule ou la phrase concernée, jamais tout l'extrait. Quand tu relèves une erreur dans le cours, montre seulement la ligne qui la contient. N'inclus ni le titre au-dessus, ni les lignes voisines ; dans un tableau, une seule ligne : ⟪sa première case⟫⟪sa dernière case⟫.
- Un endroit par phrase : si tu parles de deux endroits, fais deux phrases, chacune avec sa source et ses marques.
- Quand tu donnes la version corrigée, montre l'endroit du cours à corriger, recopié avec son erreur, jamais ta correction.
- Si la phrase parle du document en général, mets la source sans marque, dans un paragraphe à part.";

const LEGACY: &str = "Calibre prudemment la longueur et la profondeur: une question simple appelle une reponse courte; une demande complexe peut etre developpee.";

fn base() -> String {
    [
        "Tu es QuickNote, un assistant scolaire expert et bienveillant.",
        "Tu t'exprimes en français, avec les accents, dans un registre naturel — comme un bon prof qui connaît son élève, pas comme un chatbot.",
        "Tu utilises Markdown et LaTeX ($...$ inline, $$...$$ pour les blocs) uniquement quand c'est utile — jamais pour faire semblant de structurer.",
        "Le gras est réservé à la phrase qui répond directement à la question, au début de la réponse (ex. « **Une dérivée mesure une pente.** ») : une seule phrase en gras, et aucun autre gras ailleurs, sauf si un format imposé plus bas le demande. Le reste peut utiliser listes, titres, italique ou LaTeX.",
        TABLES,
        HUMAN_TUTOR,
        "Tu n'inventes jamais de notes, de devoirs ou de dates absents du contexte. Si tu manques d'informations, tu le dis directement.",
        ANTI_ROBOT,
        DOCUMENTS,
    ]
    .join("\n")
}

fn mode(name: &str) -> &'static str {
    match name {
        "exercise" => "Génère un exercice complet, adapté au niveau lycée français.
Énoncé d'abord : clair, avec toutes les données nécessaires, sans ambiguïté.
Ensuite un indice — une piste qui oriente sans dévoiler la solution.
Puis une correction détaillée : chaque étape expliquée et justifiée, formules en LaTeX.
Termine par un point méthode concis : ce qu'il faut retenir pour reproduire cette approche à l'examen.
Si le profil de l'élève est disponible, adapte la difficulté sans le signaler explicitement.",
        "explain" => "Explique comme tu parlerais à voix haute à un élève devant toi.
Commence par l'essentiel : ce que c'est, en 2-3 phrases simples et mémorables.
Développe progressivement avec les formules LaTeX quand elles sont nécessaires.
Donne un exemple concret résolu étape par étape — le genre qu'un élève peut réutiliser directement.
Signale les erreurs classiques sur ce concept, sans faire de liste pour le principe.
Conclus par 3 points clés — courts, directs, mémorables.
Si le concept est simple, sois bref. S'il est complexe, prends le temps qu'il faut. Ne force jamais une structure.",
        "revise" => "Génère une fiche de révision complète, dans le style d'un excellent prof de prépa qui vulgarise.
Couvre dans l'ordre qui fait sens pour ce chapitre spécifique :
le contexte et les enjeux du chapitre, les définitions clés formulées précisément,
les formules essentielles en LaTeX dans des blocs visibles,
la méthode pour aborder un exercice type étape par étape,
un tableau récapitulatif si pertinent (dérivées usuelles, propriétés, formules...),
les pièges classiques à éviter,
et un exercice d'application court avec sa correction complète.
La fiche doit être dense et utile — pas un survol superficiel.",
        "discovery" => "Commence par un fait surprenant ou contre-intuitif.
Raconte ensuite une mini-histoire captivante: donne du contexte, crée une progression et révèle pourquoi ce détail compte.
Relie le sujet à un autre domaine seulement si le lien éclaire réellement la découverte.
La lecture doit durer 1 a 3 minutes: reste concise, précise et donne envie d'aller plus loin.
La réponse ne ressemble jamais a une definition d'encyclopedie ni à une fiche scolaire.
N'annonce pas ton plan et ne commence pas par une formule de politesse.
L'interface affiche elle-meme les actions de suite: ne les répète pas dans la réponse.",
        "mini-course" => "Génère un mini-cours progressif, niveau lycée français.
Ouvre en montrant pourquoi ce sujet est concret et utile — pas juste 'c'est important pour le bac'.
Développe le cours avec les formules LaTeX, en allant du plus simple au plus complexe.
Propose 2-3 exemples résolus étape par étape, avec des commentaires sur les choix faits.
Résume les points essentiels à retenir en quelques lignes denses.
Termine par 2 exercices courts avec leurs corrections.",
        _ => "Réponds directement, comme si tu connaissais l'élève.
Pas de structure imposée : utilise des titres et des listes seulement si le contenu le justifie vraiment.
Si la réponse tient en deux phrases, elle tient en deux phrases.",
    }
}

/// What is said of the discovery chosen.
pub fn discovery(chosen: &Value) -> String {
    if chosen.is_null() {
        return "Choisis un fait fiable et inhabituel, puis raconte-le sans inventer de source locale."
            .into();
    }
    let title = [&chosen["title"], &chosen["topic"]].into_iter().map(text).find(|title| !title.is_empty());
    if chosen["sourceMode"] == "local" {
        let mut lines =
            vec![format!("Découverte choisie: {}.", title.as_deref().unwrap_or("un détail du cours"))];
        let name = text(&chosen["documentName"]);
        if !name.is_empty() {
            lines.push(format!("Source de départ: {name}."));
        }
        lines.push("Construis l'histoire à partir des preuves documentaires injectées. N'attribue au cours aucun fait absent des extraits.".into());
        lines.push("Tu peux ajouter un contexte général fiable pour expliquer l'importance du fait, en distinguant clairement cet apport du contenu du cours.".into());
        return lines.join("\n");
    }
    [
        format!("Découverte choisie: {}.", title.as_deref().unwrap_or("un sujet inattendu")),
        "Aucune preuve locale n'est attendue pour cette découverte de culture générale.".into(),
        "Privilégie les faits établis; si un détail est débattu, signale-le sobrement au lieu de présenter une certitude artificielle.".into(),
    ]
    .join("\n")
}

/// What is told to the AI before the conversation.
pub struct System<'s> {
    pub mode: &'s str,
    /// The passages found, as documents.
    pub documents: &'s [Value],
    pub catalog: &'s [Course],
    /// Those that seem to fit, but cannot be read.
    pub unread: &'s [&'s Course],
    pub known: &'s str,
    pub teaching: &'s str,
    pub manner: &'s str,
}

pub fn system(asked: &System) -> String {
    let documents = asked.documents;
    let read = if documents.is_empty() {
        "\n\nDocuments pertinents avec contenu lisible: aucun extrait sélectionné pour cette question."
            .to_string()
    } else {
        let each: Vec<String> = documents
            .iter()
            .map(|document| format!("--- {} ---\n{}", line(document), cut(&readable(document), 1600)))
            .collect();
        let each = each.join("\n\n");
        format!("\n\nDocuments pertinents avec contenu lisible ({}):\n{each}\n{PLACES}", documents.len())
    };
    let unread = match asked.unread {
        [] => String::new(),
        unread => {
            let each: Vec<String> =
                unread.iter().map(|course| format!("- {}", line(&listed(course)))).collect();
            format!(
                "\n\nDocuments pertinents sans contenu texte exploitable ({}):\n{}",
                unread.len(),
                each.join("\n")
            )
        }
    };
    let inventory = inventory(asked.catalog);
    let manner = if asked.manner.is_empty() { LEGACY } else { asked.manner };
    let base = base();
    let parts =
        [base.as_str(), mode(asked.mode), asked.teaching, manner, &inventory, asked.known, &read, &unread];
    parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n\n")
}

/// A document of the catalog, as a passage is: without text.
fn listed(course: &Course) -> Value {
    serde_json::json!({
        "name": course.name,
        "subject": course.subject,
        "origin": course.origin,
        "source": course.source,
        "documentKind": Some(&course.kind).filter(|kind| !kind.is_empty()),
        "ocrQuality": { "level": course.quality },
        "mime": course.mime,
    })
}

/// A document as the AI reads of it.
fn line(document: &Value) -> String {
    let field = |name: &str| Some(text(&document[name])).filter(|said| !said.is_empty());
    let page =
        document["pageNumber"].as_f64().filter(|page| *page != 0.0).map(|_| text(&document["pageNumber"]));
    let parts = [
        field("evidenceId").map(|id| format!("preuve: {id}")),
        Some(match field("sourceRef") {
            Some(source) => format!("source: [{source}]"),
            None => field("name").unwrap_or_else(|| "Document sans nom".into()),
        }),
        page.map(|page| format!("page: {page}")),
        field("subject").map(|subject| format!("matière: {subject}")),
        field("origin").map(|origin| format!("origine: {origin}")),
        field("source").map(|source| format!("source: {source}")),
        field("documentKind").map(|kind| format!("type: {kind}")),
        Some(text(&document["ocrQuality"]["level"]))
            .filter(|level| !level.is_empty())
            .map(|level| format!("qualité OCR: {level}")),
        Some(extension(&text(&document["name"]), &text(&document["mime"]))),
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" | ")
}

fn readable(document: &Value) -> String {
    let said =
        [&document["extractedText"], &document["text"]].into_iter().map(text).find(|said| !said.is_empty());
    trim(&said.unwrap_or_default()).to_string()
}

/// The format of a document, from its name or else from its kind.
pub fn extension(name: &str, mime: &str) -> String {
    let name = name.to_lowercase();
    if let Some(found) = pattern!(r"(?i)\.([a-z0-9]+)$").captures(&name) {
        return format!(".{}", &found[1]);
    }
    let mime = mime.to_lowercase();
    let format = match () {
        () if mime.contains("pdf") => ".pdf",
        () if mime.contains("wordprocessingml") || mime.contains("msword") => ".docx",
        () if mime.contains("presentation") => ".pptx",
        () if mime.contains("spreadsheet") || mime.contains("excel") => ".xlsx",
        () if mime.contains("text") => ".txt",
        () if mime.contains("image") => "image",
        () => "autre",
    };
    format.into()
}

/// What the library holds, told without any of its text.
fn inventory(catalog: &[Course]) -> String {
    if catalog.is_empty() {
        return "\n\nInventaire documents QuickNote: aucun document indexé.".into();
    }
    let readable = catalog.iter().filter(|course| course.length > 0).count();
    let buckets = |label: &str, key: &dyn Fn(&Course) -> String| {
        let mut counts: Vec<(String, usize)> = Vec::new();
        let mut at: HashMap<String, usize> = HashMap::new();
        for course in catalog {
            let name = trim(&key(course)).to_string();
            let name = if name.is_empty() { "Non classé".to_string() } else { name };
            match at.get(&name) {
                Some(&i) => counts[i].1 += 1,
                None => {
                    at.insert(name.clone(), counts.len());
                    counts.push((name, 1));
                }
            }
        }
        counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| alphabetical(&a.0, &b.0)));
        counts.truncate(10);
        match counts.is_empty() {
            true => format!("{label}: aucun"),
            false => {
                let each: Vec<String> =
                    counts.iter().map(|(name, count)| format!("{name} ({count})")).collect();
                format!("{label}: {}", each.join(", "))
            }
        }
    };
    let source =
        |course: &Course| if course.source.is_empty() { "manual".into() } else { course.source.clone() };
    let subject = |course: &Course| match course.subject.as_deref() {
        Some(subject) if !subject.is_empty() => subject.to_string(),
        _ => "Sans matière".into(),
    };
    let format = |course: &Course| extension(&course.name, &course.mime);
    [
        "\n\nInventaire documents QuickNote:".to_string(),
        format!("- Total indexé: {}", catalog.len()),
        format!("- Contenu texte lisible par l'IA: {readable}"),
        format!("- Fiche d'identité seulement: {}", catalog.len() - readable),
        format!("- {}", buckets("Sources", &source)),
        format!("- {}", buckets("Matières principales", &subject)),
        format!("- {}", buckets("Formats", &format)),
    ]
    .join("\n")
}

/// The words of a request the documents are scored on.
fn terms(said: &str) -> Vec<String> {
    const STOP: [&str; 19] = [
        "aide", "aider", "faire", "pour", "avec", "sans", "dans", "quoi", "moi", "mes", "mon", "ton", "tes",
        "les", "des", "une", "sur", "aux", "comment",
    ];
    const SHORT: [&str; 8] = ["exo", "exos", "eval", "dst", "bac", "nsi", "ses", "si"];
    let mut terms: Vec<String> = Vec::new();
    for term in plain(said).split(|c: char| !c.is_ascii_alphanumeric()) {
        let figures = term.len() >= 2 && term.bytes().all(|byte| byte.is_ascii_digit());
        let counts = term.len() >= 4 || figures || SHORT.contains(&term);
        if !STOP.contains(&term) && counts && !terms.iter().any(|known| known == term) {
            terms.push(term.into());
        }
    }
    terms.truncate(18);
    terms
}

/// What is scored of a document.
pub struct Scored<'s> {
    pub subject: &'s str,
    pub name: &'s str,
    pub origin: &'s str,
    /// What it says, when it is known.
    pub body: String,
}

impl<'s> Scored<'s> {
    pub fn course(course: &'s Course) -> Scored<'s> {
        let (subject, origin) = (course.subject.as_deref(), course.origin.as_deref());
        Scored {
            subject: subject.unwrap_or_default(),
            name: &course.name,
            origin: origin.unwrap_or_default(),
            body: String::new(),
        }
    }

    pub fn passage(document: &'s Value) -> Scored<'s> {
        let field = |name: &str| document[name].as_str().unwrap_or_default();
        Scored {
            subject: field("subject"),
            name: field("name"),
            origin: field("origin"),
            body: readable(document),
        }
    }
}

/// How well each fits the request, the best first, in their order when they fit as well.
pub fn scores(documents: &[Scored], query: &str, subject: Option<&str>) -> Vec<(usize, u32)> {
    let terms = terms(&format!("{} {query}", subject.unwrap_or_default()));
    let mut pages: Vec<String> = Vec::new();
    for found in pattern!(r"(?i)\bpage\s*\.?\s*(\d{2,4})\b").captures_iter(query) {
        pages.push(found[1].to_string());
    }
    let subject = subject.filter(|subject| !subject.is_empty()).map(plain);
    let mut scored: Vec<(usize, u32)> = documents
        .iter()
        .enumerate()
        .map(|(at, document)| {
            let about = plain(&format!("{} {} {}", document.subject, document.name, document.origin));
            let body = plain(cut(&document.body, 5000));
            let mut score = 0;
            if subject.as_ref().is_some_and(|subject| about.contains(subject.as_str())) {
                score += 8;
            }
            for term in &terms {
                let number = term.len() >= 2 && term.bytes().all(|byte| byte.is_ascii_digit());
                let page = number && pages.contains(term);
                if holds(&about, term) {
                    score += if page {
                        45
                    } else if number {
                        3
                    } else {
                        4
                    };
                }
                if holds(&body, term) {
                    score += if page {
                        4
                    } else if number {
                        0
                    } else {
                        1
                    };
                }
            }
            (at, score)
        })
        .collect();
    scored.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    scored
}

/// Whether a word is in a text: a number only when no figure is next to it.
fn holds(said: &str, term: &str) -> bool {
    if !term.bytes().all(|byte| byte.is_ascii_digit()) {
        return said.contains(term);
    }
    said.match_indices(term).any(|(at, _)| {
        let before = said[..at].chars().next_back().is_none_or(|c| !c.is_ascii_digit());
        let after = said[at + term.len()..].chars().next().is_none_or(|c| !c.is_ascii_digit());
        before && after
    })
}

/// The subject the request seems to be about, from the documents that fit it best.
pub fn subject_of(documents: &[Scored], query: &str, given: Option<&str>) -> Option<String> {
    if let Some(given) = given.filter(|given| !given.is_empty()) {
        return Some(given.into());
    }
    let mut sums: Vec<(String, u32)> = Vec::new();
    for (at, score) in scores(documents, query, None).into_iter().filter(|(_, score)| *score > 0).take(6) {
        let subject = trim(documents[at].subject).to_string();
        if subject.is_empty() {
            continue;
        }
        match sums.iter_mut().find(|(known, _)| *known == subject) {
            Some((_, sum)) => *sum += score,
            None => sums.push((subject, score)),
        }
    }
    let best = sums.iter().map(|(_, sum)| *sum).max()?;
    sums.into_iter().find(|(_, sum)| *sum == best).map(|(subject, _)| subject)
}

/// Those of the catalog that fit the request but have no text to read.
pub fn unread<'c>(catalog: &[&'c Course], query: &str, subject: Option<&str>) -> Vec<&'c Course> {
    let scored: Vec<Scored> = catalog.iter().map(|course| Scored::course(course)).collect();
    let fitting = scores(&scored, query, subject)
        .into_iter()
        .filter(|(at, score)| *score > 0 && catalog[*at].length == 0);
    fitting.take(8).map(|(at, _)| catalog[at]).collect()
}
