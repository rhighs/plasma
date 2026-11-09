//! MCP servers other harnesses already know: Claude Code, Codex and opencode,
//! plus the Endurance server this machine is logged in to. Parsing is
//! lenient: an entry that does not fit becomes a skipped row, never an error.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::mcpcfg::Draft;

const NAME_MAX: usize = 24;

#[derive(Debug, Clone)]
pub struct Cand {
    /// `source:name`, what `import` takes.
    pub id: String,
    pub source: &'static str,
    pub name: String,
    pub draft: Option<Draft>,
    /// Why the entry cannot be imported, or what to know before it is.
    pub note: Option<String>,
    pub skip: bool,
}

pub const SOURCES: [&str; 4] = ["endurance", "claude", "codex", "opencode"];

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn xdg() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".config")))
}

fn clean(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    s.chars().take(NAME_MAX).collect()
}

fn cand(source: &'static str, name: &str, res: Result<Draft, String>) -> Cand {
    let id = format!("{source}:{name}");
    let name = clean(name);
    match res {
        Ok(mut d) => {
            d.name.clone_from(&name);
            Cand {
                id,
                source,
                name,
                draft: Some(d),
                note: None,
                skip: false,
            }
        }
        Err(why) => Cand {
            id,
            source,
            name,
            draft: None,
            note: Some(why),
            skip: true,
        },
    }
}

fn strs(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn pairs(v: Option<&Value>) -> Vec<(String, String)> {
    v.and_then(Value::as_object)
        .map(|o| {
            o.iter()
                .filter_map(|(k, x)| x.as_str().map(|x| (k.clone(), x.to_owned())))
                .collect()
        })
        .unwrap_or_default()
}

fn json(p: &Path) -> Option<Value> {
    let t = std::fs::read_to_string(p).ok()?;
    serde_json::from_str(&t).ok().or_else(|| {
        let stripped: String = t
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        serde_json::from_str(&stripped).ok()
    })
}

fn claude_entry(v: &Value) -> Result<Draft, String> {
    let kind = v.get("type").and_then(Value::as_str);
    if v.get("oauth").is_some() {
        return Err("needs OAuth, which plasma does not do".into());
    }
    match (
        kind,
        v.get("command").and_then(Value::as_str),
        v.get("url").and_then(Value::as_str),
    ) {
        (Some("sse"), ..) => Err("SSE transport is not supported".into()),
        (None | Some("stdio"), Some(c), _) => Ok(Draft {
            command: Some(c.to_owned()),
            args: strs(v.get("args")),
            env: pairs(v.get("env")),
            ..Draft::default()
        }),
        (None | Some("http"), _, Some(u)) => Ok(Draft {
            url: Some(u.to_owned()),
            headers: pairs(v.get("headers")),
            ..Draft::default()
        }),
        (Some(k), ..) if !matches!(k, "stdio" | "http") => Err(format!("unknown transport `{k}`")),
        _ => Err("no command or url".into()),
    }
}

fn claude(cwd: &Path) -> Vec<Cand> {
    let mut out = Vec::new();
    let mut push = |m: Option<&Value>| {
        if let Some(o) = m.and_then(Value::as_object) {
            out.extend(o.iter().map(|(k, v)| cand("claude", k, claude_entry(v))));
        }
    };
    if let Some(v) = home().and_then(|h| json(&h.join(".claude.json"))) {
        push(v.get("mcpServers"));
        let dir = cwd.to_string_lossy();
        push(
            v.get("projects")
                .and_then(|p| p.get(dir.as_ref()))
                .and_then(|p| p.get("mcpServers")),
        );
    }
    if let Some(v) = json(&cwd.join(".mcp.json")) {
        push(v.get("mcpServers"));
    }
    out
}

fn codex_entry(t: &toml::Table) -> Result<Draft, String> {
    let s = |k: &str| t.get(k).and_then(toml::Value::as_str).map(str::to_owned);
    let m = |k: &str| -> Vec<(String, String)> {
        t.get(k)
            .and_then(toml::Value::as_table)
            .map(|o| {
                o.iter()
                    .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_owned())))
                    .collect()
            })
            .unwrap_or_default()
    };
    let timeout_s = t
        .get("startup_timeout_sec")
        .and_then(toml::Value::as_integer)
        .and_then(|n| u64::try_from(n).ok());
    let off = t.get("enabled").and_then(toml::Value::as_bool) == Some(false);
    if off {
        return Err("disabled in Codex".into());
    }
    match (s("command"), s("url")) {
        (Some(c), _) => Ok(Draft {
            command: Some(c),
            args: t
                .get("args")
                .and_then(toml::Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            env: m("env"),
            timeout_s,
            ..Draft::default()
        }),
        (None, Some(u)) => {
            let mut headers = m("http_headers");
            if let Some(var) = s("bearer_token_env_var") {
                headers.push(("Authorization".into(), format!("Bearer ${{{var}}}")));
            }
            headers.extend(
                m("env_http_headers")
                    .into_iter()
                    .map(|(k, var)| (k, format!("${{{var}}}"))),
            );
            Ok(Draft {
                url: Some(u),
                headers,
                timeout_s,
                ..Draft::default()
            })
        }
        _ => Err("no command or url".into()),
    }
}

