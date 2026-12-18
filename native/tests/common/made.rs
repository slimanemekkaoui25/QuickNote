//! What the tests put in a folder before a window opens on it, and what they read of it after,
//! written with the store of the app itself.

use quicknote_native::store::projection::{Node, VERSION};
use quicknote_native::store::{Made, Store};
use quicknote_native::vault;
use rusqlite::Connection;
use serde_json::{Value, json};

use super::Profile;

/// The master key the tests seal keys with, which no window is given.
const MASTER: [u8; vault::SIZE] = [17; vault::SIZE];
/// Each key as the database names it.
const KEYS: [&str; 4] = ["ai.geminiApiKey", "ai.openAiApiKey", "ai.openCodeApiKey", "ai.nvidiaNimApiKey"];
static NOTHING: Value = Value::Null;

/// So many characters of `text` said again and again, as the scripts of the server measured them.
fn long(text: &str, length: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().cycle().take(length).collect();
    String::from_utf16_lossy(&units).trim().to_string()
}

/// A question whose first choice is the right one.
fn question(id: &str, text: &str, choices: &[&str], explanation: &str, sources: &[&str]) -> Value {
    let choices: Vec<Value> = choices
        .iter()
        .enumerate()
        .map(|(index, choice)| json!({ "id": format!("{id}-{index}"), "text": choice }))
        .collect();
    json!({
        "id": id,
        "question": text,
        "choices": choices,
        "correctChoiceId": format!("{id}-0"),
        "explanation": explanation,
        "sourceRefs": sources,
    })
}

fn card(id: &str, front: &str, back: &str, takeaway: &str) -> Value {
    json!({ "id": id, "front": front, "back": back, "takeaway": takeaway, "sourceRefs": [] })
}

/// Kept among the courses as the app keeps what an AI made. Gives its id.
fn keep(store: &Store, kind: &str, title: &str, subject: Option<&str>, source: &str, made: Made) -> String {
    let made = Made { kind, title, subject, source: Some(source), ..made };
    let (_, document) = store.keep_made(&made).unwrap();
    document["id"].as_str().unwrap().to_string()
}

fn learning(learning: &Value) -> Made<'_> {
    Made {
        kind: "",
        title: "",
        markdown: "",
        sources: Vec::new(),
        tags: &[],
        subject: None,
        source: None,
        learning,
    }
}

impl Profile {
    pub fn store(&self) -> Store {
        Store::open(self.path()).unwrap()
    }

    pub fn database(&self) -> Connection {
        Store::open(self.path()).unwrap();
        Connection::open(self.path().join("data/quicknote.db")).unwrap()
    }

    /// Writes a setting as it is, as the server's repository did.
    fn set(&self, key: &str, value: &Value) {
        let save = "INSERT INTO settings(key, value_json, updated_at) VALUES (?, ?, ?)
            ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at";
        self.database().execute(save, (key, value.to_string(), now())).unwrap();
    }

