//! `plasma sessions` and `plasma trace`: read-only views folded from the
//! event log, so they work while another `plasma` holds the store.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::paint::Paint;
use plasma_store::{Event, Reader, Session};
use serde::Serialize;
use serde_json::Value;

const CLIP: usize = 300;

#[derive(Debug, Default, Clone, Copy, Serialize)]
struct Usage {
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    reasoning: u64,
}

impl Usage {
    fn add(&mut self, u: &Self) {
        self.input += u.input;
        self.output += u.output;
        self.cache_read += u.cache_read;
        self.cache_write += u.cache_write;
        self.reasoning += u.reasoning;
    }
}

#[derive(Debug, Serialize)]
struct Ask {
    request_id: String,
    kind: String,
    tool: Option<String>,
    subject: Option<String>,
    reply: Option<String>,
}

#[derive(Debug, Serialize)]
struct Call {
    id: String,
    name: String,
    input: Value,
    arg_bytes: usize,
    out_bytes: usize,
    status: String,
    exit: Option<i64>,
    ms: Option<i64>,
    asks: Vec<Ask>,
    #[serde(skip)]
    out: String,
}

#[derive(Debug, Serialize)]
struct Step {
    step: u64,
    message_id: String,
    model: String,
    usage: Usage,
    cost: Option<f64>,
    started: i64,
    ms: Option<i64>,
    /// Until the first durable part: the model stream, without tool time.
    model_ms: Option<i64>,
    /// From the step start to the model's first text, reasoning or call.
    first_token_ms: Option<i64>,
    finish: Option<String>,
    error: Option<String>,
    text: String,
    calls: Vec<Call>,
}

#[derive(Debug, Serialize)]
struct Turn {
    id: String,
    prompt: Option<String>,
    reason: Option<String>,
    started: i64,
    ms: Option<i64>,
    steps: Vec<Step>,
}

#[derive(Debug, Serialize)]
struct Summary {
    id: String,
    parent_id: Option<String>,
    title: String,
    directory: String,
    agent: Option<String>,
    status: String,
    created: i64,
    updated: i64,
    turns: usize,
    steps: usize,
    tool_calls: usize,
    usage: Usage,
    cost: f64,
    ms: i64,
    outcome: String,
}

#[derive(Debug, Serialize)]
struct Trace {
    session: Summary,
    turns: Vec<Turn>,
    children: Vec<Trace>,
}

pub fn sessions(data: &Path, args: &[String]) -> Result<u8, String> {
    let f = Flags::parse(args, &["--limit"], 0)?;
    let limit = f.val("--limit").map_or(Ok(20), |n| {
        n.parse::<usize>().map_err(|_| format!("bad --limit `{n}`"))
    })?;
    if !recorded(data) {
        println!("{}", if f.json { "[]" } else { "no sessions" });
        return Ok(0);
    }
    let r = open(data)?;
    let all = newest(&r)?;
    let rows = all
        .iter()
        .take(limit)
        .map(|s| Ok(summary(s, &fold(&r.aggregate(&s.id).map_err(str_err)?))))
        .collect::<Result<Vec<_>, String>>()?;
    if f.json {
        return print_json(&rows);
    }
    if rows.is_empty() {
        println!("no sessions");
    }
    let p = Paint::stdout();
    for s in &rows {
        println!(
            "{}  {}  {} {:>3} steps {:>4} calls  {}  {}  {}{}  {}",
            p.cyan(&s.id),
            p.dim(&format!("{:>4}", age(s.updated))),
            state(p, &format!("{:<11}", s.outcome), &s.outcome),
            s.steps,
            s.tool_calls,
            p.dim(&format!(
                "in {} out {} cached {}",
                tokens(s.usage.input),
                tokens(s.usage.output),
                tokens(s.usage.cache_read)
            )),
            dollars(s.cost),
            dur(s.ms),
            s.parent_id.as_ref().map_or(String::new(), |id| format!(
                "  {} {}",
                p.dim("child of"),
                p.cyan(id)
            )),
            clip(&s.title, 60),
        );
        println!("    {}", p.dim(&s.directory));
    }
    Ok(0)
}

