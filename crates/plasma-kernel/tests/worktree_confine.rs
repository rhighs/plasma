use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use plasma_kernel::skills::Scan;
use plasma_kernel::{Config, Kernel, NewSession, Signal, kind};
use plasma_provider::{Auth, Model, Provider, Reasoning, Wire};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::broadcast;

type Test = Result<(), Box<dyn std::error::Error>>;

const SSE_HEAD: &str =
    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";

fn chunk(v: Value) -> String {
    format!("data: {v}\n\n")
}

fn text(t: &str) -> String {
    [
        chunk(json!({"choices":[{"index":0,"delta":{"content":t}}]})),
        chunk(json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]})),
        "data: [DONE]\n\n".into(),
    ]
    .concat()
}

fn calls(cs: &[(&str, &str, Value)]) -> String {
    let tool_calls: Vec<Value> = cs
        .iter()
        .enumerate()
        .map(|(i, (id, name, args))| {
            json!({
                "index": i,
                "id": id,
                "type": "function",
                "function": {"name": name, "arguments": args.to_string()}
            })
        })
        .collect();
    [
        chunk(json!({"choices":[{"index":0,"delta":{"tool_calls":tool_calls}}]})),
        chunk(json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]})),
        "data: [DONE]\n\n".into(),
    ]
    .concat()
}

async fn read_body(sock: &mut tokio::net::TcpStream) -> Option<Value> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    loop {
        let n = sock.read(&mut tmp).await.ok()?;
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
                return serde_json::from_slice(&buf[end + 4..end + 4 + len]).ok();
            }
        }
        if n == 0 {
            return None;
        }
    }
}

/// Routes parent requests (which carry the `agent` tool) and child requests
/// from separate queues so parallel/nested turns stay deterministic.
async fn serve_routed(
    parent_scripts: Vec<String>,
    child_scripts: Vec<String>,
) -> std::io::Result<(String, Arc<Mutex<Vec<(bool, Value)>>>)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&bodies);
    let parent_q = Arc::new(Mutex::new(VecDeque::from(parent_scripts)));
    let child_q = Arc::new(Mutex::new(VecDeque::from(child_scripts)));
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let seen = Arc::clone(&seen);
            let parent_q = Arc::clone(&parent_q);
            let child_q = Arc::clone(&child_q);
            tokio::spawn(async move {
                let Some(body) = read_body(&mut sock).await else {
                    return;
                };
                let is_parent = body["tools"]
                    .as_array()
                    .is_some_and(|ts| ts.iter().any(|t| t["function"]["name"] == "agent"));
                if let Ok(mut b) = seen.lock() {
                    b.push((is_parent, body));
                }
                let q = if is_parent { &parent_q } else { &child_q };
                let reply = q
                    .lock()
                    .ok()
                    .and_then(|mut q| q.pop_front())
                    .unwrap_or_else(|| text("done"));
                let _ = sock.write_all(SSE_HEAD.as_bytes()).await;
                let _ = sock.write_all(reply.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });
    Ok((url, bodies))
}

fn no_skills(_: &Path) -> Scan {
    Scan::default()
}

fn make_cfg(url: String, cred_dir: PathBuf) -> Config {
    let provider = Provider {
        name: "fake".into(),
        wire: Wire::OpenaiChat,
        base_url: url,
        auth: Auth::None,
        headers: Vec::new(),
        models: vec![Model {
            id: "m1".into(),
            ..Model::default()
        }],
        reasoning: Reasoning::default(),
    };
    let mut cfg = Config::new(vec![provider], cred_dir);
    cfg.model = Some("fake/m1".into());
    cfg.skill_load = no_skills;
    cfg
}

async fn wait_turn(
    rx: &mut broadcast::Receiver<Signal>,
    sid: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            match rx.recv().await {
                Ok(Signal::Durable(e))
                    if e.aggregate_id == sid && e.kind == kind::TURN_FINISHED =>
                {
                    return Ok(());
                }
                Ok(_) => {}
                Err(e) => return Err(format!("bus error: {e}").into()),
            }
        }
    })
    .await?
}

fn git(dir: &Path, args: &[&str]) -> Result<(), Box<dyn std::error::Error>> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()?;
    if !out.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr)
        )
        .into());
    }
    Ok(())
}

fn last_user_text(body: &Value) -> String {
    body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .rfind(|m| m["role"] == "user")
        .and_then(|m| m["content"].as_str())
        .unwrap_or_default()
        .to_owned()
}

