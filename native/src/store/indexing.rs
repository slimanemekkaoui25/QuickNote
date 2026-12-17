//! A document made ready to be looked for, as the server does it: its notions drawn in the graph of
//! the courses, then its passages filed with the figures a small AI gives of each.

use rusqlite::OptionalExtension;
use serde_json::{Value, json};

use super::filing::{Passage, fingerprint, passages};
use super::loose::text;
use super::projection::{Drawing, VERSION, draw};
use super::{Kept, Store, now};

/// Why figures could not be had.
#[derive(Debug, Clone, PartialEq)]
pub struct Unfigured {
    pub code: String,
    pub text: String,
}

/// What gives the figures of some texts, all of the same length.
pub type Figures<'f> = dyn FnMut(&[String]) -> Result<Vec<Vec<f64>>, Unfigured> + 'f;

/// How many texts are asked for at once.
const AT_ONCE: usize = 16;

fn bytes(figures: &[f32]) -> Vec<u8> {
    figures.iter().flat_map(|figure| figure.to_le_bytes()).collect()
}

/// A passage filed before, as it is kept.
struct Filed {
    hash: String,
    dimension: i64,
    figures: Vec<f32>,
    created: String,
}

impl Store {
    /// The document as the server reads it to make it ready.
    pub fn whole(&self, id: &str) -> Kept<Value> {
        self.document(id)
    }

    fn graph_state(&self, document: &str) -> Kept<Option<Value>> {
        let find = "SELECT schema_version, source_hash, status, node_count, assertion_count, error_code,
            error_message, updated_at FROM curriculum_projection_state WHERE document_id = ?";
        let row = self.database.prepare_cached(find)?.query_row([document], |row| {
            let text = |at| row.get::<_, Option<String>>(at).map(Option::unwrap_or_default);
            Ok(json!({
                "documentId": document,
                "schemaVersion": text(0)?,
                "sourceHash": Some(text(1)?).filter(|hash| !hash.is_empty()),
                "status": text(2)?,
                "nodeCount": row.get::<_, Option<i64>>(3)?.unwrap_or_default(),
                "assertionCount": row.get::<_, Option<i64>>(4)?.unwrap_or_default(),
                "errorCode": Some(text(5)?).filter(|code| !code.is_empty()),
                "errorMessage": Some(text(6)?).filter(|said| !said.is_empty()),
                "updatedAt": text(7)?,
            }))
        });
        Ok(row.optional()?)
    }

