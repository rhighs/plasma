//! Terminal lifecycle: capabilities, the OSC 52
//! clipboard and the refusal paths that must work without a terminal.

use plasma_tui::keys::{Action, KeyMap, KeyState};
use plasma_tui::terminal::{self, ClipboardWrite, FrameBackend};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::widgets::Paragraph;
use ratatui::{Terminal, TerminalOptions, Viewport};
use std::process::{Command, Stdio};

type Test = Result<(), Box<dyn std::error::Error>>;

#[test]
fn the_clipboard_sequence_is_osc52_and_only_claims_what_it_knows() {
    assert_eq!(
        terminal::clipboard_sequence("hello"),
        "\x1b]52;c;aGVsbG8=\x07"
    );
    assert!(terminal::clipboard_sequence("two\nlines").contains("dHdvCmxpbmVz"));
    assert_eq!(
        terminal::clipboard_notice(ClipboardWrite::Confirmed),
        "copied"
    );
    assert_eq!(
        terminal::clipboard_notice(ClipboardWrite::Unconfirmed),
        "copy sent"
    );
}

#[test]
fn a_dumb_terminal_is_refused_with_a_plain_message() -> Test {
    let refusal = terminal::require_capable(&|key| (key == "TERM").then(|| "dumb".to_owned()));
    let error = refusal.err().ok_or("accepted TERM=dumb")?;
    assert!(error.contains("TERM=dumb"), "{error}");
    assert!(!error.contains('\u{1b}'), "{error:?}");
    Ok(())
}

#[test]
fn keybindings_from_config_replace_the_defaults() -> Result<(), String> {
    let cfg = plasma_tui_core::CliConfig::parse(
        "[tui.keybinds]\n\"session.list\" = \"ctrl+y\"\n\"session.toggle.thinking\" = \"<leader>shift+t\"",
    )?;
    let map = KeyMap::from_config(&cfg).map_err(|error| error.to_string())?;
    let mut keys = KeyState::default();
    let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
    assert_eq!(keys.handle(ctrl('y'), &map), Some(Action::OpenSessions));
    assert_eq!(
        keys.handle(ctrl('s'), &map),
        None,
        "the old binding is gone"
    );
    assert_eq!(keys.handle(ctrl('x'), &map), None);
    let shift_t = KeyEvent::new(KeyCode::Char('T'), KeyModifiers::NONE);
    assert_eq!(keys.handle(shift_t, &map), Some(Action::ToggleReasoning));
    Ok(())
}

#[test]
fn attach_terminal_child() {
    use std::io::IsTerminal;
    let Ok(report) = std::env::var("PLASMA_ATTACH_REPORT") else {
        return;
    };
    let outcome = match terminal::attach_terminal() {
        Ok(()) => "ok".to_string(),
        Err(err) => format!("err:{err}"),
    };
    let _ = std::fs::write(
        report,
        format!("{outcome}\nstdin_tty={}", std::io::stdin().is_terminal()),
    );
}

fn attach_in_child(
    name: &str,
    stdin: Stdio,
    stdout: Stdio,
) -> Result<String, Box<dyn std::error::Error>> {
    let report = std::env::temp_dir().join(format!(
        "plasma-tui-attach-{}-{name}.txt",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&report);
    let status = Command::new(std::env::current_exe()?)
        .args(["--exact", "attach_terminal_child", "--test-threads=1"])
        .env("PLASMA_ATTACH_REPORT", &report)
        .stdin(stdin)
        .stdout(stdout)
        .stderr(Stdio::null())
        .status()?;
    assert!(status.success(), "{status}");
    let text = std::fs::read_to_string(&report)?;
    let _ = std::fs::remove_file(&report);
    Ok(text)
}

#[test]
fn attach_terminal_refuses_when_no_stream_is_a_terminal() -> Test {
    let report = attach_in_child("none", Stdio::null(), Stdio::null())?;
    assert!(report.contains("needs an interactive terminal"), "{report}");
    Ok(())
}

#[cfg(unix)]
#[test]
fn attach_terminal_moves_the_stdout_terminal_onto_a_piped_stdin() -> Test {
    use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
    let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY)?;
    grantpt(&master)?;
    unlockpt(&master)?;
    let name = ptsname(&master, Vec::new())?;
    let slave = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(name.to_str()?)?;
    let report = attach_in_child("stdout", Stdio::piped(), Stdio::from(slave))?;
    assert_eq!(report, "ok\nstdin_tty=true");
    Ok(())
}

