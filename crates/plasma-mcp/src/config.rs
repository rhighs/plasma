use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use serde::Deserialize;

const DEFAULT_TIMEOUT_S: u64 = 60;
const NAME_MAX: usize = 24;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OauthClient {
    pub client_id: String,
    pub client_secret: Option<String>,
    pub callback_port: Option<u16>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct File {
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    pub cwd: Option<PathBuf>,
    pub url: Option<String>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    pub oauth: Option<OauthClient>,
    pub enabled: Option<bool>,
    pub tools: Option<Vec<String>>,
    pub timeout_s: Option<u64>,
    pub instructions: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transport {
    Stdio {
        command: String,
        args: Vec<String>,
        env: Vec<(String, String)>,
        cwd: Option<PathBuf>,
    },
    DockerStdio {
        runner: plasma_tools::docker::Runner,
        command: String,
        args: Vec<String>,
    },
    Http {
        url: String,
        headers: Vec<(String, String)>,
        oauth: Option<OauthClient>,
    },
}

impl Transport {
    pub fn label(&self) -> String {
        match self {
            Self::Stdio { command, .. } => {
                let name = command.rsplit(['/', '\\']).next().unwrap_or(command);
                format!("stdio {name}")
            }
            Self::DockerStdio { .. } => "Docker stdio".into(),
            Self::Http { url, .. } => {
                let rest = url.split_once("://").map_or(url.as_str(), |(_, r)| r);
                let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
                host.rsplit('@').next().unwrap_or(host).to_owned()
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub name: String,
    pub transport: Transport,
    pub tools: Option<Vec<String>>,
    pub timeout: Duration,
    pub instructions: bool,
}

pub fn read_secret(path: &str) -> Result<String, String> {
    let home_rest = path
        .strip_prefix("~/")
        .or_else(|| path.strip_prefix("~\\").filter(|_| cfg!(windows)));
    let p = match home_rest {
        Some(rest) => PathBuf::from(
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .or_else(|| {
                    std::env::var_os("USERPROFILE").filter(|v| !v.is_empty() && cfg!(windows))
                })
                .ok_or("set HOME")?,
        )
        .join(rest),
        None => PathBuf::from(path),
    };
    let meta = std::fs::metadata(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a regular file", p.display()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(format!(
                "{} must be readable only by you (chmod 600)",
                p.display()
            ));
        }
    }
    let text = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    Ok(text.trim().to_owned())
}

pub fn parse(
    name: &str,
    f: File,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<Option<Server>, String> {
    parse_with(name, f, env, true)
}

pub fn check_name(name: &str) -> Result<(), String> {
    let at = |msg: &str| format!("mcp.{name}: {msg}");
    if name.is_empty()
        || name.len() > NAME_MAX
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(at(&format!(
            "the name must be 1 to {NAME_MAX} letters, digits, `-` or `_`"
        )));
    }
    if name.contains("__") {
        return Err(at(
            "`__` is reserved for tool names; rename the server using single underscores",
        ));
    }
    if name.ends_with('_') {
        return Err(at(
            "a trailing `_` is reserved for tool names; rename the server without it",
        ));
    }
    Ok(())
}

pub fn parse_with(
    name: &str,
    f: File,
    env: &dyn Fn(&str) -> Option<String>,
    files: bool,
) -> Result<Option<Server>, String> {
    check_name(name)?;
    let at = |msg: &str| format!("mcp.{name}: {msg}");
    if f.enabled == Some(false) {
        return Ok(None);
    }
    let subst = |what: &str, v: &str| -> Result<String, String> {
        let mut out = String::new();
        let mut rest = v;
        while let Some(i) = rest.find("${") {
            out.push_str(&rest[..i]);
            let tail = &rest[i + 2..];
            let end = tail
                .find('}')
                .ok_or_else(|| at(&format!("{what} has an unclosed `${{`")))?;
            let var = &tail[..end];
            if let Some(path) = var.strip_prefix("file:") {
                if files {
                    out.push_str(&read_secret(path).map_err(|e| at(&format!("{what}: {e}")))?);
                }
                rest = &tail[end + 1..];
                continue;
            }
            out.push_str(&env(var).ok_or_else(|| {
                at(&format!(
                    "{what} needs the environment variable {var}, which is not set"
                ))
            })?);
            rest = &tail[end + 1..];
        }
        out.push_str(rest);
        Ok(out)
    };
    let transport = match (&f.command, &f.url) {
        (Some(_), Some(_)) => return Err(at("set either `command` or `url`, not both")),
        (None, None) => return Err(at("set `command` (stdio) or `url` (HTTP)")),
        (Some(command), None) => {
            if !f.headers.is_empty() {
                return Err(at("`headers` applies only to a `url` server"));
            }
            if f.oauth.is_some() {
                return Err(at("`oauth` applies only to a `url` server"));
            }
            let mut vars = Vec::new();
            for (k, v) in &f.env {
                vars.push((k.clone(), subst(&format!("env.{k}"), v)?));
            }
            Transport::Stdio {
                command: command.clone(),
                args: f.args,
                env: vars,
                cwd: f.cwd,
            }
        }
        (None, Some(url)) => {
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return Err(at("`url` must start with http:// or https://"));
            }
            if !f.args.is_empty() || !f.env.is_empty() || f.cwd.is_some() {
                return Err(at(
                    "`args`, `env` and `cwd` apply only to a `command` server",
                ));
            }
            let mut headers = Vec::new();
            for (k, v) in &f.headers {
                headers.push((k.clone(), subst(&format!("headers.{k}"), v)?));
            }
            let mut oauth = f.oauth;
            if let Some(c) = &mut oauth {
                c.client_id = subst("oauth.client_id", &c.client_id)?;
                if let Some(s) = &mut c.client_secret {
                    *s = subst("oauth.client_secret", s)?;
                }
            }
            Transport::Http {
                url: url.clone(),
                headers,
                oauth,
            }
        }
    };
    Ok(Some(Server {
        name: name.to_owned(),
        transport,
        tools: f.tools,
        timeout: Duration::from_secs(f.timeout_s.unwrap_or(DEFAULT_TIMEOUT_S).max(1)),
        instructions: f.instructions.unwrap_or(false),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(k: &str) -> Option<String> {
        (k == "TOKEN").then(|| "s3".to_owned())
    }

    fn http(headers: &[(&str, &str)]) -> File {
        File {
            url: Some("https://x.test/mcp".into()),
            headers: headers
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            ..File::default()
        }
    }

    #[test]
    fn header_values_resolve_environment_references_and_name_a_missing_one() -> Result<(), String> {
        let s =
            parse("gh", http(&[("Authorization", "Bearer ${TOKEN}")]), &env)?.ok_or("disabled")?;
        assert_eq!(
            s.transport,
            Transport::Http {
                url: "https://x.test/mcp".into(),
                headers: vec![("Authorization".into(), "Bearer s3".into())],
                oauth: None,
            }
        );
        assert_eq!(s.timeout, Duration::from_secs(60));
        assert!(!s.instructions);
        let opted = File {
            instructions: Some(true),
            ..http(&[])
        };
        assert!(parse("gh", opted, &env)?.ok_or("disabled")?.instructions);
        let err = parse("gh", http(&[("Authorization", "${NOPE}")]), &env)
            .err()
            .unwrap_or_default();
        assert!(err.starts_with("mcp.gh: "), "{err}");
        assert!(
            err.contains("headers.Authorization") && err.contains("NOPE"),
            "{err}"
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn file_references_read_a_private_file_and_refuse_a_shared_one()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir()?;
        let f = dir.path().join("tok");
        std::fs::write(&f, "s3cret\n")?;
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600))?;
        let h = format!("Bearer ${{file:{}}}", f.display());
        let s = parse("gh", http(&[("Authorization", &h)]), &env)?.ok_or("disabled")?;
        assert_eq!(
            s.transport,
            Transport::Http {
                url: "https://x.test/mcp".into(),
                headers: vec![("Authorization".into(), "Bearer s3cret".into())],
                oauth: None,
            }
        );
        let skipped =
            parse_with("gh", http(&[("Authorization", &h)]), &env, false)?.ok_or("disabled")?;
        assert!(
            matches!(&skipped.transport, Transport::Http { headers, .. } if headers[0].1 == "Bearer ")
        );
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644))?;
        let err = parse("gh", http(&[("Authorization", &h)]), &env)
            .err()
            .unwrap_or_default();
        assert!(err.starts_with("mcp.gh: headers.Authorization: "), "{err}");
        assert!(
            err.contains("chmod 600") && !err.contains("s3cret"),
            "{err}"
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn an_oauth_client_reads_its_secret_from_a_file_and_needs_a_url_server()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir()?;
        let f = dir.path().join("secret");
        std::fs::write(&f, "s3cret\n")?;
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600))?;
        let client = OauthClient {
            client_id: "${TOKEN}".into(),
            client_secret: Some(format!("${{file:{}}}", f.display())),
            callback_port: Some(8765),
        };
        let remote = File {
            oauth: Some(client.clone()),
            ..http(&[])
        };
        assert_eq!(
            parse("gh", remote, &env)?.ok_or("disabled")?.transport,
            Transport::Http {
                url: "https://x.test/mcp".into(),
                headers: Vec::new(),
                oauth: Some(OauthClient {
                    client_id: "s3".into(),
                    client_secret: Some("s3cret".into()),
                    callback_port: Some(8765),
                }),
            }
        );
        let local = File {
            command: Some("x".into()),
            oauth: Some(client),
            ..File::default()
        };
        assert_eq!(
            parse("gh", local, &env),
            Err("mcp.gh: `oauth` applies only to a `url` server".into())
        );
        Ok(())
    }

    #[test]
    fn tool_separators_are_rejected_even_for_disabled_servers() -> Result<(), String> {
        for name in ["a__b", "__a", "a__"] {
            for enabled in [true, false] {
                for expand in [true, false] {
                    let f = File {
                        enabled: Some(enabled),
                        ..http(&[])
                    };
                    let err = parse_with(name, f, &env, expand).err().unwrap_or_default();
                    assert!(err.starts_with(&format!("mcp.{name}: ")), "{err}");
                    assert!(err.contains("`__` is reserved"), "{err}");
                    assert!(err.contains("rename the server"), "{err}");
                }
            }
        }
        for name in ["ab", "a_b", "a-b"] {
            assert!(parse(name, http(&[]), &env)?.is_some());
        }
        Ok(())
    }

    #[test]
    fn a_trailing_underscore_is_reserved_even_for_disabled_servers() -> Result<(), String> {
        for name in ["a_", "ab_", "-_"] {
            for enabled in [true, false] {
                let f = File {
                    enabled: Some(enabled),
                    ..http(&[])
                };
                let err = parse(name, f, &env).err().unwrap_or_default();
                assert!(err.starts_with(&format!("mcp.{name}: ")), "{err}");
                assert!(err.contains("a trailing `_` is reserved"), "{err}");
            }
            assert!(check_name(name).is_err());
        }
        for name in ["_a", "a_b", "a-", "A1"] {
            check_name(name)?;
        }
        Ok(())
    }

    #[test]
    fn the_transport_and_the_name_are_validated() {
        let both = File {
            command: Some("x".into()),
            ..http(&[])
        };
        assert!(parse("a", both, &env).is_err());
        assert!(parse("a", File::default(), &env).is_err());
        assert!(parse("bad name", http(&[]), &env).is_err());
        let off = File {
            enabled: Some(false),
            ..http(&[])
        };
        assert_eq!(parse("a", off, &env), Ok(None));
    }
}
