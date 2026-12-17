
    CREATE TABLE IF NOT EXISTS ocr_correction_zones (
      id TEXT PRIMARY KEY,
      document_id TEXT NOT NULL,
      page_number INTEGER NOT NULL CHECK(page_number > 0),
      source_key TEXT NOT NULL,
      source_block_index INTEGER,
      geometry_json TEXT NOT NULL,
      ocr_text TEXT NOT NULL DEFAULT '',
      latest_ocr_text TEXT NOT NULL DEFAULT '',
      correction_text TEXT NOT NULL DEFAULT '',
      confidence REAL,
      error_type TEXT NOT NULL,
      content_type TEXT NOT NULL,
      status TEXT NOT NULL CHECK(status IN ('pending', 'in_progress', 'corrected', 'ignored')),
      resolution_kind TEXT CHECK(resolution_kind IN ('correction', 'accepted', 'ignored') OR resolution_kind IS NULL),
      active INTEGER NOT NULL DEFAULT 1 CHECK(active IN (0, 1)),
      conflict INTEGER NOT NULL DEFAULT 0 CHECK(conflict IN (0, 1)),
      detected_at TEXT NOT NULL,
      updated_at TEXT NOT NULL,
      resolved_at TEXT,
      payload_json TEXT NOT NULL,
      FOREIGN KEY (document_id) REFERENCES documents(id) ON DELETE CASCADE,
      UNIQUE(document_id, source_key)
    );

    CREATE INDEX IF NOT EXISTS idx_ocr_correction_document_status
      ON ocr_correction_zones(document_id, active, status, page_number);
    CREATE INDEX IF NOT EXISTS idx_ocr_correction_active_updated
      ON ocr_correction_zones(active, status, updated_at DESC);

    CREATE TABLE IF NOT EXISTS ocr_correction_state (
      document_id TEXT PRIMARY KEY,
      content_fingerprint TEXT,
      status TEXT NOT NULL CHECK(status IN ('pending', 'in_progress', 'corrected', 'ignored', 'clean')),
      zone_count INTEGER NOT NULL DEFAULT 0,
      unresolved_count INTEGER NOT NULL DEFAULT 0,
      analyzed_at TEXT NOT NULL,
      updated_at TEXT NOT NULL,
      FOREIGN KEY (document_id) REFERENCES documents(id) ON DELETE CASCADE
    );

    CREATE INDEX IF NOT EXISTS idx_ocr_correction_state_status
      ON ocr_correction_state(status, updated_at DESC);
  