use std::collections::HashSet;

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

fn session() -> NewEvent {
    event(
        "session",
        kind::SESSION_CREATED,
        json!({"title":"s","directory":"/tmp"}),
    )
}

fn message(id: &str, role: &str) -> NewEvent {
    event(
        &format!("m-{id}"),
        kind::MESSAGE_CREATED,
        json!({"id":id,"role":role}),
    )
}

fn part(mid: &str, id: &str, k: &str, data: Value) -> NewEvent {
    event(
        &format!("p-{mid}-{id}"),
        kind::MESSAGE_PART_UPDATED,
        json!({"message_id":mid,"id":id,"kind":k,"data":data}),
    )
}

fn tool(mid: &str, id: &str) -> NewEvent {
    part(
        mid,
        id,
        "tool",
        json!({"call_id":id,"name":"read","output":id}),
    )
}

fn outputs(tools: &[(i64, Value)]) -> Vec<&str> {
    tools
        .iter()
        .map(|(_, d)| d["output"].as_str().unwrap_or_default())
        .collect()
}

#[test]
fn messages_after_a_snapshot_are_only_the_later_ones_with_their_parts() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        session(),
        message("u", "user"),
        part("u", "text", "text", json!({"text":"hi"})),
        message("a", "assistant"),
        tool("a", "t1"),
    ])?;
    let reader = store.reader()?;
    let snap = reader.messages("s")?;
    assert_eq!(snap.val.len(), 2);
    assert!(reader.messages_after("s", snap.at)?.val.is_empty());
    store.append(vec![
        message("b", "assistant"),
        tool("b", "t2"),
        tool("b", "t3"),
    ])?;
    let later = reader.messages_after("s", snap.at)?.val;
    assert_eq!(later.len(), 1);
    assert_eq!(later[0].id, "b");
    assert_eq!(later[0].parts.len(), 2);
    let all = reader.messages("s")?.val;
    assert_eq!(all.len(), 3);
    assert_eq!(all[2], later[0]);
    Ok(())
}

#[test]
fn recent_tools_are_the_newest_parts_since_the_latest_compaction() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        session(),
        message("u", "user"),
        part("u", "text", "text", json!({"text":"hi"})),
        message("a1", "assistant"),
        part("a1", "text", "text", json!({"text":"plan"})),
        tool("a1", "t1"),
        tool("a1", "t2"),
        message("a2", "assistant"),
        tool("a2", "t3"),
        event(
            "other",
            kind::MESSAGE_CREATED,
            json!({"id":"x","role":"assistant"}),
        ),
    ])?;
    let reader = store.reader()?;
    assert_eq!(outputs(&reader.recent_tools("s", 2)?), ["t2", "t3"]);
    assert_eq!(outputs(&reader.recent_tools("s", 9)?), ["t1", "t2", "t3"]);
    assert!(reader.recent_tools("s", 0)?.is_empty());
    assert!(reader.recent_tools("elsewhere", 9)?.is_empty());
    let tools = reader.recent_tools("s", 9)?;
    assert!(tools[0].0 == tools[1].0 && tools[1].0 < tools[2].0);

    store.append(vec![
        event(
            "summary",
            kind::SESSION_COMPACTED,
            json!({"id":"c","summary":"so far","reason":"auto"}),
        ),
        message("a3", "assistant"),
        tool("a3", "t4"),
    ])?;
    assert_eq!(outputs(&reader.recent_tools("s", 9)?), ["t4"]);
    store.append(vec![
        message("a4", "assistant"),
        tool("a4", "t5"),
        tool("a4", "t6"),
    ])?;
    assert_eq!(outputs(&reader.recent_tools("s", 2)?), ["t5", "t6"]);
    assert_eq!(outputs(&reader.recent_tools("s", 9)?), ["t4", "t5", "t6"]);
    Ok(())
}

