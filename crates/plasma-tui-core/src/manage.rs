use std::collections::BTreeSet;
use std::fmt;

use plasma_protocol::{McpCandidate, McpConfig};

use crate::app::AppState;
use crate::msg::{Effect, Msg};
use crate::overlay::Overlay;
use crate::slash::{tell, warn};
use crate::update::push_overlay;

const ROWS: usize = 3;

#[derive(Clone, PartialEq, Eq)]
pub struct Secret(pub String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpSave {
    pub name: String,
    pub edit: bool,
    pub layer: Option<String>,
    pub url: Option<String>,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub env: Vec<(String, Option<Secret>)>,
    pub headers: Vec<(String, Option<Secret>)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    SubagentRows,
    McpAdd,
    McpEdit,
    ConnectKey {
        integration: String,
    },
    ConnectChoice {
        integration: String,
        oauth_method: String,
    },
    ConnectCustom,
    ConnectOAuthCode {
        integration: String,
        attempt: String,
    },
}

#[derive(Clone, PartialEq, Eq)]
pub struct Field {
    pub key: String,
    pub label: String,
    pub value: String,
    pub hint: &'static str,
    pub choices: &'static [&'static str],
    pub secret: bool,
    pub locked: bool,
    pub only: Option<&'static str>,
}

impl fmt::Debug for Field {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Field({}, {} chars)", self.key, self.value.len())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Form {
    pub kind: Kind,
    pub fields: Vec<Field>,
    pub error: Option<String>,
    pub busy: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Confirm {
    Mcp(String),
    Dismiss(String),
}

#[derive(Debug, Clone, Default)]
pub struct Manage {
    pub form: Option<Form>,
    pub cands: Vec<McpCandidate>,
    pub picks: BTreeSet<String>,
    pub confirm: Option<Confirm>,
}

fn field(key: &str, label: &str, hint: &'static str) -> Field {
    Field {
        key: key.to_owned(),
        label: label.to_owned(),
        value: String::new(),
        hint,
        choices: &[],
        secret: false,
        locked: false,
        only: None,
    }
}

fn choice(key: &str, label: &str, choices: &'static [&'static str]) -> Field {
    Field {
        value: choices[0].to_owned(),
        choices,
        ..field(key, label, "")
    }
}

fn only(mut f: Field, kind: &'static str) -> Field {
    f.only = Some(kind);
    f
}

const WHERE: &[&str] = &["global", "project"];

impl Form {
    pub fn mcp(edit: Option<&McpConfig>) -> Self {
        let url = edit.is_some_and(|c| c.url.is_some());
        let mut kind = choice("type", "type", &["url", "stdio"]);
        let mut name = field("name", "name", "letters, digits, - and _");
        let mut fields = Vec::new();
        let lines = |what: &'static str,
                     kind: &'static str,
                     label: &str,
                     hint: &'static str,
                     secret: bool,
                     refs: &[plasma_protocol::McpRef]| {
            let n = ROWS.max(refs.len() + 1);
            (0..n)
                .map(|i| {
                    let mut f = only(field(&format!("{what}{i}"), label, hint), kind);
                    f.secret = secret;
                    if let Some(r) = refs.get(i) {
                        f.value = format!("{}={}", r.name, r.reference.clone().unwrap_or_default());
                    }
                    f
                })
                .collect::<Vec<_>>()
        };
        let (headers, env) = edit.map_or((&[][..], &[][..]), |c| (&c.headers[..], &c.env[..]));
        let mut u = only(field("url", "url", "https://host/mcp"), "url");
        let mut cmd = only(
            field("command", "command", "the command and its arguments"),
            "stdio",
        );
        if let Some(c) = edit {
            name.value.clone_from(&c.name);
            name.locked = true;
            kind.value = if url { "url" } else { "stdio" }.to_owned();
            kind.locked = true;
            u.value = c.url.clone().unwrap_or_default();
            cmd.value = c
                .command
                .iter()
                .chain(&c.args)
                .map(|word| quote_word(word))
                .collect::<Vec<_>>()
                .join(" ");
        }
        fields.extend([name, kind, u, cmd]);
        fields.extend(lines(
            "header",
            "url",
            "header",
            "NAME=value, NAME=${ENV} or NAME=@file:PATH",
            true,
            headers,
        ));
        fields.extend(lines(
            "env",
            "stdio",
            "env",
            "NAME=value, NAME=${ENV} or NAME=@file:PATH",
            true,
            env,
        ));
        if edit.is_none() {
            fields.push(choice("where", "where", WHERE));
        }
        Self {
            kind: if edit.is_some() {
                Kind::McpEdit
            } else {
                Kind::McpAdd
            },
            fields,
            error: None,
            busy: false,
        }
    }

