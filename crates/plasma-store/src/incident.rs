//! A bounded metadata projection of the durable state at one WAL snapshot.

use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::{Value, json};

use super::{Reader, Result, Snapshot, retention_floor};

impl Reader {
    /// Read allowlisted session, turn, and message metadata without opening a writer.
    pub fn incident(&self, selector: &str) -> Result<Snapshot<Option<Value>>> {
        self.snapshot(|tx| {
            let sid: Option<String> = if selector == "last" {
                tx.query_row(
                    "SELECT id FROM sessions WHERE parent_id IS NULL ORDER BY updated DESC, id LIMIT 1",
                    [], |r| r.get(0),
                ).optional()?
            } else {
                tx.query_row("SELECT id FROM sessions WHERE id = ?1", [selector], |r| r.get(0))
                    .optional()?
            };
            let Some(sid) = sid else { return Ok(None) };
            let children = {
                let mut stmt = tx.prepare_cached(
                    "SELECT id FROM sessions WHERE parent_id = ?1 LIMIT 17",
                )?;
                stmt.query_map([&sid], |r| r.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            };
            let children_truncated = children.len() > 16;
            let children = children.iter().take(16).map(|id| session(tx, id)).collect::<Result<Vec<_>>>()?;
            let recent = {
                let mut stmt = tx.prepare_cached(
                    "SELECT id, role, created FROM messages WHERE session_id = ?1 ORDER BY ord DESC LIMIT 33",
                )?;
                stmt.query_map([&sid], |r| {
                    let role: String = r.get(1)?;
                    Ok(json!({"id": internal_id(r.get_ref(0)?.as_str()?, "msg_"), "role": label(&role, &["user", "assistant", "compaction"]), "created_ms": r.get::<_, i64>(2)?}))
                })?.collect::<rusqlite::Result<Vec<_>>>()?
            };
            Ok(Some(json!({
                "session": session(tx, &sid)?,
                "children": children,
                "children_truncated": children_truncated,
                "transcript": {"source": "durable_projection", "order": "newest_first", "truncated": recent.len() > 32, "messages": &recent[..recent.len().min(32)]},
                "retention_floor": retention_floor(tx)?,
            })))
        })
    }
}

fn label<'a>(value: &str, labels: &'a [&str]) -> Option<&'a str> {
    labels.iter().copied().find(|&label| label == value)
}

fn internal_id<'a>(value: &'a str, prefix: &str) -> Option<&'a str> {
    let suffix = value.strip_prefix(prefix)?;
    (suffix.len() == 17 && suffix.bytes().all(|b| b.is_ascii_hexdigit())).then_some(value)
}

fn session_id(value: &str) -> Option<&str> {
    let uuid = value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        });
    if uuid {
        Some(value)
    } else {
        internal_id(value, "ses_")
    }
}