#[cfg(unix)]
#[test]
#[allow(clippy::panic)]
fn terminal_teardown_child() -> Test {
    use plasma_tui::logging::{self, Logger};
    use plasma_tui_core::ScreenMode;
    use std::fs::File;
    use std::io::{Read as _, Write as _};

    let Ok(mode) = std::env::var("PLASMA_TEST_TEARDOWN") else {
        return Ok(());
    };
    let mut control = File::from(rustix::io::dup(rustix::stdio::stderr())?);
    let mut session = terminal::TerminalSession::start_with(false, true, ScreenMode::Fullscreen)?;
    session.terminal_mut().hide_cursor()?;
    assert!(ratatui::crossterm::terminal::is_raw_mode_enabled()?);
    control.write_all(&[1])?;
    control.read_exact(&mut [0])?;
    if mode != "healthy" {
        assert!(std::io::stdout().write_all(b"hung up\n").is_err());
        rustix::stdio::dup2_stderr(rustix::stdio::stdout())?;
        assert!(writeln!(std::io::stderr(), "unwritable").is_err());
    }
    logging::install_panic_hook(Logger::disabled());
    if mode == "panic" {
        panic!("isolated panic after PTY hangup");
    }
    drop(session);
    if mode == "healthy" {
        assert!(!ratatui::crossterm::terminal::is_raw_mode_enabled()?);
    }
    // The test harness would write to stdout after returning from this test.
    std::process::exit(0);
}

#[cfg(unix)]
#[test]
fn terminal_teardown_survives_hangup_and_restores_a_healthy_pty() -> Test {
    use rustix::fs::{OFlags, fcntl_setfl};
    use rustix::io::{FdFlags, fcntl_setfd};
    use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
    use rustix::termios::{Winsize, tcsetwinsize};
    use std::fs::{File, OpenOptions};
    use std::io::{ErrorKind, Read as _, Write as _};
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    for (mode, expected_exit) in [("healthy", 0), ("hangup", 0), ("panic", 101)] {
        let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY)?;
        fcntl_setfd(&master, FdFlags::CLOEXEC)?;
        grantpt(&master)?;
        unlockpt(&master)?;
        let name = ptsname(&master, Vec::new())?;
        let slave = OpenOptions::new()
            .read(true)
            .write(true)
            .open(name.to_str()?)?;
        tcsetwinsize(
            &slave,
            Winsize {
                ws_row: 24,
                ws_col: 80,
                ws_xpixel: 0,
                ws_ypixel: 0,
            },
        )?;

        let (mut control, child_control) = UnixStream::pair()?;
        control.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut child = Command::new(std::env::current_exe()?)
            .args(["--exact", "terminal_teardown_child", "--nocapture"])
            .env("PLASMA_TEST_TEARDOWN", mode)
            .stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(OwnedFd::from(child_control)))
            .spawn()?;
        let mut ready = [0];
        let ready_result = control.read_exact(&mut ready);
        let mut master = Some(master);
        if mode != "healthy" {
            drop(master.take());
        }
        let go_result = control.write_all(&[1]);
        drop(control);
        let status = child.wait()?;
        ready_result?;
        go_result?;
        assert_eq!(ready, [1]);
        assert_eq!(status.code(), Some(expected_exit), "{mode}: {status}");

        if let Some(master) = master {
            fcntl_setfl(&master, OFlags::NONBLOCK)?;
            let mut bytes = Vec::new();
            let Err(err) = File::from(master).read_to_end(&mut bytes) else {
                return Err("the hung-up PTY read to its end".into());
            };
            assert_eq!(err.kind(), ErrorKind::WouldBlock);
            let output = String::from_utf8_lossy(&bytes);
            let setup = terminal::Setup::new(false)
                .with_title(true)
                .with_fullscreen(true);
            assert!(output.contains(&setup.startup()), "{output:?}");
            assert!(output.contains(&setup.restore()), "{output:?}");
        }
    }
    Ok(())
}

