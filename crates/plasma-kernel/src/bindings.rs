//! ACLP bindings in `.plasma/config.toml`: reading and layering them, and
//! editing the file without disturbing what else is in it.

use std::path::{Path, PathBuf};

use aclp::events::{
    ClientInfo, ClientRegisteredParams, ClientUnregisteredParams, ClientUpdatedParams,
};
use aclp::{ClientError, DiscoverOptions, ResultSchema};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::hooks::client_for;
use crate::{Binding, Delivery, EMITTED, GUARDED, OnError, prompt};

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub name: String,
    pub url: String,
    event: Option<String>,
    #[serde(default)]
    events: Vec<String>,
    #[serde(default = "request")]
    pub delivery: Delivery,
    #[serde(default = "deadline")]
    pub deadline_ms: u64,
    /// Unset fails closed only on `tool.requested` and `permission.requested`.
    pub on_error: Option<OnError>,
    #[serde(default = "version")]
    pub version: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Environment variable holding the bearer token; ACLP forbids keeping
    /// credentials in configuration.
    pub token_env: Option<String>,
    /// A file holding the bearer token, mode 0600; `~/` is the home directory.
    pub token_file: Option<String>,
}

fn request() -> Delivery {
    Delivery::Request
}

fn deadline() -> u64 {
    2_000
}

fn version() -> String {
    "1".into()
}

fn yes() -> bool {
    true
}

impl Entry {
    pub fn events(&self) -> Vec<String> {
        self.event.iter().chain(&self.events).cloned().collect()
    }

    pub fn new(name: &str, url: &str, events: &[String], delivery: Delivery) -> Self {
        Self {
            name: name.to_owned(),
            url: url.to_owned(),
            event: None,
            events: events.to_vec(),
            delivery,
            deadline_ms: deadline(),
            on_error: None,
            version: version(),
            enabled: true,
            token_env: None,
            token_file: None,
        }
    }
}

/// An entry as found in one layer.
#[derive(Debug, Clone)]
pub struct Found {
    pub entry: Entry,
    pub file: PathBuf,
    /// False for a project layer `plasma trust` has not listed: its
    /// endpoint would see every prompt and tool call.
    pub trusted: bool,
}

#[derive(Deserialize)]
struct File {
    #[serde(default)]
    aclp: Vec<Entry>,
}

fn parse(file: &Path, text: &str) -> Result<Vec<Entry>, String> {
    let f: File = toml::from_str(text).map_err(|e| format!("{}: {e}", file.display()))?;
    for e in &f.aclp {
        check(e).map_err(|m| format!("{}: {m}", file.display()))?;
    }
    Ok(f.aclp)
}

fn check(e: &Entry) -> Result<(), String> {
    let name = &e.name;
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(format!(
            "aclp name `{name}` may only use letters, digits, `-`, `_` and `.`"
        ));
    }
    let events = e.events();
    if events.is_empty() {
        return Err(format!("aclp `{name}` names no event"));
    }
    for ev in &events {
        if !EMITTED.contains(&ev.as_str()) {
            return Err(format!("aclp `{name}`: plasma does not emit `{ev}`"));
        }
        if e.delivery == Delivery::Request && !GUARDED.contains(&ev.as_str()) {
            return Err(format!(
                "aclp `{name}`: request delivery needs a blocking boundary ({}), not `{ev}`",
                GUARDED.join(", ")
            ));
        }
    }
    if e.token_env.is_some() && e.token_file.is_some() {
        return Err(format!(
            "aclp `{name}`: set token_env or token_file, not both"
        ));
    }
    if e.token_file.as_deref().is_some_and(str::is_empty) {
        return Err(format!("aclp `{name}`: token_file is empty"));
    }
    if e.deadline_ms == 0 {
        return Err(format!("aclp `{name}`: deadline_ms must be above 0"));
    }
    if let Some(v) = &e.token_env
        && (v.is_empty() || !v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
    {
        return Err(format!(
            "aclp `{name}`: token_env must be an environment variable name"
        ));
    }
    Ok(())
}

/// Entries from every layer that applies to `cwd`, outermost first. Only a
/// trusted inner entry replaces a trusted outer one, `enabled = false` included.
pub fn find(cwd: &Path, trusted: &[PathBuf]) -> Result<Vec<Found>, String> {
    find_in(&prompt::layers(cwd), prompt::global().as_ref(), trusted)
}

fn find_in(
    layers: &[PathBuf],
    global: Option<&PathBuf>,
    trusted: &[PathBuf],
) -> Result<Vec<Found>, String> {
    let mut out: Vec<Found> = Vec::new();
    for dir in layers {
        let file = dir.join("config.toml");
        if !file.is_file() {
            continue;
        }
        let text =
            std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let ok =
            global == Some(dir) || dir.parent().is_some_and(|p| trusted.iter().any(|t| t == p));
        for entry in parse(&file, &text)? {
            out.retain(|f| f.entry.name != entry.name || (f.trusted && !ok));
            out.push(Found {
                entry,
                file: file.clone(),
                trusted: ok,
            });
        }
    }
    Ok(out)
}

