use plasma_store::{NewEvent, Store, input, kind};
use serde_json::{Value, json};

type R = Result<(), Box<dyn std::error::Error>>;

fn event(id: &str, kind: &str, data: Value) -> NewEvent {
    NewEvent {
        id: id.into(),
        aggregate_id: "s".into(),
        kind: kind.into(),
        version: 1,
        data,
    }
}

#[test]
fn input_receipts_do_not_deserialize_unrelated_session_history() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        event(
            "session",
            kind::SESSION_CREATED,
            json!({"title":"s","directory":"/tmp"}),
        ),
        event("queued", "prompt.queued", json!({"request_id":"r"})),
        event(
            "other-updated",
            input::UPDATED,
            json!({"request_id":"other"}),
        ),
        event("unrelated", "unrelated.event", json!({})),
    ])?;
    let conn = rusqlite::Connection::open(dir.path().join("kernel.db"))?;
    conn.execute(
        "UPDATE events SET data = '{' WHERE id IN ('unrelated', 'other-updated')",
        [],
    )?;
    drop(conn);
    let reader = store.reader()?;
    let receipt = reader
        .input_at("s", "r", i64::MAX)?
        .val
        .ok_or("missing receipt")?;
    assert_eq!(receipt["state"], "admitted");
    Ok(())
}

#[test]
fn receipts_replay_at_their_cursor_and_survive_rebuild_and_reopen() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let reader = store.reader()?;
    assert_eq!(reader.input("s", "r")?.val, None);
    let events = store.append(vec![
        event("session", kind::SESSION_CREATED, json!({"title":"s","directory":"/tmp"})),
        event("queued", "prompt.queued", json!({"request_id":"r","steer":true})),
        event("admitted", input::UPDATED, json!({"request_id":"r","admission":"steering"})),
        event("message", kind::MESSAGE_CREATED, json!({"id":"m","role":"user","request_id":"r"})),
        event("delivered", input::UPDATED, json!({"request_id":"r","state":"delivered","messageID":"m","turnID":"t","actualDelivery":"nextTurn"})),
        event("consumed", input::UPDATED, json!({"request_id":"r","state":"consumed","firstStepID":"step"})),
    ])?;
    let early = reader
        .input_at("s", "r", events[1].stream_seq)?
        .val
        .ok_or("missing early receipt")?;
    assert_eq!(early["state"], "admitted");
    assert_eq!(early["intent"], "steer");
    assert!(early.get("turnID").is_none());
    assert!(early.get("firstStepID").is_none());
    let final_receipt = reader.input("s", "r")?.val;
    let final_value = final_receipt.as_ref().ok_or("missing final receipt")?;
    assert_eq!(final_value["state"], "consumed");
    assert_eq!(final_value["actualDelivery"], "nextTurn");
    store.rebuild()?;
    assert_eq!(reader.input("s", "r")?.val, final_receipt);
    drop(reader);
    drop(store);
    let store = Store::open(dir.path())?;
    assert_eq!(store.reader()?.input("s", "r")?.val, final_receipt);
    Ok(())
}

#[test]
fn batch_receipts_match_individual_receipts_in_admission_order() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![event(
        "session",
        kind::SESSION_CREATED,
        json!({"title":"s","directory":"/tmp"}),
    )])?;
    let events = store.append(vec![
        event(
            "q1",
            "prompt.queued",
            json!({"request_id":"z","steer":true}),
        ),
        event(
            "orphan",
            input::UPDATED,
            json!({"request_id":"orphan","state":"consumed"}),
        ),
        event("q2", "prompt.queued", json!({"request_id":"a"})),
        event(
            "m",
            kind::MESSAGE_CREATED,
            json!({"id":"m","role":"user","request_id":"z"}),
        ),
        event(
            "d",
            input::UPDATED,
            json!({"request_id":"z","state":"consumed","firstStepID":"step"}),
        ),
        event("c", "prompt.cancelled", json!({"request_id":"a"})),
    ])?;
    let reader = store.reader()?;
    for seq in [events[3].stream_seq, i64::MAX] {
        let batch = reader.inputs_at("s", seq)?.val;
        let expected = ["z", "a"]
            .into_iter()
            .map(|id| {
                Ok((
                    id.to_owned(),
                    reader
                        .input_at("s", id, seq)?
                        .val
                        .ok_or("missing receipt")?,
                ))
            })
            .collect::<Result<Vec<_>, Box<dyn std::error::Error>>>()?;
        assert_eq!(batch, expected);
    }
    Ok(())
}

