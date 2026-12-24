use super::{PROGRESS_EVERY, Stream, Translator};
use crate::local::{Local, Opts, view};
use crate::{Config, Kernel, Signal, kind};
use plasma_store::{Event, NewEvent, Store};
use serde_json::{Value, json};
use std::sync::Arc;

fn chunk(call: &str, delta: &str) -> Signal {
    Signal::Live {
        after: 0,
        session_id: "s".into(),
        kind: kind::PART_DELTA,
        data: json!({ "message_id": "m", "part_id": format!("tool:{call}"), "delta": delta }),
    }
}

#[test]
fn tool_progress_is_coalesced_and_the_tail_is_flushed() -> Result<(), &'static str> {
    let mut tr = Translator::default();
    let text = "x".repeat(8 * 1024);
    let mut sent = 0;
    let mut frames = 0;
    for _ in 0..1024 {
        for o in tr.signal(&chunk("c1", &text)) {
            assert_eq!(o.event_type, "session.tool.progress");
            sent += o.data.to_string().len();
            frames += 1;
        }
    }
    assert!(frames >= 1);
    assert!(
        sent < 1024 * 1024,
        "{sent} bytes of progress for 8 MiB of output"
    );
    let due = tr.next_flush().ok_or("the last chunks are not held")?;
    assert!(tr.flush(due - PROGRESS_EVERY / 2).is_empty());
    let tail = tr.flush(due);
    assert_eq!(tail.len(), 1);
    assert_eq!(tail[0].data["id"], "c1");
    assert_eq!(tail[0].data["assistantMessageID"], "m");
    assert_eq!(
        tail[0].data["metadata"]["output"],
        json!("x".repeat(64 * 1024))
    );
    assert!(tr.next_flush().is_none());
    assert!(tr.flush(due + PROGRESS_EVERY * 2).is_empty());
    Ok(())
}

#[test]
fn failed_step_and_execution_keep_sanitized_cause_and_retryability() {
    for (status, retryable) in [(400, false), (429, true)] {
        let cause = json!({"type":"provider","message":format!("provider returned HTTP {status}"),"retryable":retryable,"status":status});
        let mut translator = Translator::default();
        for (kind, expected) in [
            (kind::STEP_FAILED, "session.step.failed"),
            (kind::TURN_FINISHED, "session.execution.failed"),
        ] {
            let event = Event {
                stream_seq: 1,
                id: format!("event-{kind}"),
                aggregate_id: "session".into(),
                aggregate_seq: 1,
                kind: kind.into(),
                version: 1,
                created: 1,
                data: json!({"reason":"failed","error":format!("provider returned HTTP {status}"),"cause":cause,"message_id":"message"}),
            };
            let frames = translator.durable(&event);
            assert_eq!(
                frames
                    .iter()
                    .filter(|frame| frame.event_type == expected)
                    .count(),
                1
            );
            assert_eq!(frames[0].event_type, expected);
            assert_eq!(frames[0].data["cause"], cause);
            if kind == kind::TURN_FINISHED {
                assert_eq!(frames[0].data["recoverable"], retryable);
            }
            let error = &frames[0].data["error"];
            let message = if kind == kind::STEP_FAILED {
                &error["message"]
            } else {
                error
            };
            assert_eq!(message, &json!(format!("provider returned HTTP {status}")));
        }
    }
}

#[test]
fn step_frames_carry_their_log_position_and_only_reported_usage() {
    let mut translator = Translator::default();
    for (seq, kind, usage, tokens) in [
        (6, kind::STEP_FINISHED, json!(null), json!(null)),
        (
            7,
            kind::STEP_FAILED,
            json!({"input":0,"output":0}),
            json!({"input":0.0,"output":0.0,"reasoning":0.0,"cache":{"read":0.0,"write":0.0}}),
        ),
    ] {
        let frames = translator.durable(&Event {
            stream_seq: seq,
            id: format!("event-{seq}"),
            aggregate_id: "child".into(),
            aggregate_seq: seq,
            kind: kind.into(),
            version: 1,
            created: 1,
            data: json!({"message_id":"message","aborted":true,"usage":usage}),
        });
        let Some(durable) = &frames[0].durable else {
            unreachable!("missing durable cursor")
        };
        assert_eq!(durable.aggregate_id, "child");
        assert_eq!(durable.seq, seq as u64);
        assert_eq!(frames[0].data["tokens"], tokens);
    }
}