pub fn trace(data: &Path, args: &[String]) -> Result<u8, String> {
    let f = Flags::parse(args, &[], 1)?;
    let [want] = f.pos.as_slice() else {
        return Err("usage: plasma trace <session-id|last> [--json]".into());
    };
    let r = open(data)?;
    let all = newest(&r)?;
    let s = if want == "last" {
        all.iter().find(|s| s.parent_id.is_none())
    } else {
        all.iter()
            .find(|s| s.id == *want)
            .or_else(|| one(all.iter().filter(|s| s.id.starts_with(want.as_str()))))
    }
    .ok_or_else(|| format!("no session `{want}`; see plasma sessions"))?;
    let t = build(&r, &all, s)?;
    if f.json {
        return print_json(&t);
    }
    show(Paint::stdout(), &t, 0);
    Ok(0)
}

fn fold(evs: &[Event]) -> Vec<Turn> {
    let mut turns: Vec<Turn> = Vec::new();
    let mut users = HashSet::new();
    let mut prompt = None;
    for e in evs {
        let d = &e.data;
        let s = |k: &str| d[k].as_str().unwrap_or_default().to_owned();
        match e.kind.as_str() {
            "message.created" if d["role"] == "user" => {
                users.insert(s("id"));
            }
            "message.part.updated" => {
                let mid = s("message_id");
                if users.contains(&mid) {
                    if d["id"] == "text" {
                        prompt = d["data"]["text"].as_str().map(str::to_owned);
                    }
                    continue;
                }
                let Some(st) = step(&mut turns, &mid) else {
                    continue;
                };
                st.model_ms.get_or_insert(e.created - st.started);
                match d["kind"].as_str() {
                    Some("text") => st.text = d["data"]["text"].as_str().unwrap_or("").to_owned(),
                    Some("tool") => tool(st, &d["data"]),
                    _ => {}
                }
            }
            "turn.started" => turns.push(Turn {
                id: s("turn_id"),
                prompt: prompt.take(),
                reason: None,
                started: e.created,
                ms: None,
                steps: Vec::new(),
            }),
            "turn.finished" => {
                if let Some(t) = turns.iter_mut().rev().find(|t| t.id == s("turn_id")) {
                    t.reason = Some(s("reason"));
                    t.ms = Some(e.created - t.started);
                }
            }
            "step.started" => {
                if let Some(t) = turns.iter_mut().rev().find(|t| t.id == s("turn_id")) {
                    t.steps.push(Step {
                        step: d["step"].as_u64().unwrap_or(0),
                        message_id: s("message_id"),
                        model: s("model"),
                        usage: Usage::default(),
                        cost: None,
                        started: e.created,
                        ms: None,
                        model_ms: None,
                        first_token_ms: None,
                        finish: None,
                        error: None,
                        text: String::new(),
                        calls: Vec::new(),
                    });
                }
            }
            "step.finished" | "step.failed" => {
                let Some(st) = step(&mut turns, &s("message_id")) else {
                    continue;
                };
                st.ms = Some(e.created - st.started);
                st.model_ms.get_or_insert(e.created - st.started);
                let u = |k: &str| d["usage"][k].as_u64().unwrap_or(0);
                st.usage = Usage {
                    input: u("input"),
                    output: u("output"),
                    cache_read: u("cache_read"),
                    cache_write: u("cache_write"),
                    reasoning: u("reasoning"),
                };
                st.cost = d["cost"].as_f64();
                st.first_token_ms = d["first_token_ms"].as_i64();
                st.finish = d["finish"].as_str().map(str::to_owned);
                st.error = d["error"].as_str().map(str::to_owned);
            }
            "request.opened" => {
                let call = s("call_id");
                if let Some(c) = turns
                    .iter_mut()
                    .flat_map(|t| &mut t.steps)
                    .flat_map(|st| &mut st.calls)
                    .rev()
                    .find(|c| c.id == call)
                {
                    c.asks.push(Ask {
                        request_id: s("request_id"),
                        kind: s("type"),
                        tool: d["tool"].as_str().map(str::to_owned),
                        subject: d["subject"].as_str().map(str::to_owned),
                        reply: None,
                    });
                }
            }
            "request.resolved" => {
                let rid = s("request_id");
                if let Some(a) = turns
                    .iter_mut()
                    .flat_map(|t| &mut t.steps)
                    .flat_map(|st| &mut st.calls)
                    .flat_map(|c| &mut c.asks)
                    .rev()
                    .find(|a| a.request_id == rid)
                {
                    a.reply = d["reply"]["type"].as_str().map(str::to_owned);
                }
            }
            _ => {}
        }
    }
    turns
}

fn step<'a>(turns: &'a mut [Turn], mid: &str) -> Option<&'a mut Step> {
    turns
        .iter_mut()
        .rev()
        .flat_map(|t| t.steps.iter_mut().rev())
        .find(|s| s.message_id == mid)
}

