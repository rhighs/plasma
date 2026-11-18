//! Best-effort OTLP/HTTP JSON export of explicitly allowed diagnostic fields.
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod lifecycle;

use reqwest::{Client, Url};
use serde_json::{Value, json};
use tokio::{sync::mpsc, task::JoinHandle};
use tokio_util::sync::CancellationToken;

const CAPACITY: usize = 128;
const BATCH: usize = 32;
const DEADLINE: Duration = Duration::from_millis(500);

pub(crate) type Queue = mpsc::Sender<Value>;

pub(crate) struct Worker {
    stop: CancellationToken,
    task: JoinHandle<()>,
}

impl Worker {
    pub(crate) async fn finish(mut self) {
        self.stop.cancel();
        let _ = tokio::time::timeout(DEADLINE, &mut self.task).await;
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.task.abort();
    }
}

const PATHS: [&str; 3] = ["/v1/logs", "/v1/traces", "/v1/metrics"];

pub(crate) fn start(inputs: [Option<&str>; 3]) -> Option<(Queue, Worker)> {
    let urls = std::array::from_fn(|i| {
        let input = inputs[i]?;
        let url = endpoint(input, PATHS[i]);
        if url.is_none() {
            eprintln!(
                "plasma: OTLP disabled for {}; expected a loopback HTTP endpoint",
                PATHS[i]
            );
        }
        url
    });
    if urls.iter().all(Option::is_none) {
        return None;
    }
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = Client::builder()
        .no_proxy()
        .retry(reqwest::retry::never())
        .redirect(reqwest::redirect::Policy::none())
        .timeout(DEADLINE)
        .build()
        .ok()?;
    let (tx, rx) = mpsc::channel(CAPACITY);
    let stop = CancellationToken::new();
    let task = tokio::spawn(send(client, urls, rx, stop.clone()));
    Some((tx, Worker { stop, task }))
}

