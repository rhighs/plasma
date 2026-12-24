use std::collections::{HashMap, HashSet};
use std::io::{ErrorKind, IsTerminal, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use plasma_protocol::{
    Client, Event, EventClient, LocationRef, ModelRef, Order, PromptRequest, SessionCreateRequest,
    SessionListQuery, SessionOutcome, SessionUpdate,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::flags::{no_val, split_flag, val};
use crate::out::{self, errln};
use crate::paint::Paint;

mod schema;

pub const USAGE: &str = "usage: plasma run [options] [<prompt>... | -]";

const START_WAIT: Duration = Duration::from_secs(30);
const SETTLE: Duration = Duration::from_millis(1500);
const TICK: Duration = Duration::from_millis(500);
const READER_GONE: u8 = 141;

#[derive(Default)]
struct Opts {
    model: Option<String>,
    dir: Option<PathBuf>,
    worktree: Option<Option<String>>,
    archived: bool,
    cont: bool,
    session: Option<String>,
    json: bool,
    mcp: bool,
    ask: bool,
    max_chars: Option<usize>,
    schema: Option<String>,
    prompt: Vec<String>,
}

fn parse(args: &[String], usage: &str) -> Result<Opts, String> {
    let mut o = Opts::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let (k, inline) = split_flag(a, &["-w"]);
        match k {
            "--model" => o.model = Some(val(k, inline, &mut it, None)?),
            "--dir" => o.dir = Some(PathBuf::from(val(k, inline, &mut it, None)?)),
            "-s" | "--session" => o.session = Some(val(k, inline, &mut it, None)?),
            "-w" | "--worktree" => o.worktree = Some(inline.map(str::to_owned)),
            "--archived" => {
                no_val(k, inline, usage)?;
                o.archived = true;
            }
            "-c" | "--continue" => {
                no_val(k, inline, usage)?;
                o.cont = true;
            }
            "--json" => {
                no_val(k, inline, usage)?;
                o.json = true;
            }
            "--mcp" => {
                no_val(k, inline, usage)?;
                o.mcp = true;
            }
            "--max-chars" => {
                let v = val(k, inline, &mut it, None)?;
                o.max_chars = Some(
                    v.parse()
                        .ok()
                        .filter(|n| *n > 0)
                        .ok_or("--max-chars is a positive number")?,
                );
            }
            "--json-schema" => o.schema = Some(val(k, inline, &mut it, None)?),
            "--" => {
                o.prompt.extend(it.by_ref().cloned());
            }
            "-" => {
                if let Some(extra) = it.next() {
                    return Err(format!("unexpected argument `{extra}` after `-`\n{usage}"));
                }
                o.prompt.push(a.clone());
            }
            f if f.starts_with('-') => {
                return Err(format!("unknown argument `{f}`\n{usage}"));
            }
            _ => {
                o.prompt.push(a.clone());
                o.prompt.extend(it.by_ref().cloned());
            }
        }
    }
    if o.worktree.is_some() && (o.cont || o.session.is_some()) {
        return Err("--worktree cannot be combined with --continue or --session".into());
    }
    if o.cont && o.session.is_some() {
        return Err("use --continue or --session, not both".into());
    }
    Ok(o)
}

fn prompt_text(words: &[String], usage: &str) -> Result<String, String> {
    let text = if words.is_empty() || words == ["-"] {
        if std::io::stdin().is_terminal() {
            return Err(usage.into());
        }
        let mut s = String::new();
        std::io::stdin()
            .read_to_string(&mut s)
            .map_err(|e| format!("cannot read stdin: {e}"))?;
        s
    } else {
        words.join(" ")
    };
    let text = text.trim().to_owned();
    if text.is_empty() {
        return Err("the prompt is empty".into());
    }
    Ok(text)
}

fn model_ref(s: &str) -> Result<ModelRef, String> {
    let slug = crate::parse_model_slug(s)?;
    Ok(ModelRef {
        id: slug.model.to_owned(),
        provider_id: slug.provider.to_owned(),
        variant: slug.effort.map(str::to_owned),
    })
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = std::process::Command::new("git");
    cmd.arg("-C").arg(dir).args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().map_err(|e| format!("cannot run git: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    plasma_kernel::git_stdout(out.stdout)
}

fn worktree(dir: &Path, name: Option<&str>) -> Result<PathBuf, String> {
    let top_raw = PathBuf::from(git(dir, &["rev-parse", "--show-toplevel"])?);
    let top = std::fs::canonicalize(&top_raw).unwrap_or(top_raw);
    let dir_real = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let rel = dir_real
        .strip_prefix(&top)
        .unwrap_or(Path::new(""))
        .to_owned();
    let name = name
        .map(str::to_owned)
        .unwrap_or_else(|| format!("run-{}", crate::now_ms()));
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err("a worktree name is letters, digits, `.`, `_` and `-`".into());
    }
    let base = top
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("the repository has no name")?;
    let path = top
        .parent()
        .ok_or("the repository has no parent directory")?
        .join(format!("{base}-{name}"));
    let arg = path.to_str().ok_or("the worktree path is not UTF-8")?;
    git(&top, &["worktree", "add", "--detach", arg])?;
    let out = path.join(&rel);
    if !out.is_dir() {
        git(&top, &["worktree", "remove", "--force", arg])?;
        return Err(format!(
            "`--dir` subdirectory {} does not exist in the worktree",
            rel.display()
        ));
    }
    Ok(out)
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[cfg(windows)]
async fn interrupted() -> u8 {
    match tokio::signal::ctrl_c().await {
        Ok(()) => 130,
        Err(_) => std::future::pending().await,
    }
}

#[cfg(unix)]
async fn interrupted() -> u8 {
    use tokio::signal::unix::{SignalKind, signal};
    let (Ok(mut term), Ok(mut int)) = (
        signal(SignalKind::terminate()),
        signal(SignalKind::interrupt()),
    ) else {
        return std::future::pending().await;
    };
    tokio::select! {
        _ = term.recv() => 143,
        _ = int.recv() => 130,
    }
}

async fn spawn_events(
    mut events: EventClient,
) -> Result<mpsc::Receiver<Result<Event, String>>, String> {
    events.subscribe().await.map_err(err)?;
    let (tx, rx) = mpsc::channel(256);
    tokio::spawn(async move {
        loop {
            let event = events.next().await.map_err(err);
            let closed = event.is_err();
            if tx.send(event).await.is_err() || closed {
                return;
            }
        }
    });
    Ok(rx)
}

#[derive(Default)]
struct Shown {
    len: usize,
    held: bool,
}

impl Shown {
    fn delta<'a>(&mut self, delta: &'a str) -> &'a str {
        if self.held {
            return "";
        }
        self.len += delta.len();
        delta
    }

    fn finish<'a>(&mut self, full: &'a str) -> &'a str {
        let rest = full.get(self.len..).unwrap_or("");
        *self = Self::default();
        rest
    }
}

