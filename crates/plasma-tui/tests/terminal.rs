//! Terminal lifecycle and the version handshake: capabilities, the OSC 52
//! clipboard and the refusal paths that must work without a terminal.

use plasma_tui::keys::{Action, KeyMap, KeyState};
use plasma_tui::terminal::{self, ClipboardWrite, FrameBackend};
use plasma_tui::wiring::{CLIENT_VERSION, HANDSHAKE_VERSION, version_line};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::widgets::Paragraph;
use ratatui::{Terminal, TerminalOptions, Viewport};
use std::process::{Command, Stdio};

type Test = Result<(), Box<dyn std::error::Error>>;

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_plasma-tui")
}

#[test]
fn the_clipboard_sequence_is_osc52_and_only_claims_what_it_knows() {
    assert_eq!(
        terminal::clipboard_sequence("hello"),
        "\x1b]52;c;aGVsbG8=\x07"
    );
    assert!(terminal::clipboard_sequence("two\nlines").contains("dHdvCmxpbmVz"));
    assert_eq!(
        terminal::clipboard_notice(ClipboardWrite::Confirmed, "hello"),
        "copied · 5 chars"
    );
    let notice = terminal::clipboard_notice(ClipboardWrite::Unconfirmed, "two\nlines");
    assert!(notice.starts_with("copied · 2 lines via OSC 52"));
}

#[test]
fn the_version_line_is_probed_without_a_terminal() -> Test {
    let output = Command::new(binary())
        .arg("--version")
        .stdin(Stdio::null())
        .output()?;
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        version_line()
    );
    assert_eq!(version_line(), format!("plasma-tui {CLIENT_VERSION}"));
    Ok(())
}

#[test]
fn a_dumb_terminal_exits_non_zero_with_a_plain_message() -> Test {
    let output = Command::new(binary())
        .env("TERM", "dumb")
        .env_remove("COLORTERM")
        .env_remove("PLASMA_CLI_CONFIG_CONTENT")
        .stdin(Stdio::null())
        .output()?;
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("TERM=dumb"), "{stderr}");
    assert!(!stderr.contains('\u{1b}'), "{stderr:?}");
    Ok(())
}

#[test]
fn a_mismatched_handshake_exits_non_zero_and_names_both_versions() -> Test {
    use std::io::Write;
    let dir = std::env::temp_dir().join(format!("plasma-tui-handshake-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let mut child = Command::new(binary())
        .env("TERM", "xterm-256color")
        .env("HOME", &dir)
        .env("XDG_CONFIG_HOME", &dir)
        .env("XDG_DATA_HOME", &dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let handshake = format!(
        r#"{{"version":{HANDSHAKE_VERSION},"clientVersion":"9.9.9","endpoint":{{"url":"http://127.0.0.1:4096"}},"args":{{}}}}"#
    );
    if let Some(stdin) = child.stdin.as_mut() {
        stdin.write_all(handshake.as_bytes())?;
        stdin.write_all(b"\n")?;
    }
    let output = child.wait_with_output()?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(
        stderr.contains("9.9.9") && stderr.contains(CLIENT_VERSION),
        "{stderr}"
    );
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

#[test]
fn the_cli_sends_this_handshake_version() -> Test {
    let src = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../plasma-cli/src/main.rs"),
    )?;
    assert!(src.contains(&format!("\"version\": {HANDSHAKE_VERSION},")));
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
struct Sink(std::rc::Rc<std::cell::RefCell<Vec<u8>>>);

impl std::io::Write for Sink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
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
