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

    /// The requests delivered to `turn` and neither consumed nor rejected, in
    /// delivery order. Only `input.updated` names a turn, so the prompts and
    /// messages of the session are never read.
    pub fn delivered(&self, sid: &str, turn: &str) -> Result<Vec<String>> {
        let events = self.aggregate_of(sid, &[UPDATED, "prompt.cancelled"])?;
        let mut order = Vec::new();
        let mut seen = HashMap::<&str, (bool, Option<&str>)>::new();
        for e in &events {
            let Some(rid) = e.data["request_id"].as_str() else {
                continue;
            };
            let cur = seen.entry(rid).or_default();
            if e.kind != UPDATED {
                cur.0 = false;
                continue;
            }
            if let Some(s) = e.data.get("state") {
                cur.0 = s == "delivered";
            }
            if let Some(t) = e.data.get("turnID").and_then(Value::as_str) {
                if cur.1.is_none() {
                    order.push(rid);
                }
                cur.1 = Some(t);
            }
        }
        Ok(order
            .into_iter()
            .filter(|rid| seen.get(rid) == Some(&(true, Some(turn))))
            .map(str::to_owned)
            .collect())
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
