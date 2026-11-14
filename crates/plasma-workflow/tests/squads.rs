#![allow(clippy::unwrap_used)]

use std::collections::HashSet;
use std::sync::Mutex;

use futures_util::future::BoxFuture;
use plasma_store::{Event, NewEvent, Store};
use plasma_workflow::{
    AgentCall, AgentOut, Control, Def, End, EnduranceCall, Runner, Source, Start, parse, run,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

type Test = Result<(), Box<dyn std::error::Error>>;
const SCRIPT: &str = include_str!("fixtures/squads.js");

#[derive(Clone, Copy)]
enum Worker {
    Success,
    Failure,
    Error,
    Malformed,
}

struct Host {
    store: Mutex<Store>,
    effects: Mutex<Vec<EnduranceCall>>,
    workers: Mutex<Vec<AgentCall>>,
    order: Mutex<Vec<String>>,
    identity: Value,
    worker: Worker,
    fail_report: Option<&'static str>,
}

impl Host {
    fn new(path: &std::path::Path) -> Result<Self, plasma_store::Error> {
        Ok(Self {
            store: Mutex::new(Store::open(path)?),
            effects: Mutex::new(Vec::new()),
            workers: Mutex::new(Vec::new()),
            order: Mutex::new(Vec::new()),
            identity: json!({"kind": "agent", "agentId": "cli-agent", "id": "not-the-agent-id"}),
            worker: Worker::Success,
            fail_report: None,
        })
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

    fn reports(&self) -> Vec<Value> {
        self.effects
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.operation == "squad_report")
            .map(|c| c.args.clone())
            .collect()
    }
}

impl Runner for Host {
    fn agent(
        &self,
        call: AgentCall,
        _: CancellationToken,
    ) -> BoxFuture<'_, Result<AgentOut, String>> {
        Box::pin(async move {
            self.order
                .lock()
                .unwrap()
                .push(format!("worker:{}", call.label));
            let worker = if call.label == "a" {
                self.worker
            } else {
                Worker::Success
            };
            self.workers.lock().unwrap().push(call);
            if matches!(worker, Worker::Error) {
                return Err("local worker failed".into());
            }
            let mut result = json!({
                "success": !matches!(worker, Worker::Failure), "summary": "Checked locally",
                "evidence": ["fixture.rs:1"],
                "findings": [{"text": "Observed finding", "cite": "fixture.rs:1"}],
            });
            if matches!(worker, Worker::Malformed) {
                result["evidence"] = json!([]);
            }
            Ok(AgentOut {
                json: Some(result),
                ..AgentOut::default()
            })
        })
    }

    fn endurance(
        &self,
        call: EnduranceCall,
        _: CancellationToken,
    ) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            self.effects.lock().unwrap().push(call.clone());
            self.order
                .lock()
                .unwrap()
                .push(if call.operation == "squad_report" {
                    format!(
                        "{}:{}",
                        call.args["kind"].as_str().unwrap(),
                        call.args["span_id"].as_str().unwrap()
                    )
                } else {
                    call.operation.clone()
                });
            match call.operation.as_str() {
                "agent_get_identity" => Ok(self.identity.clone()),
                "prompt_snapshot_put" => Ok(
                    json!({"hash": format!("sha256:{:x}", Sha256::digest(call.args["text"].as_str().unwrap()))}),
                ),
                "squad_report" => {
                    if self
                        .fail_report
                        .is_some_and(|kind| call.args["kind"] == kind)
                    {
                        return Err("local report failed".into());
                    }
                    Ok(json!({}))
                }
                _ => Err(format!("unexpected operation: {}", call.operation)),
            }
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

fn config() -> Value {
    json!({
        "run_id": "squad", "trace": "trace", "mission": "MIS-1", "title": "Local review",
        "mode": "read-only", "report": true, "roles": {"review": {"model": "local/model"}},
        "steps": [
            {"id": "c", "ticket": "END-3", "role": "review", "prompt": "Inspect c", "deps": ["b"]},
            {"id": "b", "ticket": "END-2", "role": "review", "prompt": "Inspect b", "deps": ["a"]},
            {"id": "a", "ticket": "END-1", "role": "review", "prompt": "Inspect a", "deps": []},
        ],
    })
}

fn start(args: Value) -> Result<Start, String> {
    Ok(Start {
        run_id: "run".into(),
        session_id: "session".into(),
        def: Def {
            source: Source::Dynamic,
            path: None,
            script: parse(SCRIPT)?,
        },
        args,
        input: None,
        parallel: 4,
    })
}

#[test]
fn fixture_matches_recorded_source_digest() {
    assert_eq!(
        format!("{:x}", Sha256::digest(SCRIPT)),
        "f198f7bc56e52e49a38f73b05d393eca43b99efcedd9f3971b0b2c3b9193f626"
    );
}

#[tokio::test]
async fn quickjs_orders_dependencies_reports_identity_and_replays_without_dispatch() -> Test {
    for args in [config(), Value::String(config().to_string())] {
        let dir = tempfile::tempdir()?;
        let host = Host::new(dir.path())?;
        let end = run(&host, start(args)?, &[], Control::default()).await;
        let End::Completed(value) = &end else {
            return Err(format!("{end:?}").into());
        };
        assert_eq!(
            value["outcome"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        assert!(
            value["outcome"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["status"] == "done")
        );
        let mut expected = vec!["agent_get_identity".to_owned(), "started:squad:root".into()];
        for id in ["a", "b", "c"] {
            expected.extend([
                "prompt_snapshot_put".into(),
                format!("step_started:squad:step:{id}"),
                format!("worker:{id}"),
                format!("step_finished:squad:step:{id}"),
            ]);
        }
        expected.push("finished:squad:root".into());
        assert_eq!(*host.order.lock().unwrap(), expected);
        let reports = host.reports();
        assert_eq!(reports.len(), 8);
        let mut keys = HashSet::new();
        for report in &reports {
            assert_eq!(report["trace_id"], "trace");
            assert_eq!(
                report["idempotency_key"],
                format!(
                    "trace:{}:{}",
                    report["span_id"].as_str().unwrap(),
                    report["kind"].as_str().unwrap()
                )
            );
            assert!(keys.insert(report["idempotency_key"].clone()));
            assert!(report.get("tokens").is_none());
            assert!(report.get("cost_cents").is_none());
            if report.get("ticket").is_some() {
                assert_eq!(report["parent_span_id"], "squad:root");
                assert_eq!(report["payload"]["agent"], "cli-agent");
                assert_eq!(report["payload"]["model"], "local/model");
                assert_eq!(report["payload"]["harness"], "plasma");
            } else {
                assert_eq!(report["mission"], "MIS-1");
            }
        }
        for (index, call) in host.workers.lock().unwrap().iter().enumerate() {
            assert_eq!(call.model.as_deref(), Some("local/model"));
            assert_eq!(call.subagent_type.as_deref(), Some("sf-reviewer"));
            assert!(call.isolation.is_none());
            assert_eq!(
                call.schema.as_ref().unwrap()["required"],
                json!(["success", "summary", "evidence", "findings"])
            );
            let finished = &reports[2 + index * 2];
            assert_eq!(finished["ticket"], format!("END-{}", index + 1));
            assert_eq!(finished["payload"]["outcome"], "done");
            assert_eq!(finished["payload"]["findings"][0]["cite"], "fixture.rs:1");
        }
        let history = host.history();
        assert_eq!(
            run(
                &host,
                Start::from_history(&history, 4)?,
                &history,
                Control::default()
            )
            .await,
            end
        );
        assert_eq!(*host.order.lock().unwrap(), expected);
        assert_eq!(host.reports(), reports);
    }
    Ok(())
}

#[tokio::test]
async fn quickjs_worker_failure_blocks_dependents_but_runs_independent_work() -> Test {
    for worker in [Worker::Failure, Worker::Error, Worker::Malformed] {
        let dir = tempfile::tempdir()?;
        let mut host = Host::new(dir.path())?;
        host.worker = worker;
        let mut args = config();
        args["steps"].as_array_mut().unwrap().push(json!({"id": "root", "ticket": "END-4", "role": "review", "prompt": "Inspect independent work", "deps": []}));
        let end = run(&host, start(args)?, &[], Control::default()).await;
        let End::Completed(value) = &end else {
            return Err(format!("{end:?}").into());
        };
        assert_eq!(
            value["outcome"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["status"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["failed", "blocked", "blocked", "done"]
        );
        let labels: Vec<_> = host
            .workers
            .lock()
            .unwrap()
            .iter()
            .map(|c| c.label.clone())
            .collect();
        assert_eq!(labels.first().map(String::as_str), Some("a"));
        assert_eq!(labels.last().map(String::as_str), Some("root"));
        assert!(labels.iter().all(|s| s == "a" || s == "root"));
        let reports = host.reports();
        assert_eq!(reports.len(), 6);
        assert_eq!(reports[2]["payload"]["outcome"], "failed");
        assert_eq!(reports[3]["span_id"], "squad:step:root");
        assert_eq!(reports[5]["payload"]["outcome"], "failed");
        let before = host.order.lock().unwrap().clone();
        let history = host.history();
        assert_eq!(
            run(
                &host,
                Start::from_history(&history, 4)?,
                &history,
                Control::default()
            )
            .await,
            end
        );
        assert_eq!(*host.order.lock().unwrap(), before);
        assert_eq!(host.reports(), reports);
    }
    Ok(())
}

#[tokio::test]
async fn quickjs_rejects_identity_mismatches_and_stops_on_report_failure() -> Test {
    for identity in [
        json!({"kind": "user", "agentId": "person"}),
        json!({"type": "agent", "id": "legacy"}),
        json!({"kind": "agent", "agentId": " "}),
        json!({"kind": "agent", "agentId": 42}),
    ] {
        let dir = tempfile::tempdir()?;
        let mut host = Host::new(dir.path())?;
        host.identity = identity;
        let end = run(&host, start(config())?, &[], Control::default()).await;
        assert!(
            matches!(end, End::Failed(ref e) if e.contains("authenticate as an agent")),
            "{end:?}"
        );
        assert!(host.workers.lock().unwrap().is_empty());
        assert_eq!(*host.order.lock().unwrap(), ["agent_get_identity"]);
    }
    for kind in ["started", "step_started"] {
        let dir = tempfile::tempdir()?;
        let mut host = Host::new(dir.path())?;
        host.fail_report = Some(kind);
        assert!(matches!(
            run(&host, start(config())?, &[], Control::default()).await,
            End::Failed(_)
        ));
        assert!(host.workers.lock().unwrap().is_empty());
    }
    Ok(())
}

#[tokio::test]
async fn quickjs_rejects_mutations_isolation_and_invalid_dependencies_before_effects() -> Test {
    for (pointer, value) in [
        ("/mode", json!("managed")),
        ("/report", json!(false)),
        ("/isolation", json!("worktree")),
        ("/claim", json!(true)),
        ("/roles/review/model", json!("inherited")),
        ("/roles/review/tools", json!(["shell"])),
        ("/steps/0/isolation", json!("none")),
        ("/steps/0/deps", json!(["missing"])),
        ("/steps/2/deps", json!(["c"])),
        ("/steps/0/deps", json!(["b", "b"])),
    ] {
        let dir = tempfile::tempdir()?;
        let host = Host::new(dir.path())?;
        let mut args = config();
        let (parent, key) = pointer.rsplit_once('/').unwrap();
        args.pointer_mut(parent).unwrap()[key] = value;
        let end = run(&host, start(args)?, &[], Control::default()).await;
        assert!(matches!(end, End::Failed(_)), "{pointer}: {end:?}");
        assert!(host.order.lock().unwrap().is_empty(), "{pointer}");
    }
    Ok(())
}