#[test]
fn legacy_message_only_receipts_do_not_invent_turns_or_steps() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        event(
            "s",
            kind::SESSION_CREATED,
            json!({"title":"s","directory":"/tmp"}),
        ),
        event("q", "prompt.queued", json!({"request_id":"r"})),
        event(
            "m",
            kind::MESSAGE_CREATED,
            json!({"id":"m","role":"user","request_id":"r","denied":true}),
        ),
    ])?;
    let receipt = store
        .reader()?
        .input("s", "r")?
        .val
        .ok_or("missing legacy receipt")?;
    assert_eq!(receipt["state"], "rejected");
    for key in ["turnID", "firstStepID", "actualDelivery", "admission"] {
        assert!(receipt.get(key).is_none(), "{key}");
    }
    assert_eq!(store.reader()?.input("s", "unknown")?.val, None);
    Ok(())
}

#[test]
fn rejected_input_projects_its_message_out_of_model_history() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let other = |id: &str, kind: &str, data: Value| NewEvent {
        aggregate_id: "other".into(),
        ..event(id, kind, data)
    };
    let created = |id: &str, rid: &str| json!({"id":id,"role":"user","request_id":rid});
    store.append(vec![
        event(
            "s",
            kind::SESSION_CREATED,
            json!({"title":"s","directory":"/tmp"}),
        ),
        other(
            "o",
            kind::SESSION_CREATED,
            json!({"title":"o","directory":"/tmp"}),
        ),
        event("m1", kind::MESSAGE_CREATED, created("m1", "r")),
        event("m2", kind::MESSAGE_CREATED, created("m2", "kept")),
        other("m3", kind::MESSAGE_CREATED, created("m3", "r")),
        event(
            "m4",
            kind::MESSAGE_CREATED,
            json!({"id":"m4","role":"user","request_id":"note","synthetic":true}),
        ),
        event("m5", kind::MESSAGE_CREATED, created("m5", "answered")),
        event(
            "synthetic",
            input::UPDATED,
            json!({"request_id":"note","state":"rejected"}),
        ),
        event(
            "restart",
            input::UPDATED,
            json!({"request_id":"answered","state":"rejected","reason":{"type":"restart"}}),
        ),
        event(
            "u",
            input::UPDATED,
            json!({"request_id":"r","state":"rejected"}),
        ),
        event(
            "again",
            input::UPDATED,
            json!({"request_id":"r","state":"rejected"}),
        ),
        event(
            "noise",
            input::UPDATED,
            json!({"request_id":"kept","state":"consumed"}),
        ),
    ])?;
    let denied = |store: &Store| -> Result<Vec<(String, bool)>, Box<dyn std::error::Error>> {
        let reader = store.reader()?;
        let mut out = Vec::new();
        for sid in ["s", "other"] {
            for m in reader.messages(sid)?.val {
                out.push((m.id, m.data["denied"] == true));
            }
        }
        Ok(out)
    };
    let expected = vec![
        ("m1".to_owned(), true),
        ("m2".to_owned(), false),
        ("m4".to_owned(), false),
        ("m5".to_owned(), false),
        ("m3".to_owned(), false),
    ];
    assert_eq!(denied(&store)?, expected);
    store.rebuild()?;
    assert_eq!(denied(&store)?, expected);
    Ok(())
}

#[test]
fn migration_hides_inputs_rejected_before_the_denied_flag() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let created = |id: &str, rid: &str| json!({"id":id,"role":"user","request_id":rid});
    store.append(vec![
        event(
            "s",
            kind::SESSION_CREATED,
            json!({"title":"s","directory":"/tmp"}),
        ),
        event("m1", kind::MESSAGE_CREATED, created("m1", "r")),
        event("m2", kind::MESSAGE_CREATED, created("m2", "kept")),
        event(
            "u",
            input::UPDATED,
            json!({"request_id":"r","state":"rejected"}),
        ),
    ])?;
    drop(store);
    let conn = rusqlite::Connection::open(dir.path().join("kernel.db"))?;
    conn.execute(
        "UPDATE messages SET data = json_remove(data, '$.denied')",
        [],
    )?;
    conn.pragma_update(None, "user_version", 6)?;
    drop(conn);
    let store = Store::open(dir.path())?;
    let got: Vec<_> = store
        .reader()?
        .messages("s")?
        .val
        .into_iter()
        .map(|m| (m.id, m.data["denied"] == true))
        .collect();
    assert_eq!(got, [("m1".to_owned(), true), ("m2".to_owned(), false)]);
    Ok(())
}
