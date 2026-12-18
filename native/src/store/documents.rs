//! The documents themselves: listed, read, written and put away. The server still brings files in and
//! works on them: it is told what changed here, in the same transaction, and looks before it writes.

use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::Timestamp;
use rusqlite::{OptionalExtension, Row, params, params_from_iter};
use serde_json::{Value, json};

use super::citations::citations;
use super::loose::{amount, clean, cut, either, held, length, space, text, trim, truthy};
use super::notions::plain;
use super::shape::{
    LONGEST, filled, former, kept, one_page, pages, snapshot, tidy, version, with_version, woken,
};
use super::{BROKEN, Kept, Store, learning, markdown, now, refused};
use crate::api::{Count, Document, Documents, Folder, Library, PageInfo, Query, Trouble};
use crate::reading::{Page, Reading, Sheet, Version};
use crate::search::figures::{UNREACHED, WITHOUT};
use crate::talk::{Quote, Quoted, Quotes, Wanted};

/// How many changes the server can be behind without having to read everything again.
const TOLD: usize = 100;
/// How long a name may be, for a file and for the rest.
const NAME: usize = 160;
const LABEL: usize = 180;

/// What there is to practise with in a document.
pub struct Cards {
    /// Null when it cannot be played.
    pub content: Value,
    pub version: u64,
    pub text: String,
}

/// What a course says from now on.
struct Text {
    markdown: String,
    content: Value,
    reason: &'static str,
    /// The version it comes from.
    restored: Option<String>,
}

/// How the search of the chat knows a document. Its status is « words » when nothing but Ollama is
/// missing: it is then looked for by its words only, and nothing has to be done again.
struct Search {
    status: String,
    stale: bool,
    passages: usize,
    trouble: Option<String>,
}

impl Store {
    /// A page of the documents, from `cursor` on, and what there is in all.
    pub fn library(&self, query: &Query, cursor: Option<&str>, most: usize) -> Kept<Documents> {
        let (mut filters, mut values) = (vec!["1"], Vec::new());
        let escaped = |text: &str| text.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        let words = plain(trim(&query.text));
        if !words.is_empty() {
            filters.push(
                "plain(name || char(10) || COALESCE(json_extract(summary_json, '$.source'), '')
                    || char(10) || COALESCE(json_extract(summary_json, '$.subject'), '')
                    || char(10) || COALESCE(json_extract(summary_json, '$.documentKind'), '')
                    || char(10) || COALESCE(json_extract(summary_json, '$.tags'), '')) LIKE ? ESCAPE '\\'",
            );
            values.push(format!("%{}%", escaped(&words)));
        }
        if !query.format.is_empty() {
            filters.push("lower(name) LIKE ? ESCAPE '\\'");
            values.push(format!("%{}", escaped(&query.format.to_lowercase())));
        }
        if query.folder == "none" {
            filters.push("COALESCE(json_extract(summary_json, '$.folderId'), '') = ''");
        } else if !query.folder.is_empty() {
            filters.push("json_extract(summary_json, '$.folderId') = ?");
            values.push(query.folder.clone());
        }
        let count = format!("SELECT COUNT(*) FROM document_summary_view WHERE {}", filters.join(" AND "));
        let count = self.database.query_row(&count, params_from_iter(&values), |row| row.get(0))?;

