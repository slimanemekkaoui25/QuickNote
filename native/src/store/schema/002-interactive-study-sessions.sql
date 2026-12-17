
    CREATE TABLE IF NOT EXISTS study_sessions (
      id TEXT PRIMARY KEY,
      document_id TEXT NOT NULL,
      kind TEXT NOT NULL CHECK(kind IN ('quiz', 'flashcards')),
      content_version INTEGER NOT NULL,
      status TEXT NOT NULL CHECK(status IN ('active', 'completed', 'stale', 'abandoned')),
      strategy TEXT NOT NULL,
      item_order_json TEXT NOT NULL,
      state_json TEXT NOT NULL,
      snapshot_json TEXT NOT NULL,
      score_correct INTEGER NOT NULL DEFAULT 0,
      score_total INTEGER NOT NULL DEFAULT 0,
      revision INTEGER NOT NULL DEFAULT 1,
      created_at TEXT NOT NULL,
      updated_at TEXT NOT NULL,
      completed_at TEXT,
      FOREIGN KEY (document_id) REFERENCES documents(id) ON DELETE CASCADE
    );

    CREATE INDEX IF NOT EXISTS idx_study_sessions_document_updated
      ON study_sessions(document_id, updated_at DESC);
    CREATE INDEX IF NOT EXISTS idx_study_sessions_document_active
      ON study_sessions(document_id, status, content_version);
  