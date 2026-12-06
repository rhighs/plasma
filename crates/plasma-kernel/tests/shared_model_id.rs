mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use plasma_kernel::{Config, Kernel, NewSession, Signal, kind};
use plasma_provider::{Provider, Wire};
use serde_json::json;

type Test = Result<(), Box<dyn std::error::Error>>;
type Routes = Arc<Mutex<Vec<String>>>;

async fn serve(delegate: bool) -> std::io::Result<(common::Server, Routes)> {
    let routes: Routes = Arc::default();
    let seen = Arc::clone(&routes);
    let srv = common::Server::spawn(move |mut socket| {
        let seen = Arc::clone(&seen);
        async move {
            let Ok(req) = common::read_http(&mut socket).await else {
                return;
            };
            let Ok(body) = req.json() else {
                return;
            };
            let provider = req.route.split('/').nth(1).unwrap_or_default().to_owned();
            if let Ok(mut r) = seen.lock() {
                r.push(format!(
                    "{provider} {}",
                    body["model"].as_str().unwrap_or("?")
                ));
            }
            let last = body["messages"]
                .as_array()
                .and_then(|m| m.last())
                .cloned()
                .unwrap_or_default();
            let res = if delegate
                && last["content"]
                    .as_str()
                    .is_some_and(|s| s == "delegate" || s.starts_with("delegate\n<plasma-state "))
            {
                common::sse_call(
                    "call_kid",
                    "agent",
                    &json!({"description": "kid", "prompt": "child work"}),
                )
            } else {
                common::sse_text("ok")
            };
            let _ = common::write_sse(&mut socket, &res).await;
        }
    })
    .await?;
    Ok((srv, routes))
}

fn provider(name: &str, addr: std::net::SocketAddr) -> Provider {
    let mut p = common::provider_no_discovery(name, &format!("http://{addr}/{name}/v1"), "gpt-5.5");
    p.models[0].wire = Some(Wire::OpenaiChat);
    p
}

fn config(tmp: &std::path::Path, addr: std::net::SocketAddr) -> Config {
    let mut cfg = Config::new(
        vec![provider("chatgpt", addr), provider("gateway", addr)],
        tmp.join("cred"),
    );
    cfg.model = Some("chatgpt/gpt-5.5".into());
    cfg
}

async fn finished(k: &Kernel, sid: &str, turns: usize) -> Test {
    let mut signals = k.subscribe();
    let mut done = 0;
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Signal::Durable(e) = signals.recv().await?
                && e.aggregate_id == sid
                && e.kind == kind::TURN_FINISHED
            {
                done += 1;
                if done == turns {
                    return Ok::<(), tokio::sync::broadcast::error::RecvError>(());
                }
            }
        }
    })
    .await??;
    Ok(())
}

async fn turn(k: &Kernel, sid: &str, id: &str, text: &str) -> Test {
    let wait = finished(k, sid, 1);
    k.prompt(sid, id, text).await?;
    wait.await
}

fn seen(routes: &Routes) -> Vec<String> {
    routes.lock().map(|r| r.clone()).unwrap_or_default()
}

#[tokio::test]
async fn the_picked_provider_gets_the_requests_and_keeps_them_across_a_restart() -> Test {
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    let (srv, routes) = serve(false).await?;
    let addr = srv.addr;

    let k = Kernel::open(&data, config(tmp.path(), addr))?;
    let sid = k
        .create(NewSession {
            title: "pick".into(),
            directory: work.display().to_string(),
            ..NewSession::default()
        })
        .await?;
    let (_, chosen) = k
        .select_model_for(Some(&sid), Some("gateway/gpt-5.5"), None)
        .await?;
    assert!(chosen.is_some_and(|m| m.starts_with("gateway/gpt-5.5")));
    turn(&k, &sid, "r1", "one").await?;
    assert_eq!(seen(&routes), ["gateway gpt-5.5"]);
    k.shutdown().await;

    let k = Kernel::open(&data, config(tmp.path(), addr))?;
    let stored = k.reader().await?.session(&sid)?.val.and_then(|s| s.model);
    assert!(stored.is_some_and(|m| m.starts_with("gateway/gpt-5.5")));
    assert!(
        k.model_selection()?
            .1
            .is_some_and(|m| m.starts_with("gateway/gpt-5.5"))
    );
    turn(&k, &sid, "r2", "two").await?;
    let fresh = k
        .create(NewSession {
            title: "fresh".into(),
            directory: work.display().to_string(),
            ..NewSession::default()
        })
        .await?;
    turn(&k, &fresh, "r3", "three").await?;
    assert_eq!(seen(&routes), ["gateway gpt-5.5"; 3]);
    k.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn a_child_runs_on_its_parents_provider() -> Test {
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    let (srv, routes) = serve(true).await?;
    let addr = srv.addr;

    let k = Kernel::open(&data, config(tmp.path(), addr))?;
    let sid = k
        .create(NewSession {
            title: "parent".into(),
            directory: work.display().to_string(),
            model: Some("gateway/gpt-5.5".into()),
            ..NewSession::default()
        })
        .await?;
    turn(&k, &sid, "r1", "delegate").await?;
    let routes = seen(&routes);
    assert!(routes.len() >= 3, "{routes:?}");
    assert!(routes.iter().all(|r| r == "gateway gpt-5.5"), "{routes:?}");
    k.shutdown().await;
    Ok(())
}