        if let Some((made, id)) = cursor.and_then(|cursor| cursor.split_once('\n')) {
            filters.push("(created_at, id) > (?, ?)");
            values.extend([made.into(), id.into()]);
        }
        let find = format!(
            "SELECT id, name, stored_name, extracted_text_length, summary_json, learning_item_count,
                learning_content_type = 'object', created_at
            FROM document_summary_view WHERE {} ORDER BY created_at, id LIMIT {}",
            filters.join(" AND "),
            most + 1
        );
        let mut find = self.database.prepare(&find)?;
        let read = |row: &Row<'_>| {
            let at = format!("{}\n{}", row.get::<_, String>(7)?, row.get::<_, String>(0)?);
            Ok((at, row.get::<_, String>(2)?, summary(row)?))
        };
        let mut rows = find.query_map(params_from_iter(&values), read)?.collect::<Result<Vec<_>, _>>()?;
        let more = rows.len() > most;
        rows.truncate(most);
        let next = rows.last().filter(|_| more).map(|(at, ..)| at.clone());
        let mut items = Vec::new();
        for (_, file, (mut document, readable, print)) in rows {
            if self.file(&file).is_some() {
                let search = self.searched(&document.id, readable, &print)?;
                (document.rag_status, document.rag_stale) = (Some(search.status), search.stale);
                items.push(document);
            }
        }
        Ok(Documents { count, items, page_info: PageInfo { next_cursor: next }, library: self.counts()? })
    }

    /// How many documents there are, of each format and in each folder.
    fn counts(&self) -> Kept<Library> {
        let find = "SELECT name, COALESCE(json_extract(payload_json, '$.folderId'), '') FROM documents";
        let mut find = self.database.prepare_cached(find)?;
        let rows = find.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let rows = rows.collect::<Result<Vec<(String, String)>, _>>()?;
        let counted = |values: Vec<String>| {
            let mut counts: Vec<Count> = Vec::new();
            for value in values {
                match counts.iter_mut().find(|count| count.value == value) {
                    Some(count) => count.count += 1,
                    None => counts.push(Count { value, count: 1 }),
                }
            }
            counts.sort_by(|a, b| a.value.cmp(&b.value));
            counts
        };
        let format = |name: &str| {
            let end = name.rsplit_once('.').map(|(_, end)| end.to_lowercase()).unwrap_or_default();
            let known = !end.is_empty() && end.bytes().all(|c| c.is_ascii_alphanumeric());
            if known { format!(".{end}") } else { "sans extension".into() }
        };
        let mut formats = counted(rows.iter().map(|(name, _)| format(name)).collect());
        formats.sort_by_key(|format| std::cmp::Reverse(format.count));
        let folder = |folder: &String| if folder.is_empty() { "none".into() } else { folder.clone() };
        let folders = counted(rows.iter().map(|(_, id)| folder(id)).collect());
        Ok(Library { total: rows.len(), formats, folders })
    }

    pub fn folders(&self) -> Kept<Vec<Folder>> {
        let find = "SELECT id, name FROM document_folders ORDER BY created_at";
        let mut find = self.database.prepare_cached(find)?;
        let folders = find.query_map([], |row| Ok(Folder { id: row.get(0)?, name: row.get(1)? }))?;
        Ok(folders.collect::<Result<_, _>>()?)
    }

    /// A document with its text.
    pub fn reading(&self, id: &str) -> Kept<Reading> {
        let document = self.document(id)?;
        let mut reading = self.shown(&document)?;
        if !reading.written() && !reading.document.playable() {
            let count = reading.document.page_count.unwrap_or(1).max(1);
            let pages = document["pages"].as_array().map_or(&[][..], Vec::as_slice);
            let sheet = |number: u32| {
                let page = pages.iter().find(|page| page["pageNumber"] == number);
                let text = page.map(|page| unnumbered(&text(&page["text"]))).unwrap_or_default();
                let turned = page.and_then(|page| amount(&page["rotation"])).unwrap_or_default();
                Sheet { page: Page { page_number: number, text }, turned: turned.round() as i32 }
            };
            reading.sheets = (1..=count).map(sheet).collect();
            let texts: Vec<_> = reading.sheets.iter().map(|sheet| sheet.page.text.as_str()).collect();
            reading.extracted_text = texts.join("\n\n");
        }
        Ok(reading)
    }

    fn shown(&self, document: &Value) -> Kept<Reading> {
        let some = |field: &str| Some(text(&document[field])).filter(|text| !text.is_empty());
        let said = text(&document["extractedText"]);
        let id = text(&document["id"]);
        let search = self.searched(&id, !said.is_empty(), &document["contentFingerprint"])?;
        let content = &document["learningContent"];
        Ok(Reading {
            citations: citations(document, &self.documents()?),
            content_version: version(document),
            version_count: former(document).len() + 1,
            rag_chunk_count: Some(search.passages),
            rag_last_error: search.trouble,
            learning_warning: some("learningWarning"),
            mime: some("mime"),
            extracted_text: said,
            sheets: Vec::new(),
            document: Document {
                name: text(&document["name"]),
                subject: some("subject"),
                folder_id: some("folderId"),
                page_count: amount(&document["pageCount"]).map(|count| count as u32),
                source: some("source"),
                generated_by_ai: document["generatedByAi"] == true,
                artifact_type: some("artifactType"),
                extraction_status: some("extractionStatus"),
                rag_status: Some(search.status),
                rag_stale: search.stale,
                learning_interactive: !content.is_null(),
                learning_item_count: content["items"].as_array().map_or(0, Vec::len),
                id,
            },
        })
    }

    /// A document as the lists show it.
    pub fn brief(&self, id: &str) -> Kept<Document> {
        Ok(self.shown(&self.document(id)?)?.document)
    }

    /// What a document said, the last version first.
    pub fn versions(&self, id: &str) -> Kept<Vec<Version>> {
        let document = self.document(id)?;
        let now = version(&document);
        let versions = former(&document).into_iter().rev();
        let read = |version: Value, current: bool| {
            let markdown = text(&version["markdown"]);
            Version {
                id: text(&version["id"]),
                version: version["version"].as_u64().unwrap_or(now),
                reason: text(&version["reason"]),
                current,
                created_at: text(&version["createdAt"]),
                character_count: length(&markdown),
                markdown,
            }
        };
        let current = read(snapshot(&document, "current"), true);
        Ok(std::iter::once(current).chain(versions.map(|version| read(version, false))).collect())
    }

    pub fn cards(&self, id: &str) -> Kept<Cards> {
        let mut document = self.document(id)?;
        let (version, text) = (version(&document), text(&document["extractedText"]));
        Ok(Cards { content: document["learningContent"].take(), version, text })
    }

    /// Where the file of a document is.
    pub fn original(&self, id: &str) -> Kept<PathBuf> {
        let document = self.document(id)?;
        if made_by_ai(&document) {
            let text = "Un contenu écrit par l'IA n'a pas de fichier d'origine.";
            return Err(refused("DOCUMENT_FILE_NOT_AVAILABLE", text));
        }
        self.file(&text(&document["storedName"])).ok_or_else(unknown)
    }

    /// Every document, oldest first.
    pub fn document_ids(&self) -> Kept<Vec<String>> {
        let mut find = self.database.prepare("SELECT id FROM documents ORDER BY created_at, id")?;
        Ok(find.query_map([], |row| row.get(0))?.collect::<Result<Vec<_>, _>>()?)
    }

    /// The file to show for a page of a document in the correction screen, and whether it is a PDF
    /// to draw that page of. Refused as the server refused it.
    pub fn page_to_show(&self, id: &str, page: u32) -> Kept<(PathBuf, bool)> {
        let document = self.document(id)?;
        if made_by_ai(&document) {
            let text = "Les contenus générés par l'IA n'ont pas de fichier tiers brut à prévisualiser.";
            return Err(refused("DOCUMENT_FILE_NOT_AVAILABLE", text));
        }
        let file = self.file(&text(&document["storedName"])).ok_or_else(|| {
            refused("DOCUMENT_FILE_MISSING", "Le fichier original associé à ce document est introuvable.")
        })?;
        let mime = super::import::resolved_mime(&text(&document["name"]), &text(&document["mime"]));
        if mime.starts_with("image/") {
            if page.max(1) != 1 {
                return Err(refused("DOCUMENT_PAGE_NOT_FOUND", "Cette image ne contient qu'une page."));
            }
            return Ok((file, false));
        }
        if mime != "application/pdf" {
            let text = "L'aperçu visuel OCR est disponible pour les PDF et les images.";
            return Err(refused("DOCUMENT_PREVIEW_UNAVAILABLE", text));
        }
        Ok((file, true))
    }

    /// What the server of a former version was doing when it stopped: told as stopped, as it did
    /// itself when it started again without going on. The files it was bringing in are given back,
    /// with their names, to be brought in here.
    pub fn interrupted(&self) -> Kept<Vec<(String, PathBuf)>> {
        let find = "SELECT type, input_json FROM jobs WHERE status IN ('pending', 'running')";
        let mut find = self.database.prepare(find)?;
        let rows = find
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        // Only a file the server put in its own folder: what the database says is not trusted.
        let staging = self.uploads.join(".pending-imports");
        let staging = staging.canonicalize().ok();
        let mut files = Vec::new();
        for (_, input) in rows.iter().filter(|(kind, _)| kind == "document-upload") {
            let input: Value = serde_json::from_str(input).unwrap_or_default();
            let path = PathBuf::from(text(&input["file"]["path"]));
            let inside =
                path.canonicalize().ok().zip(staging.as_ref()).is_some_and(|(path, staging)| {
                    path.parent() == Some(staging.as_path()) && path.is_file()
                });
            let name = text(&input["file"]["originalname"]);
            if inside && !name.trim().is_empty() {
                files.push((name, path));
            }
        }
        let at = now();
        let stop = "UPDATE jobs SET status = 'failed', updated_at = ?1, completed_at = ?1,
                error_code = 'JOB_INTERRUPTED',
                error_message = 'Le backend a redémarré pendant le traitement.'
            WHERE status IN ('pending', 'running')";
        self.writing(|| Ok(self.database.execute(stop, [&at])?))?;
        Ok(files)
    }

    /// The name is kept without what a file cannot have in its own.
    pub fn rename(&self, id: &str, name: &str) -> Kept<()> {
        self.changing(id, |document| {
            let name = clean(&json!(name), LABEL);
            if !name.is_empty() {
                document["name"] = json!(file_name(&name));
            }
            Ok(())
        })
    }

    /// Into a folder, or out of them all.
    pub fn put_in(&self, id: &str, folder: Option<&str>) -> Kept<()> {
        self.changing(id, |document| {
            if let Some(folder) = folder
                && !self.folders()?.iter().any(|known| known.id == folder)
            {
                return Err(refused("DOCUMENT_FOLDER_NOT_FOUND", "Dossier cible non trouvé."));
            }
            document["folderId"] = json!(folder);
            Ok(())
        })
    }

    fn changing(&self, id: &str, change: impl FnOnce(&mut Value) -> Kept<()>) -> Kept<()> {
        self.writing(|| {
            let mut document = self.document(id)?;
            change(&mut document)?;
            self.hold(document)
        })
    }

    pub fn delete(&self, id: &str) -> Kept<()> {
        let file = self.writing(|| {
            let find = "SELECT stored_name FROM documents WHERE id = ?";
            let file: Option<String> = self.database.query_row(find, [id], |row| row.get(0)).optional()?;
            let file = file.ok_or_else(unknown)?;
            self.database.execute("DELETE FROM documents WHERE id = ?", [id])?;
            // What was drawn from it alone goes with it.
            let forget = "DELETE FROM curriculum_nodes WHERE NOT EXISTS
                (SELECT 1 FROM curriculum_node_sources AS source WHERE source.node_id = curriculum_nodes.id)";
            self.database.execute(forget, [])?;
            self.told(&[id.into()])?;
            Ok(file)
        })?;
        // Without its document, a file that stays is put aside by the upkeep.
        if let Some(file) = self.file(&file) {
            let _ = std::fs::remove_file(file);
        }
        Ok(())
    }

    pub fn create_folder(&self, name: &str) -> Kept<()> {
        let name = clean(&json!(name), LABEL);
        let name = if name.is_empty() { "Nouveau dossier".into() } else { name };
        let mut tail = [0; 3];
        let _ = getrandom::fill(&mut tail);
        let [a, b, c] = tail;
        let id = format!("folder-{}-{a:02x}{b:02x}{c:02x}", Timestamp::now().as_millisecond());
        self.writing(|| {
            let add =
                "INSERT INTO document_folders(id, name, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)";
            self.database.execute(add, (&id, &name, now()))?;
            self.told(&["folders".into()])
        })
    }

    pub fn rename_folder(&self, id: &str, name: &str) -> Kept<()> {
        let name = clean(&json!(name), LABEL);
        self.writing(|| {
            let save = "UPDATE document_folders SET name = IIF(?1 = '', name, ?1), updated_at = ?2
                WHERE id = ?3";
            match self.database.execute(save, (&name, now(), id))? {
                0 => Err(no_folder()),
                _ => self.told(&["folders".into()]),
            }
        })
    }

    /// Its documents stay, out of any folder.
    pub fn delete_folder(&self, id: &str) -> Kept<()> {
        self.writing(|| {
            if self.database.execute("DELETE FROM document_folders WHERE id = ?", [id])? == 0 {
                return Err(no_folder());
            }
            let find = "SELECT id FROM documents WHERE json_extract(payload_json, '$.folderId') = ?";
            let mut find = self.database.prepare(find)?;
            let mut changed = find.query_map([id], |row| row.get(0))?.collect::<Result<Vec<String>, _>>()?;
            let out = "UPDATE documents SET payload_json = json_set(payload_json, '$.folderId', NULL),
                updated_at = ? WHERE json_extract(payload_json, '$.folderId') = ?";
            self.database.execute(out, (now(), id))?;
            changed.push("folders".into());
            self.told(&changed)
        })
    }

    /// A course to write, with its title for only text.
    pub fn create(&self, title: &str, subject: &str) -> Kept<Document> {
        let (title, subject) = (clean(&json!(title), LABEL), clean(&json!(subject), LABEL));
        if title.is_empty() {
            return Err(refused("MANUAL_COURSE_TITLE_REQUIRED", "Donne un titre à ton cours."));
        }
        if subject.is_empty() {
            return Err(refused("MANUAL_COURSE_SUBJECT_REQUIRED", "Choisis la matière du cours."));
        }
        let at = Timestamp::now().as_millisecond();
        let mut tail = [0; 4];
        let _ = getrandom::fill(&mut tail);
        let id = format!("doc-{at}-{:08x}", u32::from_be_bytes(tail));
        let (markdown, file) = (format!("# {title}"), format!("{id}.md"));
        let name = title.rsplit_once('.');
        let name = name.filter(|(_, end)| !end.is_empty() && end.bytes().all(|c| c.is_ascii_alphanumeric()));
        let document = filled(json!({
            "id": id,
            "name": file_name(&format!("{}.md", name.map_or(&*title, |(name, _)| name))),
            "mime": "text/markdown",
            "size": markdown.len(),
            "storedName": file,
            "extractedText": markdown,
            "extractionMethod": "text",
            "uploadedAt": now(),
            "source": "manual",
            "sourceId": format!("manual-course:{at}"),
            "subject": subject,
            "origin": "QuickNote Editor",
            "tags": ["Cours personnel"],
            "artifactType": "manual-course",
            "documentKind": "course",
            "extractionStatus": "ready",
        }));
        let path = self.uploads.join(&file);
        let written = self.writing(|| {
            self.hold(document.clone())?;
            std::fs::create_dir_all(&self.uploads).map_err(unwritten)?;
            replace(&path, markdown.as_bytes())
        });
        if let Err(trouble) = written {
            let _ = std::fs::remove_file(&path);
            return Err(trouble);
        }
        Ok(self.shown(&document)?.document)
    }

    /// What a course says from now on, over that version of it.
    pub fn write_text(&self, id: &str, said: &str, over: u64) -> Kept<()> {
        self.rewrite(id, over, |document| {
            let kind = document["artifactType"].as_str();
            if !document["learningContent"].is_null() || matches!(kind, Some("quiz" | "flashcards")) {
                return Err(refused(
                    "LEARNING_CONTENT_EDIT_REQUIRED",
                    "Utilise l'éditeur structuré pour modifier ce support interactif.",
                ));
            }
            Ok(Text { markdown: said.into(), content: Value::Null, reason: "edit", restored: None })
        })
    }

    /// The questions or the cards of a document from now on.
    pub fn write_cards(&self, id: &str, content: &Value, over: u64) -> Kept<()> {
        let content = learning::content(content)?;
        self.rewrite(id, over, |_| {
            let markdown = learning::written(&content);
            Ok(Text { markdown, content: content.clone(), reason: "structured-edit", restored: None })
        })
    }

    /// Back to what a course said in an older version, as a new one.
    pub fn bring_back(&self, id: &str, older: &str, over: u64) -> Kept<()> {
        self.rewrite(id, over, |document| {
            let older = former(document).into_iter().find(|version| version["id"] == older);
            let mut older = older
                .ok_or_else(|| refused("DOCUMENT_VERSION_NOT_FOUND", "Version du document introuvable."))?;
            Ok(Text {
                markdown: text(&older["markdown"]),
                content: older["learningContent"].take(),
                reason: "restore",
                restored: Some(text(&older["id"])),
            })
        })
    }

    fn rewrite(&self, id: &str, over: u64, said: impl FnOnce(&Value) -> Kept<Text>) -> Kept<()> {
        let mut before = None;
        let written = self.writing(|| {
            let mut document = self.document(id)?;
            if !made_by_ai(&document) && marker(&document["artifactType"]) != "manual-course" {
                return Err(refused(
                    "DOCUMENT_NOT_EDITABLE",
                    "Seuls les cours créés dans QuickNote peuvent être modifiés dans cet éditeur.",
                ));
            }
            let Text { markdown, content, reason, restored } = said(&document)?;
            let current = version(&document);
            if over != current {
                return Err(refused(
                    "DOCUMENT_VERSION_CONFLICT",
                    "Cette fiche a été modifiée ailleurs. Recharge-la avant d'enregistrer.",
                ));
            }
            let markdown = markdown::tidied(&markdown);
            if markdown.is_empty() {
                let text = "Le contenu de la fiche ne peut pas être vide.";
                return Err(refused("EMPTY_DOCUMENT_CONTENT", text));
            }
            if document["extractedText"] == markdown.as_str() && document["learningContent"] == content {
                return Ok(());
            }
            let method = if made_by_ai(&document) { "ai-edited" } else { "manual-edited" };
            document["contentVersions"] = with_version(&document, "original");
            document["pages"] = one_page(&markdown, method);
            document["pageCount"] = json!(1);
            document["extractedText"] = json!(markdown);
            document["extractionMethod"] = json!(method);
            document["contentVersion"] = json!(current + 1);
            document["contentUpdatedAt"] = json!(now());
            document["contentVersionReason"] = json!(reason);
            document["restoredFromVersion"] = json!(restored);
            document["learningContent"] = content;
            document["learningWarning"] = Value::Null;
            let path = self.uploads.join(text(&document["storedName"]));
            self.hold(read_again(document))?;
            before = std::fs::read(&path).ok().map(|bytes| (path.clone(), bytes));
            replace(&path, markdown.as_bytes())
        });
        // The text and its file say the same, or neither changes.
        if written.is_err()
            && let Some((path, bytes)) = before
        {
            let _ = replace(&path, &bytes);
        }
        written
    }

    /// What a file says, page by page, over that version of it.
    pub fn write_pages(&self, id: &str, said: &[Page], over: u64) -> Kept<()> {
        self.writing(|| {
            let mut document = self.document(id)?;
            if made_by_ai(&document) {
                return Err(refused(
                    "OCR_TRANSCRIPT_NOT_APPLICABLE",
                    "La transcription OCR complète est réservée aux documents importés.",
                ));
            }
            let current = version(&document);
            if over != current {
                return Err(refused(
                    "OCR_TRANSCRIPT_VERSION_CONFLICT",
                    "Le texte OCR a été modifié ailleurs. Recharge le document avant d’enregistrer.",
                ));
            }
            if said.iter().any(|page| page.page_number == 0)
                || !learning::different(said.iter().map(|page| page.page_number))
            {
                let text = "La liste des pages de transcription est invalide.";
                return Err(refused("OCR_TRANSCRIPT_PAGES_INVALID", text));
            }
            let mut pages = pages(&document);
            let of = |page: &Value| said.iter().find(|said| page["pageNumber"] == said.page_number);
            if said.len() != pages.len() || pages.iter().any(|page| of(page).is_none()) {
                return Err(refused(
                    "OCR_TRANSCRIPT_PAGES_INCOMPLETE",
                    "Toutes les pages du document doivent être présentes dans la transcription.",
                ));
            }
            let long = |page: &Page| length(&page.text.replace("\r\n", "\n"));
            if said.iter().map(long).sum::<usize>() > LONGEST {
                return Err(refused(
                    "OCR_TRANSCRIPT_TOO_LARGE",
                    "La transcription dépasse la taille maximale autorisée.",
                ));
            }
            let (at, mut changed) = (now(), false);
            for page in &mut pages {
                let text = tidy(of(page).map_or("", |said| &said.text));
                changed |= page["text"] != text.as_str();
                page["textLength"] = json!(length(&text));
                page["text"] = json!(text);
                page["manualTranscriptEdited"] = json!(true);
                page["manualTranscriptEditedAt"] = json!(at);
            }
            let texts: Vec<_> = pages.iter().map(|page| text(&page["text"])).collect();
            let text = tidy(&texts.join("\n\n"));
            if text.is_empty() {
                let text = "La transcription complète ne peut pas être vide.";
                return Err(refused("OCR_TRANSCRIPT_TEXT_REQUIRED", text));
            }
            if !changed {
                return Ok(());
            }
            document["contentVersions"] = with_version(&document, "ocr-extraction");
            document["extractedText"] = json!(text);
            document["pageCount"] = json!(pages.len());
            document["pages"] = json!(pages);
            document["contentVersion"] = json!(current + 1);
            document["contentUpdatedAt"] = json!(at);
            document["contentVersionReason"] = json!("ocr-transcript-edit");
            count(&mut document, "manualTranscriptEdits", "lastManualTranscriptEditAt", &at);
            self.hold(read_again(document))
        })
    }

    /// A document with all it holds. One whose file is gone is not there any more.
    /// The passages an answer rests on, as they are in their courses. A course since deleted
    /// leaves its passages out.
    pub fn quotes(&self, wanted: &[Wanted]) -> Kept<Quotes> {
        let mut quotes = Quotes::default();
        let mut read: Vec<(String, Option<Value>)> = Vec::new();
        for wanted in wanted {
            let known = read.iter().position(|(id, _)| *id == wanted.document);
            let at = match known {
                Some(at) => at,
                None => {
                    let found = match self.document(&wanted.document) {
                        Ok(document) => Some(document),
                        Err(trouble) if trouble.code == "DOCUMENT_NOT_FOUND" => None,
                        Err(trouble) => return Err(trouble),
                    };
                    if let Some(document) = &found {
                        quotes.courses.push(quoted(document));
                    }
                    read.push((wanted.document.clone(), found));
                    read.len() - 1
                }
            };
            let Some(document) = &read[at].1 else {
                quotes.passages.push(None);
                continue;
            };
            let course = read[..at].iter().filter(|(_, found)| found.is_some()).count();
            let chunks = document["chunks"].as_array().map_or(&[][..], Vec::as_slice);
            let named = |value: &Value| match value {
                Value::Number(number) => number.to_string(),
                value => text(value),
            };
            let same = |chunk: &&Value| {
                let id = [&chunk["id"], &chunk["chunkId"]].into_iter().find(|id| truthy(id));
                wanted.chunk.as_deref().is_some_and(|wanted| id.is_some_and(|id| named(id) == wanted))
            };
            let chunk = chunks.iter().find(same);
            let mut words = chunk.map(|chunk| text(&either(chunk, &["text", "content"]))).unwrap_or_default();
            let page = chunk
                .and_then(|chunk| amount(&either(chunk, &["pageNumber", "page"])))
                .map(|page| page as u32)
                .or(wanted.page);
            if words.is_empty() {
                words = self.filed_text(&wanted.document, wanted.chunk.as_deref())?;
            }
            if words.is_empty() && chunks.is_empty() {
                // A course without passages of its own was searched page by page.
                let pages = &quotes.courses[course].pages;
                let on = pages.iter().find(|shown| Some(shown.page_number) == page);
                words = on.map(|shown| shown.text.clone()).unwrap_or_default();
            }
            quotes.passages.push(Some(Quote { course, page, text: words }));
        }
        Ok(quotes)
    }

    /// The words of a passage as the search by meaning keeps them, whatever its model.
    fn filed_text(&self, document: &str, chunk: Option<&str>) -> Kept<String> {
        let Some(chunk) = chunk else { return Ok(String::new()) };
        let find = "SELECT text FROM rag_chunks WHERE document_id = ? AND chunk_id = ? LIMIT 1";
        let mut find = self.database.prepare_cached(find)?;
        Ok(find.query_row([document, chunk], |row| row.get::<_, String>(0)).optional()?.unwrap_or_default())
    }

    pub(super) fn document(&self, id: &str) -> Kept<Value> {
        let find = "SELECT payload_json, stored_name FROM documents WHERE id = ?";
        let mut find = self.database.prepare_cached(find)?;
        let row = find.query_row([id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)));
        let (document, file) = row.optional()?.ok_or_else(unknown)?;
        if self.file(&file).is_none() {
            return Err(unknown());
        }
        let mut document: Value = serde_json::from_str(&document).map_err(|_| unknown())?;
        let find = "SELECT payload_json FROM document_pages WHERE document_id = ? ORDER BY page_number";
        let mut find = self.database.prepare_cached(find)?;
        let pages = find.query_map([id], |row| row.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
        let pages: Vec<Value> = pages.iter().filter_map(|page| serde_json::from_str(page).ok()).collect();
        if !pages.is_empty() {
            document["pages"] = json!(pages);
        }
        Ok(woken(document))
    }

    /// Writes a document in the place of the one it was, or as a new one.
    pub(super) fn hold(&self, document: Value) -> Kept<()> {
        let document = kept(document);
        let id = text(&document["id"]);
        let or = |value: &Value, otherwise: &str| {
            let text = text(value);
            if text.is_empty() { otherwise.to_string() } else { text }
        };
        let at = now();
        let made = or(&document["uploadedAt"], &or(&document["syncedAt"], &at));
        let save = "INSERT INTO documents(id, name, mime, size, stored_name, extracted_text, payload_json,
                created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(id) DO UPDATE SET name = excluded.name, mime = excluded.mime, size = excluded.size,
                stored_name = excluded.stored_name, extracted_text = excluded.extracted_text,
                payload_json = excluded.payload_json, updated_at = excluded.updated_at";
        self.database.prepare_cached(save)?.execute(params![
            id,
            or(&document["name"], "Document"),
            or(&document["mime"], "application/octet-stream"),
            amount(&document["size"]).unwrap_or_default() as i64,
            text(&document["storedName"]),
            text(&document["extractedText"]),
            document.to_string(),
            made,
            at,
        ])?;
        self.database.prepare_cached("DELETE FROM document_pages WHERE document_id = ?")?.execute([&id])?;
        let add = "INSERT INTO document_pages(document_id, page_number, text, payload_json)
            VALUES (?, ?, ?, ?)";
        let mut add = self.database.prepare_cached(add)?;
        for page in document["pages"].as_array().into_iter().flatten() {
            let number = amount(&page["pageNumber"]).unwrap_or(1.0) as i64;
            add.execute((&id, number, text(&page["text"]), page.to_string()))?;
        }
        self.told(&[id])
    }

    /// Says to the server which documents changed, or that the « folders » did.
    fn told(&self, changed: &[String]) -> Kept<()> {
        let find = "SELECT value_json FROM app_state WHERE key = 'documents-changed'";
        let journal: Option<String> = self.database.query_row(find, [], |row| row.get(0)).optional()?;
        let journal: Value = journal.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        let mut last = journal["last"].as_u64().unwrap_or_default();
        let mut items = journal["items"].as_array().cloned().unwrap_or_default();
        for one in changed {
            last += 1;
            items.push(json!([last, one]));
        }
        items.drain(..items.len().saturating_sub(TOLD));
        let save = "INSERT INTO app_state(key, value_json, updated_at) VALUES ('documents-changed', ?, ?)
            ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at";
        self.database.execute(save, (json!({ "last": last, "items": items }).to_string(), now()))?;
        Ok(())
    }

    /// Where a file of that name is, if it is there.
    pub(super) fn file(&self, name: &str) -> Option<PathBuf> {
        let bare = !name.is_empty() && !name.contains(['/', '\\', ':']);
        Some(self.uploads.join(name)).filter(|path| bare && path.is_file())
    }

    fn searched(&self, id: &str, readable: bool, print: &Value) -> Kept<Search> {
        let nothing =
            |status: &str, stale| Search { status: status.into(), stale, passages: 0, trouble: None };
        if !readable {
            return Ok(nothing("disabled", false));
        }
        let find = "SELECT status, chunk_count, error_message, content_hash, error_code FROM rag_index_state
            WHERE document_id = ?";
        let mut find = self.database.prepare_cached(find)?;
        let known = find.query_row([id], |row| {
            let mut search =
                Search { status: row.get(0)?, stale: false, passages: row.get(1)?, trouble: row.get(2)? };
            if row.get::<_, Option<String>>(4)?.as_deref() == Some(UNREACHED) {
                (search.status, search.trouble) = ("words".into(), Some(WITHOUT.into()));
            }
            Ok((search, row.get::<_, Option<String>>(3)?))
        });
        Ok(match known.optional()? {
            None => nothing("pending", true),
            Some((search, of)) if of.is_some() && of.as_deref() == print.as_str() => search,
            Some((search, _)) => Search { status: "pending".into(), stale: true, ..search },
        })
    }
}

