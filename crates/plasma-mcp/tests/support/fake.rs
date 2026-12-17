use std::io::{BufRead, Write};

use serde_json::Value;

#[path = "logic.rs"]
mod logic;

fn main() {
    let env: Value = std::env::var("FAKE_MCP")
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    if std::env::args().nth(1).as_deref() == Some("--sleep") {
        std::thread::sleep(std::time::Duration::from_secs(300));
        return;
    }
    let _child = env["child_pid_file"].as_str().and_then(|path| {
        let child = std::process::Command::new(std::env::current_exe().ok()?)
            .arg("--sleep")
            .spawn()
            .ok()?;
        std::fs::write(path, child.id().to_string()).ok()?;
        Some(child)
    });
    let mut sc = logic::Scenario {
        version: env["version"].as_str().map(str::to_owned),
        page: env["page"].as_u64().map_or(0, |n| n as usize),
        count: env["count"].as_u64().map_or(0, |n| n as usize),
        dup: env["dup"].as_bool().unwrap_or(false),
        modern: env["modern"].as_bool().unwrap_or(false),
        versions: env["versions"].as_array().map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        }),
        mirror: env["mirror"].as_bool().unwrap_or(false),
        bad_mirror: env["bad_mirror"].as_bool().unwrap_or(false),
        listen_id: None,
        instructions: env["instructions"].as_str().map(str::to_owned),
        links: env["links"].as_bool().unwrap_or(false),
    };
    if let Some(path) = env["reqlog"].as_str()
        && let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
    {
        let _ = writeln!(f, "{{\"started\":{}}}", std::process::id());
    }
    if let Some(ms) = env["start_ms"].as_u64() {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
    let stdout = std::io::stdout();
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if msg.get("method").is_none() {
            continue;
        }
        if let Some(path) = env["reqlog"].as_str()
            && let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
        {
            let _ = writeln!(f, "{line}");
        }
        let out = logic::handle(&mut sc, &msg);
        if out.delay_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis(out.delay_ms));
        }
        if out.exit {
            std::process::exit(3);
        }
        let mut w = stdout.lock();
        for m in out.send {
            let _ = writeln!(w, "{m}");
        }
        let _ = w.flush();
    }
}