    /// Made-up documents: two folders, a deck in one, a deck and a quiz as long as allowed, a course
    /// to write, and `more` courses to fill the list.
    pub fn seed(&self, more: usize) {
        let store = self.store();
        store.create_folder("Maths").unwrap();
        store.create_folder("Français").unwrap();
        let maths = store.folders().unwrap().into_iter().find(|folder| folder.name == "Maths").unwrap();
        let derivatives = json!({
            "schemaVersion": "learning.v1",
            "kind": "flashcards",
            "items": [
                card("c1", "Qu'est-ce que le nombre dérivé de $f$ en $a$ ?", "$$f'(a) = \\lim_{h \\to 0} \\frac{f(a+h) - f(a)}{h}$$", "C'est la **pente de la tangente** à la courbe."),
                card("c2", "Quelle est la dérivée de $\\frac{u}{v}$ ?", "$$\\frac{u'v - uv'}{v^2}$$", "Il faut que $v$ ne s'annule pas."),
                card("c3", "Comment calculer $\\int_0^1 x^2\\,dx$ ?", "$$\\left[\\frac{x^3}{3}\\right]_0^1 = \\frac{1}{3}$$", "La valeur en haut moins la valeur en bas."),
            ],
        });
        let deck = learning(&derivatives);
        let id =
            keep(&store, "flashcards", "Dérivées et intégrales", Some("Maths"), "seed:derivatives", deck);
        store.put_in(&id, Some(&maths.id)).unwrap();
        // As long as the app lets a card be.
        let long_cards = json!({
            "schemaVersion": "learning.v1",
            "kind": "flashcards",
            "items": [card(
                "l1",
                &long("Pourquoi cette question est-elle si longue ? ", 1200),
                &long("Parce qu'elle remplit toute la place permise. ", 2500),
                &long("À retenir sans faute. ", 400),
            )],
        });
        keep(
            &store,
            "flashcards",
            "Cartes très longues",
            Some("Histoire"),
            "seed:long",
            learning(&long_cards),
        );
        let quiz = json!({
            "schemaVersion": "learning.v1",
            "kind": "quiz",
            "items": [
                question("q1", "En quelle année la Bastille est-elle prise ?", &["1789", "1792", "1799", "1804"], "Le 14 juillet 1789.", &[
                    "Manuel d'histoire.pdf, p. 112",
                    "Wikipédia : https://fr.wikipedia.org/wiki/Prise_de_la_Bastille",
                ]),
                question("q2", "La population passe de $P_0$ à $P_0 \\times 1{,}2$. De combien augmente-t-elle ?", &["$\\frac{1}{5}$, soit **20 %**", "$\\frac{12}{10}$", "$1{,}2$ %", "$\\sqrt{1{,}2}$"], "Multiplier par $1 + \\frac{t}{100}$, c'est augmenter de $t$ % : $$1{,}2 = 1 + \\frac{20}{100}$$", &[]),
                question("q3", "Louis XVI convoque les états généraux en mai 1789 alors que le royaume est au bord de la faillite. Qu'est-ce que les députés du tiers état obtiennent en premier, et qui change la nature même de cette assemblée ?", &["Se constituer en Assemblée nationale", "La fin immédiate de la monarchie", "L'élection d'un président", "Le départ du roi pour Versailles"], "Le 17 juin, les députés du tiers état se proclament **Assemblée nationale** : ils ne représentent plus un ordre, mais la nation.", &[]),
                // As long as the app lets them be.
                question("q4", &long("Pourquoi cette question est-elle si longue ? ", 1200), &[&long("Parce qu'elle remplit toute la place permise. ", 700), "Par erreur", "Par jeu", "Par habitude"], &long("Elle montre que rien ne déborde. ", 2500), &[]),
            ],
        });
        keep(&store, "quiz", "Quiz sur la Révolution", Some("Histoire"), "seed:quiz", learning(&quiz));
        store.create("Les figures de style", "Français").unwrap();
        for at in 1..=more {
            store.create(&format!("Cours de remplissage {at}"), "SVT").unwrap();
        }
    }