fn session(tx: &Transaction<'_>, sid: &str) -> Result<Value> {
    let (status, updated): (String, i64) = tx.query_row(
        "SELECT status, updated FROM sessions WHERE id = ?1",
        [sid],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let cursor: Option<(i64, i64)> = tx.query_row(
        "SELECT stream_seq, aggregate_seq FROM events WHERE aggregate_id = ?1 ORDER BY aggregate_seq DESC LIMIT 1",
        [sid], |r| Ok((r.get(0)?, r.get(1)?)),
    ).optional()?;
    let active = if status == "running" {
        active_turn(tx, sid)?
    } else {
        Value::Null
    };
    Ok(json!({
        "id": session_id(sid), "status": label(&status, &["idle", "running", "archived"]), "updated_ms": updated,
        "last_event": cursor.map(|(stream, session)| json!({"stream_seq": stream, "session_seq": session})),
        "active_turn": active,
        "active_turn_unavailable": status == "running" && active.is_null(),
    }))
}

fn active_turn(tx: &Transaction<'_>, sid: &str) -> Result<Value> {
    let turn = tx
        .query_row(
            "SELECT aggregate_seq, type, json_extract(data, '$.turn_id'), created FROM events INDEXED BY events_type
         WHERE aggregate_id = ?1 AND type IN ('turn.started', 'turn.finished')
         ORDER BY aggregate_seq DESC LIMIT 1",
            [sid],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            },
        )
        .optional()?;
    let Some((seq, kind, Some(id), started)) = turn else {
        return Ok(Value::Null);
    };
    if kind != "turn.started" {
        return Ok(Value::Null);
    }
    let step = tx.query_row(
        "SELECT aggregate_seq, type, json_extract(data, '$.message_id'), json_extract(data, '$.step'), created
         FROM events WHERE aggregate_id = ?1 AND aggregate_seq > ?2
         AND type IN ('step.started', 'step.finished', 'step.failed') ORDER BY aggregate_seq DESC LIMIT 1",
        params![sid, seq], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<i64>>(3)?, r.get::<_, i64>(4)?)),
    ).optional()?;
    let pending = pending_requests(tx, sid, seq)?;
    let mut result = json!({"id": internal_id(&id, "turn_"), "started_ms": started, "step": null,
        "recorded_phase": "between_steps_or_unavailable", "recorded_pending_requests": pending});
    if let Some((seq, _, Some(mid), number, started)) = step.filter(|s| s.1 == "step.started") {
        let retry = tx.query_row(
            "SELECT json_extract(data, '$.attempt'), json_extract(data, '$.of'), json_extract(data, '$.next_at')
             FROM events WHERE aggregate_id = ?1 AND aggregate_seq > ?2 AND type = 'step.retrying'
             AND json_extract(data, '$.model_call_id') = ?3 ORDER BY aggregate_seq DESC LIMIT 1",
            params![sid, seq, mid], |r| Ok(json!({"attempt": r.get::<_, i64>(0)?, "of": r.get::<_, i64>(1)?, "next_at_ms": r.get::<_, i64>(2)?})),
        ).optional()?;
        let tools: i64 = tx.query_row(
            "SELECT count(*) FROM (SELECT 1 FROM message_parts WHERE message_id = ?1 AND kind = 'tool'
             AND json_extract(data, '$.status') IN ('pending', 'running') LIMIT 17)",
            [&mid], |r| r.get(0),
        )?;
        let tool_running: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM message_parts WHERE message_id = ?1 AND kind = 'tool'
             AND json_extract(data, '$.status') = 'running')",
            [&mid],
            |r| r.get(0),
        )?;
        let provider_phase: Option<String> = tx
            .query_row(
                "SELECT type FROM events WHERE aggregate_id = ?1 AND aggregate_seq > ?2
             AND type IN ('step.provider.started', 'step.provider.finished')
             AND json_extract(data, '$.message_id') = ?3 ORDER BY aggregate_seq DESC LIMIT 1",
                params![sid, seq, mid],
                |r| r.get(0),
            )
            .optional()?;
        result["step"] = json!({"number": number, "message_id": internal_id(&mid, "msg_"), "started_ms": started,
            "last_recorded_retry": retry, "unfinished_tool_parts": tools.min(16), "unfinished_tool_parts_truncated": tools > 16});
        result["recorded_phase"] = json!(if tool_running {
            "tool_running"
        } else if tools > 0 {
            "tool_parts_unfinished"
        } else if provider_phase.as_deref() == Some("step.provider.started") {
            "provider_in_flight"
        } else {
            "step_open"
        });
    }
    Ok(result)
}

fn pending_requests(tx: &Transaction<'_>, sid: &str, turn_seq: i64) -> Result<Value> {
    let mut stmt = tx.prepare_cached(
        "SELECT type, json_extract(data, '$.request_id'), json_extract(data, '$.type')
         FROM events WHERE aggregate_id = ?1 AND aggregate_seq > ?2
         AND type IN ('request.opened', 'request.resolved') ORDER BY aggregate_seq LIMIT 65",
    )?;
    let mut rows = stmt.query(params![sid, turn_seq])?;
    let mut open = std::collections::HashMap::new();
    for _ in 0..64 {
        let Some(row) = rows.next()? else { break };
        let id: String = row.get(1)?;
        let event: String = row.get(0)?;
        if event == "request.resolved" {
            open.remove(&id);
        } else {
            let kind: String = row.get(2)?;
            open.insert(id, label(&kind, &["permission", "question"]));
        }
    }
    if rows.next()?.is_some() {
        return Ok(json!({"unavailable": "request_event_limit"}));
    }
    Ok(json!({
        "permissions": open.values().filter(|v| **v == Some("permission")).count(),
        "questions": open.values().filter(|v| **v == Some("question")).count(),
    }))
}
