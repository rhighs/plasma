mod common;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use plasma_kernel::{Kernel, NewSession};
use serde_json::json;
use tokio::sync::Barrier;

type Test = Result<(), Box<dyn std::error::Error>>;

fn spawn_calls(n: usize) -> String {
    let calls: Vec<_> = (0..n)
        .map(|i| {
            (
                format!("call_{i}"),
                "agent",
                json!({
                    "description": format!("child {i}"),
                    "prompt": format!("work {i}"),
                    "run_in_background": true,
                }),
            )
        })
        .collect();
    let refs: Vec<(&str, &str, serde_json::Value)> = calls
        .iter()
        .map(|(id, name, args)| (id.as_str(), *name, args.clone()))
        .collect();
    common::sse_calls(&refs)
}

fn cpu() -> Duration {
    let pid = std::process::id().to_string();
    let out = std::process::Command::new("ps")
        .args(["-o", "cputime=", "-p", &pid])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default();
    let secs = out
        .split(':')
        .filter_map(|p| p.parse::<f64>().ok())
        .fold(0.0, |acc, p| acc * 60.0 + p);
    Duration::from_secs_f64(secs)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "load test; run under a low `ulimit -n`"]
async fn a_swarm_settles_every_child_under_descriptor_pressure() -> Test {
    let n: usize = std::env::var("PLASMA_SWARM")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(200);
    let tmp = tempfile::tempdir()?;
    let (data, work) = (tmp.path().join("data"), tmp.path().join("work"));
    std::fs::create_dir_all(&work)?;
    let spawned = Arc::new(AtomicBool::new(false));
    let together = Arc::new(Barrier::new(n));
    let srv = common::Server::spawn(move |mut sock| {
        let spawned = Arc::clone(&spawned);
        let together = Arc::clone(&together);
        async move {
            let Ok(body) = common::read_json(&mut sock).await else {
                return;
            };
            let reply = if common::is_lead(&body) && !spawned.swap(true, Ordering::SeqCst) {
                spawn_calls(n)
            } else if common::is_lead(&body) {
                common::sse_text("noted")
            } else {
                let _ = tokio::time::timeout(Duration::from_secs(10), together.wait()).await;
                common::sse_text("done")
            };
            let _ = common::write_sse(&mut sock, &reply).await;
        }
    })
    .await?;
    let mut cfg = common::cfg(&data, &srv.url);
    cfg.skill_load = common::no_skills;
    let k = Kernel::open(&data, cfg)?;
    let sid = k
        .create(NewSession {
            title: "swarm".into(),
            directory: work.display().to_string(),
            ..NewSession::default()
        })
        .await?;
    let (stop, peak) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicUsize::new(0)),
    );
    let sampler = {
        let (stop, peak) = (Arc::clone(&stop), Arc::clone(&peak));
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let open = std::fs::read_dir("/dev/fd").map_or(0, Iterator::count);
                peak.fetch_max(open, Ordering::Relaxed);
                std::thread::sleep(Duration::from_millis(1));
            }
        })
    };
    let (started, cpu0) = (Instant::now(), cpu());
    k.prompt(&sid, "r1", "start the swarm").await?;
    let deadline = started + Duration::from_secs(180);
    let tasks = loop {
        let tasks = k.tasks(&sid).await?;
        if (tasks.len() == n && tasks.iter().all(plasma_kernel::Task::done))
            || Instant::now() > deadline
        {
            break tasks;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let mut by_status: BTreeMap<&str, usize> = BTreeMap::new();
    let mut errors: BTreeMap<String, usize> = BTreeMap::new();
    for t in &tasks {
        *by_status.entry(t.status.as_str()).or_default() += 1;
        if let Some(e) = &t.error {
            *errors.entry(e.chars().take(80).collect()).or_default() += 1;
        }
    }
    let running = k
        .reader()
        .await?
        .sessions()?
        .val
        .iter()
        .filter(|s| s.parent_id.is_some() && s.status == "running")
        .count();
    let cpu = cpu().saturating_sub(cpu0);
    stop.store(true, Ordering::Relaxed);
    sampler.join().map_err(|_| "sampler panicked")?;
    println!(
        "children {n}: {} tasks in {:?}, by status {by_status:?}, sessions still running {running}, peak descriptors {}, cpu {cpu:?} ({:.1} ms per child)",
        tasks.len(),
        started.elapsed(),
        peak.load(Ordering::Relaxed),
        cpu.as_secs_f64() * 1000.0 / n as f64
    );
    for (e, c) in &errors {
        println!("  {c} x {e}");
    }
    k.shutdown().await;
    assert!(
        tasks.iter().all(plasma_kernel::Task::done) && running == 0,
        "tasks left running"
    );
    Ok(())
}