struct Run {
    client: Client,
    sid: String,
    json: bool,
    paint: Paint,
    names: HashMap<String, String>,
    owned: HashMap<String, bool>,
    task_states: HashMap<String, String>,
    at_line_start: bool,
    started: bool,
    quiet: bool,
    reply: String,
    shown: Shown,
    failure: Option<String>,
    lost: Option<std::io::Error>,
}

fn clip(s: &str, n: usize) -> String {
    let one = s.lines().next().unwrap_or("");
    match one.char_indices().nth(n) {
        Some((i, _)) => format!("{}…", &one[..i]),
        None => one.to_owned(),
    }
}

fn detail(input: &Value) -> String {
    ["command", "path", "pattern", "url", "query", "description"]
        .iter()
        .find_map(|k| input.get(*k).and_then(Value::as_str))
        .map(|s| clip(s, 80))
        .unwrap_or_default()
}

impl Run {
    fn note(&self, line: &str) {
        if !self.quiet {
            errln!("{}", self.paint.dim(line));
        }
    }

    fn text(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        if self.quiet {
            self.reply.push_str(s);
            return;
        }
        self.out(s);
        self.at_line_start = s.ends_with('\n');
    }

    fn out(&mut self, s: &str) {
        if let Err(e) = out::write(s.as_bytes()) {
            self.lost = Some(e);
        }
    }

    fn reader_gone(&mut self) -> Result<bool, String> {
        match self.lost.take() {
            Some(e) if e.kind() != ErrorKind::BrokenPipe => Err(out::failed(&e)),
            lost => Ok(lost.is_some()),
        }
    }

    async fn busy(&self) -> Result<bool, String> {
        if self
            .client
            .active_sessions()
            .await
            .map_err(err)?
            .contains(&self.sid)
        {
            return Ok(true);
        }
        Ok(self
            .client
            .tasks(&self.sid)
            .await
            .map_err(err)?
            .iter()
            .any(|t| !t.status.is_terminal()))
    }

