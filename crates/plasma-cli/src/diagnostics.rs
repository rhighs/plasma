use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

use log::{LevelFilter, Log, Metadata, Record};
use serde_json::json;

use crate::otlp;

struct Logger {
    local: LevelFilter,
    export: Option<otlp::Queue>,
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        matches!(
            metadata.target(),
            "plasma_server::diagnostics"
                | "plasma_kernel::diagnostics"
                | "plasma_provider::diagnostics"
        ) && (metadata.level() <= self.local
            || (metadata.level() <= LevelFilter::Debug
                && self.export.as_ref().is_some_and(|q| !q.is_closed())))
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let local = record.level() <= self.local;
        let slot = self.export.as_ref().and_then(|q| q.try_reserve().ok());
        if !local && slot.is_none() {
            return;
        }
        let Ok(fields) = serde_json::from_str::<serde_json::Value>(&record.args().to_string())
        else {
            return;
        };
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let component = record.target().split("::").next().unwrap_or("plasma");
        if let Some(slot) = slot
            && let Some(row) = otlp::log_record(time, component, record.level(), &fields)
        {
            slot.send(row);
        }
        if local {
            let line = json!({
                "time_ms": time.as_millis(),
                "level": record.level().as_str(),
                "component": component,
                "data": fields,
            });
            let _ = writeln!(std::io::stderr().lock(), "{line}");
        }
    }

    fn flush(&self) {}
}

pub fn init() -> Option<otlp::Worker> {
    let local = match std::env::var("PLASMA_LOG").as_deref() {
        Ok("info") => LevelFilter::Info,
        Ok("debug") => LevelFilter::Debug,
        _ => LevelFilter::Off,
    };
    let endpoints = [
        "PLASMA_OTLP_LOGS_ENDPOINT",
        "PLASMA_OTLP_TRACES_ENDPOINT",
        "PLASMA_OTLP_METRICS_ENDPOINT",
    ]
    .map(|key| std::env::var(key).ok());
    let (export, worker) = otlp::start(endpoints.each_ref().map(|url| url.as_deref()))
        .map_or((None, None), |(queue, worker)| (Some(queue), Some(worker)));
    let level = if export.is_some() {
        LevelFilter::Debug
    } else {
        local
    };
    if level == LevelFilter::Off
        || log::set_boxed_logger(Box::new(Logger { local, export })).is_err()
    {
        return None;
    }
    log::set_max_level(level);
    worker
}
