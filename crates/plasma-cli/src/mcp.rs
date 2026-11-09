//! `plasma mcp`: list, add, remove, enable, disable, test, import and the
//! Endurance preset. Writes go through `plasma_kernel::mcpcfg`; a running
//! server picks them up at once.

use std::path::PathBuf;
use std::time::Duration;

use crate::paint::Paint;
use plasma_kernel::mcpcfg::{self, Draft, Layer};
use plasma_kernel::{mcpimport, prompt};

pub const USAGE: &str = "usage: plasma mcp list [--json]
       plasma mcp add <name> (--url <url> [--header 'Name: value']... |
                              --command <cmd> [--arg <a>]... [--env K=V]...)
                      [--global|--project] [--tools a,b] [--timeout-s <n>]
       plasma mcp remove|enable|disable|test <name>
       plasma mcp import [--from claude|codex|opencode|endurance|all] [--yes]
       plasma mcp endurance [--person]
a value is a ${VAR} reference, @file:PATH, or a literal kept in a private file";

fn cwd() -> Result<PathBuf, String> {
    std::env::current_dir().map_err(|e| format!("cannot read the working directory: {e}"))
}

fn creds() -> Result<PathBuf, String> {
    mcpcfg::creds_dir().ok_or_else(|| "set HOME or XDG_DATA_HOME".to_owned())
}

pub async fn run(args: &[String]) -> Result<u8, String> {
    match args.first().map(String::as_str) {
        Some("list") => list(&args[1..]),
        Some("add") => add(&args[1..]).await,
        Some("remove") => remove(&args[1..]).await,
        Some(v @ ("enable" | "disable")) => toggle(&args[1..], v == "enable").await,
        Some("test") => test(&args[1..]).await,
        Some("import") => import(&args[1..]).await,
        Some("endurance") => endurance(&args[1..]).await,
        _ => Err(USAGE.to_owned()),
    }
}

async fn live() {
    let p = Paint::stdout();
    let Ok(paths) = crate::Paths::get() else {
        return;
    };
    let Some(reg) = crate::daemon::read(&paths.registration()) else {
        return;
    };
    if reg.pid.is_some_and(|p| !crate::daemon::alive(p)) {
        return;
    }
    let Ok(ep) = plasma_protocol::Endpoint::parse(&reg.url) else {
        return;
    };
    let Ok(client) = plasma_protocol::Client::new(ep.with_password(reg.password)) else {
        return;
    };
    match client
        .with_timeout(Duration::from_secs(30))
        .reload_location()
        .await
    {
        Ok(()) => println!("{}", p.green("applied to the running server")),
        Err(e) => println!(
            "{}",
            p.yellow(&format!("the running server did not apply it: {e}"))
        ),
    }
}

fn state(f: &mcpcfg::Found) -> &'static str {
    match (f.cfg.enabled, f.trusted) {
        (Some(false), _) => "disabled",
        (_, false) => "untrusted",
        _ => "enabled",
    }
}

fn list(args: &[String]) -> Result<u8, String> {
    let json = match args {
        [] => false,
        [a] if a == "--json" => true,
        _ => return Err(USAGE.to_owned()),
    };
    let all = mcpcfg::find(&cwd()?, &prompt::trusted())?;
    let label = |f: &mcpcfg::Found| {
        plasma_mcp::parse_with(&f.name, f.cfg.clone(), &|_| Some(String::new()), false)
            .ok()
            .flatten()
            .map(|s| s.transport.label())
            .or_else(|| f.cfg.command.as_ref().map(|c| format!("stdio {c}")))
            .or_else(|| f.cfg.url.as_deref().map(plasma_kernel::bindings::redact))
            .unwrap_or_default()
    };
    if json {
        let rows: Vec<_> = all
            .iter()
            .map(|f| serde_json::json!({ "name": f.name, "state": state(f), "transport": label(f), "file": f.file }))
            .collect();
        println!("{}", serde_json::Value::Array(rows));
        return Ok(0);
    }
    let p = Paint::stdout();
    if all.is_empty() {
        println!("no MCP servers; plasma mcp add <name> --url <url>, or plasma mcp import");
    }
    for f in &all {
        let st = format!("{:<9}", state(f));
        let st = match state(f) {
            "enabled" => p.green(&st),
            "untrusted" => p.yellow(&st),
            _ => p.dim(&st),
        };
        println!(
            "{} {st} {}",
            p.bold(&format!("{:<18}", f.name)),
            p.dim(&label(f))
        );
        if !f.trusted && f.cfg.enabled != Some(false) {
            println!(
                "{:<18} {}",
                "",
                p.yellow(&format!(
                    "in {}: run `plasma trust` to apply it",
                    f.file.display()
                ))
            );
        }
    }
    Ok(0)
}