fn codex() -> Vec<Cand> {
    let Some(text) =
        home().and_then(|h| std::fs::read_to_string(h.join(".codex/config.toml")).ok())
    else {
        return Vec::new();
    };
    let Ok(doc) = toml::from_str::<toml::Table>(&text) else {
        return Vec::new();
    };
    let Some(servers) = doc.get("mcp_servers").and_then(toml::Value::as_table) else {
        return Vec::new();
    };
    servers
        .iter()
        .map(|(k, v)| {
            let res = v
                .as_table()
                .ok_or_else(|| "not a table".to_owned())
                .and_then(codex_entry);
            cand("codex", k, res)
        })
        .collect()
}

fn opencode_entry(v: &Value) -> Result<Draft, String> {
    if v.get("enabled").and_then(Value::as_bool) == Some(false) {
        return Err("disabled in opencode".into());
    }
    match v.get("type").and_then(Value::as_str) {
        Some("local") => {
            let cmd = strs(v.get("command"));
            let (c, args) = cmd.split_first().ok_or("empty command")?;
            Ok(Draft {
                command: Some(c.clone()),
                args: args.to_vec(),
                env: pairs(v.get("environment")),
                ..Draft::default()
            })
        }
        Some("remote") => {
            if v.get("oauth")
                .is_some_and(|o| !matches!(o, Value::Bool(false)))
            {
                return Err("needs OAuth, which plasma does not do".into());
            }
            let u = v.get("url").and_then(Value::as_str).ok_or("no url")?;
            Ok(Draft {
                url: Some(u.to_owned()),
                headers: pairs(v.get("headers")),
                ..Draft::default()
            })
        }
        Some(k) => Err(format!("unknown type `{k}`")),
        None => Err("no type".into()),
    }
}

fn opencode() -> Vec<Cand> {
    let Some(v) = xdg().and_then(|x| json(&x.join("opencode/opencode.json"))) else {
        return Vec::new();
    };
    v.get("mcp")
        .and_then(Value::as_object)
        .map(|o| {
            o.iter()
                .map(|(k, v)| cand("opencode", k, opencode_entry(v)))
                .collect()
        })
        .unwrap_or_default()
}

fn endurance(person: bool) -> Option<Cand> {
    let dir = xdg()?.join("endurance");
    let cfg = json(&dir.join("config.json"))?;
    let url = cfg
        .get("url")
        .and_then(Value::as_str)?
        .trim_end_matches('/')
        .to_owned();
    let tok = if person { "person" } else { "credential" };
    let res = if dir.join(tok).is_file() {
        Ok(Draft {
            url: Some(format!("{url}/api/mcp")),
            headers: vec![(
                "Authorization".into(),
                format!("Bearer ${{file:~/.config/endurance/{tok}}}"),
            )],
            ..Draft::default()
        })
    } else {
        Err("no credential; run endurance login".into())
    };
    Some(cand("endurance", "endurance", res))
}

/// The URL and token file of this machine's Endurance ACLP endpoint, whose
/// discovery document is `<base>/.well-known/aclp`.
pub fn endurance_aclp(person: bool) -> Result<(String, String), String> {
    let dir = xdg().ok_or("set HOME")?.join("endurance");
    let cfg = json(&dir.join("config.json"))
        .ok_or("no Endurance login on this machine; run endurance login")?;
    let url = cfg
        .get("url")
        .and_then(Value::as_str)
        .ok_or("the Endurance config has no url")?
        .trim_end_matches('/');
    let tok = if person { "person" } else { "credential" };
    if !dir.join(tok).is_file() {
        return Err("no Endurance credential; run endurance login".into());
    }
    Ok((
        format!("{url}/api/aclp"),
        format!("~/.config/endurance/{tok}"),
    ))
}

/// The Endurance entry for `plasma mcp endurance`; `person` selects the
/// admin token over the agent credential.
pub fn endurance_draft(person: bool) -> Result<Draft, String> {
    match endurance(person) {
        None => Err("no Endurance login on this machine; run endurance login".into()),
        Some(c) => c.draft.ok_or_else(|| c.note.unwrap_or_default()),
    }
}

