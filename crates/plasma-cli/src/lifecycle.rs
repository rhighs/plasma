//! What a server leaves behind when it stops: a line for the signal, a report
//! for every panic, and a bound on how long stopping may take.

use std::backtrace::Backtrace;
use std::panic::PanicHookInfo;
use std::time::Duration;

/// How long a stopping server may take before it exits anyway. `plasma stop`
/// waits 15 s.
pub const STOP_WAIT: Duration = Duration::from_secs(10);

/// Runs `expired` on a thread of its own after `wait`. The thread dies with
/// the process, so a stop that finishes in time never reaches it, and one
/// that hangs anywhere (a blocking task, a lock, the runtime's drop) still
/// ends.
pub fn watchdog(wait: Duration, expired: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        std::thread::sleep(wait);
        expired();
    });
}

pub fn exit_after_stop_wait() {
    watchdog(STOP_WAIT, || {
        eprintln!(
            "plasma: stopping took more than {}s; exiting",
            STOP_WAIT.as_secs()
        );
        std::process::exit(1);
    });
}

/// Puts every panic, with its thread, place and backtrace, on stderr, which
/// is the server's log: a panic in a task or thread does not end the process,
/// so nothing else would say that a request or the writer died.
pub fn log_panics() {
    std::panic::set_hook(Box::new(|info| eprintln!("{}", report(info))));
}

fn report(info: &PanicHookInfo<'_>) -> String {
    let thread = std::thread::current();
    let msg = info
        .payload()
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
        .unwrap_or("non-string payload");
    let at = info
        .location()
        .map_or_else(|| "unknown".to_owned(), ToString::to_string);
    format!(
        "plasma: {} panic in thread {} at {at}: {msg}\n{}",
        crate::now_ms() / 1000,
        thread.name().unwrap_or("unnamed"),
        Backtrace::force_capture()
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    #[test]
    fn the_watchdog_fires_after_its_wait_and_not_before() {
        let (tx, rx) = channel();
        super::watchdog(Duration::from_millis(300), move || {
            let _ = tx.send(());
        });
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
    }

    #[test]
    #[expect(clippy::panic, reason = "the test raises a panic to check the report")]
    fn a_panic_report_names_the_thread_the_place_the_message_and_a_backtrace() {
        static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(|info| {
            if let Ok(mut seen) = SEEN.lock() {
                seen.push(super::report(info));
            }
        }));
        let _ = std::thread::Builder::new()
            .name("writer".into())
            .spawn(|| std::panic::panic_any("disk on fire".to_owned()))
            .map(std::thread::JoinHandle::join);
        std::panic::set_hook(prev);
        let seen = SEEN.lock().map(|s| s.clone()).unwrap_or_default();
        let line = seen.first().map_or("", String::as_str);
        assert!(line.starts_with("plasma: "), "{line}");
        assert!(line.contains("panic in thread writer at "), "{line}");
        assert!(line.contains("disk on fire"), "{line}");
        assert!(line.contains('\n'), "{line}");
    }
}
