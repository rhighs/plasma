use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProcessLimits {
    pub memory_bytes: Option<u64>,
    pub cpu_milli: Option<u32>,
    pub max_processes: Option<u32>,
}

impl ProcessLimits {
    pub fn is_empty(self) -> bool {
        self.memory_bytes.is_none() && self.cpu_milli.is_none() && self.max_processes.is_none()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProcessTreeUsage {
    pub memory_bytes: u64,
    pub cpu_milli: u32,
    pub processes: u32,
}

#[derive(Clone, Default)]
pub struct ShellControl {
    pub on_spawn: Option<Arc<dyn Fn(u32) + Send + Sync>>,
    pub limits: Option<ProcessLimits>,
    pub breach: Option<CancellationToken>,
    pub breach_reason: Option<Arc<Mutex<Option<String>>>>,
}

impl ShellControl {
    pub fn take_breach_reason(&self) -> String {
        self.breach_reason
            .as_ref()
            .and_then(|slot| slot.lock().unwrap_or_else(PoisonError::into_inner).clone())
            .unwrap_or_else(|| "command exceeded resource budget".to_owned())
    }
}

pub(crate) struct CgroupLease {
    #[cfg(target_os = "linux")]
    path: std::path::PathBuf,
}

impl CgroupLease {
    #[cfg(target_os = "linux")]
    pub(crate) fn attach(pid: u32, limits: ProcessLimits) -> Option<Self> {
        use std::fs;
        use std::path::PathBuf;
        use std::sync::atomic::{AtomicU64, Ordering};

        static SEQ: AtomicU64 = AtomicU64::new(0);

        if limits.is_empty() {
            return None;
        }
        let raw = fs::read_to_string("/proc/self/cgroup").ok()?;
        let rel = parse_cgroup_v2_path(&raw)?;
        let base = if rel.is_empty() {
            PathBuf::from("/sys/fs/cgroup")
        } else {
            PathBuf::from("/sys/fs/cgroup").join(rel)
        };
        let seq = SEQ.fetch_add(1, Ordering::Relaxed) + 1;
        let leaf = base.join(format!("plasma-cmd-{}-{seq}", std::process::id()));
        fs::create_dir(&leaf).ok()?;
        let ok = (|| -> std::io::Result<()> {
            let mut applied = false;
            if let Some(mem) = limits.memory_bytes
                && fs::write(leaf.join("memory.max"), format!("{mem}\n")).is_ok()
            {
                applied = true;
            }
            if let Some(cpu_milli) = limits.cpu_milli {
                let quota = u64::from(cpu_milli.max(10)) * 100;
                if fs::write(leaf.join("cpu.max"), format!("{quota} 100000\n")).is_ok() {
                    applied = true;
                }
            }
            if let Some(pids) = limits.max_processes
                && fs::write(leaf.join("pids.max"), format!("{pids}\n")).is_ok()
            {
                applied = true;
            }
            if !applied {
                return Err(std::io::Error::other("no cgroup v2 controllers writable"));
            }
            fs::write(leaf.join("cgroup.procs"), format!("{pid}\n"))
        })();
        if ok.is_err() {
            let _ = fs::remove_dir(&leaf);
            return None;
        }
        Some(Self { path: leaf })
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn attach(_pid: u32, _limits: ProcessLimits) -> Option<Self> {
        None
    }
}

#[cfg(target_os = "linux")]
impl Drop for CgroupLease {
    fn drop(&mut self) {
        let _ = std::fs::write(self.path.join("cgroup.kill"), "1\n");
        for _ in 0..5 {
            if std::fs::remove_dir(&self.path).is_ok() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

#[cfg_attr(
    not(any(target_os = "linux", test)),
    expect(
        dead_code,
        reason = "Linux cgroup parser also exercised by unit tests on all targets"
    )
)]
fn parse_cgroup_v2_path(raw: &str) -> Option<&str> {
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("0::") {
            let trimmed = rest.trim().trim_start_matches('/');
            if trimmed.split('/').any(|part| part == "..") {
                return None;
            }
            return Some(trimmed);
        }
    }
    None
}

pub async fn sample_process_groups(pgids: &[u32]) -> HashMap<u32, ProcessTreeUsage> {
    if pgids.is_empty() {
        return HashMap::new();
    }
    let wanted: HashSet<u32> = pgids.iter().copied().collect();
    #[cfg(target_os = "macos")]
    {
        sample_macos_groups(&wanted).await
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        tokio::task::spawn_blocking(move || sample_linux_groups(&wanted))
            .await
            .unwrap_or_default()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "android")))]
    {
        let _ = wanted;
        HashMap::new()
    }
}

#[cfg(target_os = "macos")]
async fn sample_macos_groups(wanted: &HashSet<u32>) -> HashMap<u32, ProcessTreeUsage> {
    use std::process::Stdio;
    use std::time::Duration;
    use tokio::process::Command;

    const TIMEOUT: Duration = Duration::from_secs(1);

    let mut cmd = Command::new("/bin/ps");
    cmd.args(["-axo", "pid=,pgid=,rss=,%cpu="])
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let Ok(Ok(out)) = tokio::time::timeout(TIMEOUT, cmd.output()).await else {
        return HashMap::new();
    };
    if !out.status.success() {
        return HashMap::new();
    }
    parse_macos_ps(&String::from_utf8_lossy(&out.stdout), wanted)
}

