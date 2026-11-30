//! Terminal lifecycle: the fullscreen alternate screen or an inline viewport,
//! bracketed paste, focus events, a keyboard-protocol probe and a restore that
//! survives panics and signals.
//!
//! Fullscreen owns the alternate screen and reports the mouse so the
//! transcript can scroll and a click can expand a tool call. Inline leaves the
//! mouse to native scrollback except while the operator opens retained history.
//! Reporting covers the whole terminal, not just the bottom viewport.

use crate::layout::inline_height;
use crate::link;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use plasma_tui_core::ScreenMode;
use ratatui::backend::{Backend, ClearType, CrosstermBackend, WindowSize};
use ratatui::buffer::Cell;
use ratatui::crossterm::cursor::{Hide, MoveTo, Show};
use ratatui::crossterm::queue;
use ratatui::crossterm::style::Print;
use ratatui::crossterm::terminal::{
    BeginSynchronizedUpdate, Clear, ClearType as CrosstermClearType, EndSynchronizedUpdate,
    disable_raw_mode, enable_raw_mode,
};
use ratatui::layout::{Position, Rect, Size};
use ratatui::text::Line;
use ratatui::{Terminal, TerminalOptions, Viewport};
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, Once, OnceLock};

/// Terminal queries and key reads share one input parser.
static TERMINAL_IO: Mutex<()> = Mutex::new(());

/// Serialise terminal queries with key reads.
pub fn lock_io() -> MutexGuard<'static, ()> {
    match TERMINAL_IO.lock() {
        Ok(guard) => guard,
        // A panic while holding the lock does not corrupt the terminal; the
        // panic hook restored it before unwinding.
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Bracketed paste is on for the whole session.
pub const BRACKETED_PASTE_ON: &str = "\x1b[?2004h";
/// Bracketed paste is off on restore.
pub const BRACKETED_PASTE_OFF: &str = "\x1b[?2004l";
/// Focus reporting lets the client know when the viewport is actually visible.
pub const FOCUS_ON: &str = "\x1b[?1004h";
pub const FOCUS_OFF: &str = "\x1b[?1004l";
/// The Kitty keyboard protocol is pushed only when the probe succeeded.
pub const KEYBOARD_ON: &str = "\x1b[>1u";
pub const KEYBOARD_OFF: &str = "\x1b[<u";
/// The alternate screen, entered only in fullscreen mode.
pub const ALT_SCREEN_ON: &str = "\x1b[?1049h";
pub const ALT_SCREEN_OFF: &str = "\x1b[?1049l";
/// Button and drag reporting with SGR coordinates, for the wheel, clicks and
/// mouse selection in fullscreen mode.
pub const MOUSE_ON: &str = "\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1006h";
pub const MOUSE_OFF: &str = "\x1b[?1006l\x1b[?1003l\x1b[?1002l\x1b[?1000l";
const HISTORY_MOUSE_ON: &str = "\x1b[?1000h\x1b[?1006h";
const HISTORY_MOUSE_OFF: &str = "\x1b[?1006l\x1b[?1000l";
pub const CURSOR_ON: &str = "\x1b[?25h";
pub const CURSOR_OFF: &str = "\x1b[?25l";
/// Clear the visible screen, home the cursor and then drop the scrollback, so
/// no row of the previous page stays on screen above the new one.
pub const CLEAR_ALL: &str = "\x1b[2J\x1b[H\x1b[3J";
/// Save the window title on the terminal's title stack.
pub const TITLE_PUSH: &str = "\x1b[22;0t";
/// Restore the window title saved by [`TITLE_PUSH`].
pub const TITLE_POP: &str = "\x1b[23;0t";
/// OSC 52 writes the system clipboard through the terminal.
pub const OSC52_PREFIX: &str = "\x1b]52;c;";
pub const OSC52_SUFFIX: &str = "\x07";

/// The terminal capabilities this client turns on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Setup {
    pub keyboard_enhancement: bool,
    pub bracketed_paste: bool,
    pub focus_events: bool,
    /// The client writes the window title, so the previous one is saved on the
    /// title stack at startup and restored on every exit path.
    pub title: bool,
    /// The alternate screen and fullscreen mouse reporting are on.
    pub fullscreen: bool,
    history_mouse: bool,
}

impl Setup {
    pub fn new(keyboard_enhancement: bool) -> Self {
        Self {
            keyboard_enhancement,
            bracketed_paste: true,
            focus_events: true,
            title: false,
            fullscreen: false,
            history_mouse: false,
        }
    }

    pub fn with_title(self, title: bool) -> Self {
        Self { title, ..self }
    }

    pub fn with_fullscreen(self, fullscreen: bool) -> Self {
        Self { fullscreen, ..self }
    }

    /// The startup sequence. Only fullscreen mode reports the mouse.
    pub fn startup(&self) -> String {
        let mut sequence = String::new();
        if self.fullscreen {
            sequence.push_str(ALT_SCREEN_ON);
            sequence.push_str(MOUSE_ON);
        }
        if self.bracketed_paste {
            sequence.push_str(BRACKETED_PASTE_ON);
        }
        if self.focus_events {
            sequence.push_str(FOCUS_ON);
        }
        if self.keyboard_enhancement {
            sequence.push_str(KEYBOARD_ON);
        }
        if self.title {
            sequence.push_str(TITLE_PUSH);
        }
        sequence.push_str(CURSOR_OFF);
        sequence
    }

    /// The restore sequence, in the reverse order of `startup`.
    pub fn restore(&self) -> String {
        let mut sequence = String::from(CURSOR_ON);
        if self.title {
            sequence.push_str(TITLE_POP);
        }
        if self.keyboard_enhancement {
            sequence.push_str(KEYBOARD_OFF);
        }
        if self.focus_events {
            sequence.push_str(FOCUS_OFF);
        }
        if self.bracketed_paste {
            sequence.push_str(BRACKETED_PASTE_OFF);
        }
        if self.fullscreen {
            sequence.push_str(MOUSE_OFF);
            sequence.push_str(ALT_SCREEN_OFF);
        } else if self.history_mouse {
            sequence.push_str(HISTORY_MOUSE_OFF);
        }
        sequence
    }
}