    async fn cancel(&self) {
        let _ = self.client.interrupt(&self.sid).await;
        if let Ok(tasks) = self.client.tasks(&self.sid).await {
            for t in tasks.iter().filter(|t| !t.status.is_terminal()) {
                let _ = self.client.cancel_task(&t.id).await;
            }
        }
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end && self.busy().await.unwrap_or(false) {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn owns(&mut self, sid: &str) -> Result<bool, String> {
        if sid == self.sid {
            return Ok(true);
        }
        if let Some(v) = self.owned.get(sid) {
            return Ok(*v);
        }
        let mut cur = sid.to_owned();
        let mut ok = false;
        let mut seen = HashSet::new();
        while seen.insert(cur.clone()) {
            let s = self.client.session(&cur).await.map_err(err)?;
            match s.parent_id {
                Some(p) if p == self.sid => {
                    ok = true;
                    break;
                }
                Some(p) => cur = p,
                None => break,
            }
        }
        self.owned.insert(sid.to_owned(), ok);
        Ok(ok)
    }

    async fn form(
        &mut self,
        kernel: &plasma_kernel::Kernel,
        form: &plasma_protocol::FormInfo,
    ) -> Result<(), String> {
        if !self.owns(&form.session_id).await? {
            return Ok(());
        }
        let id = &form.id;
        let blocking = form
            .metadata
            .as_ref()
            .and_then(|m| m.get("blocking"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let status = if blocking {
            match kernel.defer_question(id).await {
                Ok(()) => "deferred",
                Err(plasma_kernel::Error::QuestionClosed(_)) => return Ok(()),
                Err(e) => {
                    return Err(format!(
                        "cannot defer question {id}: {e}; open /questions in Plasma to check its status"
                    ));
                }
            }
        } else {
            "posted"
        };
        let reason = if blocking {
            " (this command cannot collect answers)"
        } else {
            ""
        };
        if !self.quiet {
            errln!("question {id} {status}{reason}; open /questions in Plasma to answer");
        }
        if self.json {
            let line = json!({"type": "run.question", "sessionID": form.session_id, "id": id, "status": status, "inbox": "/questions"});
            self.out(&format!("{line}\n"));
        }
        Ok(())
    }

    fn json_event(&mut self, e: &Event) {
        let line = json!({ "type": e.event_type, "created": e.created, "data": e.data });
        self.out(&format!("{line}\n"));
    }

    async fn event(&mut self, e: Event) {
        let d = &e.data;
        if e.event_type == "task.updated" {
            let Some(parent) = d.pointer("/task/parentID").and_then(Value::as_str) else {
                return;
            };
            if !self.owns(parent).await.unwrap_or(false) {
                return;
            }
            if self.json {
                self.json_event(&e);
                return;
            }
            if let (Some(id), Some(status)) = (
                d.pointer("/task/id").and_then(Value::as_str),
                d.pointer("/task/status").and_then(Value::as_str),
            ) && self.task_states.get(id).map(String::as_str) != Some(status)
            {
                self.task_states.insert(id.to_owned(), status.to_owned());
                let title = d
                    .pointer("/task/title")
                    .and_then(Value::as_str)
                    .map(|t| clip(t, 60))
                    .unwrap_or_else(|| id.to_owned());
                let detail = d
                    .pointer("/task/error")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .map(|e| format!(" ({})", clip(e, 80)))
                    .unwrap_or_default();
                self.note(&format!("task {title}: {status}{detail}"));
            }
            return;
        }
        if d.get("sessionID").and_then(Value::as_str) != Some(self.sid.as_str()) {
            return;
        }
        if self.json {
            self.json_event(&e);
        }
        match e.event_type.as_str() {
            "session.execution.started" => self.started = true,
            "session.status"
                if d.pointer("/status/type").and_then(Value::as_str) == Some("retry") =>
            {
                self.reply.clear();
                self.shown = Shown::default();
            }
            "session.step.started" => self.shown = Shown::default(),
            "session.text.delta" if !self.json => {
                let delta = d.get("delta").and_then(Value::as_str).unwrap_or("");
                let delta = self.shown.delta(delta);
                self.text(delta);
            }
            "session.text.ended" if self.quiet => {
                if let Some(full) = d.get("text").and_then(Value::as_str) {
                    self.reply = full.to_owned();
                }
            }
            "session.text.ended" if !self.json => {
                let full = d.get("text").and_then(Value::as_str).unwrap_or("");
                let rest = self.shown.finish(full);
                self.text(rest);
                if !self.at_line_start {
                    self.text("\n");
                }
            }
            "session.reasoning.ended" => {
                let t = d.get("text").and_then(Value::as_str).unwrap_or("");
                self.note(&format!("reasoning: {}", clip(t.trim(), 100)));
            }
            "session.tool.input.started" => {
                if let (Some(id), Some(n)) = (
                    d.get("id").and_then(Value::as_str),
                    d.get("name").and_then(Value::as_str),
                ) {
                    self.names.insert(id.to_owned(), n.to_owned());
                }
            }
            "session.tool.called" => {
                self.reply.clear();
                let id = d.get("id").and_then(Value::as_str).unwrap_or("");
                let name = self.names.get(id).map_or("tool", String::as_str);
                let input = d.get("input").unwrap_or(&Value::Null);
                self.note(format!("{name} {}", detail(input)).trim_end());
            }
            "session.tool.failed" => {
                if !self.quiet {
                    let id = d.get("id").and_then(Value::as_str).unwrap_or("");
                    let name = self.names.get(id).map_or("tool", String::as_str);
                    let m = d
                        .pointer("/error/message")
                        .and_then(Value::as_str)
                        .unwrap_or("failed");
                    errln!("{} {name}: {}", self.paint.red("tool failed"), clip(m, 160));
                }
            }
            "session.step.failed" => {
                if !self.quiet {
                    let m = d
                        .pointer("/error/message")
                        .and_then(Value::as_str)
                        .unwrap_or("the step failed");
                    errln!("{} {m}", self.paint.red("error:"));
                }
            }
            "session.execution.failed" => {
                self.failure = d.get("error").and_then(Value::as_str).map(str::to_owned);
            }
            _ => {}
        }
    }
}

async fn archive(client: &Client, sid: &str) -> Result<(), String> {
    let info = client.session(sid).await.map_err(err)?;
    let mut m = info
        .metadata
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    m["archived"] = json!(true);
    client
        .update_session(
            sid,
            &SessionUpdate {
                title: None,
                metadata: Some(m),
            },
        )
        .await
        .map_err(err)
}

async fn latest(client: &Client, dir: &str, archived: bool) -> Result<String, String> {
    let page = client
        .sessions(&SessionListQuery {
            directory: Some(dir.to_owned()),
            limit: Some(1),
            order: Some(Order::Desc),
            archived,
            ..SessionListQuery::default()
        })
        .await
        .map_err(err)?;
    page.data
        .into_iter()
        .next()
        .map(|s| s.id)
        .ok_or_else(|| format!("no session to continue in {dir}"))
}

fn runtime(o: &Opts) -> Result<crate::Running, String> {
    let cwd =
        std::env::current_dir().map_err(|e| format!("cannot read the working directory: {e}"))?;
    let mut dir = match &o.dir {
        Some(d) => std::fs::canonicalize(d)
            .map_err(|e| format!("cannot use --dir {}: {e}", d.display()))?,
        None => cwd,
    };
    if let Some(name) = &o.worktree {
        let _ = crate::load_in(&dir)?;
        dir = worktree(&dir, name.as_deref())?;
        errln!("plasma: worktree {}", dir.display());
    }
    std::env::set_current_dir(&dir).map_err(|e| format!("cannot enter {}: {e}", dir.display()))?;
    let mut l = crate::load()?;
    if o.ask && !o.mcp {
        l.mcp.clear();
        l.mcp_off.clear();
    }
    l.activity = false;
    let recover = o.session.is_some() || o.cont;
    crate::start_with_recovery(&l, recover)
}

async fn open(
    runtime: &crate::Running,
    o: &Opts,
    quiet: bool,
) -> Result<(Run, mpsc::Receiver<Result<Event, String>>), String> {
    let model = o.model.as_deref().map(model_ref).transpose()?;
    let dir = std::env::current_dir().map_err(|e| e.to_string())?;
    let dir_str = dir.to_str().ok_or("the directory is not UTF-8")?.to_owned();
    let client = runtime.local.client();

    let sid = if let Some(id) = &o.session {
        client.session(id).await.map_err(err)?.id
    } else if o.cont {
        latest(&client, &dir_str, o.archived).await?
    } else {
        client
            .create_session(&SessionCreateRequest {
                location: Some(LocationRef {
                    directory: dir_str.clone(),
                }),
                agent: None,
                model: None,
            })
            .await
            .map_err(err)?
            .id
    };
    if let Some(model) = model {
        client
            .select_model(&plasma_protocol::ModelSelectionUpdate {
                session_id: Some(sid.clone()),
                model: Some(model),
                effort: None,
            })
            .await
            .map_err(err)?;
    }
    if o.archived {
        archive(&client, &sid).await?;
    }

    let rx = spawn_events(runtime.local.events()).await?;
    let mut st = Run {
        client,
        sid,
        json: o.json,
        paint: Paint::stderr(),
        names: HashMap::new(),
        owned: HashMap::new(),
        task_states: HashMap::new(),
        at_line_start: true,
        started: false,
        quiet,
        reply: String::new(),
        shown: Shown::default(),
        failure: None,
        lost: None,
    };
    if o.cont || o.session.is_some() {
        for form in st.client.questions().await.map_err(err)? {
            if form
                .metadata
                .as_ref()
                .and_then(|m| m.get("blocking"))
                .and_then(Value::as_bool)
                == Some(true)
            {
                st.form(&runtime.kernel, &form).await?;
            }
        }
    }
    Ok((st, rx))
}

async fn drive(
    kernel: &plasma_kernel::Kernel,
    st: &mut Run,
    rx: &mut mpsc::Receiver<Result<Event, String>>,
    text: String,
) -> Result<Option<u8>, String> {
    let sid = st.sid.clone();
    let sig = interrupted();
    tokio::pin!(sig);
    st.started = false;
    st.reply.clear();
    st.failure = None;
    st.client
        .prompt(
            &sid,
            &PromptRequest {
                text,
                files: Vec::new(),
                id: None,
                delivery: None,
            },
        )
        .await
        .map_err(err)?;
    let begun = Instant::now();
    let mut idle_since: Option<Instant> = None;
    let mut tick = tokio::time::interval(TICK);
    let code = loop {
        tokio::select! {
            e = rx.recv() => match e.transpose()? {
                Some(e) if e.event_type == "form.created" => {
                    let form = serde_json::from_value(e.data["form"].clone()).map_err(err)?;
                    st.form(kernel, &form).await?;
                }
                Some(e) if e.event_type == "stream.reset" => st.shown.held = true,
                Some(e) => st.event(e).await,
                None => return Err("the event stream was lost".into()),
            },
            _ = tick.tick() => {
                if out::reader_gone() {
                    break Some(READER_GONE);
                }
                let busy = st.busy().await?;
                st.started |= busy;
                if busy || !rx.is_empty() {
                    idle_since = None;
                } else {
                    let t = *idle_since.get_or_insert_with(Instant::now);
                    if st.started && t.elapsed() >= SETTLE {
                        break None;
                    }
                    if !st.started && begun.elapsed() > START_WAIT {
                        return Err("the turn did not start".into());
                    }
                }
            }
            code = &mut sig => break Some(code),
        }
        if st.reader_gone()? {
            break Some(READER_GONE);
        }
    };
    if code.is_some() {
        st.cancel().await;
    }
    Ok(code)
}

pub async fn exec(args: &[String]) -> Result<u8, String> {
    let o = parse(args, USAGE)?;
    if o.max_chars.is_some() || o.schema.is_some() || o.mcp {
        return Err("--max-chars, --json-schema and --mcp belong to plasma ask".into());
    }
    if let Some(m) = o.model.as_deref() {
        let _ = model_ref(m)?;
    }
    let text = prompt_text(&o.prompt, USAGE)?;
    let runtime = runtime(&o)?;
    let result = run_exec(&runtime, &o, text).await;
    runtime.stop().await;
    result
}

async fn run_exec(runtime: &crate::Running, o: &Opts, text: String) -> Result<u8, String> {
    let (mut st, mut rx) = open(runtime, o, false).await?;
    let sid = st.sid.clone();
    let res = drive(&runtime.kernel, &mut st, &mut rx, text).await;
    errln!("plasma -s {sid}");
    if let Some(code) = res? {
        return Ok(code);
    }
    if !st.at_line_start && !o.json {
        st.text("\n");
    }
    let outcome = st.client.session(&sid).await.map_err(err)?.outcome;
    let (code, label) = match outcome {
        Some(SessionOutcome::Failed) => (1, "failed"),
        Some(SessionOutcome::Interrupted) => (130, "interrupted"),
        Some(SessionOutcome::Succeeded) => (0, "succeeded"),
        None => return Err(format!("no recorded outcome; check plasma -s {sid}")),
    };
    if o.json {
        let line = json!({ "type": "run.finished", "sessionID": sid, "outcome": label });
        st.out(&format!("{line}\n"));
    }
    Ok(if st.reader_gone()? { READER_GONE } else { code })
}

pub const ASK_USAGE: &str = "usage: plasma ask [--model <m>] [--max-chars <n>] [--json-schema <json|path>] [--mcp] <prompt>";

const CORRECTIONS: usize = 2;

pub async fn ask(args: &[String]) -> Result<u8, String> {
    let mut o = parse(args, ASK_USAGE)?;
    if o.json || o.cont || o.session.is_some() || o.worktree.is_some() {
        return Err(format!("plasma ask takes a fresh prompt only\n{ASK_USAGE}"));
    }
    if let Some(m) = o.model.as_deref() {
        let _ = model_ref(m)?;
    }
    o.archived = true;
    o.ask = true;
    let schema = o.schema.as_deref().map(load_schema).transpose()?;
    let text = ask_prompt(
        &prompt_text(&o.prompt, ASK_USAGE)?,
        o.max_chars,
        schema.as_ref(),
    );
    let runtime = runtime(&o)?;
    let result = run_ask(&runtime, &o, text, schema.as_ref()).await;
    runtime.stop().await;
    result
}

async fn run_ask(
    runtime: &crate::Running,
    o: &Opts,
    text: String,
    schema: Option<&Value>,
) -> Result<u8, String> {
    let (mut st, mut rx) = open(runtime, o, true).await?;
    let mut text = text;
    for n in 0..=CORRECTIONS {
        if let Some(code) = drive(&runtime.kernel, &mut st, &mut rx, text).await? {
            return Ok(code);
        }
        let outcome = st.client.session(&st.sid).await.map_err(err)?.outcome;
        if outcome == Some(SessionOutcome::Failed) {
            let why = st.failure.map(|e| format!(": {e}")).unwrap_or_default();
            return Err(format!("the turn failed{why}; see plasma -s {}", st.sid));
        }
        if outcome.is_none() {
            return Err(format!("no recorded outcome; check plasma -s {}", st.sid));
        }
        if outcome == Some(SessionOutcome::Interrupted) {
            return Ok(130);
        }
        let problem = match check(st.reply.trim(), o.max_chars, schema) {
            Ok(out) => {
                st.out(&format!("{out}\n"));
                return Ok(if st.reader_gone()? { READER_GONE } else { 0 });
            }
            Err(e) => e,
        };
        if n == CORRECTIONS {
            return Err(format!("{problem}; see plasma -s {}", st.sid));
        }
        text = format!(
            "Your previous reply was rejected: {problem}. Reply again with only the corrected answer."
        );
    }
    Ok(1)
}

fn load_schema(s: &str) -> Result<Value, String> {
    let src = if s.trim_start().starts_with('{') || matches!(s.trim(), "true" | "false") {
        s.to_owned()
    } else {
        std::fs::read_to_string(s).map_err(|e| format!("cannot read --json-schema {s}: {e}"))?
    };
    let v: Value =
        serde_json::from_str(&src).map_err(|e| format!("--json-schema is not JSON: {e}"))?;
    if !v.is_object() && !v.is_boolean() {
        return Err("--json-schema must be a JSON object or boolean".into());
    }
    schema::preflight(&v)?;
    Ok(v)
}

fn ask_prompt(text: &str, max: Option<usize>, schema: Option<&Value>) -> String {
    let mut out = text.to_owned();
    if let Some(s) = schema {
        out.push_str(&format!(
            "\n\nReply with only a JSON value matching this JSON Schema, no prose or code fence:\n{s}"
        ));
    }
    if let Some(n) = max {
        out.push_str(&format!("\n\nKeep the whole reply under {n} characters."));
    }
    out
}

fn check(reply: &str, max: Option<usize>, schema: Option<&Value>) -> Result<String, String> {
    if reply.is_empty() {
        return Err("the reply was empty".into());
    }
    let Some(s) = schema else {
        return Ok(match max {
            Some(n) if reply.chars().count() > n => reply.chars().take(n).collect(),
            _ => reply.to_owned(),
        });
    };
    let v = schema::reply(reply)?;
    schema::validate(s, &v).map_err(|e| format!("it does not match the schema: {e}"))?;
    let out = v.to_string();
    match max {
        Some(n) if out.chars().count() > n => Err(format!(
            "it is {} characters, over the {n} limit",
            out.chars().count()
        )),
        _ => Ok(out),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| (*x).to_owned()).collect()
    }

    #[test]
    fn flags_and_prompt_words_split_at_the_first_word() -> Result<(), String> {
        let o = parse(
            &a(&[
                "--model=x/y#high",
                "-w",
                "--archived",
                "fix",
                "--json",
                "now",
            ]),
            USAGE,
        )?;
        assert_eq!(o.model.as_deref(), Some("x/y#high"));
        assert_eq!(o.worktree, Some(None));
        assert!(o.archived && !o.json);
        assert_eq!(o.prompt, ["fix", "--json", "now"]);
        let o = parse(&a(&["--worktree=feat", "-"]), USAGE)?;
        assert_eq!(o.worktree, Some(Some("feat".to_owned())));
        assert_eq!(o.prompt, ["-"]);
        Ok(())
    }

    #[test]
    fn a_worktree_does_not_mix_with_resuming() {
        assert!(parse(&a(&["-w", "-c", "x"]), USAGE).is_err());
        assert!(parse(&a(&["--worktree", "-s", "id", "x"]), USAGE).is_err());
        assert!(parse(&a(&["-c", "-s", "id", "x"]), USAGE).is_err());
        assert!(parse(&a(&["--nope"]), USAGE).is_err());
        assert!(model_ref("openai/gpt-5#").is_err());
    }

    #[test]
    fn boolean_schemas_load_inline_and_from_a_file() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("bool.json");
        for (src, value) in [(" true ", true), ("false", false)] {
            std::fs::write(&path, src)?;
            assert_eq!(load_schema(src)?, json!(value));
            assert_eq!(
                load_schema(path.to_str().ok_or("non-UTF-8 path")?)?,
                json!(value)
            );
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn worktree_uses_the_repo_whose_name_ends_in_a_space() -> Result<(), Box<dyn std::error::Error>>
    {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        let sibling = root.join("repo");
        let selected = root.join("repo ");
        for (repo, message) in [(&sibling, "sibling"), (&selected, "selected")] {
            std::fs::create_dir(repo)?;
            git(repo, &["init"])?;
            git(
                repo,
                &[
                    "-c",
                    "user.name=test",
                    "-c",
                    "user.email=test@example.com",
                    "-c",
                    "commit.gpgSign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                    "commit",
                    "--allow-empty",
                    "-m",
                    message,
                ],
            )?;
        }
        let before = git(&sibling, &["worktree", "list", "--porcelain"])?;
        let path = worktree(&selected, Some("probe"))?;
        assert_eq!(path, root.join("repo -probe"));
        assert_eq!(
            git(&path, &["rev-parse", "HEAD"])?,
            git(&selected, &["rev-parse", "HEAD"])?
        );
        assert!(
            git(&selected, &["worktree", "list", "--porcelain"])?
                .lines()
                .filter_map(|line| line.strip_prefix("worktree "))
                .any(|entry| Path::new(entry) == path)
        );
        assert_eq!(git(&sibling, &["worktree", "list", "--porcelain"])?, before);
        Ok(())
    }

    #[test]
    fn ask_rejects_schema_constraints_it_cannot_validate() {
        for source in [
            r#"{"type":"string","minLength":3}"#,
            r#"{"type":"made-up"}"#,
            r#"{"type":["string",3]}"#,
            r#"{"required":["name",3]}"#,
        ] {
            assert!(
                load_schema(source).is_err(),
                "accepted unsupported schema: {source}"
            );
        }
        assert!(load_schema(r#"{"type":"string"}"#).is_ok());
    }

    #[test]
    fn ask_cuts_prose_and_checks_json_against_schema_and_limit() {
        assert_eq!(check("héllo world", Some(5), None), Ok("héllo".into()));
        assert!(check("", None, None).is_err());
        let schema = json!({ "type": "object", "properties": { "n": { "type": "integer" } }, "required": ["n"] });
        assert_eq!(
            check("```json\n{ \"n\": 3 }\n```", None, Some(&schema)),
            Ok("{\"n\":3}".into())
        );
        assert_eq!(
            check("```JSON\n{ \"n\": 3 }\n```", None, Some(&schema)),
            Ok("{\"n\":3}".into())
        );
        assert!(check("{\"n\":\"x\"}", None, Some(&schema)).is_err());
        assert!(check("{\"n\":12345}", Some(5), Some(&schema)).is_err());
        assert!(parse(&a(&["--max-chars", "0", "hi"]), ASK_USAGE).is_err());
        assert!(parse(&a(&["--mcp", "hi"]), ASK_USAGE).is_ok_and(|o| o.mcp));
    }

    #[test]
    fn boolean_flags_reject_inline_values() {
        for bad in [
            "--json=false",
            "--mcp=true",
            "--archived=false",
            "--continue=false",
            "--model=",
            "--dir=",
            "--=foo",
        ] {
            assert!(
                parse(&a(&[bad, "hi"]), USAGE).is_err(),
                "{bad} should be rejected"
            );
        }
        let o = parse(&a(&["-w=feat", "hi"]), USAGE).expect("-w=feat");
        assert_eq!(o.worktree, Some(Some("feat".to_owned())));
    }

    #[test]
    fn double_dash_passes_remaining_args_verbatim_to_prompt() -> Result<(), String> {
        let o = parse(&a(&["--", "-5", "+", "3"]), USAGE)?;
        assert_eq!(o.prompt, ["-5", "+", "3"]);

        let o = parse(&a(&["--model=x/y", "--", "--json", "hello"]), USAGE)?;
        assert_eq!(o.model.as_deref(), Some("x/y"));
        assert_eq!(o.prompt, ["--json", "hello"]);
        Ok(())
    }

    #[test]
    fn stdin_sentinel_rejects_trailing_arguments() {
        for bad in [&["-", "foo"][..], &["-", "--json"], &["--json", "-", "bar"]] {
            let err = parse(&a(bad), USAGE).err().unwrap_or_default();
            assert!(err.contains("after `-`"), "{bad:?}: {err}");
        }
        let o = parse(&a(&["--", "-", "foo"]), USAGE).expect("-- - foo");
        assert_eq!(o.prompt, ["-", "foo"]);
    }

    #[test]
    fn text_after_a_stream_reset_waits_for_the_full_message() {
        let mut shown = Shown::default();
        assert_eq!(shown.delta("one "), "one ");
        shown.held = true;
        assert_eq!(shown.delta("three"), "");
        assert_eq!(shown.finish("one two three"), "two three");
        assert_eq!(shown.delta("next"), "next");
        assert_eq!(shown.finish("next"), "");
    }

    #[tokio::test]
    async fn retry_status_clears_accumulated_ask_reply() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let cfg = plasma_kernel::Config::new(Vec::new(), tmp.path().join("creds"));
        let data_dir = tmp.path().join("data");
        std::fs::create_dir_all(&data_dir)?;
        let kernel = plasma_kernel::Kernel::open(&data_dir, cfg)?;
        let local = plasma_kernel::local::Local::new(
            kernel.clone(),
            plasma_kernel::local::Opts {
                dir: tmp.path().to_string_lossy().into_owned(),
                model: None,
                config: None,
            },
        );
        let mut st = Run {
            client: local.client(),
            sid: "s1".to_owned(),
            json: false,
            paint: Paint::stderr(),
            names: HashMap::new(),
            owned: HashMap::new(),
            task_states: HashMap::new(),
            at_line_start: true,
            started: false,
            quiet: true,
            reply: String::new(),
            shown: Shown::default(),
            failure: None,
            lost: None,
        };
        let ev = |event_type: &str, data: Value| Event {
            id: "e1".to_owned(),
            event_type: event_type.to_owned(),
            created: 0.0,
            data,
            durable: None,
            metadata: None,
            location: None,
        };
        st.event(ev(
            "session.text.delta",
            json!({ "sessionID": "s1", "delta": "partial " }),
        ))
        .await;
        assert_eq!(st.reply, "partial ");
        st.event(ev(
            "session.status",
            json!({ "sessionID": "s1", "status": { "type": "busy" } }),
        ))
        .await;
        assert_eq!(st.reply, "partial ");
        st.event(ev(
            "session.status",
            json!({ "sessionID": "s1", "status": { "type": "retry", "attempt": 1 } }),
        ))
        .await;
        assert_eq!(st.reply, "");
        st.event(ev(
            "session.text.delta",
            json!({ "sessionID": "s1", "delta": "clean answer" }),
        ))
        .await;
        assert_eq!(st.reply, "clean answer");
        drop(st);
        drop(local);
        kernel.shutdown().await;
        Ok(())
    }
}
