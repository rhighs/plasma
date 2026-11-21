//! Low disk and memory warnings. The server samples free space on the data
//! dir's volume and on the volume of each running session's directory, and
//! available memory. A resource that falls below its threshold is low until it
//! recovers past `RECOVER` times the threshold. Each session reads the
//! warning once per episode before its next model call, as a synthetic user
//! message recorded in its log, so history and replay carry it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Error, Kernel, Result, kind};

const GIB: u64 = 1 << 30;
const RECOVER: f64 = 1.2;
const MEMORY: &str = "memory";

pub const INTERVAL: Duration = Duration::from_secs(30);

const ACTION: &str = "Free space or memory before continuing: stop parallel builds or spawning more agents, delete regenerable artifacts you created (finished worktrees' target dirs, temp files, caches), and ask the user before deleting anything else.";

/// A threshold: a byte size or a percentage of the total.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Min {
    Bytes(u64),
    Percent(f64),
}

impl Min {
    fn of(self, total: u64) -> u64 {
        match self {
            Self::Bytes(n) => n,
            Self::Percent(p) => (total as f64 * p / 100.0) as u64,
        }
    }
}

impl FromStr for Min {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self> {
        let s = s.trim();
        let bad = || {
            Error::Config(format!(
                "`{s}` is not a size such as 5GiB or 500MB, or a percentage such as 5%"
            ))
        };
        let num = |n: &str| {
            n.trim()
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite() && *n > 0.0)
                .ok_or_else(bad)
        };
        if let Some(p) = s.strip_suffix('%') {
            let p = num(p)?;
            return if p <= 100.0 {
                Ok(Self::Percent(p))
            } else {
                Err(bad())
            };
        }
        let at = s
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(s.len());
        let (n, unit) = s.split_at(at);
        let mul: u64 = match unit.trim().to_ascii_lowercase().as_str() {
            "" | "b" => 1,
            "kb" => 1_000,
            "mb" => 1_000_000,
            "gb" => 1_000_000_000,
            "tb" => 1_000_000_000_000,
            "kib" => 1 << 10,
            "mib" => 1 << 20,
            "gib" => GIB,
            "tib" => 1 << 40,
            _ => return Err(bad()),
        };
        Ok(Self::Bytes((num(n)? * mul as f64) as u64))
    }
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub enabled: bool,
    /// Free space that makes a volume low; 10 GiB or 5% of it, whichever is smaller.
    pub disk: Option<Min>,
    /// Available memory that makes it low; 10% of physical memory.
    pub memory: Option<Min>,
    pub interval: Duration,
    /// Debug builds only: a JSON file of readings used in place of the real ones.
    pub fake: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            disk: None,
            memory: None,
            interval: INTERVAL,
            fake: None,
        }
    }
}

impl Settings {
    fn disk_min(&self, total: u64) -> u64 {
        self.disk
            .map_or_else(|| (10 * GIB).min(total / 20), |m| m.of(total))
    }