    pub fn connect_key(integration: &str) -> Self {
        let mut key = field("key", "api key", "paste API key");
        key.secret = true;
        Self {
            kind: Kind::ConnectKey {
                integration: integration.to_owned(),
            },
            fields: vec![key],
            error: None,
            busy: false,
        }
    }

    pub fn connect_choice(integration: &str, oauth_method: &str) -> Self {
        let method = choice("type", "method", &["oauth", "api key"]);
        let mut key = only(field("key", "api key", "API key or setup token"), "api key");
        key.secret = true;
        Self {
            kind: Kind::ConnectChoice {
                integration: integration.to_owned(),
                oauth_method: oauth_method.to_owned(),
            },
            fields: vec![method, key],
            error: None,
            busy: false,
        }
    }

    pub fn connect_custom() -> Self {
        let name = field("name", "name", "letters, digits, - and _");
        let wire = choice(
            "wire",
            "wire",
            &["openai-chat", "openai-responses", "anthropic", "gemini"],
        );
        let url = field(
            "url",
            "url",
            "https://api.example.com/v1 or http://localhost:8000/v1",
        );
        let mut key = field("key", "api key", "optional API key");
        key.secret = true;
        Self {
            kind: Kind::ConnectCustom,
            fields: vec![name, wire, url, key],
            error: None,
            busy: false,
        }
    }

    pub fn connect_oauth_code(integration: &str, attempt: &str) -> Self {
        let code = field("code", "code", "paste code#state from browser");
        Self {
            kind: Kind::ConnectOAuthCode {
                integration: integration.to_owned(),
                attempt: attempt.to_owned(),
            },
            fields: vec![code],
            error: None,
            busy: false,
        }
    }

    pub fn is_connect(&self) -> bool {
        matches!(
            self.kind,
            Kind::ConnectKey { .. }
                | Kind::ConnectChoice { .. }
                | Kind::ConnectCustom
                | Kind::ConnectOAuthCode { .. }
        )
    }

    fn val(&self, key: &str) -> &str {
        self.fields
            .iter()
            .find(|f| f.key == key)
            .map_or("", |f| f.value.trim())
    }

    pub fn visible(&self) -> Vec<usize> {
        let kind = self.val("type");
        self.fields
            .iter()
            .enumerate()
            .filter(|(_, f)| f.only.is_none_or(|o| o == kind))
            .map(|(i, _)| i)
            .collect()
    }

    pub fn show(&self, f: &Field) -> String {
        self.show_with(f, "\u{2022}")
    }

    pub fn show_with(&self, f: &Field, mask: &str) -> String {
        if !f.secret {
            return f.value.clone();
        }
        if (f.key.starts_with("header") || f.key.starts_with("env"))
            && let Some(at) = f.value.find(['=', ':'])
        {
            let sep = &f.value[at..at + 1];
            let k = &f.value[..at];
            let rest = &f.value[at + 1..];
            let trimmed = rest.trim_start();
            let pad = &rest[..rest.len() - trimmed.len()];
            if !(trimmed.starts_with("${") || trimmed.starts_with('@') || trimmed.is_empty()) {
                return format!(
                    "{k}{sep}{pad}{}",
                    mask.repeat(trimmed.chars().count().min(12))
                );
            }
            return f.value.clone();
        }
        if !(f.value.starts_with("${") || f.value.starts_with('@') || f.value.is_empty()) {
            return mask.repeat(f.value.chars().count().min(20));
        }
        f.value.clone()
    }

