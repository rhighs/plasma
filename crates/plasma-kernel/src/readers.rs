use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use plasma_store::Reader;
use serde_json::json;
use tokio::runtime::{Handle, RuntimeFlavor};
use tokio::task::block_in_place;

use crate::Result;

/// Readers kept open while idle.
const IDLE: usize = 8;

/// Readers open at once. Each holds two or three file descriptors, so an
/// unbounded pool turns a burst of reads into "unable to open database file".
pub(crate) const MAX: usize = 16;

/// Read connections, bounded: an idle reader is taken at once, one is opened
/// while fewer than the cap exist, and past that a read waits for one to come
/// back.
pub(crate) struct Readers {
    dir: PathBuf,
    cap: usize,
    state: Mutex<State>,
    free: Condvar,
}

struct State {
    idle: Vec<Reader>,
    open: usize,
}

impl Readers {
    pub(crate) fn new(dir: &Path, first: Reader) -> Self {
        Self::capped(dir, first, MAX)
    }

    fn capped(dir: &Path, first: Reader, cap: usize) -> Self {
        Self {
            dir: dir.to_owned(),
            cap,
            state: Mutex::new(State {
                idle: vec![first],
                open: 1,
            }),
            free: Condvar::new(),
        }
    }

    /// Runs `f` on a reader. `f` must not read through the pool itself, or
    /// reads that each hold a reader could wait on one another.
    pub(crate) fn with<T>(&self, f: impl FnOnce(&Reader) -> Result<T>) -> Result<T> {
        let r = self.take();
        let out = catch_unwind(AssertUnwindSafe(|| f(&r)));
        self.give(r);
        out.unwrap_or_else(|p| resume_unwind(p))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A reader that cannot be opened, for want of descriptors, is waited
    /// for instead, since another read holds one that comes back. A new
    /// reader reads once before it is used: SQLite opens the log files of a
    /// connection on its first read, not when it opens.
    fn take(&self) -> Reader {
        let mut s = self.lock();
        let mut refused = false;
        loop {
            if let Some(r) = s.idle.pop() {
                return r;
            }
            if s.open < self.cap && !refused {
                s.open += 1;
                drop(s);
                let opened = Reader::open(&self.dir).and_then(|r| r.head().map(|_| r));
                s = self.lock();
                match opened {
                    Ok(r) => return r,
                    Err(e) => {
                        s.open -= 1;
                        refused = true;
                        log::debug!(target: "plasma_kernel::diagnostics", "{}", json!({"event": "reader.refused", "open": s.open, "error": e.to_string()}));
                    }
                }
                continue;
            }
            s = self.park(s);
        }
    }

    /// Waits for a reader to come back. Async code reads through the pool
    /// too, so a wait on a multi-thread runtime hands the worker to another
    /// thread instead of parking it. A current-thread runtime cannot, and the
    /// readers it waits for are held by other threads.
    fn park<'a>(&'a self, s: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        let wait = |s| self.free.wait(s).unwrap_or_else(PoisonError::into_inner);
        match Handle::try_current() {
            Ok(h) if h.runtime_flavor() == RuntimeFlavor::MultiThread => block_in_place(|| wait(s)),
            _ => wait(s),
        }
    }

    fn give(&self, r: Reader) {
        let mut s = self.lock();
        if s.idle.len() < IDLE {
            s.idle.push(r);
        } else {
            s.open -= 1;
        }
        drop(s);
        self.free.notify_one();
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Barrier};
    use std::thread;
    use std::time::Duration;

    use plasma_store::Store;

    use super::*;