    fn memory_min(&self, total: u64) -> u64 {
        self.memory.map_or(total / 10, |m| m.of(total))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Res {
    Disk,
    Memory,
}

#[derive(Clone)]
struct Reading {
    key: String,
    res: Res,
    place: String,
    free: u64,
    total: u64,
    min: u64,
}

impl Reading {
    fn name(&self) -> &'static str {
        match self.res {
            Res::Disk => "disk",
            Res::Memory => "memory",
        }
    }

    fn line(&self) -> String {
        let (free, total) = (size(self.free), size(self.total));
        match self.res {
            Res::Disk => {
                let pct = (self.free as f64 * 100.0 / self.total.max(1) as f64).round();
                format!("disk: {free} free of {total} on {} ({pct}%)", self.place)
            }
            Res::Memory => format!("memory: {free} available of {total}"),
        }
    }

    fn short(&self) -> String {
        let word = if self.res == Res::Disk {
            "free"
        } else {
            "available"
        };
        format!("{} low: {} {word}", self.name(), size(self.free))
    }
}

fn size(n: u64) -> String {
    let g = n as f64 / GIB as f64;
    if g >= 10.0 {
        format!("{g:.0} GiB")
    } else if g >= 0.1 {
        format!("{g:.1} GiB")
    } else if n >= 1 << 20 {
        format!("{} MiB", n >> 20)
    } else {
        format!("{} KiB", n >> 10)
    }
}

struct Level {
    r: Reading,
    low: bool,
    warned: u64,
    episode: u64,
}

#[derive(Default)]
pub(crate) struct State {
    levels: BTreeMap<String, Level>,
    /// Per session, the episode of each resource it has read.
    told: HashMap<String, HashMap<String, u64>>,
    episodes: u64,
    shown: bool,
}

impl State {
    fn apply(&mut self, wanted: &HashSet<String>, readings: Vec<Reading>) {
        self.levels.retain(|k, _| wanted.contains(k));
        for r in readings {
            let (free, min) = (r.free, r.min);
            let l = self.levels.entry(r.key.clone()).or_insert_with(|| Level {
                r: r.clone(),
                low: false,
                warned: 0,
                episode: 0,
            });
            l.r = r;
            let warn = if l.low {
                if free as f64 > min as f64 * RECOVER {
                    l.low = false;
                }
                l.low && l.warned > 0 && free.saturating_mul(2) <= l.warned
            } else {
                l.low = free < min;
                l.low
            };
            if warn {
                self.episodes += 1;
                l.episode = self.episodes;
                l.warned = free;
            }
        }
    }

    fn low(&self) -> Vec<&Reading> {
        self.levels
            .values()
            .filter(|l| l.low)
            .map(|l| &l.r)
            .collect()
    }

    fn due(&mut self, sid: &str, keys: &[String]) -> Option<String> {
        if !self.levels.values().any(|l| l.low) {
            return None;
        }
        let told = self.told.entry(sid.to_owned()).or_default();
        let mut lines = Vec::new();
        for k in keys {
            let Some(l) = self.levels.get(k).filter(|l| l.low) else {
                continue;
            };
            if told.get(k).is_some_and(|e| *e >= l.episode) {
                continue;
            }
            told.insert(k.clone(), l.episode);
            lines.push(format!("- {}", l.r.line()));
        }
        (!lines.is_empty()).then(|| format!("Low resources:\n{}\n{ACTION}", lines.join("\n")))
    }

    pub(crate) fn forget(&mut self, sid: &str) {
        self.told.remove(sid);
    }
}

#[derive(Deserialize)]
struct Fake {
    disk: Option<FakeDisk>,
    memory: Option<FakeMemory>,
}

#[derive(Deserialize)]
struct FakeDisk {
    free: u64,
    total: u64,
    place: Option<String>,
}

#[derive(Deserialize)]
struct FakeMemory {
    available: u64,
    total: u64,
}

fn fake(set: &Settings) -> Option<Fake> {
    let path = set.fake.as_ref().filter(|_| cfg!(debug_assertions))?;
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

#[cfg(unix)]
fn dev_of(p: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(p).ok().map(|m| m.dev())
}

#[cfg(not(unix))]
fn dev_of(_: &Path) -> Option<u64> {
    None
}

/// The statvfs field widths differ between platforms.
#[cfg(unix)]
#[allow(clippy::useless_conversion)]
fn disk(p: &Path) -> Option<(u64, u64)> {
    let s = nix::sys::statvfs::statvfs(p).ok()?;
    let unit = u64::from(s.fragment_size());
    Some((
        u64::from(s.blocks_available()) * unit,
        u64::from(s.blocks()) * unit,
    ))
}

#[cfg(not(unix))]
fn disk(_: &Path) -> Option<(u64, u64)> {
    None
}

/// The highest ancestor of `p` on the same volume.
fn mount(p: &Path) -> String {
    let dev = dev_of(p);
    let mut cur = p;
    while let Some(up) = cur.parent().filter(|u| dev_of(u) == dev) {
        cur = up;
    }
    cur.display().to_string()
}

fn kib(meminfo: &str, key: &str) -> Option<u64> {
    let rest = meminfo.lines().find_map(|l| l.strip_prefix(key))?;
    let kb: u64 = rest
        .trim_start_matches(':')
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    Some(kb * 1024)
}

/// Available and total physical memory.
fn memory() -> Option<(u64, u64)> {
    if cfg!(target_os = "linux") {
        let s = std::fs::read_to_string("/proc/meminfo").ok()?;
        return Some((kib(&s, "MemAvailable")?, kib(&s, "MemTotal")?));
    }
    if cfg!(target_os = "macos") {
        let run = |cmd: &str, args: &[&str]| {
            let out = std::process::Command::new(cmd)
                .args(args)
                .stdin(std::process::Stdio::null())
                .output()
                .ok()
                .filter(|o| o.status.success())?;
            String::from_utf8(out.stdout).ok()
        };
        let total = run("sysctl", &["-n", "hw.memsize"])?.trim().parse().ok()?;
        return Some((vm_stat(&run("vm_stat", &[])?)?, total));
    }
    None
}

/// Free, inactive and speculative pages of `vm_stat` output, in bytes.
fn vm_stat(out: &str) -> Option<u64> {
    let size: u64 = out
        .lines()
        .next()?
        .split("page size of ")
        .nth(1)?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    let pages = |name: &str| -> Option<u64> {
        out.lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))?
            .trim()
            .trim_end_matches('.')
            .parse()
            .ok()
    };
    let n = pages("Pages free")? + pages("Pages inactive")? + pages("Pages speculative")?;
    Some(n * size)
}

