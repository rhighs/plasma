//! Trace and metric projection of already-allowlisted diagnostic records.
use std::{
    collections::{BTreeMap, VecDeque},
    fmt::Write as _,
};

use serde_json::{Value, json};

use super::attribute;

const ACTIVE_TURNS: usize = 128;
const BOUNDS: [f64; 8] = [0.005, 0.025, 0.1, 0.5, 1.0, 5.0, 30.0, 120.0];

pub(super) struct Lifecycle {
    turns: VecDeque<(String, Context)>,
    since: u64,
}

impl Lifecycle {
    pub(super) fn new(now: u64) -> Self {
        Self {
            turns: VecDeque::new(),
            since: now,
        }
    }

    pub(super) fn batch(
        &mut self,
        rows: &[Value],
        now: u64,
        traces: bool,
        metrics: bool,
    ) -> (Option<Value>, Option<Value>) {
        let mut spans = Vec::new();
        let mut series = BTreeMap::new();
        for row in rows {
            let Some(event) = Event::new(row) else {
                continue;
            };
            if traces && let Some(span) = self.span(&event) {
                spans.push(span);
            }
            if metrics {
                event.measure(&mut series);
            }
        }
        let traces = (!spans.is_empty()).then(|| {
            json!({"resourceSpans": [{
                "resource": resource(),
                "scopeSpans": [{"scope": scope(), "spans": spans}]
            }]})
        });
        let end = now.max(self.since.saturating_add(1));
        let metrics = (!series.is_empty()).then(|| {
            let points: Vec<_> = series
                .into_iter()
                .map(|((name, unit), point)| point.metric(name, unit, self.since, end))
                .collect();
            json!({"resourceMetrics": [{
                "resource": resource(),
                "scopeMetrics": [{"scope": scope(), "metrics": points}]
            }]})
        });
        self.since = end;
        (traces, metrics)
    }

    fn span(&mut self, event: &Event<'_>) -> Option<Value> {
        let turn = event.string("turn_id");
        if event.name == "turn.start" {
            let turn = turn?;
            let ctx = Context::root()?;
            if self.turns.len() >= ACTIVE_TURNS {
                self.turns.pop_front();
            }
            self.turns.push_back((turn.to_owned(), ctx));
            return None;
        }
        let (name, kind, ctx, parent, detail) = match event.name {
            "turn.finish" => {
                let pos = self
                    .turns
                    .iter()
                    .position(|(id, _)| Some(id.as_str()) == turn)?;
                let (_, ctx) = self.turns.remove(pos)?;
                ("plasma.turn", 1, ctx, None, "reason")
            }
            "step.finish" | "tool.finish" | "provider.attempt.finish" => {
                let parent = &self
                    .turns
                    .iter()
                    .find(|(id, _)| Some(id.as_str()) == turn)?
                    .1;
                let (name, kind, detail) = match event.name {
                    "step.finish" => ("plasma.step", 1, "step"),
                    "provider.attempt.finish" => ("plasma.provider.attempt", 3, "step"),
                    _ => ("plasma.tool", 1, "ok"),
                };
                (
                    name,
                    kind,
                    Context {
                        trace: parent.trace.clone(),
                        span: random_hex::<8>()?,
                    },
                    Some(parent.span.as_str()),
                    detail,
                )
            }
            "request.finish" => ("plasma.request", 2, Context::root()?, None, "operation"),
            _ => return None,
        };
        let end = event.end;
        let elapsed = event.number("elapsed_ms")?.checked_mul(1_000_000)?;
        let start = end.checked_sub(elapsed)?;
        let mut attrs = Vec::new();
        for key in [
            detail,
            match event.name {
                "step.finish" | "provider.attempt.finish" => "outcome",
                "request.finish" => "status",
                _ => "",
            },
        ] {
            if let Some(value) = event.value(key) {
                attrs.push(attribute(key, value.clone()));
            }
        }
        let mut span = json!({
            "traceId": ctx.trace, "spanId": ctx.span, "name": name, "kind": kind,
            "startTimeUnixNano": start.to_string(), "endTimeUnixNano": end.to_string(),
            "attributes": attrs,
        });
        if let Some(parent) = parent {
            span["parentSpanId"] = json!(parent);
        }
        if event.failed() {
            span["status"] = json!({"code": 2});
        }
        Some(span)
    }
}

struct Context {
    trace: String,
    span: String,
}

impl Context {
    fn root() -> Option<Self> {
        Some(Self {
            trace: random_hex::<16>()?,
            span: random_hex::<8>()?,
        })
    }
}

fn random_hex<const N: usize>() -> Option<String> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).ok()?;
    if bytes.iter().all(|&byte| byte == 0) {
        return None;
    }
    let mut hex = String::with_capacity(N * 2);
    for byte in bytes {
        write!(hex, "{byte:02x}").ok()?;
    }
    Some(hex)
}

struct Event<'a> {
    name: &'a str,
    end: u64,
    attrs: &'a [Value],
}

impl<'a> Event<'a> {
    fn new(row: &'a Value) -> Option<Self> {
        Some(Self {
            name: row["body"]["stringValue"].as_str()?,
            end: row["timeUnixNano"].as_str()?.parse().ok()?,
            attrs: row["attributes"].as_array()?,
        })
    }