/// Whether the terminal might support the Kitty keyboard enhancement protocol.
///
/// Skipping terminals known not to implement `CSI ? u` avoids a blocking
/// terminal round-trip timeout on startup.
pub fn should_probe_keyboard(get: &impl Fn(&str) -> Option<String>) -> bool {
    let term_program = get("TERM_PROGRAM").unwrap_or_default();
    let term_program = term_program.trim();
    if term_program.eq_ignore_ascii_case("Apple_Terminal") {
        return false;
    }
    // Termux on Android does not implement the Kitty keyboard protocol;
    // keep probing when attached over SSH from an external terminal.
    if get("TERMUX_VERSION").is_some_and(|v| !v.trim().is_empty())
        && get("SSH_TTY").is_none_or(|v| v.trim().is_empty())
    {
        return false;
    }
    let term = get("TERM").unwrap_or_default();
    let term_lower = term.trim().to_ascii_lowercase();
    let dec = term_lower
        .strip_prefix("vt")
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
    if matches!(term_lower.as_str(), "dumb" | "linux") || dec {
        return false;
    }
    if term_lower.starts_with("screen") {
        let term_program_lower = term_program.to_ascii_lowercase();
        let modern = ["kitty", "ghostty", "wezterm", "iterm"]
            .into_iter()
            .any(|name| term_lower.contains(name) || term_program_lower.contains(name));
        if !modern {
            return false;
        }
    }
    true
}

/// Probe the keyboard protocol once, before the input thread starts. The probe
/// enables raw mode itself when it is not already on.
pub fn probe_keyboard() -> bool {
    if !should_probe_keyboard(&|name| std::env::var(name).ok()) {
        return false;
    }
    ratatui::crossterm::terminal::supports_keyboard_enhancement().unwrap_or(false)
}

/// Move the controlling terminal onto stdin when the CLI handed us a pipe.
///
/// The CLI writes one JSON handshake to stdin and closes it, so crossterm would
/// otherwise try to read keys from a pipe at EOF. Reading the handshake is the
/// only thing that uses the pipe; afterwards the operator's terminal is stdin.
///
/// stdout is duplicated first because it is the real pty the CLI inherited.
/// Reopening `/dev/tty` here would point the event source at the special device
/// node, which kqueue cannot monitor on macOS.
///
/// Windows needs no move: crossterm reads keys from the console input buffer
/// (`CONIN$`), not from the stdin handle, so a console on stdout is enough.
pub fn attach_terminal() -> Result<(), String> {
    use std::io::IsTerminal;
    if std::io::stdin().is_terminal() {
        return Ok(());
    }
    if std::io::stdout().is_terminal() {
        #[cfg(unix)]
        return rustix::stdio::dup2_stdin(std::io::stdout())
            .map_err(|error| format!("could not attach the terminal to stdin: {error}"));
        #[cfg(not(unix))]
        return Ok(());
    }
    if std::io::stderr().is_terminal() {
        #[cfg(unix)]
        return rustix::stdio::dup2_stdin(std::io::stderr())
            .map_err(|error| format!("could not attach the terminal to stdin: {error}"));
        #[cfg(not(unix))]
        return Ok(());
    }
    Err(
        "plasma needs an interactive terminal, but stdin, stdout and stderr are not one."
            .to_string(),
    )
}

/// Refuse a terminal that cannot run an interactive client.
///
/// `TERM=dumb` means no cursor addressing, no colour and no reliable keys. The
/// message is plain text because the terminal may not render anything else.
pub fn require_capable(get: &impl Fn(&str) -> Option<String>) -> Result<(), String> {
    if get("TERM").is_some_and(|term| term.trim().eq_ignore_ascii_case("dumb")) {
        return Err(
            "TERM=dumb cannot run the interactive client: it has no cursor addressing or colour. Run plasma from a real terminal or set TERM=xterm-256color.".to_string(),
        );
    }
    Ok(())
}

/// Maximum time to wait for `tmux display-message` before falling back.
const TMUX_FEATURES_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(150);

pub(crate) fn record_tmux_session(session_id: Option<&str>) {
    let Ok(pane) = std::env::var("TMUX_PANE") else {
        return;
    };
    if pane.is_empty() {
        return;
    }
    let session_id = session_id.map(str::to_owned);
    let run = move || {
        let _ = tmux_session_command(&pane, session_id.as_deref()).status();
    };
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn_blocking(run);
    } else {
        let _ = std::thread::Builder::new()
            .name("plasma-tmux-session".into())
            .spawn(run);
    }
}

fn tmux_session_command(pane: &str, session_id: Option<&str>) -> std::process::Command {
    let value = serde_json::json!({
        "pid": std::process::id(),
        "session_id": session_id,
    });
    let mut command = std::process::Command::new("tmux");
    command
        .args(["set-option", "-p", "-t", pane, "@plasma-session"])
        .arg(value.to_string())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    command
}

fn bounded_command_stdout(
    mut command: std::process::Command,
    timeout: std::time::Duration,
) -> String {
    let Ok(mut child) = command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return String::new();
    };
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return String::new();
                }
                let mut stdout = String::new();
                if let Some(mut out) = child.stdout.take() {
                    use std::io::Read as _;
                    let _ = out.read_to_string(&mut stdout);
                }
                return stdout.trim().to_string();
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return String::new();
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return String::new();
            }
        }
    }
}

/// The outer terminal's features as tmux reports them for this client, asked
/// once. Empty outside tmux or when tmux cannot answer.
fn tmux_features() -> &'static str {
    static FEATURES: OnceLock<String> = OnceLock::new();
    FEATURES.get_or_init(|| {
        if std::env::var_os("TMUX").is_none_or(|value| value.is_empty()) {
            return String::new();
        }
        let mut command = std::process::Command::new("tmux");
        command.args(["display-message", "-p", "#{client_termfeatures}"]);
        bounded_command_stdout(command, TMUX_FEATURES_TIMEOUT)
    })
}

/// What tmux hides from the environment: the outer terminal's truecolor and
/// OSC 8 support live in tmux's client features, not `COLORTERM` or `TERM`.
pub fn tmux_fallback(name: &str, features: impl FnOnce() -> &'static str) -> Option<String> {
    let feature = match name {
        "COLORTERM" => "RGB",
        "PLASMA_HYPERLINKS" => "hyperlinks",
        _ => return None,
    };
    features()
        .split(',')
        .any(|have| have == feature)
        .then(|| if feature == "RGB" { "truecolor" } else { "on" }.to_string())
}

/// An environment variable, filled in from tmux's client features when unset.
pub fn environment(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .or_else(|| tmux_fallback(name, tmux_features))
}

/// What a clipboard write can honestly claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardWrite {
    /// A host clipboard was written and can be read back.
    Confirmed,
    /// Only an OSC 52 sequence was sent; the terminal did not report success.
    Unconfirmed,
}

/// The OSC 52 sequence for one string. `c` selects the system clipboard.
pub fn clipboard_sequence(text: &str) -> String {
    format!("{OSC52_PREFIX}{}{OSC52_SUFFIX}", STANDARD.encode(text))
}

