use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

use log::{LevelFilter, Log, Metadata, Record};
use plasma_tui::logging::{Logger, redact};
use serde_json::{Value, json};

struct Diagnostics {
    local: LevelFilter,
    file: Logger,
}

fn plain(fields: &Value) -> String {
    let mut out = fields["event"].as_str().unwrap_or_default().to_owned();
    for (k, v) in fields.as_object().into_iter().flatten() {
        match v {
            _ if k == "event" || k == "message" => {}
            Value::String(s) => out.push_str(&format!(" {k}={s}")),
            v => out.push_str(&format!(" {k}={v}")),
        }
    }
    if let Some(msg) = fields["message"].as_str() {
        out.push_str(": ");
        out.push_str(msg);
    }
    out
}

impl Log for Diagnostics {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        matches!(
            metadata.target(),
            "plasma_kernel::diagnostics" | "plasma_provider::diagnostics"
        ) && metadata.level() <= self.local.max(LevelFilter::Warn)
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let Ok(mut fields) = serde_json::from_str::<Value>(&record.args().to_string()) else {
            return;
        };
        if record.level() <= LevelFilter::Warn {
            self.file.event(&plain(&fields));
        }
        if record.level() > self.local {
            return;
        }
        if let Some(Value::String(msg)) = fields.get_mut("message") {
            *msg = redact(msg);
        }
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let component = record.target().split("::").next().unwrap_or("plasma");
        let line = json!({
            "time_ms": time.as_millis(),
            "level": record.level().as_str(),
            "component": component,
            "data": fields,
        });
        let _ = writeln!(std::io::stderr().lock(), "{line}");
    }

    fn flush(&self) {}
}

pub fn init(file: Logger) {
    let local = match std::env::var("PLASMA_LOG").as_deref() {
        Ok("info") => LevelFilter::Info,
        Ok("debug") => LevelFilter::Debug,
        _ => LevelFilter::Off,
    };
    if log::set_boxed_logger(Box::new(Diagnostics { local, file })).is_ok() {
        log::set_max_level(local.max(LevelFilter::Warn));
    }
}