/// A line of the list, whether it can be read, and what it says in short.
fn summary(row: &Row<'_>) -> rusqlite::Result<(Document, bool, Value)> {
    let said: Value = serde_json::from_str(&row.get::<_, String>(4)?).unwrap_or_default();
    let some = |field: &str| Some(text(&said[field])).filter(|text| !text.is_empty());
    let long = amount(&said["textLength"]).unwrap_or_default().max(row.get(3)?);
    let document = Document {
        id: row.get(0)?,
        name: row.get(1)?,
        subject: some("subject"),
        folder_id: some("folderId"),
        page_count: amount(&said["pageCount"]).map(|count| count as u32),
        source: Some(some("source").unwrap_or("manual".into())),
        generated_by_ai: truthy(&said["generatedByAi"]),
        artifact_type: some("artifactType"),
        extraction_status: some("extractionStatus"),
        rag_status: None,
        rag_stale: false,
        learning_interactive: row.get::<_, Option<bool>>(6)? == Some(true),
        learning_item_count: row.get(5)?,
    };
    Ok((document, long > 0.0, held(&said["contentFingerprint"])))
}

/// What follows from the text is worked out again: it changed.
pub(super) fn read_again(mut document: Value) -> Value {
    document["chunks"] = json!([]);
    document["ocrQuality"] = Value::Null;
    document["extractionStatus"] = json!("processing");
    filled(document)
}

