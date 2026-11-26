#![allow(clippy::unwrap_used)]

use plasma_kernel::{Config, Kernel};
use plasma_protocol::{
    AssistantPart, MessageListQuery, MessagePage, Order, SessionMessage, ToolContent, ToolState,
};
use plasma_server::{Local, Opts};
use plasma_store::{NewEvent, Store, kind};
use serde_json::{Value, json};

#[allow(dead_code)]
#[path = "../src/view.rs"]
mod view;

type Test = Result<(), Box<dyn std::error::Error>>;

fn local(kernel: &Kernel, dir: &std::path::Path) -> Local {
    Local::new(
        kernel.clone(),
        Opts {
            dir: dir.to_string_lossy().into_owned(),
            version: "test".into(),
            model: None,
            config: None,
            oauth: Default::default(),
        },
    )
}

fn msg_id(m: &SessionMessage) -> &str {
    match m {
        SessionMessage::User(u) => &u.id,
        SessionMessage::Assistant(a) => &a.id,
        SessionMessage::System(s) => &s.id,
        SessionMessage::Synthetic(s) => &s.id,
        SessionMessage::Skill(s) => &s.id,
        SessionMessage::Shell(s) => &s.id,
        SessionMessage::ModelSwitched(s) => &s.id,
        SessionMessage::LocationSwitched(s) => &s.id,
        SessionMessage::Compaction(s) => &s.id,
        SessionMessage::Idle(s) => &s.id,
    }
}

async fn page(
    local: &Local,
    sid: &str,
    order: &str,
    limit: Option<usize>,
    cursor: Option<&str>,
) -> plasma_protocol::Result<MessagePage> {
    local
        .client()
        .messages(
            sid,
            &MessageListQuery {
                limit: limit.map(|n| n as u32),
                order: Some(if order == "asc" {
                    Order::Asc
                } else {
                    Order::Desc
                }),
                cursor: cursor.map(str::to_owned),
            },
        )
        .await
}