/// Send one OSC 52 write. There is no reply to wait for, so a write is always
/// reported as unconfirmed rather than pretending the clipboard changed.
pub fn copy_to_clipboard(text: &str) -> io::Result<ClipboardWrite> {
    // tmux drops an app's OSC 52 under its default `set-clipboard external`.
    // Its own buffer always takes the text, and `-w` forwards it to the outer
    // terminal's clipboard when that terminal has tmux's `clipboard` feature.
    if std::env::var_os("TMUX").is_some()
        && tmux_load_buffer(text)
        && tmux_features().split(',').any(|have| have == "clipboard")
    {
        return Ok(ClipboardWrite::Confirmed);
    }
    let mut stdout = io::stdout();
    stdout.write_all(clipboard_sequence(text).as_bytes())?;
    stdout.flush()?;
    Ok(ClipboardWrite::Unconfirmed)
}

fn tmux_load_buffer(text: &str) -> bool {
    let child = std::process::Command::new("tmux")
        .args(["load-buffer", "-w", "-"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        return false;
    };
    let written = child
        .stdin
        .take()
        .is_some_and(|mut stdin| stdin.write_all(text.as_bytes()).is_ok());
    child.wait().is_ok_and(|status| status.success()) && written
}

/// The notice for a copy. An OSC 52 write has no reply, so it only claims
/// the request was sent.
pub fn clipboard_notice(result: ClipboardWrite) -> &'static str {
    match result {
        ClipboardWrite::Confirmed => "copied",
        ClipboardWrite::Unconfirmed => "copy sent",
    }
}

/// No inline viewport is on screen.
const NO_VIEWPORT: u32 = u32::MAX;
/// The top row of the inline viewport the last frame drew, so every exit
/// path can erase it.
static VIEWPORT_TOP: AtomicU32 = AtomicU32::new(NO_VIEWPORT);
/// The history rows written above the inline viewport since the screen was
/// last cleared, so an exit can erase the ones still on screen.
static INSERTED: AtomicU32 = AtomicU32::new(0);
/// The capabilities currently on, for the panic and signal restores.
static ACTIVE: Mutex<Option<Setup>> = Mutex::new(None);
/// Set by a stop signal; the runtime loop quits through its normal path.
static STOP: AtomicBool = AtomicBool::new(false);
static HOOKS: Once = Once::new();
/// How long the runtime gets to quit after a stop signal before the signal
/// thread restores the terminal and exits by itself.
#[cfg(unix)]
const STOP_GRACE: std::time::Duration = std::time::Duration::from_secs(2);

/// Record where the inline viewport starts. `None` when no viewport is on
/// screen, such as in fullscreen mode.
pub fn record_viewport(top: Option<u16>) {
    VIEWPORT_TOP.store(top.map_or(NO_VIEWPORT, u32::from), Ordering::Relaxed);
}

fn record_inserted(rows: u32) {
    INSERTED.store(rows, Ordering::Relaxed);
}

/// Whether a stop signal asked the client to quit.
pub fn stop_requested() -> bool {
    STOP.load(Ordering::Relaxed)
}

/// Everything a restore writes: the inline viewport and the `inserted` history
/// rows above it that are still on screen are erased from the first of them,
/// so the shell's prompt continues where plasma started, and then the
/// capabilities are turned off. Rows that scrolled into the terminal's
/// scrollback stay there.
pub fn restore_sequence(setup: Setup, viewport_top: Option<u16>, inserted: u16) -> String {
    let mut sequence = String::new();
    if let Some(top) = viewport_top.filter(|_| !setup.fullscreen) {
        let first = top - inserted.min(top);
        sequence.push_str(&format!("\x1b[{};1H\x1b[J", u32::from(first) + 1));
    }
    sequence.push_str(&setup.restore());
    sequence
}

/// Write the restore sequence and leave raw mode. Safe to call twice: the
/// viewport is erased only once.
pub fn restore_now(setup: Setup) {
    let top = VIEWPORT_TOP.swap(NO_VIEWPORT, Ordering::Relaxed);
    let top = u16::try_from(top).ok();
    let inserted = u16::try_from(INSERTED.swap(0, Ordering::Relaxed)).unwrap_or(u16::MAX);
    let mut stdout = io::stdout();
    let _ = stdout.write_all(restore_sequence(setup, top, inserted).as_bytes());
    let _ = stdout.flush();
    let _ = disable_raw_mode();
}

fn active() -> Option<Setup> {
    ACTIVE.try_lock().ok().and_then(|setup| *setup)
}

fn set_active(setup: Option<Setup>) {
    match ACTIVE.lock() {
        Ok(mut active) => *active = setup,
        Err(poisoned) => *poisoned.into_inner() = setup,
    }
}

/// Turn a stop signal into a quit the runtime loop sees on its next tick, so
/// the normal shutdown erases the viewport with its real geometry. A second
/// signal, or a loop that does not quit in time, restores here and exits.
#[cfg(unix)]
fn watch_signals() -> io::Result<()> {
    use signal_hook::consts::signal::{SIGHUP, SIGINT, SIGTERM};
    use signal_hook::iterator::Signals;
    let mut signals = Signals::new([SIGTERM, SIGINT, SIGHUP])?;
    std::thread::spawn(move || {
        if signals.forever().next().is_none() {
            return;
        }
        STOP.store(true, Ordering::Relaxed);
        let started = std::time::Instant::now();
        while started.elapsed() < STOP_GRACE {
            if signals.pending().next().is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if let Some(setup) = active() {
            restore_now(setup);
        }
        std::process::exit(130);
    });
    Ok(())
}

/// Raw mode on Windows turns Ctrl+C into a key event, and a closed console
/// takes the process with it, so there is no signal to restore on.
#[cfg(not(unix))]
fn watch_signals() -> io::Result<()> {
    Ok(())
}

/// Arm the panic and signal restores before entering raw mode. A screen-mode
/// switch changes the active setup, not the hooks.
fn arm_restore() -> io::Result<()> {
    let mut armed = Ok(());
    HOOKS.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if let Some(setup) = active() {
                restore_now(setup);
            } else {
                let _ = disable_raw_mode();
            }
            previous(info);
        }));
        armed = watch_signals();
    });
    armed
}

fn enter(setup: Setup) -> io::Result<()> {
    set_active(Some(setup));
    let mut stdout = io::stdout();
    stdout.write_all(setup.startup().as_bytes())?;
    stdout.flush()
}

/// The terminal the runtime draws on.
pub type Screen = Terminal<FrameBackend<io::BufWriter<io::Stdout>>>;

