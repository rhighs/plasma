use std::io::Write;
use std::sync::Once;
use std::time::{SystemTime, UNIX_EPOCH};

use log::{LevelFilter, Log, Metadata, Record};
use serde_json::json;

struct Logger;

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        matches!(
            metadata.target(),
            "plasma_server::diagnostics"
                | "plasma_kernel::diagnostics"
                | "plasma_provider::diagnostics"
        ) && metadata.level() <= log::max_level()
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let Ok(fields) = serde_json::from_str::<serde_json::Value>(&record.args().to_string())
        else {
            return;
        };
        let line = json!({
            "time_ms": SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis()),
            "level": record.level().as_str(),
            "component": record.target().split("::").next().unwrap_or("plasma"),
            "data": fields,
        });
        let _ = writeln!(std::io::stderr().lock(), "{line}");
    }

    fn flush(&self) {}
}

pub fn init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let level = match std::env::var("PLASMA_LOG").as_deref() {
            Ok("info") => LevelFilter::Info,
            Ok("debug") => LevelFilter::Debug,
            _ => return,
        };
        if log::set_logger(&Logger).is_ok() {
            log::set_max_level(level);
        }
    });
}