    #[allow(clippy::too_many_arguments)]
    fn mark_graph(
        &self,
        document: &str,
        hash: Option<&str>,
        status: &str,
        nodes: usize,
        links: usize,
        failure: Option<(&str, &str)>,
        at: &str,
    ) -> Kept<()> {
        let mark = "INSERT INTO curriculum_projection_state(document_id, schema_version, source_hash, status,
                node_count, assertion_count, error_code, error_message, updated_at)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(document_id) DO UPDATE SET
                schema_version = excluded.schema_version, source_hash = excluded.source_hash,
                status = excluded.status, node_count = excluded.node_count,
                assertion_count = excluded.assertion_count, error_code = excluded.error_code,
                error_message = excluded.error_message, updated_at = excluded.updated_at";
        let (code, said) = failure.unzip();
        self.database.prepare_cached(mark)?.execute((
            document,
            VERSION,
            hash,
            status,
            nodes as i64,
            links as i64,
            code,
            said,
            at,
        ))?;
        Ok(())
    }

    /// Puts what a document teaches in the graph, in place of what it taught before.
    fn redraw(&self, drawing: &Drawing, at: &str) -> Kept<()> {
        self.writing(|| {
            let document = drawing.document.as_str();
            self.database.execute("DELETE FROM curriculum_assertions WHERE document_id = ?", [document])?;
            self.database.execute("DELETE FROM curriculum_node_sources WHERE document_id = ?", [document])?;
            let node = "INSERT INTO curriculum_nodes(id, schema_version, kind, canonical_key, label, payload_json,
                    created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
                ON CONFLICT(id) DO UPDATE SET
                    schema_version = excluded.schema_version, kind = excluded.kind,
                    canonical_key = excluded.canonical_key, label = excluded.label,
                    payload_json = excluded.payload_json, updated_at = excluded.updated_at";
            let source = "INSERT INTO curriculum_node_sources(document_id, node_id, confidence, evidence_json,
                created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?)";
            for each in &drawing.nodes {
                let payload = each.payload.to_string();
                self.database.prepare_cached(node)?.execute((&each.id, VERSION, each.kind, &each.key, &each.label, payload, at, at))?;
                let evidence = each.evidence().to_string();
                self.database.prepare_cached(source)?.execute((document, &each.id, each.confidence, evidence, at, at))?;
            }
            let link = "INSERT INTO curriculum_assertions(id, schema_version, document_id, source_node_id,
                    target_node_id, relation, confidence, page_number, chunk_id, evidence_json, created_at, updated_at)
                VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)";
            for each in &drawing.links {
                // Always a whole number.
                let page = each.page.map(|page| page as i64);
                let evidence = each.evidence().to_string();
                let row = (&each.id, VERSION, document, &each.from, &each.to, each.relation, each.confidence, page, &each.passage, evidence, at, at);
                self.database.prepare_cached(link)?.execute(row)?;
            }
            self.mark_graph(document, Some(&drawing.hash), drawing.status, drawing.nodes.len(), drawing.links.len(), None, at)?;
            let orphans = "DELETE FROM curriculum_nodes WHERE NOT EXISTS (
                SELECT 1 FROM curriculum_node_sources source WHERE source.node_id = curriculum_nodes.id)";
            self.database.execute(orphans, [])?;
            Ok(())
        })
    }

    /// What a document teaches, drawn again unless it is already as it should be.
    pub fn project(&self, document: &Value, force: bool) -> Value {
        let id = text(&document["id"]);
        let drawing = draw(document);
        let tried = (|| -> Result<Value, (String, String)> {
            let drawing =
                drawing.clone().map_err(|refusal| (refusal.code.to_string(), refusal.text.to_string()))?;
            let failed = |trouble: super::Trouble| (trouble.code, trouble.text);
            let known = self.graph_state(&id).map_err(failed)?;
            if let Some(known) = known.filter(|known| {
                !force
                    && known["schemaVersion"] == VERSION
                    && known["sourceHash"] == drawing.hash.as_str()
                    && ["projected", "sparse"].contains(&known["status"].as_str().unwrap_or_default())
            }) {
                let mut said = json!({ "ok": true });
                said.as_object_mut().unwrap().extend(known.as_object().cloned().unwrap_or_default());
                said["skipped"] = json!(true);
                return Ok(said);
            }
            let (nodes, links) = (drawing.nodes.len(), drawing.links.len());
            self.mark_graph(&id, Some(&drawing.hash), "pending", nodes, links, None, &now())
                .map_err(failed)?;
            self.redraw(&drawing, &now()).map_err(failed)?;
            let state = self.graph_state(&id).map_err(failed)?.unwrap_or_default();
            let mut said = json!({ "ok": true });
            said.as_object_mut().unwrap().extend(state.as_object().cloned().unwrap_or_default());
            said["skipped"] = json!(false);
            Ok(said)
        })();
        tried.unwrap_or_else(|(code, said)| {
            let said = super::filing::line(&json!(said), 500);
            if !id.is_empty() {
                let (hash, nodes, links) = match &drawing {
                    Ok(drawing) => (Some(drawing.hash.as_str()), drawing.nodes.len(), drawing.links.len()),
                    Err(_) => (None, 0, 0),
                };
                if let Err(trouble) = self.mark_graph(&id, hash, "failed", nodes, links, Some((&code, &said)), &now()) {
                    let said = super::filing::line(&json!(trouble.text), 500);
                    return json!({ "ok": false, "status": "failed", "documentId": id, "code": trouble.code, "error": said });
                }
            }
            json!({ "ok": false, "status": "failed", "documentId": if id.is_empty() { Value::Null } else { json!(id) }, "code": code, "error": said })
        })
    }

    fn filed_before(&self, document: &str, model: &str) -> Kept<Vec<(String, Filed)>> {
        let find = "SELECT chunk_id, content_hash, embedding_dim, embedding_blob, created_at FROM rag_chunks
            WHERE document_id = ? AND embedding_model = ? ORDER BY chunk_index ASC";
        let mut find = self.database.prepare_cached(find)?;
        let rows = find.query_map([document, model], |row| {
            let blob: Vec<u8> = row.get::<_, Option<Vec<u8>>>(3)?.unwrap_or_default();
            let figures = blob
                .chunks_exact(4)
                .map(|four| f32::from_le_bytes([four[0], four[1], four[2], four[3]]))
                .collect();
            let filed = Filed {
                hash: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                dimension: row.get::<_, Option<i64>>(2)?.unwrap_or_default(),
                figures,
                created: row.get::<_, Option<String>>(4)?.unwrap_or_default(),
            };
            Ok((row.get::<_, String>(0)?, filed))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    #[allow(clippy::too_many_arguments)]
    fn mark_filing(
        &self,
        document: &str,
        model: &str,
        status: &str,
        count: usize,
        failure: Option<(&str, &str)>,
        hash: &str,
    ) -> Kept<()> {
        let mark =
            "INSERT INTO rag_index_state(document_id, embedding_model, status, chunk_count, error_code,
                error_message, content_hash, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(document_id) DO UPDATE SET
                embedding_model = excluded.embedding_model, status = excluded.status,
                chunk_count = excluded.chunk_count, error_code = excluded.error_code,
                error_message = excluded.error_message, content_hash = excluded.content_hash,
                updated_at = excluded.updated_at";
        let (code, said) = failure.unzip();
        self.database.prepare_cached(mark)?.execute((
            document,
            model,
            status,
            count as i64,
            code,
            said,
            hash,
            now(),
        ))?;
        Ok(())
    }

    /// Files these passages and their figures in place of the ones before.
    fn file_all(
        &self,
        document: &str,
        model: &str,
        filed: &[(Passage, Vec<f32>, i64, Option<String>)],
        status: &str,
        hash: &str,
    ) -> Kept<()> {
        self.writing(|| {
            let at = now();
            if filed.is_empty() {
                let gone = "DELETE FROM rag_chunks WHERE document_id = ? AND embedding_model = ?";
                self.database.execute(gone, [document, model])?;
            }
            let keep = "INSERT INTO rag_chunks(id, document_id, chunk_id, chunk_index, content_hash, embedding_model,
                    embedding_dim, embedding_blob, text, metadata_json, source_priority, created_at, updated_at)
                VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                ON CONFLICT(document_id, chunk_id, embedding_model) DO UPDATE SET
                    chunk_index = excluded.chunk_index, content_hash = excluded.content_hash,
                    embedding_dim = excluded.embedding_dim, embedding_blob = excluded.embedding_blob,
                    text = excluded.text, metadata_json = excluded.metadata_json,
                    source_priority = excluded.source_priority, updated_at = excluded.updated_at";
            for (passage, figures, dimension, created) in filed {
                let row = (
                    format!("{document}:{model}:{}", passage.id),
                    document,
                    &passage.id,
                    passage.index as i64,
                    &passage.hash,
                    model,
                    if *dimension != 0 { *dimension } else { figures.len() as i64 },
                    // Made of length 1 again as they are written, as the server does: that changes the
                    // last bit now and then.
                    bytes(&unit(&figures.iter().map(|figure| f64::from(*figure)).collect::<Vec<_>>())),
                    &passage.text,
                    passage.metadata.to_string(),
                    passage.priority,
                    created.clone().unwrap_or_else(|| at.clone()),
                    &at,
                );
                self.database.prepare_cached(keep)?.execute(row)?;
            }
            if !filed.is_empty() {
                let names: Vec<&str> = filed.iter().map(|(passage, ..)| passage.id.as_str()).collect();
                let gone = "DELETE FROM rag_chunks WHERE document_id = ? AND embedding_model = ? AND chunk_id NOT IN (
                    SELECT value FROM json_each(?))";
                self.database.execute(gone, (document, model, json!(names).to_string()))?;
            }
            let mark = "INSERT INTO rag_index_state(document_id, embedding_model, status, chunk_count, error_code,
                    error_message, content_hash, updated_at) VALUES (?, ?, ?, ?, NULL, NULL, ?, ?)
                ON CONFLICT(document_id) DO UPDATE SET
                    embedding_model = excluded.embedding_model, status = excluded.status,
                    chunk_count = excluded.chunk_count, error_code = excluded.error_code,
                    error_message = excluded.error_message, content_hash = excluded.content_hash,
                    updated_at = excluded.updated_at";
            self.database.execute(mark, (document, model, status, filed.len() as i64, hash, &at))?;
            Ok(())
        })
    }

    /// Files the passages of a document with their figures, unless they already are.
    pub fn file_passages(
        &self,
        document: &Value,
        model: &str,
        figures: &mut Figures,
        force: bool,
    ) -> Kept<Value> {
        let id = text(&document["id"]);
        if id.is_empty() {
            return Ok(json!({ "ok": false, "status": "disabled", "reason": "missing-document" }));
        }
        let passages = passages(document);
        let hash = fingerprint(document, &passages);
        if passages.is_empty() {
            self.file_all(&id, model, &[], "disabled", &hash)?;
            return Ok(json!({ "ok": true, "status": "disabled", "documentId": id, "chunkCount": 0 }));
        }
        let find = "SELECT content_hash, embedding_model, status, chunk_count FROM rag_index_state WHERE document_id = ?";
        let known = self.database.prepare_cached(find)?.query_row([&id], |row| {
            Ok((
                row.get::<_, Option<String>>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<i64>>(3)?,
            ))
        });
        if let Some((Some(known), Some(known_model), Some(status), count)) = known.optional()?
            && !force
            && known == hash
            && known_model == model
            && status == "indexed"
        {
            let count = count.filter(|count| *count != 0).unwrap_or(passages.len() as i64);
            return Ok(
                json!({ "ok": true, "status": "indexed", "documentId": id, "chunkCount": count, "skipped": true }),
            );
        }
        self.mark_filing(&id, model, "pending", passages.len(), None, &hash)?;

        let before = self.filed_before(&id, model)?;
        let mut done: Vec<(Passage, Vec<f32>, i64, Option<String>)> = Vec::new();
        let mut asked: Vec<Passage> = Vec::new();
        for passage in &passages {
            let kept_ = before.iter().find(|(name, _)| *name == passage.id).map(|(_, filed)| filed);
            match kept_ {
                Some(filed) if !force && filed.hash == passage.hash && !filed.figures.is_empty() => {
                    done.push((
                        passage.clone(),
                        filed.figures.clone(),
                        filed.dimension,
                        Some(filed.created.clone()),
                    ));
                }
                _ => asked.push(passage.clone()),
            }
        }
        for batch in asked.chunks(AT_ONCE) {
            let texts: Vec<String> = batch.iter().map(|passage| passage.text.clone()).collect();
            match figures(&texts) {
                Ok(found) => {
                    let dimension = found.first().map_or(0, Vec::len) as i64;
                    for (passage, found) in batch.iter().zip(found) {
                        let found: Vec<f32> = unit(&found);
                        done.push((passage.clone(), found, dimension, None));
                    }
                }
                Err(failed) => {
                    let failure = Some((failed.code.as_str(), failed.text.as_str()));
                    self.mark_filing(&id, model, "failed", passages.len(), failure, &hash)?;
                    return Ok(json!({
                        "ok": false, "status": "failed", "documentId": id, "chunkCount": passages.len(),
                        "code": failed.code, "error": failed.text,
                    }));
                }
            }
        }
        done.sort_by_key(|(passage, ..)| passage.index);
        self.file_all(&id, model, &done, "indexed", &hash)?;
        Ok(json!({
            "ok": true, "status": "indexed", "documentId": id, "chunkCount": done.len(), "embeddedChunks": asked.len(),
        }))
    }

    /// The documents whose passages are not filed for `model` as they now read, or whose notions
    /// are not drawn as they now read, as the server looked for them once started.
    pub fn behind(&self, model: &str) -> Kept<Vec<String>> {
        let mut behind = Vec::new();
        for id in self.document_ids()? {
            let Ok(document) = self.whole(&id) else { continue };
            let passages = passages(&document);
            let searched = !passages.is_empty() && {
                let hash = fingerprint(&document, &passages);
                let find =
                    "SELECT content_hash, embedding_model, status FROM rag_index_state WHERE document_id = ?";
                let known = self.database.prepare_cached(find)?.query_row([&id], |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                    ))
                });
                match known.optional()? {
                    None => true,
                    Some((known, known_model, status)) => {
                        known.as_deref() != Some(hash.as_str())
                            || known_model.as_deref() != Some(model)
                            || matches!(status.as_deref(), Some("pending" | "failed"))
                    }
                }
            };
            let drawn = match draw(&document) {
                Err(_) => false,
                Ok(drawing) => match self.graph_state(&id)? {
                    None => true,
                    Some(known) => {
                        known["schemaVersion"] != VERSION
                            || known["sourceHash"] != drawing.hash.as_str()
                            || known["status"] == "failed"
                    }
                },
            };
            if searched || drawn {
                behind.push(id);
            }
        }
        Ok(behind)
    }

    /// Both, as the server does when it makes a document ready.
    pub fn make_ready(&self, id: &str, model: &str, figures: &mut Figures, force: bool) -> Value {
        let failed = |code: &str, said: &str| json!({ "ok": false, "status": "failed", "documentId": id, "code": code, "error": said });
        let document = match self.whole(id) {
            Ok(document) => document,
            Err(trouble) => return failed(&trouble.code, &trouble.text),
        };
        let graph = self.project(&document, force);
        match self.file_passages(&document, model, figures, force) {
            Ok(mut said) => {
                said["curriculum"] = graph;
                said
            }
            Err(trouble) => failed(&trouble.code, &trouble.text),
        }
    }
}

/// Figures of length 1, in 32 bits, as the server keeps them.
fn unit(figures: &[f64]) -> Vec<f32> {
    let long = figures.iter().fold(0.0, |sum, value| sum + value * value).sqrt();
    figures.iter().map(|value| if long == 0.0 { 0.0 } else { (value / long) as f32 }).collect()
}
