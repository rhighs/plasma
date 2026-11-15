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
                "{} WHERE aggregate_id = ?1 AND stream_seq <= ?2 ORDER BY aggregate_seq",
                crate::EVENT_SELECT
            ))?;
            let events = crate::collect(stmt.query(rusqlite::params![sid, seq])?)?;
            Ok(receipt(events.iter(), sid, rid))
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
