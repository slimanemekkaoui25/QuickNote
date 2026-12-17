
    CREATE TABLE IF NOT EXISTS learning_events (
      id TEXT PRIMARY KEY,
      schema_version TEXT NOT NULL,
      event_type TEXT NOT NULL,
      actor TEXT NOT NULL CHECK(actor IN ('learner', 'tutor', 'system')),
      session_id TEXT,
      conversation_id TEXT,
      document_id TEXT,
      concept_id TEXT,
      dedupe_key TEXT UNIQUE,
      payload_json TEXT NOT NULL,
      evidence_json TEXT NOT NULL,
      occurred_at TEXT NOT NULL,
      recorded_at TEXT NOT NULL,
      FOREIGN KEY (conversation_id) REFERENCES conversations(id) ON DELETE SET NULL,
      FOREIGN KEY (document_id) REFERENCES documents(id) ON DELETE SET NULL
    );

    CREATE INDEX IF NOT EXISTS idx_learning_events_type_occurred
      ON learning_events(event_type, occurred_at DESC);
    CREATE INDEX IF NOT EXISTS idx_learning_events_conversation_occurred
      ON learning_events(conversation_id, occurred_at DESC);
    CREATE INDEX IF NOT EXISTS idx_learning_events_concept_occurred
      ON learning_events(concept_id, occurred_at DESC);
  