
    CREATE INDEX IF NOT EXISTS idx_documents_created_id
      ON documents(created_at, id);

    CREATE VIEW IF NOT EXISTS document_summary_view AS
      SELECT
        id,
        name,
        mime,
        size,
        stored_name,
        length(extracted_text) AS extracted_text_length,
        json_remove(
          payload_json,
          '$.extractedText',
          '$.pages',
          '$.chunks',
          '$.contentVersions',
          '$.learningContent',
          '$.visionReads'
        ) AS summary_json,
        COALESCE(json_array_length(json_extract(payload_json, '$.chunks')), 0) AS chunk_count,
        COALESCE(json_array_length(json_extract(payload_json, '$.contentVersions')), 0) AS version_history_count,
        COALESCE(json_array_length(json_extract(payload_json, '$.learningContent.items')), 0) AS learning_item_count,
        json_type(payload_json, '$.learningContent') AS learning_content_type,
        created_at,
        updated_at
      FROM documents;
  