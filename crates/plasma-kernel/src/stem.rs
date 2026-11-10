use std::path::{Path, PathBuf};

pub const AGENT: &str = "stem";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cron {
    min: u64,
    hour: u32,
    dom: u32,
    mon: u16,
    dow: u8,
    dom_any: bool,
    dow_any: bool,
}

fn field(src: &str, lo: u32, hi: u32) -> Result<(u64, bool), String> {
    let mut mask = 0u64;
    let mut any = false;
    for part in src.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((r, s)) => (
                r,
                s.parse::<u32>()
                    .map_err(|_| format!("bad step in {part}"))?,
            ),
            None => (part, 1),
        };
        if step == 0 {
            return Err(format!("step 0 in {part}"));
        }
        let (a, b) = if range == "*" {
            any = any || step == 1;
            (lo, hi)
        } else if let Some((a, b)) = range.split_once('-') {
            (num(a)?, num(b)?)
        } else {
            let a = num(range)?;
            (a, if part.contains('/') { hi } else { a })
        };
        if a < lo || b > hi || a > b {
            return Err(format!("{part} is outside {lo}-{hi}"));
        }
        let mut v = a;
        while v <= b {
            mask |= 1 << v;
            v += step;
        }
    }
    Ok((mask, any))
}

fn num(s: &str) -> Result<u32, String> {
    s.parse().map_err(|_| format!("{s} is not a number"))
}

impl Cron {
    pub fn parse(src: &str) -> Result<Self, String> {
        let f: Vec<&str> = src.split_whitespace().collect();
        let [min, hour, dom, mon, dow] = f[..] else {
            return Err("a schedule has 5 fields: minute hour day month weekday".into());
        };
        let (min, _) = field(min, 0, 59)?;
        let (hour, _) = field(hour, 0, 23)?;
        let (dom, dom_any) = field(dom, 1, 31)?;
        let (mon, _) = field(mon, 1, 12)?;
        let (dow, dow_any) = field(dow, 0, 7)?;
        let dow = (dow | (dow >> 7 & 1)) & 0x7f;
        Ok(Self {
            min,
            hour: u32::try_from(hour).unwrap_or(0),
            dom: u32::try_from(dom).unwrap_or(0),
            mon: u16::try_from(mon).unwrap_or(0),
            dow: u8::try_from(dow).unwrap_or(0),
            dom_any,
            dow_any,
        })
    }

    fn day(&self, days: i64) -> bool {
        let (_, m, d) = civil(days);
        let dow = (days + 4).rem_euclid(7);
        let dom = self.dom >> d & 1 == 1;
        let wd = self.dow >> dow & 1 == 1;
        let both = match (self.dom_any, self.dow_any) {
            (false, false) => dom || wd,
            (false, true) => dom,
            (true, false) => wd,
            (true, true) => true,
        };
        self.mon >> m & 1 == 1 && both
    }

    fn slot(&self, lo: u32, hi: u32, fwd: bool) -> Option<u32> {
        let ok = |t: &u32| self.hour >> (t / 60) & 1 == 1 && self.min >> (t % 60) & 1 == 1;
        if fwd {
            (lo..=hi).find(ok)
        } else {
            (lo..=hi).rev().find(ok)
        }
    }

    /// First fire strictly after `t` (UTC seconds) in the zone `off` seconds east of UTC.
    pub fn next(&self, t: i64, off: i64) -> Option<i64> {
        let local = t + off;
        let mut days = local.div_euclid(86_400);
        let mut lo = u32::try_from((local.rem_euclid(86_400) / 60 + 1).min(1440)).unwrap_or(1440);
        for _ in 0..366 * 8 {
            if lo < 1440
                && self.day(days)
                && let Some(s) = self.slot(lo, 1439, true)
            {
                return Some(days * 86_400 + i64::from(s) * 60 - off);
            }
            days += 1;
            lo = 0;
        }
        None
    }