/// One more of what the student put right by hand, and when.
pub(super) fn count(document: &mut Value, field: &str, last: &str, at: &str) {
    if !document["ocrMeta"].is_object() {
        document["ocrMeta"] = json!({});
    }
    let made = amount(&document["ocrMeta"][field]).unwrap_or_default().max(0.0);
    document["ocrMeta"][field] = json!(made as u64 + 1);
    document["ocrMeta"][last] = json!(at);
}

fn marker(value: &Value) -> String {
    trim(&plain(&text(value))).into()
}

pub(super) fn made_by_ai(document: &Value) -> bool {
    let tagged = document["tags"].as_array().into_iter().flatten().any(|tag| marker(tag) == "genere par ia");
    document["generatedByAi"] == true || marker(&document["source"]) == "ai" || tagged
}

/// A name that a file can have too.
pub(super) fn file_name(name: &str) -> String {
    let safe = |c: char| if "<>:\"/\\|?*".contains(c) || c < ' ' { '_' } else { c };
    let name: String = trim(name).chars().map(safe).collect();
    let words = name.split(space).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ");
    let name = cut(&words, NAME);
    if name.is_empty() { "document".into() } else { name.into() }
}

/// Puts this in the file, all of it or nothing.
pub(super) fn replace(path: &Path, bytes: &[u8]) -> Kept<()> {
    let mut half = path.as_os_str().to_owned();
    half.push(".edit.tmp");
    let half = PathBuf::from(half);
    let lost = |error| {
        let _ = std::fs::remove_file(&half);
        unwritten(error)
    };
    std::fs::write(&half, bytes).map_err(lost)?;
    // An antivirus may be reading the former one.
    for pause in [20, 40, 60, 80, 100] {
        if std::fs::rename(&half, path).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(pause));
    }
    std::fs::rename(&half, path).map_err(lost)
}

