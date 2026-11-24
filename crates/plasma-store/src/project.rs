use rusqlite::{Transaction, params};
use serde::Deserialize;
use serde_json::Value;

use crate::{Event, Result, kind};

#[derive(Deserialize)]
struct SessionCreated {
    parent_id: Option<String>,
    title: String,
    directory: String,
    model: Option<String>,
    agent: Option<String>,
    slug: Option<String>,
}

#[derive(Deserialize)]
struct SessionUpdated {
    title: Option<String>,
    directory: Option<String>,
    model: Option<String>,
    agent: Option<String>,
    slug: Option<String>,
    status: Option<String>,
    metadata: Option<Value>,
}

#[derive(Deserialize)]
struct Granted {
    tool: String,
    pattern: String,
}

#[derive(Deserialize)]
struct MessageCreated {
    id: String,
    role: String,
}

#[derive(Deserialize)]
struct Compacted {
    id: String,
    summary: String,
    reason: String,
}

#[derive(Deserialize)]
struct PartUpdated {
    message_id: String,
    id: String,
    kind: String,
    data: Value,
}

// Projections read only the event, never the clock, so a rebuild reproduces
// the live tables exactly. Kinds without a projection are log-only.
pub(crate) fn apply(tx: &Transaction<'_>, ev: &Event) -> Result<()> {
    let sid = &ev.aggregate_id;
    match ev.kind.as_str() {
        kind::SESSION_CREATED => {
            let d = SessionCreated::deserialize(&ev.data)?;
            tx.prepare_cached(
                "INSERT INTO sessions (id, parent_id, title, directory, model, agent, status, created, updated, slug)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'idle', ?7, ?7, ?8) ON CONFLICT (id) DO NOTHING",
            )?
            .execute(params![sid, d.parent_id, d.title, d.directory, d.model, d.agent, ev.created, d.slug])?;
            tx.prepare_cached("UPDATE aggregates SET deleted = 0 WHERE id = ?1")?
                .execute([sid])?;
        }
        kind::SESSION_UPDATED => {
            let d = SessionUpdated::deserialize(&ev.data)?;
            tx.prepare_cached(
                "UPDATE sessions SET title = coalesce(?2, title), model = coalesce(?3, model),
                 agent = coalesce(?4, agent), status = coalesce(?5, status),
                 directory = coalesce(?7, directory), metadata = coalesce(?8, metadata),
                 slug = coalesce(slug, ?9), updated = ?6 WHERE id = ?1",
            )?
            .execute(params![
                sid,
                d.title,
                d.model,
                d.agent,
                d.status,
                ev.created,
                d.directory,
                d.metadata.map(|m| m.to_string()),
                d.slug
            ])?;
        }
        kind::SESSION_DELETED => {
            tx.prepare_cached(
                "DELETE FROM message_parts WHERE message_id IN (SELECT id FROM messages WHERE session_id = ?1)",
            )?
            .execute([sid])?;
            tx.prepare_cached("DELETE FROM messages WHERE session_id = ?1")?
                .execute([sid])?;
            tx.prepare_cached("DELETE FROM transcript WHERE session_id = ?1")?
                .execute([sid])?;
            tx.prepare_cached("DELETE FROM sessions WHERE id = ?1")?
                .execute([sid])?;
            tx.prepare_cached("DELETE FROM grants WHERE scope = ?1")?
                .execute([sid])?;
            tx.prepare_cached("DELETE FROM files WHERE session_id = ?1")?
                .execute([sid])?;
            tx.prepare_cached("UPDATE aggregates SET deleted = 1 WHERE id = ?1")?
                .execute([sid])?;
        }
        kind::MESSAGE_CREATED => {
            let d = MessageCreated::deserialize(&ev.data)?;
            tx.prepare_cached(
                "INSERT INTO messages (id, session_id, ord, role, data, created)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT (id) DO NOTHING",
            )?
            .execute(params![
                d.id,
                sid,
                ev.stream_seq,
                d.role,
                serde_json::to_string(&ev.data)?,
                ev.created
            ])?;
            transcript_message(tx, &d.id)?;
        }
        // A synthetic input is for the model, not a draft the user can resend,
        // so it stays in history. Restart recovery once rejected inputs that
        // its rerun then answered, with the reason `restart`; a rebuild must
        // not hide those.
        crate::input::UPDATED
            if ev.data["state"] == "rejected" && ev.data["reason"]["type"] != "restart" =>
        {
            if let Some(rid) = ev.data["request_id"].as_str() {
                tx.prepare_cached(
                    "UPDATE messages SET data = json_set(data, '$.denied', json('true'))
                     WHERE session_id = ?1 AND role = 'user'
                       AND json_extract(data, '$.request_id') = ?2
                       AND json_extract(data, '$.denied') IS NOT 1
                       AND json_extract(data, '$.synthetic') IS NOT 1",
                )?
                .execute(params![sid, rid])?;
            }
        }
        kind::MESSAGE_PART_UPDATED => {
            let d = PartUpdated::deserialize(&ev.data)?;
            tx.prepare_cached(
                "INSERT INTO message_parts (message_id, id, ord, kind, data) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (message_id, id) DO UPDATE SET kind = excluded.kind, data = excluded.data",
            )?
            .execute(params![d.message_id, d.id, ev.stream_seq, d.kind, serde_json::to_string(&d.data)?])?;
            // A read, write, edit or change reminder records what a file's
            // mtime was when this session saw it; the newest part wins.
            if let (Some(path), Some(mtime)) = (
                d.data["file"]["path"].as_str(),
                d.data["file"]["mtime"].as_u64(),
            ) {
                let mtime = i64::try_from(mtime).unwrap_or(i64::MAX);
                tx.prepare_cached(
                    "INSERT INTO files (session_id, path, mtime) VALUES (?1, ?2, ?3)
                     ON CONFLICT (session_id, path) DO UPDATE SET mtime = excluded.mtime",
                )?
                .execute(params![sid, path, mtime])?;
            }
        }
        kind::SESSION_COMPACTED => {
            let d = Compacted::deserialize(&ev.data)?;
            tx.prepare_cached(
                "INSERT INTO messages (id, session_id, ord, role, data, created)
                 VALUES (?1, ?2, ?3, 'compaction', ?4, ?5) ON CONFLICT (id) DO NOTHING",
            )?
            .execute(params![
                d.id,
                sid,
                ev.stream_seq,
                serde_json::json!({ "reason": d.reason }).to_string(),
                ev.created
            ])?;
            transcript_message(tx, &d.id)?;
            tx.prepare_cached(
                "INSERT INTO message_parts (message_id, id, ord, kind, data)
                 VALUES (?1, 'summary', ?2, 'summary', ?3) ON CONFLICT (message_id, id) DO NOTHING",
            )?
            .execute(params![
                d.id,
                ev.stream_seq,
                serde_json::json!({ "text": d.summary }).to_string()
            ])?;
        }
        kind::PERMISSION_GRANTED => {
            let d = Granted::deserialize(&ev.data)?;
            tx.prepare_cached(
                "INSERT INTO grants (scope, tool, pattern) VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING",
            )?
            .execute(params![sid, d.tool, d.pattern])?;
        }
        "hook.decision" => {
            tx.prepare_cached(
                "INSERT INTO transcript (session_id, kind, id, rev, synthetic, tie, public_id)
                 SELECT ?1, 'hook', ?2, -?3, 1, -?4, 'msg_aclp_' || ?2
                 WHERE json_extract(?5, '$.source') = 'aclp'
                   AND json_extract(?5, '$.outcome.type') IN ('allow', 'deny', 'rewrite', 'context')
                 ON CONFLICT DO NOTHING",
            )?
            .execute(params![
                sid,
                ev.id,
                ev.created,
                ev.aggregate_seq,
                serde_json::to_string(&ev.data)?
            ])?;
        }
        "step.failed" => {
            tx.prepare_cached(
                "INSERT INTO transcript (session_id, kind, id, rev, synthetic, tie, public_id)
                 SELECT ?1, 'failure', ?2, -?3, 2, -?4, 'msg_err_' || ?2
                 WHERE json_extract(?5, '$.message_id') IS NULL
                   AND json_extract(?5, '$.aborted') IS NOT 1
                 ON CONFLICT DO NOTHING",
            )?
            .execute(params![
                sid,
                ev.id,
                ev.created,
                ev.aggregate_seq,
                serde_json::to_string(&ev.data)?
            ])?;
        }
        _ => {}
    }
    Ok(())
}

fn transcript_message(tx: &Transaction<'_>, id: &str) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO transcript (session_id, kind, id, rev, synthetic, tie, public_id)
         SELECT session_id, 'message', id, -created, 0, -ord,
             CASE WHEN role = 'user' AND json_type(data, '$.request_id') = 'text'
                 THEN json_extract(data, '$.request_id') ELSE id END
         FROM messages WHERE id = ?1 ON CONFLICT DO NOTHING",
    )?
    .execute([id])?;
    Ok(())
}
