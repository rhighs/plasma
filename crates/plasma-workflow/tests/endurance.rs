#![allow(clippy::unwrap_used)]

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use futures_util::future::BoxFuture;
use plasma_store::{Event, NewEvent, Store};
use plasma_workflow::{
    AgentCall, AgentOut, Control, End, EnduranceCall, Runner, Source, Start, fold, kind, parse, run,
};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

type Test = Result<(), Box<dyn std::error::Error>>;

struct Host {
    store: Mutex<Store>,
    calls: Mutex<Vec<EnduranceCall>>,
    interrupt: AtomicBool,
    started: tokio::sync::Notify,
}

impl Host {
    fn new(dir: &std::path::Path) -> Self {
        Self {
            store: Mutex::new(Store::open(dir).unwrap()),
            calls: Mutex::new(Vec::new()),
            interrupt: AtomicBool::new(false),
            started: tokio::sync::Notify::new(),
        }
    }

    fn history(&self) -> Vec<Event> {
        self.store
            .lock()
            .unwrap()
            .reader()
            .unwrap()
            .aggregate("run")
            .unwrap()
    }
}

impl Runner for Host {
    fn agent(&self, _: AgentCall, _: CancellationToken) -> BoxFuture<'_, Result<AgentOut, String>> {
        Box::pin(async { Err("no agents expected".into()) })
    }

    fn endurance(
        &self,
        call: EnduranceCall,
        cancel: CancellationToken,
    ) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            self.calls.lock().unwrap().push(call);
            self.started.notify_one();
            if self.interrupt.load(Ordering::SeqCst) {
                cancel.cancelled().await;
                return Err("cancelled".into());
            }
            Ok(json!({"id": "agent"}))
        })
    }

    fn record(&self, events: Vec<NewEvent>) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            self.store
                .lock()
                .unwrap()
                .append(events)
                .map(|_| ())
                .map_err(|e| e.to_string())
        })
    }
}

fn start(body: &str) -> Start {
    Start {
        run_id: "run".into(),
        session_id: "session".into(),
        def: plasma_workflow::Def {
            source: Source::Dynamic,
            path: None,
            script: parse(&format!(
                "export const meta = {{name:'host', description:'test'}}\n{body}"
            ))
            .unwrap(),
        },
        args: Value::Null,
        input: None,
        parallel: 4,
    }
}

#[tokio::test]
async fn successful_effects_replay_without_agents_or_usage() -> Test {
    let dir = tempfile::tempdir()?;
    let host = Host::new(dir.path());
    let s = start(
        "await endurance('prompt_snapshot_put', {text:'prompt'}); return await endurance('agent_get_identity', {})",
    );
    assert_eq!(
        run(&host, s, &[], Control::default()).await,
        End::Completed(json!({"id":"agent"}))
    );
    let history = host.history();
    let detail = fold(&history).ok_or("no projection")?;
    assert!(
        detail
            .steps
            .iter()
            .all(|s| s.kind != plasma_workflow::StepKind::Task)
    );
    assert_eq!(
        history
            .iter()
            .filter(|e| e.kind == kind::EFFECT_FINISHED)
            .count(),
        2
    );
    let resume = Start::from_history(&history, 4)?;
    assert_eq!(
        run(&host, resume, &history, Control::default()).await,
        End::Completed(json!({"id":"agent"}))
    );
    assert_eq!(host.calls.lock().unwrap().len(), 2);
    Ok(())
}

#[tokio::test]
async fn pause_before_effect_defers_dispatch_until_resume() -> Test {
    let dir = tempfile::tempdir()?;
    let host = Host::new(dir.path());
    let ctl = Control::default();
    ctl.pause.cancel();
    assert!(matches!(
        run(
            &host,
            start("return await endurance('agent_get_identity', {})"),
            &[],
            ctl
        )
        .await,
        End::Paused(_)
    ));
    assert!(host.calls.lock().unwrap().is_empty());
    let history = host.history();
    let resume = Start::from_history(&history, 4)?;
    assert_eq!(
        run(&host, resume, &history, Control::default()).await,
        End::Completed(json!({"id":"agent"}))
    );
    assert_eq!(host.calls.lock().unwrap().len(), 1);
    Ok(())
}

#[tokio::test]
async fn rejects_unsupported_malformed_and_unkeyed_writes_before_dispatch() -> Test {
    for expression in [
        "endurance('ticket_claim', {})",
        "endurance('squad_report', {})",
        "endurance('squad_report', {idempotency_key:'  '})",
        "endurance('assembly_report', {})",
        "endurance('assembly_report', {idempotency_key:'  '})",
        "endurance('assembly_report', {idempotency_key:2})",
        "endurance('agent_get_identity', [])",
        "endurance('agent_get_identity', null)",
        "endurance('agent_get_identity', {extra:true})",
        "endurance('prompt_snapshot_put', {text:42})",
        "endurance('agent_get_identity', {toJSON(){return []}})",
        "endurance(42, {})",
        "endurance('prompt_snapshot_put', {text:'x'.repeat(262145)})",
    ] {
        let dir = tempfile::tempdir()?;
        let host = Host::new(dir.path());
        assert!(
            matches!(
                run(
                    &host,
                    start(&format!("return await {expression}")),
                    &[],
                    Control::default()
                )
                .await,
                End::Failed(_)
            ),
            "{expression}"
        );
        assert!(host.calls.lock().unwrap().is_empty());
        assert!(
            !host
                .history()
                .iter()
                .any(|e| e.kind == kind::EFFECT_STARTED)
        );
    }
    Ok(())
}

#[test]
fn squad_reporting_and_saved_alias_use_the_same_fixed_cli_command() {
    let args = json!({"idempotency_key": "run-step-start"});
    for operation in ["squad_report", "assembly_report"] {
        assert_eq!(
            plasma_workflow::endurance_command(operation, &args),
            Ok(["squad", "report"])
        );
    }
}

#[tokio::test]
async fn interrupted_effects_retry_with_identical_keys_and_payloads() -> Test {
    for expression in [
        "endurance('squad_report', {kind:'started', idempotency_key:'run-start'})",
        "endurance('assembly_report', {kind:'started', idempotency_key:'run-start'})",
        "endurance('prompt_snapshot_put', {text:'prompt'})",
        "endurance('agent_get_identity', {})",
    ] {
        let dir = tempfile::tempdir()?;
        let host = Host::new(dir.path());
        host.interrupt.store(true, Ordering::SeqCst);
        let ctl = Control::default();
        let stop = async {
            host.started.notified().await;
            ctl.cancel.cancel();
        };
        let (end, ()) = tokio::join!(
            run(
                &host,
                start(&format!("return await {expression}")),
                &[],
                ctl.clone()
            ),
            stop
        );
        assert_eq!(end, End::Cancelled);
        let history = host.history();
        assert!(history.iter().any(|e| e.kind == kind::EFFECT_CANCELLED));
        assert!(!history.iter().any(|e| e.kind == kind::EFFECT_FINISHED));
        host.interrupt.store(false, Ordering::SeqCst);
        let resume = Start::from_history(&history, 4)?;
        assert!(matches!(
            run(&host, resume, &history, Control::default()).await,
            End::Completed(_)
        ));
        let calls = host.calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0], calls[1]);
    }
    Ok(())
}
