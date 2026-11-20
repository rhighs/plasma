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
        terminal::clipboard_notice(ClipboardWrite::Confirmed),
        "copied"
    );
    assert_eq!(
        terminal::clipboard_notice(ClipboardWrite::Unconfirmed),
        "copy sent"
    );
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

#[cfg(unix)]
#[test]
fn killed_client_restores_a_checkpoint_without_sending_or_clearing_scrollback() -> Test {
    use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
    use rustix::termios::{Winsize, tcsetwinsize};
    use std::fs::{self, File, OpenOptions};
    use std::io::{Read, Write};
    use std::net::TcpListener;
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
    let state = std::env::temp_dir().join(format!("plasma-tui-draft-{}", std::process::id()));
    fs::create_dir(&state)?;
    // Give the real HTTP client an isolated endpoint and record its requests.
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let endpoint = listener.local_addr()?;
    let (requests, received) = std::sync::mpsc::channel::<String>();
    let server = std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
            let mut line = String::new();
            if std::io::BufRead::read_line(&mut std::io::BufReader::new(&stream), &mut line)
                .is_err()
                || requests.send(line).is_err()
            {
                break;
            }
            let _ = stream.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    });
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
        let child = Command::new(binary())
            .env("TERM", "xterm-256color")
            .env("HOME", &state)
            .env("XDG_STATE_HOME", &state)
            .env("XDG_CONFIG_HOME", &state)
            .env("XDG_DATA_HOME", &state)
            .env_remove("TMUX_PANE")
            .env_remove("PLASMA_CLI_CONFIG_CONTENT")
            .stdin(Stdio::piped())
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave))
            .spawn()?;
        let mut client = Client(child, File::from(master));
        writeln!(
            client.0.stdin.take().ok_or("missing handshake pipe")?,
            r#"{{"version":{HANDSHAKE_VERSION},"endpoint":{{"url":"http://{endpoint}"}},"args":{{"sessionID":"ses_draft","screen":"inline"}}}}"#
        )?;
        Ok(client)
    };
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(state.clone());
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
    let seen: Vec<_> = received.try_iter().collect();
    assert!(
        !seen.iter().any(|line| line.starts_with("POST ")),
        "{seen:?}"
    );
    drop(received);
    let _ = std::net::TcpStream::connect(endpoint);
    let _ = server.join();
    Ok(())
}
