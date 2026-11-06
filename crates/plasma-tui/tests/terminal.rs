//! Terminal lifecycle and the version handshake: capabilities, the OSC 52
//! clipboard and the refusal paths that must work without a terminal.

use plasma_tui::keys::{Action, KeyMap, KeyState};
use plasma_tui::terminal::{self, ClipboardWrite};
use plasma_tui::wiring::{CLIENT_VERSION, HANDSHAKE_VERSION, Handshake, version_line};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::process::{Command, Stdio};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_plasma-tui")
}

#[test]
fn the_clipboard_sequence_is_osc52_and_only_claims_what_it_knows() {
    assert_eq!(
        terminal::clipboard_sequence("hello"),
        "\x1b]52;c;aGVsbG8=\x07"
    );
    assert!(terminal::clipboard_sequence("").contains("\x1b]52;c;\x07"));
    assert!(
        terminal::clipboard_sequence("two\nlines").contains("dHdvCmxpbmVz"),
        "newlines are base64 encoded, not sent raw"
    );
    assert_eq!(terminal::clipboard_notice(ClipboardWrite::Confirmed), None);
    let notice = terminal::clipboard_notice(ClipboardWrite::Unconfirmed).unwrap_or_default();
    assert!(notice.contains("OSC 52"));
    assert!(notice.contains("did not confirm"));
    assert!(notice.contains("set-clipboard"));
}

#[test]
fn startup_capabilities_never_enable_the_mouse() {
    let setup = terminal::Setup::new(true);
    let startup = setup.startup();
    assert!(startup.contains(terminal::BRACKETED_PASTE_ON));
    assert!(startup.contains(terminal::FOCUS_ON));
    assert!(startup.contains(terminal::KEYBOARD_ON));
    assert!(!startup.contains("?1000h"));
    assert!(!startup.contains("?1002h"));
    assert!(!startup.contains("?1003h"));
    assert!(!startup.contains("?1006h"));
    let restore = setup.restore();
    assert!(restore.contains(terminal::BRACKETED_PASTE_OFF));
    assert!(restore.contains(terminal::FOCUS_OFF));
    assert!(restore.contains(terminal::KEYBOARD_OFF));
    assert!(restore.starts_with(terminal::CURSOR_ON));
}

#[test]
fn the_version_line_is_probed_without_a_terminal() -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(version_line(), format!("plasma-tui {CLIENT_VERSION}"));
    assert!(!version_line().contains('\u{1b}'));
    let output = Command::new(binary())
        .arg("--version")
        .stdin(Stdio::null())
        .output()?;
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        version_line()
    );
    assert!(String::from_utf8_lossy(&output.stderr).is_empty());
    Ok(())
}

#[test]
fn a_handshake_version_mismatch_names_both_versions() -> Result<(), Box<dyn std::error::Error>> {
    let handshake: Handshake = serde_json::from_str(
        r#"{"version":1,"clientVersion":"9.9.9","endpoint":{"url":"http://127.0.0.1:4096"},"args":{}}"#,
    )?;
    let message = handshake.endpoint().err().unwrap_or_default();
    assert!(message.contains("9.9.9"), "{message}");
    assert!(message.contains(CLIENT_VERSION), "{message}");
    assert!(message.contains("Rebuild both"), "{message}");

    let matching: Handshake = serde_json::from_str(&format!(
        r#"{{"version":{HANDSHAKE_VERSION},"clientVersion":"{CLIENT_VERSION}","endpoint":{{"url":"http://127.0.0.1:4096"}},"args":{{}}}}"#
    ))?;
    assert!(matching.endpoint().is_ok());
    Ok(())
}

#[test]
fn a_dumb_terminal_exits_non_zero_with_a_plain_message() -> Result<(), Box<dyn std::error::Error>> {
    let output = Command::new(binary())
        .env("TERM", "dumb")
        .env_remove("COLORTERM")
        .env_remove("PLASMA_CLI_CONFIG_CONTENT")
        .stdin(Stdio::null())
        .output()?;
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("TERM=dumb"), "{stderr}");
    assert!(stderr.contains("xterm-256color"), "{stderr}");
    assert!(
        !stderr.contains('\u{1b}'),
        "the refusal must stay plain: {stderr:?}"
    );
    Ok(())
}

#[test]
fn a_mismatched_handshake_exits_non_zero_and_names_both_versions()
-> Result<(), Box<dyn std::error::Error>> {
    use std::io::Write;
    let directory =
        std::env::temp_dir().join(format!("plasma-tui-handshake-{}", std::process::id()));
    std::fs::create_dir_all(&directory)?;
    let mut child = Command::new(binary())
        .env("TERM", "xterm-256color")
        .env("HOME", &directory)
        .env("XDG_CONFIG_HOME", &directory)
        .env("XDG_DATA_HOME", &directory)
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
    assert!(stderr.contains("9.9.9"), "{stderr}");
    assert!(stderr.contains(CLIENT_VERSION), "{stderr}");
    assert!(stderr.contains("version mismatch"), "{stderr}");
    let _ = std::fs::remove_dir_all(directory);
    Ok(())
}

