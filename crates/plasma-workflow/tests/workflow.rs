use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use plasma_store::{Event, NewEvent, Store};
use plasma_workflow::{
    AgentCall, AgentOut, Control, Def, End, RESTARTED, Runner, Source, Start, Status, StepKind,
    StepState, Usage, builtins, discover, fold, parse, recover, run,
};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

type Test = Result<(), Box<dyn std::error::Error>>;
type Reply = Box<dyn Fn(&AgentCall, usize) -> Result<AgentOut, String> + Send + Sync>;

struct Fake {
    store: Mutex<Store>,
    calls: AtomicUsize,
    per: Mutex<HashMap<String, usize>>,
    reply: Reply,
    delay: fn(&AgentCall) -> Duration,
    log: Mutex<Vec<String>>,
}

impl Fake {
    fn new(dir: &std::path::Path, reply: Reply) -> Result<Self, plasma_store::Error> {
        Ok(Self {
            store: Mutex::new(Store::open(dir)?),
            calls: AtomicUsize::new(0),
            per: Mutex::new(HashMap::new()),
            reply,
            delay: |_| Duration::ZERO,
            log: Mutex::new(Vec::new()),
        })
    }

    fn history(&self, run: &str) -> Result<Vec<Event>, Box<dyn std::error::Error>> {
        let s = self.store.lock().map_err(|e| e.to_string())?;
        Ok(s.reader()?.aggregate(run)?)
    }

    fn calls_for(&self, prompt: &str) -> usize {
        self.per
            .lock()
            .map(|m| m.get(prompt).copied().unwrap_or(0))
            .unwrap_or(0)
    }
}

impl Runner for Fake {
    fn agent(
        &self,
        call: AgentCall,
        cancel: CancellationToken,
    ) -> BoxFuture<'_, Result<AgentOut, String>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let n = self
            .per
            .lock()
            .map(|mut m| {
                let n = m.entry(call.prompt.clone()).or_insert(0);
                *n += 1;
                *n
            })
            .unwrap_or(0);
        let wait = (self.delay)(&call);
        if let Ok(mut l) = self.log.lock() {
            l.push(call.label.clone());
        }
        let r = (self.reply)(&call, n);
        async move {
            tokio::select! {
                () = tokio::time::sleep(wait) => r,
                () = cancel.cancelled() => Err("cancelled".into()),
            }
        }
        .boxed()
    }

    fn record(&self, evs: Vec<NewEvent>) -> BoxFuture<'_, Result<(), String>> {
        let r = self
            .store
            .lock()
            .map_err(|e| e.to_string())
            .and_then(|mut s| s.append(evs).map(|_| ()).map_err(|e| e.to_string()));
        async move { r }.boxed()
    }
}

fn text(t: &str) -> Result<AgentOut, String> {
    Ok(AgentOut {
        text: t.to_owned(),
        ..AgentOut::default()
    })
}

fn echo() -> Reply {
    Box::new(|c, _| text(&format!("re:{}", c.prompt)))
}

fn start(src: &str, args: Value) -> Result<Start, String> {
    Ok(Start {
        run_id: "run_1".into(),
        session_id: "ses_1".into(),
        def: Def {
            source: Source::Dynamic,
            path: None,
            script: parse(src)?,
        },
        args,
        input: None,
        parallel: 4,
    })
}

const META: &str = "export const meta = { name: 't', description: 'test', phases: [{ title: 'A' }, { title: 'B' }] }\n";