/// Crossterm output that writes nothing for a frame that changes nothing.
///
/// ratatui resets the colours after every diff and hides the cursor on every
/// draw, so a redraw of an unchanged screen still writes bytes. This backend
/// drops an empty diff and a repeated hide, and opens the synchronized update
/// of a frame only once something is actually written, so an idle client
/// stays silent however often its state is marked dirty.
pub struct FrameBackend<W: Write> {
    inner: CrosstermBackend<W>,
    batch: Batch,
    cursor_hidden: bool,
    restoring: bool,
    frame_size: Option<Size>,
    inline_origin: Option<Position>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Batch {
    Off,
    Armed,
    Open,
}

impl<W: Write> FrameBackend<W> {
    pub fn new(writer: W) -> Self {
        Self {
            inner: CrosstermBackend::new(writer),
            batch: Batch::Off,
            cursor_hidden: false,
            restoring: false,
            frame_size: None,
            inline_origin: None,
        }
    }

    /// Start a frame: the synchronized update opens before its first write.
    pub fn begin_frame(&mut self) {
        self.batch = Batch::Armed;
    }

    /// Close the frame's synchronized update if one was opened, flushing the
    /// buffered frame in one write.
    pub fn end_frame(&mut self) -> io::Result<()> {
        let open = self.batch == Batch::Open;
        self.batch = Batch::Off;
        if open {
            queue!(self.inner, EndSynchronizedUpdate)?;
            Backend::flush(&mut self.inner)?;
        }
        Ok(())
    }

    /// Draw cells that carry link marks: each run of cells with one URL is
    /// written inside an OSC 8 hyperlink, with the marks stripped.
    fn draw_links(&mut self, cells: Vec<(u16, u16, &Cell)>) -> io::Result<()> {
        let mut run: Vec<(u16, u16, Cell)> = Vec::new();
        let mut open: Option<String> = None;
        for (x, y, cell) in cells {
            let (text, url) = link::split(cell.symbol());
            if url != open {
                self.inner
                    .draw(run.iter().map(|(x, y, cell)| (*x, *y, cell)))?;
                run.clear();
                write!(self.inner, "\x1b]8;;{}\x1b\\", url.as_deref().unwrap_or(""))?;
                open = url;
            }
            let mut cell = cell.clone();
            cell.set_symbol(text);
            run.push((x, y, cell));
        }
        self.inner
            .draw(run.iter().map(|(x, y, cell)| (*x, *y, cell)))?;
        if open.is_some() {
            write!(self.inner, "\x1b]8;;\x1b\\")?;
        }
        Ok(())
    }

    fn open(&mut self) -> io::Result<()> {
        if self.batch == Batch::Armed {
            self.batch = Batch::Open;
            queue!(self.inner, BeginSynchronizedUpdate)?;
        }
        Ok(())
    }
}

fn crossterm_clear_type(clear_type: ClearType) -> CrosstermClearType {
    match clear_type {
        ClearType::All => CrosstermClearType::All,
        ClearType::AfterCursor => CrosstermClearType::FromCursorDown,
        ClearType::BeforeCursor => CrosstermClearType::FromCursorUp,
        ClearType::CurrentLine => CrosstermClearType::CurrentLine,
        ClearType::UntilNewLine => CrosstermClearType::UntilNewLine,
    }
}

impl<W: Write> Backend for FrameBackend<W> {
    type Error = io::Error;

    fn draw<'a, I>(&mut self, content: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        let cells: Vec<(u16, u16, &Cell)> = content.collect();
        if cells.is_empty() {
            return Ok(());
        }
        self.open()?;
        if !cells.iter().any(|(_, _, cell)| link::marked(cell.symbol())) {
            return self.inner.draw(cells.into_iter());
        }
        self.draw_links(cells)
    }

    fn append_lines(&mut self, n: u16) -> io::Result<()> {
        if n == 0 || self.inline_origin.is_some() {
            return Ok(());
        }
        self.open()?;
        for _ in 0..n {
            queue!(self.inner, Print("\n"))?;
        }
        self.flush()
    }

    fn hide_cursor(&mut self) -> io::Result<()> {
        if self.cursor_hidden {
            return Ok(());
        }
        self.open()?;
        if self.batch == Batch::Open {
            queue!(self.inner, Hide)?;
        } else {
            self.inner.hide_cursor()?;
        }
        self.cursor_hidden = true;
        Ok(())
    }

    fn show_cursor(&mut self) -> io::Result<()> {
        if !self.restoring {
            self.open()?;
            if self.batch == Batch::Open {
                queue!(self.inner, Show)?;
            } else {
                self.inner.show_cursor()?;
            }
        }
        self.cursor_hidden = false;
        Ok(())
    }

    fn get_cursor_position(&mut self) -> io::Result<Position> {
        if let Some(origin) = self.inline_origin {
            return Ok(origin);
        }
        self.open()?;
        // Crossterm writes CSI 6 n directly to stdout and flushes it; drain any
        // buffered output first so the query sees current terminal state.
        Backend::flush(&mut self.inner)?;
        self.inner.get_cursor_position()
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
        self.open()?;
        let position = position.into();
        if self.batch == Batch::Open {
            queue!(self.inner, MoveTo(position.x, position.y))
        } else {
            self.inner.set_cursor_position(position)
        }
    }

    fn clear(&mut self) -> io::Result<()> {
        self.clear_region(ClearType::All)
    }

    fn clear_region(&mut self, clear_type: ClearType) -> io::Result<()> {
        self.open()?;
        if self.batch == Batch::Open {
            return queue!(self.inner, Clear(crossterm_clear_type(clear_type)));
        }
        self.inner.clear_region(clear_type)
    }

    fn size(&self) -> io::Result<Size> {
        self.frame_size.map_or_else(|| self.inner.size(), Ok)
    }

    fn window_size(&mut self) -> io::Result<WindowSize> {
        self.inner.window_size()
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.batch != Batch::Off {
            return Ok(());
        }
        Backend::flush(&mut self.inner)
    }

    fn scroll_region_up(
        &mut self,
        region: std::ops::Range<u16>,
        line_count: u16,
    ) -> io::Result<()> {
        if line_count == 0 {
            return Ok(());
        }
        self.open()?;
        // Crossterm flushes its scroll command immediately; keep insertion
        // in the same buffered update as the frame that commits it.
        write!(
            self.inner,
            "\x1b[{};{}r\x1b[{}S\x1b[r",
            region.start + 1,
            region.end,
            line_count
        )?;
        self.flush()
    }

    fn scroll_region_down(
        &mut self,
        region: std::ops::Range<u16>,
        line_count: u16,
    ) -> io::Result<()> {
        if line_count == 0 {
            return Ok(());
        }
        self.open()?;
        write!(
            self.inner,
            "\x1b[{};{}r\x1b[{}T\x1b[r",
            region.start + 1,
            region.end,
            line_count
        )?;
        self.flush()
    }
}

/// Tracks an inline welcome banner already written into rows `0..viewport_top`
/// so it can keep animating in place until scrollback pushes it off screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CommittedBanner {
    inserted_before: u32,
    rows: u16,
    size: Size,
}

