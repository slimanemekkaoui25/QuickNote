
    DELETE FROM app_state
      WHERE key IN (
        'school-runtime',
        'pronote-documents-runtime',
        'pronote-auth-guard',
        'pronote-token-auth',
        'playwright-sync-job'
      );
    DELETE FROM secrets WHERE key = 'pronote.token-auth';
    DELETE FROM jobs
      WHERE category = 'pronote'
         OR type IN ('pronote-sync', 'pronote-documents-sync', 'pronote-manual-login');
    UPDATE documents
      SET payload_json = json_set(
        payload_json,
        '$.source', 'manual',
        '$.sourceId', NULL,
        '$.sourceUrl', NULL,
        '$.syncedAt', NULL,
        '$.origin',
          CASE
            WHEN lower(COALESCE(json_extract(payload_json, '$.origin'), '')) LIKE '%pronote%'
              THEN 'Import local'
            ELSE json_extract(payload_json, '$.origin')
          END
      ),
      updated_at = datetime('now')
      WHERE lower(COALESCE(json_extract(payload_json, '$.source'), '')) = 'pronote';
  