
    CREATE TABLE IF NOT EXISTS rag_chunks (
      id TEXT PRIMARY KEY,
      document_id TEXT NOT NULL,
      chunk_id TEXT NOT NULL,
      chunk_index INTEGER NOT NULL,
      content_hash TEXT NOT NULL,
      embedding_model TEXT NOT NULL,
      embedding_dim INTEGER NOT NULL,
      embedding_blob BLOB NOT NULL,
      text TEXT NOT NULL,
      metadata_json TEXT NOT NULL,
      source_priority INTEGER NOT NULL DEFAULT 1,
      created_at TEXT NOT NULL,
      updated_at TEXT NOT NULL,
      FOREIGN KEY (document_id) REFERENCES documents(id) ON DELETE CASCADE,
      UNIQUE(document_id, chunk_id, embedding_model)
    );

    CREATE INDEX IF NOT EXISTS idx_rag_chunks_model
      ON rag_chunks(embedding_model);
    CREATE INDEX IF NOT EXISTS idx_rag_chunks_document
      ON rag_chunks(document_id);
    CREATE INDEX IF NOT EXISTS idx_rag_chunks_hash
      ON rag_chunks(document_id, content_hash, embedding_model);

    CREATE TABLE IF NOT EXISTS rag_index_state (
      document_id TEXT PRIMARY KEY,
      embedding_model TEXT NOT NULL,
      status TEXT NOT NULL,
      chunk_count INTEGER NOT NULL DEFAULT 0,
      error_code TEXT,
      error_message TEXT,
      content_hash TEXT,
      updated_at TEXT NOT NULL,
      FOREIGN KEY (document_id) REFERENCES documents(id) ON DELETE CASCADE
    );
  