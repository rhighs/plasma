use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use plasma_kernel::skills::Scan;
use plasma_kernel::{Config, Error, Kernel, NewSession, QuestionStatus, Signal, kind};
use plasma_provider::{Auth, Model, Provider, Reasoning, Wire};
use plasma_store::Event;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::broadcast;

type Test = Result<(), Box<dyn std::error::Error>>;

const SSE_HEAD: &str =
    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";

#[derive(Clone)]
struct Script {
    chunks: Vec<String>,
    hang: bool,
}

fn chunk(v: Value) -> String {
    format!("data: {v}\n\n")
}

fn text(t: &str) -> Script {
    Script {
        chunks: vec![
            chunk(json!({"choices":[{"index":0,"delta":{"content":t}}]})),
            chunk(json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]})),
            "data: [DONE]\n\n".into(),
        ],
        hang: false,
    }
}

fn hang() -> Script {
    Script {
        chunks: Vec::new(),
        hang: true,
    }
}

fn tool(id: &str, name: &str, args: Value) -> Script {
    Script {
        chunks: vec![
            chunk(
                json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":id,"type":"function","function":{"name":name,"arguments":args.to_string()}}]}}]}),
            ),
            chunk(json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]})),
            "data: [DONE]\n\n".into(),
        ],
        hang: false,
    }
}

fn tools(tag: &str, n: usize, args: &dyn Fn(usize) -> Value) -> Script {
    let calls: Vec<Value> = (0..n)
        .map(|i| {
            json!({"index":i,"id":format!("{tag}{i}"),"type":"function","function":{"name":"question","arguments":args(i).to_string()}})
        })
        .collect();
    Script {
        chunks: vec![
            chunk(json!({"choices":[{"index":0,"delta":{"tool_calls":calls}}]})),
            chunk(json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]})),
            "data: [DONE]\n\n".into(),
        ],
        hang: false,
    }
}

type Pick = fn(&Value) -> bool;

fn first_user(b: &Value) -> String {
    b["messages"]
        .as_array()
        .and_then(|m| m.iter().find(|m| m["role"] == "user"))
        .map(Value::to_string)
        .unwrap_or_default()
}

fn results(b: &Value) -> usize {
    b["messages"]
        .as_array()
        .map_or(0, |m| m.iter().filter(|m| m["role"] == "tool").count())
}

fn has_tool(b: &Value) -> bool {
    b["messages"]
        .as_array()
        .is_some_and(|m| m.iter().any(|m| m["role"] == "tool"))
}

fn child(b: &Value) -> bool {
    first_user(b).contains("CHILDWORK")
}

fn any(_: &Value) -> bool {
    true
}

async fn serve(
    scripts: Vec<(Pick, Script, bool)>,
) -> std::io::Result<(String, Arc<Mutex<Vec<Value>>>)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&bodies);
    let scripts = Arc::new(Mutex::new(
        scripts
            .into_iter()
            .map(|(p, s, stay)| (p, s, stay, false))
            .collect::<Vec<_>>(),
    ));
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let seen = Arc::clone(&seen);
            let scripts = Arc::clone(&scripts);
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 8192];
                let body = loop {
                    let Ok(n) = sock.read(&mut tmp).await else {
                        return;
                    };
                    buf.extend_from_slice(&tmp[..n]);
                    let head = String::from_utf8_lossy(&buf).to_string();
                    if let Some(end) = head.find("\r\n\r\n") {
                        let len = head[..end]
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .and_then(|v| v.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if buf.len() >= end + 4 + len {
                            break buf[end + 4..end + 4 + len].to_vec();
                        }
                    }
                    if n == 0 {
                        return;
                    }
                };
                let req = serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);
                let script = {
                    let Ok(mut list) = scripts.lock() else {
                        return;
                    };
                    let pick = list
                        .iter_mut()
                        .find(|(p, _, stay, used)| (*stay || !*used) && p(&req));
                    pick.map(|(_, s, _, used)| {
                        *used = true;
                        s.clone()
                    })
                };
                if let Ok(mut b) = seen.lock() {
                    b.push(req);
                }
                let s = script.unwrap_or_else(|| text("ok"));
                if sock.write_all(SSE_HEAD.as_bytes()).await.is_err() {
                    return;
                }
                for c in &s.chunks {
                    if sock.write_all(c.as_bytes()).await.is_err() {
                        return;
                    }
                }
                if s.hang {
                    tokio::time::sleep(Duration::from_secs(3600)).await;
                } else {
                    let _ = sock.shutdown().await;
                }
            });
        }
    });
    Ok((url, bodies))
}