fn sample(set: &Settings, dirs: &[PathBuf]) -> (HashSet<String>, Vec<Reading>) {
    let fake = fake(set);
    let mut wanted = HashSet::from([MEMORY.to_owned()]);
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for d in dirs {
        let Some(dev) = dev_of(d) else {
            continue;
        };
        let key = format!("disk:{dev}");
        wanted.insert(key.clone());
        if !seen.insert(dev) {
            continue;
        }
        let (place, got) = match fake.as_ref().and_then(|f| f.disk.as_ref()) {
            Some(f) => (f.place.clone(), Some((f.free, f.total))),
            None => (None, disk(d)),
        };
        if let Some((free, total)) = got {
            out.push(Reading {
                key,
                res: Res::Disk,
                place: place.unwrap_or_else(|| mount(d)),
                free,
                total,
                min: set.disk_min(total),
            });
        }
    }
    let got = match fake.as_ref().and_then(|f| f.memory.as_ref()) {
        Some(f) => Some((f.available, f.total)),
        None => memory(),
    };
    if let Some((free, total)) = got {
        out.push(Reading {
            key: MEMORY.to_owned(),
            res: Res::Memory,
            place: String::new(),
            free,
            total,
            min: set.memory_min(total),
        });
    }
    (wanted, out)
}

impl Kernel {
    /// How often the server samples; `None` when `[resources]` is off.
    pub fn resources_interval(&self) -> Option<Duration> {
        let r = &self.inner.cfg.resources;
        r.enabled.then_some(r.interval)
    }

    /// Reads free space and memory once. A reading that fails is skipped. The
    /// low set goes out as a live `resources.updated` event whenever it is
    /// not empty, and once more when it becomes empty.
    pub async fn resources_tick(&self) {
        if !self.inner.cfg.resources.enabled {
            return;
        }
        let sids: Vec<String> = self
            .runs()
            .iter()
            .filter(|(_, r)| r.task.is_some())
            .map(|(s, _)| s.clone())
            .collect();
        let mut dirs = vec![self.inner.dir.clone()];
        dirs.extend(
            sids.iter()
                .filter_map(|s| self.session(s).ok())
                .map(|s| PathBuf::from(s.directory)),
        );
        let set = self.inner.cfg.resources.clone();
        let Ok((wanted, readings)) = tokio::task::spawn_blocking(move || sample(&set, &dirs)).await
        else {
            return;
        };
        let data = {
            let mut st = self.resource_state();
            st.apply(&wanted, readings);
            let empty = st.low().is_empty();
            if empty && !st.shown {
                return;
            }
            st.shown = !empty;
            low_json(&st)
        };
        self.live("", kind::RESOURCES, data);
    }

    /// The resources that are low now, as the payload of `resources.updated`.
    pub fn resources_low(&self) -> Value {
        low_json(&self.resource_state())
    }