    /// Latest fire at or before `t`.
    pub fn prev(&self, t: i64, off: i64) -> Option<i64> {
        let local = t + off;
        let mut days = local.div_euclid(86_400);
        let mut hi = u32::try_from(local.rem_euclid(86_400) / 60).unwrap_or(1439);
        for _ in 0..366 * 8 {
            if self.day(days)
                && let Some(s) = self.slot(0, hi, false)
            {
                return Some(days * 86_400 + i64::from(s) * 60 - off);
            }
            days -= 1;
            hi = 1439;
        }
        None
    }
}

fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = u32::try_from(doy - (153 * mp + 2) / 5 + 1).unwrap_or(1);
    let m = u32::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).unwrap_or(1);
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Seconds east of UTC, read from the system once an hour.
pub fn local_offset() -> i64 {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, i64)>> = Mutex::new(None);
    let Ok(mut c) = CACHE.lock() else {
        return 0;
    };
    if let Some((at, off)) = *c
        && at.elapsed() < Duration::from_secs(3600)
    {
        return off;
    }
    let off = std::process::Command::new("date")
        .arg("+%z")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| {
            let s = s.trim();
            let sign = if s.starts_with('-') { -1 } else { 1 };
            let h: i64 = s.get(1..3)?.parse().ok()?;
            let m: i64 = s.get(3..5)?.parse().ok()?;
            Some(sign * (h * 3600 + m * 60))
        })
        .unwrap_or(0);
    *c = Some((Instant::now(), off));
    off
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Def {
    pub name: String,
    pub description: String,
    pub schedule: Option<String>,
    pub model: Option<String>,
    pub dir: String,
    pub enabled: bool,
    pub check: Option<String>,
    pub unattended: bool,
    pub watch: Vec<String>,
    pub git: bool,
    pub body: String,
    pub file: PathBuf,
    pub memory: PathBuf,
    pub project: Option<PathBuf>,
}

impl Def {
    pub fn cron(&self) -> Option<Cron> {
        self.schedule.as_deref().and_then(|s| Cron::parse(s).ok())
    }
}

pub fn globs(patterns: &[String]) -> Result<globset::GlobSet, String> {
    let mut b = globset::GlobSetBuilder::new();
    for p in patterns {
        b.add(
            globset::GlobBuilder::new(p)
                .literal_separator(true)
                .build()
                .map_err(|e| format!("watch {p}: {e}"))?,
        );
    }
    b.build().map_err(|e| e.to_string())
}

pub fn valid_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 40
        && n.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && n.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

pub fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn expand(dir: &str) -> Result<String, String> {
    let p = match dir.strip_prefix('~') {
        Some(rest) => {
            let h = home().ok_or("dir uses ~ but HOME is not set")?;
            h.join(rest.trim_start_matches('/'))
        }
        None => PathBuf::from(dir),
    };
    if !p.is_absolute() {
        return Err(format!("dir {dir} must be absolute or start with ~"));
    }
    Ok(p.to_string_lossy().into_owned())
}

fn unquote(v: &str) -> &str {
    v.trim().trim_matches('"').trim_matches('\'')
}

fn flag(key: &str, v: &str) -> Result<bool, String> {
    match unquote(v) {
        "true" => Ok(true),
        "false" => Ok(false),
        o => Err(format!("{key} is true or false, not {o}")),
    }
}

