//! `plasma aclp`: list, add, remove, enable, disable and test ACLP servers.

use std::path::PathBuf;

use crate::paint::Paint;
use plasma_kernel::bindings::{self, Entry, Found, Handshake};
use plasma_kernel::{Binding, Delivery, OnError, prompt};

pub const USAGE: &str = "usage: plasma aclp list [--json]
       plasma aclp add <name> <url> [--event <e>]... [--delivery request|notification]
                       [--deadline-ms <n>] [--on-error allow|deny]
                       [--token-env <VAR> | --token-file <path>]
                       [--global]
       plasma aclp endurance [--person]
       plasma aclp remove|enable|disable|test <name>";

fn found() -> Result<(PathBuf, Vec<Found>), String> {
    let cwd =
        std::env::current_dir().map_err(|e| format!("cannot read the working directory: {e}"))?;
    let all = bindings::find(&cwd, &prompt::trusted())?;
    Ok((cwd, all))
}

fn one<'a>(all: &'a [Found], name: &str) -> Result<&'a Found, String> {
    all.iter()
        .find(|f| f.entry.name == name)
        .ok_or_else(|| format!("no ACLP server named `{name}`; see plasma aclp list"))
}

fn binding(f: &Found) -> Result<Binding, String> {
    let mut one = f.clone();
    one.entry.enabled = true;
    one.trusted = true;
    bindings::resolve(&[one], |v| std::env::var(v).ok())?
        .pop()
        .ok_or_else(|| "no binding".to_owned())
}

fn tint(p: Paint, f: &Found, shown: &str) -> String {
    match state(f) {
        "enabled" => p.green(shown),
        "untrusted" => p.yellow(shown),
        _ => p.dim(shown),
    }
}

fn state(f: &Found) -> &'static str {
    match (f.entry.enabled, f.trusted) {
        (false, _) => "disabled",
        (true, false) => "untrusted",
        (true, true) => "enabled",
    }
}

pub async fn run(args: &[String]) -> Result<u8, String> {
    match args.first().map(String::as_str) {
        Some("list") => list(&args[1..]),
        Some("add") => add(&args[1..]).await,
        Some("remove") => remove(&args[1..]).await,
        Some(v @ ("enable" | "disable")) => toggle(&args[1..], v == "enable"),
        Some("test") => test(&args[1..]).await,
        Some("endurance") => {
            let (url, tok) = plasma_kernel::mcpimport::endurance_aclp(
                args.get(1).is_some_and(|a| a == "--person"),
            )?;
            add(&[
                "endurance".to_owned(),
                url,
                "--token-file".to_owned(),
                tok,
                "--global".to_owned(),
            ])
            .await
        }
        _ => Err(USAGE.to_owned()),
    }
}

