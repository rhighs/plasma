use std::io::IsTerminal;

#[derive(Clone, Copy)]
pub struct Paint(bool);

impl Paint {
    pub fn stdout() -> Self {
        Self::detect(
            std::io::stdout().is_terminal() && Self::vt_ready(),
            |k| std::env::var(k).ok(),
        )
    }

    pub fn stderr() -> Self {
        Self::detect(
            std::io::stderr().is_terminal() && Self::vt_ready(),
            |k| std::env::var(k).ok(),
        )
    }

    fn vt_ready() -> bool {
        #[cfg(windows)]
        {
            crossterm::ansi_support::supports_ansi()
        }
        #[cfg(not(windows))]
        {
            true
        }
    }

    pub fn detect(tty: bool, get: impl Fn(&str) -> Option<String>) -> Self {
        let mono = matches!(
            get("PLASMA_COLOR").as_deref(),
            Some("mono" | "none" | "off")
        );
        let no_color = get("NO_COLOR").is_some_and(|v| !v.is_empty());
        let dumb = get("TERM").as_deref() == Some("dumb");
        Self(tty && !mono && !no_color && !dumb)
    }

    fn sgr(self, code: &str, s: &str) -> String {
        if self.0 {
            format!("\x1b[{code}m{s}\x1b[0m")
        } else {
            s.to_owned()
        }
    }

    pub fn bold(self, s: &str) -> String {
        self.sgr("1", s)
    }

    pub fn dim(self, s: &str) -> String {
        self.sgr("2", s)
    }

    pub fn red(self, s: &str) -> String {
        self.sgr("31", s)
    }

    pub fn green(self, s: &str) -> String {
        self.sgr("32", s)
    }

    pub fn yellow(self, s: &str) -> String {
        self.sgr("33", s)
    }
}
