-- The refs a page of history walks, in the order it shows them, newest first by `rev`, the negated creation time: one row per
-- message, per acl hook decision and per turn failure that has no message.
-- Rebuilt from the log, indexes last, so a rerun gives the same table.
DROP TABLE IF EXISTS transcript;
CREATE TABLE transcript (
  session_id TEXT NOT NULL,
  kind TEXT NOT NULL,
  id TEXT NOT NULL,
  rev INTEGER NOT NULL,
  synthetic INTEGER NOT NULL,
  tie INTEGER NOT NULL,
  public_id TEXT NOT NULL,
  PRIMARY KEY (session_id, kind, id)
) STRICT, WITHOUT ROWID;

INSERT INTO transcript
SELECT session_id, 'message', id, -created, 0, -ord,
  CASE WHEN role = 'user' AND json_valid(data) AND json_type(data, '$.request_id') = 'text'
    THEN json_extract(data, '$.request_id') ELSE id END
FROM messages;

INSERT INTO transcript
SELECT aggregate_id, 'hook', id, -created, 1, -aggregate_seq, 'msg_aclp_' || id
FROM events INDEXED BY events_type
WHERE type = 'hook.decision' AND aggregate_id IN (SELECT id FROM sessions) AND json_valid(data)
  AND json_extract(data, '$.source') = 'aclp'
  AND json_extract(data, '$.outcome.type') IN ('allow', 'deny', 'rewrite', 'context');

INSERT INTO transcript
SELECT aggregate_id, 'failure', id, -created, 2, -aggregate_seq, 'msg_err_' || id
FROM events INDEXED BY events_type
WHERE type = 'step.failed' AND aggregate_id IN (SELECT id FROM sessions) AND json_valid(data)
  AND json_extract(data, '$.message_id') IS NULL
  AND json_extract(data, '$.aborted') IS NOT 1;

CREATE INDEX transcript_order ON transcript (session_id, rev, synthetic, tie);
CREATE INDEX transcript_public ON transcript (session_id, public_id);

DROP INDEX IF EXISTS events_step;
CREATE INDEX events_step ON events (aggregate_id, CASE WHEN json_valid(data) THEN json_extract(data, '$.message_id') END)
WHERE type IN ('step.finished', 'step.failed');