fn pair(s: &str, sep: char) -> Result<(String, String), String> {
    s.split_once(sep)
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .ok_or_else(|| format!("`{s}` needs the form NAME{sep}value"))
}

async fn add(args: &[String]) -> Result<u8, String> {
    let mut it = args.iter();
    let name = it.next().ok_or(USAGE)?;
    let mut d = Draft {
        name: name.clone(),
        ..Draft::default()
    };
    let mut layer = None;
    while let Some(a) = it.next() {
        let mut val = |w: &str| it.next().cloned().ok_or(format!("{w} needs a value"));
        match a.as_str() {
            "--url" => d.url = Some(val("--url")?),
            "--header" => d.headers.push(pair(&val("--header")?, ':')?),
            "--command" => d.command = Some(val("--command")?),
            "--arg" => d.args.push(val("--arg")?),
            "--env" => d.env.push(pair(&val("--env")?, '=')?),
            "--tools" => {
                d.tools = Some(
                    val("--tools")?
                        .split(',')
                        .map(|t| t.trim().to_owned())
                        .filter(|t| !t.is_empty())
                        .collect(),
                )
            }
            "--timeout-s" => {
                d.timeout_s = Some(
                    val("--timeout-s")?
                        .parse()
                        .map_err(|_| "--timeout-s is a number of seconds".to_owned())?,
                )
            }
            "--global" => layer = Some(Layer::Global),
            "--project" => layer = Some(Layer::Project),
            o => return Err(format!("unknown argument `{o}`\n{USAGE}")),
        }
    }
    if d.url.is_none() == d.command.is_none() {
        return Err(format!("set --url or --command\n{USAGE}"));
    }
    let (cwd, trusted) = (cwd()?, prompt::trusted());
    let layer = layer.unwrap_or(Layer::Global);
    let file = mcpcfg::add(&cwd, &trusted, &creds()?, &d, Some(layer), false)?;
    done(
        &format!("added `{name}` to {}", file.display()),
        layer,
        &cwd,
        &trusted,
    )
    .await;
    Ok(0)
}

async fn done(msg: &str, layer: Layer, cwd: &std::path::Path, trusted: &[PathBuf]) {
    let p = Paint::stdout();
    println!("{msg}");
    if layer == Layer::Project && !trusted.contains(&prompt::root(cwd)) {
        println!(
            "{}",
            p.yellow("this project is not trusted yet: run `plasma trust` so the server runs")
        );
    }
    live().await;
}

async fn remove(args: &[String]) -> Result<u8, String> {
    let [name] = args else {
        return Err(USAGE.to_owned());
    };
    let (cwd, trusted) = (cwd()?, prompt::trusted());
    let file = mcpcfg::remove(&cwd, &trusted, &creds()?, name)?
        .ok_or_else(|| format!("no MCP server named `{name}`; see plasma mcp list"))?;
    println!("removed `{name}` from {}", file.display());
    live().await;
    Ok(0)
}

async fn toggle(args: &[String], on: bool) -> Result<u8, String> {
    let [name] = args else {
        return Err(USAGE.to_owned());
    };
    if !mcpcfg::set_enabled(&cwd()?, &prompt::trusted(), name, on)? {
        return Err(format!("no MCP server named `{name}`; see plasma mcp list"));
    }
    println!("{} `{name}`", if on { "enabled" } else { "disabled" });
    live().await;
    Ok(0)
}

async fn test(args: &[String]) -> Result<u8, String> {
    let [name] = args else {
        return Err(USAGE.to_owned());
    };
    check(name).await
}