/// `---` frontmatter of `key: value` lines, then the instructions. A file with
/// no frontmatter is all instructions.
pub fn parse(
    name: &str,
    file: &Path,
    src: &str,
    dir: &str,
    memory: PathBuf,
) -> Result<Def, String> {
    let (head, body) = match src.strip_prefix("---\n") {
        Some(rest) => rest
            .split_once("\n---")
            .map(|(h, b)| (h, b.trim_start_matches(|c| c != '\n').trim()))
            .ok_or("the frontmatter is not closed with ---")?,
        None => ("", src.trim()),
    };
    let mut d = Def {
        name: name.to_owned(),
        description: String::new(),
        schedule: None,
        model: None,
        dir: dir.to_owned(),
        enabled: true,
        check: None,
        unattended: false,
        watch: Vec::new(),
        git: false,
        body: body.to_owned(),
        file: file.to_owned(),
        memory,
        project: None,
    };
    for line in head.lines().filter(|l| !l.trim().is_empty()) {
        let (k, v) = line
            .split_once(':')
            .ok_or_else(|| format!("expected key: value, got {line}"))?;
        let v = unquote(v);
        match k.trim() {
            "description" => v.clone_into(&mut d.description),
            "schedule" if v.is_empty() => {}
            "schedule" => {
                Cron::parse(v)?;
                d.schedule = Some(v.to_owned());
            }
            "model" if v.is_empty() => {}
            "model" if v.contains('/') => d.model = Some(v.to_owned()),
            "model" => return Err(format!("model is <cell>/<model>, not {v}")),
            "dir" => d.dir = expand(v)?,
            "enabled" => d.enabled = flag("enabled", v)?,
            "unattended" => d.unattended = flag("unattended", v)?,
            "git" => d.git = flag("git", v)?,
            "watch" => {
                d.watch = v
                    .trim_matches(['[', ']'])
                    .split(',')
                    .map(|g| unquote(g).to_owned())
                    .filter(|g| !g.is_empty())
                    .collect();
                globs(&d.watch)?;
            }
            "check" if v.is_empty() => {}
            "check" => d.check = Some(v.to_owned()),
            other => return Err(format!("unknown key {other}")),
        }
    }
    Ok(d)
}

pub fn render(d: &Def) -> String {
    let mut s = String::from("---\n");
    s.push_str(&format!("description: {}\n", d.description));
    if let Some(v) = &d.schedule {
        s.push_str(&format!("schedule: {v}\n"));
    }
    if let Some(v) = &d.model {
        s.push_str(&format!("model: {v}\n"));
    }
    s.push_str(&format!("dir: {}\n", d.dir));
    if let Some(v) = &d.check {
        s.push_str(&format!("check: {v}\n"));
    }
    if d.unattended {
        s.push_str("unattended: true\n");
    }
    if !d.watch.is_empty() {
        s.push_str(&format!("watch: {}\n", d.watch.join(", ")));
    }
    if d.git {
        s.push_str("git: true\n");
    }
    if !d.enabled {
        s.push_str("enabled: false\n");
    }
    s.push_str(&format!("---\n{}\n", d.body.trim()));
    s
}

/// Sets one frontmatter key in place, keeping the rest of the file as written.
pub fn set_key(src: &str, key: &str, val: &str) -> String {
    let new = format!("{key}: {val}");
    let Some(rest) = src.strip_prefix("---\n") else {
        return format!("---\n{new}\n---\n{src}");
    };
    let Some((head, tail)) = rest.split_once("\n---") else {
        return src.to_owned();
    };
    let mut lines: Vec<String> = head.lines().map(str::to_owned).collect();
    let pre = format!("{key}:");
    match lines.iter_mut().find(|l| l.trim_start().starts_with(&pre)) {
        Some(l) => *l = new,
        None => lines.push(new),
    }
    format!("---\n{}\n---{tail}", lines.join("\n"))
}

pub struct Loaded {
    pub name: String,
    pub file: PathBuf,
    pub def: Result<Def, String>,
}

fn load_dir(dir: &Path, memories: &Path, project: Option<&Path>) -> Vec<Loaded> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension().is_some_and(|x| x == "md")
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| !n.ends_with(".memory.md"))
        })
        .collect();
    files.sort();
    let base = project
        .map(|p| p.to_string_lossy().into_owned())
        .or_else(|| home().map(|h| h.to_string_lossy().into_owned()))
        .unwrap_or_default();
    files
        .into_iter()
        .filter_map(|p| {
            let name = p.file_stem()?.to_str()?.to_owned();
            let def = if valid_name(&name) {
                std::fs::read_to_string(&p)
                    .map_err(|e| e.to_string())
                    .and_then(|s| {
                        parse(
                            &name,
                            &p,
                            &s,
                            &base,
                            memories.join(format!("{name}.memory.md")),
                        )
                    })
                    .map(|mut d| {
                        d.project = project.map(Path::to_owned);
                        d
                    })
                    .map_err(|e| format!("{}: {e}", p.display()))
            } else {
                Err(format!("{}: names are a-z, 0-9 and -", p.display()))
            };
            Some(Loaded { name, file: p, def })
        })
        .collect()
}

