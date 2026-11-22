use std::path::{Path, PathBuf};

use plasma_provider::Tool;
use plasma_tools::Output;
use serde_json::{Value, json};

use crate::stem::{self, Cron, Def};
use crate::{Error, Kernel, NewSession, Result, Session};

const SKIPPED: &str = "stem.skipped";
const CHECK_LIMIT: usize = 2000;
const CHECK_SECS: u64 = 30;

pub const TOOLS: [&str; 4] = ["stem_create", "stem_update", "stem_list", "stem_run"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub session_id: String,
    pub started: i64,
    pub trigger: String,
    pub status: String,
    pub running: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Info {
    pub name: String,
    pub description: String,
    pub schedule: Option<String>,
    pub next: Option<i64>,
    pub enabled: bool,
    pub dir: String,
    pub file: PathBuf,
    pub error: Option<String>,
    pub triggers: Vec<String>,
    pub last: Option<Run>,
    pub model: Option<String>,
    pub check: Option<String>,
    pub instructions: String,
    pub memory: Option<PathBuf>,
}

type Snap = std::collections::BTreeMap<String, (u64, u128)>;

/// What a stem's triggers saw on the previous tick.
#[derive(Default)]
pub(crate) struct Seen {
    snap: Option<Snap>,
    pending: Option<Snap>,
    head: Option<String>,
}

const WALK_FILES: usize = 5000;
const WALK_DEPTH: usize = 8;
const SKIP: [&str; 4] = [".git", "node_modules", "target", ".venv"];

fn snapshot(dir: &str, patterns: &[String], home: Option<&Path>) -> Option<Snap> {
    let set = stem::globs(patterns)
        .ok()
        .filter(|_| !patterns.is_empty())?;
    let root = Path::new(dir);
    let allows = plasma_tools::walk_allows(root, home);
    let mut out = Snap::new();
    let mut todo = vec![(root.to_owned(), 0usize)];
    while let Some((d, depth)) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let Ok(t) = e.file_type() else { continue };
            let p = e.path();
            if t.is_dir() {
                let skip = e.file_name().to_str().is_some_and(|n| SKIP.contains(&n));
                if !skip && depth < WALK_DEPTH && allows(&p) {
                    todo.push((p, depth + 1));
                }
            } else if t.is_file()
                && let Ok(rel) = p.strip_prefix(root)
                && set.is_match(rel)
                && let Ok(m) = e.metadata()
            {
                let nanos = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos());
                out.insert(rel.to_string_lossy().into_owned(), (m.len(), nanos));
                if out.len() >= WALK_FILES {
                    return Some(out);
                }
            }
        }
    }
    Some(out)
}

fn git_head(dir: &str) -> Option<String> {
    let o = std::process::Command::new("git")
        .args(["-C", dir, "rev-parse", "HEAD"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&o.stdout).trim().to_owned()).filter(|h| !h.is_empty())
}

fn changed(old: &Snap, new: &Snap) -> String {
    let mut paths: Vec<&str> = new
        .iter()
        .filter(|(k, v)| old.get(*k) != Some(v))
        .map(|(k, _)| k.as_str())
        .chain(
            old.keys()
                .filter(|k| !new.contains_key(*k))
                .map(String::as_str),
        )
        .collect();
    paths.sort_unstable();
    let more = paths.len().saturating_sub(10);
    paths.truncate(10);
    let tail = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    format!(" Changed: {}{tail}.", paths.join(", "))
}

pub fn is_stem_session(s: &Session) -> bool {
    s.agent.as_deref() == Some(stem::AGENT) && s.parent_id.is_none()
}

fn is_run(s: &Session) -> bool {
    s.metadata.as_ref().is_some_and(|m| m.get("stem").is_some())
}

fn run_of(s: &Session, running: bool) -> Option<Run> {
    let m = s.metadata.as_ref()?;
    m.get("stem")?;
    Some(Run {
        session_id: s.id.clone(),
        started: s.created,
        trigger: m
            .get("trigger")
            .and_then(Value::as_str)
            .unwrap_or("manual")
            .to_owned(),
        status: s.status.clone(),
        running,
        reason: None,
    })
}

fn str_of<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str).map(str::trim)
}

