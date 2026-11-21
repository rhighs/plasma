use std::collections::HashMap;

use serde_json::{Value, json};

use crate::{Event, Reader, Result, Snapshot};

pub const UPDATED: &str = "input.updated";

impl Reader {
    pub fn input(&self, sid: &str, rid: &str) -> Result<Snapshot<Option<Value>>> {
        self.input_at(sid, rid, i64::MAX)
    }

    pub fn input_at(&self, sid: &str, rid: &str, seq: i64) -> Result<Snapshot<Option<Value>>> {
        self.snapshot(|tx| {
            let mut stmt = tx.prepare_cached(&format!(
                "{} INDEXED BY events_type WHERE aggregate_id = ?1 AND stream_seq <= ?2
                 AND type IN ('prompt.queued', 'input.updated', 'prompt.cancelled', 'message.created')
                 AND CASE WHEN json_valid(data)
                     THEN json_extract(data, '$.request_id') END = ?3
                 ORDER BY aggregate_seq",
                crate::EVENT_SELECT
            ))?;
            let events = crate::collect(stmt.query(rusqlite::params![sid, seq, rid])?)?;
            Ok(receipt(events.iter(), sid, rid))
        })
    }

    /// The requests whose receipt says `delivered` with a turn, whichever turn
    /// delivered them, in delivery order. A restart can leave one for the rerun
    /// to consume. Only `input.updated` names a turn, so the prompts and
    /// messages of the session are never decoded; each candidate is checked
    /// against its latest `prompt.queued`, which opens a receipt and resets it.
    pub fn delivered(&self, sid: &str) -> Result<Vec<String>> {
        let events = self.aggregate_of(sid, &[UPDATED, "prompt.cancelled"])?;
        let mut by_request = HashMap::<&str, Vec<&Event>>::new();
        for e in &events {
            if let Some(rid) = e.data["request_id"].as_str() {
                by_request.entry(rid).or_default().push(e);
            }
        }
        let mut found = Vec::new();
        for (rid, evs) in by_request {
            if delivered_after(&evs, 0).is_none() {
                continue;
            }
            let Some(queued) = self.last_queued(sid, rid)? else {
                continue;
            };
            if let Some(first) = delivered_after(&evs, queued) {
                found.push((first, rid));
            }
        }
        found.sort_unstable();
        Ok(found.into_iter().map(|(_, rid)| rid.to_owned()).collect())
    }

    fn last_queued(&self, sid: &str, rid: &str) -> Result<Option<i64>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT max(aggregate_seq) FROM events INDEXED BY events_type
             WHERE aggregate_id = ?1 AND type = 'prompt.queued'
             AND CASE WHEN json_valid(data)
                 THEN json_extract(data, '$.request_id') END = ?2",
        )?;
        Ok(stmt.query_row(rusqlite::params![sid, rid], |r| r.get(0))?)
    }

    pub fn inputs_at(&self, sid: &str, seq: i64) -> Result<Snapshot<Vec<(String, Value)>>> {
        self.snapshot(|tx| {
            let mut stmt = tx.prepare_cached(&format!(
                "{} INDEXED BY events_type WHERE aggregate_id = ?1 AND stream_seq <= ?2
                 AND type IN ('prompt.queued', 'input.updated', 'prompt.cancelled', 'message.created')
                 ORDER BY aggregate_seq",
                crate::EVENT_SELECT
            ))?;
            let events = crate::collect(stmt.query(rusqlite::params![sid, seq])?)?;
            let mut order = Vec::new();
            let mut by_request = HashMap::<&str, Vec<&Event>>::new();
            for e in &events {
                if let Some(rid) = e.data["request_id"].as_str() {
                    if e.kind == "prompt.queued" {
                        order.push(rid);
                    }
                    by_request.entry(rid).or_default().push(e);
                }
            }
            Ok(order
                .into_iter()
                .filter_map(|rid| {
                    receipt(by_request.get(rid)?.iter().copied(), sid, rid)
                        .map(|value| (rid.to_owned(), value))
                })
                .collect())
        })
    }
}

/// What `receipt` would say after `after`: the sequence of the update that
/// first named a turn, when the last state is `delivered` and a turn was named.
fn delivered_after(events: &[&Event], after: i64) -> Option<i64> {
    let mut delivered = false;
    let mut first = None;
    for e in events.iter().filter(|e| e.aggregate_seq > after) {
        if e.kind != UPDATED {
            delivered = false;
            continue;
        }
        if let Some(s) = e.data.get("state") {
            delivered = s == "delivered";
        }
        if e.data.get("turnID").is_some_and(Value::is_string) {
            first.get_or_insert(e.aggregate_seq);
        }
    }
    first.filter(|_| delivered)
}

fn receipt<'a>(events: impl Iterator<Item = &'a Event>, sid: &str, rid: &str) -> Option<Value> {
    let mut receipt = None;
    for e in events {
        let d = &e.data;
        if d["request_id"].as_str() != Some(rid) {
            continue;
        }
        match e.kind.as_str() {
            "prompt.queued" => {
                receipt = Some(json!({
                    "sessionID": sid, "requestID": rid, "revision": 1,
                    "intent": d["intent"].as_str().unwrap_or(if d["steer"] == true { "steer" } else { "queue" }),
                    "state": "admitted"
                }));
            }
            UPDATED => {
                if let Some(Value::Object(r)) = &mut receipt
                    && let Some(delta) = d.as_object()
                {
                    for (key, value) in delta {
                        if key != "request_id" {
                            r.insert(key.clone(), value.clone());
                        }
                    }
                }
            }
            "prompt.cancelled" => {
                if let Some(r) = &mut receipt {
                    r["state"] = json!("cancelled");
                }
            }
            "message.created" => {
                if let Some(r) = &mut receipt {
                    r["messageID"] = d["id"].clone();
                    r["state"] = json!(if d["denied"] == true {
                        "rejected"
                    } else {
                        "delivered"
                    });
                }
            }
            _ => {}
        }
    }
    receipt
}
