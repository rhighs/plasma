use std::path::Path;

use plasma_store::{Event, NewEvent, Store, kind};
use serde_json::{Value, json};

type Test = Result<(), Box<dyn std::error::Error>>;

fn event(id: impl Into<String>, kind: &str, data: Value) -> NewEvent {
    NewEvent {
        id: id.into(),
        aggregate_id: "s".into(),
        kind: kind.into(),
        version: 1,
        data,
    }
}

fn rewrite_created(dir: &Path, mut map: impl FnMut(&Event) -> i64) -> Test {
    let path = plasma_store::aggregate_path(dir, "s");
    let text = std::fs::read_to_string(&path)?;
    let mut out = String::new();
    for line in text.lines() {
        let mut ev: Event = serde_json::from_str(line)?;
        ev.created = map(&ev);
        out.push_str(&serde_json::to_string(&ev)?);
        out.push('\n');
    }
    std::fs::write(path, out)?;
    let _ = std::fs::remove_file(dir.join("store/index.json"));
    Ok(())
}

#[test]
fn colliding_public_ids_traverse_each_message_once() -> Test {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        event(
            "session",
            kind::SESSION_CREATED,
            json!({"title":"pagination", "directory":"/tmp"}),
        ),
        event(
            "oldest",
            kind::MESSAGE_CREATED,
            json!({"id":"m0","role":"user","request_id":"r0"}),
        ),
        event(
            "user",
            kind::MESSAGE_CREATED,
            json!({"id":"m1","role":"user","request_id":"shared"}),
        ),
        event(
            "assistant",
            kind::MESSAGE_CREATED,
            json!({"id":"shared","role":"assistant"}),
        ),
        event(
            "namespace",
            kind::MESSAGE_CREATED,
            json!({"id":"m2","role":"user","request_id":"message:m1"}),
        ),
    ])?;
    let reader = store.reader()?;
    for (asc, expected) in [
        (false, ["m2", "shared", "m1", "m0"]),
        (true, ["m0", "m1", "shared", "m2"]),
    ] {
        let mut cursor = None;
        let mut seen = Vec::new();
        for _ in 0..4 {
            let page = reader
                .message_page("s", asc, cursor.as_deref(), 1)?
                .val
                .unwrap();
            assert_eq!(page.messages.len(), 1);
            seen.push(page.messages[0].id.clone());
            cursor = page.next;
        }
        assert_eq!(seen, expected);
        assert!(cursor.is_none());
    }
    assert!(
        reader
            .message_page("s", false, Some("shared"), 1)?
            .val
            .is_none()
    );
    assert_eq!(
        reader
            .message_page("s", true, Some("r0"), 1)?
            .val
            .unwrap()
            .messages[0]
            .id,
        "m1"
    );
    Ok(())
}

#[test]
fn page_selects_before_hydrating_and_keeps_a_snapshot_head() -> Test {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let mut events = vec![event(
        "session",
        kind::SESSION_CREATED,
        json!({"title":"pagination", "directory":"/tmp"}),
    )];
    for i in 0..1000 {
        events.push(event(
            format!("created{i}"),
            kind::MESSAGE_CREATED,
            json!({"id":format!("m{i}"),"role":"user","request_id":format!("r{i}")}),
        ));
        events.push(event(
            format!("part{i}"),
            kind::MESSAGE_PART_UPDATED,
            json!({"message_id":format!("m{i}"),"id":format!("p{i}"),"kind":"text","data":{"text":"界".repeat(3000)}}),
        ));
        events.push(event(
            format!("step{i}"),
            "step.finished",
            json!({"message_id":format!("m{i}"),"usage":{"input":i},"payload":"x".repeat(8000)}),
        ));
    }
    store.append(events)?;
    let reader = store.reader()?;
    let all_parts: usize = reader
        .messages("s")?
        .val
        .iter()
        .flat_map(|m| &m.parts)
        .map(|p| p.data.to_string().len())
        .sum();
    let all_events: usize = reader
        .aggregate("s")?
        .iter()
        .map(|e| e.data.to_string().len())
        .sum();
    let page = reader.message_page("s", false, None, 1)?;
    assert_eq!(page.at, reader.head()?);
    let page = page.val.unwrap();
    assert_eq!(page.next.as_deref(), Some("r999"));
    assert_eq!(page.messages.len(), 1);
    assert_eq!(page.messages[0].id, "m999");
    assert_eq!(page.messages[0].parts.len(), 1);
    assert_eq!(page.events.len(), 1);
    assert_eq!(page.events[0].id, "step999");
    let page_parts: usize = page
        .messages
        .iter()
        .flat_map(|m| &m.parts)
        .map(|p| p.data.to_string().len())
        .sum();
    let page_events: usize = page.events.iter().map(|e| e.data.to_string().len()).sum();
    assert_eq!(all_parts, page_parts * 1000);
    assert!(all_events > page_events * 1000);
    let page = reader
        .message_page("s", false, Some("r999"), 2)?
        .val
        .unwrap();
    assert_eq!(
        page.messages
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        ["m997", "m998"]
    );
    assert_eq!(page.next.as_deref(), Some("r997"));
    assert!(
        reader
            .message_page("s", false, Some("m999"), 1)?
            .val
            .is_none()
    );
    assert!(
        reader
            .message_page("s", true, Some("r999"), 1)?
            .val
            .unwrap()
            .messages
            .is_empty()
    );
    assert!(
        reader
            .message_page("s", false, Some("r0"), 1)?
            .val
            .unwrap()
            .next
            .is_none()
    );
    assert!(
        reader
            .message_page("other", false, None, 1)?
            .val
            .unwrap()
            .messages
            .is_empty()
    );
    Ok(())
}

