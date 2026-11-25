#![allow(clippy::unwrap_used)]

use plasma_kernel::{Config, Kernel};
use plasma_store::{NewEvent, Store, kind};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

#[allow(dead_code)]
#[path = "../src/view.rs"]
mod view;

type Test = Result<(), Box<dyn std::error::Error>>;

#[tokio::test]
async fn http_pages_match_the_full_transcript_without_providers() -> Test {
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
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/api/session/s/message", listener.local_addr()?);
    let collision_url = reqwest::Url::parse(&format!(
        "http://{}/api/session/collision/message",
        listener.local_addr()?
    ))?;
    let stop = CancellationToken::new();
    let (clients, _) = tokio::sync::watch::channel(0);
    let server = tokio::spawn(plasma_server::serve(
        kernel,
        listener,
        plasma_server::Opts {
            dir: dir.path().to_string_lossy().into_owned(),
            password: "pw".into(),
            version: "test".into(),
            model: None,
            config: None,
            providers: dir.path().join("cells"),
            oauth: plasma_provider::OAuth::default(),
            clients,
        },
        stop.clone(),
    ));
    let client = reqwest::Client::new();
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
                let mut page_url = format!("{url}?order={order}&limit={limit}");
                if let Some(cursor) = &cursor {
                    page_url.push_str(&format!("&cursor={cursor}"));
                }
                let response = client
                    .get(page_url)
                    .basic_auth("plasma", Some("pw"))
                    .send()
                    .await?;
                assert_eq!(response.status(), 200);
                let page: Value = serde_json::from_slice(&response.bytes().await?)?;
                let end = (start + limit).min(expected.len());
                assert_eq!(page["data"], json!(&expected[start..end]));
                cursor = page["cursor"]["next"].as_str().map(str::to_owned);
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
        let response = client
            .get(format!("{url}?order={order}&cursor={last}"))
            .basic_auth("plasma", Some("pw"))
            .send()
            .await?;
        let page: Value = serde_json::from_slice(&response.bytes().await?)?;
        assert_eq!(page, json!({"data":[],"cursor":{"next":null}}));
    }
    for cursor in ["unknown", "m0", "msg_aclp_hook4", "msg_aclp_non-aclp0"] {
        let response = client
            .get(format!("{url}?cursor={cursor}"))
            .basic_auth("plasma", Some("pw"))
            .send()
            .await?;
        assert_eq!(response.status(), 400);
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
            let mut page_url = collision_url.clone();
            page_url
                .query_pairs_mut()
                .append_pair("order", order)
                .append_pair("limit", "1");
            if let Some(cursor) = cursor.as_deref() {
                page_url.query_pairs_mut().append_pair("cursor", cursor);
            }
            let response = client
                .get(page_url)
                .basic_auth("plasma", Some("pw"))
                .send()
                .await?;
            assert_eq!(response.status(), 200, "{order} page {i}");
            let page: Value = serde_json::from_slice(&response.bytes().await?)?;
            let data = page["data"].as_array().unwrap();
            assert_eq!(data.len(), 1, "{order} page {i}");
            assert_eq!(data[0]["type"], kind, "{order} page {i}");
            assert_eq!(data[0]["id"], id, "{order} page {i}");
            if id == "newer" {
                assert_eq!(
                    data[0]["content"],
                    json!([
                        {"type":"reasoning","text":"","ordinal":0,"hidden":true},
                        {"type":"reasoning","text":"second","ordinal":1}
                    ])
                );
            }
            let next = page["cursor"].get("next").unwrap();
            if i + 1 == expected.len() {
                assert!(next.is_null(), "{order} must end on page {i}");
            } else {
                cursor = Some(next.as_str().unwrap().to_owned());
            }
        }
    }
    stop.cancel();
    server.await??;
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
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/api/session/s/message", listener.local_addr()?);
    let stop = CancellationToken::new();
    let (clients, _) = tokio::sync::watch::channel(0);
    let server = tokio::spawn(plasma_server::serve(
        kernel.clone(),
        listener,
        plasma_server::Opts {
            dir: dir.path().to_string_lossy().into_owned(),
            password: "pw".into(),
            version: "test".into(),
            model: None,
            config: None,
            providers: dir.path().join("cells"),
            oauth: plasma_provider::OAuth::default(),
            clients,
        },
        stop.clone(),
    ));
    let response = reqwest::Client::new()
        .get(url)
        .basic_auth("plasma", Some("pw"))
        .send()
        .await?
        .error_for_status()?;
    let page: Value = serde_json::from_slice(&response.bytes().await?)?;
    stop.cancel();
    server.await??;
    kernel.shutdown().await;
    drop(kernel);

    let tools = page["data"][0]["content"].as_array().unwrap();
    assert_eq!(tools.len(), 4);
    for (tool, (id, status, output)) in tools.iter().zip([
        ("done", "completed", "saved result"),
        ("failed", "error", "original error"),
        ("waiting", "error", "interrupted by restart"),
        ("active", "error", "interrupted by restart"),
    ]) {
        assert_eq!(tool["type"], "tool");
        assert_eq!(tool["id"], id);
        assert_eq!(tool["name"], "read");
        assert_eq!(tool["state"]["input"], json!({"path": id}));
        assert_eq!(tool["state"]["status"], status);
        let text = if status == "completed" {
            &tool["state"]["content"][0]["text"]
        } else {
            &tool["state"]["error"]["message"]
        };
        assert_eq!(text, output);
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
