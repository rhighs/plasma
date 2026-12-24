use std::path::PathBuf;
use std::time::Duration;

use crate::out::outln;
use crate::paint::Paint;
use plasma_kernel::mcpcfg::{self, Draft, Layer};

pub const USAGE: &str = "usage: plasma mcp list|add|remove|enable|disable|test|login|logout";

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
        _ => Err(USAGE.to_owned()),
    }
}

fn state(f: &mcpcfg::Found) -> &'static str {
    match f.cfg.enabled {
        Some(false) => "disabled",
        _ => "enabled",
    }
}

fn transport_label(f: &mcpcfg::Found) -> String {
    let mut cfg = f.cfg.clone();
    cfg.enabled = None;
    plasma_mcp::parse_with(&f.name, cfg, &|_| Some(String::new()), false)
        .ok()
        .flatten()
        .map(|s| s.transport.label())
        .or_else(|| {
            f.cfg.command.as_deref().map(|c| {
                plasma_mcp::Transport::Stdio {
                    command: c.to_owned(),
                    args: Vec::new(),
                    env: Vec::new(),
                    cwd: None,
                }
                .label()
            })
        })
        .or_else(|| {
            f.cfg.url.as_deref().map(|u| {
                plasma_mcp::Transport::Http {
                    url: u.to_owned(),
                    headers: Vec::new(),
                    oauth: None,
                }
                .label()
            })
        })
        .unwrap_or_default()
}

