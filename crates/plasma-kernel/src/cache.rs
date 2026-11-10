use std::time::Duration;

use crate::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interval {
    Auto,
    Every(Duration),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cache {
    pub warm: bool,
    pub interval: Interval,
    pub duration: Duration,
}

impl Default for Cache {
    fn default() -> Self {
        Self {
            warm: false,
            interval: Interval::Auto,
            duration: Duration::from_secs(30 * 60),
        }
    }
}

impl Interval {
    pub fn parse(s: &str) -> Result<Self, Error> {
        if s.trim() == "auto" {
            return Ok(Self::Auto);
        }
        duration(s).map(Self::Every)
    }
}

/// `250ms`, `45s`, `4m` or `1h`.
pub fn duration(s: &str) -> Result<Duration, Error> {
    let s = s.trim();
    let bad = || Error::Config(format!("`{s}` is not a duration such as 45s, 4m or 1h"));
    let at = s.find(|c: char| !c.is_ascii_digit()).ok_or_else(bad)?;
    let n: u64 = s[..at].parse().map_err(|_| bad())?;
    let ms = match &s[at..] {
        "ms" => n,
        "s" => n.checked_mul(1_000).ok_or_else(bad)?,
        "m" => n.checked_mul(60_000).ok_or_else(bad)?,
        "h" => n.checked_mul(3_600_000).ok_or_else(bad)?,
        _ => return Err(bad()),
    };
    if ms == 0 {
        return Err(bad());
    }
    Ok(Duration::from_millis(ms))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_and_auto_parse() {
        assert_eq!(duration("45s").ok(), Some(Duration::from_secs(45)));
        assert_eq!(duration("4m").ok(), Some(Duration::from_secs(240)));
        assert_eq!(duration("1h").ok(), Some(Duration::from_secs(3600)));
        assert_eq!(duration("250ms").ok(), Some(Duration::from_millis(250)));
        assert_eq!(Interval::parse("auto").ok(), Some(Interval::Auto));
        assert_eq!(
            Interval::parse("90s").ok(),
            Some(Interval::Every(Duration::from_secs(90)))
        );
    }

    #[test]
    fn bad_durations_are_typed_errors() {
        for s in [
            "",
            "m",
            "4",
            "0s",
            "4x",
            "-4m",
            "1.5h",
            "99999999999999999999s",
        ] {
            assert!(matches!(duration(s), Err(Error::Config(_))), "{s}");
        }
    }
}