#[derive(Clone, Default)]
struct Sink(
    std::rc::Rc<std::cell::RefCell<Vec<u8>>>,
    std::rc::Rc<std::cell::Cell<usize>>,
    std::rc::Rc<std::cell::Cell<usize>>,
);

impl Sink {
    fn writes(&self) -> usize {
        self.1.get()
    }

    fn flushes(&self) -> usize {
        self.2.get()
    }
}

impl std::io::Write for Sink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.1.set(self.1.get() + 1);
        self.0.borrow_mut().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.2.set(self.2.get() + 1);
        Ok(())
    }
}

fn frame_terminal(
    width: u16,
    height: u16,
) -> std::io::Result<(Sink, Terminal<FrameBackend<Sink>>)> {
    let sink = Sink::default();
    let term = Terminal::with_options(
        FrameBackend::new(sink.clone()),
        TerminalOptions {
            viewport: Viewport::Fixed(Rect::new(0, 0, width, height)),
        },
    )?;
    Ok((sink, term))
}

#[test]
fn a_redraw_of_an_unchanged_screen_writes_nothing() -> std::io::Result<()> {
    let (sink, mut screen) = frame_terminal(20, 2)?;
    let mut frames = Vec::new();
    for text in ["hello", "hello", "quiet"] {
        let before = sink.0.borrow().len();
        screen.backend_mut().begin_frame();
        screen.draw(|frame| frame.render_widget(Paragraph::new(text), frame.area()))?;
        screen.backend_mut().end_frame()?;
        frames.push(String::from_utf8_lossy(&sink.0.borrow()[before..]).into_owned());
    }
    assert!(frames[0].starts_with("\x1b[?2026h") && frames[0].ends_with("\x1b[?2026l"));
    assert!(frames[0].contains(terminal::CURSOR_OFF));
    assert_eq!(frames[1], "", "an unchanged frame writes nothing");
    assert!(frames[2].contains("quiet"));
    assert!(
        !frames[2].contains(terminal::CURSOR_OFF),
        "a hidden cursor is not hidden again"
    );
    Ok(())
}

#[test]
fn marked_cells_are_written_inside_an_osc_8_hyperlink() -> Test {
    use plasma_tui::link;
    use ratatui::text::{Line, Span};
    let (sink, mut screen) = frame_terminal(30, 1)?;
    let line = Line::from(vec![
        Span::raw("see "),
        Span::raw(link::mark("docs", "https://example.com/a")),
        Span::raw(" now"),
    ]);
    screen.backend_mut().begin_frame();
    screen.draw(|frame| frame.render_widget(Paragraph::new(line.clone()), frame.area()))?;
    screen.backend_mut().end_frame()?;
    let out = String::from_utf8_lossy(&sink.0.borrow()).into_owned();
    let start = out
        .find("\x1b]8;;https://example.com/a\x1b\\")
        .ok_or("no hyperlink opened")?;
    let end = out[start..]
        .find("\x1b]8;;\x1b\\")
        .ok_or("hyperlink never closed")?
        + start;
    assert!(out[start..end].contains("docs"), "{out:?}");
    assert!(!link::marked(&out), "no mark reaches the terminal: {out:?}");
    Ok(())
}

