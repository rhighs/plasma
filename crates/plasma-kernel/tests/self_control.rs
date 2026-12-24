mod common;

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use plasma_kernel::{Config, Kernel, NewSession, Signal, kind};
use plasma_provider::{Effort, Model, Price, Provider, Wire};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;

type Test = Result<(), Box<dyn std::error::Error>>;

#[derive(Debug, Clone)]
struct RecordedReq {
    route: String,
    body: Value,
}

async fn read_http(socket: &mut TcpStream) -> std::io::Result<RecordedReq> {
    let req = common::read_http(socket).await?;
    let body = req.json()?;
    Ok(RecordedReq {
        route: req.route,
        body,
    })
}

async fn send_sse(
    socket: &mut TcpStream,
    delta: Value,
    finish: &str,
    prompt_tokens: u64,
) -> std::io::Result<()> {
    let body = [
        common::chunk(json!({ "choices": [{ "index": 0, "delta": delta }] })),
        common::chunk(json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": finish }] })),
        common::chunk(json!({ "choices": [], "usage": { "prompt_tokens": prompt_tokens, "completion_tokens": 8 } })),
        "data: [DONE]\n\n".into(),
    ]
    .concat();
    common::write_sse(socket, &body).await
}

fn tool_call(index: usize, id: &str, name: &str, args: &Value) -> Value {
    json!({
        "index": index,
        "id": id,
        "type": "function",
        "function": { "name": name, "arguments": args.to_string() },
    })
}

fn make_provider(name: &str, addr: SocketAddr, models: Vec<Model>) -> Provider {
    Provider {
        models,
        ..common::provider_no_discovery(name, &format!("http://{addr}/{name}/v1"), "")
    }
}

fn model_spec(id: &str, context: u32, efforts: Vec<Effort>) -> Model {
    Model {
        id: id.into(),
        context: Some(context),
        efforts: (!efforts.is_empty()).then_some(efforts),
        wire: Some(Wire::OpenaiChat),
        ..Model::default()
    }
}

async fn wait_turn_finished(rx: &mut tokio::sync::broadcast::Receiver<Signal>, sid: &str) -> Test {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Signal::Durable(e) = rx.recv().await?
                && e.aggregate_id == sid
                && e.kind == kind::TURN_FINISHED
            {
                return Ok::<(), tokio::sync::broadcast::error::RecvError>(());
            }
        }
    })
    .await??;
    Ok(())
}

fn last_msg_content(body: &Value) -> String {
    body["messages"]
        .as_array()
        .and_then(|m| m.last())
        .and_then(|m| m["content"].as_str())
        .unwrap_or_default()
        .to_owned()
}

