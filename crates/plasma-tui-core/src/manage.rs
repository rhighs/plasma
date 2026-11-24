//! What `/mcp` and `/aclp` open to change the config: the add and edit forms,
//! the delete confirmation and the import checklist. Pure state; the server
//! owns every file write, and a typed secret leaves only inside an effect.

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
pub struct AclpSave {
    pub name: String,
    pub url: String,
    pub events: Vec<String>,
    pub delivery: String,
    pub token: Option<String>,
    pub global: bool,
    pub preset: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    McpAdd,
    McpEdit,
    AclpAdd,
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
    Aclp(String),
    Stem(String),
    Dismiss(String),
}

#[derive(Debug, Clone, Default)]
pub struct Manage {
    pub form: Option<Form>,
    pub cands: Vec<McpCandidate>,
    pub picks: BTreeSet<String>,
    pub confirm: Option<Confirm>,
}

impl Manage {
    pub fn endurance(&self) -> bool {
        self.cands
            .iter()
            .any(|c| c.id == "endurance:endurance" && !c.skip)
    }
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
                .cloned()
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

    pub fn aclp() -> Self {
        let mut token = field(
            "token",
            "token",
            "an environment variable name or @file:PATH; blank for none",
        );
        token.secret = false;
        Self {
            kind: Kind::AclpAdd,
            fields: vec![
                field("name", "name", "letters, digits, - _ and ."),
                field("url", "url", "https://host/events"),
                choice("delivery", "delivery", &["request", "notification"]),
                field(
                    "events",
                    "events",
                    "comma list; blank reads them from the server",
                ),
                token,
                choice("where", "where", WHERE),
            ],
            error: None,
            busy: false,
        }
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
        if !f.secret {
            return f.value.clone();
        }
        match f.value.split_once('=') {
            Some((k, v)) if !(v.starts_with("${") || v.starts_with('@') || v.is_empty()) => {
                format!("{k}={}", "\u{2022}".repeat(v.chars().count().min(12)))
            }
            _ => f.value.clone(),
        }
    }

    pub fn summary(&self) -> String {
        let name = self.val("name");
        let name = if name.is_empty() { "NAME" } else { name };
        let at = if self.val("where") == "project" {
            ".plasma/config.toml of this project"
        } else {
            "~/.plasma/config.toml"
        };
        match self.kind {
            Kind::McpAdd => format!("will write [mcp.{name}] to {at}"),
            Kind::McpEdit => format!("will update [mcp.{name}]"),
            Kind::AclpAdd => format!("will write [[aclp]] {name} to {at}"),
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
        f.value.pop();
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
        let mut words = self.val("command").split_whitespace().map(str::to_owned);
        let command = if url { None } else { words.next() };
        if url && self.val("url").is_empty() {
            return Err("url is required".into());
        }
        if !url && command.is_none() {
            return Err("command is required".into());
        }
        Ok(McpSave {
            name: name.to_owned(),
            edit: self.kind == Kind::McpEdit,
            layer: (self.kind == Kind::McpAdd).then(|| self.val("where").to_owned()),
            url: url.then(|| self.val("url").to_owned()),
            command,
            args: if url { Vec::new() } else { words.collect() },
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

    pub fn save_aclp(&self) -> Result<AclpSave, String> {
        let (name, url) = (self.val("name"), self.val("url"));
        if name.is_empty() || url.is_empty() {
            return Err("name and url are required".into());
        }
        Ok(AclpSave {
            name: name.to_owned(),
            url: url.to_owned(),
            events: self
                .val("events")
                .split(',')
                .map(str::trim)
                .filter(|e| !e.is_empty())
                .map(str::to_owned)
                .collect(),
            delivery: self.val("delivery").to_owned(),
            token: Some(self.val("token").to_owned()).filter(|t| !t.is_empty()),
            global: self.val("where") != "project",
            preset: None,
        })
    }
}

pub(crate) fn open_mcp(state: &mut AppState, edit: Option<&McpConfig>) -> Vec<Effect> {
    state.manage.form = Some(Form::mcp(edit));
    push_overlay(state, Overlay::Form)
}

pub(crate) fn open_aclp(state: &mut AppState) -> Vec<Effect> {
    state.manage.form = Some(Form::aclp());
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
            Confirm::Aclp(name) => {
                tell(state, &format!("removing {name}"));
                vec![Effect::RemoveAclp { name }]
            }
            Confirm::Stem(name) => {
                tell(state, &format!("removing {name}"));
                vec![Effect::RemoveStem { name }]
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
        (Overlay::Aclp, 'r') => {
            state.catalog.aclp.begin();
            vec![Effect::FetchAclp]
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
        (Overlay::Stems, 'n') => {
            state.overlays.close(Overlay::Stems);
            crate::slash::germinate(state)
        }
        (Overlay::Stems, 'r') => selected(state, overlay)
            .map(|name| {
                tell(state, &format!("running {name}"));
                vec![Effect::RunStem { name }]
            })
            .unwrap_or_default(),
        (Overlay::Stems, 'p') => selected(state, overlay)
            .and_then(|name| {
                let stem = state.catalog.stems.items.iter().find(|s| s.name == name)?;
                Some(vec![Effect::SetStem {
                    enabled: Some(!stem.enabled),
                    model: None,
                    name,
                }])
            })
            .unwrap_or_default(),
        (Overlay::Stems, 'm') => selected(state, overlay)
            .map(|name| {
                state.stem_model = Some(name);
                push_overlay(state, Overlay::Models)
            })
            .unwrap_or_default(),
        (Overlay::Stems, 'd') => ask(state, overlay, Confirm::Stem),
        (Overlay::Questions, 'd') => dismiss(state, overlay),
        (Overlay::Aclp, 'a') => open_aclp(state),
        (Overlay::Aclp, 'd') => ask(state, overlay, Confirm::Aclp),
        (Overlay::Aclp, 't') => selected(state, overlay)
            .map(|name| {
                tell(state, &format!("testing {name}"));
                vec![Effect::TestAclp { name }]
            })
            .unwrap_or_default(),
        (Overlay::Aclp, 'e' | ' ') => selected(state, overlay)
            .and_then(|name| {
                let server = state.catalog.aclp.items.iter().find(|s| s.name == name)?;
                Some(vec![Effect::SetAclp {
                    enabled: server.state == "disabled",
                    name,
                }])
            })
            .unwrap_or_default(),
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
    tell(state, &format!("dismiss? this ends {who}'s wait · y/n"));
    state.manage.confirm = Some(Confirm::Dismiss(form_id));
    Vec::new()
}

fn ask(state: &mut AppState, overlay: Overlay, make: fn(String) -> Confirm) -> Vec<Effect> {
    let Some(name) = selected(state, overlay) else {
        return Vec::new();
    };
    tell(
        state,
        &format!("delete {name}? y confirms, any other key keeps it"),
    );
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
    if row < rows {
        if let Some(s) = state.overlays.top_surface_mut() {
            s.move_selection(1, rows + 1);
        }
        return Vec::new();
    }
    let effect = match form.kind {
        Kind::McpAdd | Kind::McpEdit => form.save_mcp().map(|s| Effect::SaveMcp { save: s }),
        Kind::AclpAdd => form.save_aclp().map(|s| Effect::AddAclp { save: s }),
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
