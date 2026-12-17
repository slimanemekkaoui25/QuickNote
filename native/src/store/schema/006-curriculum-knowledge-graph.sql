
    CREATE TABLE IF NOT EXISTS curriculum_nodes (
      id TEXT PRIMARY KEY,
      schema_version TEXT NOT NULL,
      kind TEXT NOT NULL CHECK(kind IN ('document', 'subject', 'section', 'concept')),
      canonical_key TEXT NOT NULL,
      label TEXT NOT NULL,
      payload_json TEXT NOT NULL,
      created_at TEXT NOT NULL,
      updated_at TEXT NOT NULL,
      UNIQUE(kind, canonical_key)
    );

    CREATE INDEX IF NOT EXISTS idx_curriculum_nodes_kind_key
      ON curriculum_nodes(kind, canonical_key);

    CREATE TABLE IF NOT EXISTS curriculum_node_sources (
      document_id TEXT NOT NULL,
      node_id TEXT NOT NULL,
      confidence REAL NOT NULL CHECK(confidence >= 0 AND confidence <= 1),
      evidence_json TEXT NOT NULL,
      created_at TEXT NOT NULL,
      updated_at TEXT NOT NULL,
      PRIMARY KEY (document_id, node_id),
      FOREIGN KEY (document_id) REFERENCES documents(id) ON DELETE CASCADE,
      FOREIGN KEY (node_id) REFERENCES curriculum_nodes(id) ON DELETE CASCADE
    );

    CREATE INDEX IF NOT EXISTS idx_curriculum_node_sources_node
      ON curriculum_node_sources(node_id, document_id);

    CREATE TABLE IF NOT EXISTS curriculum_assertions (
      id TEXT PRIMARY KEY,
      schema_version TEXT NOT NULL,
      document_id TEXT NOT NULL,
      source_node_id TEXT NOT NULL,
      target_node_id TEXT NOT NULL,
      relation TEXT NOT NULL CHECK(relation IN ('belongs_to', 'contains', 'covers', 'derived_from', 'related_to')),
      confidence REAL NOT NULL CHECK(confidence >= 0 AND confidence <= 1),
      page_number INTEGER,
      chunk_id TEXT,
      evidence_json TEXT NOT NULL,
      created_at TEXT NOT NULL,
      updated_at TEXT NOT NULL,
      FOREIGN KEY (document_id) REFERENCES documents(id) ON DELETE CASCADE,
      FOREIGN KEY (source_node_id) REFERENCES curriculum_nodes(id) ON DELETE CASCADE,
      FOREIGN KEY (target_node_id) REFERENCES curriculum_nodes(id) ON DELETE CASCADE
    );

    CREATE INDEX IF NOT EXISTS idx_curriculum_assertions_document
      ON curriculum_assertions(document_id);
    CREATE INDEX IF NOT EXISTS idx_curriculum_assertions_source
      ON curriculum_assertions(source_node_id, relation);
    CREATE INDEX IF NOT EXISTS idx_curriculum_assertions_target
      ON curriculum_assertions(target_node_id, relation);

    CREATE TABLE IF NOT EXISTS curriculum_projection_state (
      document_id TEXT PRIMARY KEY,
      schema_version TEXT NOT NULL,
      source_hash TEXT,
      status TEXT NOT NULL CHECK(status IN ('pending', 'projected', 'sparse', 'failed')),
      node_count INTEGER NOT NULL DEFAULT 0,
      assertion_count INTEGER NOT NULL DEFAULT 0,
      error_code TEXT,
      error_message TEXT,
      updated_at TEXT NOT NULL,
      FOREIGN KEY (document_id) REFERENCES documents(id) ON DELETE CASCADE
    );

    CREATE INDEX IF NOT EXISTS idx_curriculum_projection_status
      ON curriculum_projection_state(status, updated_at);
  