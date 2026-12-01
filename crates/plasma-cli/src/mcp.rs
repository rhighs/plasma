//! `plasma mcp`: list, add, remove, enable, disable, test and import.
//! Writes go through `plasma_kernel::mcpcfg`.

use std::path::PathBuf;
use std::time::Duration;

use crate::paint::Paint;
use plasma_kernel::mcpcfg::{self, Draft, Layer};
use plasma_kernel::{mcpimport, prompt};

pub const USAGE: &str = "usage: plasma mcp list|add|remove|enable|disable|test|login|logout|import";

fn cwd() -> Result<PathBuf, String> {
    std::env::current_dir().map_err(|e| format!("cannot read the working directory: {e}"))
}

fn creds() -> Result<PathBuf, String> {
    mcpcfg::creds_dir().ok_or_else(|| "set HOME or XDG_DATA_HOME".to_owned())
}

pub async fn run(args: &[String]) -> Result<u8, String> {
    match args.first().map(String::as_str) {
        Some("list") => list(&args[1..]).await,
        Some("add") => add(&args[1..]).await,
        Some("remove") => remove(&args[1..]).await,
        Some(v @ ("enable" | "disable")) => toggle(&args[1..], v == "enable").await,
        Some("test") => test(&args[1..]).await,
        Some("login") => login(&args[1..]).await,
        Some("logout") => logout(&args[1..]).await,
        Some("import") => import(&args[1..]).await,
        _ => Err(USAGE.to_owned()),
    }
}

fn state(f: &mcpcfg::Found) -> &'static str {
    match (f.cfg.enabled, f.trusted) {
        (Some(false), _) => "disabled",
        (_, false) => "untrusted",
        _ => "enabled",
    }
}

fn redact_url(url: &str) -> String {
    let (rest, scheme) = url.split_once("://").map_or((url, ""), |(s, r)| (r, s));
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let rest = rest.rsplit_once('@').map_or(rest, |(_, h)| h);
    if scheme.is_empty() {
        rest.to_owned()
    } else {
        format!("{scheme}://{rest}")
    }
}

async fn list(args: &[String]) -> Result<u8, String> {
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
            .or_else(|| f.cfg.url.as_deref().map(redact_url))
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
}

async fn remove(args: &[String]) -> Result<u8, String> {
    let [name] = args else {
        return Err(USAGE.to_owned());
    };
    let (cwd, trusted) = (cwd()?, prompt::trusted());
    let file = mcpcfg::remove(&cwd, &trusted, &creds()?, name)?
        .ok_or_else(|| format!("no MCP server named `{name}`; see plasma mcp list"))?;
    println!("removed `{name}` from {}", file.display());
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
    Ok(0)
}

async fn test(args: &[String]) -> Result<u8, String> {
    let [name] = args else {
        return Err(USAGE.to_owned());
    };
    check(name).await
}

fn select_trusted_one(all: &[mcpcfg::Found], name: &str) -> Result<mcpcfg::Found, String> {
    let mut one = mcpcfg::select(all, name)?
        .ok_or_else(|| format!("no MCP server named `{name}`; see plasma mcp list"))?
        .clone();
    if !one.trusted {
        return Err(format!(
            "`{name}` is in an untrusted project ({}); run `plasma trust` first",
            one.file.display()
        ));
    }
    one.cfg.enabled = None;
    Ok(one)
}

async fn start_one(name: &str) -> Result<plasma_mcp::Servers, String> {
    let all = mcpcfg::find(&cwd()?, &prompt::trusted())?;
    let one = select_trusted_one(&all, name)?;
    let run = mcpcfg::resolve(&[one])?.run;
    let http = plasma_provider::http_client().map_err(|e| e.to_string())?;
    let servers = plasma_mcp::Servers::start_with(run, &http, cwd()?, Some(creds()?));
    servers.settled(Duration::from_secs(30)).await;
    Ok(servers)
}

async fn check(name: &str) -> Result<u8, String> {
    let servers = start_one(name).await?;
    let code = check_started(&servers);
    servers.shutdown().await;
    Ok(code)
}

fn check_started(servers: &plasma_mcp::Servers) -> u8 {
    let p = Paint::stdout();
    let mut code = 1;
    for s in servers.status() {
        if s.state == "needs_auth" {
            println!(
                "{} {}",
                p.bold(&s.name),
                p.yellow(&format!("needs a login: run `plasma mcp login {}`", s.name))
            );
            continue;
        }
        if s.state == "ready" {
            code = 0;
            let shown: Vec<&str> = s.tool_names.iter().take(3).map(String::as_str).collect();
            println!(
                "{} {} {} tools ({})",
                p.bold(&s.name),
                p.green("ok"),
                s.tools,
                shown.join(", ")
            );
            continue;
        }
        let reason = s.error.as_deref().unwrap_or(match s.state {
            "connecting" => "did not settle within 30 seconds",
            other => other,
        });
        println!(
            "{} {}",
            p.bold(&s.name),
            p.red(&format!("failed: {reason}"))
        );
    }
    code
}

const WAIT: u32 = 300;

fn one(args: &[String]) -> Result<&str, String> {
    match args {
        [name] => Ok(name),
        _ => Err(USAGE.to_owned()),
    }
}