#[test]
fn keybindings_from_config_replace_or_unbind_the_defaults() -> Result<(), String> {
    let config = plasma_tui_core::CliConfig::parse(
        r#"{
          "keybinds": {
            "session.list": "ctrl+y",
            "workflow.stop": "none",
            "session.toggle.thinking": "<leader>shift+t",
            "which-key.toggle": "ctrl+k",
            "session.child.next": "ctrl+n"
          }
        }"#,
    )?;
    let map = KeyMap::from_config(&config);
    let mut keys = KeyState::default();
    assert_eq!(
        keys.handle(
            KeyEvent::new(KeyCode::Char('y'), KeyModifiers::CONTROL),
            &map
        ),
        Some(Action::OpenSessions)
    );
    assert_eq!(
        keys.handle(
            KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL),
            &map
        ),
        None,
        "the previous ctrl+s binding is gone"
    );
    // A retired id parses and is ignored: ctrl+k is still ordinary typing.
    assert_eq!(
        keys.handle(
            KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL),
            &map
        ),
        None
    );
    // The declared default for a live id still applies when the key is absent.
    assert_eq!(
        KeyMap::from_config(&plasma_tui_core::CliConfig::default()).sessions,
        plasma_tui::keys::Chord::Ctrl(KeyCode::Char('s'))
    );
    // `<leader>shift+t` becomes ctrl+x then a shifted letter; both spellings
    // terminals use are accepted.
    assert_eq!(
        keys.handle(
            KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL),
            &map
        ),
        None
    );
    assert_eq!(
        keys.handle(KeyEvent::new(KeyCode::Char('T'), KeyModifiers::NONE), &map),
        Some(Action::ToggleReasoning)
    );
    Ok(())
}

/// Re-entry point for the `attach_terminal` tests: in a child spawned with the
/// marker variable, attach and record the outcome; otherwise do nothing.
#[test]
fn attach_terminal_child() {
    use std::io::IsTerminal;
    let Ok(report) = std::env::var("PLASMA_ATTACH_REPORT") else {
        return;
    };
    let outcome = match terminal::attach_terminal() {
        Ok(()) => "ok".to_string(),
        Err(error) => format!("err:{error}"),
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
    stderr: Stdio,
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
        .stderr(stderr)
        .status()?;
    assert!(status.success(), "the child test failed: {status}");
    let text = std::fs::read_to_string(&report)?;
    let _ = std::fs::remove_file(&report);
    Ok(text)
}

/// A fresh pseudo-terminal; the returned file is the slave side. Windows has
/// no pty to hand a child, so the attach tests that need one are unix-only.
#[cfg(unix)]
fn pty() -> Result<(std::os::fd::OwnedFd, std::fs::File), Box<dyn std::error::Error>> {
    use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
    let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY)?;
    grantpt(&master)?;
    unlockpt(&master)?;
    let name = ptsname(&master, Vec::new())?;
    let slave = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(name.to_str()?)?;
    Ok((master, slave))
}

#[test]
fn attach_terminal_refuses_when_no_stream_is_a_terminal() -> Result<(), Box<dyn std::error::Error>>
{
    let report = attach_in_child("none", Stdio::null(), Stdio::null(), Stdio::null())?;
    assert!(
        report.starts_with("err:") && report.contains("needs an interactive terminal"),
        "{report}"
    );
    assert!(report.ends_with("stdin_tty=false"), "{report}");
    Ok(())
}

#[cfg(unix)]
#[test]
fn attach_terminal_is_a_no_op_when_stdin_is_a_terminal() -> Result<(), Box<dyn std::error::Error>> {
    let (_master, slave) = pty()?;
    let report = attach_in_child("stdin", Stdio::from(slave), Stdio::null(), Stdio::null())?;
    assert_eq!(report, "ok\nstdin_tty=true");
    Ok(())
}

#[cfg(unix)]
#[test]
fn attach_terminal_moves_the_stdout_terminal_onto_a_piped_stdin()
-> Result<(), Box<dyn std::error::Error>> {
    let (_master, slave) = pty()?;
    let report = attach_in_child("stdout", Stdio::piped(), Stdio::from(slave), Stdio::null())?;
    assert_eq!(report, "ok\nstdin_tty=true");
    let (_master, slave) = pty()?;
    let report = attach_in_child("stderr", Stdio::null(), Stdio::null(), Stdio::from(slave))?;
    assert_eq!(report, "ok\nstdin_tty=true");
    Ok(())
}