    fn value(&self, key: &str) -> Option<&'a Value> {
        self.attrs
            .iter()
            .find(|attr| attr["key"] == key)
            .map(|attr| &attr["value"])
    }

    fn string(&self, key: &str) -> Option<&'a str> {
        self.value(key)?["stringValue"].as_str()
    }

    fn number(&self, key: &str) -> Option<u64> {
        self.value(key)?["intValue"].as_str()?.parse().ok()
    }

    fn failed(&self) -> bool {
        match self.name {
            "turn.finish" => matches!(self.string("reason"), Some("failed" | "denied" | "length")),
            "step.finish" | "provider.attempt.finish" => self.string("outcome") == Some("failed"),
            "tool.finish" => self.value("ok").and_then(|v| v["boolValue"].as_bool()) == Some(false),
            "request.finish" => self.number("status").is_some_and(|s| s >= 500),
            _ => false,
        }
    }

    fn measure(&self, series: &mut Series) {
        let (duration, errors) = match self.name {
            "turn.finish" if self.string("turn_id").is_some() => {
                ("plasma.turn.duration", "plasma.turn.errors")
            }
            "step.finish" => ("plasma.step.duration", "plasma.step.errors"),
            "tool.finish" => ("plasma.tool.duration", "plasma.tool.errors"),
            "provider.attempt.finish" => (
                "plasma.provider.attempt.duration",
                "plasma.provider.attempt.errors",
            ),
            "request.finish" => ("plasma.request.duration", "plasma.request.errors"),
            "provider.response" => ("plasma.provider.response_head.duration", ""),
            "provider.open_failed" => ("plasma.provider.open_failure.duration", ""),
            "provider.stream_failed" => ("plasma.provider.stream_failure.duration", ""),
            "provider.stream_finished" => ("plasma.provider.stream_end.duration", ""),
            "server.start" | "server.stop" | "server.accept_failed" | "request.unauthorized" => {
                let name = match self.name {
                    "server.start" => "plasma.server.starts",
                    "server.stop" => "plasma.server.stops",
                    "server.accept_failed" => "plasma.server.accept_errors",
                    _ => "plasma.request.unauthorized",
                };
                count(series, name, "{event}", 1);
                return;
            }
            "provider.http_error" => {
                count(series, "plasma.provider.http_errors", "{error}", 1);
                return;
            }
            "step.retry" => {
                count(series, "plasma.step.retries", "{retry}", 1);
                observe(series, "plasma.step.retry_wait", self.number("wait_ms"));
                return;
            }
            _ => return,
        };
        observe(series, duration, self.number("elapsed_ms"));
        if self.failed() {
            count(series, errors, "{error}", 1);
        }
        if self.name == "step.finish" {
            for (field, name, unit) in [
                ("input_tokens", "plasma.step.input_tokens", "{token}"),
                ("output_tokens", "plasma.step.output_tokens", "{token}"),
                ("tool_calls", "plasma.step.tool_calls", "{call}"),
            ] {
                if let Some(value) = self.number(field) {
                    count(series, name, unit, value);
                }
            }
        }
    }
}

type Series = BTreeMap<(&'static str, &'static str), Point>;

enum Point {
    Sum(u64),
    Histogram {
        count: u64,
        sum: f64,
        buckets: [u64; BOUNDS.len() + 1],
    },
}

impl Point {
    fn metric(self, name: &str, unit: &str, start: u64, end: u64) -> Value {
        let mut point =
            json!({"startTimeUnixNano": start.to_string(), "timeUnixNano": end.to_string()});
        let mut metric = json!({"name": name, "unit": unit});
        match self {
            Self::Sum(value) => {
                // NumberDataPoint.asInt is signed; cap before encoding as a decimal string.
                point["asInt"] = json!(value.min(i64::MAX as u64).to_string());
                metric["sum"] = json!({"aggregationTemporality": 1, "isMonotonic": true, "dataPoints": [point]});
            }
            Self::Histogram {
                count,
                sum,
                buckets,
            } => {
                point["count"] = json!(count.to_string());
                point["sum"] = json!(sum);
                point["explicitBounds"] = json!(BOUNDS);
                point["bucketCounts"] = json!(buckets.map(|n| n.to_string()));
                metric["histogram"] = json!({"aggregationTemporality": 1, "dataPoints": [point]});
            }
        }
        metric
    }
}

fn count(series: &mut Series, name: &'static str, unit: &'static str, n: u64) {
    if let Point::Sum(value) = series.entry((name, unit)).or_insert(Point::Sum(0)) {
        *value = value.saturating_add(n);
    }
}

fn observe(series: &mut Series, name: &'static str, millis: Option<u64>) {
    let Some(millis) = millis else { return };
    let seconds = millis as f64 / 1000.0;
    if let Point::Histogram {
        count,
        sum,
        buckets,
    } = series.entry((name, "s")).or_insert(Point::Histogram {
        count: 0,
        sum: 0.0,
        buckets: [0; BOUNDS.len() + 1],
    }) {
        *count += 1;
        *sum += seconds;
        buckets[BOUNDS.partition_point(|&bound| bound < seconds)] += 1;
    }
}

fn resource() -> Value {
    json!({"attributes": [attribute("service.name", json!({"stringValue": "plasma"}))]})
}

fn scope() -> Value {
    json!({"name": "plasma.diagnostics"})
}

#[cfg(test)]
mod tests;