#[tokio::test]
async fn agent_models_lists_configured_models_and_active_subagents() -> Test {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let sub_seen = Arc::new(Notify::new());
    let release_sub = Arc::new(Notify::new());
    let sub_seen_srv = Arc::clone(&sub_seen);
    let release_sub_srv = Arc::clone(&release_sub);
    let seen = Arc::new(Mutex::new(Vec::<RecordedReq>::new()));
    let seen_srv = Arc::clone(&seen);

    let srv = tokio::spawn(async move {
        let mut root_step = 0usize;
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let Ok(req) = read_http(&mut sock).await else {
                break;
            };
            if let Ok(mut g) = seen_srv.lock() {
                g.push(req.clone());
            }
            let is_root = req.body["tools"]
                .as_array()
                .is_some_and(|ts| ts.iter().any(|t| t["function"]["name"] == "agent"));
            if !is_root {
                let release = Arc::clone(&release_sub_srv);
                sub_seen_srv.notify_one();
                tokio::spawn(async move {
                    let _ = tokio::time::timeout(Duration::from_secs(5), release.notified()).await;
                    let _ =
                        send_sse(&mut sock, json!({ "content": "scout done" }), "stop", 40).await;
                });
                continue;
            }
            root_step += 1;
            match root_step {
                1 => {
                    let call = tool_call(
                        0,
                        "c_spawn",
                        "agent",
                        &json!({
                            "description": "background scout",
                            "prompt": "inspect",
                            "name": "scout",
                            "model": "beta/m-fast",
                            "run_in_background": true,
                        }),
                    );
                    let _ = send_sse(
                        &mut sock,
                        json!({ "tool_calls": [call] }),
                        "tool_calls",
                        100,
                    )
                    .await;
                }
                2 => {
                    let sub_seen = Arc::clone(&sub_seen_srv);
                    tokio::spawn(async move {
                        let _ =
                            tokio::time::timeout(Duration::from_secs(5), sub_seen.notified()).await;
                        let call =
                            tool_call(0, "c_models", "agent", &json!({ "action": "models" }));
                        let _ = send_sse(
                            &mut sock,
                            json!({ "tool_calls": [call] }),
                            "tool_calls",
                            120,
                        )
                        .await;
                    });
                }
                _ => {
                    release_sub_srv.notify_one();
                    let _ =
                        send_sse(&mut sock, json!({ "content": "all listed" }), "stop", 140).await;
                    break;
                }
            }
        }
    });

    let tmp = tempfile::tempdir()?;
    let mut cfg = Config::new(
        vec![
            make_provider(
                "alpha",
                addr,
                vec![model_spec(
                    "m-main",
                    200_000,
                    vec![Effort::LOW, Effort::HIGH],
                )],
            ),
            make_provider(
                "beta",
                addr,
                vec![Model {
                    price: Some(Price {
                        input: 0.5,
                        output: 2.0,
                        ..Price::default()
                    }),
                    ..model_spec("m-fast", 128_000, Vec::new())
                }],
            ),
        ],
        tmp.path().join("cred"),
    );
    cfg.model = Some("alpha/m-main".into());
    cfg.fast_model = Some("beta/m-fast".into());
    let k = Kernel::open(&tmp.path().join("data"), cfg)?;
    let sid = k
        .create(NewSession {
            title: "list models".into(),
            directory: tmp.path().display().to_string(),
            ..NewSession::default()
        })
        .await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "p1", "check models").await?;
    wait_turn_finished(&mut rx, &sid).await?;
    let _ = tokio::time::timeout(Duration::from_secs(5), srv).await;

    let msgs = k.reader().await?.messages(&sid)?.val;
    let models_out = msgs
        .iter()
        .flat_map(|m| &m.parts)
        .find(|p| p.kind == "tool" && p.data["call_id"] == "c_models")
        .and_then(|p| p.data["output"].as_str())
        .ok_or("missing models tool output")?;
    assert!(models_out.contains("current: alpha/m-main"), "{models_out}");
    assert!(
        models_out.contains("alpha/m-main (ctx=200k, efforts=low,high)"),
        "{models_out}"
    );
    assert!(
        models_out.contains("beta/m-fast (ctx=128k, price=0.5/2, fast)"),
        "{models_out}"
    );
    assert!(models_out.contains("fast: beta/m-fast"), "{models_out}");
    assert!(
        models_out.contains("strong: not set (uses current)"),
        "{models_out}"
    );
    assert!(
        models_out.contains("scout") && models_out.contains("model=beta/m-fast"),
        "{models_out}"
    );

    let reqs = seen.lock().map_err(|_| "poisoned")?.clone();
    let root_reqs: Vec<&RecordedReq> = reqs
        .iter()
        .filter(|r| {
            r.body["tools"]
                .as_array()
                .is_some_and(|ts| ts.iter().any(|t| t["function"]["name"] == "agent"))
        })
        .collect();
    assert!(root_reqs.len() >= 2);
    let step1_tail = last_msg_content(&root_reqs[0].body);
    assert!(
        step1_tail.contains("<plasma-state model=alpha/m-main"),
        "{step1_tail}"
    );
    assert!(
        step1_tail.contains("available_models=[alpha/m-main, beta/m-fast]"),
        "{step1_tail}"
    );
    let step2_tail = last_msg_content(&root_reqs[1].body);
    assert!(
        step2_tail.contains("subagents=[scout:") && step2_tail.contains("beta/m-fast"),
        "{step2_tail}"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn set_model_switches_self_and_next_step_uses_new_model() -> Test {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let seen = Arc::new(Mutex::new(Vec::<RecordedReq>::new()));
    let seen_srv = Arc::clone(&seen);

    let srv = tokio::spawn(async move {
        for step in 0..2 {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let Ok(req) = read_http(&mut sock).await else {
                break;
            };
            if let Ok(mut g) = seen_srv.lock() {
                g.push(req);
            }
            if step == 0 {
                let call = tool_call(
                    0,
                    "c_switch",
                    "agent",
                    &json!({ "action": "set_model", "target": "self", "model": "beta/m-b" }),
                );
                let _ =
                    send_sse(&mut sock, json!({ "tool_calls": [call] }), "tool_calls", 50).await;
            } else {
                let _ = send_sse(
                    &mut sock,
                    json!({ "content": "running on beta" }),
                    "stop",
                    60,
                )
                .await;
            }
        }
    });

    let tmp = tempfile::tempdir()?;
    let mut cfg = Config::new(
        vec![
            make_provider("alpha", addr, vec![model_spec("m-a", 200_000, Vec::new())]),
            make_provider("beta", addr, vec![model_spec("m-b", 400_000, Vec::new())]),
        ],
        tmp.path().join("cred"),
    );
    cfg.model = Some("alpha/m-a".into());
    let k = Kernel::open(&tmp.path().join("data"), cfg)?;
    let sid = k
        .create(NewSession {
            title: "self switch".into(),
            directory: tmp.path().display().to_string(),
            ..NewSession::default()
        })
        .await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "p1", "switch yourself").await?;
    wait_turn_finished(&mut rx, &sid).await?;
    let _ = tokio::time::timeout(Duration::from_secs(5), srv).await;

    let reqs = seen.lock().map_err(|_| "poisoned")?.clone();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].route, "POST /alpha/v1/chat/completions HTTP/1.1");
    assert_eq!(reqs[0].body["model"], "m-a");
    assert_eq!(reqs[1].route, "POST /beta/v1/chat/completions HTTP/1.1");
    assert_eq!(reqs[1].body["model"], "m-b");
    let step2_tail = last_msg_content(&reqs[1].body);
    assert!(
        step2_tail.contains("<plasma-state model=beta/m-b ctx="),
        "{step2_tail}"
    );
    assert!(step2_tail.contains("/400000 "), "{step2_tail}");

    let session = k
        .reader()
        .await?
        .session(&sid)?
        .val
        .ok_or("missing session")?;
    assert_eq!(session.model.as_deref(), Some("beta/m-b"));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn set_model_hot_swaps_running_subagent_and_updates_task_snapshot() -> Test {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let tmp = tempfile::tempdir()?;
    std::fs::write(tmp.path().join("note.txt"), "hello subagent\n")?;

    let sub_step1_started = Arc::new(Notify::new());
    let allow_sub_step1 = Arc::new(Notify::new());
    let sub_done = Arc::new(Notify::new());
    let sub_reqs = Arc::new(Mutex::new(Vec::<RecordedReq>::new()));

    let s1_srv = Arc::clone(&sub_step1_started);
    let allow_srv = Arc::clone(&allow_sub_step1);
    let done_srv = Arc::clone(&sub_done);
    let sub_reqs_srv = Arc::clone(&sub_reqs);

    let srv = tokio::spawn(async move {
        let mut root_step = 0usize;
        let mut sub_step = 0usize;
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let Ok(req) = read_http(&mut sock).await else {
                break;
            };
            let is_root = req.body["tools"]
                .as_array()
                .is_some_and(|ts| ts.iter().any(|t| t["function"]["name"] == "agent"));
            if is_root {
                assert_eq!(req.route, "POST /alpha/v1/chat/completions HTTP/1.1");
                assert_eq!(req.body["model"], "m-a");
                root_step += 1;
                match root_step {
                    1 => {
                        let call = tool_call(
                            0,
                            "c_spawn",
                            "agent",
                            &json!({
                                "description": "worker",
                                "prompt": "read note.txt then reply",
                                "name": "worker",
                                "model": "varco/opencode-go-a/glm-5.3-flash",
                                "run_in_background": true,
                            }),
                        );
                        let _ =
                            send_sse(&mut sock, json!({ "tool_calls": [call] }), "tool_calls", 50)
                                .await;
                    }
                    2 => {
                        let s1 = Arc::clone(&s1_srv);
                        tokio::spawn(async move {
                            let _ =
                                tokio::time::timeout(Duration::from_secs(5), s1.notified()).await;
                            let call = tool_call(
                                0,
                                "c_swap",
                                "agent",
                                &json!({
                                    "action": "set_model",
                                    "target": "worker",
                                    "model": "beta/m-b",
                                }),
                            );
                            let _ = send_sse(
                                &mut sock,
                                json!({ "tool_calls": [call] }),
                                "tool_calls",
                                60,
                            )
                            .await;
                        });
                    }
                    3 => {
                        allow_srv.notify_one();
                        let _ = send_sse(
                            &mut sock,
                            json!({ "content": "swapped worker" }),
                            "stop",
                            70,
                        )
                        .await;
                    }
                    _ => {
                        let _ =
                            send_sse(&mut sock, json!({ "content": "noted" }), "stop", 70).await;
                    }
                }
            } else {
                sub_step += 1;
                if let Ok(mut g) = sub_reqs_srv.lock() {
                    g.push(req);
                }
                if sub_step == 1 {
                    let allow = Arc::clone(&allow_srv);
                    s1_srv.notify_one();
                    tokio::spawn(async move {
                        let _ =
                            tokio::time::timeout(Duration::from_secs(5), allow.notified()).await;
                        let call = tool_call(0, "c_read", "read", &json!({ "path": "note.txt" }));
                        let _ =
                            send_sse(&mut sock, json!({ "tool_calls": [call] }), "tool_calls", 30)
                                .await;
                    });
                } else {
                    let _ = send_sse(
                        &mut sock,
                        json!({ "content": "finished on beta" }),
                        "stop",
                        40,
                    )
                    .await;
                    done_srv.notify_one();
                }
            }
        }
    });

    let mut cfg = Config::new(
        vec![
            make_provider("alpha", addr, vec![model_spec("m-a", 200_000, Vec::new())]),
            make_provider("varco", addr, Vec::new()),
            make_provider("beta", addr, vec![model_spec("m-b", 200_000, Vec::new())]),
        ],
        tmp.path().join("cred"),
    );
    cfg.model = Some("alpha/m-a".into());
    let data = tmp.path().join("data");
    let cache = data.join("discovery");
    std::fs::create_dir_all(&cache)?;
    std::fs::write(
        cache.join("varco.json"),
        serde_json::to_vec(&json!({
            "base_url": format!("http://{addr}/varco/v1"), "fetched": 0, "models": {},
            "limits": { "opencode-go-a/glm-5.3-flash": [null, null] }
        }))?,
    )?;
    let k = Kernel::open(&data, cfg)?;
    let sid = k
        .create(NewSession {
            title: "subagent swap".into(),
            directory: tmp.path().display().to_string(),
            ..NewSession::default()
        })
        .await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "p1", "spawn and swap").await?;
    wait_turn_finished(&mut rx, &sid).await?;
    tokio::time::timeout(Duration::from_secs(5), sub_done.notified()).await?;

    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(tasks) = k.tasks(&sid).await
                && tasks
                    .iter()
                    .any(|t| t.slug.as_deref() == Some("worker") && t.done())
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await?;

    let reqs = sub_reqs.lock().map_err(|_| "poisoned")?.clone();
    assert_eq!(reqs.len(), 2, "{reqs:?}");
    assert_eq!(reqs[0].route, "POST /varco/v1/chat/completions HTTP/1.1");
    assert_eq!(reqs[0].body["model"], "opencode-go-a/glm-5.3-flash");
    assert_eq!(reqs[1].route, "POST /beta/v1/chat/completions HTTP/1.1");
    assert_eq!(reqs[1].body["model"], "m-b");

    let evs = k
        .reader()
        .await?
        .aggregate_of(&sid, &[kind::TASK_UPDATED])?;
    let models: Vec<Option<String>> = evs
        .iter()
        .filter_map(|e| {
            e.data
                .pointer("/task/model")
                .map(|v| v.as_str().map(str::to_owned))
        })
        .collect();
    assert!(
        models.contains(&Some("varco/opencode-go-a/glm-5.3-flash".into()))
            && models.contains(&Some("beta/m-b".into())),
        "expected TASK_UPDATED model transition: {models:?}"
    );

    let tasks = k.tasks(&sid).await?;
    let worker = tasks
        .iter()
        .find(|t| t.slug.as_deref() == Some("worker"))
        .ok_or("missing worker task")?;
    assert_eq!(worker.model.as_deref(), Some("beta/m-b"));
    assert_eq!(worker.status, "completed");

    srv.abort();
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn spawn_resolves_full_and_bare_models_and_rejects_unknown_with_list() -> Test {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let seen = Arc::new(Mutex::new(Vec::<RecordedReq>::new()));
    let seen_srv = Arc::clone(&seen);

    let srv = tokio::spawn(async move {
        let mut root_step = 0usize;
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let Ok(req) = read_http(&mut sock).await else {
                break;
            };
            if let Ok(mut g) = seen_srv.lock() {
                g.push(req.clone());
            }
            let is_root = req.body["tools"]
                .as_array()
                .is_some_and(|ts| ts.iter().any(|t| t["function"]["name"] == "agent"));
            if !is_root {
                let _ = send_sse(&mut sock, json!({ "content": "child ok" }), "stop", 30).await;
                continue;
            }
            root_step += 1;
            if root_step == 1 {
                let calls = vec![
                    tool_call(
                        0,
                        "c_full",
                        "agent",
                        &json!({
                            "action": "spawn",
                            "description": "full model",
                            "prompt": "do full",
                            "model": "beta/m-unique",
                        }),
                    ),
                    tool_call(
                        1,
                        "c_bare",
                        "agent",
                        &json!({
                            "description": "bare model",
                            "prompt": "do bare",
                            "model": "m-unique",
                        }),
                    ),
                    tool_call(
                        2,
                        "c_bad",
                        "agent",
                        &json!({
                            "description": "bad model",
                            "prompt": "do bad",
                            "model": "ghost/nope",
                        }),
                    ),
                    tool_call(
                        3,
                        "c_ambiguous",
                        "agent",
                        &json!({
                            "description": "ambiguous model", "prompt": "do not start", "model": "shared/id"
                        }),
                    ),
                ];
                let _ = send_sse(&mut sock, json!({ "tool_calls": calls }), "tool_calls", 50).await;
            } else {
                let _ = send_sse(&mut sock, json!({ "content": "done" }), "stop", 70).await;
                break;
            }
        }
    });

    let tmp = tempfile::tempdir()?;
    let mut cfg = Config::new(
        vec![
            make_provider(
                "alpha",
                addr,
                vec![
                    model_spec("m-main", 200_000, Vec::new()),
                    model_spec("shared/id", 200_000, Vec::new()),
                ],
            ),
            make_provider(
                "beta",
                addr,
                vec![
                    model_spec("m-unique", 200_000, Vec::new()),
                    model_spec("shared/id", 200_000, Vec::new()),
                ],
            ),
        ],
        tmp.path().join("cred"),
    );
    cfg.model = Some("alpha/m-main".into());
    let k = Kernel::open(&tmp.path().join("data"), cfg)?;
    let sid = k
        .create(NewSession {
            title: "spawn models".into(),
            directory: tmp.path().display().to_string(),
            ..NewSession::default()
        })
        .await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "p1", "test spawns").await?;
    wait_turn_finished(&mut rx, &sid).await?;
    let _ = tokio::time::timeout(Duration::from_secs(5), srv).await;

    let tasks = k.tasks(&sid).await?;
    assert_eq!(tasks.len(), 2, "{tasks:?}");
    assert!(
        tasks
            .iter()
            .all(|t| t.model.as_deref() == Some("beta/m-unique"))
    );

    let msgs = k.reader().await?.messages(&sid)?.val;
    let bad = msgs
        .iter()
        .flat_map(|m| &m.parts)
        .find(|p| p.kind == "tool" && p.data["call_id"] == "c_bad")
        .ok_or("missing bad tool part")?;
    assert_eq!(bad.data["status"], "error");
    let err_out = bad.data["output"].as_str().unwrap_or_default();
    assert!(err_out.contains("unknown provider `ghost`"), "{err_out}");
    assert!(err_out.contains("alpha/m-main"), "{err_out}");
    assert!(err_out.contains("beta/m-unique"), "{err_out}");

    let ambiguous = msgs
        .iter()
        .flat_map(|m| &m.parts)
        .find(|p| p.kind == "tool" && p.data["call_id"] == "c_ambiguous")
        .ok_or("missing ambiguous tool part")?;
    assert_eq!(ambiguous.data["status"], "error");
    let choices = ambiguous.data["output"].as_str().unwrap_or_default();
    assert!(
        choices.contains("alpha/shared/id") && choices.contains("beta/shared/id"),
        "{choices}"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn agent_compact_compacts_cleanly_between_steps_and_preserves_kv_cache_and_store() -> Test {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let seen = Arc::new(Mutex::new(Vec::<RecordedReq>::new()));
    let seen_srv = Arc::clone(&seen);

    let srv = tokio::spawn(async move {
        for i in 0..4 {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let Ok(req) = read_http(&mut sock).await else {
                break;
            };
            if let Ok(mut g) = seen_srv.lock() {
                g.push(req);
            }
            match i {
                0 => {
                    let call = tool_call(0, "c_list", "agent", &json!({ "action": "models" }));
                    let _ = send_sse(
                        &mut sock,
                        json!({ "tool_calls": [call] }),
                        "tool_calls",
                        140_000,
                    )
                    .await;
                }
                1 => {
                    let call = tool_call(0, "c_compact", "agent", &json!({ "action": "compact" }));
                    let _ = send_sse(
                        &mut sock,
                        json!({ "tool_calls": [call] }),
                        "tool_calls",
                        142_000,
                    )
                    .await;
                }
                2 => {
                    let _ = send_sse(
                        &mut sock,
                        json!({ "content": "Goal: self compact. Next step: finish." }),
                        "stop",
                        1000,
                    )
                    .await;
                }
                _ => {
                    let _ = send_sse(
                        &mut sock,
                        json!({ "content": "compacted and done" }),
                        "stop",
                        500,
                    )
                    .await;
                }
            }
        }
    });

    let tmp = tempfile::tempdir()?;
    let mut cfg = Config::new(
        vec![make_provider(
            "alpha",
            addr,
            vec![model_spec("m-main", 200_000, Vec::new())],
        )],
        tmp.path().join("cred"),
    );
    cfg.model = Some("alpha/m-main".into());
    let k = Kernel::open(&tmp.path().join("data"), cfg)?;
    let sid = k
        .create(NewSession {
            title: "self compact".into(),
            directory: tmp.path().display().to_string(),
            ..NewSession::default()
        })
        .await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "p1", "manage your own context").await?;
    wait_turn_finished(&mut rx, &sid).await?;
    let _ = tokio::time::timeout(Duration::from_secs(5), srv).await;

    let reqs = seen.lock().map_err(|_| "poisoned")?.clone();
    assert_eq!(reqs.len(), 4);

    assert_eq!(reqs[0].body["messages"][0], reqs[1].body["messages"][0]);
    assert_eq!(reqs[0].body["tools"], reqs[1].body["tools"]);
    assert_eq!(reqs[0].body["messages"][0], reqs[2].body["messages"][0]);
    assert_eq!(reqs[0].body["messages"][1], reqs[1].body["messages"][1]);

    let step2_tail = last_msg_content(&reqs[1].body);
    assert!(
        step2_tail.contains("ctx=140000/200000 (70%"),
        "{step2_tail}"
    );
    assert!(
        step2_tail.contains("hint=\"context high; call agent(action=compact) if ready\""),
        "{step2_tail}"
    );

    let summary_msgs = reqs[2].body["messages"]
        .as_array()
        .ok_or("missing summary messages")?;
    assert!(
        summary_msgs.iter().any(|m| {
            m["role"] == "tool"
                && m["tool_call_id"] == "c_compact"
                && m["content"] == "Compacting session context after this step."
        }),
        "{summary_msgs:?}"
    );

    let post_msgs = reqs[3].body["messages"]
        .as_array()
        .ok_or("missing post-compaction messages")?;
    assert_eq!(post_msgs.len(), 2, "{post_msgs:?}");
    let post_content = post_msgs[1]["content"].as_str().unwrap_or_default();
    assert!(
        post_content.contains("Goal: self compact. Next step: finish."),
        "{post_content}"
    );
    assert!(
        post_content.contains("<plasma-state model=alpha/m-main"),
        "{post_content}"
    );
    assert!(post_content.contains("step=4"), "{post_content}");
    assert!(
        post_content.contains("available_models=[alpha/m-main]"),
        "{post_content}"
    );
    assert!(!post_content.contains("142000"), "{post_content}");

    let evs = k.reader().await?.aggregate(&sid)?;
    let compacted: Vec<_> = evs
        .iter()
        .filter(|e| e.kind == kind::SESSION_COMPACTED)
        .collect();
    assert_eq!(compacted.len(), 1);
    assert_eq!(compacted[0].data["reason"], "self");
    let stored: Vec<bool> = evs
        .iter()
        .filter(|e| e.kind == kind::MESSAGE_CREATED && e.data["role"] == "assistant")
        .map(|e| e.data["state"]["text"].is_string())
        .collect();
    assert_eq!(stored, [true, true, true]);
    for e in evs {
        let mut data = e.data;
        if e.kind == kind::MESSAGE_CREATED {
            data["state"].take();
        }
        assert!(!data.to_string().contains("<plasma-state"), "{data}");
    }

    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn agent_reports_run_stats_and_can_stop_a_running_subagent() -> Test {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let slow_seen = Arc::new(Notify::new());
    let slow_seen_srv = Arc::clone(&slow_seen);

    let srv = tokio::spawn(async move {
        let mut root_step = 0usize;
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let Ok(req) = read_http(&mut sock).await else {
                break;
            };
            let is_root = req.body["tools"]
                .as_array()
                .is_some_and(|ts| ts.iter().any(|t| t["function"]["name"] == "agent"));
            if !is_root {
                if req.body.to_string().contains("hang here") {
                    slow_seen_srv.notify_one();
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_secs(30)).await;
                        drop(sock);
                    });
                } else {
                    let _ =
                        send_sse(&mut sock, json!({ "content": "scout done" }), "stop", 40).await;
                }
                continue;
            }
            root_step += 1;
            let call = match root_step {
                1 => tool_call(
                    0,
                    "c_scout",
                    "agent",
                    &json!({ "description": "quick scout", "prompt": "inspect", "name": "scout", "model": "beta/m-fast" }),
                ),
                2 => tool_call(
                    0,
                    "c_slow",
                    "agent",
                    &json!({ "description": "slow worker", "prompt": "hang here", "name": "slow", "run_in_background": true }),
                ),
                3 => {
                    let _ = tokio::time::timeout(Duration::from_secs(5), slow_seen_srv.notified())
                        .await;
                    tool_call(
                        0,
                        "c_stop",
                        "agent",
                        &json!({ "action": "stop", "target": "slow" }),
                    )
                }
                4 => tool_call(
                    0,
                    "c_ghost",
                    "agent",
                    &json!({ "action": "stop", "target": "ghost" }),
                ),
                _ => {
                    let _ = send_sse(&mut sock, json!({ "content": "done" }), "stop", 50).await;
                    break;
                }
            };
            let _ = send_sse(
                &mut sock,
                json!({ "tool_calls": [call] }),
                "tool_calls",
                100,
            )
            .await;
        }
    });

    let tmp = tempfile::tempdir()?;
    let mut cfg = Config::new(
        vec![
            make_provider(
                "alpha",
                addr,
                vec![model_spec("m-main", 200_000, Vec::new())],
            ),
            make_provider(
                "beta",
                addr,
                vec![model_spec("m-fast", 128_000, Vec::new())],
            ),
        ],
        tmp.path().join("cred"),
    );
    cfg.model = Some("alpha/m-main".into());
    let k = Kernel::open(&tmp.path().join("data"), cfg)?;
    let sid = k
        .create(NewSession {
            title: "stop subagent".into(),
            directory: tmp.path().display().to_string(),
            ..NewSession::default()
        })
        .await?;
    let mut rx = k.subscribe();
    k.prompt(&sid, "p1", "delegate then stop").await?;
    wait_turn_finished(&mut rx, &sid).await?;
    let _ = tokio::time::timeout(Duration::from_secs(5), srv).await;

    let msgs = k.reader().await?.messages(&sid)?.val;
    let output = |call: &str| {
        msgs.iter()
            .flat_map(|m| &m.parts)
            .find(|p| p.kind == "tool" && p.data["call_id"] == call)
            .map(|p| {
                (
                    p.data["status"].as_str().unwrap_or_default().to_owned(),
                    p.data["output"].as_str().unwrap_or_default().to_owned(),
                )
            })
            .ok_or(format!("missing {call}"))
    };
    let (_, scout) = output("c_scout")?;
    assert!(scout.contains("scout done"), "{scout}");
    assert!(scout.contains("[run: model beta/m-fast, "), "{scout}");
    assert!(scout.contains(" out]"), "{scout}");
    let (_, stop) = output("c_stop")?;
    assert!(stop.contains("Stopping subagent slow"), "{stop}");
    let (status, ghost) = output("c_ghost")?;
    assert_eq!(status, "error");
    assert!(ghost.contains("unknown subagent target `ghost`"), "{ghost}");

    let slow = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some(t) = k
                .tasks(&sid)
                .await?
                .into_iter()
                .find(|t| t.slug.as_deref() == Some("slow") && t.done())
            {
                return Ok::<_, plasma_kernel::Error>(t);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await??;
    assert_eq!(slow.status, "cancelled");
    k.shutdown().await;
    Ok(())
}
