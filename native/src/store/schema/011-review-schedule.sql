
    CREATE TABLE IF NOT EXISTS review_cards (
      document_id TEXT NOT NULL,
      item_id TEXT NOT NULL,
      item_kind TEXT NOT NULL CHECK(item_kind IN ('quiz', 'flashcards')),
      content_version INTEGER NOT NULL DEFAULT 1,
      due_at TEXT NOT NULL,
      last_review_at TEXT,
      reps INTEGER NOT NULL DEFAULT 0,
      lapses INTEGER NOT NULL DEFAULT 0,
      card_json TEXT NOT NULL,
      updated_at TEXT NOT NULL,
      PRIMARY KEY (document_id, item_id),
      FOREIGN KEY (document_id) REFERENCES documents(id) ON DELETE CASCADE
    );

    CREATE INDEX IF NOT EXISTS idx_review_cards_due
      ON review_cards(due_at);

    CREATE TABLE IF NOT EXISTS review_schedule_state (
      id TEXT PRIMARY KEY CHECK(id = 'default'),
      last_recorded_at TEXT,
      last_event_id TEXT,
      applied_events INTEGER NOT NULL DEFAULT 0,
      updated_at TEXT NOT NULL
    );
  