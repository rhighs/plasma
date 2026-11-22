use std::time::Duration;

use crate::paint::Paint;
use plasma_protocol::{
    Client, Endpoint, LocationRef, PromptRequest, SessionCreateRequest, StemInfo, StemPatch,
    StemRun,
};

pub const USAGE: &str = "usage: plasma stem list|new|run|logs|pause|resume|edit|rm";

async fn client(timeout: Duration) -> Result<Client, String> {
    let (url, password) = crate::daemon::connect().await?;
    Client::new(
        Endpoint::parse(&url)
            .map_err(|e| e.to_string())?
            .with_password(password),
    )
    .map(|c| c.with_timeout(timeout))
    .map_err(|e| e.to_string())
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0))
}

fn span(ms: i64) -> String {
    let s = ms.abs() / 1000;
    let (v, u) = match s {
        0..=59 => (s, "s"),
        60..=3599 => (s / 60, "m"),
        3600..=86_399 => (s / 3600, "h"),
        _ => (s / 86_400, "d"),
    };
    format!("{v}{u}")
}

pub fn ago(at: i64) -> String {
    format!("{} ago", span(now() - at))
}

pub fn inn(at: i64) -> String {
    format!("in {}", span(at - now()))
}

pub fn last_text(r: &StemRun) -> String {
    match r.status.as_str() {
        "skipped" => format!("skipped {}", ago(r.started)),
        _ if r.running => format!("running since {}", ago(r.started)),
        s => format!("{s} {}", ago(r.started)),
    }
}

pub async fn run(args: &[String]) -> Result<u8, String> {
    match args.first().map(String::as_str) {
        Some("list") => list(&args[1..]).await,
        Some("new") => new().await,
        Some("run") => run_one(name(args)?).await,
        Some("logs") => logs(name(args)?).await,
        Some("pause") => set(name(args)?, false).await,
        Some("resume") => set(name(args)?, true).await,
        Some("edit") => edit(name(args)?).await,
        Some("rm") => rm(name(args)?, args.iter().any(|a| a == "-y")).await,
        _ => Err(USAGE.to_owned()),
    }
}

fn name(args: &[String]) -> Result<&str, String> {
    args.get(1)
        .map(String::as_str)
        .filter(|n| !n.starts_with('-'))
        .ok_or_else(|| USAGE.to_owned())
}

async fn all(c: &Client) -> Result<Vec<StemInfo>, String> {
    c.stems(None).await.map_err(|e| e.to_string())
}

async fn find(c: &Client, name: &str) -> Result<StemInfo, String> {
    all(c)
        .await?
        .into_iter()
        .find(|s| s.name == name)
        .ok_or_else(|| format!("no stem named {name}; plasma stem list"))
}

async fn list(args: &[String]) -> Result<u8, String> {
    let json = match args {
        [] => false,
        [a] if a == "--json" => true,
        _ => return Err(USAGE.to_owned()),
    };
    let stems = all(&client(Duration::from_secs(10)).await?).await?;
    if json {
        let rows: Vec<_> = stems
            .iter()
            .map(|s| {
                serde_json::json!({
                    "name": s.name, "enabled": s.enabled, "schedule": s.schedule, "next": s.next,
                    "file": s.file, "error": s.error,
                    "last": s.last.as_ref().map(|r| serde_json::json!({ "sessionID": r.session_id, "status": r.status, "started": r.started })),
                })
            })
            .collect();
        println!("{}", serde_json::Value::Array(rows));
        return Ok(0);
    }
    let p = Paint::stdout();
    if stems.is_empty() {
        println!("no stems; plasma stem new");
    }
    for s in &stems {
        let state = match (&s.error, s.enabled) {
            (Some(_), _) => p.red("error  "),
            (None, true) => p.green("enabled"),
            (None, false) => p.dim("paused "),
        };
        let next = s.next.map_or_else(|| "-".to_owned(), inn);
        let last = s
            .last
            .as_ref()
            .map_or_else(|| "never run".to_owned(), last_text);
        let when = s
            .schedule
            .clone()
            .or_else(|| (!s.triggers.is_empty()).then(|| s.triggers.join("+")))
            .unwrap_or_else(|| "manual".to_owned());
        println!(
            "{} {state} {} {} {}",
            p.bold(&format!("{:<18}", s.name)),
            format_args!("{when:<14}"),
            format_args!("{next:<10}"),
            p.dim(&last)
        );
        if let Some(e) = &s.error {
            println!("{:<18} {}", "", p.red(e));
        }
    }
    Ok(0)
}