#[test]
fn messages_since_compaction_read_only_the_latest_checkpoint_and_its_tail() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let compact = |id: &str| {
        event(
            &format!("e-{id}"),
            kind::SESSION_COMPACTED,
            json!({"id":id,"summary":"so far","reason":"auto"}),
        )
    };
    store.append(vec![
        session(),
        message("u", "user"),
        message("a1", "assistant"),
        tool("a1", "t1"),
    ])?;
    let reader = store.reader()?;
    let ids = |v: &[plasma_store::Message]| v.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
    let whole = reader.messages("s")?;
    let since = reader.messages_since_compaction("s")?;
    assert_eq!(since.at, whole.at);
    assert_eq!(ids(&since.val), ids(&whole.val));

    store.append(vec![
        compact("c1"),
        message("a2", "assistant"),
        tool("a2", "t2"),
        compact("c2"),
        message("a3", "assistant"),
        tool("a3", "t3"),
    ])?;
    let whole = reader.messages("s")?;
    let since = reader.messages_since_compaction("s")?;
    assert_eq!(whole.val.len(), 6);
    assert_eq!(ids(&since.val), ["c2", "a3"]);
    assert_eq!(since.val[0].role, "compaction");
    assert_eq!(since.val[0].parts[0].data["text"], "so far");
    assert_eq!(since.val[1].parts, whole.val[5].parts);
    assert!(
        reader
            .messages_since_compaction("elsewhere")?
            .val
            .is_empty()
    );
    Ok(())
}

#[test]
fn steps_through_counts_the_assistant_messages_up_to_a_position() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        session(),
        message("u", "user"),
        message("a1", "assistant"),
        tool("a1", "t1"),
        message("u2", "user"),
        message("a2", "assistant"),
        tool("a2", "t2"),
        event(
            "summary",
            kind::SESSION_COMPACTED,
            json!({"id":"c","summary":"so far","reason":"auto"}),
        ),
        message("a3", "assistant"),
        tool("a3", "t3"),
    ])?;
    let reader = store.reader()?;
    let tools = reader.recent_tools("s", 9)?;
    assert_eq!(tools.len(), 1);
    assert_eq!(reader.steps_through("s", tools[0].0)?, 3);
    let all = reader.messages("s")?.val;
    assert_eq!(all.len(), 6);
    assert_eq!(reader.steps_through("s", 0)?, 0);
    assert_eq!(reader.steps_through("s", i64::MAX)?, 3);
    assert_eq!(reader.steps_through("elsewhere", i64::MAX)?, 0);
    Ok(())
}

fn folded(reader: &plasma_store::Reader) -> Result<Vec<String>, plasma_store::Error> {
    let mut seen = HashSet::new();
    Ok(reader
        .inputs_at("s", i64::MAX)?
        .val
        .into_iter()
        .filter(|(_, input)| input["state"] == "delivered" && input["turnID"].is_string())
        .map(|(rid, _)| rid)
        .filter(|rid| seen.insert(rid.clone()))
        .collect())
}

fn agrees(reader: &plasma_store::Reader, want: &[&str]) -> R {
    let mut got = reader.delivered("s")?;
    got.sort();
    let mut folded = folded(reader)?;
    folded.sort();
    assert_eq!(got, folded);
    assert_eq!(got, want);
    Ok(())
}

fn queued(rid: &str) -> NewEvent {
    event(
        &format!("q-{rid}"),
        "prompt.queued",
        json!({"request_id":rid,"text":"x","files":[]}),
    )
}

fn delivered(rid: &str, turn: &str) -> [NewEvent; 2] {
    [
        event(
            &format!("m-{rid}"),
            kind::MESSAGE_CREATED,
            json!({"id":format!("msg-{rid}"),"role":"user","request_id":rid}),
        ),
        event(
            &format!("d-{rid}"),
            input::UPDATED,
            json!({"request_id":rid,"messageID":format!("msg-{rid}"),"turnID":turn,"state":"delivered","actualDelivery":"nextTurn"}),
        ),
    ]
}

