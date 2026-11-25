-- Capture authoritative ownership from the old event log, not session names or tree shape.
CREATE TEMP TABLE workflow_runs (id TEXT PRIMARY KEY) WITHOUT ROWID;
INSERT OR IGNORE INTO workflow_runs
SELECT aggregate_id FROM events WHERE type GLOB 'workflow.*'
UNION ALL
SELECT data ->> '$.run_id' FROM events WHERE type = 'session.workflow.linked';

CREATE TEMP TABLE workflow_tasks (id TEXT NOT NULL, sid TEXT NOT NULL, PRIMARY KEY (id, sid)) WITHOUT ROWID;
INSERT OR IGNORE INTO workflow_tasks
SELECT data ->> '$.task.id', coalesce(data ->> '$.task.session_id', '')
FROM events WHERE type = 'task.updated' AND data -> '$.task.workflow' = 'true'
UNION ALL
SELECT data ->> '$.task_id', coalesce(data ->> '$.session_id', '')
FROM events WHERE type IN ('workflow.step.task', 'workflow.step.finished');

CREATE TEMP TABLE workflow_sessions (id TEXT PRIMARY KEY) WITHOUT ROWID;
INSERT INTO workflow_sessions
WITH candidates(id) AS (
    SELECT sid FROM workflow_tasks WHERE sid <> ''
    UNION
    SELECT aggregate_id FROM events WHERE type = 'session.created' AND data -> '$.cascade_read_only' = 'true'
)
SELECT id FROM candidates AS c
-- A child reused by an ordinary task or given independent prompts also has ordinary history.
WHERE NOT EXISTS (
    SELECT 1 FROM events WHERE type = 'task.updated' AND data ->> '$.task.session_id' = c.id
      AND (data -> '$.task.workflow') IS NOT 'true'
      AND NOT EXISTS (SELECT 1 FROM workflow_tasks WHERE id = events.data ->> '$.task.id')
) AND NOT EXISTS (
    SELECT 1 FROM events AS e WHERE e.aggregate_id = c.id AND e.type = 'prompt.queued'
      AND (e.data -> '$.synthetic') IS NOT 'true'
      AND NOT EXISTS (
          SELECT 1 FROM workflow_tasks AS t WHERE t.sid = c.id
            AND substr(e.data ->> '$.request_id', 1, length(t.id) + 6) = 'task:' || t.id || ':'
      )
);

-- Older Cascade previews used a workflow_id key even before a run existed.
CREATE TEMP TABLE workflow_approvals AS
SELECT aggregate_id AS sid, data ->> '$.request_id' AS rid, data ->> '$.call_id' AS turn
FROM events WHERE type = 'request.opened' AND data ->> '$.type' = 'question'
  AND data ->> '$.questions[0].question' = 'Run the read-only Cascade plan shown in the transcript?'
  AND data ->> '$.questions[0].options[0]' = 'Decline'
  AND data ->> '$.questions[0].options[1]' = 'Approve once';

-- Keep mixed notifications intact: their text also carries ordinary task results.
CREATE TEMP TABLE workflow_notes AS
SELECT DISTINCT aggregate_id AS sid, data ->> '$.request_id' AS rid FROM events
WHERE type IN ('prompt.queued', 'message.created') AND data -> '$.synthetic' = 'true'
  AND data ->> '$.metadata.source' = 'task'
  AND json_type(data, '$.request_id') = 'text'
  AND json_array_length(data, '$.metadata.tasks') > 0
  AND NOT EXISTS (
      SELECT 1 FROM json_each(data, '$.metadata.tasks') AS note
      WHERE NOT EXISTS (SELECT 1 FROM workflow_runs WHERE id = note.value ->> '$.id')
        AND NOT EXISTS (SELECT 1 FROM workflow_tasks WHERE id = note.value ->> '$.id')
  );

