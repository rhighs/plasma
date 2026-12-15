use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::signal::windows::{ctrl_break, ctrl_c, ctrl_close, ctrl_logoff, ctrl_shutdown};

use crate::sandbox::{Result, err};

pub struct Interrupt {
    fired: Arc<AtomicBool>,
    task: tokio::task::JoinHandle<()>,
}

impl Interrupt {
    pub fn arm() -> Result<Self> {
        let mut c = ctrl_c().map_err(err)?;
        let mut b = ctrl_break().map_err(err)?;
        let mut close = ctrl_close().map_err(err)?;
        let mut logoff = ctrl_logoff().map_err(err)?;
        let mut shutdown = ctrl_shutdown().map_err(err)?;
        let fired = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&fired);
        let task = tokio::spawn(async move {
            tokio::select! {
                _ = c.recv() => {}
                _ = b.recv() => {}
                _ = close.recv() => {}
                _ = logoff.recv() => {}
                _ = shutdown.recv() => {}
            }
            flag.store(true, Ordering::SeqCst);
        });
        Ok(Self { fired, task })
    }

    pub fn poll_signal(&self, _tty: bool) -> Result<bool> {
        Ok(self.fired.load(Ordering::SeqCst))
    }

    pub fn wait(&self, tty: bool) -> Result<()> {
        if self.poll_signal(tty)? {
            Err("sandbox interrupted".into())
        } else {
            Ok(())
        }
    }
}

impl Drop for Interrupt {
    fn drop(&mut self) {
        self.task.abort();
    }
}
