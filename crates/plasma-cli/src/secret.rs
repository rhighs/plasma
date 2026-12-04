use std::io::{self, BufRead, IsTerminal, Write};

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::terminal;

struct Raw;

impl Raw {
    fn on() -> io::Result<Self> {
        terminal::enable_raw_mode()?;
        Ok(Self)
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        let _ = terminal::disable_raw_mode();
    }
}

pub(crate) fn read_secret(label: &str) -> Result<Option<String>, String> {
    if !io::stdin().is_terminal() {
        let mut line = String::new();
        io::stdin()
            .lock()
            .read_line(&mut line)
            .map_err(|e| format!("cannot read the key: {e}"))?;
        return Ok(Some(line.trim().to_owned()));
    }
    eprint!("{label}");
    let _ = io::stderr().flush();
    let res = {
        let _raw = Raw::on().map_err(|e| format!("cannot read the key: {e}"))?;
        collect(event::read)
    };
    eprintln!();
    res
}

fn collect(mut next: impl FnMut() -> io::Result<Event>) -> Result<Option<String>, String> {
    let mut key = String::new();
    loop {
        let ev = next().map_err(|e| format!("cannot read the key: {e}"))?;
        let Event::Key(KeyEvent {
            code,
            modifiers,
            kind,
            ..
        }) = ev
        else {
            continue;
        };
        if kind == KeyEventKind::Release {
            continue;
        }
        let altgr =
            modifiers.contains(KeyModifiers::CONTROL) && modifiers.contains(KeyModifiers::ALT);
        let ctrl = modifiers.contains(KeyModifiers::CONTROL) && !altgr;
        match code {
            KeyCode::Enter => return Ok(Some(key.trim().to_owned())),
            KeyCode::Char('c' | 'd') if ctrl => return Ok(None),
            KeyCode::Esc => return Ok(None),
            KeyCode::Backspace => {
                key.pop();
            }
            KeyCode::Char(c) if !ctrl => key.push(c),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode, m: KeyModifiers) -> Event {
        Event::Key(KeyEvent::new(code, m))
    }

    fn run(evs: Vec<Event>) -> Result<Option<String>, String> {
        let mut it = evs.into_iter();
        collect(|| {
            it.next()
                .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))
        })
    }

    #[test]
    fn collects_pasted_and_edited_keys() {
        let n = KeyModifiers::NONE;
        let mut evs: Vec<Event> = "sk-abx".chars().map(|c| key(KeyCode::Char(c), n)).collect();
        evs.push(key(KeyCode::Backspace, n));
        evs.push(Event::Key(KeyEvent::new_with_kind(
            KeyCode::Char('z'),
            n,
            KeyEventKind::Release,
        )));
        evs.push(key(KeyCode::Char('1'), n));
        evs.push(key(KeyCode::Enter, n));
        assert_eq!(run(evs), Ok(Some("sk-ab1".into())));
    }

    #[test]
    fn ctrl_c_ctrl_d_and_esc_cancel_cleanly_and_eof_errors() {
        let c = key(KeyCode::Char('c'), KeyModifiers::CONTROL);
        let d = key(KeyCode::Char('d'), KeyModifiers::CONTROL);
        let esc = key(KeyCode::Esc, KeyModifiers::NONE);
        assert_eq!(run(vec![c]), Ok(None));
        assert_eq!(run(vec![d]), Ok(None));
        assert_eq!(run(vec![esc]), Ok(None));
        assert!(run(vec![]).is_err());
    }
}