// A call's time is the `elapsed_ms` the kernel measured around it; records
// without it have an unknown time.
fn tool(st: &mut Step, d: &Value) {
    let id = d["call_id"].as_str().unwrap_or_default();
    let status = d["status"].as_str().unwrap_or_default().to_owned();
    let idx = match st.calls.iter().position(|c| c.id == id) {
        Some(i) => i,
        None => {
            st.calls.push(Call {
                id: id.to_owned(),
                name: d["name"].as_str().unwrap_or_default().to_owned(),
                input: d["input"].clone(),
                arg_bytes: d["input"].to_string().len(),
                out_bytes: 0,
                status: String::new(),
                exit: None,
                ms: None,
                asks: Vec::new(),
                out: String::new(),
            });
            st.calls.len() - 1
        }
    };
    let Some(c) = st.calls.get_mut(idx) else {
        return;
    };
    if status != "pending" {
        c.out = d["output"].as_str().unwrap_or_default().to_owned();
        c.out_bytes = c.out.len();
        c.exit = d["exit"].as_i64();
        c.ms = d["elapsed_ms"].as_i64();
    }
    c.status = status;
}

fn summary(s: &Session, turns: &[Turn]) -> Summary {
    let steps = turns.iter().flat_map(|t| &t.steps);
    let mut usage = Usage::default();
    for st in steps.clone() {
        usage.add(&st.usage);
    }
    let outcome = match s.status.as_str() {
        "idle" => turns
            .last()
            .and_then(|t| t.reason.clone())
            .unwrap_or_else(|| "empty".into()),
        st => st.to_owned(),
    };
    Summary {
        id: s.id.clone(),
        parent_id: s.parent_id.clone(),
        title: s.title.clone(),
        directory: s.directory.clone(),
        agent: s.agent.clone(),
        status: s.status.clone(),
        created: s.created,
        updated: s.updated,
        turns: turns.len(),
        steps: steps.clone().count(),
        tool_calls: steps.clone().map(|st| st.calls.len()).sum(),
        usage,
        cost: steps.filter_map(|st| st.cost).sum(),
        ms: turns.iter().filter_map(|t| t.ms).sum(),
        outcome,
    }
}

fn build(r: &Reader, all: &[Session], s: &Session) -> Result<Trace, String> {
    let turns = fold(&r.aggregate(&s.id).map_err(str_err)?);
    Ok(Trace {
        session: summary(s, &turns),
        turns,
        children: all
            .iter()
            .rev()
            .filter(|c| c.parent_id.as_deref() == Some(s.id.as_str()))
            .map(|c| build(r, all, c))
            .collect::<Result<_, _>>()?,
    })
}

fn state(p: Paint, shown: &str, kind: &str) -> String {
    match kind {
        "stop" | "completed" | "done" => p.green(shown),
        "error" | "failed" | "denied" => p.red(shown),
        "running" | "waiting" | "interrupted" | "length" | "pending" => p.yellow(shown),
        _ => shown.to_owned(),
    }
}

fn show(p: Paint, t: &Trace, depth: usize) {
    let pad = "  ".repeat(depth);
    let s = &t.session;
    println!(
        "{pad}{}  {}  {}  {} turns {} steps {} calls  {}  {}  {}",
        p.cyan(&s.id),
        clip(&s.title, 60),
        state(p, &s.outcome, &s.outcome),
        s.turns,
        s.steps,
        s.tool_calls,
        p.dim(&format!(
            "in {} out {} cached {}",
            tokens(s.usage.input),
            tokens(s.usage.output),
            tokens(s.usage.cache_read)
        )),
        dollars(s.cost),
        dur(s.ms),
    );
    println!("{pad}  {}", p.dim(&s.directory));
    for (i, tu) in t.turns.iter().enumerate() {
        let reason = tu.reason.as_deref().unwrap_or("running");
        println!(
            "{pad}{}  {}  {}",
            p.bold(&format!("turn {}", i + 1)),
            state(p, reason, reason),
            p.dim(&tu.ms.map_or("-".into(), dur))
        );
        if let Some(p) = &tu.prompt {
            println!("{pad}  > {}", clip(p, CLIP));
        }
        for st in &tu.steps {
            let end = st
                .error
                .as_deref()
                .or(st.finish.as_deref())
                .unwrap_or("running");
            println!(
                "{pad}  step {}  {}  {}  {}  {}",
                st.step,
                st.model,
                p.dim(&format!(
                    "in {} out {} cached {}",
                    tokens(st.usage.input),
                    tokens(st.usage.output),
                    tokens(st.usage.cache_read)
                )),
                p.dim(&format!(
                    "{}  {} (model {}, first token {})",
                    st.cost.map_or("-".into(), dollars),
                    st.ms.map_or("-".into(), dur),
                    st.model_ms.map_or("-".into(), dur),
                    st.first_token_ms.map_or("-".into(), dur),
                )),
                if st.error.is_some() {
                    p.red(end)
                } else {
                    state(p, end, end)
                },
            );
            for c in &st.calls {
                println!(
                    "{pad}    {} {}  args {}B out {}B  {}{}  {}",
                    c.name,
                    clip(&args(c), 80),
                    c.arg_bytes,
                    c.out_bytes,
                    if c.status == "error" || c.exit.is_some_and(|x| x != 0) {
                        p.red(&c.status)
                    } else {
                        c.status.clone()
                    },
                    c.exit.map_or(String::new(), |x| format!(" exit {x}")),
                    c.ms.map_or("-".into(), dur),
                );
                for a in &c.asks {
                    println!(
                        "{pad}      ask {} {} -> {}",
                        a.kind,
                        clip(a.subject.as_deref().unwrap_or(""), 80),
                        a.reply.as_deref().unwrap_or("open")
                    );
                }
            }
        }
        if let Some(st) = tu.steps.iter().rev().find(|st| !st.text.is_empty()) {
            println!("{pad}  < {}", clip(&st.text, CLIP));
        }
    }
    for c in &t.children {
        show(p, c, depth + 1);
    }
}