async fn check(name: &str) -> Result<u8, String> {
    let all = mcpcfg::find(&cwd()?, &prompt::trusted())?;
    let one: Vec<_> = all
        .into_iter()
        .filter(|f| f.name == name)
        .map(|mut f| {
            f.trusted = true;
            f.cfg.enabled = None;
            f
        })
        .collect();
    if one.is_empty() {
        return Err(format!("no MCP server named `{name}`; see plasma mcp list"));
    }
    let run = mcpcfg::resolve(&one)?.run;
    let http = plasma_provider::http_client().map_err(|e| e.to_string())?;
    let servers = plasma_mcp::Servers::start(run, &http, cwd()?);
    servers.settled(Duration::from_secs(30)).await;
    let p = Paint::stdout();
    let mut code = 1;
    for s in servers.status() {
        match s.error {
            Some(e) => println!("{} {}", p.bold(&s.name), p.red(&format!("failed: {e}"))),
            None => {
                code = 0;
                let shown: Vec<&str> = s.tool_names.iter().take(3).map(String::as_str).collect();
                println!(
                    "{} {} {} tools ({})",
                    p.bold(&s.name),
                    p.green("ok"),
                    s.tools,
                    shown.join(", ")
                );
            }
        }
    }
    servers.shutdown().await;
    Ok(code)
}

async fn import(args: &[String]) -> Result<u8, String> {
    let mut from: Option<String> = None;
    let mut yes = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--yes" | "-y" => yes = true,
            "--from" => from = Some(it.next().ok_or("--from needs a source")?.clone()),
            o => return Err(format!("unknown argument `{o}`\n{USAGE}")),
        }
    }
    if let Some(f) = from.as_deref()
        && f != "all"
        && !mcpimport::SOURCES.contains(&f)
    {
        return Err(format!(
            "--from is claude, codex, opencode, endurance or all, not `{f}`"
        ));
    }
    let (cwd, trusted) = (cwd()?, prompt::trusted());
    let have: Vec<String> = mcpcfg::find(&cwd, &trusted)?
        .into_iter()
        .map(|f| f.name)
        .collect();
    let cands: Vec<_> = mcpimport::candidates(&cwd, &have)
        .into_iter()
        .filter(|c| from.as_deref().is_none_or(|f| f == "all" || f == c.source))
        .collect();
    let p = Paint::stdout();
    if cands.is_empty() {
        println!(
            "nothing to import: no MCP servers found in Claude Code, Codex, opencode or Endurance"
        );
        return Ok(0);
    }
    for c in &cands {
        let mark = if c.skip {
            p.dim("skip")
        } else {
            p.green("new ")
        };
        println!(
            "{mark} {} {} {}",
            p.bold(&format!("{:<10}", c.source)),
            format!("{:<18}", c.name),
            p.dim(c.note.as_deref().unwrap_or(""))
        );
    }
    if !yes {
        println!("run again with --yes to import the new ones");
        return Ok(0);
    }
    let ids: Vec<String> = cands
        .iter()
        .filter(|c| !c.skip)
        .map(|c| c.id.clone())
        .collect();
    if ids.is_empty() {
        return Ok(0);
    }
    let mut failed = 0;
    for (id, res) in mcpimport::import(&cwd, &trusted, &creds()?, &ids)? {
        match res {
            Ok(()) => println!("imported {id}"),
            Err(e) => {
                failed += 1;
                println!("{}", p.yellow(&format!("skipped {id}: {e}")));
            }
        }
    }
    live().await;
    Ok(u8::from(failed > 0))
}

async fn endurance(args: &[String]) -> Result<u8, String> {
    let person = match args {
        [] => false,
        [a] if a == "--person" => true,
        _ => return Err(USAGE.to_owned()),
    };
    let d = mcpimport::endurance_draft(person)?;
    let (cwd, trusted) = (cwd()?, prompt::trusted());
    let file = mcpcfg::add(&cwd, &trusted, &creds()?, &d, Some(Layer::Global), true)?;
    println!("wrote `endurance` to {}", file.display());
    live().await;
    check("endurance").await
}
