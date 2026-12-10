use plasma_tui::keys::{Action, KeyMap, KeyState};
use plasma_tui::terminal::{self, FrameBackend};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::widgets::Paragraph;
use ratatui::{Terminal, TerminalOptions, Viewport};
use std::process::{Command, Stdio};

type Test = Result<(), Box<dyn std::error::Error>>;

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
    assert_eq!(sink.writes(), 1, "first multi-row frame writes once");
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

#[test]
fn appended_lines_do_not_split_a_frame_on_line_buffered_stdout() -> std::io::Result<()> {
    use ratatui::backend::Backend;

    let sink = Sink::default();
    let stdout = std::io::LineWriter::new(sink.clone());
    let mut backend = FrameBackend::new(std::io::BufWriter::with_capacity(64 * 1024, stdout));
    backend.begin_frame();
    backend.append_lines(2)?;
    backend.hide_cursor()?;
    backend.end_frame()?;
    assert_eq!((sink.writes(), sink.flushes()), (1, 1));
    assert!(
        sink.0
            .borrow()
            .windows(4)
            .any(|bytes| bytes == b"\x1bD\x1bD")
    );
    Ok(())
}

#[test]
fn frame_larger_than_stdout_buffer_reaches_the_writer_only_at_end() -> std::io::Result<()> {
    use ratatui::style::Modifier;

    let sink = Sink::default();
    let mut screen = Terminal::with_options(
        FrameBackend::new(std::io::BufWriter::with_capacity(64 * 1024, sink.clone())),
        TerminalOptions {
            viewport: Viewport::Fixed(Rect::new(0, 0, 240, 80)),
        },
    )?;
    screen.backend_mut().begin_frame();
    screen.draw(|frame| {
        for (i, cell) in frame.buffer_mut().content.iter_mut().enumerate() {
            cell.set_symbol("x");
            if i % 2 == 0 {
                cell.modifier = Modifier::BOLD;
            }
        }
    })?;
    let before_end = (sink.writes(), sink.flushes());
    screen.backend_mut().end_frame()?;
    let bytes = sink.0.borrow();
    assert!(bytes.len() > 64 * 1024);
    assert!(bytes.starts_with(b"\x1b[?2026h") && bytes.ends_with(b"\x1b[?2026l"));
    assert_eq!(
        (before_end, (sink.writes(), sink.flushes())),
        ((0, 0), (1, 1))
    );
    Ok(())
}

#[test]
fn link_split_rejects_non_http_urls_and_accepts_https() {
    use plasma_tui::link;

    let valid = link::mark("d", "https://example.com/guide");
    assert_eq!(
        link::split(&valid),
        ("d", Some("https://example.com/guide".to_string()))
    );

    for bad in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "data:text/html,hi",
        &format!("https://example.com/{}", "a".repeat(3000)),
    ] {
        let marked = link::mark("x", bad);
        assert_eq!(
            link::split(&marked),
            ("x", None),
            "non-clickable url must be rejected: {bad:?}"
        );
    }
}

#[test]
fn clipboard_sequence_encodes_osc52_with_standard_base64() {
    assert_eq!(
        terminal::clipboard_sequence("hello"),
        "\x1b]52;c;aGVsbG8=\x07"
    );
    assert_eq!(terminal::clipboard_sequence("a"), "\x1b]52;c;YQ==\x07");
    assert_eq!(terminal::clipboard_sequence("ab"), "\x1b]52;c;YWI=\x07");
    assert_eq!(
        terminal::clipboard_sequence("two\nlines"),
        "\x1b]52;c;dHdvCmxpbmVz\x07"
    );
}