/// The user's stems, then those of each trusted project root; a name the user
/// already has shadows the project's.
pub fn load(user: &Path, projects: &[PathBuf]) -> Vec<Loaded> {
    let mut out = load_dir(user, user, None);
    for root in projects {
        for mut l in load_dir(&root.join(".plasma/stems"), user, Some(root)) {
            if let Some(first) = out.iter().find(|o| o.name == l.name) {
                l.def = Err(format!(
                    "{}: shadowed by {}",
                    l.file.display(),
                    first.file.display()
                ));
            }
            out.push(l);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const Z: i64 = 0;

    fn at(y: i64, m: u32, d: u32, h: i64, mi: i64) -> i64 {
        let y2 = y - i64::from(m <= 2);
        let era = y2.div_euclid(400);
        let yoe = y2 - era * 400;
        let mp = i64::from(if m > 2 { m - 3 } else { m + 9 });
        let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        (era * 146_097 + doe - 719_468) * 86_400 + h * 3600 + mi * 60
    }

    #[test]
    fn next_fire_walks_minutes_hours_and_days() -> Result<(), String> {
        let t = at(2026, 11, 9, 10, 15);
        assert_eq!(
            Cron::parse("*/5 * * * *")?.next(t, Z),
            Some(at(2026, 11, 9, 10, 20))
        );
        assert_eq!(
            Cron::parse("30 9 * * *")?.next(t, Z),
            Some(at(2026, 11, 10, 9, 30))
        );
        assert_eq!(
            Cron::parse("0 0 1 * *")?.next(t, Z),
            Some(at(2026, 12, 1, 0, 0))
        );
        assert_eq!(
            Cron::parse("15 10 * * *")?.next(t, Z),
            Some(at(2026, 11, 10, 10, 15))
        );
        Ok(())
    }

    #[test]
    fn ranges_steps_and_lists_combine() -> Result<(), String> {
        let c = Cron::parse("0,30 8-10/2 * * *")?;
        let t = at(2026, 11, 9, 0, 0);
        let n1 = c.next(t, Z);
        assert_eq!(n1, Some(at(2026, 11, 9, 8, 0)));
        assert_eq!(
            c.next(at(2026, 11, 9, 8, 0), Z),
            Some(at(2026, 11, 9, 8, 30))
        );
        assert_eq!(
            c.next(at(2026, 11, 9, 8, 30), Z),
            Some(at(2026, 11, 9, 10, 0))
        );
        assert_eq!(
            c.next(at(2026, 11, 9, 10, 30), Z),
            Some(at(2026, 11, 10, 8, 0))
        );
        Ok(())
    }

    #[test]
    fn weekday_and_day_of_month_match_either_when_both_are_set() -> Result<(), String> {
        let c = Cron::parse("0 12 13 * 1")?;
        let mon = at(2026, 11, 9, 12, 0);
        assert_eq!(c.next(at(2026, 11, 8, 0, 0), Z), Some(mon));
        assert_eq!(c.next(mon, Z), Some(at(2026, 11, 13, 12, 0)));
        let only_wd = Cron::parse("0 12 * * 1")?;
        assert_eq!(only_wd.next(mon, Z), Some(at(2026, 11, 16, 12, 0)));
        assert_eq!(
            Cron::parse("0 12 * * 7")?.next(mon, Z),
            Some(at(2026, 11, 15, 12, 0))
        );
        Ok(())
    }

    #[test]
    fn prev_is_the_latest_fire_at_or_before() -> Result<(), String> {
        let c = Cron::parse("0 9 * * *")?;
        assert_eq!(
            c.prev(at(2026, 11, 9, 9, 0), Z),
            Some(at(2026, 11, 9, 9, 0))
        );
        assert_eq!(
            c.prev(at(2026, 11, 9, 8, 59), Z),
            Some(at(2026, 11, 8, 9, 0))
        );
        assert_eq!(
            c.prev(at(2026, 11, 9, 23, 0), Z),
            Some(at(2026, 11, 9, 9, 0))
        );
        Ok(())
    }

    #[test]
    fn the_zone_offset_shifts_local_fields() -> Result<(), String> {
        let c = Cron::parse("0 9 * * *")?;
        let two = 2 * 3600;
        assert_eq!(
            c.next(at(2026, 11, 9, 0, 0), two),
            Some(at(2026, 11, 9, 7, 0))
        );
        Ok(())
    }

    #[test]
    fn bad_schedules_are_refused_and_impossible_ones_end() -> Result<(), String> {
        for bad in [
            "",
            "* * * *",
            "61 * * * *",
            "* 24 * * *",
            "*/0 * * * *",
            "a * * * *",
        ] {
            assert!(Cron::parse(bad).is_err(), "{bad}");
        }
        assert_eq!(
            Cron::parse("0 0 31 2 *")?.next(at(2026, 1, 1, 0, 0), Z),
            None
        );
        Ok(())
    }

    fn parsed(src: &str) -> Result<Def, String> {
        parse(
            "job",
            Path::new("/x/job.md"),
            src,
            "/home/u",
            PathBuf::from("/x/job.memory.md"),
        )
    }

    #[test]
    fn frontmatter_sets_the_fields_and_the_body_is_the_instructions() -> Result<(), String> {
        let d = parsed(
            "---\ndescription: tidy\nschedule: 0 9 * * 1-5\nmodel: varco/glm-5.3#low\ndir: /tmp\nenabled: false\nunattended: true\nwatch: src/**/*.rs, \"*.toml\"\ngit: true\ncheck: git diff --quiet || echo changed\n---\nDo it.\n",
        )?;
        assert_eq!(d.check.as_deref(), Some("git diff --quiet || echo changed"));
        assert!(d.unattended && d.git);
        assert_eq!(d.watch, ["src/**/*.rs", "*.toml"]);
        assert_eq!(d.description, "tidy");
        assert_eq!(d.schedule.as_deref(), Some("0 9 * * 1-5"));
        assert_eq!(d.model.as_deref(), Some("varco/glm-5.3#low"));
        assert_eq!(d.dir, "/tmp");
        assert!(!d.enabled);
        assert_eq!(d.body, "Do it.");
        assert_eq!(d.memory, Path::new("/x/job.memory.md"));
        assert_eq!(parsed("x")?.dir, "/home/u");
        let none = parsed("just text")?;
        assert!(none.enabled && none.schedule.is_none() && none.body == "just text");
        Ok(())
    }

    #[test]
    fn unknown_keys_and_bad_values_are_errors() {
        assert!(parsed("---\nfoo: 1\n---\nx").is_err_and(|e| e.contains("unknown key foo")));
        assert!(parsed("---\nschedule: nope\n---\nx").is_err());
        assert!(parsed("---\nenabled: maybe\n---\nx").is_err());
        assert!(parsed("---\ndir: relative\n---\nx").is_err());
        assert!(parsed("---\nmodel: nocell\n---\nx").is_err());
        assert!(parsed("---\nwatch: {a\n---\nx").is_err());
        assert!(parsed("---\ngit: sometimes\n---\nx").is_err());
        assert!(parsed("---\nschedule: * * * * *\nx").is_err());
    }

    #[test]
    fn set_key_edits_one_line_and_keeps_the_rest() -> Result<(), String> {
        let src = "---\ndescription: a\nenabled: true\n---\nbody\n";
        assert_eq!(
            set_key(src, "enabled", "false"),
            "---\ndescription: a\nenabled: false\n---\nbody\n"
        );
        assert_eq!(
            set_key("---\ndescription: a\n---\nbody\n", "enabled", "false"),
            "---\ndescription: a\nenabled: false\n---\nbody\n"
        );
        assert_eq!(
            set_key("body\n", "enabled", "false"),
            "---\nenabled: false\n---\nbody\n"
        );
        Ok(())
    }

    #[test]
    fn names_are_lowercase_words() -> Result<(), String> {
        assert!(valid_name("tidy-repo2"));
        for bad in ["", "-a", "A", "a b", "a_b", "a/b"] {
            assert!(!valid_name(bad), "{bad}");
        }
        Ok(())
    }
}
