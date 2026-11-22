//! Low disk and memory warnings. The server samples free space on the data
//! dir's volume and on the volume of each running session's directory, and
//! available memory. A resource that falls below its threshold is low until it
//! recovers past `RECOVER` times the threshold. Each session reads the
//! warning once per episode before its next model call, as a synthetic user
//! message recorded in its log, so history and replay carry it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::Ordering;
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
                "`{s}` is not a size with a unit such as 5GiB or 500MB, or a percentage such as 5%"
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
            "b" => 1,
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

/// Resource monitor configuration.
#[derive(Debug, Clone)]
pub struct Settings {
    /// Whether the monitor runs.
    pub enabled: bool,
    /// Free space that makes a volume low; 10 GiB or 5% of it, whichever is smaller.
    pub disk: Option<Min>,
    /// Available memory that makes it low; 10% of physical memory.
    pub memory: Option<Min>,
    /// How often the readings are taken.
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
    /// Takes new readings; `wanted` drops the levels no longer watched.
    fn apply(&mut self, wanted: Option<&HashSet<String>>, readings: Vec<Reading>) {
        if let Some(w) = wanted {
            self.levels.retain(|k, _| w.contains(k));
        }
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

    fn any_low(&self) -> bool {
        self.levels.values().any(|l| l.low)
    }

    /// Takes the notes a session's log holds, oldest first: a resource still
    /// low whose last note reported at most twice what is free now stays told.
    fn restore(&mut self, sid: &str, prior: &[(String, u64)]) {
        let told = self.told.entry(sid.to_owned()).or_default();
        let last: HashMap<&str, u64> = prior.iter().map(|(k, f)| (k.as_str(), *f)).collect();
        for (k, w) in last {
            let Some(l) = self.levels.get_mut(k).filter(|l| l.low) else {
                continue;
            };
            if l.r.free.saturating_mul(2) > w {
                told.insert(k.to_owned(), l.episode);
                l.warned = l.warned.max(w);
            }
        }
    }

    fn seen(&self, sid: &str) -> bool {
        self.told.contains_key(sid)
    }

    fn due(&mut self, sid: &str, keys: &[String]) -> Option<(String, Vec<(String, u64)>)> {
        if !self.any_low() {
            return None;
        }
        let told = self.told.entry(sid.to_owned()).or_default();
        let mut lines = Vec::new();
        let mut facts = Vec::new();
        for k in keys {
            let Some(l) = self.levels.get(k).filter(|l| l.low) else {
                continue;
            };
            if told.get(k).is_some_and(|e| *e >= l.episode) {
                continue;
            }
            told.insert(k.clone(), l.episode);
            lines.push(format!("- {}", l.r.line()));
            facts.push((k.clone(), l.r.free));
        }
        (!lines.is_empty()).then(|| {
            (
                format!("Low resources:\n{}\n{ACTION}", lines.join("\n")),
                facts,
            )
        })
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
#[expect(
    clippy::useless_conversion,
    reason = "statvfs field widths differ by platform"
)]
fn disk(p: &Path) -> Option<(u64, u64)> {
    let s = nix::sys::statvfs::statvfs(p).ok()?;
    let unit = u64::from(s.fragment_size());
    Some((
        u64::from(s.blocks_available()) * unit,
        u64::from(s.blocks()) * unit,
    ))
}

#[cfg(windows)]
fn disk(p: &Path) -> Option<(u64, u64)> {
    Some((fs4::available_space(p).ok()?, fs4::total_space(p).ok()?))
}

#[cfg(not(any(unix, windows)))]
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

/// One reading per distinct volume of `dirs`, and the keys of every volume.
fn disks(set: &Settings, dirs: &[PathBuf]) -> (HashSet<String>, Vec<Reading>) {
    let fake = fake(set);
    let mut wanted = HashSet::new();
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
    (wanted, out)
}

fn sample(set: &Settings, dirs: &[PathBuf]) -> (HashSet<String>, Vec<Reading>) {
    let (mut wanted, mut out) = disks(set, dirs);
    wanted.insert(MEMORY.to_owned());
    let got = match fake(set).as_ref().and_then(|f| f.memory.as_ref()) {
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

    /// Reads free space and memory once. A reading that fails is skipped.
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
        self.settle_resources(Some(&wanted), readings);
    }

    /// Reads the volumes of the data dir and of `dir` that no reading covers
    /// yet, so a session on a new volume is told at its first step instead of
    /// after the next tick. Once per turn; a known volume costs two `stat`
    /// calls and a lock.
    pub(crate) async fn resources_sight(&self, dir: &str) {
        let set = &self.inner.cfg.resources;
        if !set.enabled {
            return;
        }
        let dirs = [self.inner.dir.clone(), PathBuf::from(dir)];
        let unknown: Vec<PathBuf> = {
            let st = self.resource_state();
            dirs.into_iter()
                .filter(|d| {
                    dev_of(d).is_some_and(|v| !st.levels.contains_key(&format!("disk:{v}")))
                })
                .collect()
        };
        if unknown.is_empty() {
            return;
        }
        let set = set.clone();
        if let Ok((_, readings)) = tokio::task::spawn_blocking(move || disks(&set, &unknown)).await
        {
            self.settle_resources(None, readings);
        }
    }

    /// Applies readings, keeps the flag the per-step check reads, and sends
    /// the low set live whenever it is not empty, and once more when it
    /// becomes empty.
    fn settle_resources(&self, wanted: Option<&HashSet<String>>, readings: Vec<Reading>) {
        let data = {
            let mut st = self.resource_state();
            st.apply(wanted, readings);
            let low = st.any_low();
            self.inner.resource_low.store(low, Ordering::Release);
            if !low && !st.shown {
                return;
            }
            st.shown = low;
            low_json(&st)
        };
        self.live("", kind::RESOURCES, data);
    }

    /// The resources that are low now, as the payload of `resources.updated`.
    pub fn resources_low(&self) -> Value {
        low_json(&self.resource_state())
    }

    /// Whether any resource is low: one atomic load, no lock.
    pub(crate) fn resources_alert(&self) -> bool {
        self.inner.resource_low.load(Ordering::Acquire)
    }

    /// Learns what a session's log says it was already told, once per
    /// session after a restart, so the same episode is not noted again.
    pub(crate) async fn resources_restore(&self, sid: &str) {
        if self.resource_state().seen(sid) {
            return;
        }
        let id = sid.to_owned();
        let Ok(evs) = self
            .query(move |r| Ok(r.aggregate_of(&id, &[kind::RESOURCES_NOTED])?))
            .await
        else {
            return;
        };
        let prior: Vec<(String, u64)> = evs
            .iter()
            .filter_map(|e| e.data.get("notes")?.as_array())
            .flatten()
            .filter_map(|n| Some((n.get("key")?.as_str()?.to_owned(), n.get("free")?.as_u64()?)))
            .collect();
        self.resource_state().restore(sid, &prior);
    }

    /// The note a session reads before its next model call: the low
    /// resources it has not read in their current episode, as text and as the
    /// `(key, free)` facts the log keeps.
    pub(crate) fn resource_note_for(
        &self,
        sid: &str,
        dir: &str,
    ) -> Option<(String, Vec<(String, u64)>)> {
        if !self.resources_alert() {
            return None;
        }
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
        assert_eq!("2048 B".parse().ok(), Some(Min::Bytes(2048)));
        assert_eq!("3kib".parse().ok(), Some(Min::Bytes(3072)));
        assert_eq!("5%".parse().ok(), Some(Min::Percent(5.0)));
        assert_eq!("2.5 %".parse().ok(), Some(Min::Percent(2.5)));
        assert_eq!(Min::Percent(10.0).of(1000), 100);
    }

    #[test]
    fn bad_sizes_are_typed_errors() {
        for s in [
            "", "0", "5", "2048", "1.5", "0%", "101%", "-5", "GiB", "5XB", "5 gigs", "%", "1e3",
            ".",
        ] {
            assert!(matches!(s.parse::<Min>(), Err(Error::Config(_))), "{s}");
        }
    }

    #[tokio::test]
    async fn nothing_low_means_no_lock_io_or_allocation_per_step() -> Result<()> {
        let dir = tempfile::tempdir().map_err(|e| Error::Config(e.to_string()))?;
        let cfg = crate::Config::new(Vec::new(), dir.path().join("cred"));
        let k = Kernel::open(dir.path(), cfg)?;
        let guard = k.resource_state();
        let (tx, rx) = std::sync::mpsc::channel();
        let k2 = k.clone();
        let h = std::thread::spawn(move || {
            let _ = tx.send(k2.resource_note_for("s", "/tmp"));
        });
        let got = rx.recv_timeout(Duration::from_secs(2));
        drop(guard);
        let _ = h.join();
        assert_eq!(got, Ok(None));
        k.shutdown().await;
        Ok(())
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
        st.apply(Some(&wanted()), vec![rd("d", 500)]);
        assert!(st.due("s", &keys).is_none());
        st.apply(Some(&wanted()), vec![rd("d", 90)]);
        assert!(st.due("s", &keys).is_some());
        assert!(st.due("s", &keys).is_none());
        st.apply(Some(&wanted()), vec![rd("d", 60)]);
        assert!(st.due("s", &keys).is_none());
        st.apply(Some(&wanted()), vec![rd("d", 45)]);
        assert!(st.due("s", &keys).is_some());
        st.apply(Some(&wanted()), vec![rd("d", 110)]);
        assert!(st.due("s", &keys).is_none());
        assert_eq!(st.low().len(), 1);
        st.apply(Some(&wanted()), vec![rd("d", 121)]);
        assert!(st.low().is_empty());
        st.apply(Some(&wanted()), vec![rd("d", 99)]);
        assert!(st.due("s", &keys).is_some());
    }
}
