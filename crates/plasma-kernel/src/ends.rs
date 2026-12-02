//! Who waits for a child session's turn to end. The store thread wakes each
//! waiter itself, so an event costs one lookup and not a bus receiver and a
//! copy of the event for every child that runs.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::oneshot;

use crate::Signal;
use crate::turn::unrecorded;

/// The reason the turn ended, or why its end could not be recorded.
pub(crate) type End = std::result::Result<String, String>;

struct Waiter {
    id: u64,
    rid: Option<String>,
    tx: oneshot::Sender<End>,
}

#[derive(Default)]
pub(crate) struct Ends {
    next: AtomicU64,
    waiters: Mutex<HashMap<String, Vec<Waiter>>>,
}

/// A registered wait. Dropping it unregisters.
pub(crate) struct Wait {
    ends: Arc<Ends>,
    child: String,
    id: u64,
    pub(crate) rx: oneshot::Receiver<End>,
}

impl Ends {
    fn waiters(&self) -> std::sync::MutexGuard<'_, HashMap<String, Vec<Waiter>>> {
        self.waiters.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Registers for the next end of a turn of `child`; `rid` is the request
    /// the wait follows, if any.
    pub(crate) fn wait(self: &Arc<Self>, child: &str, rid: Option<&str>) -> Wait {
        let (tx, rx) = oneshot::channel();
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.waiters()
            .entry(child.to_owned())
            .or_default()
            .push(Waiter {
                id,
                rid: rid.map(str::to_owned),
                tx,
            });
        Wait {
            ends: Arc::clone(self),
            child: child.to_owned(),
            id,
            rx,
        }
    }

    pub(crate) fn finished(&self, child: &str, rid: Option<&str>, reason: &str) {
        let mut map = self.waiters();
        let Some(ws) = map.get_mut(child) else {
            return;
        };
        let mut i = 0;
        while i < ws.len() {
            let matches = match (ws[i].rid.as_deref(), rid) {
                (Some(expected), actual) => actual == Some(expected),
                (None, _) => true,
            };
            if matches {
                let _ = ws.swap_remove(i).tx.send(Ok(reason.to_owned()));
            } else {
                i += 1;
            }
        }
        if ws.is_empty() {
            map.remove(child);
        }
    }

    /// Fails the waiters an `unrecorded` live signal belongs to.
    pub(crate) fn unrecorded(&self, sig: &Signal) {
        let Signal::Live { session_id, .. } = sig else {
            return;
        };
        let mut map = self.waiters();
        let Some(ws) = map.get_mut(session_id) else {
            return;
        };
        let mut i = 0;
        while i < ws.len() {
            match unrecorded(sig, session_id, None, ws[i].rid.as_deref()) {
                Some(msg) => {
                    let _ = ws.swap_remove(i).tx.send(Err(msg));
                }
                None => i += 1,
            }
        }
        if ws.is_empty() {
            map.remove(session_id);
        }
    }
}

impl Drop for Wait {
    fn drop(&mut self) {
        let mut map = self.ends.waiters();
        if let Some(ws) = map.get_mut(&self.child) {
            ws.retain(|w| w.id != self.id);
            if ws.is_empty() {
                map.remove(&self.child);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tokio::sync::oneshot::error::TryRecvError;

    use super::*;

    fn unrecorded_for(child: &str, rid: &str) -> Signal {
        Signal::Live {
            after: 0,
            session_id: child.into(),
            kind: crate::turn::UNRECORDED,
            data: json!({ "turn_id": "t1", "request_id": rid, "error": "disk full" }),
        }
    }

    #[test]
    fn a_turn_end_wakes_the_waiters_of_that_child_only() {
        let ends = Arc::new(Ends::default());
        let (mut a, mut b) = (ends.wait("a", None), ends.wait("b", None));
        ends.finished("a", None, "stop");
        assert_eq!(a.rx.try_recv(), Ok(Ok("stop".to_owned())));
        assert_eq!(b.rx.try_recv(), Err(TryRecvError::Empty));
        ends.finished("b", None, "failed");
        assert_eq!(b.rx.try_recv(), Ok(Ok("failed".to_owned())));
    }

    #[test]
    fn a_turn_end_with_request_id_wakes_only_matching_waiters() {
        let ends = Arc::new(Ends::default());
        let (mut r1, mut r2, mut any) = (
            ends.wait("a", Some("r1")),
            ends.wait("a", Some("r2")),
            ends.wait("a", None),
        );
        ends.finished("a", Some("r1"), "stop");
        assert_eq!(r1.rx.try_recv(), Ok(Ok("stop".to_owned())));
        assert_eq!(any.rx.try_recv(), Ok(Ok("stop".to_owned())));
        assert_eq!(r2.rx.try_recv(), Err(TryRecvError::Empty));
        // An untagged turn finish (e.g. `/compact` or `!shell`) must not wake a keyed waiter.
        ends.finished("a", None, "stop");
        assert_eq!(r2.rx.try_recv(), Err(TryRecvError::Empty));
        ends.finished("a", Some("r2"), "failed");
        assert_eq!(r2.rx.try_recv(), Ok(Ok("failed".to_owned())));
    }

    #[test]
    fn an_unrecorded_turn_fails_only_the_wait_that_follows_its_request() {
        let ends = Arc::new(Ends::default());
        let (mut ours, mut other) = (ends.wait("a", Some("r1")), ends.wait("a", Some("r2")));
        ends.unrecorded(&unrecorded_for("a", "r1"));
        let got = ours.rx.try_recv();
        assert!(
            matches!(&got, Ok(Err(msg)) if msg.contains("disk full")),
            "{got:?}"
        );
        assert_eq!(other.rx.try_recv(), Err(TryRecvError::Empty));
        ends.finished("a", Some("r2"), "stop");
        assert_eq!(other.rx.try_recv(), Ok(Ok("stop".to_owned())));
    }

    #[test]
    fn a_dropped_wait_leaves_nothing_registered() {
        let ends = Arc::new(Ends::default());
        let (first, second) = (ends.wait("a", None), ends.wait("a", None));
        drop(first);
        assert_eq!(ends.waiters().get("a").map(Vec::len), Some(1));
        drop(second);
        assert!(ends.waiters().is_empty());
    }
}
