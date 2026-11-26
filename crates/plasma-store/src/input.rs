use std::collections::HashMap;

use serde_json::{Value, json};

use crate::{Event, Reader, Result, Snapshot};

pub const UPDATED: &str = "input.updated";

impl Reader {
    pub fn input(&self, sid: &str, rid: &str) -> Result<Snapshot<Option<Value>>> {
        self.input_at(sid, rid, i64::MAX)
    }

    pub fn input_at(&self, sid: &str, rid: &str, seq: i64) -> Result<Snapshot<Option<Value>>> {
        self.snapshot_aggregate(sid, |s| {
            let iter = s.aggregate_events(sid).filter(|e| {
                e.stream_seq <= seq
                    && matches!(
                        e.kind.as_str(),
                        "prompt.queued" | UPDATED | "prompt.cancelled" | "message.created"
                    )
                    && e.data["request_id"].as_str() == Some(rid)
            });
            Ok(receipt(iter, sid, rid))
        })
    }

    /// The requests whose receipt says `delivered` with a turn, whichever turn
    /// delivered them, in delivery order.
    pub fn delivered(&self, sid: &str) -> Result<Vec<String>> {
        self.with_aggregate(sid, |s| {
            let mut by_request = HashMap::<&str, Vec<&Event>>::new();
            let mut last_queued = HashMap::<&str, i64>::new();
            for e in s.aggregate_events(sid) {
                let Some(rid) = e.data["request_id"].as_str() else {
                    continue;
                };
                match e.kind.as_str() {
                    "prompt.queued" => {
                        last_queued.insert(rid, e.aggregate_seq);
                    }
                    UPDATED | "prompt.cancelled" => {
                        by_request.entry(rid).or_default().push(e);
                    }
                    _ => {}
                }
            }
            let mut found = Vec::new();
            for (rid, evs) in by_request {
                if delivered_after(&evs, 0).is_none() {
                    continue;
                }
                let Some(&queued) = last_queued.get(rid) else {
                    continue;
                };
                if let Some(first) = delivered_after(&evs, queued) {
                    found.push((first, rid));
                }
            }
            found.sort_unstable();
            Ok(found.into_iter().map(|(_, rid)| rid.to_owned()).collect())
        })
    }

    pub fn inputs_at(&self, sid: &str, seq: i64) -> Result<Snapshot<Vec<(String, Value)>>> {
        self.snapshot_aggregate(sid, |s| {
            let mut order = Vec::new();
            let mut by_request = HashMap::<&str, Vec<&Event>>::new();
            for e in s.aggregate_events(sid) {
                if e.stream_seq > seq {
                    continue;
                }
                if !matches!(
                    e.kind.as_str(),
                    "prompt.queued" | UPDATED | "prompt.cancelled" | "message.created"
                ) {
                    continue;
                }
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