/// The CLI refuses a client whose `--version` differs from the version it was
/// built to launch, so the two constants must move together.
#[test]
fn the_cli_expects_this_client_version() -> Result<(), Box<dyn std::error::Error>> {
    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../packages/cli/src/tui-process.ts"),
    )?;
    let expected = source
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("export const TUI_CLIENT_VERSION = \"")
        })
        .and_then(|rest| rest.split('"').next())
        .ok_or("tui-process.ts no longer declares TUI_CLIENT_VERSION")?;
    assert_eq!(
        expected, CLIENT_VERSION,
        "packages/cli/src/tui-process.ts expects plasma-tui {expected}, but the crate is {CLIENT_VERSION}"
    );
    let handshake = source
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("export const TUI_HANDSHAKE_VERSION = ")
        })
        .ok_or("tui-process.ts no longer declares TUI_HANDSHAKE_VERSION")?;
    assert_eq!(handshake.trim().parse::<u32>()?, HANDSHAKE_VERSION);
    Ok(())
}

#[derive(Clone, Default)]
struct Shared(std::rc::Rc<std::cell::RefCell<Vec<u8>>>);

impl std::io::Write for Shared {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A crossterm backend over a byte buffer with a fixed size, so the bytes a
/// commit writes can be inspected without a terminal.
struct Recording {
    inner: ratatui::backend::CrosstermBackend<Shared>,
    size: ratatui::layout::Size,
}

impl ratatui::backend::Backend for Recording {
    type Error = std::io::Error;