#[test]
fn meta_parses_as_a_literal_and_rejects_other_shapes() -> Test {
    let s = parse(
        "// leading comment\n/* block */ export const meta = {\n  name: 'audit',\n  description: \"Audit \\\"it\\\"\",\n  phases: [{ title: 'Map', detail: 'find } routes' }, { title: `Verify` },],\n};\nreturn 1\n",
    )?;
    assert_eq!(s.meta.name, "audit");
    assert_eq!(s.meta.description, "Audit \"it\"");
    assert_eq!(s.meta.phases.len(), 2);
    assert_eq!(s.meta.phases[0].detail.as_deref(), Some("find } routes"));
    assert_eq!(s.body, "return 1\n");

    let first = parse("const x = 1\nexport const meta = { name: 'a', description: 'b' }").err();
    assert!(first.is_some_and(|e| e.contains("FIRST statement")));
    let missing = parse("export const meta = { name: 'a' }\n").err();
    assert!(missing.is_some_and(|e| e.contains("description")));
    let ts =
        parse("export const meta = { name: 'a', description: 'b' }\nconst x: number = 1\n").err();
    assert!(
        ts.as_deref()
            .is_some_and(|e| e.contains("SyntaxError") && e.contains("plain JavaScript")),
        "{ts:?}"
    );
    Ok(())
}

#[test]
fn ultra_is_built_in_with_its_phases() {
    let b = builtins();
    assert_eq!(b.len(), 1);
    assert_eq!(b[0].script.meta.name, "ultra");
    assert_eq!(b[0].script.meta.phases.len(), 7);
    assert_eq!(b[0].source, Source::Builtin);
}

