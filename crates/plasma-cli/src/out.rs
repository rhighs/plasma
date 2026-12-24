use std::fmt;
use std::io::{self, ErrorKind, Write};

pub(crate) fn write(bytes: &[u8]) -> io::Result<()> {
    let mut o = io::stdout().lock();
    o.write_all(bytes)?;
    o.flush()
}

pub(crate) fn emit(bytes: &[u8]) {
    let Err(e) = write(bytes) else {
        return;
    };
    if e.kind() == ErrorKind::BrokenPipe {
        std::process::exit(0);
    }
    err(format_args!("plasma: {}", failed(&e)));
    std::process::exit(1);
}

pub(crate) fn failed(e: &io::Error) -> String {
    format!("cannot write to stdout: {e}")
}

pub(crate) fn err(line: fmt::Arguments<'_>) {
    let _ = writeln!(io::stderr(), "{line}");
}

#[cfg(unix)]
pub(crate) fn reader_gone() -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let o = io::stdout();
    let mut fds = [PollFd::new(&o, PollFlags::OUT)];
    let now = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    poll(&mut fds, Some(&now)).is_ok()
        && fds[0].revents().intersects(PollFlags::HUP | PollFlags::ERR)
}

#[cfg(windows)]
pub(crate) fn reader_gone() -> bool {
    false
}

macro_rules! outln {
    ($($arg:tt)*) => {
        $crate::out::emit(format!("{}\n", format_args!($($arg)*)).as_bytes())
    };
}

macro_rules! errln {
    ($($arg:tt)*) => {
        $crate::out::err(format_args!($($arg)*))
    };
}

pub(crate) use {errln, outln};
