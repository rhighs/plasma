CREATE TABLE files (
  session_id TEXT NOT NULL,
  path TEXT NOT NULL,
  mtime INTEGER NOT NULL,
  PRIMARY KEY (session_id, path)
) STRICT, WITHOUT ROWID;

-- The mtime each file had when a read, write, edit or change reminder of it
-- saw it; the newest part wins. Backfills the file parts stores already hold.
INSERT INTO files (session_id, path, mtime)
SELECT m.session_id, json_extract(p.data, '$.file.path'), json_extract(p.data, '$.file.mtime')
FROM message_parts p JOIN messages m ON m.id = p.message_id
WHERE json_type(p.data, '$.file.path') = 'text'
  AND json_type(p.data, '$.file.mtime') = 'integer'
  AND json_extract(p.data, '$.file.mtime') >= 0
ORDER BY m.ord, p.ord
ON CONFLICT (session_id, path) DO UPDATE SET mtime = excluded.mtime;