#[tokio::test]
async fn worktree_subagent_confines_writes_and_edits_before_and_after_restart() -> Test {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    let data = root.join("data");
    let repo = root.join("repo");
    std::fs::create_dir_all(&data)?;
    std::fs::create_dir_all(&repo)?;

    git(&repo, &["init", "-q"])?;
    let main_file = repo.join("main.txt");
    let main_new = repo.join("pwned.txt");
    let main_after_restart = repo.join("after_restart.txt");
    std::fs::write(&main_file, "original-main\n")?;
    git(&repo, &["add", "."])?;
    git(
        &repo,
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--no-verify",
            "-qm",
            "chore(test): init",
        ],
    )?;

    let parent_scripts = vec![
        calls(&[(
            "call_spawn",
            "agent",
            json!({
                "name": "writer",
                "description": "edit inside worktree",
                "prompt": "Update files",
                "workspace": "worktree"
            }),
        )]),
        text("parent finished"),
    ];
    let child_scripts = vec![
        // Step 1: read the main checkout file (allowed!), putting it in ctx.read too.
        calls(&[("c1", "read", json!({ "path": main_file }))]),
        // Step 2: attempt write & edit on absolute paths in the main checkout (both must be refused).
        calls(&[
            (
                "c2",
                "write",
                json!({ "path": main_new, "content": "escape\n" }),
            ),
            (
                "c3",
                "edit",
                json!({ "path": main_file, "old": "original-main", "new": "corrupted" }),
            ),
        ]),
        // Step 3: write a relative file inside the worktree (must succeed).
        calls(&[(
            "c4",
            "write",
            json!({ "path": "inside.txt", "content": "in-worktree\n" }),
        )]),
        // Step 4: finish.
        text("child finished"),
    ];

    let (url, seen) = serve_routed(parent_scripts, child_scripts).await?;
    let k = Kernel::open(&data, make_cfg(url, data.join("cred")))?;
    let mut rx = k.subscribe();
    let parent_sid = k
        .create(NewSession {
            title: "parent".into(),
            directory: repo.display().to_string(),
            ..NewSession::default()
        })
        .await?;

    k.prompt(&parent_sid, "p1", "spawn a worktree writer")
        .await?;
    wait_turn(&mut rx, &parent_sid).await?;

    let tasks = k.tasks(&parent_sid).await?;
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].status, "completed", "{tasks:?}");
    let child_sid = tasks[0].session_id.clone();
    let child_session = k
        .reader()
        .await?
        .sessions()?
        .val
        .into_iter()
        .find(|s| s.id == child_sid)
        .ok_or("child session not found")?;
    let wt_root = PathBuf::from(&child_session.directory).canonicalize()?;
    let wt_str = wt_root.display().to_string();

    // Check child's <plasma-state> advertised its worktree confinement.
    {
        let bodies = seen.lock().map_err(|_| "lock poisoned")?;
        let first_child_req = bodies
            .iter()
            .find(|(is_parent, _)| !*is_parent)
            .map(|(_, body)| body)
            .ok_or("no child request recorded")?;
        let user_text = last_user_text(first_child_req);
        assert!(
            user_text.contains(&format!("worktree=\"{wt_str}\"")),
            "child <plasma-state> should name its worktree: {user_text}"
        );
    }

    // Inspect child's tool parts to confirm read succeeded, main-checkout write/edit failed
    // with an error naming the worktree, and relative inside write succeeded.
    let msgs = k.reader().await?.messages(&child_sid)?.val;
    let tool_part = |call_id: &str| -> Option<&Value> {
        msgs.iter()
            .flat_map(|m| m.parts.iter())
            .find(|p| p.kind == "tool" && p.data["call_id"] == call_id)
            .map(|p| &p.data)
    };
    let read_part = tool_part("c1").ok_or("missing c1")?;
    assert_eq!(read_part["status"], "completed", "{read_part}");
    assert!(
        read_part["output"]
            .as_str()
            .is_some_and(|s| s.contains("original-main")),
        "{read_part}"
    );

    for cid in ["c2", "c3"] {
        let part = tool_part(cid).ok_or_else(|| format!("missing {cid}"))?;
        assert_eq!(part["status"], "error", "{cid}: {part}");
        let output = part["output"].as_str().unwrap_or_default();
        assert!(
            output.contains("write outside worktree") && output.contains(&wt_str),
            "{cid} error should name worktree {wt_str}: {output}"
        );
    }

    let write_inside = tool_part("c4").ok_or("missing c4")?;
    assert_eq!(write_inside["status"], "completed", "{write_inside}");

    // Main checkout is completely untouched; worktree got the relative write.
    assert_eq!(std::fs::read_to_string(&main_file)?, "original-main\n");
    assert!(!main_new.exists());
    assert_eq!(
        std::fs::read_to_string(wt_root.join("inside.txt"))?,
        "in-worktree\n"
    );

    // Shutdown and reopen Kernel on the same data directory: confinement MUST persist on resume.
    k.shutdown().await;

    let resumed_child_scripts = vec![
        calls(&[
            (
                "r1",
                "write",
                json!({ "path": main_after_restart, "content": "escaped-after-restart\n" }),
            ),
            (
                "r2",
                "write",
                json!({ "path": "resumed.txt", "content": "ok-after-restart\n" }),
            ),
        ]),
        text("resumed done"),
    ];
    let (url2, _) = serve_routed(Vec::new(), resumed_child_scripts).await?;
    let k2 = Kernel::open(&data, make_cfg(url2, data.join("cred")))?;
    let mut rx2 = k2.subscribe();
    k2.prompt(&child_sid, "resume-turn", "continue in worktree")
        .await?;
    wait_turn(&mut rx2, &child_sid).await?;

    let msgs2 = k2.reader().await?.messages(&child_sid)?.val;
    let tool_part2 = |call_id: &str| -> Option<&Value> {
        msgs2
            .iter()
            .flat_map(|m| m.parts.iter())
            .find(|p| p.kind == "tool" && p.data["call_id"] == call_id)
            .map(|p| &p.data)
    };
    let r1 = tool_part2("r1").ok_or("missing r1")?;
    assert_eq!(r1["status"], "error", "{r1}");
    let r1_out = r1["output"].as_str().unwrap_or_default();
    assert!(
        r1_out.contains("write outside worktree") && r1_out.contains(&wt_str),
        "post-restart error should name worktree {wt_str}: {r1_out}"
    );
    let r2 = tool_part2("r2").ok_or("missing r2")?;
    assert_eq!(r2["status"], "completed", "{r2}");

    assert!(!main_after_restart.exists());
    assert_eq!(
        std::fs::read_to_string(wt_root.join("resumed.txt"))?,
        "ok-after-restart\n"
    );

    k2.shutdown().await;
    Ok(())
}