    fn pool(cap: usize) -> (tempfile::TempDir, Store, Arc<Readers>) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let first = store.reader().unwrap();
        let readers = Arc::new(Readers::capped(dir.path(), first, cap));
        (dir, store, readers)
    }

    #[test]
    fn more_reads_than_the_cap_all_complete_without_exceeding_it() {
        let (_dir, _store, readers) = pool(3);
        let live = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let done = Arc::new(AtomicUsize::new(0));
        let start = Arc::new(Barrier::new(24));
        let threads: Vec<_> = (0..24)
            .map(|_| {
                let (readers, live, peak, done, start) = (
                    Arc::clone(&readers),
                    Arc::clone(&live),
                    Arc::clone(&peak),
                    Arc::clone(&done),
                    Arc::clone(&start),
                );
                thread::spawn(move || {
                    start.wait();
                    readers
                        .with(|r| {
                            let n = live.fetch_add(1, Ordering::SeqCst) + 1;
                            peak.fetch_max(n, Ordering::SeqCst);
                            r.head()?;
                            thread::sleep(Duration::from_millis(20));
                            live.fetch_sub(1, Ordering::SeqCst);
                            Ok(())
                        })
                        .unwrap();
                    done.fetch_add(1, Ordering::SeqCst);
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(done.load(Ordering::SeqCst), 24);
        assert_eq!(peak.load(Ordering::SeqCst), 3);
        assert!(readers.lock().open <= 3);
    }

    #[test]
    fn a_reader_that_cannot_open_waits_for_one_to_come_back() {
        let (dir, _store, readers) = pool(2);
        let held = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        let holder = {
            let (readers, held, release) = (
                Arc::clone(&readers),
                Arc::clone(&held),
                Arc::clone(&release),
            );
            thread::spawn(move || {
                readers
                    .with(|r| {
                        held.wait();
                        release.wait();
                        Ok(r.head()?)
                    })
                    .unwrap()
            })
        };
        held.wait();
        let db = dir.path().join("kernel.db");
        let away = dir.path().join("away.db");
        std::fs::rename(&db, &away).unwrap();
        assert!(Reader::open(dir.path()).is_err());
        let waiter = {
            let readers = Arc::clone(&readers);
            thread::spawn(move || readers.with(|r| Ok(r.head()?)).unwrap())
        };
        thread::sleep(Duration::from_millis(100));
        assert!(!waiter.is_finished());
        std::fs::rename(&away, &db).unwrap();
        release.wait();
        assert_eq!(holder.join().unwrap(), waiter.join().unwrap());
        assert_eq!(readers.lock().open, 1);
    }

    #[test]
    fn a_read_waiting_for_a_reader_does_not_park_a_runtime_worker() {
        let (_dir, _store, readers) = pool(1);
        let (done, finished) = std::sync::mpsc::channel();
        thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async {
                let (held_tx, held) = std::sync::mpsc::channel();
                let (free, free_rx) = std::sync::mpsc::channel::<()>();
                let r = Arc::clone(&readers);
                let holder = tokio::task::spawn_blocking(move || {
                    r.with(|r| {
                        held_tx.send(()).unwrap();
                        free_rx.recv().unwrap();
                        Ok(r.head()?)
                    })
                });
                held.recv().unwrap();
                let r = Arc::clone(&readers);
                let waiter = tokio::spawn(async move { r.with(|r| Ok(r.head()?)) });
                tokio::time::sleep(Duration::from_millis(100)).await;
                free.send(()).unwrap();
                holder.await.unwrap().unwrap();
                waiter.await.unwrap().unwrap();
            });
            done.send(()).unwrap();
        });
        assert!(
            finished.recv_timeout(Duration::from_secs(10)).is_ok(),
            "a read waiting for a reader parked the only runtime worker"
        );
    }

    #[test]
    fn a_panicking_read_returns_its_reader() {
        let (_dir, _store, readers) = pool(1);
        let r = Arc::clone(&readers);
        assert!(
            thread::spawn(move || r.with(|_| -> Result<()> { resume_unwind(Box::new("boom")) }))
                .join()
                .is_err()
        );
        assert!(readers.with(|r| Ok(r.head()?)).is_ok());
    }
}
