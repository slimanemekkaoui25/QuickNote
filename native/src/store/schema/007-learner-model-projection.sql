
    CREATE TABLE IF NOT EXISTS learner_model_targets (
      target_id TEXT PRIMARY KEY,
      schema_version TEXT NOT NULL,
      target_type TEXT NOT NULL CHECK(target_type IN ('concept', 'item')),
      label TEXT NOT NULL,
      subject TEXT,
      document_id TEXT,
      mastery_score REAL,
      confidence REAL NOT NULL DEFAULT 0 CHECK(confidence >= 0 AND confidence <= 1),
      attempts INTEGER NOT NULL DEFAULT 0,
      correct_attempts INTEGER NOT NULL DEFAULT 0,
      exposures INTEGER NOT NULL DEFAULT 0,
      evidence_weight REAL NOT NULL DEFAULT 0,
      correct_weight REAL NOT NULL DEFAULT 0,
      consecutive_correct INTEGER NOT NULL DEFAULT 0,
      consecutive_incorrect INTEGER NOT NULL DEFAULT 0,
      last_outcome TEXT CHECK(last_outcome IN ('correct', 'incorrect', 'exposed') OR last_outcome IS NULL),
      last_practiced_at TEXT,
      next_review_at TEXT,
      payload_json TEXT NOT NULL,
      updated_at TEXT NOT NULL,
      FOREIGN KEY (document_id) REFERENCES documents(id) ON DELETE SET NULL
    );

    CREATE INDEX IF NOT EXISTS idx_learner_targets_subject_mastery
      ON learner_model_targets(subject, mastery_score, confidence);
    CREATE INDEX IF NOT EXISTS idx_learner_targets_review
      ON learner_model_targets(next_review_at, confidence);

    CREATE TABLE IF NOT EXISTS learner_misconceptions (
      id TEXT PRIMARY KEY,
      schema_version TEXT NOT NULL,
      target_id TEXT NOT NULL,
      kind TEXT NOT NULL CHECK(kind IN ('repeated-distractor')),
      fingerprint TEXT NOT NULL,
      status TEXT NOT NULL CHECK(status IN ('candidate', 'active', 'resolved')),
      occurrences INTEGER NOT NULL DEFAULT 0,
      evidence_weight REAL NOT NULL DEFAULT 0,
      confidence REAL NOT NULL DEFAULT 0 CHECK(confidence >= 0 AND confidence <= 1),
      first_observed_at TEXT NOT NULL,
      last_observed_at TEXT NOT NULL,
      resolved_at TEXT,
      evidence_json TEXT NOT NULL,
      updated_at TEXT NOT NULL,
      FOREIGN KEY (target_id) REFERENCES learner_model_targets(target_id) ON DELETE CASCADE,
      UNIQUE(target_id, kind, fingerprint)
    );

    CREATE INDEX IF NOT EXISTS idx_learner_misconceptions_status
      ON learner_misconceptions(status, confidence, last_observed_at);

    CREATE TABLE IF NOT EXISTS learner_projection_state (
      id TEXT PRIMARY KEY CHECK(id = 'default'),
      schema_version TEXT NOT NULL,
      last_recorded_at TEXT,
      last_event_id TEXT,
      applied_events INTEGER NOT NULL DEFAULT 0,
      updated_at TEXT NOT NULL
    );

    CREATE TABLE IF NOT EXISTS learner_projection_errors (
      event_id TEXT PRIMARY KEY,
      code TEXT NOT NULL,
      message TEXT NOT NULL,
      occurred_at TEXT NOT NULL,
      created_at TEXT NOT NULL,
      FOREIGN KEY (event_id) REFERENCES learning_events(id) ON DELETE CASCADE
    );

    CREATE INDEX IF NOT EXISTS idx_learner_projection_errors_created
      ON learner_projection_errors(created_at DESC);
  