async fn list(args: &[String]) -> Result<u8, String> {
    let json = match args {
        [] => false,
        [a] if a == "--json" => true,
        _ => return Err(USAGE.to_owned()),
    };
    let all = mcpcfg::find(&cwd()?)?;
    if json {
        let rows: Vec<_> = all
            .iter()
            .map(|f| {
                serde_json::json!({
                    "name": f.name,
                    "state": state(f),
                    "transport": transport_label(f),
                    "file": f.file,
                })
            })
            .collect();
        outln!("{}", serde_json::Value::Array(rows));
        return Ok(0);
    }
    let p = Paint::stdout();
    if all.is_empty() {
        outln!("no MCP servers; plasma mcp add <name> --url <url>");
    }
    for f in &all {
        let st = format!("{:<9}", state(f));
        let st = match state(f) {
            "enabled" => p.green(&st),
            _ => p.dim(&st),
        };
        outln!(
            "{} {st} {}",
            p.bold(&format!("{:<18}", f.name)),
            p.dim(&transport_label(f))
        );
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
    if name.starts_with('-') {
        return Err(format!("missing server name before `{name}`\n{USAGE}"));
    }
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
    let cwd = cwd()?;
    let layer = layer.unwrap_or(Layer::Global);
    let file = mcpcfg::add(&cwd, &creds()?, &d, Some(layer), false)?;
    outln!("added `{name}` to {}", file.display());
    Ok(0)
}

async fn remove(args: &[String]) -> Result<u8, String> {
    let name = one(args)?;
    let cwd = cwd()?;
    let file = mcpcfg::remove(&cwd, &creds()?, name)?
        .ok_or_else(|| format!("no MCP server named `{name}`; see plasma mcp list"))?;
    outln!("removed `{name}` from {}", file.display());
    Ok(0)
}

async fn toggle(args: &[String], on: bool) -> Result<u8, String> {
    let name = one(args)?;
    if !mcpcfg::set_enabled(&cwd()?, name, on)? {
        return Err(format!("no MCP server named `{name}`; see plasma mcp list"));
    }
    outln!("{} `{name}`", if on { "enabled" } else { "disabled" });
    Ok(0)
}

async fn test(args: &[String]) -> Result<u8, String> {
    check(one(args)?).await
}

fn select_one(all: &[mcpcfg::Found], name: &str) -> Result<mcpcfg::Found, String> {
    let mut one = mcpcfg::select(all, name)?
        .ok_or_else(|| format!("no MCP server named `{name}`; see plasma mcp list"))?
        .clone();
    one.cfg.enabled = None;
    Ok(one)
}

async fn start_one(name: &str) -> Result<plasma_mcp::Servers, String> {
    let all = mcpcfg::find(&cwd()?)?;
    let one = select_one(&all, name)?;
    let run = mcpcfg::resolve(&[one])?.run;
    let http = plasma_provider::http_client().map_err(|e| e.to_string())?;
    let servers = plasma_mcp::Servers::start_with(run, &http, cwd()?, Some(creds()?));
    servers.settled(Duration::from_secs(30)).await;
    Ok(servers)
}

async fn check(name: &str) -> Result<u8, String> {
    let servers = start_one(name).await?;
    let status = servers.status();
    servers.shutdown().await;
    Ok(report(&status))
}

fn format_ready_tools(tools: usize, tool_names: &[String]) -> String {
    if tools == 0 || tool_names.is_empty() {
        return format!("{tools} tools");
    }
    let shown: Vec<&str> = tool_names.iter().take(3).map(String::as_str).collect();
    let more = if tools > shown.len() { ", ..." } else { "" };
    format!("{tools} tools ({}{more})", shown.join(", "))
}

fn report(status: &[plasma_mcp::Status]) -> u8 {
    let p = Paint::stdout();
    let mut code = 1;
    for s in status {
        if s.state == "needs_auth" {
            outln!(
                "{} {}",
                p.bold(&s.name),
                p.yellow(&format!("needs a login: run `plasma mcp login {}`", s.name))
            );
            continue;
        }
        if s.state == "ready" {
            code = 0;
            outln!(
                "{} {} {}",
                p.bold(&s.name),
                p.green("ok"),
                format_ready_tools(s.tools, &s.tool_names)
            );
            continue;
        }
        let reason = s.error.as_deref().unwrap_or(match s.state {
            "connecting" => "did not settle within 30 seconds",
            other => other,
        });
        outln!(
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
    outln!("opening your browser to log in to {name}; if it does not open, visit:\n{url}");
    for _ in 0..WAIT {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let Some(s) = servers.status().into_iter().find(|s| s.name == name) else {
            break;
        };
        match (s.state, s.error) {
            ("ready", _) => {
                outln!("{}", p.green(&format!("logged in; {name} works")));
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
    plasma_mcp::check_name(name)?;
    if !plasma_mcp::forget_login(&creds()?, name)? {
        return Err(format!("no saved login for {name}"));
    }
    outln!(
        "{}",
        Paint::stdout().green(&format!("logged out of {name}"))
    );
    Ok(0)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{format_ready_tools, select_one, transport_label};
    use plasma_kernel::mcpcfg;

    #[test]
    fn disabled_servers_use_transport_label_format() {
        let stdio = mcpcfg::Found {
            name: "local".into(),
            cfg: plasma_mcp::File {
                command: Some("/usr/local/bin/my-mcp".into()),
                enabled: Some(false),
                ..plasma_mcp::File::default()
            },
            file: PathBuf::from("/tmp/config.toml"),
        };
        assert_eq!(transport_label(&stdio), "stdio my-mcp");

        let http = mcpcfg::Found {
            name: "remote".into(),
            cfg: plasma_mcp::File {
                url: Some("https://user:secret@api.example.com:8443/mcp?token=1".into()),
                enabled: Some(false),
                ..plasma_mcp::File::default()
            },
            file: PathBuf::from("/tmp/config.toml"),
        };
        assert_eq!(transport_label(&http), "api.example.com:8443");
    }

    #[test]
    fn format_ready_tools_omits_empty_parens_and_marks_truncation() {
        assert_eq!(format_ready_tools(0, &[]), "0 tools");
        assert_eq!(format_ready_tools(1, &["ping".into()]), "1 tools (ping)");
        assert_eq!(
            format_ready_tools(3, &["a".into(), "b".into(), "c".into()]),
            "3 tools (a, b, c)"
        );
        assert_eq!(
            format_ready_tools(5, &["a".into(), "b".into(), "c".into(), "d".into()]),
            "5 tools (a, b, c, ...)"
        );
    }

    fn found(name: &str, enabled: Option<bool>) -> mcpcfg::Found {
        let cfg = plasma_mcp::File {
            command: Some("echo".to_owned()),
            enabled,
            ..plasma_mcp::File::default()
        };
        mcpcfg::Found {
            name: name.to_owned(),
            cfg,
            file: PathBuf::from("/tmp/repo/.plasma/config.toml"),
        }
    }

    #[test]
    fn select_one_clears_disabled_flag() -> Result<(), String> {
        let all = vec![found("ok", Some(false))];
        let one = select_one(&all, "ok")?;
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
            instructions: false,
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

        assert!(
            !alive(&pid),
            "login failure leaked live stdio subprocess {pid}"
        );
        Ok(())
    }
}
