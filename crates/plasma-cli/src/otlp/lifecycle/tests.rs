use std::time::Duration;

use super::*;
use crate::otlp::log_record;

const TURN: &str = "turn_1234567890abcdef0";
const OTHER: &str = "turn_1234567890abcdef1";
const NS: u64 = 1_000_000;

fn row(ms: u64, component: &str, fields: Value) -> Result<Value, &'static str> {
    log_record(
        Duration::from_millis(ms),
        component,
        log::Level::Debug,
        &fields,
    )
    .ok_or("expected an allowlisted event")
}

fn kernel(ms: u64, fields: Value) -> Result<Value, &'static str> {
    row(ms, "plasma_kernel", fields)
}

#[test]
fn turn_children_use_measured_durations_and_unique_ids_across_batches() -> Result<(), &'static str>
{
    let mut life = Lifecycle::new(0);
    let (first, _) = life.batch(&[
        kernel(100, json!({"event":"turn.start","turn_id":TURN}))?,
        kernel(103, json!({"event":"turn.start","turn_id":OTHER}))?,
        kernel(160, json!({"event":"step.finish","turn_id":TURN,"step":0,"elapsed_ms":25,"outcome":"completed","input_tokens":123,"prompt":"PRIVATE"}))?,
        kernel(171, json!({"event":"tool.finish","turn_id":TURN,"ok":false,"elapsed_ms":5,"name":"PRIVATE","output":"PRIVATE"}))?,
        kernel(171, json!({"event":"tool.finish","turn_id":TURN,"ok":true,"elapsed_ms":6}))?,
    ], 172 * NS, true, false);
    let first = first.ok_or("missing child trace batch")?;
    let children = first["resourceSpans"][0]["scopeSpans"][0]["spans"]
        .as_array()
        .ok_or("missing spans")?;
    assert_eq!(children.len(), 3);
    assert_eq!(children[0]["name"], "plasma.step");
    assert_eq!(children[0]["kind"], 1);
    assert_eq!(children[0]["startTimeUnixNano"], "135000000");
    assert_eq!(children[0]["endTimeUnixNano"], "160000000");
    assert_eq!(children[1]["name"], "plasma.tool");
    assert_eq!(children[1]["status"]["code"], 2);
    assert_ne!(children[1]["spanId"], children[2]["spanId"]);
    assert!(!first.to_string().contains("PRIVATE"));
    assert!(!first.to_string().contains(TURN));

    let (last, _) = life.batch(&[
        kernel(180, json!({"event":"turn.finish","turn_id":OTHER,"elapsed_ms":77,"reason":"interrupted"}))?,
        kernel(200, json!({"event":"turn.finish","turn_id":TURN,"elapsed_ms":100,"reason":"stop"}))?,
    ], 201 * NS, true, false);
    let last = last.ok_or("missing root trace batch")?;
    let roots = last["resourceSpans"][0]["scopeSpans"][0]["spans"]
        .as_array()
        .ok_or("missing spans")?;
    let root = &roots[1];
    assert_eq!(root["name"], "plasma.turn");
    assert_eq!(root["startTimeUnixNano"], "100000000");
    assert_ne!(roots[0]["traceId"], root["traceId"]);
    assert!(root.get("parentSpanId").is_none());
    for (field, len) in [("traceId", 32), ("spanId", 16)] {
        let id = root[field].as_str().ok_or("missing span identifier")?;
        assert_eq!(id.len(), len);
        assert!(
            id.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        assert!(id.bytes().any(|b| b != b'0'));
    }
    for child in children {
        assert_eq!(child["traceId"], root["traceId"]);
        assert_eq!(child["parentSpanId"], root["spanId"]);
    }
    Ok(())
}

#[test]
fn missing_context_does_not_fabricate_a_trace() -> Result<(), &'static str> {
    let mut life = Lifecycle::new(0);
    let (_, _) = life.batch(
        &[kernel(1, json!({"event":"turn.start","turn_id":TURN}))?],
        NS,
        true,
        false,
    );
    for i in 0..ACTIVE_TURNS {
        life.batch(
            &[kernel(
                2,
                json!({"event":"turn.start","turn_id":format!("turn_{i:017x}")}),
            )?],
            2 * NS,
            true,
            false,
        );
    }
    assert_eq!(life.turns.len(), ACTIVE_TURNS);
    let (traces, metrics) = life.batch(
        &[
            kernel(
                100,
                json!({"event":"step.finish","turn_id":TURN,"elapsed_ms":20}),
            )?,
            kernel(
                101,
                json!({"event":"turn.finish","turn_id":"","elapsed_ms":10}),
            )?,
            row(
                102,
                "plasma_provider",
                json!({"event":"provider.stream_failed","kind":"timeout","elapsed_ms":25}),
            )?,
        ],
        103 * NS,
        true,
        true,
    );
    assert!(traces.is_none());
    let metrics = metrics.ok_or("missing metrics batch")?.to_string();
    assert!(metrics.contains("plasma.step.duration"));
    assert!(metrics.contains("plasma.provider.stream_failure.duration"));
    assert!(!metrics.contains("plasma.turn.duration"));
    Ok(())
}