/// Every entry the sources hold, a name already in `have` marked skipped.
pub fn candidates(cwd: &Path, have: &[String]) -> Vec<Cand> {
    let mut all: Vec<Cand> = endurance(false).into_iter().collect();
    all.extend(claude(cwd));
    all.extend(codex());
    all.extend(opencode());
    let mut seen: Vec<String> = have.to_vec();
    for c in &mut all {
        if c.skip {
            continue;
        }
        if seen.contains(&c.name) {
            c.skip = true;
            c.note = Some("already configured".into());
            c.draft = None;
        } else {
            seen.push(c.name.clone());
        }
    }
    all
}

pub type Imported = (String, Result<(), String>);

/// Writes the chosen entries to `~/.plasma/config.toml`, each result apart so
/// one bad entry never stops the rest. `ids` empty means every importable one.
pub fn import(
    cwd: &Path,
    trusted: &[PathBuf],
    creds: &Path,
    ids: &[String],
) -> Result<Vec<Imported>, String> {
    let have: Vec<String> = crate::mcpcfg::find(cwd, trusted)?
        .into_iter()
        .map(|f| f.name)
        .collect();
    Ok(candidates(cwd, &have)
        .into_iter()
        .filter(|c| ids.is_empty() || ids.contains(&c.id))
        .map(|c| {
            let res = match &c.draft {
                Some(d) => crate::mcpcfg::add(
                    cwd,
                    trusted,
                    creds,
                    d,
                    Some(crate::mcpcfg::Layer::Global),
                    false,
                )
                .map(|_| ()),
                None => Err(c.note.clone().unwrap_or_default()),
            };
            (c.id, res)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn codex_entries_map_headers_tokens_and_skips() -> Result<(), Box<dyn std::error::Error>> {
        let doc: toml::Table = toml::from_str(
            r#"
[mcp_servers.endurance]
url = "https://end.test/api/mcp"
[mcp_servers.endurance.http_headers]
Authorization = "Bearer fake-token"
[mcp_servers.gh]
url = "https://gh.test/mcp"
bearer_token_env_var = "GH_TOKEN"
[mcp_servers.pencil]
command = "pencil"
args = ["--stdio"]
[mcp_servers.pencil.env]
A = "1"
[mcp_servers.off]
command = "x"
enabled = false
[mcp_servers.empty]
"#,
        )?;
        let t = doc["mcp_servers"].as_table().ok_or("no table")?;
        let d = codex_entry(t["endurance"].as_table().ok_or("t")?)?;
        assert_eq!(
            d.headers,
            vec![("Authorization".to_owned(), "Bearer fake-token".to_owned())]
        );
        let d = codex_entry(t["gh"].as_table().ok_or("t")?)?;
        assert_eq!(
            d.headers,
            vec![("Authorization".to_owned(), "Bearer ${GH_TOKEN}".to_owned())]
        );
        let d = codex_entry(t["pencil"].as_table().ok_or("t")?)?;
        assert_eq!(
            (d.command.as_deref(), d.args, d.env),
            (
                Some("pencil"),
                vec!["--stdio".to_owned()],
                vec![("A".to_owned(), "1".to_owned())]
            )
        );
        assert!(codex_entry(t["off"].as_table().ok_or("t")?).is_err());
        assert!(codex_entry(t["empty"].as_table().ok_or("t")?).is_err());
        Ok(())
    }

    #[test]
    fn claude_and_opencode_entries_map_and_skip_unsupported() {
        let c = |v| claude_entry(&v);
        assert!(c(json!({"command": "x", "args": ["a"], "env": {"K": "v"}})).is_ok());
        assert!(c(json!({"type": "http", "url": "https://x.test", "headers": {"H": "v"}})).is_ok());
        assert!(c(json!({"type": "sse", "url": "https://x.test"})).is_err());
        assert!(c(json!({"type": "http", "url": "https://x.test", "oauth": {}})).is_err());
        assert!(c(json!({"type": 5})).is_err());
        let o = |v| opencode_entry(&v);
        let d =
            o(json!({"type": "local", "command": ["npx", "-y", "srv"], "environment": {"A": "b"}}));
        assert_eq!(
            d.map(|d| (d.command, d.args)),
            Ok((
                Some("npx".to_owned()),
                vec!["-y".to_owned(), "srv".to_owned()]
            ))
        );
        assert!(o(json!({"type": "remote", "url": "https://x.test", "enabled": false})).is_err());
        assert!(o(json!({"type": "local", "command": []})).is_err());
    }

    #[test]
    fn names_are_cleaned_and_duplicates_skipped() {
        let mut v = vec![
            cand("claude", "a b/c", Ok(Draft::default())),
            cand("codex", "a b/c", Ok(Draft::default())),
        ];
        assert_eq!(v[0].name, "a-b-c");
        let mut seen = vec!["a-b-c".to_owned()];
        for c in &mut v {
            if seen.contains(&c.name) {
                c.skip = true;
            } else {
                seen.push(c.name.clone());
            }
        }
        assert!(v[0].skip && v[1].skip);
    }
}