#[doc(hidden)]
pub fn find_layers(
    layers: &[PathBuf],
    global: Option<&PathBuf>,
    trusted: &[PathBuf],
) -> Result<Vec<Found>, String> {
    find_in(layers, global, trusted)
}

pub fn select<'a>(all: &'a [Found], name: &str) -> Result<Option<&'a Found>, String> {
    let mut matches = all.iter().filter(|f| f.entry.name == name);
    let first = matches.next();
    if matches.next().is_some() {
        return Err(format!(
            "multiple ACLP servers named `{name}`; edit the intended config file (see plasma aclp list --json)"
        ));
    }
    Ok(first)
}

/// The bindings the kernel runs: enabled entries from trusted layers, with
/// their tokens read from the environment. A missing token is an error, not
/// a skipped binding, because a request hook that silently goes away stops
/// guarding.
pub fn resolve(
    found: &[Found],
    env: impl Fn(&str) -> Option<String>,
) -> Result<Vec<Binding>, String> {
    found
        .iter()
        .filter(|f| f.entry.enabled && f.trusted)
        .map(|f| {
            let e = &f.entry;
            let token = match &e.token_env {
                Some(v) => Some(env(v).filter(|t| !t.is_empty()).ok_or_else(|| {
                    format!("aclp `{}`: environment variable {v} is not set", e.name)
                })?),
                None => match &e.token_file {
                    Some(p) => Some(
                        plasma_mcp::read_secret(p)
                            .map_err(|m| format!("aclp `{}`: token_file: {m}", e.name))?,
                    ),
                    None => None,
                },
            };
            Ok(Binding {
                name: e.name.clone(),
                events: e.events(),
                url: e.url.clone(),
                delivery: e.delivery,
                deadline_ms: e.deadline_ms,
                on_error: e.on_error,
                version: e.version.clone(),
                token,
            })
        })
        .collect()
}

/// `url` without a query string or credentials, for display.
pub fn redact(url: &str) -> String {
    let (rest, scheme) = url.split_once("://").map_or((url, ""), |(s, r)| (r, s));
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let rest = rest.rsplit_once('@').map_or(rest, |(_, h)| h);
    if scheme.is_empty() {
        rest.to_owned()
    } else {
        format!("{scheme}://{rest}")
    }
}

fn blocks(text: &str) -> Vec<(usize, usize)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim() == "[[aclp]]" {
            let mut j = i + 1;
            while j < lines.len() && !lines[j].trim_start().starts_with('[') {
                j += 1;
            }
            out.push((i, j));
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

fn named(text: &str, name: &str) -> Result<Option<(usize, usize)>, String> {
    let lines: Vec<&str> = text.lines().collect();
    for (a, b) in blocks(text) {
        let part = lines[a..b].join("\n");
        if parse(Path::new("config.toml"), &part)?
            .first()
            .is_some_and(|e| e.name == name)
        {
            return Ok(Some((a, b)));
        }
    }
    Ok(None)
}

fn write(file: &Path, text: &str) -> Result<(), String> {
    parse(file, text)?;
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = file.with_extension("toml.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    if let Ok(m) = std::fs::metadata(file) {
        let _ = std::fs::set_permissions(&tmp, m.permissions());
    }
    std::fs::rename(&tmp, file).map_err(|e| format!("{}: {e}", file.display()))
}

fn read(file: &Path) -> Result<String, String> {
    match std::fs::read_to_string(file) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("{}: {e}", file.display())),
    }
}

