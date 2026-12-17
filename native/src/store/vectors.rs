//! The pieces of the courses as the server filed them for the search by meaning, and what their
//! documents hold for the search by words.

use serde_json::Value;

use super::loose::{amount, clean, cut, list, text, trim, truthy};
use super::{Kept, Store};

/// How much of a piece is read.
const PIECE: usize = 4000;

/// A document, as it is looked into.
#[derive(Debug, Clone, Default)]
pub struct Course {
    pub id: String,
    pub name: String,
    pub subject: Option<String>,
    pub origin: Option<String>,
    pub source: String,
    pub tags: Vec<String>,
    pub by_ai: bool,
    pub artifact: Option<String>,
    pub kind: String,
    pub quality: Option<String>,
    /// Nothing when only the list was asked for.
    pub text: String,
    pub pieces: Vec<Piece>,
    /// How much it holds, read or not.
    pub length: usize,
    pub mime: String,
}

#[derive(Debug, Clone)]
pub struct Piece {
    pub id: String,
    pub page: Option<u32>,
    pub kind: String,
    pub text: String,
}

/// A piece, filed by its meaning.
pub struct Filed {
    pub document: String,
    pub id: String,
    pub rank: i64,
    pub vector: Vec<f32>,
    pub text: String,
    pub about: Value,
    pub priority: i64,
}

impl Store {
    /// All the documents, without what they hold, from the first that came in, less those whose
    /// file is gone.
    pub fn courses(&self) -> Kept<Vec<Course>> {
        let find = "SELECT id, name, summary_json, extracted_text_length, mime, stored_name
            FROM document_summary_view ORDER BY created_at ASC, id ASC";
        let mut find = self.database.prepare_cached(find)?;
        let courses = find.query_map([], |row| {
            if self.file(&row.get::<_, String>(5)?).is_none() {
                return Ok(None);
            }
            let said: Value = serde_json::from_str(&row.get::<_, String>(2)?).unwrap_or_default();
            let length =
                amount(&said["textLength"]).filter(|length| *length > 0.0).map(|length| length as usize);
            let length = length.unwrap_or(row.get::<_, Option<i64>>(3)?.unwrap_or_default() as usize);
            Ok(Some(Course {
                id: row.get(0)?,
                name: row.get(1)?,
                length,
                mime: row.get(4)?,
                ..course(&said)
            }))
        })?;
        Ok(courses.filter_map(Result::transpose).collect::<Result<_, _>>()?)
    }

    /// Those documents with what they hold, less those whose file is gone.
    pub fn opened(&self, courses: &[Course], wanted: impl Fn(&Course) -> bool) -> Kept<Vec<Course>> {
        let mut opened = Vec::new();
        for known in courses.iter().filter(|course| wanted(course)) {
            let document = match self.document(&known.id) {
                Ok(document) => document,
                Err(trouble) if trouble.code == "DOCUMENT_NOT_FOUND" => continue,
                Err(trouble) => return Err(trouble),
            };
            let mut open = course(&document);
            open.text = trim(&text(&document["extractedText"])).into();
            for piece in list(&document["chunks"]) {
                let said = text(&piece["text"]);
                if trim(&said).is_empty() {
                    continue;
                }
                let (id, kind) = (text(&piece["id"]), text(&piece["kind"]));
                open.pieces.push(Piece {
                    id: if id.is_empty() {
                        format!("{}:chunk:{}", known.id, open.pieces.len() + 1)
                    } else {
                        id
                    },
                    page: amount(&piece["pageNumber"]).map(|page| page as u32).filter(|page| *page > 0),
                    kind: if kind.is_empty() { open.kind.clone() } else { kind },
                    text: cut(trim(&said), PIECE).into(),
                });
            }
            opened.push(open);
        }
        Ok(opened)
    }

    /// Goes through the pieces filed with that model, one at a time.
    pub fn filed(&self, model: &str, mut each: impl FnMut(Filed)) -> Kept<()> {
        let find =
            "SELECT document_id, chunk_id, chunk_index, embedding_blob, text, metadata_json, source_priority
            FROM rag_chunks WHERE embedding_model = ? ORDER BY document_id ASC, chunk_index ASC";
        let mut find = self.database.prepare_cached(find)?;
        let mut rows = find.query([model])?;
        while let Some(row) = rows.next()? {
            let number = |bytes: &[u8]| f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            each(Filed {
                document: row.get(0)?,
                id: row.get(1)?,
                rank: row.get(2)?,
                vector: row.get_ref(3)?.as_blob().unwrap_or_default().chunks_exact(4).map(number).collect(),
                text: row.get(4)?,
                about: serde_json::from_str(&row.get::<_, String>(5)?).unwrap_or_default(),
                priority: row.get(6)?,
            });
        }
        Ok(())
    }
}

fn course(said: &Value) -> Course {
    let some = |value: &Value| Some(text(value)).filter(|text| !text.is_empty());
    let mut tags: Vec<String> = Vec::new();
    for tag in list(&said["tags"]) {
        let tag = trim(&text(tag)).to_string();
        if !tag.is_empty() && !tags.contains(&tag) && tags.len() < 12 {
            tags.push(tag);
        }
    }
    Course {
        id: text(&said["id"]),
        name: text(&said["name"]),
        subject: some(&said["subject"]),
        origin: some(&said["origin"]),
        source: some(&said["source"]).unwrap_or("manual".into()),
        tags,
        by_ai: truthy(&said["generatedByAi"]),
        artifact: some(&said["artifactType"]),
        kind: some(&said["documentKind"]).unwrap_or("unknown".into()),
        quality: Some(clean(&said["ocrQuality"]["level"], 40)).filter(|quality| !quality.is_empty()),
        length: amount(&said["textLength"]).unwrap_or_default() as usize,
        mime: text(&said["mime"]),
        ..Course::default()
    }
}