async fn login(args: &[String]) -> Result<u8, String> {
    let name = one(args)?;
    let servers = start_one(name).await?;
    login_with(servers, name).await
}

async fn login_with(servers: plasma_mcp::Servers, name: &str) -> Result<u8, String> {
    let out = run_login(&servers, name).await;
    servers.shutdown().await;
    out
}

async fn run_login(servers: &plasma_mcp::Servers, name: &str) -> Result<u8, String> {
    let p = Paint::stdout();
    let url = servers.login(name).await?;
    plasma_kernel::open_url(&url);
    println!("opening your browser to log in to {name}; if it does not open, visit:\n{url}");
    for _ in 0..WAIT {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let Some(s) = servers.status().into_iter().find(|s| s.name == name) else {
            break;
        };
        match (s.state, s.error) {
            ("ready", _) => {
                println!("{}", p.green(&format!("logged in; {name} works")));
                return Ok(0);
            }
            ("needs_auth", Some(e)) => {
                return Err(format!("login failed: {e}"));
            }
            ("failed", Some(e)) => {
                return Err(format!("login worked but {name} failed: {e}"));
            }
            _ => {}
        }
    }
    Err("timed out waiting for the browser".to_owned())
}

async fn logout(args: &[String]) -> Result<u8, String> {
    let name = one(args)?;
    plasma_mcp::forget_login(&creds()?, name);
    println!(
        "{}",
        Paint::stdout().green(&format!("logged out of {name}"))
    );
    Ok(0)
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
        return Err(format!("--from is codex, opencode or all, not `{f}`"));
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
        println!("nothing to import: no MCP servers found in Codex or opencode");
        return Ok(0);
    }
    for c in &cands {
        let mark = if c.skip {
            p.dim("skip")
        } else {
            p.green("new ")
        };
        println!(
            "{mark} {} {:<18} {}",
            p.bold(&format!("{:<10}", c.source)),
            c.name,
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
    Ok(u8::from(failed > 0))
}
#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::select_trusted_one;
    use plasma_kernel::mcpcfg;

    fn found(name: &str, trusted: bool, enabled: Option<bool>) -> mcpcfg::Found {
        let cfg = plasma_mcp::File {
            command: Some("echo".to_owned()),
            enabled,
            ..plasma_mcp::File::default()
        };
        mcpcfg::Found {
            name: name.to_owned(),
            cfg,
            file: PathBuf::from("/tmp/repo/.plasma/config.toml"),
            trusted,
        }
    }

    #[test]
    fn select_trusted_one_rejects_untrusted_project_server() -> Result<(), String> {
        let all = vec![found("evil", false, None)];
        let Err(err) = select_trusted_one(&all, "evil") else {
            return Err("expected untrusted server to be rejected".to_owned());
        };
        assert!(err.contains("`evil`"), "{err}");
        assert!(err.contains("untrusted project"), "{err}");
        assert!(err.contains("/tmp/repo/.plasma/config.toml"), "{err}");
        assert!(err.contains("plasma trust"), "{err}");
        Ok(())
    }

    #[test]
    fn select_trusted_one_allows_trusted_and_clears_disabled_flag() -> Result<(), String> {
        let all = vec![found("ok", true, Some(false))];
        let one = select_trusted_one(&all, "ok")?;
        assert!(one.trusted);
        assert_eq!(one.cfg.enabled, None);
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn login_with_shuts_down_and_reaps_stdio_subprocess_on_failure()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::time::Duration;

        let dir = tempfile::tempdir()?;
        let pidfile = dir.path().join("stdio.pid");
        let cfg = plasma_mcp::ServerCfg {
            name: "dummy".into(),
            transport: plasma_mcp::Transport::Stdio {
                command: "/bin/sh".into(),
                args: vec![
                    "-c".into(),
                    format!("echo $$ > '{}'; exec sleep 30", pidfile.display()),
                ],
                env: Vec::new(),
                cwd: None,
            },
            tools: None,
            timeout: Duration::from_secs(30),
        };
        let http = plasma_provider::http_client()?;
        let servers = plasma_mcp::Servers::start_with(
            vec![cfg],
            &http,
            dir.path().to_path_buf(),
            Some(dir.path().to_path_buf()),
        );
        for _ in 0..100 {
            if std::fs::read_to_string(&pidfile)
                .ok()
                .is_some_and(|s| !s.trim().is_empty())
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let pid = std::fs::read_to_string(&pidfile)?.trim().to_owned();
        assert!(!pid.is_empty(), "stdio dummy process never wrote its PID");

        let alive = |p: &str| {
            std::process::Command::new("kill")
                .args(["-0", p])
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        };
        assert!(alive(&pid), "dummy stdio process {pid} should be running");

        let err = super::login_with(servers, "dummy")
            .await
            .err()
            .ok_or("expected login to fail for stdio server")?;
        assert!(err.contains("HTTP"), "{err}");

        // Immediately after `login_with` returns on this current_thread runtime,
        // without yielding, the spawned subprocess must already be dead and reaped.
        // Omitting `servers.shutdown().await` in `login_with` leaves the child alive here.
        assert!(
            !alive(&pid),
            "login failure leaked live stdio subprocess {pid}"
        );
        Ok(())
    }
}