/// Appends a `[[aclp]]` block to `file`, leaving the rest as it is.
pub fn append(file: &Path, e: &Entry) -> Result<(), String> {
    check(e)?;
    let mut text = read(file)?;
    if named(&text, &e.name)?.is_some() {
        return Err(format!(
            "{}: aclp `{}` already exists",
            file.display(),
            e.name
        ));
    }
    let list = e
        .events()
        .iter()
        .map(|v| format!("\"{v}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let mut block = format!(
        "[[aclp]]\nname = \"{}\"\nurl = \"{}\"\nevents = [{list}]\ndelivery = \"{}\"\n",
        e.name,
        e.url.replace('\\', "\\\\").replace('"', "\\\""),
        if e.delivery == Delivery::Request {
            "request"
        } else {
            "notification"
        },
    );
    if e.deadline_ms != deadline() {
        block.push_str(&format!("deadline_ms = {}\n", e.deadline_ms));
    }
    if let Some(v) = e.on_error {
        block.push_str(match v {
            OnError::Allow => "on_error = \"allow\"\n",
            OnError::Deny => "on_error = \"deny\"\n",
        });
    }
    if let Some(v) = &e.token_env {
        block.push_str(&format!("token_env = \"{v}\"\n"));
    }
    if let Some(v) = &e.token_file {
        block.push_str(&format!(
            "token_file = \"{}\"\n",
            v.replace('\\', "\\\\").replace('"', "\\\"")
        ));
    }
    if !text.is_empty() {
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push('\n');
    }
    text.push_str(&block);
    write(file, &text)
}

/// Drops the block named `name`; false when `file` has none.
pub fn remove(file: &Path, name: &str) -> Result<bool, String> {
    let text = read(file)?;
    let Some((a, b)) = named(&text, name)? else {
        return Ok(false);
    };
    let lines: Vec<&str> = text.lines().collect();
    let mut keep: Vec<&str> = lines[..a].to_vec();
    keep.extend(&lines[b..]);
    if keep
        .get(a.wrapping_sub(1))
        .is_some_and(|l| l.trim().is_empty())
        && keep.get(a).is_none_or(|l| l.trim().is_empty())
    {
        keep.remove(a - 1);
    }
    let mut out = keep.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    write(file, &out)?;
    Ok(true)
}

/// Sets `enabled` in the block named `name`; false when `file` has none.
pub fn set_enabled(file: &Path, name: &str, on: bool) -> Result<bool, String> {
    let text = read(file)?;
    let Some((a, b)) = named(&text, name)? else {
        return Ok(false);
    };
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let line = format!("enabled = {on}");
    match (a + 1..b).find(|&i| lines[i].trim_start().starts_with("enabled")) {
        Some(i) => lines[i] = line,
        None => lines.insert(a + 1, line),
    }
    let mut out = lines.join("\n");
    out.push('\n');
    write(file, &out)?;
    Ok(true)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handshake {
    Registered,
    Updated,
    Unregistered,
}

/// What `probe` found.
#[derive(Debug, Clone)]
pub struct Probe {
    pub ms: u64,
    pub name: Option<String>,
    /// Events the endpoint's discovery document does not accept.
    pub missing: Vec<String>,
    /// The endpoint has no discovery document, or it is invalid.
    pub discovery: Result<(), String>,
    pub handshake: Result<(), String>,
}

fn info() -> ClientInfo {
    ClientInfo {
        name: "plasma".into(),
        version: Some(env!("CARGO_PKG_VERSION").into()),
        harness: None,
    }
}

/// Sends the `client.*` event the protocol defines for adding, changing or
/// removing a server. A server that does not know it is reachable all the
/// same, so a "method not found" reply is not a failure.
pub async fn handshake(b: &Binding, how: Handshake) -> Result<u64, String> {
    let c = client_for(b, |_| {})?;
    let schema =
        ResultSchema::<Value>::new(json!({ "type": "object" })).map_err(|e| e.to_string())?;
    let t0 = std::time::Instant::now();
    let r = match how {
        Handshake::Registered => {
            c.request(
                &ClientRegisteredParams {
                    client: info(),
                    events: b.events.clone(),
                },
                &schema,
            )
            .await
        }
        Handshake::Updated => {
            c.request(
                &ClientUpdatedParams {
                    client: info(),
                    events: b.events.clone(),
                },
                &schema,
            )
            .await
        }
        Handshake::Unregistered => {
            c.request(&ClientUnregisteredParams { client: info() }, &schema)
                .await
        }
    };
    let ms = u64::try_from(t0.elapsed().as_millis()).unwrap_or(u64::MAX);
    match r {
        Ok(_) | Err(ClientError::Callback { code: -32601, .. }) => Ok(ms),
        Err(e) => Err(e.to_string()),
    }
}

/// Reads the endpoint's discovery document and runs the `client.updated`
/// handshake, so a user sees latency and whether the events they chose are
/// ones the server takes.
pub async fn probe(b: &Binding) -> Probe {
    let doc = aclp::discover(
        &b.url,
        DiscoverOptions::new().timeout(std::time::Duration::from_millis(b.deadline_ms)),
    )
    .await;
    let (name, missing, discovery) = match &doc {
        Ok(d) => (
            d.name.clone(),
            b.events
                .iter()
                .filter(|e| !d.events.contains(e))
                .cloned()
                .collect(),
            Ok(()),
        ),
        Err(e) => (None, Vec::new(), Err(e.to_string())),
    };
    let t0 = std::time::Instant::now();
    let handshake = handshake(b, Handshake::Updated).await;
    Probe {
        ms: handshake
            .as_ref()
            .copied()
            .unwrap_or_else(|_| u64::try_from(t0.elapsed().as_millis()).unwrap_or(u64::MAX)),
        name,
        missing,
        discovery,
        handshake: handshake.map(|_| ()),
    }
}

/// Events to bind for a server found by discovery: the guarded ones it
/// answers as requests, else every one it accepts that plasma emits.
pub async fn discover(url: &str) -> Result<(Option<String>, Vec<String>, Delivery), String> {
    let d = aclp::discover(url, DiscoverOptions::new())
        .await
        .map_err(|e| format!("{url}: {e}"))?;
    let ask: Vec<String> = d
        .requests
        .iter()
        .filter(|e| GUARDED.contains(&e.as_str()))
        .cloned()
        .collect();
    if !ask.is_empty() {
        return Ok((d.name, ask, Delivery::Request));
    }
    let tell: Vec<String> = d
        .events
        .iter()
        .filter(|e| EMITTED.contains(&e.as_str()))
        .cloned()
        .collect();
    if tell.is_empty() {
        return Err(format!("{url}: the server accepts no event plasma emits"));
    }
    Ok((d.name, tell, Delivery::Notification))
}
