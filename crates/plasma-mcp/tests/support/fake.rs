//! A scripted MCP server over stdio for the tests: `FAKE_MCP` is a JSON
//! object with `version`, `page`, `roots_probe` and `no_tools_cap`.
use std::io::{BufRead, Write};

use serde_json::Value;

#[path = "logic.rs"]
mod logic;

fn main() {
    let env: Value = std::env::var("FAKE_MCP")
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    let mut sc = logic::Scenario {
        version: env["version"].as_str().map(str::to_owned),
        page: env["page"].as_u64().map_or(0, |n| n as usize),
        roots_probe: env["roots_probe"].as_bool().unwrap_or(false),
        no_tools_cap: env["no_tools_cap"].as_bool().unwrap_or(false),
        count: 0,
        dup: env["dup"].as_bool().unwrap_or(false),
    };
    let stdout = std::io::stdout();
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if msg.get("method").is_none() {
            if let Some(path) = env["log"].as_str()
                && let Ok(mut f) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
            {
                let _ = writeln!(f, "{line}");
            }
            continue;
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