    fn draw<'a, I>(&mut self, content: I) -> std::io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a ratatui::buffer::Cell)>,
    {
        self.inner.draw(content)
    }
    fn hide_cursor(&mut self) -> std::io::Result<()> {
        self.inner.hide_cursor()
    }
    fn show_cursor(&mut self) -> std::io::Result<()> {
        self.inner.show_cursor()
    }
    fn get_cursor_position(&mut self) -> std::io::Result<ratatui::layout::Position> {
        Ok(ratatui::layout::Position::new(0, 0))
    }
    fn set_cursor_position<P: Into<ratatui::layout::Position>>(
        &mut self,
        position: P,
    ) -> std::io::Result<()> {
        self.inner.set_cursor_position(position)
    }
    fn clear(&mut self) -> std::io::Result<()> {
        self.inner.clear()
    }
    fn clear_region(&mut self, kind: ratatui::backend::ClearType) -> std::io::Result<()> {
        self.inner.clear_region(kind)
    }
    fn size(&self) -> std::io::Result<ratatui::layout::Size> {
        Ok(self.size)
    }
    fn window_size(&mut self) -> std::io::Result<ratatui::backend::WindowSize> {
        Ok(ratatui::backend::WindowSize {
            columns_rows: self.size,
            pixels: ratatui::layout::Size::new(0, 0),
        })
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
    fn scroll_region_up(
        &mut self,
        region: std::ops::Range<u16>,
        amount: u16,
    ) -> std::io::Result<()> {
        self.inner.scroll_region_up(region, amount)
    }
    fn scroll_region_down(
        &mut self,
        region: std::ops::Range<u16>,
        amount: u16,
    ) -> std::io::Result<()> {
        self.inner.scroll_region_down(region, amount)
    }
}

#[test]
fn a_committed_row_never_prints_the_cell_hidden_behind_a_wide_glyph()
-> Result<(), Box<dyn std::error::Error>> {
    let bytes = Shared::default();
    let backend = Recording {
        inner: ratatui::backend::CrosstermBackend::new(bytes.clone()),
        size: ratatui::layout::Size::new(20, 8),
    };
    let mut terminal = ratatui::Terminal::with_options(
        backend,
        ratatui::TerminalOptions {
            viewport: ratatui::Viewport::Inline(3),
        },
    )?;
    bytes.0.borrow_mut().clear();
    let line = ratatui::text::Line::from("⚙\u{fe0f}web-researcher · done");
    terminal.insert_before(1, |buffer| {
        buffer.set_line(0, buffer.area.y, &line, buffer.area.width);
    })?;
    let written = String::from_utf8(bytes.0.borrow().clone())?;
    assert!(written.contains("⚙\u{fe0f}"), "{written:?}");
    assert!(
        !written.contains("\u{fe0f} w"),
        "the hidden cell after the emoji is skipped, not printed as a space: {written:?}"
    );
    let printed: usize = strip_escapes(&written)
        .chars()
        .map(|value| unicode_width::UnicodeWidthChar::width(value).unwrap_or(0))
        .sum();
    assert!(
        printed <= 20 + 1,
        "a committed row fits the width: {printed} in {written:?}"
    );
    Ok(())
}

fn strip_escapes(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(value) = chars.next() {
        if value != '\u{1b}' {
            out.push(value);
            continue;
        }
        if chars.next_if_eq(&'[').is_some() {
            for next in chars.by_ref() {
                if ('\u{40}'..='\u{7e}').contains(&next) {
                    break;
                }
            }
        }
    }
    out
}

/// A writer the test can read while the terminal still owns it.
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

#[test]
fn a_redraw_of_an_unchanged_screen_writes_nothing() -> std::io::Result<()> {
    use plasma_tui::terminal::FrameBackend;
    use ratatui::layout::Rect;
    use ratatui::widgets::Paragraph;
    use ratatui::{Terminal, TerminalOptions, Viewport};

    let sink = Sink::default();
    let mut screen = Terminal::with_options(
        FrameBackend::new(sink.clone()),
        TerminalOptions {
            viewport: Viewport::Fixed(Rect::new(0, 0, 20, 2)),
        },
    )?;
    let mut frames = Vec::new();
    for text in ["hello", "hello", "quiet"] {
        let before = sink.0.borrow().len();
        screen.backend_mut().begin_frame();
        screen.draw(|frame| frame.render_widget(Paragraph::new(text), frame.area()))?;
        screen.backend_mut().end_frame()?;
        frames.push(String::from_utf8_lossy(&sink.0.borrow()[before..]).into_owned());
    }
    assert!(frames[0].starts_with("\x1b[?2026h"));
    assert!(frames[0].contains("hello"));
    assert!(frames[0].contains(terminal::CURSOR_OFF));
    assert!(frames[0].ends_with("\x1b[?2026l"));
    assert_eq!(frames[1], "", "an unchanged frame writes nothing");
    assert!(frames[2].starts_with("\x1b[?2026h"));
    assert!(frames[2].contains("quiet"));
    assert!(
        !frames[2].contains(terminal::CURSOR_OFF),
        "a hidden cursor is not hidden again"
    );
    assert!(frames[2].ends_with("\x1b[?2026l"));
    Ok(())
}

#[test]
fn marked_cells_are_written_inside_an_osc_8_hyperlink() -> Result<(), Box<dyn std::error::Error>> {
    use plasma_tui::link;
    use plasma_tui::terminal::FrameBackend;
    use ratatui::layout::Rect;
    use ratatui::text::{Line, Span};
    use ratatui::widgets::Paragraph;
    use ratatui::{Terminal, TerminalOptions, Viewport};

    let sink = Sink::default();
    let mut screen = Terminal::with_options(
        FrameBackend::new(sink.clone()),
        TerminalOptions {
            viewport: Viewport::Fixed(Rect::new(0, 0, 30, 1)),
        },
    )?;
    let line = Line::from(vec![
        Span::raw("see "),
        Span::raw(link::mark("docs", "https://example.com/a")),
        Span::raw(" now"),
    ]);
    screen.backend_mut().begin_frame();
    screen.draw(|frame| frame.render_widget(Paragraph::new(line.clone()), frame.area()))?;
    screen.backend_mut().end_frame()?;
    let out = String::from_utf8_lossy(&sink.0.borrow()).into_owned();
    let open = "\x1b]8;;https://example.com/a\x1b\\";
    let close = "\x1b]8;;\x1b\\";
    let start = out.find(open).ok_or("no hyperlink opened")?;
    let end = out[start..].find(close).ok_or("hyperlink never closed")? + start;
    assert!(out[start..end].contains("docs"), "{out:?}");
    assert!(out.contains("see") && out.contains("now"), "{out:?}");
    assert!(!link::marked(&out), "no mark reaches the terminal: {out:?}");
    Ok(())
}

#[test]
fn a_drag_selects_text_in_reading_order_and_reverses_it() {
    use plasma_tui::link;
    use plasma_tui::select::Selection;
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;
    use ratatui::style::Modifier;

    let mut buffer = Buffer::empty(Rect::new(0, 0, 12, 3));
    buffer.set_string(0, 0, "first row", ratatui::style::Style::default());
    buffer.set_string(
        0,
        1,
        link::mark("linked", "https://e.org"),
        ratatui::style::Style::default(),
    );
    buffer.set_string(0, 2, "last row", ratatui::style::Style::default());
    let mut selection = Selection::at(6, 2);
    selection.head = (6, 0);
    assert_eq!(selection.text(&buffer), "row\nlinked\nlast ro");
    selection.paint(&mut buffer);
    assert!(
        buffer[(6, 0)]
            .style()
            .add_modifier
            .contains(Modifier::REVERSED)
    );
    assert!(
        !buffer[(5, 0)]
            .style()
            .add_modifier
            .contains(Modifier::REVERSED)
    );
    assert!(
        buffer[(0, 1)]
            .style()
            .add_modifier
            .contains(Modifier::REVERSED)
    );
    assert!(
        !buffer[(7, 2)]
            .style()
            .add_modifier
            .contains(Modifier::REVERSED)
    );
    assert!(Selection::at(3, 1).is_empty());
}