/// The live terminal plus the capability setup it owns.
pub struct TerminalSession {
    terminal: Screen,
    setup: Setup,
    mode: ScreenMode,
    restored: bool,
    /// Last inline top-of-screen welcome banner painted above the viewport.
    welcome_top: Option<(u16, u16, Vec<Line<'static>>)>,
    /// Number of top rows currently occupied by the painted welcome banner.
    welcome_rows: u16,
    /// Rows filled top-down from row 0 above the inline viewport before scrolling.
    top_filled: u16,
    /// Live anchor of a committed inline banner still visible above the viewport.
    committed_banner: Option<CommittedBanner>,
}

impl TerminalSession {
    /// Enter the default screen with the keyboard protocol enabled, after the
    /// probe. Used by tests and by a default configuration.
    pub fn start() -> io::Result<Self> {
        Self::start_with(true, false, ScreenMode::default())
    }

    /// Enter the screen `mode` names. `kitty_keyboard` comes from `[tui]`;
    /// the capability probe still has to succeed before the escape is sent,
    /// and it always runs before the input thread is spawned.
    ///
    /// Raw mode is on from the moment ratatui initialises, so every later
    /// failure restores the terminal before it returns.
    pub fn start_with(kitty_keyboard: bool, title: bool, mode: ScreenMode) -> io::Result<Self> {
        let (width, height) = ratatui::crossterm::terminal::size()?;
        let size = Size::new(width.max(1), height.max(1));
        record_viewport(None);
        record_inserted(0);
        arm_restore()?;
        enable_raw_mode()?;
        let terminal = Self::screen(mode, size).inspect_err(|_| {
            let _ = disable_raw_mode();
        })?;
        let setup = Setup::new(kitty_keyboard && probe_keyboard())
            .with_title(title)
            .with_fullscreen(mode == ScreenMode::Fullscreen);
        enter(setup).inspect_err(|_| restore_now(setup))?;
        let mut session = Self {
            terminal,
            setup,
            mode,
            restored: false,
            welcome_top: None,
            welcome_rows: 0,
            top_filled: 0,
            committed_banner: None,
        };
        if mode == ScreenMode::Inline {
            // Clear the visible screen (preserving scrollback) so the top-anchored
            // welcome banner starts cleanly at row 0 above the inline viewport.
            let mut stdout = io::stdout();
            stdout.write_all(b"\x1b[2J\x1b[H")?;
            stdout.flush()?;
            record_viewport(session.viewport_top());
        }
        Ok(session)
    }

    pub fn mode(&self) -> ScreenMode {
        self.mode
    }

    fn screen(mode: ScreenMode, size: Size) -> io::Result<Screen> {
        let mut backend = FrameBackend::new(io::BufWriter::with_capacity(64 * 1024, io::stdout()));
        backend.frame_size = Some(size);
        let viewport = match mode {
            ScreenMode::Fullscreen => Viewport::Fullscreen,
            ScreenMode::Inline => {
                let height = inline_height(size.height);
                // Ratatui can still insert history above this viewport, but
                // initialization needs neither a cursor reply nor a newline.
                backend.inline_origin = Some(Position::new(0, size.height - height));
                Viewport::Inline(height)
            }
        };
        let mut screen = Terminal::with_options(backend, TerminalOptions { viewport })?;
        screen.backend_mut().inline_origin = None;
        Ok(screen)
    }

    pub(crate) fn read_size(&self) -> io::Result<Size> {
        let size = self.terminal.backend().inner.size()?;
        Ok(Size::new(size.width.max(1), size.height.max(1)))
    }

    pub(crate) fn size_changed(&self, size: Size) -> bool {
        self.terminal.backend().frame_size != Some(size)
    }

    fn rebuild_screen(&mut self, size: Size) -> io::Result<()> {
        let mut next = Self::screen(self.mode, size)?;
        let old = self.terminal.backend_mut();
        old.restoring = true;
        next.backend_mut().cursor_hidden = old.cursor_hidden;
        self.terminal = next;
        Ok(())
    }

    /// Use one PTY size for layout, history insertion and paint.
    pub(crate) fn begin_frame(&mut self, size: Size) -> io::Result<()> {
        if !self.size_changed(size) {
            self.terminal.backend_mut().begin_frame();
            return Ok(());
        }
        self.welcome_top = None;
        self.committed_banner = None;
        let mut old = self.terminal.get_frame().area();
        let old_screen = self.terminal.backend().frame_size;
        let inserted = INSERTED.load(Ordering::Relaxed);
        if self.mode == ScreenMode::Inline && inserted > 0 {
            // Terminals can move screen rows into or out of scrollback before
            // delivering the resize. Locate the parked cursor before opening
            // the synchronized update so we erase the viewport, not history.
            let _guard = lock_io();
            let pos = self.terminal.backend_mut().get_cursor_position().ok();
            old.y = resolve_inline_origin(pos, old, old_screen, size, inserted);
        }
        self.rebuild_screen(size)?;
        self.terminal.backend_mut().begin_frame();
        if self.mode == ScreenMode::Fullscreen {
            return self.terminal.backend_mut().clear();
        }

        self.welcome_rows = 0;
        if inserted == 0 {
            self.top_filled = 0;
            // Zero committed history: erase visible rows in place so resize
            // never appends blank lines into terminal scrollback.
            self.erase_inline_rows(0..size.height)?;
            record_viewport(self.viewport_top());
            return Ok(());
        }
        self.top_filled = self.terminal.get_frame().area().y;

        // Clear rows individually: tmux can push an erase-to-end-of-screen
        // into native scrollback. Scroll only if there is not enough room.
        self.erase_inline_rows(old.y..size.height)?;
        let needed = inline_height(size.height).saturating_sub(size.height - old.y);
        self.reserve_inline_rows(size.height, needed)?;
        record_viewport(self.viewport_top());
        Ok(())
    }

    fn erase_inline_rows(&mut self, rows: std::ops::Range<u16>) -> io::Result<()> {
        let backend = self.terminal.backend_mut();
        for row in rows {
            backend.set_cursor_position((0, row))?;
            backend.clear_region(ClearType::CurrentLine)?;
        }
        Ok(())
    }

    fn reserve_inline_rows(&mut self, bottom: u16, rows: u16) -> io::Result<()> {
        if rows > 0 {
            let backend = self.terminal.backend_mut();
            backend.set_cursor_position((0, bottom - 1))?;
            backend.append_lines(rows)?;
        }
        Ok(())
    }

    pub fn terminal_mut(&mut self) -> &mut Screen {
        &mut self.terminal
    }

    pub fn end_frame(&mut self) -> io::Result<()> {
        let top = self.terminal.get_frame().area().y;
        let park_y = if INSERTED.load(Ordering::Relaxed) == 0 {
            0
        } else {
            top
        };
        let backend = self.terminal.backend_mut();
        let parked = if self.mode == ScreenMode::Inline && backend.batch == Batch::Open {
            backend.set_cursor_position((0, park_y))
        } else {
            Ok(())
        };
        backend.end_frame()?;
        parked
    }

