UPDATE messages SET data = json_set(data, '$.denied', json('true'))
WHERE role = 'user'
  AND json_extract(data, '$.denied') IS NOT 1
  AND json_extract(data, '$.synthetic') IS NOT 1
  AND EXISTS (
    SELECT 1 FROM events e
    WHERE e.type = 'input.updated'
      AND e.aggregate_id = messages.session_id
      AND json_valid(e.data)
      AND json_extract(e.data, '$.state') = 'rejected'
      AND json_extract(e.data, '$.reason.type') IS NOT 'restart'
      AND json_extract(e.data, '$.request_id') = json_extract(messages.data, '$.request_id')
  );