#[test]
fn delivered_requests_are_the_ones_the_receipts_say_are_delivered() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let mut evs = vec![session()];
    for rid in ["old", "mine", "steer", "other", "rejected", "cancelled"] {
        evs.push(queued(rid));
        evs.push(event(
            &format!("a-{rid}"),
            input::UPDATED,
            json!({"request_id":rid,"admission":"queued"}),
        ));
    }
    evs.extend(delivered("old", "t1"));
    evs.push(event(
        "c-old",
        input::UPDATED,
        json!({"request_id":"old","state":"consumed","firstStepID":"s1"}),
    ));
    evs.extend(delivered("mine", "t2"));
    evs.extend(delivered("other", "t3"));
    evs.extend(delivered("steer", "t2"));
    evs.extend(delivered("rejected", "t2"));
    evs.push(event(
        "r-rejected",
        input::UPDATED,
        json!({"request_id":"rejected","state":"rejected","reason":{"type":"turnEnded"}}),
    ));
    evs.push(event(
        "x-cancelled",
        "prompt.cancelled",
        json!({"request_id":"cancelled"}),
    ));
    store.append(evs)?;
    let reader = store.reader()?;
    assert_eq!(reader.delivered("s")?, ["mine", "other", "steer"]);
    agrees(&reader, &["mine", "other", "steer"])?;

    store.append(vec![event(
        "c-mine",
        input::UPDATED,
        json!({"request_id":"mine","state":"consumed","firstStepID":"s2","turnID":"t4"}),
    )])?;
    assert_eq!(reader.delivered("s")?, ["other", "steer"]);
    agrees(&reader, &["other", "steer"])?;
    assert_eq!(reader.delivered("elsewhere")?, Vec::<String>::new());
    Ok(())
}

#[test]
fn delivered_follows_receipts_through_requeue_cancel_rejection_and_a_carried_rerun() -> R {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let mut evs = vec![session()];
    for rid in [
        "requeued",
        "requeued-again",
        "cancelled",
        "rejected",
        "carried",
    ] {
        evs.push(queued(rid));
        evs.extend(delivered(rid, "t1"));
    }
    evs.push(event(
        "orphan-d",
        input::UPDATED,
        json!({"request_id":"orphan","state":"delivered","turnID":"t1"}),
    ));
    evs.push(event(
        "x-cancelled",
        "prompt.cancelled",
        json!({"request_id":"cancelled"}),
    ));
    evs.push(event(
        "r-rejected",
        input::UPDATED,
        json!({"request_id":"rejected","state":"rejected","reason":{"type":"turnEnded"}}),
    ));
    for rid in ["requeued", "requeued-again"] {
        evs.push(event(
            &format!("q2-{rid}"),
            "prompt.queued",
            json!({"request_id":rid,"text":"x","files":[]}),
        ));
    }
    evs.extend(delivered("requeued-again", "t2").into_iter().map(|mut e| {
        e.id = format!("again-{}", e.id);
        e
    }));
    evs.extend([
        event(
            "turn-1-end",
            "turn.finished",
            json!({"turn_id":"t1","reason":"interrupted","by":"restart","retryable":true}),
        ),
        event("idle", kind::SESSION_UPDATED, json!({"status":"idle"})),
        event(
            "turn-2",
            "turn.started",
            json!({"turn_id":"t3","request_id":null}),
        ),
    ]);
    store.append(evs)?;
    let reader = store.reader()?;
    assert_eq!(reader.input("s", "orphan")?.val, None);
    agrees(&reader, &["carried", "requeued-again"])?;
    assert_eq!(reader.delivered("s")?, ["carried", "requeued-again"]);

    store.append(vec![event(
        "c-carried",
        input::UPDATED,
        json!({"request_id":"carried","state":"consumed","firstStepID":"s3","turnID":"t3"}),
    )])?;
    agrees(&reader, &["requeued-again"])?;
    let receipt = reader.input("s", "carried")?.val.ok_or("missing receipt")?;
    assert_eq!(receipt["state"], "consumed");
    assert_eq!(receipt["turnID"], "t3");
    assert_eq!(receipt["firstStepID"], "s3");

    store.append(vec![event(
        "x-again",
        "prompt.cancelled",
        json!({"request_id":"requeued-again"}),
    )])?;
    agrees(&reader, &[])?;
    Ok(())
}