fn args(c: &Call) -> String {
    c.input["command"]
        .as_str()
        .map_or_else(|| c.input.to_string(), str::to_owned)
}

struct Flags {
    json: bool,
    vals: HashMap<String, String>,
    pos: Vec<String>,
}

impl Flags {
    fn parse(args: &[String], with_val: &[&str], max_pos: usize) -> Result<Self, String> {
        let mut f = Self {
            json: false,
            vals: HashMap::new(),
            pos: Vec::new(),
        };
        let mut it = args.iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "--json" => f.json = true,
                k if with_val.contains(&k) => {
                    let v = it.next().ok_or_else(|| format!("{k} needs a value"))?;
                    f.vals.insert(k.to_owned(), v.clone());
                }
                p if !p.starts_with('-') && f.pos.len() < max_pos => f.pos.push(p.to_owned()),
                k => return Err(format!("unknown argument `{k}`; see plasma --help")),
            }
        }
        Ok(f)
    }

    fn val(&self, k: &str) -> Option<&str> {
        self.vals.get(k).map(String::as_str)
    }
}

fn open(data: &Path) -> Result<Reader, String> {
    if !recorded(data) {
        return Err("no sessions yet: run `plasma` in a project first".into());
    }
    Reader::open_read_only(data).map_err(str_err)
}

fn recorded(data: &Path) -> bool {
    plasma_store::exists(data)
}

fn newest(r: &Reader) -> Result<Vec<Session>, String> {
    let mut all = r.sessions().map_err(str_err)?.val;
    all.sort_by_key(|s| std::cmp::Reverse((s.updated, s.created)));
    Ok(all)
}

fn one<'a>(mut it: impl Iterator<Item = &'a Session>) -> Option<&'a Session> {
    let first = it.next()?;
    it.next().is_none().then_some(first)
}

fn print_json(v: &impl Serialize) -> Result<u8, String> {
    println!("{}", serde_json::to_string_pretty(v).map_err(str_err)?);
    Ok(0)
}

fn str_err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn clip(s: &str, n: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    match s.char_indices().nth(n) {
        Some((i, _)) => format!("{}...", &s[..i]),
        None => s,
    }
}

fn tokens(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{:.1}k", n as f64 / 1e3),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

fn dollars(c: f64) -> String {
    format!("${c:.3}")
}

fn dur(ms: i64) -> String {
    match ms {
        ..1_000 => format!("{ms}ms"),
        1_000..60_000 => format!("{:.1}s", ms as f64 / 1e3),
        60_000..3_600_000 => format!("{}m{:02}s", ms / 60_000, ms % 60_000 / 1_000),
        _ => format!("{}h{:02}m", ms / 3_600_000, ms % 3_600_000 / 60_000),
    }
}

fn age(at: i64) -> String {
    let m = (now() - at).max(0) / 60_000;
    match m {
        ..60 => format!("{m}m"),
        60..1_440 => format!("{}h", m / 60),
        _ => format!("{}d", m / 1_440),
    }
}