fn walk(
    reader: &plasma_store::Reader,
    asc: bool,
    limit: usize,
) -> Result<Vec<Vec<String>>, Box<dyn std::error::Error>> {
    let mut cursor = None;
    let mut out = Vec::new();
    loop {
        let page = reader
            .message_page("s", asc, cursor.as_deref(), limit)?
            .val
            .ok_or("missing page")?;
        let mut ids: Vec<String> = page
            .messages
            .iter()
            .map(|m| m.id.clone())
            .chain(
                page.events
                    .iter()
                    .filter(|e| e.kind == "step.failed" && e.data["message_id"].is_null())
                    .map(|e| e.id.clone()),
            )
            .collect();
        ids.sort();
        out.push(ids);
        cursor = page.next;
        if cursor.is_none() {
            return Ok(out);
        }
    }
}

#[test]
fn a_turn_failure_without_a_message_is_one_row_of_exactly_one_page() -> Test {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let failed = |id: &str, extra: Value| {
        let mut data = json!({"turn_id":"t","step":1,"message_id":null,"error":id});
        data.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        event(id, "step.failed", data)
    };
    store.append(vec![
        event(
            "session",
            kind::SESSION_CREATED,
            json!({"title":"t", "directory":"/tmp"}),
        ),
        event(
            "u0",
            kind::MESSAGE_CREATED,
            json!({"id":"m0","role":"user","request_id":"r0"}),
        ),
        failed("f0", json!({})),
        event(
            "a1",
            kind::MESSAGE_CREATED,
            json!({"id":"m1","role":"assistant"}),
        ),
        failed("f1", json!({"retryable":true})),
        failed("f2", json!({"aborted":true,"by":"restart"})),
        event(
            "u2",
            kind::MESSAGE_CREATED,
            json!({"id":"m2","role":"user","request_id":"r2"}),
        ),
        failed("f3", json!({})),
    ])?;
    drop(store);
    rewrite_created(dir.path(), |ev| match ev.id.as_str() {
        "u0" => 10,
        "f0" => 15,
        "a1" => 20,
        "f1" | "f2" => 30,
        "u2" => 40,
        "f3" => 50,
        _ => ev.created,
    })?;
    let store = Store::open(dir.path())?;
    let reader = store.reader()?;

    let newest_first = ["f3", "m2", "f1", "m1", "f0", "m0"];
    for asc in [false, true] {
        let mut order = newest_first.to_vec();
        if asc {
            order.reverse();
        }
        for limit in 1..=7 {
            let got = walk(&reader, asc, limit)?;
            let expected: Vec<Vec<String>> = order
                .chunks(limit)
                .map(|c| {
                    let mut ids: Vec<String> = c.iter().map(|s| (*s).to_owned()).collect();
                    ids.sort();
                    ids
                })
                .collect();
            assert_eq!(got, expected, "asc={asc} limit={limit}");
        }
    }
    let page = reader
        .message_page("s", false, Some("msg_err_f1"), 1)?
        .val
        .unwrap();
    assert_eq!(page.messages[0].id, "m1");
    assert!(page.events.is_empty());
    Ok(())
}

