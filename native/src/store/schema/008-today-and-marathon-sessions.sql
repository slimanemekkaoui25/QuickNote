
    CREATE TABLE IF NOT EXISTS marathon_sessions (
      id TEXT PRIMARY KEY,
      schema_version TEXT NOT NULL,
      kind TEXT NOT NULL CHECK(kind IN ('quiz', 'flashcards')),
      subject TEXT NOT NULL,
      topic TEXT NOT NULL,
      status TEXT NOT NULL CHECK(status IN ('active', 'paused', 'completed', 'abandoned')),
      payload_json TEXT NOT NULL,
      created_at TEXT NOT NULL,
      updated_at TEXT NOT NULL,
      completed_at TEXT
    );

    CREATE INDEX IF NOT EXISTS idx_marathon_sessions_status_updated
      ON marathon_sessions(status, updated_at DESC);
  