use std::io::IsTerminal;

#[derive(Clone, Copy)]
pub struct Paint(bool);

impl Paint {
    pub fn stdout() -> Self {
        Self::detect(std::io::stdout().is_terminal(), |k| std::env::var(k).ok())
    }

    pub fn stderr() -> Self {
        Self::detect(std::io::stderr().is_terminal(), |k| std::env::var(k).ok())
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

    #[cfg(test)]
    pub const fn forced() -> Self {
        Self(true)
    }

    #[cfg(test)]
    pub const fn plain() -> Self {
        Self(false)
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

    pub fn cyan(self, s: &str) -> String {
        self.sgr("36", s)
    }
}

#[cfg(test)]
mod tests {
    use super::Paint;

    fn env(pairs: &'static [(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        move |k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| (*v).to_owned())
        }
    }

    #[test]
    fn colour_needs_a_terminal_and_no_opt_out() {
        assert_eq!(
            Paint::detect(true, env(&[])).green("ok"),
            "\x1b[32mok\x1b[0m"
        );
        assert_eq!(Paint::detect(false, env(&[])).green("ok"), "ok");
        for off in [
            &[("NO_COLOR", "1")][..],
            &[("TERM", "dumb")],
            &[("PLASMA_COLOR", "mono")],
            &[("PLASMA_COLOR", "off")],
        ] {
            assert_eq!(Paint::detect(true, env(off)).red("x"), "x", "{off:?}");
        }
        assert_eq!(
            Paint::detect(true, env(&[("NO_COLOR", "")])).red("x"),
            "\x1b[31mx\x1b[0m"
        );
    }

    #[test]
    fn each_role_uses_a_plain_16_colour_code() {
        let p = Paint::forced();
        assert_eq!(p.bold("a"), "\x1b[1ma\x1b[0m");
        assert_eq!(p.dim("a"), "\x1b[2ma\x1b[0m");
        assert_eq!(p.yellow("a"), "\x1b[33ma\x1b[0m");
        assert_eq!(p.cyan("a"), "\x1b[36ma\x1b[0m");
        assert_eq!(Paint::plain().cyan("a"), "a");
    }
}