struct Env {
    _tmp: tempfile::TempDir,
    data: PathBuf,
    work: PathBuf,
}

fn env() -> std::io::Result<Env> {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path().join("data");
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work)?;
    Ok(Env {
        _tmp: tmp,
        data,
        work,
    })
}

fn cfg(dir: &Path, url: &str) -> Config {
    let provider = Provider {
        name: "fake".into(),
        wire: Wire::OpenaiChat,
        base_url: url.into(),
        auth: Auth::None,
        headers: Vec::new(),
        models: vec![Model {
            id: "m1".into(),
            ..Model::default()
        }],
        reasoning: Reasoning::default(),
    };
    let mut cfg = Config::new(vec![provider], dir.join("cred"));
    cfg.model = Some("fake/m1".into());
    cfg.skill_load = skill_dir;
    cfg
}

fn skill_dir(cwd: &Path) -> Scan {
    plasma_kernel::skills::scan(&cwd.join("home"), cwd)
}

async fn open(
    e: &Env,
    c: Config,
) -> Result<(Kernel, String, broadcast::Receiver<Signal>), Box<dyn std::error::Error>> {
    let k = Kernel::open(&e.data, c)?;
    let sid = k
        .create(NewSession {
            title: "t".into(),
            directory: e.work.display().to_string(),
            ..NewSession::default()
        })
        .await?;
    let rx = k.subscribe();
    Ok((k, sid, rx))
}

async fn until_in(
    rx: &mut broadcast::Receiver<Signal>,
    sid: &str,
    want: &str,
) -> Result<Event, Box<dyn std::error::Error>> {
    let wait = async {
        loop {
            match rx.recv().await {
                Ok(Signal::Durable(e)) if e.aggregate_id == sid && e.kind == want => return Ok(e),
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(e) => return Err(e),
            }
        }
    };
    Ok(tokio::time::timeout(Duration::from_secs(10), wait).await??)
}

async fn events(k: &Kernel, sid: &str) -> Result<Vec<Event>, Error> {
    Ok(k.reader().await?.aggregate(sid)?)
}

fn answers(evs: &[Event]) -> Vec<&Event> {
    evs.iter()
        .filter(|e| e.kind == kind::PROMPT_QUEUED && e.data["metadata"]["source"] == "question")
        .collect()
}