#[test]
fn retry_frames_separate_billed_tokens_even_when_the_last_attempt_has_no_usage() {
    for kind in [kind::STEP_FINISHED, kind::STEP_FAILED] {
        for current in [json!({"input":20,"output":7}), json!(null)] {
            let frames = Translator::default().durable(&Event {
                stream_seq: 1,
                id: "event".into(),
                aggregate_id: "session".into(),
                aggregate_seq: 1,
                kind: kind.into(),
                version: 1,
                created: 1,
                data: json!({"message_id":"message","usage":{"input":30,"output":12},"context_usage":current}),
            });
            let data = &frames[0].data;
            assert_eq!(data["billedTokens"]["output"], 12.0);
            assert_eq!(
                data["tokens"].get("input").and_then(|v| v.as_f64()),
                current["input"].as_f64()
            );
        }
    }
}

#[tokio::test]
async fn a_stream_backlog_does_not_stall_other_requests()
-> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path().join("data");
    let ev = |id: String, kind: &str, data: Value| NewEvent {
        id,
        aggregate_id: "s".into(),
        kind: kind.into(),
        version: 1,
        data,
    };
    let pad: Vec<Value> = (0..500_000).map(|i| json!({"k": i})).collect();
    let mut evs = vec![
        ev(
            "created".into(),
            kind::SESSION_CREATED,
            json!({"title": "s", "directory": "/tmp"}),
        ),
        ev(
            "heavy".into(),
            kind::MESSAGE_CREATED,
            json!({"id": "mh", "role": "assistant", "pad": pad}),
        ),
    ];
    evs.extend((0..40).map(|i| {
        ev(
            format!("q{i}"),
            kind::PROMPT_QUEUED,
            json!({"request_id": format!("r{i}"), "text": "t", "steer": true}),
        )
    }));
    Store::open(&data)?.append(evs)?;
    let kernel = Kernel::open(&data, Config::new(Vec::new(), tmp.path().join("creds")))?;
    let local = Local::new(
        kernel.clone(),
        Opts {
            dir: tmp.path().to_string_lossy().into_owned(),
            model: None,
            config: None,
        },
    );
    let client = local.client();
    client.session("s").await?;
    let app = Arc::clone(&local.0);
    let (tx, mut rx) = tokio::sync::mpsc::channel(256);
    let backlog = tokio::spawn(async move { Stream::default().catch_up(&app, &tx).await });
    let mut served = 0;
    while !backlog.is_finished() {
        client.session("s").await?;
        served += 1;
    }
    assert!(served > 20, "{served} requests served during the backlog");
    assert!(backlog.await?);
    let mut receipts = Vec::new();
    while let Some(event) = rx.recv().await {
        if event.event_type == "session.input.updated" {
            receipts.push(event.data["requestID"].clone());
        }
    }
    assert!(receipts.contains(&json!("r39")), "{receipts:?}");
    kernel.shutdown().await;
    Ok(())
}