#[test]
fn a_subagent_turn_failure_shows_on_an_empty_page() -> Test {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        event(
            "s",
            kind::SESSION_CREATED,
            json!({"title":"child","directory":"/tmp"}),
        ),
        event(
            "f",
            "step.failed",
            json!({"turn_id":"t","step":1,"message_id":null,"error":"provider login failed"}),
        ),
    ])?;
    let reader = store.reader()?;
    let page = reader.message_page("s", false, None, 20)?.val.unwrap();
    assert!(page.messages.is_empty());
    assert_eq!(page.events.len(), 1);
    assert_eq!(page.events[0].data["error"], "provider login failed");
    Ok(())
}

#[test]
fn same_millisecond_user_prompt_and_turn_failure_sort_by_stream_seq() -> Test {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let failed = |id: &str| {
        event(
            id,
            "step.failed",
            json!({"turn_id":"t","step":1,"message_id":null,"error":id}),
        )
    };
    store.append(vec![
        event(
            "session",
            kind::SESSION_CREATED,
            json!({"title":"same-ms", "directory":"/tmp"}),
        ),
        event(
            "u0",
            kind::MESSAGE_CREATED,
            json!({"id":"m0","role":"user","request_id":"r0"}),
        ),
        failed("f0"),
        event(
            "u1",
            kind::MESSAGE_CREATED,
            json!({"id":"m1","role":"user","request_id":"r1"}),
        ),
        failed("f1"),
    ])?;
    drop(store);
    rewrite_created(dir.path(), |_| 1_000)?;

    let store = Store::open(dir.path())?;
    let reader = store.reader()?;

    let newest_first = ["f1", "m1", "f0", "m0"];
    for asc in [false, true] {
        let mut order = newest_first.to_vec();
        if asc {
            order.reverse();
        }
        for limit in 1..=5 {
            let got = walk(&reader, asc, limit)?;
            let expected: Vec<Vec<String>> = order
                .chunks(limit)
                .map(|c| {
                    let mut ids: Vec<String> = c.iter().map(|s| (*s).to_owned()).collect();
                    ids.sort();
                    ids
                })
                .collect();
            assert_eq!(got, expected, "asc={asc} limit={limit}");
        }
    }
    Ok(())
}

#[test]
fn a_clock_step_backwards_keeps_stream_seq_order() -> Test {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    store.append(vec![
        event(
            "session",
            kind::SESSION_CREATED,
            json!({"title":"skew", "directory":"/tmp"}),
        ),
        event(
            "u0",
            kind::MESSAGE_CREATED,
            json!({"id":"m0","role":"user","request_id":"r0"}),
        ),
        event(
            "a0",
            kind::MESSAGE_CREATED,
            json!({"id":"m1","role":"assistant"}),
        ),
        event(
            "f0",
            "step.failed",
            json!({"turn_id":"t","step":1,"message_id":null,"error":"f0"}),
        ),
        event(
            "u1",
            kind::MESSAGE_CREATED,
            json!({"id":"m2","role":"user","request_id":"r2"}),
        ),
    ])?;
    drop(store);
    rewrite_created(dir.path(), |ev| 1_000_000 - ev.stream_seq * 1_000)?;
    let store = Store::open(dir.path())?;
    let reader = store.reader()?;

    let newest_first = ["m2", "f0", "m1", "m0"];
    for asc in [false, true] {
        let mut order = newest_first.to_vec();
        if asc {
            order.reverse();
        }
        for limit in 1..=newest_first.len() {
            let got = walk(&reader, asc, limit)?;
            let expected: Vec<Vec<String>> = order
                .chunks(limit)
                .map(|c| {
                    let mut ids: Vec<String> = c.iter().map(|s| (*s).to_owned()).collect();
                    ids.sort();
                    ids
                })
                .collect();
            assert_eq!(got, expected, "asc={asc} limit={limit}");
        }
    }
    Ok(())
}