    pub fn summary(&self) -> String {
        match &self.kind {
            Kind::SubagentRows => "save subagent rows".to_string(),
            Kind::McpAdd | Kind::McpEdit => {
                let name = self.val("name");
                let name = if name.is_empty() { "NAME" } else { name };
                let at = if self.val("where") == "project" {
                    ".plasma/config.toml"
                } else {
                    "~/.plasma/config.toml"
                };
                if self.kind == Kind::McpAdd {
                    format!("[mcp.{name}] -> {at}")
                } else {
                    format!("update [mcp.{name}]")
                }
            }
            Kind::ConnectKey { integration } => {
                format!("save key -> credentials/{integration}")
            }
            Kind::ConnectChoice { integration, .. } => {
                if self.val("type") == "oauth" {
                    format!("open {integration} login in browser")
                } else {
                    format!("save key -> credentials/{integration}")
                }
            }
            Kind::ConnectCustom => {
                let name = self.val("name");
                let name = if name.is_empty() { "NAME" } else { name };
                let wire = self.val("wire");
                format!("[providers.{name}] ({wire}) -> ~/.plasma/config.toml")
            }
            Kind::ConnectOAuthCode { integration, .. } => {
                format!("complete {integration} OAuth login")
            }
        }
    }

    pub fn insert(&mut self, row: usize, c: char) {
        let Some(&i) = self.visible().get(row) else {
            return;
        };
        if !self.fields[i].choices.is_empty() {
            if c == ' ' {
                self.cycle(row);
            }
            return;
        }
        let f = &mut self.fields[i];
        if f.locked {
            return;
        }
        f.value.push(c);
        self.error = None;
    }

    pub fn backspace(&mut self, row: usize) {
        let Some(&i) = self.visible().get(row) else {
            return;
        };
        let f = &mut self.fields[i];
        if f.locked || !f.choices.is_empty() {
            return;
        }
        if let Some((idx, _)) =
            unicode_segmentation::UnicodeSegmentation::grapheme_indices(f.value.as_str(), true)
                .next_back()
        {
            f.value.truncate(idx);
        }
        self.error = None;
    }

    pub fn cycle(&mut self, row: usize) -> bool {
        let Some(&i) = self.visible().get(row) else {
            return false;
        };
        let f = &mut self.fields[i];
        if f.choices.is_empty() {
            return false;
        }
        if !f.locked {
            let at = f.choices.iter().position(|c| *c == f.value).unwrap_or(0);
            f.value = f.choices[(at + 1) % f.choices.len()].to_owned();
            self.error = None;
        }
        true
    }

    fn entries(&self, what: &str) -> Result<Vec<(String, Option<Secret>)>, String> {
        let kind = self.val("type");
        let mut out = Vec::new();
        for f in self.fields.iter().filter(|f| {
            f.only == Some(if what == "header" { "url" } else { "stdio" })
                && f.key.starts_with(what)
        }) {
            let line = f.value.trim();
            if line.is_empty() || f.only != Some(kind) {
                continue;
            }
            let at = line
                .find(['=', ':'])
                .ok_or_else(|| format!("{what} `{}` needs the form NAME=value", f.key))?;
            let (k, v) = (line[..at].trim(), line[at + 1..].trim());
            if k.is_empty() {
                return Err(format!("{what} `{}` needs a name before `=`", f.key));
            }
            out.push((k.to_owned(), (!v.is_empty()).then(|| Secret(v.to_owned()))));
        }
        Ok(out)
    }

    pub fn save_mcp(&self) -> Result<McpSave, String> {
        let name = self.val("name");
        if name.is_empty() {
            return Err("name is required".into());
        }
        let url = self.val("type") == "url";
        if url && self.val("url").is_empty() {
            return Err("url is required".into());
        }
        let (command, args) = if url {
            (None, Vec::new())
        } else {
            let mut words = split_words(self.val("command"))?.into_iter();
            let Some(command) = words.next() else {
                return Err("command is required".into());
            };
            (Some(command), words.collect())
        };
        Ok(McpSave {
            name: name.to_owned(),
            edit: self.kind == Kind::McpEdit,
            layer: (self.kind == Kind::McpAdd).then(|| self.val("where").to_owned()),
            url: url.then(|| self.val("url").to_owned()),
            command,
            args,
            env: if url {
                Vec::new()
            } else {
                self.entries("env")?
            },
            headers: if url {
                self.entries("header")?
            } else {
                Vec::new()
            },
        })
    }
}

pub(crate) fn open_subagent_rows(state: &mut AppState) -> Vec<Effect> {
    state.manage.form = Some(Form {
        kind: Kind::SubagentRows,
        fields: vec![field("rows", "rows", "fit or a positive number")],
        error: None,
        busy: false,
    });
    push_overlay(state, Overlay::Form)
}

pub(crate) fn open_mcp(state: &mut AppState, edit: Option<&McpConfig>) -> Vec<Effect> {
    state.manage.form = Some(Form::mcp(edit));
    push_overlay(state, Overlay::Form)
}