fn endpoint(input: &str, path: &str) -> Option<Url> {
    let url = Url::parse(input).ok()?;
    let ip = url
        .host_str()?
        .trim_matches(['[', ']'])
        .parse::<std::net::IpAddr>()
        .ok()?;
    (url.scheme() == "http"
        && ip.is_loopback()
        && url.path() == path
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

fn now_ns() -> u64 {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    u64::try_from(time.as_nanos()).unwrap_or(u64::MAX)
}

async fn send(
    client: Client,
    [logs, traces, metrics]: [Option<Url>; 3],
    mut rx: mpsc::Receiver<Value>,
    stop: CancellationToken,
) {
    let mut lifecycle = lifecycle::Lifecycle::new(now_ns());
    let mut batch = Vec::with_capacity(BATCH);
    let mut closing = false;
    loop {
        let count = tokio::select! {
            biased;
            () = stop.cancelled(), if !closing => {
                rx.close();
                closing = true;
                continue;
            }
            count = rx.recv_many(&mut batch, BATCH) => count,
        };
        if count == 0 {
            break;
        }
        let (trace_batch, metric_batch) = if traces.is_some() || metrics.is_some() {
            lifecycle.batch(&batch, now_ns(), traces.is_some(), metrics.is_some())
        } else {
            (None, None)
        };
        let log_batch = logs.as_ref().map(|_| json!({"resourceLogs": [{
            "resource": {"attributes": [attribute("service.name", json!({"stringValue": "plasma"}))]},
            "scopeLogs": [{"scope": {"name": "plasma.diagnostics"}, "logRecords": batch}]
        }]}));
        batch.clear();
        tokio::join!(
            post(&client, logs.as_ref(), log_batch),
            post(&client, traces.as_ref(), trace_batch),
            post(&client, metrics.as_ref(), metric_batch),
        );
    }
}

async fn post(client: &Client, url: Option<&Url>, body: Option<Value>) {
    if let (Some(url), Some(body)) = (url, body) {
        // A rejected or timed-out batch is dropped, not retried.
        let _ = client
            .post(url.clone())
            .header("content-type", "application/json")
            .body(body.to_string())
            .send()
            .await;
    }
}

fn attribute(key: &str, value: Value) -> Value {
    json!({"key": key, "value": value})
}

pub(crate) fn log_record(
    time: Duration,
    component: &str,
    level: log::Level,
    fields: &Value,
) -> Option<Value> {
    let event = fields.get("event")?.as_str()?;
    let keys: &[&str] = match (component, event) {
        (
            "plasma_server",
            "server.start" | "server.stop" | "server.accept_failed" | "request.unauthorized",
        ) => &[],
        ("plasma_server", "request.start") => &["operation"],
        ("plasma_server", "request.finish") => &["operation", "status", "elapsed_ms"],
        ("plasma_kernel", "turn.start") => &["turn_id"],
        ("plasma_kernel", "turn.finish") => &["turn_id", "reason", "elapsed_ms"],
        ("plasma_kernel", "step.start") => &["turn_id", "step"],
        ("plasma_kernel", "step.retry") => &["turn_id", "step", "attempt", "wait_ms"],
        ("plasma_kernel", "step.finish") => &[
            "turn_id",
            "step",
            "outcome",
            "elapsed_ms",
            "tool_calls",
            "input_tokens",
            "output_tokens",
        ],
        ("plasma_kernel", "provider.attempt.finish") => {
            &["turn_id", "step", "outcome", "elapsed_ms"]
        }
        ("plasma_kernel", "tool.start") => &["turn_id"],
        ("plasma_kernel", "tool.finish") => &["turn_id", "ok", "elapsed_ms"],
        ("plasma_provider", "provider.request") => &["idle_ms"],
        ("plasma_provider", "provider.response") => &["status", "elapsed_ms"],
        ("plasma_provider", "provider.http_error") => &["status"],
        ("plasma_provider", "provider.stream_finished") => &["elapsed_ms"],
        ("plasma_provider", "provider.open_failed" | "provider.stream_failed") => {
            &["kind", "elapsed_ms"]
        }
        _ => return None,
    };
    let mut attributes = vec![attribute(
        "plasma.component",
        json!({"stringValue": component}),
    )];
    for &key in keys {
        let value = &fields[key];
        let encoded = match key {
            "ok" => value.as_bool().map(|v| json!({"boolValue": v})),
            "operation" | "turn_id" | "outcome" | "reason" | "kind" => value
                .as_str()
                .filter(|v| allowed(key, v))
                .map(|v| json!({"stringValue": v})),
            _ => value.as_i64().map(|v| json!({"intValue": v.to_string()})),
        };
        if let Some(value) = encoded {
            attributes.push(attribute(key, value));
        }
    }
    Some(json!({
        "timeUnixNano": time.as_nanos().to_string(),
        "severityNumber": match level {
            log::Level::Trace => 1, log::Level::Debug => 5, log::Level::Info => 9,
            log::Level::Warn => 13, log::Level::Error => 17,
        },
        "severityText": level.as_str(),
        "body": {"stringValue": event},
        "attributes": attributes,
    }))
}

fn allowed(key: &str, value: &str) -> bool {
    match key {
        "operation" => {
            value.len() <= 80 && plasma_protocol::OPERATIONS.iter().any(|op| op.id == value)
        }
        "turn_id" => value
            .strip_prefix("turn_")
            .is_some_and(|id| id.len() == 17 && id.bytes().all(|b| b.is_ascii_hexdigit())),
        "reason" => matches!(
            value,
            "stop" | "failed" | "interrupted" | "denied" | "length"
        ),
        "outcome" => matches!(value, "completed" | "failed" | "cancelled"),
        "kind" => matches!(
            value,
            "timeout" | "transport" | "decode" | "provider" | "overloaded" | "truncated" | "other"
        ),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_local_collector_endpoints() {
        for good in ["http://127.0.0.1:4318/v1/logs", "http://[::1]:4318/v1/logs"] {
            assert!(endpoint(good, "/v1/logs").is_some());
        }
        for bad in [
            "http://collector.example/v1/logs",
            "http://192.0.2.1/v1/logs",
            "http://127.0.0.1:4318/v1/traces",
            "http://secret@127.0.0.1/v1/logs",
            "http://127.0.0.1/v1/logs?secret",
        ] {
            assert!(endpoint(bad, "/v1/logs").is_none());
        }
    }

    #[test]
    fn record_filter_rejects_unrecognized_events_fields_and_values() -> Result<(), &'static str> {
        let record =
            |fields| log_record(Duration::ZERO, "plasma_kernel", log::Level::Info, &fields);
        assert!(record(json!({"event": "private-event"})).is_none());
        let safe = record(json!({
            "event": "turn.finish", "turn_id": "turn_private", "reason": "private-reason",
            "elapsed_ms": 123, "prompt": "private-prompt"
        }))
        .ok_or("expected an allowlisted record")?;
        assert_eq!(
            safe["attributes"],
            json!([
                {"key": "plasma.component", "value": {"stringValue": "plasma_kernel"}},
                {"key": "elapsed_ms", "value": {"intValue": "123"}}
            ])
        );
        Ok(())
    }

    #[tokio::test]
    async fn stalled_collector_does_not_block_enqueue_or_shutdown()
    -> Result<(), Box<dyn std::error::Error>> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/v1/logs", listener.local_addr()?);
        let (tx, worker) = start([Some(&url), None, None]).ok_or("could not start the exporter")?;
        tx.try_send(json!({}))?;
        let (_stalled, _) =
            tokio::time::timeout(Duration::from_secs(2), listener.accept()).await??;
        for _ in 0..CAPACITY {
            tx.try_send(json!({}))?;
        }
        assert!(matches!(
            tx.try_send(json!({})),
            Err(mpsc::error::TrySendError::Full(_))
        ));
        tokio::time::timeout(Duration::from_secs(2), async {
            worker.finish().await;
            tx.closed().await;
        })
        .await?;
        Ok(())
    }
}
