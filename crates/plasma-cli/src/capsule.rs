//! `plasma capsule`: list, add, import, enable, disable, update, approve and
//! remove skill capsules. Writes go through `plasma_kernel::capsule`; a
//! running server picks them up at once.

use std::path::PathBuf;

use crate::paint::Paint;
use plasma_kernel::capsule::{self, Diff, Scope};

pub const USAGE: &str = "usage: plasma capsule list [--json]
       plasma capsule add <dir|git-url|https-tarball-url[#sha256=<hex>]> [--project]
       plasma capsule import <source-id> [--project]
       plasma capsule enable|disable|approve|remove <name>
       plasma capsule update [<name>]
sources: agents, claude-code, codex, opencode, pi";

fn cwd() -> Result<PathBuf, String> {
    std::env::current_dir().map_err(|e| format!("cannot read the working directory: {e}"))
}

pub async fn run(args: &[String]) -> Result<u8, String> {
    let cwd = cwd()?;
    let one = |rest: &[String]| match rest {
        [n] => Ok(n.clone()),
        _ => Err(USAGE.to_owned()),
    };
    let scoped = |rest: &[String]| match rest {
        [s] => Ok((s.clone(), Scope::Global)),
        [s, p] | [p, s] if p == "--project" => Ok((s.clone(), Scope::Project)),
        _ => Err(USAGE.to_owned()),
    };
    let rest = args.get(1..).unwrap_or_default();
    match args.first().map(String::as_str) {
        Some("list") => return list(&cwd, rest),
        Some("add") => {
            let (src, scope) = scoped(rest)?;
            let (name, d) = capsule::add(&cwd, &src, scope)?;
            show(&name, &d);
        }
        Some("import") => {
            let (id, scope) = scoped(rest)?;
            let d = capsule::import(&cwd, &id, scope)?;
            show(&id, &d);
        }
        Some(v @ ("enable" | "disable")) => {
            let name = one(rest)?;
            match capsule::set_enabled(&cwd, &name, v == "enable")? {
                Some(d) => show(&name, &d),
                None => println!("{v}d `{name}`"),
            }
        }
        Some("approve") => {
            let name = one(rest)?;
            let d = capsule::approve(&cwd, &name)?;
            println!("approved `{name}` at {d}");
        }
        Some("remove") => {
            let name = one(rest)?;
            let dir = capsule::remove(&cwd, &name)?;
            println!("removed `{name}` from {}", dir.display());
        }
        Some("update") => {
            let name = match rest {
                [] => None,
                [n] => Some(n.as_str()),
                _ => return Err(USAGE.to_owned()),
            };
            let mut failed = false;
            for (n, res) in capsule::update(&cwd, name)? {
                match res {
                    Ok(d) => show(&n, &d),
                    Err(e) => {
                        failed = true;
                        println!("{} {e}", Paint::stdout().red(&format!("{n}:")));
                    }
                }
            }
            crate::mcp::live().await;
            return Ok(u8::from(failed));
        }
        _ => return Err(USAGE.to_owned()),
    }
    crate::mcp::live().await;
    Ok(0)
}

fn show(name: &str, d: &Diff) {
    let p = Paint::stdout();
    let mut parts: Vec<String> = Vec::new();
    parts.extend(d.added.iter().map(|s| p.green(&format!("+{s}"))));
    parts.extend(d.changed.iter().map(|s| p.yellow(&format!("~{s}"))));
    parts.extend(d.removed.iter().map(|s| p.dim(&format!("-{s}"))));
    let what = if parts.is_empty() {
        "no changes".to_owned()
    } else {
        parts.join(" ")
    };
    let rev = d.rev.as_deref().map_or(String::new(), |r| {
        p.dim(&format!(" at {}", r.get(..12).unwrap_or(r)))
    });
    println!("{} {what}{rev}", p.bold(name));
    for c in &d.commands {
        println!("  {} {c}", p.yellow("runs"));
    }
}

fn state(c: &capsule::Capsule) -> &'static str {
    match (c.enabled(), &c.problem) {
        (false, _) if c.manifest.is_some() => "disabled",
        (_, Some(_)) => "blocked",
        _ => "enabled",
    }
}

fn list(cwd: &std::path::Path, args: &[String]) -> Result<u8, String> {
    let json = match args {
        [] => false,
        [a] if a == "--json" => true,
        _ => return Err(USAGE.to_owned()),
    };
    let all = capsule::list(cwd)?;
    let sources = capsule::sources(cwd)?;
    if json {
        let rows: Vec<_> = all
            .iter()
            .map(|c| {
                serde_json::json!({
                    "name": c.name,
                    "scope": c.scope,
                    "state": state(c),
                    "problem": c.problem,
                    "source": c.manifest.as_ref().map(|m| &m.source),
                    "skills": c.skills,
                    "dir": c.dir,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::json!({ "capsules": rows, "sources": sources })
        );
        return Ok(0);
    }
    let p = Paint::stdout();
    if all.is_empty() {
        println!("no capsules; plasma capsule import <source-id>, or plasma capsule add <dir|url>");
    }
    for c in &all {
        let st = format!("{:<9}", state(c));
        let st = match state(c) {
            "enabled" => p.green(&st),
            "blocked" => p.yellow(&st),
            _ => p.dim(&st),
        };
        let scope = if c.scope == Scope::Project {
            "project"
        } else {
            "global"
        };
        println!(
            "{} {st} {:<8} {}",
            p.bold(&format!("{:<18}", c.name)),
            scope,
            p.dim(&c.skills.join(", "))
        );
        if let Some(why) = &c.problem {
            println!("{:<18} {}", "", p.yellow(why));
        }
    }
    let fresh: Vec<_> = sources.iter().filter(|s| !s.imported).collect();
    if !fresh.is_empty() {
        println!("\n{}", p.bold("importable"));
        for s in fresh {
            let flag = if s.scope == Scope::Project {
                " --project"
            } else {
                ""
            };
            println!(
                "{} {} skills  {}",
                p.bold(&format!("{:<18}", s.id)),
                s.count,
                p.dim(&format!("plasma capsule import {}{flag}", s.id))
            );
        }
    }
    Ok(0)
}
