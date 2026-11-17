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
    store.append(events)?;
    let reader = store.reader()?;
    let expected = view::messages(&reader.messages("s")?.val, &reader.aggregate("s")?);
    assert_eq!(expected.len(), 244);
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
            cells: dir.path().join("cells"),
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
    stop.cancel();
    server.await??;
    Ok(())
}
