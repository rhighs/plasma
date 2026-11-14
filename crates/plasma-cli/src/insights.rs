//! `plasma sessions`, `trace` and `insights`: read-only views folded from the
//! event log, so they work while another `plasma` holds the store.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use crate::paint::Paint;
use plasma_kernel::prompt;
use plasma_store::{Event, Reader, Session};
use serde::Serialize;
use serde_json::{Value, json};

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

    fn prompt(&self) -> u64 {
        self.input + self.cache_read + self.cache_write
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
    #[serde(skip)]
    tool_from: i64,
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

pub fn insights(data: &Path, args: &[String]) -> Result<u8, String> {
    let f = Flags::parse(args, &["--since", "--dir"], 0)?;
    let since = f.val("--since").unwrap_or("7d");
    let cutoff = now() - span(since)?;
    let dir = f
        .val("--dir")
        .map(|d| std::fs::canonicalize(d).map_err(|e| format!("{d}: {e}")))
        .transpose()?;
    if !recorded(data) {
        println!("no sessions yet");
        return Ok(0);
    }
    let r = open(data)?;
    let picked: Vec<Session> = newest(&r)?
        .into_iter()
        .filter(|s| s.updated >= cutoff)
        .filter(|s| {
            dir.as_ref()
                .is_none_or(|d| Path::new(&s.directory).starts_with(d))
        })
        .collect();
    let folded = picked
        .iter()
        .map(|s| Ok((s, fold(&r.aggregate(&s.id).map_err(str_err)?))))
        .collect::<Result<Vec<_>, String>>()?;
    let cwd = std::env::current_dir().map_err(str_err)?;
    let system = prompt::build(&prompt::Env::detect(&cwd)?);
    let web = plasma_kernel::Web::new(false, Some(plasma_kernel::Search::exa(None)));
    let rep = report(
        &folded,
        prompt::estimate(&prompt::prefix(&system, &web)),
        since,
    );
    if f.json {
        return print_json(&rep);
    }
    brief(&rep);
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
                    Some("tool") => tool(st, &d["data"], e.created),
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
                        tool_from: e.created,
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

// Calls of one step run one after another once the model stream ends, so a
// call's time runs from the previous call's end.
fn tool(st: &mut Step, d: &Value, at: i64) {
    let id = d["call_id"].as_str().unwrap_or_default();
    let status = d["status"].as_str().unwrap_or_default().to_owned();
    let idx = match st.calls.iter().position(|c| c.id == id) {
        Some(i) => i,
        None => {
            st.tool_from = at;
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
    let from = st.tool_from;
    let Some(c) = st.calls.get_mut(idx) else {
        return;
    };
    if status != "pending" {
        c.out = d["output"].as_str().unwrap_or_default().to_owned();
        c.out_bytes = c.out.len();
        c.exit = d["exit"].as_i64();
        c.ms = Some(at - from);
        st.tool_from = at;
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

#[derive(Debug, Serialize)]
struct Report {
    since: String,
    sessions: usize,
    turns: usize,
    steps: usize,
    usage: Usage,
    cost: f64,
    prefix_tokens: usize,
    prefix_share: f64,
    cache_hit: Option<f64>,
    steps_per_turn: f64,
    repeated: Vec<Value>,
    largest: Vec<Value>,
    tools: Vec<Value>,
    failures: Vec<Value>,
    unfinished: Vec<Value>,
}

fn report(folded: &[(&Session, Vec<Turn>)], prefix: usize, since: &str) -> Report {
    let mut usage = Usage::default();
    let mut repeated = Vec::new();
    let mut largest = Vec::new();
    let mut tools: BTreeMap<&str, (usize, usize, usize)> = BTreeMap::new();
    let mut failures: HashMap<(String, String), (usize, usize, HashSet<&str>)> = HashMap::new();
    let mut unfinished = Vec::new();
    let (mut turns, mut steps, mut cost) = (0, 0, 0.0);
    for (s, ts) in folded {
        turns += ts.len();
        let mut same: HashMap<(&str, String), Vec<&Call>> = HashMap::new();
        for st in ts.iter().flat_map(|t| &t.steps) {
            steps += 1;
            usage.add(&st.usage);
            cost += st.cost.unwrap_or(0.0);
            for c in &st.calls {
                same.entry((c.name.as_str(), c.input.to_string()))
                    .or_default()
                    .push(c);
                largest.push((c.out_bytes, s.id.as_str(), c));
                let t = tools.entry(c.name.as_str()).or_default();
                t.0 += 1;
                t.1 += c.out_bytes;
                let failed = c.status == "error" || c.exit.is_some_and(|x| x != 0);
                if failed {
                    t.2 += 1;
                    let f = failures.entry((c.name.clone(), args(c))).or_default();
                    f.0 += 1;
                    f.1 += c.out_bytes;
                    f.2.insert(s.id.as_str());
                }
            }
        }
        for ((name, _), cs) in same.into_iter().filter(|(_, cs)| cs.len() > 1) {
            let wasted: usize = cs.iter().skip(1).map(|c| c.out_bytes.div_ceil(4)).sum();
            repeated.push(json!({
                "session_id": s.id,
                "tool": name,
                "args": cs.first().map(|c| args(c)),
                "count": cs.len(),
                "tokens_wasted": wasted,
            }));
        }
        let mut reasons: BTreeMap<&str, usize> = BTreeMap::new();
        for t in ts {
            let r = t.reason.as_deref().unwrap_or("running");
            if !matches!(r, "stop" | "running") {
                *reasons.entry(r).or_default() += 1;
            }
        }
        if !reasons.is_empty() {
            let burnt: u64 = ts
                .iter()
                .filter(|t| !matches!(t.reason.as_deref(), Some("stop") | None))
                .flat_map(|t| &t.steps)
                .map(|st| st.usage.prompt() + st.usage.output)
                .sum();
            unfinished.push(json!({ "session_id": s.id, "title": s.title, "reasons": reasons, "tokens": burnt }));
        }
    }
    repeated.sort_by_key(|v| std::cmp::Reverse(v["tokens_wasted"].as_u64().unwrap_or(0)));
    largest.sort_by_key(|(n, _, _)| std::cmp::Reverse(*n));
    let largest = largest
        .into_iter()
        .take(10)
        .map(|(n, sid, c)| json!({ "session_id": sid, "tool": c.name, "args": args(c), "out_bytes": n, "tokens": n.div_ceil(4) }))
        .collect();
    let mut tools: Vec<Value> = tools
        .into_iter()
        .map(|(name, (n, out, failed))| json!({ "tool": name, "calls": n, "out_tokens": out.div_ceil(4), "avg_tokens": out.div_ceil(4) / n.max(1), "failed": failed }))
        .collect();
    tools.sort_by_key(|v| std::cmp::Reverse(v["out_tokens"].as_u64().unwrap_or(0)));
    let mut failures: Vec<Value> = failures
        .into_iter()
        .filter(|(_, (n, _, _))| *n > 1)
        .map(|((name, a), (n, out, ses))| json!({ "tool": name, "args": a, "count": n, "sessions": ses.len(), "tokens": out.div_ceil(4) }))
        .collect();
    failures.sort_by_key(|v| std::cmp::Reverse(v["count"].as_u64().unwrap_or(0)));
    unfinished.sort_by_key(|v| std::cmp::Reverse(v["tokens"].as_u64().unwrap_or(0)));
    let prompt = usage.prompt();
    Report {
        since: since.to_owned(),
        sessions: folded.len(),
        turns,
        steps,
        usage,
        cost,
        prefix_tokens: prefix,
        prefix_share: ratio((prefix * steps) as u64, prompt).unwrap_or(0.0),
        cache_hit: ratio(usage.cache_read, prompt),
        steps_per_turn: ratio(steps as u64, turns as u64).unwrap_or(0.0),
        repeated,
        largest,
        tools,
        failures,
        unfinished,
    }
}

fn brief(r: &Report) {
    let p = Paint::stdout();
    println!(
        "{} sessions, {} turns, {} steps since {}: prompt {} out {}  {}",
        r.sessions,
        r.turns,
        r.steps,
        r.since,
        tokens(r.usage.prompt()),
        tokens(r.usage.output),
        dollars(r.cost)
    );
    println!(
        "{} ~{} tokens x {} steps = {:.0}% of prompt tokens",
        p.bold("prefix     "),
        r.prefix_tokens,
        r.steps,
        r.prefix_share * 100.0
    );
    println!(
        "{} {}",
        p.bold("cache hit  "),
        r.cache_hit.map_or("none recorded".into(), |c| format!(
            "{:.0}% of prompt tokens",
            c * 100.0
        ))
    );
    println!("{} {:.1}", p.bold("steps/turn "), r.steps_per_turn);
    let list = |title: &str, rows: &[Value], f: &dyn Fn(&Value) -> String| {
        if rows.is_empty() {
            return;
        }
        println!("{}", p.bold(title));
        for v in rows.iter().take(5) {
            println!("  {}", f(v));
        }
    };
    let n = |v: &Value, k: &str| v[k].as_u64().unwrap_or(0);
    let t = |v: &Value, k: &str| v[k].as_str().unwrap_or("").to_owned();
    list(
        "repeated identical calls (tokens wasted):",
        &r.repeated,
        &|v| {
            format!(
                "{:>7}  {} {} x{}  {}",
                tokens(n(v, "tokens_wasted")),
                t(v, "tool"),
                clip(&t(v, "args"), 60),
                n(v, "count"),
                t(v, "session_id")
            )
        },
    );
    list("largest tool outputs (tokens):", &r.largest, &|v| {
        format!(
            "{:>7}  {} {}  {}",
            tokens(n(v, "tokens")),
            t(v, "tool"),
            clip(&t(v, "args"), 60),
            t(v, "session_id")
        )
    });
    list("tools by output tokens:", &r.tools, &|v| {
        format!(
            "{:>7}  {} {} calls, avg {}, {} failed",
            tokens(n(v, "out_tokens")),
            t(v, "tool"),
            n(v, "calls"),
            tokens(n(v, "avg_tokens")),
            n(v, "failed")
        )
    });
    list("repeated failures (output tokens):", &r.failures, &|v| {
        format!(
            "{:>7}  {} {} x{} in {} sessions",
            tokens(n(v, "tokens")),
            t(v, "tool"),
            clip(&t(v, "args"), 60),
            n(v, "count"),
            n(v, "sessions")
        )
    });
    list("unfinished turns (tokens spent):", &r.unfinished, &|v| {
        format!(
            "{:>7}  {} {}  {}",
            tokens(n(v, "tokens")),
            t(v, "session_id"),
            v["reasons"],
            clip(&t(v, "title"), 40)
        )
    });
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
    data.join("kernel.db").is_file()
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

fn span(s: &str) -> Result<i64, String> {
    let bad = || format!("bad --since `{s}`; use e.g. 12h, 7d or 4w");
    let (n, unit) = s.split_at(s.len().saturating_sub(1));
    let n: i64 = n.parse().map_err(|_| bad())?;
    let ms = match unit {
        "m" => 60_000,
        "h" => 3_600_000,
        "d" => 86_400_000,
        "w" => 604_800_000,
        _ => return Err(bad()),
    };
    Ok(n.saturating_mul(ms))
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn ratio(a: u64, b: u64) -> Option<f64> {
    (b > 0).then(|| a as f64 / b as f64)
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