#[test]
fn legacy_reasoning_replay_skips_redacted_part() -> plasma_store::Result<()> {
    use plasma_store::{NewEvent, Store, Tail};
    use std::io::{Error, ErrorKind};

    let invalid = |message| Error::new(ErrorKind::InvalidData, message);
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let event = |id: &str, kind: &str, data| NewEvent {
        id: id.into(),
        aggregate_id: "s".into(),
        kind: kind.into(),
        version: 1,
        data,
    };
    let part = |event_id: &str, part_id: &str, data| {
        event(
            event_id,
            kind::MESSAGE_PART_UPDATED,
            json!({"message_id": "m", "id": part_id, "kind": "reasoning", "data": data}),
        )
    };
    let stored = store.append(vec![
        event(
            "create-session",
            kind::SESSION_CREATED,
            json!({"directory": dir.path(), "title": "Legacy reasoning"}),
        ),
        part(
            "reasoning",
            "reasoning",
            json!({"text": "first", "signature": "private-first-sig"}),
        ),
        event(
            "create-message",
            kind::MESSAGE_CREATED,
            json!({"id": "m", "role": "assistant"}),
        ),
        part(
            "reasoning-1",
            "reasoning-1",
            json!({"text": "", "redacted": "private-redacted-blob"}),
        ),
        part(
            "reasoning-2",
            "reasoning-2",
            json!({"text": "second", "signature": "private-second-sig"}),
        ),
        part(
            "reasoning-update",
            "reasoning",
            json!({"text": "first updated", "signature": "private-update-sig"}),
        ),
    ])?;

    let reader = store.reader()?;
    let Tail::Events(parts) = reader.events_after(stored[0].stream_seq, 6)? else {
        return Err(invalid("expected legacy reasoning events in the backlog").into());
    };
    let [first, created, redacted, second, updated] = parts.as_slice() else {
        return Err(invalid("expected message creation and four legacy reasoning events").into());
    };
    assert_eq!(created.kind, kind::MESSAGE_CREATED);
    assert!(first.stream_seq < created.stream_seq);
    for event in [first, updated, redacted, second] {
        assert!(event.data.pointer("/data/ordinal").is_none());
    }

    assert!(
        Translator::default()
            .with_input(&reader, redacted)?
            .is_empty()
    );
    let Tail::Events(resumed) = reader.events_after(redacted.stream_seq, 1)? else {
        return Err(invalid("expected a backlog after the redacted part").into());
    };
    assert_eq!(resumed.as_slice(), std::slice::from_ref(second));

    let assert_end = |event: &Event, ordinal: i64, text: &str| -> plasma_store::Result<()> {
        let frames = Translator::default().with_input(&reader, event)?;
        assert_eq!(frames.len(), 1);
        let frame = &frames[0];
        assert_eq!(frame.event_type, "session.reasoning.ended");
        assert_eq!(frame.data["ordinal"], ordinal);
        assert_eq!(frame.data["text"], text);
        let raw = frame.data.to_string();
        for private in [
            "\"signature\"",
            "\"redacted\"",
            "private-first-sig",
            "private-update-sig",
            "private-second-sig",
            "private-second-update-sig",
            "private-redacted-blob",
            "private-later-redacted-blob",
        ] {
            assert!(!raw.contains(private), "private reasoning data in {raw}");
        }
        Ok(())
    };
    for (event, ordinal, text) in [
        (&resumed[0], 1, "second"),
        (updated, 0, "first updated"),
        (first, 0, "first"),
    ] {
        assert_end(event, ordinal, text)?;
    }

    let replay_second = || -> plasma_store::Result<()> {
        let Tail::Events(page) = reader.events_after(redacted.stream_seq, 1)? else {
            return Err(invalid("expected a backlog at the original resume cursor").into());
        };
        assert_eq!(page.as_slice(), std::slice::from_ref(second));
        assert_end(&page[0], 1, "second")
    };

    let hidden = store.append(vec![part(
        "reasoning-hidden-update",
        "reasoning",
        json!({"text": "", "redacted": "private-later-redacted-blob"}),
    )])?;
    assert!(hidden[0].stream_seq > second.stream_seq);
    let projection = reader.messages("s")?;
    let current_first = projection
        .val
        .iter()
        .find(|msg| msg.id == "m")
        .and_then(|msg| msg.parts.iter().find(|part| part.id == "reasoning"))
        .ok_or_else(|| invalid("expected the first part in the current message projection"))?;
    assert_eq!(current_first.data, hidden[0].data["data"]);
    let mut history = projection.val;
    view::hydrate_reasoning_ordinals(&reader, &mut history, projection.at)?;
    let wire = view::messages(&history, &[]);
    assert_eq!(
        wire[0]["content"],
        json!([
            {"type": "reasoning", "text": "", "ordinal": 0, "hidden": true},
            {"type": "reasoning", "text": "second", "ordinal": 1}
        ])
    );
    assert_end(&hidden[0], 0, "")?;
    replay_second()?;

    let second_update = store.append(vec![part(
        "reasoning-second-update",
        "reasoning-2",
        json!({"text": "second updated", "signature": "private-second-update-sig"}),
    )])?;
    let replay_second_update = || -> plasma_store::Result<()> {
        let Tail::Events(page) = reader.events_after(hidden[0].stream_seq, 1)? else {
            return Err(invalid("expected a backlog after hiding the first reasoning part").into());
        };
        assert_eq!(page, second_update);
        assert!(page[0].data.pointer("/data/ordinal").is_none());
        assert_end(&page[0], 1, "second updated")
    };
    replay_second_update()?;

    let third = store.append(vec![part(
        "reasoning-third",
        "reasoning-3",
        json!({"text": "third"}),
    )])?;
    assert_end(&third[0], 2, "third")?;

    let controls = store.append(vec![
        part(
            "numbered-hidden",
            "numbered-hidden",
            json!({"text": "", "ordinal": 0, "redacted": "private-numbered"}),
        ),
        part(
            "reasoning-1-revealed",
            "reasoning-1",
            json!({"text": "revealed"}),
        ),
    ])?;
    assert_end(&controls[1], 3, "revealed")?;
    for hidden in [&controls[0], redacted] {
        assert!(
            Translator::default()
                .with_input(&reader, hidden)?
                .is_empty()
        );
    }

    store.append(vec![event(
        "delete-session",
        kind::SESSION_DELETED,
        json!({}),
    )])?;
    assert!(reader.session("s")?.val.is_none());
    assert!(reader.messages("s")?.val.is_empty());
    replay_second()?;
    replay_second_update()?;
    assert_end(&third[0], 2, "third")?;
    assert_end(&hidden[0], 0, "")?;
    Ok(())
}