CREATE TEMP TABLE workflow_messages AS
WITH cascade_turns(sid, turn) AS (
    SELECT sid, turn FROM workflow_approvals
    UNION SELECT aggregate_id, data ->> '$.turn_id' FROM events WHERE type = 'session.workflow.linked'
    UNION SELECT data ->> '$.session_id', data ->> '$.cascade_turn' FROM events WHERE type = 'workflow.started'
)
SELECT aggregate_id AS sid, data ->> '$.id' AS id FROM events
WHERE type = 'message.created' AND (
    json_type(data, '$.workflow_id') = 'text'
    OR (json_type(data, '$.workflow_id') = 'null' AND data ->> '$.role' = 'assistant'
        AND (aggregate_id, data ->> '$.turn_id') IN (SELECT sid, turn FROM cascade_turns))
    OR (aggregate_id, data ->> '$.request_id') IN (SELECT sid, rid FROM workflow_notes)
);

-- Drop every snapshot of the retired tool part, not the containing assistant message.
CREATE TEMP TABLE workflow_parts AS
SELECT DISTINCT aggregate_id AS sid, data ->> '$.message_id' AS mid, data ->> '$.id' AS id
FROM events WHERE type = 'message.part.updated'
  AND data ->> '$.kind' = 'tool' AND data ->> '$.data.name' = 'workflow';

-- Keep surviving history navigable without retaining pointers to purged records.
UPDATE events SET data = json_remove(data, '$.firstStepID')
WHERE type = 'input.updated'
  AND (aggregate_id, data ->> '$.firstStepID') IN (SELECT sid, id FROM workflow_messages);
UPDATE events SET data = json_remove(data, '$.request_id') WHERE type = 'turn.started'
  AND (aggregate_id, data ->> '$.request_id') IN (SELECT sid, rid FROM workflow_notes);
UPDATE events SET data = json_remove(data, '$.parent_id')
WHERE type = 'session.created' AND aggregate_id NOT IN (SELECT id FROM workflow_sessions)
  AND data ->> '$.parent_id' IN (SELECT id FROM workflow_sessions);

DELETE FROM events WHERE stream_seq IN (
    SELECT stream_seq FROM events WHERE type GLOB 'workflow.*' OR type = 'session.workflow.linked'
       OR (type = 'permission.granted' AND data ->> '$.tool' = 'workflow')
    UNION ALL
    SELECT stream_seq FROM events JOIN workflow_sessions ON aggregate_id = workflow_sessions.id
    UNION ALL
    SELECT stream_seq FROM events WHERE type = 'task.updated' AND (
        data -> '$.task.workflow' = 'true'
        OR data ->> '$.task.id' IN (SELECT id FROM workflow_tasks)
        OR data ->> '$.task.session_id' IN (SELECT id FROM workflow_sessions)
    )
    UNION ALL
    SELECT stream_seq FROM events WHERE type = 'message.created'
      AND (aggregate_id, data ->> '$.id') IN (SELECT sid, id FROM workflow_messages)
    UNION ALL
    SELECT stream_seq FROM events WHERE (type = 'message.part.updated' OR type GLOB 'step.*')
      AND (aggregate_id, data ->> '$.message_id') IN (SELECT sid, id FROM workflow_messages)
    UNION ALL
    SELECT stream_seq FROM events WHERE type = 'message.part.updated'
      AND (aggregate_id, data ->> '$.message_id', data ->> '$.id') IN (SELECT sid, mid, id FROM workflow_parts)
    UNION ALL
    SELECT stream_seq FROM events WHERE type IN ('request.opened', 'request.resolved')
      AND (aggregate_id, data ->> '$.request_id') IN (SELECT sid, rid FROM workflow_approvals)
    UNION ALL
    SELECT stream_seq FROM events WHERE type IN ('prompt.queued', 'prompt.cancelled', 'input.updated')
      AND (aggregate_id, data ->> '$.request_id') IN (SELECT sid, rid FROM workflow_notes)
);

-- Reserve a cursor so even a client at the old head reloads its projections.
-- Keep aggregate high-water marks to avoid reusing issued sequence numbers.
UPDATE sqlite_sequence SET seq = seq + 1 WHERE name = 'events' AND changes() > 0;
INSERT INTO meta (key, value)
SELECT 'floor', seq FROM sqlite_sequence WHERE name = 'events' AND changes() > 0
ON CONFLICT (key) DO UPDATE SET value = max(value, excluded.value);

DROP TABLE workflow_parts;
DROP TABLE workflow_messages;
DROP TABLE workflow_approvals;
DROP TABLE workflow_notes;
DROP TABLE workflow_sessions;
DROP TABLE workflow_tasks;
DROP TABLE workflow_runs;