    pub fn setup(&self) -> Setup {
        self.setup
    }

    /// Report clicks and wheel notches only while inline retained history is open.
    pub(crate) fn set_history_mouse(&mut self, enabled: bool) -> io::Result<()> {
        if self.setup.fullscreen || self.setup.history_mouse == enabled {
            return Ok(());
        }
        // Arm cleanup before enabling and keep it armed until disabling succeeds.
        if enabled {
            self.setup.history_mouse = true;
            set_active(Some(self.setup));
        }
        let mut stdout = io::stdout();
        let sequence = if enabled {
            HISTORY_MOUSE_ON
        } else {
            HISTORY_MOUSE_OFF
        };
        stdout.write_all(sequence.as_bytes())?;
        stdout.flush()?;
        if !enabled {
            self.setup.history_mouse = false;
            set_active(Some(self.setup));
        }
        Ok(())
    }

    /// Clear the screen and scrollback before a switch re-emits a page.
    /// Terminals without `CSI 3 J` support keep their scrollback.
    pub fn clear_scrollback(&mut self) -> io::Result<()> {
        let size = self.read_size()?;
        if self.mode == ScreenMode::Fullscreen {
            self.rebuild_screen(size)?;
            return self.terminal.backend_mut().clear();
        }
        let mut stdout = io::stdout();
        stdout.write_all(CLEAR_ALL.as_bytes())?;
        stdout.flush()?;
        self.rebuild_screen(size)?;
        self.welcome_top = None;
        self.welcome_rows = 0;
        self.top_filled = 0;
        self.committed_banner = None;
        record_inserted(0);
        record_viewport(self.viewport_top());
        Ok(())
    }

    /// Number of history rows committed above the inline viewport since last clear.
    pub fn inserted(&self) -> u32 {
        INSERTED.load(Ordering::Relaxed)
    }