pub(crate) fn open_connect_key(state: &mut AppState, integration: &str) -> Vec<Effect> {
    state.manage.form = Some(Form::connect_key(integration));
    push_overlay(state, Overlay::Form)
}

pub(crate) fn open_connect_choice(
    state: &mut AppState,
    integration: &str,
    oauth_method: &str,
) -> Vec<Effect> {
    state.manage.form = Some(Form::connect_choice(integration, oauth_method));
    push_overlay(state, Overlay::Form)
}

pub(crate) fn open_connect_custom(state: &mut AppState) -> Vec<Effect> {
    state.manage.form = Some(Form::connect_custom());
    push_overlay(state, Overlay::Form)
}

pub(crate) fn open_connect_oauth_code(
    state: &mut AppState,
    integration: &str,
    attempt: &str,
) -> Vec<Effect> {
    state.manage.form = Some(Form::connect_oauth_code(integration, attempt));
    push_overlay(state, Overlay::Form)
}

pub(crate) fn open_import(state: &mut AppState) -> Vec<Effect> {
    state.manage.picks.clear();
    let mut effects = push_overlay(state, Overlay::Import);
    if let Some(s) = state.overlays.surface_mut(Overlay::Import) {
        s.begin();
    }
    effects.push(Effect::FetchMcpCandidates);
    effects
}

fn selected(state: &AppState, overlay: Overlay) -> Option<String> {
    let surface = state.overlays.surface(overlay)?;
    let row = crate::overlay::surface_rows(state, surface)
        .items()
        .get(surface.selected())?
        .clone();
    (!row.id.starts_with('@')).then_some(row.id)
}

pub(crate) fn key(state: &mut AppState, overlay: Overlay, c: char) -> Vec<Effect> {
    let confirm = state.manage.confirm.take();
    if let Some(ask) = confirm {
        if c != 'y' {
            tell(state, "kept");
            return Vec::new();
        }
        return match ask {
            Confirm::Mcp(name) => {
                tell(state, &format!("removing {name}"));
                vec![Effect::RemoveMcp { name }]
            }
            Confirm::Dismiss(form_id) => {
                crate::update::update(state, Msg::DismissQuestion { form_id })
            }
        };
    }
    match (overlay, c) {
        (Overlay::Mcp, 'a') => open_mcp(state, None),
        (Overlay::Mcp, 'i') => open_import(state),
        (Overlay::Mcp, 'r') => {
            state.catalog.mcp.begin();
            vec![Effect::FetchMcp]
        }
        (Overlay::Mcp, 'e') => selected(state, overlay)
            .map(|name| vec![Effect::FetchMcpConfig { name }])
            .unwrap_or_default(),
        (Overlay::Mcp, 'd') => ask(state, overlay, Confirm::Mcp),
        (Overlay::Mcp, 'l') => selected(state, overlay)
            .map(|name| {
                tell(state, &format!("logging in to {name}"));
                vec![Effect::LoginMcp { name }]
            })
            .unwrap_or_default(),
        (Overlay::Mcp, 'x') => selected(state, overlay)
            .map(|name| {
                tell(state, &format!("logging out of {name}"));
                vec![Effect::LogoutMcp { name }]
            })
            .unwrap_or_default(),
        (Overlay::Questions, 'd') => dismiss(state, overlay),
        (Overlay::Import, ' ') => {
            if let Some(id) = selected(state, overlay)
                && state.manage.cands.iter().any(|c| c.id == id && !c.skip)
                && !state.manage.picks.remove(&id)
            {
                state.manage.picks.insert(id);
            }
            Vec::new()
        }
        (Overlay::Import, 'a') => {
            let all: Vec<String> = state
                .manage
                .cands
                .iter()
                .filter(|c| !c.skip)
                .map(|c| c.id.clone())
                .collect();
            if all.iter().all(|id| state.manage.picks.contains(id)) {
                state.manage.picks.clear();
            } else {
                state.manage.picks.extend(all);
            }
            Vec::new()
        }
        _ => Vec::new(),
    }
}