#[cfg_attr(
    not(any(target_os = "macos", test)),
    expect(
        dead_code,
        reason = "macOS ps parser also exercised by unit tests on all targets"
    )
)]
fn parse_macos_ps(output: &str, wanted: &HashSet<u32>) -> HashMap<u32, ProcessTreeUsage> {
    let mut map: HashMap<u32, ProcessTreeUsage> = HashMap::new();
    for line in output.lines() {
        let mut parts = line.split_whitespace();
        let Some(_pid) = parts.next().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        let Some(pgid) = parts.next().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        if !wanted.contains(&pgid) {
            continue;
        }
        let rss_kib = parts
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        let cpu_pct = parts
            .next()
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(0.0);
        let entry = map.entry(pgid).or_default();
        entry.memory_bytes = entry
            .memory_bytes
            .saturating_add(rss_kib.saturating_mul(1024));
        let milli = (cpu_pct * 10.0).round().clamp(0.0, f64::from(u32::MAX)) as u32;
        entry.cpu_milli = entry.cpu_milli.saturating_add(milli);
        entry.processes = entry.processes.saturating_add(1);
    }
    map
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn sample_linux_groups(wanted: &HashSet<u32>) -> HashMap<u32, ProcessTreeUsage> {
    use std::sync::OnceLock;
    use std::time::Instant;

    static PREV_TICKS: OnceLock<Mutex<HashMap<u32, (Instant, u64)>>> = OnceLock::new();

    let mut map: HashMap<u32, ProcessTreeUsage> = HashMap::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return map;
    };
    let now = Instant::now();
    let mut seen_pids = HashSet::new();
    let ticks_per_sec = 100_u64;
    let mut prev = PREV_TICKS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid_str) = name.to_str() else {
            continue;
        };
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        let proc_dir = entry.path();
        let Ok(stat) = std::fs::read_to_string(proc_dir.join("stat")) else {
            continue;
        };
        let Some((pgid, ticks)) = parse_linux_stat_pgid_and_ticks(&stat) else {
            continue;
        };
        if !wanted.contains(&pgid) {
            continue;
        }
        seen_pids.insert(pid);
        let cpu_milli = prev
            .insert(pid, (now, ticks))
            .and_then(|(then, old_ticks)| {
                let dt = now.saturating_duration_since(then).as_secs_f64();
                if dt < 0.05 || ticks < old_ticks {
                    return None;
                }
                let cores = (ticks - old_ticks) as f64 / (dt * ticks_per_sec as f64);
                Some((cores * 1000.0).round().clamp(0.0, f64::from(u32::MAX)) as u32)
            })
            .unwrap_or(0);
        let rss_bytes = std::fs::read_to_string(proc_dir.join("status"))
            .ok()
            .and_then(|status| parse_linux_status_rss(&status))
            .unwrap_or(0);
        let acc = map.entry(pgid).or_default();
        acc.memory_bytes = acc.memory_bytes.saturating_add(rss_bytes);
        acc.cpu_milli = acc.cpu_milli.saturating_add(cpu_milli);
        acc.processes = acc.processes.saturating_add(1);
    }
    prev.retain(|pid, _| seen_pids.contains(pid));
    map
}

#[cfg_attr(
    not(any(target_os = "linux", target_os = "android", test)),
    expect(
        dead_code,
        reason = "Linux /proc parser also exercised by unit tests on all targets"
    )
)]
fn parse_linux_stat_pgid_and_ticks(stat: &str) -> Option<(u32, u64)> {
    let after_comm = stat.rsplit_once(')')?.1;
    let fields: Vec<&str> = after_comm.split_whitespace().collect();
    let pgid = fields.get(2)?.parse::<u32>().ok()?;
    let utime = fields
        .get(11)
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let stime = fields
        .get(12)
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    Some((pgid, utime.saturating_add(stime)))
}

#[cfg_attr(
    not(any(target_os = "linux", target_os = "android", test)),
    expect(
        dead_code,
        reason = "Linux /proc parser also exercised by unit tests on all targets"
    )
)]
fn parse_linux_status_rss(status: &str) -> Option<u64> {
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kib = rest.split_whitespace().next()?.parse::<u64>().ok()?;
            return Some(kib.saturating_mul(1024));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cgroup_v2_relative_path_and_rejects_traversal() {
        assert_eq!(
            parse_cgroup_v2_path("0::/user.slice/user-1000.slice/session-1.scope\n"),
            Some("user.slice/user-1000.slice/session-1.scope")
        );
        assert_eq!(parse_cgroup_v2_path("0::/\n"), Some(""));
        assert_eq!(parse_cgroup_v2_path("0::/../escape\n"), None);
        assert_eq!(parse_cgroup_v2_path("1:name=systemd:/foo\n"), None);
    }

    #[test]
    fn parses_macos_ps_and_aggregates_process_groups() {
        let wanted: HashSet<u32> = [100, 200].into_iter().collect();
        let out = "\
  100   100  10240   25.5
  101   100  20480   74.5
  150   150  99999   99.0
  200   200   4096    0.0
";
        let got = parse_macos_ps(out, &wanted);
        assert_eq!(
            got.get(&100),
            Some(&ProcessTreeUsage {
                memory_bytes: (10240 + 20480) * 1024,
                cpu_milli: 255 + 745,
                processes: 2,
            })
        );
        assert_eq!(
            got.get(&200),
            Some(&ProcessTreeUsage {
                memory_bytes: 4096 * 1024,
                cpu_milli: 0,
                processes: 1,
            })
        );
        assert!(!got.contains_key(&150));
    }

    #[test]
    fn parses_linux_proc_stat_with_parens_in_comm_and_vmrss() {
        let stat = "1234 (cargo (build)) S 1200 1234 1200 0 -1 4194304 0 0 0 0 150 50 0 0";
        assert_eq!(parse_linux_stat_pgid_and_ticks(stat), Some((1234, 200)));
        let status = "Name:\tcargo\nVmPeak:\t100000 kB\nVmRSS:\t  20480 kB\n";
        assert_eq!(parse_linux_status_rss(status), Some(20480 * 1024));
    }
}