const GERMINATE: &str = "You are in stem creation mode. A stem is a scheduled agent kept as a markdown file in ~/.plasma/stems; the server runs it on its own and keeps a memory file for it. Interview the user with the question tool, in one short round: the job, when it runs (turn plain words into a 5-field cron in local time; none means manual only), the directory it works in and what it may touch. Do not ask about the model: it runs on the default, and the user picks another from the configured models with m in /stem. Then call stem_create with complete instructions (the stem runs alone, fully autonomous, with only that text and its memory file), call stem_run once to test it, report what happened and confirm. Use stem_update to adjust a stem.";

impl Kernel {
    /// A stem run and every subagent under it run unattended.
    pub(crate) fn in_stem_run(&self, s: &Session) -> bool {
        let mut cur = s.clone();
        loop {
            if is_run(&cur) {
                return true;
            }
            let Some(p) = cur.parent_id.as_deref().and_then(|p| self.session(p).ok()) else {
                return false;
            };
            cur = p;
        }
    }

    fn stems_dir(&self) -> Option<&Path> {
        self.inner.cfg.stems.as_deref()
    }

    fn stem_load(&self) -> Vec<stem::Loaded> {
        let Some(dir) = self.stems_dir() else {
            return Vec::new();
        };
        let roots = self
            .inner
            .cfg
            .stem_projects
            .clone()
            .unwrap_or_else(crate::prompt::trusted);
        stem::load(dir, &roots)
    }

    fn offset(&self) -> i64 {
        self.inner.cfg.utc_offset.unwrap_or_else(stem::local_offset)
    }

    fn stem_def(&self, name: &str) -> Result<Def> {
        self.stems_dir()
            .ok_or_else(|| Error::Config("stems are off".into()))?;
        self.stem_load()
            .into_iter()
            .find(|l| l.name == name)
            .ok_or_else(|| Error::Invalid(format!("no stem {name}")))?
            .def
            .map_err(Error::Invalid)
    }

    pub fn stem_runs(&self, name: &str, limit: usize) -> Result<Vec<Run>> {
        let all = self.read(|r| Ok(r.sessions()?.val))?;
        let mut runs: Vec<Run> = all
            .iter()
            .filter(|s| {
                s.metadata
                    .as_ref()
                    .and_then(|m| m.get("stem"))
                    .and_then(Value::as_str)
                    == Some(name)
            })
            .filter_map(|s| run_of(s, self.running(&s.id)))
            .collect();
        for e in self.read(|r| Ok(r.aggregate(&format!("stem:{name}"))?))? {
            if e.kind == SKIPPED {
                runs.push(Run {
                    session_id: String::new(),
                    started: e.created,
                    trigger: str_of(&e.data, "trigger").unwrap_or("schedule").to_owned(),
                    status: "skipped".into(),
                    running: false,
                    reason: str_of(&e.data, "reason").map(str::to_owned),
                });
            }
        }
        runs.sort_by_key(|r| std::cmp::Reverse(r.started));
        runs.truncate(limit);
        Ok(runs)
    }

    pub fn stems(&self, now_ms: i64) -> Result<Vec<Info>> {
        let off = self.offset();
        let mut out = Vec::new();
        for l in self.stem_load() {
            let last = self.stem_runs(&l.name, 1)?.into_iter().next();
            out.push(match l.def {
                Ok(d) => Info {
                    next: d
                        .enabled
                        .then(|| d.cron())
                        .flatten()
                        .and_then(|c| c.next(now_ms / 1000, off))
                        .map(|t| t * 1000),
                    name: d.name,
                    description: d.description,
                    schedule: d.schedule,
                    enabled: d.enabled,
                    dir: d.dir,
                    file: d.file,
                    error: None,
                    triggers: d
                        .watch
                        .iter()
                        .map(|w| format!("watch {w}"))
                        .chain(d.git.then(|| "git".to_owned()))
                        .collect(),
                    last,
                    model: d.model,
                    check: d.check,
                    instructions: d.body,
                    memory: Some(d.memory),
                },
                Err(e) => Info {
                    name: l.name,
                    description: String::new(),
                    schedule: None,
                    next: None,
                    enabled: false,
                    dir: String::new(),
                    file: l.file,
                    error: Some(e),
                    triggers: Vec::new(),
                    last,
                    model: None,
                    check: None,
                    instructions: String::new(),
                    memory: None,
                },
            });
        }
        Ok(out)
    }