async fn new() -> Result<u8, String> {
    let c = client(Duration::from_secs(30)).await?;
    let dir = std::env::current_dir().map_err(|e| e.to_string())?;
    let info = c
        .create_session(&SessionCreateRequest {
            location: Some(LocationRef {
                directory: dir.display().to_string(),
            }),
            agent: Some("stem".to_owned()),
            model: None,
        })
        .await
        .map_err(|e| e.to_string())?;
    c.prompt(
        &info.id,
        &PromptRequest {
            text: "I want to create a stem.".to_owned(),
            files: Vec::new(),
            id: None,
            delivery: None,
        },
    )
    .await
    .map_err(|e| e.to_string())?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let st = std::process::Command::new(exe)
        .args(["-s", &info.id])
        .status()
        .map_err(|e| e.to_string())?;
    Ok(u8::try_from(st.code().unwrap_or(1)).unwrap_or(1))
}

async fn run_one(name: &str) -> Result<u8, String> {
    let c = client(Duration::from_secs(60)).await?;
    let started = c.stem_run(name, None).await.map_err(|e| e.to_string())?;
    println!("started {name}: plasma -s {}", started.session_id);
    Ok(0)
}

async fn logs(name: &str) -> Result<u8, String> {
    let c = client(Duration::from_secs(10)).await?;
    find(&c, name).await?;
    let runs = c.stem_runs(name, None).await.map_err(|e| e.to_string())?;
    let p = Paint::stdout();
    if runs.is_empty() {
        println!("{name} has not run yet");
    }
    for r in &runs {
        let when = format!("{:<9}", ago(r.started));
        let line = format!(
            "{} {:<9} {}",
            r.trigger,
            last_text(r),
            r.session_id.as_deref().unwrap_or("")
        );
        println!("{} {}", p.dim(&when), line.trim_end());
        if let Some(reason) = &r.reason {
            println!("{:<9} {}", "", p.yellow(reason));
        }
    }
    if let Some(id) = runs.iter().find_map(|r| r.session_id.as_deref()) {
        println!("{}", p.dim(&format!("open the latest: plasma -s {id}")));
    }
    Ok(0)
}

async fn set(name: &str, on: bool) -> Result<u8, String> {
    let c = client(Duration::from_secs(10)).await?;
    c.stem_set(
        name,
        &StemPatch {
            enabled: Some(on),
            model: None,
        },
        None,
    )
    .await
    .map_err(|e| e.to_string())?;
    println!("{name} {}", if on { "resumed" } else { "paused" });
    Ok(0)
}

async fn edit(name: &str) -> Result<u8, String> {
    let c = client(Duration::from_secs(10)).await?;
    let s = find(&c, name).await?;
    let editor = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .unwrap_or_else(|_| if cfg!(windows) { "notepad" } else { "vi" }.to_owned());
    let mut cmd = if cfg!(windows) {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", &editor]);
        c
    } else {
        let mut c = std::process::Command::new("sh");
        c.args(["-c", "exec $0 \"$1\"", &editor]);
        c
    };
    let st = cmd.arg(&s.file).status().map_err(|e| e.to_string())?;
    Ok(u8::try_from(st.code().unwrap_or(1)).unwrap_or(1))
}

async fn rm(name: &str, yes: bool) -> Result<u8, String> {
    let c = client(Duration::from_secs(10)).await?;
    find(&c, name).await?;
    if !yes {
        eprint!("delete stem {name} and its memory? [y/N] ");
        let mut line = String::new();
        std::io::stdin()
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        if !line.trim().eq_ignore_ascii_case("y") {
            println!("kept");
            return Ok(1);
        }
    }
    c.stem_remove(name, None).await.map_err(|e| e.to_string())?;
    println!("removed {name}");
    Ok(0)
}