    /// A revision sheet with its sources, and a page photographed on its side as if the computer
    /// had read it: no test has to wait for a real reading.
    pub fn sheet_and_photo(&self) {
        const SHEET: &str = "# La photosynthèse

La **photosynthèse** transforme la lumière en matière.

## L'équation

$$6\\,CO_2 + 6\\,H_2O \\to C_6H_{12}O_6 + 6\\,O_2$$

- dans les *chloroplastes*
- le jour seulement

| Entrée | Sortie |
|---|---|
| Eau | Glucose |
| Dioxyde de carbone | Dioxygène |

Voir https://www.exemple.fr/photosynthese pour la suite.
";
        let store = self.store();
        let course = store.create("Les feuilles", "SVT").unwrap();
        let sources = vec![
            json!(format!("{}, page 1", course.name)),
            json!("Wikipédia : https://fr.wikipedia.org/wiki/Photosynthèse"),
        ];
        let sheet = Made { markdown: SHEET, sources, ..learning(&NOTHING) };
        keep(&store, "revision-sheet", "La photosynthèse", Some("SVT"), "seed:sheet", sheet);
        let uploads = self.path().join("uploads");
        std::fs::create_dir_all(&uploads).unwrap();
        let photo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/photo.jpg");
        std::fs::copy(photo, uploads.join("photo.jpg")).unwrap();
        let block =
            |text: &str, score: f64, area: [u32; 4]| json!({ "text": text, "score": score, "box": area });
        let blocks = [
            block("La photosynthèse", 0.98, [124, 40, 620, 106]),
            block("Les plantes captent la lumière du soleil", 0.97, [124, 181, 900, 231]),
            block("avec la chlorofhyle de leurs feuilles.", 0.41, [124, 242, 873, 291]),
            block("Elles transforment l'eau et le dioxyde", 0.96, [124, 362, 867, 411]),
            block("de carbone en glucose et en dioxygène.", 0.95, [124, 421, 878, 471]),
            block("6 CO2 + 6 H2O donne C6H12O6 + 6 O2", 0.93, [124, 541, 900, 584]),
            block("Cela se fasse dans les chloroplastes.", 0.38, [124, 662, 823, 711]),
        ];
        let text = blocks.iter().map(|block| block["text"].as_str().unwrap()).collect::<Vec<_>>().join("\n");
        let at = now();
        let page = json!({
            "pageNumber": 1, "text": text, "extractionMethod": "paddleocr",
            "imageWidth": 900, "imageHeight": 1200, "blocks": blocks,
        });
        let photo = json!({
            "id": "photo", "name": "Photo du cahier.jpg", "mime": "image/jpeg", "source": "manual",
            "subject": "SVT", "storedName": "photo.jpg", "size": 1, "extractedText": text,
            "extractionMethod": "paddleocr", "extractionStatus": "weak", "uploadedAt": at,
            "pageCount": 1, "pages": [page],
        });
        let add = "INSERT INTO documents(id, name, mime, size, stored_name, extracted_text, payload_json,
            created_at, updated_at) VALUES (?, ?, ?, 1, ?, ?, ?, ?, ?)";
        let row =
            ("photo", "Photo du cahier.jpg", "image/jpeg", "photo.jpg", &text, photo.to_string(), &at, &at);
        self.database().execute(add, row).unwrap();
    }

    /// A course, notions of the programme named in every way a notion can be, then a quiz and
    /// cards about them. Gives the ids of these documents.
    pub fn notions(&self) -> Value {
        let nodes = [
            ("concept", "Révolution française", Some("Histoire")),
            ("concept", "Prise de la Bastille", Some("Histoire")),
            ("concept", "Théorème de Pythagore", Some("Maths")),
            ("concept", "Dérivée", Some("Maths")),
            ("concept", "Dérive", Some("Géographie")),
            ("concept", "Dérive des continents", Some("SVT")),
            ("concept", "Nombre dérivé et tangente", Some("Maths")),
            ("concept", "Pi", Some("Maths")),
            ("concept", "Élève", None),
            ("concept", "Côte", Some("Géographie")),
            ("concept", "Coté", Some("Maths")),
            ("concept", "ADN", Some("SVT")),
            ("concept", "Photosynthèse (phase claire)", Some("SVT")),
            ("concept", "Zone euro", Some("SES")),
            ("concept", "Guerre froide", Some("Histoire-géographie")),
            ("section", "La photosynthèse", Some("SVT")),
            ("section", "Guerre", Some("Histoire")),
            ("subject", "Histoire", None),
            ("subject", "SVT", None),
            ("document", "Photosynthèse", Some("SVT")),
        ];
        let store = self.store();
        let course = store.create("Cours d'histoire", "Histoire").unwrap();
        let database = self.database();
        let add = "INSERT INTO curriculum_nodes(id, schema_version, kind, canonical_key, label, payload_json,
            created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, '', '') ON CONFLICT DO NOTHING";
        for (kind, label, subject) in nodes {
            let payload = subject.map_or(json!({}), |subject| json!({ "subject": subject }));
            let node = Node::new(kind, &json!(label), &json!(label), payload).unwrap();
            let row = (&node.id, VERSION, node.kind, &node.key, &node.label, node.payload.to_string());
            database.execute(add, row).unwrap();
        }
        let question = |id: &str, text: &str, explanation: &str| {
            let mut asked = question(id, text, &["Oui", "Non", "Peut-être", "Jamais"], explanation, &[]);
            asked.as_object_mut().unwrap().remove("sourceRefs");
            asked
        };
        let long = |text: &str| long(text, 1100);
        let quiz = json!({ "kind": "quiz", "items": [
            question("n1", "Quand commence la RÉVOLUTION   FRANÇAISE ?", "En 1789."),
            question("n2", "Qui prend la Bastille ?", "Les Parisiens."),
            question("n3", "Que dit Pythagore ?", "Un théorème sur les triangles rectangles."),
            question("n4", "Qu'est-ce que la dérivée ?", "Le nombre dérivé donne la tangente."),
            question("n5", "La côte est-elle à côté ?", "Elle dérive."),
            question("n6", "Que fait la photosynthèse ?", "Elle produit du dioxygène, phase après phase."),
            question("n7", "pi ?", "ses"),
            question("n8", "Où est l'ADN des élèves, en 1953 et en 24 ?", "Dans le noyau : bac 12."),
            question("n9", "Qui gagne la guerre ?", "Elle reste froide 😀."),
            question("n10", &long("Pourquoi cette question est-elle si longue, sans jamais rien dire d'utile à personne 😀 ? "), "Pour la Bastille."),
            question("n11", "漢字 ?", "É"),
            question("n12", "Explique avec le document du cours pourquoi", "Comment ?"),
        ]});
        let sources = vec![json!({ "documentId": course.id, "label": "Cours d'histoire" })];
        let made = Made { sources, ..learning(&quiz) };
        let quiz = keep(&store, "quiz", "Un peu de tout", Some("Histoire"), "notions:Un peu de tout", made);
        let cards = json!({ "kind": "flashcards", "items": [
            { "id": "g1", "front": "Qu'est-ce que la dérive des continents ?", "back": "Leur lent déplacement.", "takeaway": "Wegener, 1912." },
            { "id": "g2", "front": "Capitale de l'Italie ?", "back": "Rome.", "takeaway": "" },
            { "id": "g3", "front": "Zone euro ?", "back": "Vingt pays.", "takeaway": "Côte ou coté ?" },
        ]});
        let source = "notions:Cartes de géographie";
        let cards =
            keep(&store, "flashcards", "Cartes de géographie", Some("Géographie"), source, learning(&cards));
        // One that nobody filed under a subject.
        let loose = json!({ "kind": "flashcards", "items": [{ "id": "v1", "front": "Combien ?", "back": "Trois." }] });
        let loose = keep(&store, "flashcards", "En vrac.txt", None, "notions:En vrac.txt", learning(&loose));
        json!({ "quiz": quiz, "cards": cards, "loose": loose, "course": course.id })
    }

    /// Two written questions on a course, one of five points and one of two. Gives the id of the
    /// document.
    pub fn essays(&self) -> String {
        let passage = "La photosynthèse se déroule dans les chloroplastes des feuilles. Grâce à \
                       l'énergie lumineuse, la plante transforme l'eau et le dioxyde de carbone en \
                       glucose, et rejette du dioxygène.";
        let point = |id: &str, text: &str, quote: &str| json!({ "id": id, "text": text, "quote": quote, "passage": passage, "page": 1 });
        let asked = json!({ "kind": "written", "items": [
            { "id": "w1", "question": "Qu'est-ce que la photosynthèse ?", "sourceRefs": ["La photosynthèse"], "points": [
                point("p1", "Elle utilise la lumière", "Grâce à l'énergie lumineuse"),
                point("p2", "Elle se passe dans les chloroplastes", "dans les chloroplastes"),
                point("p3", "Elle fabrique du glucose", "en glucose"),
                point("p4", "Elle prend de l'eau et du dioxyde de carbone", "l'eau et le dioxyde de carbone"),
                point("p5", "Elle rejette du dioxygène", "rejette du dioxygène"),
            ] },
            { "id": "w2", "question": "Que prend la plante, et que rejette-t-elle ?", "sourceRefs": ["La photosynthèse"], "points": [
                point("p1", "Elle prend de l'eau et du dioxyde de carbone", "l'eau et le dioxyde de carbone"),
                point("p2", "Elle rejette du dioxygène", "rejette du dioxygène"),
            ] },
        ]});
        let store = self.store();
        let course = store.create("La photosynthèse", "SVT").unwrap();
        let sources = vec![json!({ "documentId": course.id, "label": "La photosynthèse" })];
        let made = Made { sources, ..learning(&asked) };
        let title = "Questions écrites - La photosynthèse";
        keep(&store, "written", title, Some("SVT"), "essays:La photosynthèse", made)
    }

    /// Has the AI of the folder be the one at this address of this computer, which the test plays.
    pub fn ai(&self, address: &str) {
        let origin = address.trim_end_matches('/');
        let origin = match origin.find("://").map(|at| at + 3) {
            Some(at) => &origin[..origin[at..].find('/').map_or(origin.len(), |end| at + end)],
            None => origin,
        };
        assert!(origin.starts_with("http://127.0.0.1"), "only an AI played by the test: {address}");
        self.set("ai", &json!({ "provider": "ollama", "ollamaModel": "factice", "ollamaBaseUrl": origin }));
    }

    /// Keys of every AI provider, sealed with a master key the window will not have.
    pub fn sealed_keys(&self) {
        let database = self.database();
        let keep = "INSERT INTO secrets(key, encrypted_value, updated_at) VALUES (?, ?, ?)
            ON CONFLICT(key) DO UPDATE SET encrypted_value = excluded.encrypted_value";
        for key in KEYS {
            database.execute(keep, (key, vault::write(&MASTER, "made-up").unwrap(), now())).unwrap();
        }
    }

    /// Turns on a setting the window does not show, as an older version of the app would.
    pub fn sounds_on(&self) {
        self.store().save_interface(&json!({ "interfaceSoundsEnabled": true })).unwrap();
    }

    /// A student whose priority is maths, reminded from this hour on.
    pub fn priority(&self, hour: u32) {
        self.set(
            "student-profile",
            &json!({
                "schemaVersion": "student-profile.v1",
                "identity": { "firstName": "Léa" },
                "education": {
                    "level": "terminale",
                    "pathway": "general",
                    "specialties": [],
                    "subjects": ["Maths"],
                    "prioritySubjects": ["Maths"],
                    "customSubjects": ["Maths"],
                },
                "goals": { "primaryGoal": "exam-prep" },
                "preferences": {},
            }),
        );
        self.set("review-reminders", &json!({ "enabled": true, "hour": hour, "background": false }));
    }

    /// Moves the open session on, as another window would.
    pub fn moved_elsewhere(&self) {
        let moved = "UPDATE study_sessions SET revision = revision + 1 WHERE status = 'active'";
        let changes = self.database().execute(moved, []).unwrap();
        assert_eq!(changes, 1, "one open session was expected");
    }

    /// What comes back and what is known, forgotten: worked out again from the answers.
    fn relearn(database: &Connection) {
        for table in [
            "review_cards",
            "review_schedule_state",
            "learner_projection_errors",
            "learner_misconceptions",
            "learner_model_targets",
            "learner_projection_state",
        ] {
            database.execute(&format!("DELETE FROM {table}"), []).unwrap();
        }
    }

    /// Takes away everything answered, as a review made elsewhere would leave nothing due.
    pub fn forget(&self) {
        let database = self.database();
        database.execute("DELETE FROM learning_events", []).unwrap();
        database.execute("DELETE FROM review_cards", []).unwrap();
        database.execute("DELETE FROM review_schedule_state", []).unwrap();
    }

    /// Has everything answered be so many days older, as if that time had gone by.
    pub fn days_gone(&self, days: i64) {
        let database = self.database();
        let mut find = database.prepare("SELECT id, occurred_at FROM learning_events").unwrap();
        let answered: Vec<(String, String)> =
            find.query_map([], |row| Ok((row.get(0)?, row.get(1)?))).unwrap().map(Result::unwrap).collect();
        drop(find);
        for (id, at) in answered {
            let at: jiff::Timestamp = at.parse().unwrap();
            let at = at - jiff::SignedDuration::from_hours(24 * days);
            let at = at.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string();
            database.execute("UPDATE learning_events SET occurred_at = ? WHERE id = ?", (at, id)).unwrap();
        }
        Profile::relearn(&database);
    }

    /// Has the app work out what is known and what comes back from the answers.
    pub fn learnt(&self) {
        self.store().catch_up_learning().unwrap();
    }

    /// What the settings hold, one value a line, and how many API keys are kept.
    pub fn settings_said(&self) -> String {
        let database = self.database();
        let setting = |key: &str| -> Option<Value> {
            let find = "SELECT value_json FROM settings WHERE key = ?";
            let kept: Option<String> = database.query_row(find, [key], |row| row.get(0)).ok();
            kept.map(|kept| serde_json::from_str(&kept).unwrap())
        };
        let ui = setting("ui").unwrap_or(json!({}));
        let mut said = String::new();
        for name in [
            "interfaceAnimationsEnabled",
            "backgroundVideoEnabled",
            "celebrationEffectsEnabled",
            "resourceSaverEnabled",
            "interfaceSoundsEnabled",
        ] {
            let value = ui.get(name).map_or("undefined".to_string(), Value::to_string);
            said += &format!("{name} {value}\n");
        }
        let profile = setting("student-profile").filter(|profile| !profile.is_null());
        let profile = profile.map_or(Value::Null, |profile| {
            json!([profile["identity"]["firstName"], profile["education"], profile["goals"]])
        });
        said += &format!("profile {profile}\n");
        let secrets: i64 = database.query_row("SELECT COUNT(*) FROM secrets", [], |row| row.get(0)).unwrap();
        said + &format!("secrets {secrets}\n")
    }

    /// The quiz sessions, oldest first: how each began, where it stands, its score, and the
    /// choice kept for each question with its correction.
    pub fn answers_said(&self) -> String {
        let database = self.database();
        let find = "SELECT strategy, status, score_correct, score_total, state_json, item_order_json
            FROM study_sessions WHERE kind = 'quiz' ORDER BY created_at";
        let mut find = database.prepare(find).unwrap();
        let rows = find.query_map([], |row| {
            let (strategy, status): (String, String) = (row.get(0)?, row.get(1)?);
            let (right, total): (i64, i64) = (row.get(2)?, row.get(3)?);
            let (state, order): (String, String) = (row.get(4)?, row.get(5)?);
            Ok((strategy, status, right, total, state, order))
        });
        let mut said = String::new();
        for row in rows.unwrap() {
            let (strategy, status, right, total, state, order) = row.unwrap();
            let state: Value = serde_json::from_str(&state).unwrap();
            let order: Vec<String> = serde_json::from_str(&order).unwrap();
            let mut line = vec![strategy, status, format!("{right}/{total}")];
            for id in order {
                line.push(match state["answers"].get(&id) {
                    None | Some(Value::Null) => format!("{id} -"),
                    Some(answer) => {
                        let verdict = match (answer["validated"] == true, answer["correct"] == true) {
                            (false, _) => "choisi",
                            (true, true) => "juste",
                            (true, false) => "faux",
                        };
                        format!("{} {verdict}", answer["selectedChoiceId"].as_str().unwrap_or("undefined"))
                    }
                });
            }
            said += &(line.join(" | ") + "\n");
        }
        said
    }

    /// The marathons, the latest first, then how many answers were learned from.
    pub fn marathons_said(&self) -> String {
        let database = self.database();
        let find =
            "SELECT kind, status, payload_json FROM marathon_sessions ORDER BY updated_at DESC LIMIT 20";
        let mut find = database.prepare(find).unwrap();
        let rows = find.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)));
        let mut said = String::new();
        for row in rows.unwrap() {
            let (kind, status, payload): (String, String, String) = row.unwrap();
            let session: Value = serde_json::from_str(&payload).unwrap();
            let answers: Vec<&Value> = session["answers"]
                .as_object()
                .map(|answers| answers.values().filter(|answer| answer["validated"] == true).collect())
                .unwrap_or_default();
            let right = answers.iter().filter(|answer| answer["correct"] == true).count();
            let at = session["currentIndex"].as_i64().unwrap_or(0) + 1;
            let items = session["items"].as_array().map_or(0, Vec::len);
            let seen = session["revealedIds"].as_array().map_or(0, Vec::len);
            said +=
                &format!("{kind} | {status} | {at}/{items} | {right} sur {}, {seen} vues\n", answers.len());
        }
        let count: i64 =
            database.query_row("SELECT COUNT(*) FROM learning_events", [], |row| row.get(0)).unwrap();
        said + &format!("{count} réponses\n")
    }

    /// What the spaced repetition holds, one card per line: how many times it was reviewed, how
    /// many times it was forgotten, and whether it comes back later.
    pub fn reviews_said(&self) -> String {
        self.learnt();
        let database = self.database();
        let find = "SELECT item_id, reps, lapses, due_at > last_review_at FROM review_cards ORDER BY item_id";
        let mut find = database.prepare(find).unwrap();
        let rows = find.query_map([], |row| {
            Ok(format!(
                "{} {} {} {}\n",
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?
            ))
        });
        rows.unwrap().map(Result::unwrap).collect()
    }
}

/// This instant, as the app writes it.
fn now() -> String {
    jiff::Timestamp::now().strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}