    /// Starts one run of `name` as a session of its own and returns its id.
    pub async fn stem_run(&self, name: &str, trigger: &str) -> Result<String> {
        self.stem_start(name, trigger, "").await
    }

    async fn stem_start(&self, name: &str, trigger: &str, detail: &str) -> Result<String> {
        let d = self.stem_def(name)?;
        if let Some(r) = self.stem_runs(name, 1)?.first().filter(|r| r.running) {
            return Err(Error::Busy(r.session_id.clone()));
        }
        if !Path::new(&d.dir).is_dir() {
            let e = Error::Invalid(format!("{} is not a directory", d.dir));
            return Err(self.stem_skip(name, trigger, e).await);
        }
        let extra = if trigger != "manual" && d.check.is_some() {
            match self.check(&d).await {
                Ok(out) => out,
                Err(reason) => {
                    self.stem_note(name, trigger, &reason).await?;
                    return Err(Error::Invalid(format!("skipped by check: {reason}")));
                }
            }
        } else {
            String::new()
        };
        let mem = d.memory.clone();
        if !mem.exists() {
            if let Some(parent) = mem.parent() {
                std::fs::create_dir_all(parent).map_err(|e| Error::Config(e.to_string()))?;
            }
            std::fs::write(&mem, "")
                .map_err(|e| Error::Config(format!("{}: {e}", mem.display())))?;
        }
        let made = self
            .create(NewSession {
                title: format!("stem:{name}"),
                directory: d.dir.clone(),
                model: d.model.clone(),
                ..NewSession::default()
            })
            .await;
        let sid = match made {
            Ok(sid) => sid,
            Err(e) => return Err(self.stem_skip(name, trigger, e).await),
        };
        self.set_metadata(&sid, json!({ "stem": name, "trigger": trigger }))
            .await?;
        let mut text = format!("Run ({trigger}).{detail} Do the job in your instructions now.");
        if !extra.trim().is_empty() {
            text.push_str(&format!("\n\ncheck output:\n{}", extra.trim()));
        }
        self.prompt(&sid, &crate::id("stem"), &text).await?;
        Ok(sid)
    }

    async fn stem_note(&self, name: &str, trigger: &str, reason: &str) -> Result<()> {
        self.append(vec![crate::ev(
            &format!("stem:{name}"),
            SKIPPED,
            json!({ "trigger": trigger, "reason": reason }),
        )])
        .await?;
        Ok(())
    }

    /// A scheduled start that cannot happen is recorded, so it covers its
    /// slot instead of failing unseen on every tick.
    async fn stem_skip(&self, name: &str, trigger: &str, e: Error) -> Error {
        if trigger != "manual" {
            let _ = self.stem_note(name, trigger, &e.to_string()).await;
        }
        e
    }

    async fn check(&self, d: &Def) -> std::result::Result<String, String> {
        let (cmd, dir) = (d.check.clone().unwrap_or_default(), d.dir.clone());
        tokio::task::spawn_blocking(move || run_check(&cmd, &dir))
            .await
            .map_err(|e| e.to_string())?
    }