fn dismiss(state: &mut AppState, overlay: Overlay) -> Vec<Effect> {
    let Some(form_id) = selected(state, overlay) else {
        return Vec::new();
    };
    let Some(form) = state.requests.forms().iter().find(|f| f.id == form_id) else {
        return Vec::new();
    };
    if crate::is_posted(form) || crate::is_stale(form) {
        return crate::update::update(state, Msg::DismissQuestion { form_id });
    }
    let who = form
        .metadata
        .as_ref()
        .and_then(|m| m.get("agent"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("the agent")
        .to_owned();
    tell(state, &format!("dismiss {who}'s question? y/n"));
    state.manage.confirm = Some(Confirm::Dismiss(form_id));
    Vec::new()
}

fn ask(state: &mut AppState, overlay: Overlay, make: fn(String) -> Confirm) -> Vec<Effect> {
    let Some(name) = selected(state, overlay) else {
        return Vec::new();
    };
    tell(state, &format!("delete {name}? y/n"));
    state.manage.confirm = Some(make(name));
    Vec::new()
}

pub(crate) fn accept_form(state: &mut AppState, row: usize) -> Vec<Effect> {
    let Some(form) = state.manage.form.as_mut() else {
        return Vec::new();
    };
    if form.busy {
        return Vec::new();
    }
    let rows = form.visible().len();
    let single_submit = matches!(
        form.kind,
        Kind::ConnectKey { .. } | Kind::ConnectOAuthCode { .. } | Kind::SubagentRows
    );
    if row < rows && !single_submit {
        if let Some(s) = state.overlays.top_surface_mut() {
            s.move_selection(1, rows + 1);
        }
        return Vec::new();
    }
    let effect = match &form.kind {
        Kind::SubagentRows => match form.val("rows").parse() {
            Ok(rows) => {
                state.settings.subagent_rows = Some(rows);
                state.manage.form = None;
                state.overlays.pop();
                return vec![Effect::PersistSettings(state.settings.clone())];
            }
            Err(message) => Err(String::from(message)),
        },
        Kind::McpAdd | Kind::McpEdit => form.save_mcp().map(|s| Effect::SaveMcp { save: s }),
        Kind::ConnectKey { integration } => {
            let key = form.val("key").to_owned();
            if key.is_empty() {
                Err("api key is required".into())
            } else {
                Ok(Effect::ConnectKey {
                    integration: integration.clone(),
                    key,
                })
            }
        }
        Kind::ConnectChoice {
            integration,
            oauth_method,
        } => {
            if form.val("type") == "oauth" {
                Ok(Effect::ConnectOAuth {
                    integration: integration.clone(),
                    method: oauth_method.clone(),
                })
            } else {
                let key = form.val("key").to_owned();
                if key.is_empty() {
                    Err("api key is required".into())
                } else {
                    Ok(Effect::ConnectKey {
                        integration: integration.clone(),
                        key,
                    })
                }
            }
        }
        Kind::ConnectCustom => {
            let name = form.val("name").to_owned();
            let base_url = form.val("url").to_owned();
            let wire = form.val("wire").to_owned();
            let key = form.val("key").to_owned();
            if name.is_empty() {
                Err("name is required".into())
            } else if base_url.is_empty() {
                Err("base url is required".into())
            } else {
                Ok(Effect::ConnectCustom {
                    name,
                    base_url,
                    key: (!key.is_empty()).then_some(key),
                    wire: Some(wire),
                })
            }
        }
        Kind::ConnectOAuthCode {
            integration,
            attempt,
        } => {
            let code = form.val("code").to_owned();
            if code.is_empty() {
                Err("authorization code is required".into())
            } else {
                Ok(Effect::CompleteOAuth {
                    integration: integration.clone(),
                    attempt: attempt.clone(),
                    code,
                })
            }
        }
    };
    match effect {
        Ok(e) => {
            form.busy = true;
            form.error = None;
            vec![e]
        }
        Err(e) => {
            form.error = Some(e);
            Vec::new()
        }
    }
}

pub(crate) fn failed(state: &mut AppState, message: String) -> Vec<Effect> {
    match state.manage.form.as_mut() {
        Some(f) if state.overlays.top() == Some(Overlay::Form) => {
            f.busy = false;
            f.error = Some(message);
        }
        _ => warn(state, &message),
    }
    Vec::new()
}

pub(crate) fn import_accept(state: &mut AppState) -> Vec<Effect> {
    let mut ids: Vec<String> = state.manage.picks.iter().cloned().collect();
    if ids.is_empty()
        && let Some(id) = selected(state, Overlay::Import)
        && state.manage.cands.iter().any(|c| c.id == id && !c.skip)
    {
        ids.push(id);
    }
    if ids.is_empty() {
        warn(state, "nothing to import; space marks servers");
        return Vec::new();
    }
    tell(state, &format!("importing {}", ids.len()));
    vec![Effect::ImportMcp { ids }]
}

enum Quote {
    None,
    Single,
    Double,
}

fn quote_word(word: &str) -> String {
    if word.is_empty() {
        return "\"\"".to_owned();
    }
    if !word
        .chars()
        .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '\\'))
    {
        return word.to_owned();
    }
    let mut out = String::with_capacity(word.len() + 2);
    out.push('"');
    for c in word.chars() {
        if matches!(c, '"' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

fn split_words(input: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut has_word = false;
    let mut quote = Quote::None;
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Quote::Single => {
                if c == '\'' {
                    quote = Quote::None;
                } else {
                    current.push(c);
                }
            }
            Quote::Double => match c {
                '"' => quote = Quote::None,
                '\\' => match chars.peek().copied() {
                    Some(next @ ('"' | '\\')) => {
                        chars.next();
                        current.push(next);
                    }
                    Some(_) => current.push('\\'),
                    None => return Err("command has a trailing backslash".into()),
                },
                other => current.push(other),
            },
            Quote::None => match c {
                '\'' => {
                    quote = Quote::Single;
                    has_word = true;
                }
                '"' => {
                    quote = Quote::Double;
                    has_word = true;
                }
                '\\' => {
                    let Some(next) = chars.next() else {
                        return Err("command has a trailing backslash".into());
                    };
                    current.push(next);
                    has_word = true;
                }
                c if c.is_whitespace() => {
                    if has_word {
                        words.push(std::mem::take(&mut current));
                        has_word = false;
                    }
                }
                other => {
                    current.push(other);
                    has_word = true;
                }
            },
        }
    }
    if !matches!(quote, Quote::None) {
        return Err("command has an unclosed quote".into());
    }
    if has_word {
        words.push(current);
    }
    Ok(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_key_fields_with_equals_or_colons_are_masked_wholly() {
        let mut form = Form::connect_key("openai");
        form.fields[0].value = "abc123def456==".to_owned();
        assert_eq!(form.show_with(&form.fields[0], "*"), "**************");

        form.fields[0].value = "tenant:secret-token-value".to_owned();
        assert_eq!(form.show_with(&form.fields[0], "*"), "********************");

        form.fields[0].value = "${OPENAI_API_KEY}".to_owned();
        assert_eq!(form.show_with(&form.fields[0], "*"), "${OPENAI_API_KEY}");

        let mut mcp = Form::mcp(None);
        let header = mcp
            .fields
            .iter_mut()
            .find(|f| f.key == "header0")
            .unwrap_or_else(|| panic!("header0 field"));
        header.value = "Authorization: Bearer secret".to_owned();
        let shown = {
            let field = header.clone();
            mcp.show_with(&field, "*")
        };
        assert_eq!(shown, "Authorization: ************");

        let env = mcp
            .fields
            .iter_mut()
            .find(|f| f.key == "env0")
            .unwrap_or_else(|| panic!("env0 field"));
        env.value = "API_TOKEN=topsecret".to_owned();
        let shown = {
            let field = env.clone();
            mcp.show_with(&field, "*")
        };
        assert_eq!(shown, "API_TOKEN=*********");
    }

    #[test]
    fn mcp_stdio_command_and_args_round_trip_spaces_and_quotes() -> Result<(), String> {
        let cfg = McpConfig {
            name: "docs".to_owned(),
            file: String::new(),
            url: None,
            command: Some("/Applications/My Server/bin".to_owned()),
            args: vec![
                "--dir".to_owned(),
                "path with spaces".to_owned(),
                "--label=say \"hi\"".to_owned(),
                "it's fine".to_owned(),
                r"back\slash".to_owned(),
                String::new(),
            ],
            env: Vec::new(),
            headers: Vec::new(),
            tools: Vec::new(),
            timeout_seconds: None,
        };
        let form = Form::mcp(Some(&cfg));
        let saved = form.save_mcp()?;
        assert_eq!(saved.command, cfg.command);
        assert_eq!(saved.args, cfg.args);

        let parsed = split_words(r#"npx -y 'my pkg' --arg="a b" foo\ bar"#)?;
        assert_eq!(parsed, vec!["npx", "-y", "my pkg", "--arg=a b", "foo bar"]);
        assert!(split_words("npx \"unclosed").is_err());
        assert!(split_words("npx 'unclosed").is_err());
        Ok(())
    }
}