#[test]
fn a_failed_tool_event_carries_its_typed_facts_like_a_successful_one() {
    let mut translator = Translator::default();
    let event = Event {
        stream_seq: 1,
        id: "event-tool".into(),
        aggregate_id: "session".into(),
        aggregate_seq: 1,
        kind: kind::MESSAGE_PART_UPDATED.into(),
        version: 1,
        created: 1,
        data: json!({
            "message_id": "message",
            "id": "tool:call",
            "kind": "tool",
            "data": {
                "call_id": "call",
                "name": "shell",
                "input": {"command": "sleep 5"},
                "status": "error",
                "output": "timed out after 300ms",
                "metadata": {"timed_out": true},
                "exit": null
            }
        }),
    };
    let frames = translator.durable(&event);
    let failed = frames
        .iter()
        .find(|frame| frame.event_type == "session.tool.failed")
        .map(|frame| &frame.data);
    assert_eq!(
        failed.map(|data| &data["metadata"]["timed_out"]),
        Some(&json!(true))
    );
}

#[test]
fn history_marks_a_reasoning_part_that_was_visible_and_is_now_hidden() -> plasma_store::Result<()> {
    use plasma_store::{NewEvent, Store};

    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path())?;
    let event = |id: &str, kind: &str, data| NewEvent {
        id: id.into(),
        aggregate_id: "s".into(),
        kind: kind.into(),
        version: 1,
        data,
    };
    let part = |n: u32, id: &str, data| {
        event(
            &format!("part-{n}"),
            kind::MESSAGE_PART_UPDATED,
            json!({"message_id": "m", "id": id, "kind": "reasoning", "data": data}),
        )
    };
    store.append(vec![
        event(
            "create-session",
            kind::SESSION_CREATED,
            json!({"directory": dir.path(), "title": "Hidden reasoning"}),
        ),
        event(
            "create-message",
            kind::MESSAGE_CREATED,
            json!({"id": "m", "role": "assistant"}),
        ),
        part(
            0,
            "r0",
            json!({"text": "first", "signature": "private-sig"}),
        ),
        part(1, "r1", json!({"text": "", "redacted": "private-blob"})),
        part(2, "r2", json!({"text": "second"})),
        part(3, "r3", json!({"text": "third"})),
        part(4, "r0", json!({"text": "", "redacted": "private-hidden"})),
        part(5, "r3", json!({"text": ""})),
    ])?;

    let reader = store.reader()?;
    let projection = reader.messages("s")?;
    let mut history = projection.val;
    view::hydrate_reasoning_ordinals(&reader, &mut history, projection.at)?;
    let wire = view::messages(&history, &[]);
    assert_eq!(
        wire[0]["content"],
        json!([
            {"type": "reasoning", "text": "", "ordinal": 0, "hidden": true},
            {"type": "reasoning", "text": "second", "ordinal": 1},
            {"type": "reasoning", "text": "", "ordinal": 2, "hidden": true},
        ])
    );
    let raw = serde_json::to_string(&wire)?;
    assert!(!raw.contains("private"), "private reasoning data in {raw}");
    Ok(())
}

#[test]
fn live_tool_input_delta_emits_step_streamed_and_tool_input_started_once() {
    let mut translator = Translator::default();
    let start = Signal::Live {
        after: 0,
        session_id: "s".into(),
        kind: kind::PART_DELTA,
        data: json!({
            "message_id": "m",
            "part_id": "tool_input:c1",
            "id": "c1",
            "name": "read",
            "delta": ""
        }),
    };
    let frames = translator.signal(&start);
    let types: Vec<&str> = frames.iter().map(|f| f.event_type.as_str()).collect();
    assert_eq!(
        types,
        vec!["session.step.streamed", "session.tool.input.started"]
    );
    assert_eq!(frames[1].data["id"], "c1");
    assert_eq!(frames[1].data["name"], "read");
    assert_eq!(frames[1].data["assistantMessageID"], "m");

    let args = Signal::Live {
        after: 0,
        session_id: "s".into(),
        kind: kind::PART_DELTA,
        data: json!({
            "message_id": "m",
            "part_id": "tool_input:c1",
            "id": "c1",
            "delta": "{\"path\":"
        }),
    };
    assert!(translator.signal(&args).is_empty());
    assert!(translator.signal(&start).is_empty());

    translator.durable(&Event {
        stream_seq: 1,
        id: "retry".into(),
        aggregate_id: "s".into(),
        aggregate_seq: 1,
        kind: kind::STEP_RETRYING.into(),
        version: 1,
        created: 1,
        data: json!({
            "model_call_id": "m",
            "attempt": 1,
            "of": 3,
            "error": "rate limit",
            "next_at": 100,
            "wait_ms": 100
        }),
    });
    let after_retry = translator.signal(&start);
    assert_eq!(after_retry.len(), 2);
}