async fn eventually(mut f: impl AsyncFnMut() -> bool) -> Test {
    let wait = async {
        while !f().await {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    Ok(tokio::time::timeout(Duration::from_secs(10), wait).await?)
}

fn post(q: &str) -> Value {
    json!({"questions": [{"question": q, "options": ["pg", "sqlite"]}], "blocking": false})
}

fn asker(blocking: bool) -> Vec<(Pick, Script, bool)> {
    let args = if blocking {
        json!({"questions": [{"question": "Which db?", "options": ["pg", "sqlite"]}]})
    } else {
        post("Which db?")
    };
    vec![
        (|b| !has_tool(b), tool("c1", "question", args), false),
        (|b| has_tool(b), text("done"), true),
    ]
}

fn parent_and_child(child_script: Vec<(Pick, Script, bool)>) -> Vec<(Pick, Script, bool)> {
    let spawn = json!({"description": "ask", "prompt": "CHILDWORK", "run_in_background": true});
    let mut scripts: Vec<(Pick, Script, bool)> = vec![
        (
            |b| !child(b) && !has_tool(b),
            tool("a1", "agent", spawn),
            false,
        ),
        (|b| !child(b), text("started"), true),
    ];
    scripts.extend(child_script);
    scripts
}

#[tokio::test]
async fn a_posted_question_returns_at_once_and_is_never_answered_for_the_user() -> Test {
    let e = env()?;
    let (url, bodies) = serve(asker(false)).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "go").await?;
    let done = until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    assert_eq!(done.data["reason"], "stop");

    let qs = k.questions().await?;
    assert_eq!(qs.len(), 1);
    assert_eq!(qs[0].question.session_id, sid);
    assert!(!qs[0].question.blocking);
    assert_eq!(qs[0].question.status, QuestionStatus::Open);

    let sent = bodies.lock().map_err(|_| "poisoned")?.clone();
    let result = sent
        .last()
        .and_then(|b| b["messages"].as_array())
        .and_then(|m| m.iter().rev().find(|m| m["role"] == "tool"))
        .ok_or("no tool result")?
        .to_string();
    assert!(result.contains("Question posted"), "{result}");
    assert!(!result.contains(&qs[0].question.id), "{result}");
    let evs = events(&k, &sid).await?;
    assert!(
        !evs.iter().any(|e| e.kind == kind::REQUEST_RESOLVED),
        "posting must not resolve the question"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_posted_question_survives_a_restart_and_its_answer_arrives_once() -> Test {
    let e = env()?;
    let (url, _) = serve(asker(false)).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "go").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let id = k.questions().await?[0].question.id.clone();
    k.shutdown().await;
    drop(k);

    let (url, bodies) = serve(vec![(any, text("noted"), true)]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let mut rx = k.subscribe();
    let qs = k.questions().await?;
    assert_eq!(qs.len(), 1);
    assert_eq!(qs[0].question.id, id);
    assert_eq!(qs[0].question.session_id, sid);

    k.answer_question(&id, &json!({"q0": "pg"})).await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let sent = bodies.lock().map_err(|_| "poisoned")?.clone();
    let seen = sent
        .iter()
        .map(Value::to_string)
        .any(|b| b.contains("question-answer") && b.contains("Which db?") && b.contains("pg"));
    assert!(seen, "the model never saw the answer");

    let late = k.answer_question(&id, &json!({"q0": "sqlite"})).await;
    assert!(
        matches!(&late, Err(Error::QuestionClosed(m)) if m.contains("already answered")),
        "{late:?}"
    );
    assert_eq!(answers(&events(&k, &sid).await?).len(), 1);
    assert!(k.questions().await?.is_empty());
    assert_eq!(
        k.question(&id).await?.question.status,
        QuestionStatus::Answered
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn concurrent_answers_deliver_exactly_once() -> Test {
    let e = env()?;
    let (url, _) = serve(asker(false)).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "go").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let id = k.questions().await?[0].question.id.clone();

    let tries: Vec<_> = (0..8)
        .map(|i| {
            let k = k.clone();
            let id = id.clone();
            tokio::spawn(async move {
                let pick = if i % 2 == 0 { "pg" } else { "sqlite" };
                k.answer_question(&id, &json!({"q0": pick})).await
            })
        })
        .collect();
    let mut won = 0;
    for t in tries {
        match t.await? {
            Ok(()) => won += 1,
            Err(Error::QuestionClosed(_)) => {}
            Err(other) => return Err(other.into()),
        }
    }
    assert_eq!(won, 1);
    assert_eq!(answers(&events(&k, &sid).await?).len(), 1);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_late_reply_is_refused_and_reaches_no_session() -> Test {
    let e = env()?;
    let (url, _) = serve(asker(false)).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "go").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let id = k.questions().await?[0].question.id.clone();

    let unknown = k.answer_question("req_nope", &json!({"q0": "pg"})).await;
    assert!(
        matches!(unknown, Err(Error::UnknownQuestion(_))),
        "{unknown:?}"
    );
    let invalid = k.answer_question(&id, &json!({"q0": "  "})).await;
    assert!(matches!(invalid, Err(Error::Invalid(_))), "{invalid:?}");
    assert_eq!(k.question(&id).await?.question.status, QuestionStatus::Open);

    k.dismiss_question(&id).await?;
    let dismissed = k.answer_question(&id, &json!({"q0": "pg"})).await;
    assert!(
        matches!(&dismissed, Err(Error::QuestionClosed(m)) if m.contains("dismissed")),
        "{dismissed:?}"
    );
    let again = k.dismiss_question(&id).await;
    assert!(matches!(again, Err(Error::QuestionClosed(_))), "{again:?}");
    assert!(k.questions().await?.is_empty());
    assert!(answers(&events(&k, &sid).await?).is_empty());
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_reply_after_the_session_ended_is_refused() -> Test {
    let e = env()?;
    let (url, _) = serve(asker(false)).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "go").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let id = k.questions().await?[0].question.id.clone();

    k.delete(&sid).await?;
    assert!(k.questions().await?.is_empty());
    let late = k.answer_question(&id, &json!({"q0": "pg"})).await;
    assert!(
        matches!(&late, Err(Error::QuestionClosed(m)) if m.contains("ended")),
        "{late:?}"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_live_blocking_question_is_answered_by_id() -> Test {
    let e = env()?;
    let (url, _) = serve(asker(true)).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "go").await?;
    let opened = until_in(&mut rx, &sid, kind::REQUEST_OPENED).await?;
    let id = opened.data["request_id"]
        .as_str()
        .ok_or("no id")?
        .to_owned();
    assert_eq!(opened.data["blocking"], true);
    let qs = k.questions().await?;
    assert_eq!((qs.len(), qs[0].question.blocking), (1, true));

    let bad = k.answer_question(&id, &json!({"q0": ["pg"]})).await;
    assert!(matches!(bad, Err(Error::Invalid(_))), "{bad:?}");
    k.answer_question(&id, &json!({"q0": "pg"})).await?;
    let at_ack = events(&k, &sid).await?;
    let close = at_ack
        .iter()
        .position(|e| e.kind == kind::REQUEST_RESOLVED)
        .ok_or("missing receipt")?;
    assert!(
        at_ack[..close]
            .iter()
            .any(|e| e.kind == kind::MESSAGE_PART_UPDATED
                && e.data.pointer("/data/status") == Some(&json!("completed"))
                && e.data.pointer("/data/metadata/answers/Which db?") == Some(&json!("pg")))
    );
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let q = k.question(&id).await?;
    assert_eq!(q.question.status, QuestionStatus::Answered);
    let late = k.answer_question(&id, &json!({"q0": "pg"})).await;
    assert!(matches!(late, Err(Error::QuestionClosed(_))), "{late:?}");
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_restarted_blocking_question_is_answered_without_replaying_its_turn() -> Test {
    let e = env()?;
    let (url, _) = serve(asker(true)).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "go").await?;
    let opened = until_in(&mut rx, &sid, kind::REQUEST_OPENED).await?;
    let id = opened.data["request_id"]
        .as_str()
        .ok_or("no id")?
        .to_owned();
    k.shutdown().await;
    drop(k);

    let (url, _) = serve(vec![(any, text("recovered"), true)]).await?;
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    eventually(async || {
        k.reader()
            .await
            .ok()
            .and_then(|r| r.session(&sid).ok())
            .and_then(|s| s.val)
            .is_some_and(|s| s.status == "idle")
    })
    .await?;
    k.shutdown().await;
    drop(k);
    let k = Kernel::open(&e.data, cfg(&e.data, &url))?;
    let open = k.questions().await?;
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].question.id, id);
    assert!(!open[0].question.blocking);
    assert_eq!(
        events(&k, &sid)
            .await?
            .iter()
            .filter(|e| e.kind == kind::TURN_STARTED)
            .count(),
        1
    );
    k.answer_question(&id, &json!({"q0":"pg"})).await?;
    assert_eq!(answers(&events(&k, &sid).await?).len(), 1);
    assert!(matches!(
        k.answer_question(&id, &json!({"q0":"again"})).await,
        Err(Error::QuestionClosed(_))
    ));
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn an_answer_is_routed_to_the_subagent_that_asked() -> Test {
    let e = env()?;
    let (url, _) = serve(parent_and_child(vec![
        (
            |b| child(b) && !has_tool(b),
            tool("q1", "question", post("Which db?")),
            false,
        ),
        (|b| child(b) && has_tool(b), hang(), true),
    ]))
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "go").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    eventually(async || k.questions().await.is_ok_and(|q| !q.is_empty())).await?;

    let qs = k.questions().await?;
    assert_eq!(qs.len(), 1);
    let asked = &qs[0];
    assert_ne!(asked.question.session_id, sid);
    assert_eq!(asked.parent_id.as_deref(), Some(sid.as_str()));
    let child_sid = asked.question.session_id.clone();

    k.answer_question(&asked.question.id, &json!({"q0": "sqlite"}))
        .await?;
    let child_evs = events(&k, &child_sid).await?;
    let got = answers(&child_evs);
    assert_eq!(got.len(), 1);
    let note = got[0].data["text"].as_str().ok_or("no text")?;
    assert!(
        note.contains("Which db?") && note.contains("sqlite"),
        "{note}"
    );
    assert!(
        answers(&events(&k, &sid).await?).is_empty(),
        "the answer reached the parent"
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn answer_to_finished_child_is_delivered_to_parent_once() -> Test {
    let e = env()?;
    let (url, _) = serve(parent_and_child(vec![
        (
            |b| child(b) && !has_tool(b),
            tool("q1", "question", post("Which db?")),
            false,
        ),
        (|b| child(b) && has_tool(b), text("finished"), true),
    ]))
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "go").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    eventually(async || {
        k.tasks(&sid)
            .await
            .is_ok_and(|t| t.iter().any(|t| t.status == "completed"))
    })
    .await?;

    let qs = k.questions().await?;
    assert_eq!(qs.len(), 1);
    assert_eq!(qs[0].question.status, QuestionStatus::Open);
    let id = qs[0].question.id.clone();
    let child_sid = qs[0].question.session_id.clone();

    k.answer_question(&id, &json!({"q0":"pg"})).await?;
    assert_eq!(answers(&events(&k, &sid).await?).len(), 1);
    assert!(answers(&events(&k, &child_sid).await?).is_empty());
    assert!(matches!(
        k.answer_question(&id, &json!({"q0":"again"})).await,
        Err(Error::QuestionClosed(_))
    ));
    assert!(k.questions().await?.is_empty());
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn parallel_posted_questions_never_overshoot_the_cap() -> Test {
    let e = env()?;
    let (url, _) = serve(vec![
        (
            |b| results(b) == 0,
            tools("a", 15, &|i| post(&format!("Which db {i}?"))),
            false,
        ),
        (
            |b| results(b) == 15,
            tools("b", 10, &|i| post(&format!("Which cache {i}?"))),
            false,
        ),
        (|b| results(b) > 15, text("done"), true),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "go").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    assert_eq!(k.questions().await?.len(), 16);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn previous_task_question_stays_addressable_after_task_restarts() -> Test {
    let e = env()?;
    let (url, _) = serve(parent_and_child(vec![
        (
            |b| child(b) && !has_tool(b),
            tool("q1", "question", post("Which db?")),
            false,
        ),
        (|b| child(b) && has_tool(b), text("finished"), false),
        (|b| child(b) && has_tool(b), hang(), true),
    ]))
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "go").await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    eventually(async || {
        k.tasks(&sid)
            .await
            .is_ok_and(|t| t.iter().any(|t| t.status == "completed"))
    })
    .await?;
    let qs = k.questions().await?;
    assert_eq!(qs[0].question.status, QuestionStatus::Open);
    let id = qs[0].question.id.clone();

    let task = k.tasks(&sid).await?.remove(0);
    k.restart_task(&task.id).await?;
    assert!(k.tasks(&sid).await?.iter().any(|t| !t.done()));

    let qs = k.questions().await?;
    assert_eq!(qs.len(), 1);
    assert_eq!(qs[0].question.id, id);
    assert_eq!(qs[0].question.status, QuestionStatus::Open);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn deferred_form_preserves_duplicate_labels_and_complete_answers() -> Test {
    let e = env()?;
    let args =
        json!({"questions":[{"question":"Which?"},{"question":"Which?"},{"question":"Last?"}]});
    let (url, _) = serve(vec![
        (|b| !has_tool(b), tool("q", "question", args), true),
        (has_tool, text("done"), true),
    ])
    .await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "go").await?;
    let req = until_in(&mut rx, &sid, kind::REQUEST_OPENED).await?;
    let id = req.data["request_id"].as_str().ok_or("missing id")?;
    k.defer_question(id).await?;
    until_in(&mut rx, &sid, kind::TURN_FINISHED).await?;
    let q = k.question(id).await?.question;
    assert!(!q.blocking);
    let answers = json!({"q0":"a".repeat(2000), "q1":"b".repeat(2000), "q2":"tail marker"});
    k.answer_question(id, &answers).await?;
    let evs = events(&k, &sid).await?;
    let closed = evs
        .iter()
        .find(|e| e.kind == kind::REQUEST_RESOLVED)
        .ok_or("not closed")?;
    assert_eq!(closed.data["reply"]["value"], answers);
    let note = evs
        .iter()
        .find(|e| e.kind == kind::PROMPT_QUEUED && e.data["synthetic"] == true)
        .ok_or("no note")?;
    assert!(
        note.data["text"]
            .as_str()
            .is_some_and(|s| s.contains("Q: Last?\nA: tail marker"))
    );
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn interrupted_answer_is_queued_instead_of_waking_cancelled_tool() -> Test {
    let e = env()?;
    let (url, _) = serve(asker(true)).await?;
    let (k, sid, mut rx) = open(&e, cfg(&e.data, &url)).await?;
    k.prompt(&sid, "r1", "go").await?;
    let req = until_in(&mut rx, &sid, kind::REQUEST_OPENED).await?;
    let id = req.data["request_id"].as_str().ok_or("missing id")?;
    assert!(k.interrupt(&sid));
    k.answer_question(id, &json!({"q0":"later"})).await?;
    let evs = events(&k, &sid).await?;
    assert_eq!(answers(&evs).len(), 1);
    assert_eq!(
        evs.iter()
            .filter(|e| e.kind == kind::REQUEST_RESOLVED)
            .count(),
        1
    );
    k.shutdown().await;
    Ok(())
}