#[test]
fn project_overrides_global_overrides_builtin() -> Test {
    let project = tempfile::tempdir()?;
    let global = tempfile::tempdir()?;
    let wf = project.path().join(".plasma").join("workflows");
    std::fs::create_dir_all(&wf)?;
    std::fs::write(
        global.path().join("ultra.js"),
        "export const meta = { name: 'ultra', description: 'global' }\nreturn 1",
    )?;
    std::fs::write(
        global.path().join("mine.js"),
        "export const meta = { name: 'mine', description: 'global' }\nreturn 1",
    )?;
    std::fs::write(
        wf.join("mine.js"),
        "export const meta = { name: 'mine', description: 'project' }\nreturn 2",
    )?;
    std::fs::write(
        wf.join("bad.ts"),
        "export const meta = { name: 'bad', description: 'x' }\nlet a: string = ''",
    )?;
    let (defs, errs) = discover(&[
        (global.path().to_path_buf(), Source::Global),
        (wf.clone(), Source::Project),
    ]);
    let by = |n: &str| defs.iter().find(|d| d.script.meta.name == n);
    assert_eq!(by("ultra").map(|d| d.source), Some(Source::Global));
    assert_eq!(
        by("mine").map(|d| d.script.meta.description.as_str()),
        Some("project")
    );
    assert_eq!(by("mine").map(|d| d.source), Some(Source::Project));
    assert_eq!(errs.len(), 1);
    assert!(
        errs[0].contains("bad.ts") && errs[0].contains("plain JavaScript"),
        "{errs:?}"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn sequential_parallel_and_pipeline_keep_input_order() -> Test {
    let dir = tempfile::tempdir()?;
    let mut fake = Fake::new(dir.path(), echo())?;
    fake.delay = |c| {
        let n: u64 = c
            .prompt
            .chars()
            .filter(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .unwrap_or(0);
        Duration::from_millis(40u64.saturating_sub(n * 10))
    };
    let src = format!(
        "{META}phase('A')\nconst first = await agent('one')\nconst par = await parallel([1, 2, 3].map((n) => () => agent(`p${{n}}`)))\nphase('B')\nconst pipe = await pipeline([1, 2, 3], (x) => agent(`s${{x}}`), (prev, item) => `${{item}}:${{prev}}`)\nreturn {{ first, par, pipe }}"
    );
    let end = run(&fake, start(&src, Value::Null)?, &[], Control::default()).await;
    assert_eq!(
        end,
        End::Completed(json!({
            "first": "re:one",
            "par": ["re:p1", "re:p2", "re:p3"],
            "pipe": ["1:re:s1", "2:re:s2", "3:re:s3"],
        }))
    );
    let d = fold(&fake.history("run_1")?).ok_or("no run")?;
    assert_eq!(d.run.status, Status::Completed);
    let phases: Vec<_> = d
        .steps
        .iter()
        .filter(|s| s.kind == StepKind::Phase)
        .map(|s| s.state)
        .collect();
    assert_eq!(phases, vec![StepState::Completed, StepState::Completed]);
    let tasks: Vec<_> = d
        .steps
        .iter()
        .filter(|s| s.kind == StepKind::Task)
        .collect();
    assert_eq!(tasks.len(), 7);
    assert!(tasks.iter().all(|s| s.state == StepState::Completed));
    assert_eq!(tasks[0].phase.as_deref(), Some("A"));
    assert_eq!(tasks[6].phase.as_deref(), Some("B"));
    let wire = serde_json::to_value(&d)?;
    assert_eq!(wire["run"]["sessionID"], "ses_1");
    assert_eq!(wire["steps"][2]["runID"], "run_1");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_schema_call_returns_validated_json_after_a_correction() -> Test {
    let dir = tempfile::tempdir()?;
    let fake = Fake::new(
        dir.path(),
        Box::new(|c, _| {
            if c.prompt.contains("did not match") {
                text("```json\n{\"n\": 3, \"tags\": [\"x\"]}\n```")
            } else {
                text("{\"n\": \"three\"}")
            }
        }),
    )?;
    let src = format!(
        "{META}const r = await agent('count', {{ schema: {{ type: 'object', required: ['n'], properties: {{ n: {{ type: 'integer' }}, tags: {{ type: 'array', items: {{ type: 'string' }} }} }} }} }})\nreturn r.n + r.tags.length"
    );
    let end = run(&fake, start(&src, Value::Null)?, &[], Control::default()).await;
    assert_eq!(end, End::Completed(json!(4)));
    assert_eq!(fake.calls.load(Ordering::SeqCst), 2);

    let bad = format!("{META}return await agent('x', {{ schema: {{ type: 'string' }} }})");
    let end = run(
        &fake,
        Start {
            run_id: "run_2".into(),
            ..start(&bad, Value::Null)?
        },
        &[],
        Control::default(),
    )
    .await;
    assert!(
        matches!(&end, End::Failed(e) if e.contains("root must be {type: 'object'")),
        "{end:?}"
    );
    assert_eq!(fake.calls.load(Ordering::SeqCst), 2);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_stops_at_the_next_agent_and_resume_replays_the_journal() -> Test {
    let dir = tempfile::tempdir()?;
    let pause = CancellationToken::new();
    let p = pause.clone();
    let fake = Fake::new(
        dir.path(),
        Box::new(move |c, _| {
            if c.prompt == "a" {
                p.cancel();
            }
            text(&format!("re:{}", c.prompt))
        }),
    )?;
    let src = format!(
        "{META}const a = await agent('a')\nconst b = await agent('b')\nreturn [a, b, args.x]"
    );
    let s = start(&src, json!({ "x": 7 }))?;
    let ctl = Control {
        pause,
        cancel: CancellationToken::new(),
    };
    let end = run(&fake, s.clone(), &[], ctl).await;
    assert!(matches!(end, End::Paused(_)), "{end:?}");
    assert_eq!(fake.calls.load(Ordering::SeqCst), 1);
    let d = fold(&fake.history("run_1")?).ok_or("no run")?;
    assert_eq!(d.run.status, Status::Paused);

    let end = run(&fake, s, &fake.history("run_1")?, Control::default()).await;
    assert_eq!(end, End::Completed(json!(["re:a", "re:b", 7])));
    assert_eq!(fake.calls_for("a"), 1);
    assert_eq!(fake.calls_for("b"), 1);
    assert_eq!(
        fold(&fake.history("run_1")?).map(|d| d.run.status),
        Some(Status::Completed)
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn retry_reruns_only_the_failed_call() -> Test {
    let dir = tempfile::tempdir()?;
    let fake = Fake::new(
        dir.path(),
        Box::new(|c, n| {
            if c.prompt == "b" && n == 1 {
                Err("provider overloaded".into())
            } else {
                text(&format!("re:{}", c.prompt))
            }
        }),
    )?;
    let src =
        format!("{META}const a = await agent('a')\nconst b = await agent('b')\nreturn [a, b]");
    let s = start(&src, Value::Null)?;
    let end = run(&fake, s.clone(), &[], Control::default()).await;
    assert!(
        matches!(&end, End::Failed(e) if e.contains("provider overloaded")),
        "{end:?}"
    );

    let end = run(&fake, s, &fake.history("run_1")?, Control::default()).await;
    assert_eq!(end, End::Completed(json!(["re:a", "re:b"])));
    assert_eq!(fake.calls_for("a"), 1);
    assert_eq!(fake.calls_for("b"), 2);
    let d = fold(&fake.history("run_1")?).ok_or("no run")?;
    let b = d.steps.iter().find(|s| s.title == "b").ok_or("no step b")?;
    assert_eq!(b.attempt, 2.0);
    assert_eq!(b.state, StepState::Completed);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_leaves_a_live_run_paused_with_its_reason() -> Test {
    let dir = tempfile::tempdir()?;
    let mut fake = Fake::new(dir.path(), echo())?;
    fake.delay = |_| Duration::from_secs(3600);
    let src = format!("{META}return await agent('slow')");
    let gone = tokio::time::timeout(
        Duration::from_millis(300),
        run(&fake, start(&src, Value::Null)?, &[], Control::default()),
    )
    .await;
    assert!(gone.is_err());
    let history = fake.history("run_1")?;
    assert_eq!(fold(&history).map(|d| d.run.status), Some(Status::Running));
    let pause = recover(&history).ok_or("a live run must be recovered")?;
    fake.record(vec![pause]).await?;
    let d = fold(&fake.history("run_1")?).ok_or("no run")?;
    assert_eq!(d.run.status, Status::Paused);
    assert_eq!(d.run.reason.as_deref(), Some(RESTARTED));
    let slow = d
        .steps
        .iter()
        .find(|s| s.kind == StepKind::Task)
        .ok_or("no task")?;
    assert_eq!(slow.state, StepState::Interrupted);
    assert!(recover(&fake.history("run_1")?).is_none());

    fake.delay = |_| Duration::ZERO;
    let h = fake.history("run_1")?;
    let again = Start::from_history(&h, 4)?;
    assert_eq!(again.def.script.meta.name, "t");
    let end = run(&fake, again, &h, Control::default()).await;
    assert_eq!(end, End::Completed(json!("re:slow")));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_script_error_fails_the_run_with_the_js_stack() -> Test {
    let dir = tempfile::tempdir()?;
    let fake = Fake::new(dir.path(), echo())?;
    let src = format!("{META}const a = await agent('a')\nconst o = null\nreturn o.boom");
    let end = run(&fake, start(&src, Value::Null)?, &[], Control::default()).await;
    let End::Failed(e) = end else {
        return Err(format!("expected a failure, got {end:?}").into());
    };
    assert!(e.starts_with("TypeError:"), "{e}");
    assert!(e.contains("\n") && e.contains("at "), "{e}");
    let d = fold(&fake.history("run_1")?).ok_or("no run")?;
    assert_eq!(d.run.status, Status::Failed);
    assert_eq!(d.run.error.as_deref(), Some(e.as_str()));

    let nondeterministic = format!("{META}return Date.now()");
    let end = run(
        &fake,
        Start {
            run_id: "run_2".into(),
            ..start(&nondeterministic, Value::Null)?
        },
        &[],
        Control::default(),
    )
    .await;
    assert!(
        matches!(&end, End::Failed(e) if e.contains("unavailable in workflow scripts")),
        "{end:?}"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_stops_in_flight_calls() -> Test {
    let dir = tempfile::tempdir()?;
    let mut fake = Fake::new(dir.path(), echo())?;
    fake.delay = |_| Duration::from_secs(3600);
    let fake = Arc::new(fake);
    let ctl = Control::default();
    let src = format!("{META}return await parallel([() => agent('x'), () => agent('y')])");
    let s = start(&src, Value::Null)?;
    let f = Arc::clone(&fake);
    let c = ctl.clone();
    let task = tokio::spawn(async move { run(&*f, s, &[], c).await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    ctl.cancel.cancel();
    assert_eq!(task.await?, End::Cancelled);
    let d = fold(&fake.history("run_1")?).ok_or("no run")?;
    assert_eq!(d.run.status, Status::Cancelled);
    let states: Vec<_> = d
        .steps
        .iter()
        .filter(|s| s.kind == StepKind::Task)
        .map(|s| s.state)
        .collect();
    assert_eq!(states, vec![StepState::Cancelled, StepState::Cancelled]);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn ultra_runs_a_small_task_end_to_end() -> Test {
    let dir = tempfile::tempdir()?;
    let fake = Fake::new(
        dir.path(),
        Box::new(|c, _| {
            let json = match c.label.as_str() {
                "Plan" => json!({
                    "size": "small", "summary": "one fix", "steps": ["edit"], "explore": [],
                    "verify": ["cargo test"], "criteria": ["tests pass"],
                }),
                "Verify" => {
                    json!({ "ok": true, "checks": [{ "command": "cargo test", "ok": true, "output": "" }] })
                }
                "Check acceptance criteria" => json!({
                    "criteria": [{ "criterion": "tests pass", "status": "met", "evidence": "cargo test" }],
                }),
                _ => return text("changed one line"),
            };
            Ok(AgentOut {
                json: Some(json),
                ..AgentOut::default()
            })
        }),
    )?;
    let ultra = builtins().into_iter().next().ok_or("no ultra")?;
    let s = Start {
        def: ultra,
        ..start(&format!("{META}return 1"), json!("fix the bug"))?
    };
    let end = run(&fake, s, &[], Control::default()).await;
    let End::Completed(v) = end else {
        return Err(format!("expected completion, got {end:?}").into());
    };
    assert_eq!(v["size"], "small");
    assert_eq!(v["verified"], true);
    assert_eq!(v["criteria"][0]["status"], "met");
    let labels = fake.log.lock().map_err(|e| e.to_string())?.clone();
    assert_eq!(
        labels,
        vec!["Plan", "Implement", "Verify", "Check acceptance criteria"]
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn ultra_exploration_uses_the_default_agent() -> Test {
    let dir = tempfile::tempdir()?;
    let fake = Fake::new(
        dir.path(),
        Box::new(|c, _| {
            if c.label.starts_with("Explore:") {
                assert_eq!(c.subagent_type, None);
                return text("found files");
            }
            let json = match c.label.as_str() {
                "Plan" => json!({
                    "size": "medium", "summary": "a fix", "steps": [], "explore": ["find files"],
                    "verify": [], "criteria": [],
                }),
                "Review" => json!({ "findings": [] }),
                _ => return text("done"),
            };
            Ok(AgentOut {
                json: Some(json),
                ..AgentOut::default()
            })
        }),
    )?;
    let ultra = builtins().into_iter().next().ok_or("no ultra")?;
    let s = Start {
        def: ultra,
        ..start(&format!("{META}return 1"), json!("fix the bug"))?
    };
    let end = run(&fake, s, &[], Control::default()).await;
    assert!(matches!(end, End::Completed(_)), "{end:?}");
    let labels = fake.log.lock().map_err(|e| e.to_string())?;
    assert!(labels.iter().any(|label| label == "Explore: find files"));
    Ok(())
}

fn used(t: &str) -> Result<AgentOut, String> {
    Ok(AgentOut {
        text: t.to_owned(),
        usage: Usage {
            input: 10,
            output: 3,
            cost: 0.0,
        },
        ..AgentOut::default()
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn budget_spent_counts_input_and_output_as_calls_settle() -> Test {
    let dir = tempfile::tempdir()?;
    let fake = Fake::new(dir.path(), Box::new(|c, _| used(&c.prompt)))?;
    let src = format!(
        "{META}const s0 = budget.spent()\nawait agent('a')\nconst s1 = budget.spent()\nawait agent('b')\nreturn [s0, s1, budget.spent()]"
    );
    let end = run(&fake, start(&src, Value::Null)?, &[], Control::default()).await;
    assert_eq!(end, End::Completed(json!([0, 13, 26])));
    let d = fold(&fake.history("run_1")?).ok_or("no run")?;
    assert_eq!(d.run.projection.tokens, 26);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_schema_correction_keeps_the_rejected_usage_and_leaves_the_schema_to_the_runner() -> Test
{
    let dir = tempfile::tempdir()?;
    let fake = Fake::new(
        dir.path(),
        Box::new(|c, _| {
            if c.prompt.contains("did not match") {
                used("{\"n\": 3}")
            } else {
                used("{\"n\": \"three\"}")
            }
        }),
    )?;
    let src = format!(
        "{META}const r = await agent('count', {{ schema: {{ type: 'object', required: ['n'], properties: {{ n: {{ type: 'integer' }} }} }} }})\nreturn [r.n, budget.spent()]"
    );
    let end = run(&fake, start(&src, Value::Null)?, &[], Control::default()).await;
    assert_eq!(end, End::Completed(json!([3, 26])));
    let d = fold(&fake.history("run_1")?).ok_or("no run")?;
    assert_eq!(d.run.projection.tokens, 26);
    let prompts: Vec<String> = fake
        .per
        .lock()
        .map_err(|e| e.to_string())?
        .keys()
        .cloned()
        .collect();
    let fix = prompts
        .iter()
        .find(|p| p.contains("did not match"))
        .ok_or("no correction")?;
    assert!(!fix.contains("properties"), "{fix}");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resume_does_not_repeat_phases_or_logs() -> Test {
    let dir = tempfile::tempdir()?;
    let pause = CancellationToken::new();
    let p = pause.clone();
    let fake = Fake::new(
        dir.path(),
        Box::new(move |c, _| {
            if c.prompt == "a" {
                p.cancel();
            }
            text(&format!("re:{}", c.prompt))
        }),
    )?;
    let src = format!(
        "{META}phase('A')\nlog('start')\nconst a = await agent('a')\nlog('got ' + a)\nconst b = await agent('b')\nlog('end')\nreturn [a, b]"
    );
    let s = start(&src, Value::Null)?;
    let ctl = Control {
        pause,
        cancel: CancellationToken::new(),
    };
    let end = run(&fake, s.clone(), &[], ctl).await;
    assert!(matches!(end, End::Paused(_)), "{end:?}");
    let end = run(&fake, s, &fake.history("run_1")?, Control::default()).await;
    assert_eq!(end, End::Completed(json!(["re:a", "re:b"])));
    let d = fold(&fake.history("run_1")?).ok_or("no run")?;
    let phases: Vec<_> = d
        .steps
        .iter()
        .filter(|s| s.kind == StepKind::Phase)
        .map(|s| s.title.as_str())
        .collect();
    assert_eq!(phases, ["A", "B"]);
    let logs: Vec<_> = d
        .steps
        .iter()
        .filter(|s| s.kind == StepKind::Log)
        .map(|s| s.title.as_str())
        .collect();
    assert_eq!(logs, ["start", "got re:a", "end"]);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_result_that_is_not_json_fails_the_run() -> Test {
    let dir = tempfile::tempdir()?;
    let fake = Fake::new(dir.path(), echo())?;
    let src = format!("{META}return '\\ud83d'");
    let end = run(&fake, start(&src, Value::Null)?, &[], Control::default()).await;
    assert!(
        matches!(&end, End::Failed(e) if e.contains("not JSON")),
        "{end:?}"
    );
    let d = fold(&fake.history("run_1")?).ok_or("no run")?;
    assert_eq!(d.run.status, Status::Failed);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn logs_past_the_cap_end_in_one_truncation_entry() -> Test {
    let dir = tempfile::tempdir()?;
    let fake = Fake::new(dir.path(), echo())?;
    let src = format!("{META}for (let i = 0; i < 1500; i++) log('line ' + i)\nreturn 1");
    let end = run(&fake, start(&src, Value::Null)?, &[], Control::default()).await;
    assert_eq!(end, End::Completed(json!(1)));
    let d = fold(&fake.history("run_1")?).ok_or("no run")?;
    let logs: Vec<_> = d.steps.iter().filter(|s| s.kind == StepKind::Log).collect();
    assert_eq!(logs.len(), 1001);
    assert!(
        logs[1000].title.contains("truncated"),
        "{}",
        logs[1000].title
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_oversized_result_or_step_value_fails_with_the_limit() -> Test {
    let dir = tempfile::tempdir()?;
    let fake = Fake::new(
        dir.path(),
        Box::new(|c, _| {
            if c.prompt == "big" {
                text(&"x".repeat(2 << 20))
            } else {
                text("small")
            }
        }),
    )?;
    let src = format!(
        "{META}const s = await agent('small')\ntry {{ await agent('big') }} catch (e) {{ return [s, e.message] }}\nreturn 'no'"
    );
    let end = run(&fake, start(&src, Value::Null)?, &[], Control::default()).await;
    let End::Completed(v) = end else {
        return Err(format!("expected completion, got {end:?}").into());
    };
    assert_eq!(v[0], "small");
    assert!(v[1].as_str().is_some_and(|e| e.contains("1 MB")), "{v}");
    let h = fake.history("run_1")?;
    let fin = h
        .iter()
        .find(|e| e.kind == "workflow.step.finished")
        .ok_or("no finished step")?;
    assert!(fin.data.get("text").is_none(), "{}", fin.data);

    let big = format!("{META}return 'y'.repeat(2 << 20)");
    let end = run(
        &fake,
        Start {
            run_id: "run_2".into(),
            ..start(&big, Value::Null)?
        },
        &[],
        Control::default(),
    )
    .await;
    assert!(
        matches!(&end, End::Failed(e) if e.contains("1 MB")),
        "{end:?}"
    );
    Ok(())
}

#[test]
fn meta_evaluation_is_bounded_in_time_and_memory() {
    let t = std::time::Instant::now();
    let spin = parse(
        "export const meta = { name: (() => { while (true) {} })(), description: 'x' }\nreturn 1",
    );
    assert!(spin.is_err());
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
    let big =
        parse("export const meta = { name: 'a'.repeat(1 << 25), description: 'x' }\nreturn 1");
    assert!(big.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_promise_that_never_resolves_fails_the_run() -> Test {
    let dir = tempfile::tempdir()?;
    let fake = Fake::new(dir.path(), echo())?;
    let src = format!("{META}await agent('a')\nawait new Promise(() => {{}})\nreturn 1");
    let end = tokio::time::timeout(
        Duration::from_secs(10),
        run(&fake, start(&src, Value::Null)?, &[], Control::default()),
    )
    .await?;
    assert!(
        matches!(&end, End::Failed(e) if e.contains("never resolves")),
        "{end:?}"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_spinning_run_can_be_retried_and_cancelled_again() -> Test {
    let dir = tempfile::tempdir()?;
    let fake = Arc::new(Fake::new(dir.path(), echo())?);
    let src = format!("{META}let done = false\nwhile (!done) await null\nreturn 1");
    let s = start(&src, Value::Null)?;
    for _ in 0..2 {
        let history = fake.history("run_1")?;
        let ctl = Control::default();
        let (f, s, c) = (Arc::clone(&fake), s.clone(), ctl.clone());
        let task = tokio::spawn(async move { run(&*f, s, &history, c).await });
        tokio::time::sleep(Duration::from_millis(200)).await;
        ctl.cancel.cancel();
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(5), task).await??,
            End::Cancelled
        );
    }
    let h = fake.history("run_1")?;
    assert_eq!(h.iter().filter(|e| e.kind == "workflow.resumed").count(), 1);
    assert_eq!(fold(&h).map(|d| d.run.status), Some(Status::Cancelled));
    Ok(())
}