#[tokio::test]
async fn local_pages_match_the_full_transcript_without_providers() -> Test {
    let dir = tempfile::tempdir()?;
    let data = dir.path().join("data");
    let mut store = Store::open(&data)?;
    let event = |id: String, kind: &str, data: Value| NewEvent {
        id,
        aggregate_id: "s".into(),
        kind: kind.into(),
        version: 1,
        data,
    };
    let mut events = vec![event(
        "session".into(),
        kind::SESSION_CREATED,
        json!({"title":"pagination", "directory":dir.path()}),
    )];
    for i in 0..240 {
        let role = if i % 2 == 0 { "user" } else { "assistant" };
        events.push(event(
            format!("created{i}"),
            kind::MESSAGE_CREATED,
            json!({"id":format!("m{i}"),"role":role,"request_id":format!("r{i}")}),
        ));
        events.push(event(format!("part{i}"), kind::MESSAGE_PART_UPDATED,
            json!({"message_id":format!("m{i}"),"id":format!("p{i}"),"kind":"text","data":{"text":"界".repeat(1000)}})));
        for failed in [false, true] {
            if failed && i % 3 != 0 {
                continue;
            }
            events.push(event(format!("step{i}{failed}"), if failed {"step.failed"} else {"step.finished"},
                json!({"message_id":format!("m{i}"),"usage":{"input":i,"output":3},"cost":0.25,"error":{"message":"stopped"}})));
        }
    }
    for (i, outcome) in ["allow", "deny", "rewrite", "context", "ignored"]
        .iter()
        .enumerate()
    {
        events.push(event(
            format!("hook{i}"),
            "hook.decision",
            json!({"source":"aclp","point":"prompt","outcome":{"type":outcome,"text":"hook text"}}),
        ));
        events.push(event(
            format!("non-aclp{i}"),
            "hook.decision",
            json!({"source":"other","outcome":{"type":outcome}}),
        ));
    }
    for i in 0..3 {
        events.push(event(
            format!("failure{i}"),
            "step.failed",
            json!({"turn_id":"t","step":1,"message_id":null,"error":format!("failed {i}")}),
        ));
    }
    // Seed a separate session so the ordinary transcript remains a control.
    let collision_events = [
        (
            "collision-session",
            kind::SESSION_CREATED,
            json!({"title": "collision", "directory": dir.path()}),
        ),
        (
            "collision-oldest",
            kind::MESSAGE_CREATED,
            json!({"id": "older", "role": "user", "request_id": "older-request"}),
        ),
        (
            "collision-user",
            kind::MESSAGE_CREATED,
            json!({"id": "user-row", "role": "user", "request_id": "shared"}),
        ),
        (
            "collision-assistant",
            kind::MESSAGE_CREATED,
            json!({"id": "shared", "role": "assistant"}),
        ),
        (
            "collision-newest",
            kind::MESSAGE_CREATED,
            json!({"id": "newer", "role": "assistant"}),
        ),
        (
            "reasoning-first",
            kind::MESSAGE_PART_UPDATED,
            json!({"message_id":"newer","id":"a","kind":"reasoning","data":{"text":"first"}}),
        ),
        (
            "reasoning-second",
            kind::MESSAGE_PART_UPDATED,
            json!({"message_id":"newer","id":"b","kind":"reasoning","data":{"text":"second","signature":"private"}}),
        ),
        (
            "reasoning-hidden",
            kind::MESSAGE_PART_UPDATED,
            json!({"message_id":"newer","id":"a","kind":"reasoning","data":{"redacted":"opaque"}}),
        ),
    ];
    events.extend(collision_events.map(|(id, kind, data)| {
        let mut event = event(id.into(), kind, data);
        event.aggregate_id = "collision".into();
        event
    }));
    store.append(events)?;
    let reader = store.reader()?;
    let expected = view::messages(&reader.messages("s")?.val, &reader.aggregate("s")?);
    assert_eq!(expected.len(), 247);
    let hooks: Vec<_> = expected
        .iter()
        .filter_map(|m| m["id"].as_str()?.strip_prefix("msg_aclp_"))
        .collect();
    assert_eq!(hooks, ["hook3", "hook2", "hook1", "hook0"]);
    assert!(
        expected
            .iter()
            .any(|m| m["tokens"]["input"].as_f64().unwrap_or(0.0) > 0.0)
    );
    drop(reader);
    drop(store);
    let kernel = Kernel::open(&data, Config::new(Vec::new(), dir.path().join("creds")))?;
    let local = local(&kernel, dir.path());
    for asc in [false, true] {
        let mut expected = expected.clone();
        if asc {
            expected.reverse();
        }
        for limit in [1, 37, 100] {
            let mut cursor: Option<String> = None;
            let mut start = 0;
            loop {
                let order = if asc { "asc" } else { "desc" };
                let page = page(&local, "s", order, Some(limit), cursor.as_deref()).await?;
                let end = (start + limit).min(expected.len());
                let ids: Vec<&str> = page.data.iter().map(msg_id).collect();
                let want_ids: Vec<&str> = expected[start..end]
                    .iter()
                    .map(|m| m["id"].as_str().unwrap())
                    .collect();
                assert_eq!(ids, want_ids);
                cursor = page.cursor.next;
                if end == expected.len() {
                    assert!(cursor.is_none());
                    break;
                }
                assert_eq!(cursor.as_deref(), expected[end - 1]["id"].as_str());
                start = end;
            }
        }
        let last = expected.last().unwrap()["id"].as_str().unwrap();
        let order = if asc { "asc" } else { "desc" };
        let page = page(&local, "s", order, None, Some(last)).await?;
        assert!(page.data.is_empty());
        assert!(page.cursor.next.is_none());
    }
    for cursor in ["unknown", "m0", "msg_aclp_hook4", "msg_aclp_non-aclp0"] {
        assert!(matches!(
            page(&local, "s", "desc", None, Some(cursor)).await,
            Err(plasma_protocol::Error::Rejected { status: 400, .. })
        ));
    }

    for order in ["asc", "desc"] {
        let mut expected = [
            ("user", "older-request"),
            ("user", "shared"),
            ("assistant", "shared"),
            ("assistant", "newer"),
        ];
        if order == "desc" {
            expected.reverse();
        }
        let mut cursor: Option<String> = None;
        for (i, (kind, id)) in expected.into_iter().enumerate() {
            let page = page(&local, "collision", order, Some(1), cursor.as_deref()).await?;
            assert_eq!(page.data.len(), 1, "{order} page {i}");
            let msg_kind = match &page.data[0] {
                SessionMessage::User(_) => "user",
                SessionMessage::Assistant(_) => "assistant",
                _ => "other",
            };
            assert_eq!(msg_kind, kind, "{order} page {i}");
            assert_eq!(msg_id(&page.data[0]), id, "{order} page {i}");
            if id == "newer" {
                let SessionMessage::Assistant(a) = &page.data[0] else {
                    return Err("expected assistant message".into());
                };
                assert_eq!(a.content.len(), 2);
                assert!(matches!(
                    &a.content[0],
                    AssistantPart::Reasoning { text, ordinal: Some(0), hidden: Some(true), .. } if text.is_empty()
                ));
                assert!(matches!(
                    &a.content[1],
                    AssistantPart::Reasoning { text, ordinal: Some(1), hidden: None | Some(false), .. } if text == "second"
                ));
            }
            if i + 1 == expected.len() {
                assert!(page.cursor.next.is_none(), "{order} must end on page {i}");
            } else {
                cursor = page.cursor.next;
                assert!(cursor.is_some(), "{order} missing next cursor on page {i}");
            }
        }
    }
    drop(local);
    kernel.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn restart_terminalizes_unfinished_tools_before_ending_the_turn() -> Test {
    let dir = tempfile::tempdir()?;
    let data = dir.path().join("data");
    let mut store = Store::open(&data)?;
    let event = |id: &str, kind: &str, data: Value| NewEvent {
        id: id.into(),
        aggregate_id: "s".into(),
        kind: kind.into(),
        version: 1,
        data,
    };
    let mut events = vec![
        event(
            "parent",
            kind::SESSION_CREATED,
            json!({"title": "parent", "directory": dir.path()}),
        ),
        event(
            "session",
            kind::SESSION_CREATED,
            json!({"title": "child", "parent_id": "parent", "directory": dir.path()}),
        ),
        event(
            "turn",
            plasma_kernel::kind::TURN_STARTED,
            json!({"turn_id": "t"}),
        ),
        event(
            "running",
            kind::SESSION_UPDATED,
            json!({"status": "running", "claim": {"turn_id": "t"}}),
        ),
        event(
            "step",
            plasma_kernel::kind::STEP_STARTED,
            json!({"turn_id": "t", "step": 1, "message_id": "m"}),
        ),
        event(
            "message",
            kind::MESSAGE_CREATED,
            json!({"id": "m", "role": "assistant", "turn_id": "t", "step": 1}),
        ),
    ];
    events[0].aggregate_id = "parent".into();
    let tool_data = |id: &str, status: &str, output: Option<&str>| {
        let mut data =
            json!({"call_id": id, "name": "read", "input": {"path": id}, "status": status});
        if let Some(output) = output {
            data["output"] = json!(output);
        }
        data
    };
    for (id, status, output) in [
        ("done", "completed", Some("saved result")),
        ("failed", "error", Some("original error")),
        ("waiting", "pending", None),
        ("active", "running", None),
    ] {
        events.push(event(
            id,
            kind::MESSAGE_PART_UPDATED,
            json!({
                "message_id": "m", "id": id, "kind": "tool", "data": tool_data(id, status, output),
            }),
        ));
    }
    store.append(events)?;
    let reader = store.reader()?;
    let before = reader.aggregate("s")?.len();
    drop(store);

    let cfg = || Config::new(Vec::new(), dir.path().join("creds"));
    let kernel = Kernel::open(&data, cfg())?;
    let local = local(&kernel, dir.path());
    let page = page(&local, "s", "desc", None, None).await?;
    drop(local);
    kernel.shutdown().await;
    drop(kernel);

    let SessionMessage::Assistant(a) = &page.data[0] else {
        return Err("expected assistant message".into());
    };
    assert_eq!(a.content.len(), 4);
    for (part, (want_id, want_status, want_output)) in a.content.iter().zip([
        ("done", "completed", "saved result"),
        ("failed", "error", "original error"),
        ("waiting", "error", "interrupted by restart"),
        ("active", "error", "interrupted by restart"),
    ]) {
        let AssistantPart::Tool {
            id, name, state, ..
        } = part
        else {
            return Err("expected tool part".into());
        };
        assert_eq!(id, want_id);
        assert_eq!(name, "read");
        match state {
            ToolState::Completed { input, content, .. } => {
                assert_eq!(want_status, "completed");
                assert_eq!(input, &json!({"path": want_id}));
                assert!(matches!(&content[0], ToolContent::Text { text } if text == want_output));
            }
            ToolState::Error { input, error, .. } => {
                assert_eq!(want_status, "error");
                assert_eq!(input, &json!({"path": want_id}));
                assert_eq!(error.message, want_output);
            }
            other => return Err(format!("unexpected tool state: {other:?}").into()),
        }
    }

    let recovered = reader.aggregate("s")?;
    let appended = &recovered[before..];
    assert_eq!(
        appended.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(),
        [
            kind::MESSAGE_PART_UPDATED,
            kind::MESSAGE_PART_UPDATED,
            plasma_kernel::kind::STEP_FAILED,
            plasma_kernel::kind::TURN_FINISHED,
            kind::SESSION_UPDATED,
        ]
    );
    for (e, id) in appended.iter().zip(["waiting", "active"]) {
        assert_eq!(
            e.data,
            json!({"message_id": "m", "id": id, "kind": "tool",
            "data": tool_data(id, "error", Some("interrupted by restart"))})
        );
    }
    assert_eq!(appended[2].data["by"], "restart");
    assert_eq!(appended[3].data["reason"], "interrupted");
    assert_eq!(appended[4].data["status"], "idle");

    let kernel = Kernel::open(&data, cfg())?;
    let reopened = reader.aggregate("s")?;
    assert_eq!(reopened.len(), recovered.len());
    kernel.shutdown().await;
    Ok(())
}