#[test]
fn durable_error_tool_without_prior_start_emits_input_started_and_tool_failed() {
    let mut translator = Translator::default();
    let error_part = |id: &str, call_id: &str| Event {
        stream_seq: 1,
        id: id.into(),
        aggregate_id: "s".into(),
        aggregate_seq: 1,
        kind: kind::MESSAGE_PART_UPDATED.into(),
        version: 1,
        created: 1,
        data: json!({
            "message_id": "m",
            "id": format!("tool:{call_id}"),
            "kind": "tool",
            "data": {
                "call_id": call_id,
                "name": "read",
                "input": {},
                "status": "error",
                "output": "interrupted",
                "metadata": { "cancelled": true }
            }
        }),
    };

    let standalone = translator.durable(&error_part("e1", "c1"));
    let standalone_types: Vec<&str> = standalone.iter().map(|f| f.event_type.as_str()).collect();
    assert_eq!(
        standalone_types,
        vec!["session.tool.input.started", "session.tool.failed"]
    );
    assert_eq!(standalone[0].data["id"], "c1");
    assert_eq!(standalone[0].data["name"], "read");
    assert_eq!(standalone[1].data["id"], "c1");
    assert_eq!(standalone[1].data["metadata"]["cancelled"], true);

    let live_start = Signal::Live {
        after: 0,
        session_id: "s".into(),
        kind: kind::PART_DELTA,
        data: json!({
            "message_id": "m",
            "part_id": "tool_input:c2",
            "id": "c2",
            "name": "read",
            "delta": ""
        }),
    };
    let live_frames = translator.signal(&live_start);
    assert_eq!(
        live_frames
            .iter()
            .map(|f| f.event_type.as_str())
            .collect::<Vec<_>>(),
        vec!["session.step.streamed", "session.tool.input.started"]
    );
    let after_live = translator.durable(&error_part("e2", "c2"));
    let after_live_types: Vec<&str> = after_live.iter().map(|f| f.event_type.as_str()).collect();
    assert_eq!(after_live_types, vec!["session.tool.failed"]);
}

#[test]
fn a_billed_failed_summary_marks_the_compaction_failed_and_refreshes_usage() {
    let event = Event {
        stream_seq: 42,
        id: "summary".into(),
        aggregate_id: "ses_1".into(),
        aggregate_seq: 10,
        kind: kind::STEP_FAILED.into(),
        version: 1,
        created: 1000,
        data: json!({ "message_id": "msg_c1", "compaction": true, "cost": 0.01, "usage": {"input": 10, "output": 3} }),
    };
    let frames = Translator::default().durable(&event);
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].event_type, "session.compaction.updated");
    assert_eq!(frames[0].data["message"]["id"], "msg_c1");
    assert_eq!(frames[0].data["message"]["status"], "failed");
    assert_eq!(frames[1].event_type, "session.usage.updated");
    assert_eq!(frames[1].data["sessionID"], "ses_1");
}

#[test]
fn session_compacted_emits_the_finished_compaction_and_model_updated() {
    let mut translator = Translator::default();
    let event = Event {
        stream_seq: 42,
        id: "evt_compact".into(),
        aggregate_id: "ses_1".into(),
        aggregate_seq: 10,
        kind: kind::SESSION_COMPACTED.into(),
        version: 1,
        created: 1000,
        data: json!({ "id": "msg_c1", "summary": "summary text", "reason": "manual" }),
    };
    let frames = translator.durable(&event);
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].event_type, "session.compaction.updated");
    assert_eq!(frames[0].data["sessionID"], "ses_1");
    assert_eq!(frames[0].data["message"]["id"], "msg_c1");
    assert_eq!(frames[0].data["message"]["status"], "completed");
    assert_eq!(frames[0].data["message"]["summary"], "summary text");
    assert_eq!(frames[1].event_type, "session.model.updated");
    assert_eq!(frames[1].data["sessionID"], "ses_1");
}
