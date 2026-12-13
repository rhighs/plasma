use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::io;
use std::os::unix::net::UnixStream;

use crate::sandbox::{Result, err};

pub struct Interrupt {
    reader: UnixStream,
    handlers: Vec<signal_hook::SigId>,
}

impl Interrupt {
    pub fn arm() -> Result<Self> {
        use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
        let (reader, writer) = UnixStream::pair().map_err(err)?;
        let mut guard = Self {
            reader,
            handlers: Vec::new(),
        };
        for sig in [SIGINT, SIGHUP, SIGTERM] {
            guard.handlers.push(
                signal_hook::low_level::pipe::register(sig, writer.try_clone().map_err(err)?)
                    .map_err(err)?,
            );
        }
        Ok(guard)
    }

    pub fn poll_signal(&self, tty: bool) -> Result<bool> {
        let stdin = io::stdin();
        let mut fds = [
            PollFd::new(&self.reader, PollFlags::IN),
            PollFd::new(&stdin, PollFlags::IN),
        ];
        let timeout = (!tty).then_some(Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        });
        loop {
            let watched = if tty { &mut fds[..] } else { &mut fds[..1] };
            match poll(watched, timeout.as_ref()) {
                Err(rustix::io::Errno::INTR) => continue,
                Err(e) => return Err(err(e)),
                Ok(_) if !fds[0].revents().is_empty() => return Ok(true),
                Ok(_) => return Ok(false),
            }
        }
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
        for id in self.handlers.drain(..) {
            signal_hook::low_level::unregister(id);
        }
    }
}