#[test]
fn synchronized_frame_flushes_once_and_unchanged_frame_writes_nothing() -> std::io::Result<()> {
    let (sink, mut screen) = frame_terminal(30, 4)?;
    screen.backend_mut().begin_frame();
    screen.draw(|frame| {
        frame.render_widget(
            Paragraph::new("row one\nrow two\nrow three\nrow four"),
            frame.area(),
        );
    })?;
    screen.backend_mut().end_frame()?;

    assert_eq!(sink.flushes(), 1, "first multi-row frame flushes once");
    assert!(sink.writes() > 0);
    let first = String::from_utf8_lossy(&sink.0.borrow()).into_owned();
    assert!(
        first.starts_with("\x1b[?2026h") && first.ends_with("\x1b[?2026l"),
        "frame must be wrapped in synchronized update: {first:?}"
    );

    let writes_before = sink.writes();
    let bytes_before = sink.0.borrow().len();
    screen.backend_mut().begin_frame();
    screen.draw(|frame| {
        frame.render_widget(
            Paragraph::new("row one\nrow two\nrow three\nrow four"),
            frame.area(),
        );
    })?;
    screen.backend_mut().end_frame()?;

    assert_eq!(
        sink.writes(),
        writes_before,
        "unchanged frame writes 0 times"
    );
    assert_eq!(sink.flushes(), 1, "unchanged frame flushes 0 times");
    assert_eq!(sink.0.borrow().len(), bytes_before);

    // Buffered writer matching Screen emits the entire frame in one write + flush.
    let buf_sink = Sink::default();
    let mut buffered = Terminal::with_options(
        FrameBackend::new(std::io::BufWriter::with_capacity(
            64 * 1024,
            buf_sink.clone(),
        )),
        TerminalOptions {
            viewport: Viewport::Fixed(Rect::new(0, 0, 30, 4)),
        },
    )?;
    buffered.backend_mut().begin_frame();
    buffered.draw(|frame| {
        frame.render_widget(
            Paragraph::new("row one\nrow two\nrow three\nrow four"),
            frame.area(),
        );
        frame.set_cursor_position((3, 2));
    })?;
    buffered.backend_mut().end_frame()?;
    assert_eq!(
        buf_sink.writes(),
        1,
        "buffered frame writes atomically once"
    );
    assert_eq!(buf_sink.flushes(), 1, "buffered frame flushes once");
    let out = String::from_utf8_lossy(&buf_sink.0.borrow()).into_owned();
    assert!(out.starts_with("\x1b[?2026h") && out.ends_with("\x1b[?2026l"));
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn foreground_tui_child() -> Test {
    use plasma_protocol::client::{Backend, BoxFuture, PromptRequest, SessionCreateRequest};
    use plasma_protocol::{Client, Error, Event, EventClient, InboxUser, SessionInfo};
    use plasma_tui::wiring::LaunchArgs;
    use serde_json::Value;
    use std::path::PathBuf;

    let Some(record) = std::env::var_os("PLASMA_TEST_PROMPT_RECORD") else {
        return Ok(());
    };
    struct LocalBackend(PathBuf);
    impl Backend for LocalBackend {
        fn create_session<'a>(
            &'a self,
            _: &'a SessionCreateRequest,
        ) -> BoxFuture<'a, plasma_protocol::Result<SessionInfo>> {
            Box::pin(async move {
                std::fs::write(&self.0, "session.create")
                    .map_err(|error| Error::Retryable(error.to_string()))?;
                Err(Error::NotFound("session.create".into()))
            })
        }

        fn prompt<'a>(
            &'a self,
            _: &'a str,
            _: &'a PromptRequest,
        ) -> BoxFuture<'a, plasma_protocol::Result<InboxUser>> {
            Box::pin(async move {
                std::fs::write(&self.0, "session.prompt")
                    .map_err(|error| Error::Retryable(error.to_string()))?;
                Err(Error::NotFound("session.prompt".into()))
            })
        }
    }
    let client = Client::new(LocalBackend(record.into()));
    let events = EventClient::new(|_| async {
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        let connected = Event {
            id: "connected".into(),
            event_type: "server.connected".into(),
            created: 0.0,
            data: Value::Null,
            durable: None,
            metadata: None,
            location: None,
        };
        tx.send((connected, None))
            .await
            .map_err(|error| Error::Retryable(error.to_string()))?;
        tokio::spawn(async move { tx.closed().await });
        Ok(rx)
    });
    plasma_tui::run(
        client,
        events,
        LaunchArgs {
            session_id: Some("ses_draft".into()),
            screen: Some("inline".into()),
            ..LaunchArgs::default()
        },
    )
    .await?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn killed_client_restores_a_checkpoint_without_sending_or_clearing_scrollback() -> Test {
    use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
    use rustix::termios::{Winsize, tcsetwinsize};
    use std::fs::{self, File, OpenOptions};
    use std::io::{Read, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::process::Child;
    use std::time::{Duration, Instant};

    struct Client(Child, File);
    impl Drop for Client {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    fn until(phase: &str, mut condition: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(8);
        while !condition() {
            assert!(Instant::now() < deadline, "timed out waiting for {phase}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn drain(master: &mut File, output: &mut Vec<u8>) {
        let mut buf = [0; 8192];
        while let Ok(count @ 1..) = master.read(&mut buf) {
            let offset = output.len().saturating_sub(3);
            output.extend_from_slice(&buf[..count]);
            if output[offset..].windows(4).any(|bytes| bytes == b"\x1b[6n")
                && master.write_all(b"\x1b[30;1R").is_err()
            {
                break;
            }
        }
    }
    let temporary = tempfile::tempdir()?;
    let state = temporary.path();
    let prompt_record = state.join("prompt-record");
    let launch = || -> Result<Client, Box<dyn std::error::Error>> {
        let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY)?;
        grantpt(&master)?;
        unlockpt(&master)?;
        let name = ptsname(&master, Vec::new())?;
        let slave = OpenOptions::new()
            .read(true)
            .write(true)
            .open(name.to_str()?)?;
        tcsetwinsize(
            &slave,
            Winsize {
                ws_row: 30,
                ws_col: 100,
                ws_xpixel: 0,
                ws_ypixel: 0,
            },
        )?;
        rustix::fs::fcntl_setfl(&master, rustix::fs::OFlags::NONBLOCK)?;
        let child = Command::new(std::env::current_exe()?)
            .args(["--exact", "foreground_tui_child", "--nocapture"])
            .env("PLASMA_TEST_PROMPT_RECORD", &prompt_record)
            .env("TERM", "xterm-256color")
            .env("HOME", state)
            .env("XDG_STATE_HOME", state)
            .env("XDG_CONFIG_HOME", state)
            .env("XDG_DATA_HOME", state)
            .env_remove("TMUX_PANE")
            .env_remove("PLASMA_CLI_CONFIG_CONTENT")
            .stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave))
            .spawn()?;
        Ok(Client(child, File::from(master)))
    };
    let mut first = launch()?;
    let dir = state.join("plasma/drafts");
    let record = dir.join("ses_draft.json");
    let mut output = Vec::new();
    until("first draw", || {
        drain(&mut first.1, &mut output);
        assert!(
            matches!(first.0.try_wait(), Ok(None)),
            "{}",
            String::from_utf8_lossy(&output)
        );
        dir.join("owner.lock").exists() && output.windows(8).any(|bytes| bytes == b"\x1b[?2004h")
    });
    let text = "unsent-draft-pty-marker";
    first
        .1
        .write_all(format!("{text} \x1b[200~{}\x1b[201~", "folded\n".repeat(20)).as_bytes())?;
    until("checkpoint", || {
        drain(&mut first.1, &mut output);
        fs::read_to_string(&record)
            .is_ok_and(|data| data.contains(text) && data.contains("folded\\nfolded"))
    });
    assert_eq!(fs::metadata(&dir)?.permissions().mode() & 0o777, 0o700);
    assert_eq!(fs::metadata(&record)?.permissions().mode() & 0o777, 0o600);
    first.0.kill()?;
    first.0.wait()?;
    let mut second = launch()?;
    let mut restored = Vec::new();
    until("restored draw", || {
        drain(&mut second.1, &mut restored);
        assert!(
            matches!(second.0.try_wait(), Ok(None)),
            "{}",
            String::from_utf8_lossy(&restored)
        );
        String::from_utf8_lossy(&restored).contains(text)
    });
    assert!(!String::from_utf8_lossy(&restored).contains(terminal::CLEAR_SCROLLBACK));
    drop(second);
    assert!(!prompt_record.exists(), "restoring the draft sent a prompt");
    Ok(())
}