    /// The note a session reads before its next model call: the low
    /// resources it has not read in their current episode.
    pub(crate) fn resource_note_for(&self, sid: &str, dir: &str) -> Option<String> {
        let mut keys = vec![MEMORY.to_owned()];
        keys.extend(
            [self.inner.dir.as_path(), Path::new(dir)]
                .into_iter()
                .filter_map(dev_of)
                .map(|d| format!("disk:{d}")),
        );
        self.resource_state().due(sid, &keys)
    }

    pub(crate) fn resource_state(&self) -> std::sync::MutexGuard<'_, State> {
        self.inner
            .resources
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

fn low_json(st: &State) -> Value {
    let low: Vec<Value> = st
        .low()
        .iter()
        .map(|r| json!({ "kind": r.name(), "text": r.short() }))
        .collect();
    json!({ "low": low })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rd(key: &str, free: u64) -> Reading {
        Reading {
            key: key.into(),
            res: Res::Disk,
            place: "/".into(),
            free,
            total: 1000,
            min: 100,
        }
    }

    fn wanted() -> HashSet<String> {
        HashSet::from(["d".to_owned()])
    }

    #[test]
    fn sizes_and_percentages_parse() {
        assert_eq!("5GiB".parse().ok(), Some(Min::Bytes(5 * GIB)));
        assert_eq!("500MB".parse().ok(), Some(Min::Bytes(500_000_000)));
        assert_eq!(" 1.5 gib ".parse().ok(), Some(Min::Bytes(GIB + GIB / 2)));
        assert_eq!("2048".parse().ok(), Some(Min::Bytes(2048)));
        assert_eq!("5%".parse().ok(), Some(Min::Percent(5.0)));
        assert_eq!("2.5 %".parse().ok(), Some(Min::Percent(2.5)));
        assert_eq!(Min::Percent(10.0).of(1000), 100);
    }

    #[test]
    fn bad_sizes_are_typed_errors() {
        for s in [
            "", "0", "0%", "101%", "-5", "GiB", "5XB", "5 gigs", "%", "1e3", ".",
        ] {
            assert!(matches!(s.parse::<Min>(), Err(Error::Config(_))), "{s}");
        }
    }

    #[test]
    fn defaults_are_10_gib_or_5_percent_and_10_percent_of_ram() {
        let s = Settings::default();
        assert_eq!(s.disk_min(100 * GIB), 5 * GIB);
        assert_eq!(s.disk_min(1000 * GIB), 10 * GIB);
        assert_eq!(s.memory_min(16 * GIB), 16 * GIB / 10);
    }

    #[test]
    fn vm_stat_counts_free_inactive_and_speculative_pages() {
        let out = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages free:                               10.\nPages active:                             99.\nPages inactive:                           20.\nPages speculative:                         5.\n";
        assert_eq!(vm_stat(out), Some(35 * 16384));
        assert_eq!(vm_stat("nothing"), None);
        let info = "MemTotal:       16000 kB\nMemAvailable:    8000 kB\n";
        assert_eq!(kib(info, "MemAvailable"), Some(8000 * 1024));
    }

    #[test]
    fn a_resource_warns_on_entry_on_half_and_on_reentry() {
        let mut st = State::default();
        let keys = ["d".to_owned()];
        st.apply(&wanted(), vec![rd("d", 500)]);
        assert!(st.due("s", &keys).is_none());
        st.apply(&wanted(), vec![rd("d", 90)]);
        assert!(st.due("s", &keys).is_some());
        assert!(st.due("s", &keys).is_none());
        st.apply(&wanted(), vec![rd("d", 60)]);
        assert!(st.due("s", &keys).is_none());
        st.apply(&wanted(), vec![rd("d", 45)]);
        assert!(st.due("s", &keys).is_some());
        st.apply(&wanted(), vec![rd("d", 110)]);
        assert!(st.due("s", &keys).is_none());
        assert_eq!(st.low().len(), 1);
        st.apply(&wanted(), vec![rd("d", 121)]);
        assert!(st.low().is_empty());
        st.apply(&wanted(), vec![rd("d", 99)]);
        assert!(st.due("s", &keys).is_some());
    }
}
