use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

use log::{LevelFilter, Log, Metadata, Record};
use serde_json::json;

struct Logger {
    local: LevelFilter,
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        matches!(
            metadata.target(),
            "plasma_server::diagnostics"
                | "plasma_kernel::diagnostics"
                | "plasma_provider::diagnostics"
        ) && metadata.level() <= self.local
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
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

pub fn init() {
    let local = match std::env::var("PLASMA_LOG").as_deref() {
        Ok("info") => LevelFilter::Info,
        Ok("debug") => LevelFilter::Debug,
        _ => LevelFilter::Off,
    };
    if local == LevelFilter::Off || log::set_boxed_logger(Box::new(Logger { local })).is_err() {
        return;
    }
    log::set_max_level(local);
}