fn list(args: &[String]) -> Result<u8, String> {
    let json = match args {
        [] => false,
        [a] if a == "--json" => true,
        _ => return Err(USAGE.to_owned()),
    };
    let (_, all) = found()?;
    if json {
        let rows: Vec<_> = all
            .iter()
            .map(|f| {
                serde_json::json!({
                    "name": f.entry.name,
                    "url": bindings::redact(&f.entry.url),
                    "events": f.entry.events(),
                    "delivery": f.entry.delivery,
                    "state": state(f),
                    "file": f.file,
                })
            })
            .collect();
        println!("{}", serde_json::Value::Array(rows));
        return Ok(0);
    }
    if all.is_empty() {
        println!("no ACLP servers; add one with plasma aclp add <name> <url>");
    }
    let p = Paint::stdout();
    for f in &all {
        let d = if f.entry.delivery == Delivery::Request {
            "request"
        } else {
            "notify"
        };
        println!(
            "{} {} {:<8} {}  {}",
            p.bold(&format!("{:<16}", f.entry.name)),
            tint(p, f, &format!("{:<9}", state(f))),
            d,
            f.entry.events().join(","),
            p.dim(&bindings::redact(&f.entry.url))
        );
        if !f.trusted && f.entry.enabled {
            println!(
                "{:<16} {}",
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

async fn add(args: &[String]) -> Result<u8, String> {
    let mut it = args.iter();
    let name = it.next().ok_or(USAGE)?;
    let url = it.next().ok_or(USAGE)?;
    let mut events: Vec<String> = Vec::new();
    let mut delivery = None;
    let mut deadline = None;
    let mut on_error = None;
    let mut token_env = None;
    let mut token_file = None;
    let mut global = false;
    while let Some(a) = it.next() {
        let mut val = |what: &str| it.next().cloned().ok_or(format!("{what} needs a value"));
        match a.as_str() {
            "--event" => events.push(val("--event")?),
            "--delivery" => {
                delivery = Some(match val("--delivery")?.as_str() {
                    "request" => Delivery::Request,
                    "notification" => Delivery::Notification,
                    v => return Err(format!("--delivery is request or notification, not `{v}`")),
                });
            }
            "--deadline-ms" => {
                deadline = Some(
                    val("--deadline-ms")?
                        .parse::<u64>()
                        .map_err(|_| "--deadline-ms is a number of milliseconds".to_owned())?,
                );
            }
            "--on-error" => {
                on_error = Some(match val("--on-error")?.as_str() {
                    "allow" => OnError::Allow,
                    "deny" => OnError::Deny,
                    v => return Err(format!("--on-error is allow or deny, not `{v}`")),
                });
            }
            "--token-env" => token_env = Some(val("--token-env")?),
            "--token-file" => token_file = Some(val("--token-file")?),
            "--global" => global = true,
            o => return Err(format!("unknown argument `{o}`\n{USAGE}")),
        }
    }
    let (cwd, all) = found()?;
    let (events, delivery) = if events.is_empty() {
        let (title, ev, d) = bindings::discover(url).await?;
        println!(
            "found {} accepting {} ({})",
            title.as_deref().unwrap_or(url),
            ev.join(", "),
            if d == Delivery::Request {
                "request"
            } else {
                "notification"
            }
        );
        (ev, delivery.unwrap_or(d))
    } else {
        (events, delivery.unwrap_or(Delivery::Request))
    };
    let mut entry = Entry::new(name, url, &events, delivery);
    if let Some(d) = deadline {
        entry.deadline_ms = d;
    }
    entry.on_error = on_error;
    entry.token_env = token_env;
    entry.token_file = token_file;
    let file = if global {
        prompt::global().ok_or("set HOME")?.join("config.toml")
    } else {
        prompt::root(&cwd).join(".plasma").join("config.toml")
    };
    bindings::append(&file, &entry)?;
    println!("added `{name}` to {}", file.display());
    let trusted = global
        || file
            .parent()
            .and_then(std::path::Path::parent)
            .is_some_and(|p| prompt::trusted().iter().any(|t| t == p));
    if !trusted {
        println!(
            "{}",
            Paint::stdout().yellow(
                "this project is not trusted yet: run `plasma trust` so the server applies"
            )
        );
    }
    let f = Found {
        entry,
        file,
        trusted,
    };
    match binding(&f) {
        Ok(b) => match bindings::handshake(&b, Handshake::Registered).await {
            Ok(ms) => println!(
                "{}",
                Paint::stdout().green(&format!("registered with the server ({ms} ms)"))
            ),
            Err(e) => println!(
                "{}",
                Paint::stdout().yellow(&format!("could not register yet: {e}"))
            ),
        },
        Err(e) => println!(
            "{}",
            Paint::stdout().yellow(&format!("could not register yet: {e}"))
        ),
    }
    let _ = all;
    Ok(0)
}

async fn remove(args: &[String]) -> Result<u8, String> {
    let [name] = args else {
        return Err(USAGE.to_owned());
    };
    let (_, all) = found()?;
    let f = one(&all, name)?;
    if let Ok(b) = binding(f) {
        let _ = bindings::handshake(&b, Handshake::Unregistered).await;
    }
    bindings::remove(&f.file, name)?;
    println!("removed `{name}` from {}", f.file.display());
    Ok(0)
}

fn toggle(args: &[String], on: bool) -> Result<u8, String> {
    let [name] = args else {
        return Err(USAGE.to_owned());
    };
    let (_, all) = found()?;
    let f = one(&all, name)?;
    bindings::set_enabled(&f.file, name, on)?;
    println!(
        "{} `{name}` in {}",
        if on { "enabled" } else { "disabled" },
        f.file.display()
    );
    Ok(0)
}

async fn test(args: &[String]) -> Result<u8, String> {
    let [name] = args else {
        return Err(USAGE.to_owned());
    };
    let (_, all) = found()?;
    let b = binding(one(&all, name)?)?;
    let p = bindings::probe(&b).await;
    let c = Paint::stdout();
    let (disc, hand, warn) = (
        c.bold("discovery "),
        c.bold("handshake "),
        c.bold("warning   "),
    );
    match &p.discovery {
        Ok(()) => println!(
            "{disc} {}{}",
            c.green("ok"),
            p.name
                .as_deref()
                .map_or(String::new(), |n| format!(" ({n})"))
        ),
        Err(e) => println!("{disc} {}", c.yellow(&format!("none ({e})"))),
    }
    if !p.missing.is_empty() {
        println!(
            "{warn} {}",
            c.yellow(&format!(
                "the server does not list: {}",
                p.missing.join(", ")
            ))
        );
    }
    match &p.handshake {
        Ok(()) => {
            println!("{hand} {}", c.green(&format!("ok, {} ms", p.ms)));
            Ok(0)
        }
        Err(e) => {
            println!(
                "{hand} {}",
                c.red(&format!("failed after {} ms: {e}", p.ms))
            );
            Ok(1)
        }
    }
}