#[tokio::test]
async fn trace_and_metric_only_export_posts_to_matching_loopback_paths()
-> Result<(), Box<dyn std::error::Error>> {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let traces = format!("http://{addr}/v1/traces");
    let metrics = format!("http://{addr}/v1/metrics");
    assert!(crate::otlp::endpoint(&traces, "/v1/metrics").is_none());
    assert!(crate::otlp::endpoint("http://192.0.2.1:4318/v1/traces", "/v1/traces").is_none());
    let (tx, worker) = crate::otlp::start([None, Some(&traces), Some(&metrics)])
        .ok_or("could not start exporter")?;
    tx.try_send(row(
        100,
        "plasma_server",
        json!({"event":"request.finish","operation":plasma_protocol::OPERATIONS[0].id,"status":503,"elapsed_ms":10,"path":"PRIVATE"}),
    )?)?;
    let receive = async {
        let mut received = BTreeMap::new();
        for _ in 0..2 {
            let (socket, _) = listener.accept().await?;
            let mut socket = BufReader::new(socket);
            let mut line = String::new();
            socket.read_line(&mut line).await?;
            assert!(line.starts_with("POST "));
            let path = line
                .split_whitespace()
                .nth(1)
                .ok_or("missing collector request path")?
                .to_owned();
            let mut length = None;
            loop {
                line.clear();
                assert!(socket.read_line(&mut line).await? > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some(value) = line.strip_prefix("content-length:") {
                    length = Some(value.trim().parse::<usize>()?);
                }
            }
            let mut bytes = vec![0; length.ok_or("missing content length")?];
            socket.read_exact(&mut bytes).await?;
            assert!(!String::from_utf8_lossy(&bytes).contains("PRIVATE"));
            received.insert(path, serde_json::from_slice::<Value>(&bytes)?);
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await?;
        }
        Ok::<_, Box<dyn std::error::Error>>(received)
    };
    let (received, ()) = tokio::join!(
        tokio::time::timeout(Duration::from_secs(2), receive),
        worker.finish()
    );
    let received = received??;
    let span = &received["/v1/traces"]["resourceSpans"][0]["scopeSpans"][0]["spans"][0];
    assert_eq!(span["kind"], 2);
    assert_eq!(span["status"]["code"], 2);
    assert_eq!(span["startTimeUnixNano"], "90000000");
    assert!(received["/v1/metrics"]["resourceMetrics"].is_array());
    Ok(())
}

#[test]
fn metric_batches_are_delta_and_aggregate_without_ids() -> Result<(), &'static str> {
    let mut life = Lifecycle::new(100 * NS);
    let rows = [
        kernel(
            120,
            json!({"event":"step.finish","turn_id":TURN,"step":0,"outcome":"completed","elapsed_ms":5,"tool_calls":2,"input_tokens":20,"output_tokens":4}),
        )?,
        kernel(
            190,
            json!({"event":"step.finish","turn_id":OTHER,"step":1,"outcome":"failed","elapsed_ms":100,"input_tokens":30}),
        )?,
        kernel(
            192,
            json!({"event":"step.retry","turn_id":OTHER,"step":1,"attempt":2,"wait_ms":25}),
        )?,
    ];
    for (start, end) in [(100 * NS, 200 * NS), (200 * NS, 300 * NS)] {
        let (traces, metrics) = life.batch(&rows, end, false, true);
        assert!(traces.is_none());
        let metrics = metrics.ok_or("missing metrics batch")?;
        assert!(!metrics.to_string().contains(TURN));
        let list = metrics["resourceMetrics"][0]["scopeMetrics"][0]["metrics"]
            .as_array()
            .ok_or("missing metric list")?;
        let metric = |name: &str| {
            list.iter()
                .find(|m| m["name"] == name)
                .ok_or("missing metric")
        };
        let histogram = &metric("plasma.step.duration")?["histogram"];
        assert_eq!(histogram["aggregationTemporality"], 1);
        let point = &histogram["dataPoints"][0];
        assert_eq!(point["startTimeUnixNano"], start.to_string());
        assert_eq!(point["timeUnixNano"], end.to_string());
        assert_eq!(point["count"], "2");
        assert_eq!(
            point["bucketCounts"],
            json!(["1", "0", "1", "0", "0", "0", "0", "0", "0"])
        );
        assert_eq!(point["explicitBounds"], json!(BOUNDS));
        assert!((point["sum"].as_f64().ok_or("missing histogram sum")? - 0.105).abs() < 1e-9);
        let tokens = &metric("plasma.step.input_tokens")?["sum"];
        assert_eq!(tokens["aggregationTemporality"], 1);
        assert_eq!(tokens["isMonotonic"], true);
        assert_eq!(tokens["dataPoints"][0]["asInt"], "50");
        assert_eq!(
            metric("plasma.step.retries")?["sum"]["dataPoints"][0]["asInt"],
            "1"
        );
        assert_eq!(
            metric("plasma.step.errors")?["sum"]["dataPoints"][0]["asInt"],
            "1"
        );
    }
    Ok(())
}