/// The text of a page without the « -- 2 of 3 -- » the reading of a PDF leaves at its end.
fn unnumbered(text: &str) -> String {
    let text = text.trim_end();
    let last = text.lines().last().unwrap_or_default();
    let inside = last.strip_prefix("-- ").and_then(|rest| rest.strip_suffix(" --"));
    let count = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    match inside.and_then(|inside| inside.split_once(" of ")) {
        Some((page, pages)) if count(page) && count(pages) => {
            text[..text.len() - last.len()].trim_end().into()
        }
        _ => text.into(),
    }
}

/// A course as the preview of a chat answer shows it: lighter than [`Store::reading`], which also
/// looks at what the search made of it and at every other document.
fn quoted(document: &Value) -> Quoted {
    let some = |field: &str| Some(text(&document[field])).filter(|text| !text.is_empty());
    let content = &document["learningContent"];
    let document_ = Document {
        id: text(&document["id"]),
        name: text(&document["name"]),
        subject: some("subject"),
        folder_id: some("folderId"),
        page_count: amount(&document["pageCount"]).map(|count| count as u32),
        source: some("source"),
        generated_by_ai: document["generatedByAi"] == true,
        artifact_type: some("artifactType"),
        extraction_status: some("extractionStatus"),
        learning_interactive: !content.is_null(),
        learning_item_count: content["items"].as_array().map_or(0, Vec::len),
        ..Document::default()
    };
    let pages = document["pages"].as_array().map_or(&[][..], Vec::as_slice);
    // As the reader shows it: page by page for a file, whole for what was written here.
    let pages = match document_.written() || document_.playable() || pages.is_empty() {
        true => vec![Page { page_number: 1, text: text(&document["extractedText"]) }],
        false => pages
            .iter()
            .enumerate()
            .map(|(at, page)| {
                let number = amount(&page["pageNumber"]).map_or(at as u32 + 1, |number| number as u32);
                Page { page_number: number, text: unnumbered(&text(&page["text"])) }
            })
            .collect(),
    };
    Quoted { document: document_, mime: some("mime"), pages }
}

pub(super) fn unknown() -> Trouble {
    refused("DOCUMENT_NOT_FOUND", "Document non trouvé.")
}

fn no_folder() -> Trouble {
    refused("DOCUMENT_FOLDER_NOT_FOUND", "Dossier non trouvé.")
}

/// Undoes what the database was told with it.
pub(super) fn unwritten(error: std::io::Error) -> Trouble {
    refused(BROKEN, &format!("Le fichier de ce cours n'a pas pu être enregistré : {error}."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_loses_its_number_and_nothing_else() {
        assert_eq!(unnumbered("La cellule.\n\n-- 2 of 3 --\n"), "La cellule.");
        assert_eq!(unnumbered("-- 1 of 1 --"), "");
        for text in ["La cellule.", "-- un of 3 --", "a -- 2 of 3 --", ""] {
            assert_eq!(unnumbered(text), text);
        }
    }

    #[test]
    fn a_name_keeps_what_comes_before_a_slash() {
        assert_eq!(file_name(" Suites 1/2 :  le\tcours "), "Suites 1_2 _ le_cours");
        assert_eq!(file_name("   "), "document");
    }
}