    /// Fires every enabled stem whose latest scheduled time has passed since
    /// its last run, once; a stem still running is skipped.
    pub async fn stem_tick(&self, now_ms: i64) -> Vec<(String, String)> {
        let (now, off) = (now_ms / 1000, self.offset());
        let mut fired = Vec::new();
        let loaded = self.stem_load();
        let mut active = loaded
            .iter()
            .filter(|l| {
                self.stem_runs(&l.name, 1)
                    .is_ok_and(|r| r.first().is_some_and(|r| r.running))
            })
            .count();
        let cap = self.inner.cfg.max_agents.unwrap_or(usize::MAX);
        for l in loaded {
            let Ok(d) = l.def else { continue };
            if !d.enabled {
                continue;
            }
            let Ok(runs) = self.stem_runs(&d.name, 1) else {
                continue;
            };
            let running = runs.first().is_some_and(|r| r.running);
            if !running && active >= cap {
                continue;
            }
            let born = std::fs::metadata(&d.file)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |t| i64::try_from(t.as_secs()).unwrap_or(0));
            let last = runs.first().map_or(0, |r| r.started / 1000).max(born);
            let mut why = d
                .cron()
                .and_then(|c| c.prev(now, off))
                .filter(|due| *due > last)
                .map(|_| ("schedule", String::new()));
            if !d.watch.is_empty() || d.git {
                let hit = self.stem_triggers(&d, running).await;
                why = why.or(hit);
            }
            let Some((trigger, detail)) = why.filter(|_| !running) else {
                continue;
            };
            if let Ok(sid) = self.stem_start(&d.name, trigger, &detail).await {
                active += 1;
                fired.push((d.name, sid));
            }
        }
        fired
    }

    /// Compares a stem's watched files and git head with the previous tick. A
    /// file change fires once it holds still for a tick; a new commit fires
    /// at once. While the stem runs, its own changes become the new baseline.
    async fn stem_triggers(&self, d: &Def, running: bool) -> Option<(&'static str, String)> {
        let (dir, globs, git) = (d.dir.clone(), d.watch.clone(), d.git);
        let home = plasma_tools::home();
        let (snap, head) = tokio::task::spawn_blocking(move || {
            (
                snapshot(&dir, &globs, home.as_deref()),
                git.then(|| git_head(&dir)).flatten(),
            )
        })
        .await
        .ok()?;
        let mut seen = self
            .inner
            .stem_seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let s = seen.entry(d.name.clone()).or_default();
        if running {
            s.snap = snap;
            s.pending = None;
            s.head = head;
            return None;
        }
        let mut fire = None;
        if let Some(cur) = snap {
            match s.snap.take() {
                None => s.snap = Some(cur),
                Some(base) if base == cur => {
                    s.pending = None;
                    s.snap = Some(base);
                }
                Some(base) if s.pending.as_ref() == Some(&cur) => {
                    fire = Some(("watch", changed(&base, &cur)));
                    s.snap = Some(cur);
                    s.pending = None;
                }
                Some(base) => {
                    s.pending = Some(cur);
                    s.snap = Some(base);
                }
            }
        }
        if let Some(h) = head {
            match s.head.replace(h.clone()) {
                Some(prev) if prev != h && fire.is_none() => {
                    fire = Some(("git", format!(" New commit {}.", h.get(..8).unwrap_or(&h))));
                }
                _ => {}
            }
        }
        fire
    }

    pub fn stem_write(&self, d: &Def, create: bool) -> Result<()> {
        let dir = self
            .stems_dir()
            .ok_or_else(|| Error::Config("stems are off".into()))?;
        if !stem::valid_name(&d.name) {
            return Err(Error::Invalid("a stem name is a-z, 0-9 and -".into()));
        }
        let file = if create {
            dir.join(format!("{}.md", d.name))
        } else {
            d.file.clone()
        };
        if create && file.exists() {
            return Err(Error::Invalid(format!("stem {} already exists", d.name)));
        }
        std::fs::create_dir_all(dir).map_err(|e| Error::Config(e.to_string()))?;
        let mut d = d.clone();
        d.file = file.clone();
        if create {
            d.memory = dir.join(format!("{}.memory.md", d.name));
        }
        std::fs::write(&file, stem::render(&d))
            .map_err(|e| Error::Config(format!("{}: {e}", file.display())))?;
        let mem = d.memory;
        if !mem.exists() {
            std::fs::write(&mem, "").map_err(|e| Error::Config(e.to_string()))?;
        }
        Ok(())
    }

    pub fn stem_set_enabled(&self, name: &str, on: bool) -> Result<()> {
        self.stem_set(name, "enabled", if on { "true" } else { "false" })
    }

    pub fn stem_set_model(&self, name: &str, model: &str) -> Result<()> {
        self.describe_model(model)?;
        self.stem_set(name, "model", model)
    }

    fn stem_set(&self, name: &str, key: &str, val: &str) -> Result<()> {
        let d = self.stem_def(name)?;
        let src = std::fs::read_to_string(&d.file).map_err(|e| Error::Config(e.to_string()))?;
        let born = std::fs::metadata(&d.file).and_then(|m| m.modified());
        std::fs::write(&d.file, stem::set_key(&src, key, val))
            .map_err(|e| Error::Config(e.to_string()))?;
        if let Ok(t) = born {
            let _ = std::fs::File::options()
                .write(true)
                .open(&d.file)
                .and_then(|f| f.set_modified(t));
        }
        Ok(())
    }

    pub fn stem_remove(&self, name: &str) -> Result<()> {
        let dir = self
            .stems_dir()
            .ok_or_else(|| Error::Config("stems are off".into()))?;
        let l = self
            .stem_load()
            .into_iter()
            .find(|l| l.name == name)
            .ok_or_else(|| Error::Invalid(format!("no stem {name}")))?;
        std::fs::remove_file(&l.file).map_err(|e| Error::Config(e.to_string()))?;
        let _ = std::fs::remove_file(dir.join(format!("{name}.memory.md")));
        Ok(())
    }

    /// Extra system text for a stem's own runs and for the creation session.
    pub(crate) fn stem_system(&self, s: &Session) -> Option<String> {
        if is_stem_session(s) {
            return Some(GERMINATE.to_owned());
        }
        let m = s.metadata.as_ref()?;
        let name = m.get("stem")?.as_str()?;
        let trigger = m.get("trigger").and_then(Value::as_str).unwrap_or("manual");
        let d = self.stem_def(name).ok()?;
        Some(format!(
            "You are the stem {name}, running on a {trigger} trigger with no one watching. Your instructions:\n{}\n\nYour memory file is {}: read it first and append short notes on what you did and learned. Finish with a brief report. You run autonomously: no one answers questions or approves anything, so decide on your own.",
            d.body,
            d.memory.display()
        ))
    }

    pub(crate) fn stem_tools(&self, s: &Session) -> Vec<Tool> {
        if !is_stem_session(s) {
            return Vec::new();
        }
        let t = |n: &str, d: &str, p: Value, r: &[&str]| Tool {
            name: n.to_owned(),
            description: d.to_owned(),
            schema: json!({ "type": "object", "properties": p, "required": r }),
        };
        let st = json!({ "type": "string" });
        let all = json!({
            "name": st, "description": st, "schedule": { "type": "string", "description": "5-field cron, local time" },
            "model": st, "dir": st, "instructions": st,
        });
        vec![
            t(
                "stem_create",
                "Create a stem file.",
                all.clone(),
                &["name", "description", "instructions"],
            ),
            t(
                "stem_update",
                "Change fields of a stem.",
                {
                    let mut p = all;
                    p["enabled"] = json!({ "type": "boolean" });
                    p
                },
                &["name"],
            ),
            t("stem_list", "List stems.", json!({}), &[]),
            t(
                "stem_run",
                "Test-run a stem; returns its session id.",
                json!({ "name": st }),
                &["name"],
            ),
        ]
    }

    pub(crate) async fn stem_tool(
        &self,
        sid: &str,
        name: &str,
        input: &Value,
    ) -> std::result::Result<Output, plasma_tools::Error> {
        use plasma_tools::Error as E;
        let s = self.session(sid).map_err(|e| E::Failed(e.to_string()))?;
        if !is_stem_session(&s) || !TOOLS.contains(&name) {
            return Err(E::Unknown(name.to_owned()));
        }
        let fail = |e: Error| E::Failed(e.to_string());
        let text = match name {
            "stem_list" => {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0));
                let rows: Vec<String> = self
                    .stems(now)
                    .map_err(fail)?
                    .iter()
                    .map(|i| {
                        format!(
                            "{} [{}] {}{}",
                            i.name,
                            i.schedule.as_deref().unwrap_or("manual"),
                            i.description,
                            if i.enabled { "" } else { " (paused)" }
                        )
                    })
                    .collect();
                if rows.is_empty() {
                    "no stems".to_owned()
                } else {
                    rows.join("\n")
                }
            }
            "stem_run" => {
                let n = str_of(input, "name").unwrap_or_default();
                format!(
                    "started session {}",
                    self.stem_run(n, "manual").await.map_err(fail)?
                )
            }
            _ => {
                let n = str_of(input, "name").unwrap_or_default().to_owned();
                let create = name == "stem_create";
                let mut d = if create {
                    Def {
                        name: n.clone(),
                        description: String::new(),
                        schedule: None,
                        model: None,
                        dir: stem::home()
                            .map(|h| h.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                        enabled: true,
                        check: None,
                        watch: Vec::new(),
                        git: false,
                        body: String::new(),
                        file: PathBuf::new(),
                        memory: PathBuf::new(),
                        project: None,
                    }
                } else {
                    self.stem_def(&n).map_err(fail)?
                };
                if let Some(v) = str_of(input, "description") {
                    v.clone_into(&mut d.description);
                }
                if let Some(v) = str_of(input, "schedule") {
                    d.schedule = (!v.is_empty()).then(|| v.to_owned());
                }
                if let Some(v) = str_of(input, "model") {
                    d.model = (!v.is_empty()).then(|| v.to_owned());
                }
                if let Some(v) = str_of(input, "dir").filter(|v| !v.is_empty()) {
                    d.dir = v.to_owned();
                }
                if let Some(v) = input.get("enabled").and_then(Value::as_bool) {
                    d.enabled = v;
                }
                if let Some(v) = str_of(input, "instructions") {
                    v.clone_into(&mut d.body);
                }
                if d.body.is_empty() {
                    return Err(E::Args("instructions are required".into()));
                }
                if let Some(c) = &d.schedule {
                    Cron::parse(c).map_err(E::Args)?;
                }
                if let Some(m) = &d.model {
                    self.describe_model(m).map_err(|e| E::Args(e.to_string()))?;
                }
                if d.dir.starts_with('~') {
                    let h = stem::home().ok_or_else(|| E::Args("HOME is not set".into()))?;
                    d.dir = h
                        .join(d.dir.trim_start_matches('~').trim_start_matches('/'))
                        .to_string_lossy()
                        .into_owned();
                }
                if !Path::new(&d.dir).is_absolute() {
                    return Err(E::Args("dir must be absolute".into()));
                }
                self.stem_write(&d, create).map_err(fail)?;
                format!("{} stem {n}", if create { "created" } else { "updated" })
            }
        };
        Ok(Output {
            text,
            ..Output::default()
        })
    }
}