    /// Paint `lines` at row 0 above the inline viewport, updating only when the
    /// content or terminal geometry changes.
    pub fn paint_top(&mut self, lines: &[Line<'static>], size: Size) -> io::Result<()> {
        if self.mode != ScreenMode::Inline {
            return Ok(());
        }
        let top = self.terminal.get_frame().area().y;
        let height = u16::try_from(lines.len()).unwrap_or(u16::MAX).min(top);
        if height == 0 {
            return self.clear_top();
        }
        let key = (size.width, size.height, lines.to_vec());
        if self.welcome_top.as_ref() == Some(&key) && self.welcome_rows == height {
            return Ok(());
        }
        if self.welcome_rows > height {
            self.erase_inline_rows(height..self.welcome_rows)?;
        }
        let buf = render_top_buffer(lines, size.width, height);
        let cells = top_draw_cells_at(&buf, 0);
        let backend = self.terminal.backend_mut();
        backend.draw(cells.into_iter())?;
        self.welcome_top = Some(key);
        self.welcome_rows = height;
        Ok(())
    }

    /// Erase any previously painted top-of-screen welcome banner rows.
    pub fn clear_top(&mut self) -> io::Result<()> {
        self.welcome_top = None;
        if self.mode != ScreenMode::Inline || self.welcome_rows == 0 {
            self.welcome_rows = 0;
            return Ok(());
        }
        let rows = self.welcome_rows;
        self.welcome_rows = 0;
        self.erase_inline_rows(0..rows)
    }

    /// Commit `banner` followed by `rest` above the inline viewport, anchoring
    /// `banner` so it stays at row 0 (top-down fill) and can keep animating in
    /// place until scrollback pushes it off screen.
    pub fn insert_with_banner(
        &mut self,
        banner: &[Line<'static>],
        rest: &[Line<'static>],
        size: Size,
    ) -> io::Result<()> {
        if banner.is_empty() {
            self.clear_top()?;
            return self.insert(rest);
        }
        let prev_welcome_rows = self.welcome_rows;
        self.welcome_top = None;
        self.welcome_rows = 0;
        let inserted_before = INSERTED.load(Ordering::Relaxed);
        let banner_rows = u16::try_from(banner.len()).unwrap_or(u16::MAX);
        self.insert(banner)?;
        self.insert(rest)?;
        if inserted_before == 0 && prev_welcome_rows > self.top_filled {
            self.erase_inline_rows(self.top_filled..prev_welcome_rows)?;
        }
        self.committed_banner = Some(CommittedBanner {
            inserted_before,
            rows: banner_rows,
            size,
        });
        Ok(())
    }

    /// Repaint the still-visible rows of a committed inline banner in place so
    /// the plasma orb keeps animating until it scrolls into native scrollback.
    /// Returns `true` while at least one row of the banner remains on screen.
    pub fn repaint_committed_banner(
        &mut self,
        banner: &[Line<'static>],
        size: Size,
    ) -> io::Result<bool> {
        let Some(anchor) = self.committed_banner else {
            return Ok(false);
        };
        if self.mode != ScreenMode::Inline
            || anchor.size != size
            || banner.len() != usize::from(anchor.rows)
        {
            self.committed_banner = None;
            return Ok(false);
        }
        let top = self.terminal.get_frame().area().y;
        let total_inserted = INSERTED.load(Ordering::Relaxed);
        let scrolled_off = total_inserted.saturating_sub(u32::from(top));
        let banner_end = anchor
            .inserted_before
            .saturating_add(u32::from(anchor.rows));
        if scrolled_off >= banner_end {
            self.committed_banner = None;
            return Ok(false);
        }
        let skip = usize::try_from(scrolled_off.saturating_sub(anchor.inserted_before))
            .unwrap_or(banner.len());
        if skip >= banner.len() {
            self.committed_banner = None;
            return Ok(false);
        }
        let y_start = u16::try_from(
            anchor
                .inserted_before
                .saturating_add(u32::try_from(skip).unwrap_or(u32::MAX))
                .saturating_sub(scrolled_off),
        )
        .unwrap_or(top);
        let visible = &banner[skip..];
        let height = u16::try_from(visible.len())
            .unwrap_or(u16::MAX)
            .min(top.saturating_sub(y_start));
        if height == 0 {
            self.committed_banner = None;
            return Ok(false);
        }
        let buf = render_top_buffer(visible, size.width, height);
        let cells = top_draw_cells_at(&buf, y_start);
        self.terminal.backend_mut().draw(cells.into_iter())?;
        Ok(true)
    }

    /// Write rows above the viewport, once, as committed history.
    /// Fills top-down from row 0 while empty space remains above the viewport
    /// so the welcome header stays anchored at the top of the terminal, then
    /// scrolls smoothly into native scrollback once the area is full.
    pub fn insert(&mut self, lines: &[Line<'static>]) -> io::Result<()> {
        if lines.is_empty() {
            return Ok(());
        }
        let area = self.terminal.get_frame().area();
        let top = area.y;
        let width = area.width;
        let mut remaining = lines;
        if self.mode == ScreenMode::Inline && self.top_filled < top {
            let direct = usize::from(top - self.top_filled).min(remaining.len());
            let direct_u16 = u16::try_from(direct).unwrap_or(u16::MAX);
            let buf = render_top_buffer(&remaining[..direct], width, direct_u16);
            let cells = top_draw_cells_at(&buf, self.top_filled);
            self.terminal.backend_mut().draw(cells.into_iter())?;
            self.top_filled = self.top_filled.saturating_add(direct_u16);
            INSERTED.fetch_add(u32::from(direct_u16), Ordering::Relaxed);
            remaining = &remaining[direct..];
        }
        if !remaining.is_empty() {
            let height = u16::try_from(remaining.len()).unwrap_or(u16::MAX);
            INSERTED.fetch_add(u32::from(height), Ordering::Relaxed);
            self.terminal.insert_before(height, |buffer| {
                for (index, line) in remaining.iter().enumerate() {
                    let Ok(offset) = u16::try_from(index) else {
                        break;
                    };
                    let y = buffer.area.y.saturating_add(offset);
                    if y >= buffer.area.bottom() {
                        break;
                    }
                    buffer.set_line(buffer.area.x, y, line, buffer.area.width);
                }
            })?;
        }
        record_viewport(self.viewport_top());
        Ok(())
    }

    /// Restore once. Drop also calls this. The inline viewport and the history
    /// rows above it that are still on screen are erased and the cursor left
    /// on the first of them.
    pub fn restore(&mut self) {
        if self.restored {
            return;
        }
        self.restored = true;
        // The restore sequence shows the cursor. Clear Ratatui's hidden flag
        // without I/O so its destructor won't retry and print to broken stderr.
        self.terminal.backend_mut().restoring = true;
        let _ = self.clear_top();
        if self.mode == ScreenMode::Inline && self.top_filled > 0 {
            let top = self.terminal.get_frame().area().y;
            if self.top_filled < top {
                // Rows were written top-down from row 0; tell `restore_now`
                // to erase from row 0 down so no top-anchored lines remain.
                INSERTED.store(u32::from(top), Ordering::Relaxed);
            }
        }
        let _ = self.terminal.show_cursor();
        let _ = self.terminal.backend_mut().end_frame();
        let _ = Backend::flush(&mut self.terminal.backend_mut().inner);
        restore_now(self.setup);
        set_active(None);
    }

    /// The top row of the inline viewport; `None` in fullscreen mode.
    pub fn viewport_top(&mut self) -> Option<u16> {
        (self.mode == ScreenMode::Inline).then(|| self.terminal.get_frame().area().y)
    }
}

fn render_top_buffer(lines: &[Line<'static>], width: u16, height: u16) -> ratatui::buffer::Buffer {
    let area = Rect::new(0, 0, width, height);
    let mut buf = ratatui::buffer::Buffer::empty(area);
    for (index, line) in lines.iter().take(usize::from(height)).enumerate() {
        let Ok(y) = u16::try_from(index) else {
            break;
        };
        buf.set_line(0, y, line, width);
    }
    buf
}

#[cfg(test)]
fn top_draw_cells(buf: &ratatui::buffer::Buffer) -> Vec<(u16, u16, &Cell)> {
    top_draw_cells_at(buf, 0)
}

fn top_draw_cells_at(buf: &ratatui::buffer::Buffer, y_offset: u16) -> Vec<(u16, u16, &Cell)> {
    let mut cells = Vec::with_capacity(usize::from(buf.area.width) * usize::from(buf.area.height));
    for y in 0..buf.area.height {
        let mut x = 0u16;
        while x < buf.area.width {
            let cell = &buf[(x, y)];
            if !matches!(cell.diff_option, ratatui::buffer::CellDiffOption::Skip) {
                cells.push((x, y_offset.saturating_add(y), cell));
            }
            let width = match cell.diff_option {
                ratatui::buffer::CellDiffOption::ForcedWidth(w) => w.get(),
                _ => u16::try_from(crate::layout::grapheme_width(cell.symbol())).unwrap_or(1),
            };
            x = x.saturating_add(width.max(1));
        }
    }
    cells
}

/// Choose the old inline viewport's top row on the resized terminal.
/// When a taller terminal has committed scrollback above the old screen, a
/// cursor reply still at or above `old_area.y` is stale from before reflow;
/// using it would erase history rows that just moved into view.
fn resolve_inline_origin(
    cursor: Option<Position>,
    old_area: Rect,
    old_screen: Option<Size>,
    new_size: Size,
    inserted: u32,
) -> u16 {
    let grew_with_scrollback = old_screen
        .is_some_and(|prev| new_size.height > prev.height && inserted > u32::from(old_area.y));
    cursor
        .filter(|pos| pos.y < new_size.height && !(grew_with_scrollback && pos.y <= old_area.y))
        .map_or_else(
            || new_size.height.saturating_sub(old_area.height),
            |pos| pos.y,
        )
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        self.restore();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        bounded_command_stdout, should_probe_keyboard, tmux_fallback, tmux_session_command,
    };
    use std::collections::HashMap;
    use std::time::{Duration, Instant};

    #[test]
    fn tmux_features_fill_in_truecolor_and_hyperlinks() {
        let both = || "bpaste,RGB,hyperlinks,title";
        assert_eq!(
            tmux_fallback("COLORTERM", both).as_deref(),
            Some("truecolor")
        );
        assert_eq!(
            tmux_fallback("PLASMA_HYPERLINKS", both).as_deref(),
            Some("on")
        );
        assert_eq!(tmux_fallback("TERM", both), None);
        let none = || "bpaste,RGBX,title";
        assert_eq!(tmux_fallback("COLORTERM", none), None);
        assert_eq!(tmux_fallback("PLASMA_HYPERLINKS", none), None);
        assert_eq!(tmux_fallback("COLORTERM", || ""), None);
    }

    #[test]
    fn tmux_session_tracks_the_client_and_clears_on_home() {
        for session_id in [Some("session-a"), Some("session-b"), None] {
            let command = tmux_session_command("%42", session_id);
            let args: Vec<_> = command.get_args().collect();
            assert_eq!(command.get_program(), "tmux");
            assert_eq!(
                &args[..5],
                &["set-option", "-p", "-t", "%42", "@plasma-session"]
            );
            let value = serde_json::json!({
                "pid": std::process::id(),
                "session_id": session_id,
            });
            assert_eq!(args[5], value.to_string().as_str());
        }
    }

    #[test]
    fn should_probe_keyboard_skips_unsupported_and_keeps_modern_terminals() {
        let check = |pairs: &[(&str, &str)]| {
            let map: HashMap<&str, &str> = pairs.iter().copied().collect();
            should_probe_keyboard(&|key| map.get(key).map(|value| (*value).to_string()))
        };

        assert!(!check(&[
            ("TERM_PROGRAM", "Apple_Terminal"),
            ("TERM", "xterm-256color")
        ]));
        assert!(!check(&[("TERM", "dumb")]));
        assert!(!check(&[("TERM", "linux")]));
        assert!(!check(&[("TERM", "vt100")]));
        assert!(!check(&[("TERM", "screen")]));
        assert!(!check(&[("TERM", "screen-256color")]));
        assert!(!check(&[
            ("TERM", "screen-256color"),
            ("TERM_PROGRAM", "tmux")
        ]));

        assert!(check(&[
            ("TERM", "screen-256color"),
            ("TERM_PROGRAM", "ghostty")
        ]));
        assert!(check(&[
            ("TERM", "screen-256color"),
            ("TERM_PROGRAM", "WezTerm")
        ]));
        assert!(check(&[
            ("TERM", "screen-256color"),
            ("TERM_PROGRAM", "iTerm.app")
        ]));
        assert!(check(&[
            ("TERM", "screen-256color"),
            ("TERM_PROGRAM", "kitty")
        ]));
        assert!(check(&[("TERM", "screen.xterm-kitty")]));

        assert!(check(&[
            ("TERM", "xterm-ghostty"),
            ("TERM_PROGRAM", "ghostty")
        ]));
        assert!(check(&[
            ("TERM", "xterm-256color"),
            ("TERM_PROGRAM", "WezTerm")
        ]));
        assert!(check(&[
            ("TERM", "xterm-256color"),
            ("TERM_PROGRAM", "iTerm.app")
        ]));
        assert!(check(&[("TERM", "xterm-kitty")]));
        assert!(check(&[("TERM", "alacritty")]));
        assert!(check(&[("TERM", "foot")]));
        assert!(check(&[
            ("TERM", "tmux-256color"),
            ("TERM_PROGRAM", "tmux")
        ]));
    }

    #[cfg(unix)]
    #[test]
    fn bounded_command_stdout_returns_empty_on_timeout_and_captures_fast_output() {
        let mut slow = std::process::Command::new("sleep");
        slow.arg("2");
        let start = Instant::now();
        assert_eq!(bounded_command_stdout(slow, Duration::from_millis(30)), "");
        assert!(start.elapsed() < Duration::from_millis(500));

        let mut fast = std::process::Command::new("echo");
        fast.arg("RGB,hyperlinks");
        assert_eq!(
            bounded_command_stdout(fast, Duration::from_millis(500)),
            "RGB,hyperlinks"
        );
    }

    #[test]
    fn resolve_inline_origin_rejects_stale_cursor_when_growing_with_scrollback() {
        use ratatui::layout::{Position, Rect, Size};
        let old_area = Rect::new(0, 20, 60, 10);
        let old_screen = Some(Size::new(60, 30));
        let new_size = Size::new(110, 55);

        // Stale cursor reply from before tmux/terminal pulled scrollback down.
        assert_eq!(
            super::resolve_inline_origin(
                Some(Position::new(0, 20)),
                old_area,
                old_screen,
                new_size,
                70
            ),
            45
        );
        // Valid post-reflow cursor reply is accepted.
        assert_eq!(
            super::resolve_inline_origin(
                Some(Position::new(0, 45)),
                old_area,
                old_screen,
                new_size,
                70
            ),
            45
        );
        // Without scrollback above the viewport, a grow keeps the viewport at old_area.y.
        assert_eq!(
            super::resolve_inline_origin(
                Some(Position::new(0, 20)),
                old_area,
                old_screen,
                new_size,
                0
            ),
            20
        );
        // Shrinking still trusts an in-bounds cursor reply.
        assert_eq!(
            super::resolve_inline_origin(
                Some(Position::new(0, 2)),
                old_area,
                old_screen,
                Size::new(48, 12),
                70
            ),
            2
        );
    }

    #[test]
    fn paint_top_cells_skip_wide_grapheme_trailing_placeholders()
    -> Result<(), Box<dyn std::error::Error>> {
        use ratatui::backend::{Backend, CrosstermBackend};
        use ratatui::text::Line;

        let lines = vec![Line::from("feat/日本語ブランチ 🚀")];
        let buf = super::render_top_buffer(&lines, 30, 1);
        let cells = super::top_draw_cells(&buf);

        // Trailing placeholder columns of 2-column CJK/emoji graphemes (6, 8, 10, 12,
        // 14, 16, 18, 21) must not be passed to backend.draw, or CrosstermBackend
        // overwrites column x+1 with ' '.
        let emitted_x: Vec<u16> = cells.iter().map(|(x, _, _)| *x).collect();
        for skipped_col in [6, 8, 10, 12, 14, 16, 18, 21] {
            assert!(
                !emitted_x.contains(&skipped_col),
                "trailing placeholder column {skipped_col} should be skipped: {emitted_x:?}"
            );
        }
        let non_space: Vec<(u16, &str)> = cells
            .iter()
            .filter(|(_, _, cell)| cell.symbol() != " ")
            .map(|(x, _, cell)| (*x, cell.symbol()))
            .collect();
        assert_eq!(
            non_space,
            vec![
                (0, "f"),
                (1, "e"),
                (2, "a"),
                (3, "t"),
                (4, "/"),
                (5, "日"),
                (7, "本"),
                (9, "語"),
                (11, "ブ"),
                (13, "ラ"),
                (15, "ン"),
                (17, "チ"),
                (20, "🚀"),
            ]
        );

        let mut out = Vec::<u8>::new();
        {
            let mut backend = CrosstermBackend::new(&mut out);
            backend.draw(cells.into_iter())?;
        }
        let raw = String::from_utf8(out)?;
        // Strip CSI cursor-positioning/SGR escapes to verify emitted characters in order.
        let mut plain = String::new();
        let mut chars = raw.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '\x1b' && chars.peek() == Some(&'[') {
                chars.next();
                for esc in chars.by_ref() {
                    if ('@'..='~').contains(&esc) {
                        break;
                    }
                }
            } else {
                plain.push(ch);
            }
        }
        assert!(
            plain.starts_with("feat/日本語ブランチ 🚀"),
            "expected intact wide CJK/emoji text in CrosstermBackend stream, got {plain:?} (raw={raw:?})"
        );
        assert!(
            !plain.contains("日 本"),
            "unexpected space injected between wide graphemes: {plain:?}"
        );
        Ok(())
    }
}