fn run_check(cmd: &str, dir: &str) -> std::result::Result<String, String> {
    use std::io::Read;
    use std::process::Stdio;
    use std::time::{Duration, Instant};
    let mut child = plasma_tools::shell_command(cmd)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("check did not start: {e}"))?;
    let mut out = child.stdout.take().ok_or("check has no output")?;
    let reader = std::thread::spawn(move || {
        let (mut kept, mut buf) = (Vec::new(), [0u8; 4096]);
        while let Ok(n) = out.read(&mut buf) {
            if n == 0 {
                break;
            }
            if kept.len() < CHECK_LIMIT {
                kept.extend_from_slice(&buf[..n.min(CHECK_LIMIT - kept.len())]);
            }
        }
        kept
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) if st.success() => {
                let kept = reader.join().unwrap_or_default();
                return Ok(String::from_utf8_lossy(&kept).into_owned());
            }
            Ok(Some(st)) => {
                return Err(format!(
                    "check exited {}",
                    st.code()
                        .map_or_else(|| "by signal".to_owned(), |c| c.to_string())
                ));
            }
            Ok(None) if start.elapsed() > Duration::from_secs(CHECK_SECS) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("check timed out after {CHECK_SECS}s"));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(format!("check failed: {e}")),
        }
    }
}

#[cfg(test)]
mod library_tests {
    #![allow(clippy::unwrap_used)]

    use super::snapshot;

    #[test]
    fn snapshot_skips_library_from_home_but_not_inside_it() {
        let home = tempfile::tempdir().unwrap();
        let lib = home.path().join("Library");
        std::fs::create_dir_all(lib.join("Containers/x")).unwrap();
        std::fs::write(lib.join("Containers/x/file"), "").unwrap();
        std::fs::write(home.path().join("normal"), "").unwrap();
        let all = ["**/*".to_string()];
        let h = Some(home.path());
        let snap = snapshot(home.path().to_str().unwrap(), &all, h).unwrap();
        assert!(snap.contains_key("normal"));
        assert!(!snap.keys().any(|k| k.starts_with("Library")));
        let snap = snapshot(lib.to_str().unwrap(), &all, h).unwrap();
        assert!(snap.contains_key("Containers/x/file"));
    }
}
