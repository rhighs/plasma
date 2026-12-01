//! Fast, low-overhead host CPU, RAM, and workspace disk sampling for the TUI status bar.
//!
//! - Disk capacity uses `rustix::fs::statvfs` on Unix (zero subprocesses, sub-millisecond).
//! - Linux and Android/Termux read `/proc/stat` and `/proc/meminfo` directly in-process
//!   (zero subprocesses; stateful tick deltas avoid sleeping after the initial prime).
//! - macOS caches `hw.memsize` and `hw.logicalcpu` once per process and samples
//!   `vm_stat` (~6 ms, Activity-Monitor-style active/wired/compressed accounting) plus
//!   `ps -A -o %cpu=` (~17 ms, avoiding `top -l 2 -s 1`'s >1.5 s CPU spike).

use std::path::Path;

use plasma_tui_core::SystemStats;

/// Stateful host metrics sampler so rolling CPU deltas avoid repeated sleeps.
#[derive(Debug, Default)]
pub struct Sampler {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    prev_cpu: Option<[u64; 8]>,
}

impl Sampler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sample host CPU%, RAM%, and workspace filesystem capacity for `directory`.
    pub async fn sample(&mut self, directory: &Path) -> SystemStats {
        let (disk_available, disk_total) = disk(directory);
        let (cpu_percent, memory_percent) = self.cpu_and_memory().await;
        SystemStats {
            cpu_percent,
            memory_percent,
            disk_available,
            disk_total,
        }
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    async fn cpu_and_memory(&mut self) -> (Option<u8>, Option<u8>) {
        let cpu = linux::cpu(&mut self.prev_cpu).await;
        let mem = linux::memory().await;
        (cpu, mem)
    }

    #[cfg(target_os = "macos")]
    async fn cpu_and_memory(&mut self) -> (Option<u8>, Option<u8>) {
        macos::cpu_and_memory().await
    }

    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
    async fn cpu_and_memory(&mut self) -> (Option<u8>, Option<u8>) {
        (None, None)
    }
}

#[cfg(unix)]
fn disk(directory: &Path) -> (Option<u64>, Option<u64>) {
    let Ok(stat) = rustix::fs::statvfs(directory) else {
        return (None, None);
    };
    statvfs_bytes(stat.f_frsize, stat.f_bsize, stat.f_bavail, stat.f_blocks)
}

#[cfg(not(unix))]
fn disk(_directory: &Path) -> (Option<u64>, Option<u64>) {
    (None, None)
}

fn statvfs_bytes(frsize: u64, bsize: u64, bavail: u64, blocks: u64) -> (Option<u64>, Option<u64>) {
    let unit = if frsize > 0 { frsize } else { bsize };
    if unit == 0 {
        return (None, None);
    }
    let avail = bavail.checked_mul(unit);
    let total = blocks.checked_mul(unit).filter(|bytes| *bytes > 0);
    let avail = match (avail, total) {
        (Some(a), Some(t)) if a <= t => Some(a),
        (Some(a), None) => Some(a),
        _ => None,
    };
    (avail, total)
}

#[cfg(any(target_os = "linux", target_os = "android", target_os = "macos", test))]
fn percent(used: u64, total: u64) -> Option<u8> {
    if total == 0 || used > total {
        return None;
    }
    u8::try_from((u128::from(used) * 100 + u128::from(total) / 2) / u128::from(total)).ok()
}

#[cfg(any(target_os = "linux", target_os = "android", test))]
mod linux {
    use super::percent;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    use std::time::Duration;

    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub(super) async fn cpu(prev: &mut Option<[u64; 8]>) -> Option<u8> {
        let first_text = tokio::fs::read_to_string("/proc/stat").await.ok()?;
        let current = parse_cpu_ticks(&first_text)?;
        if let Some(before) = *prev {
            *prev = Some(current);
            if let Some(pct) = cpu_delta(before, current) {
                return Some(pct);
            }
        }
        // First sample (or counter stall): brief 120 ms interval so CPU% shows immediately.
        tokio::time::sleep(Duration::from_millis(120)).await;
        let second_text = tokio::fs::read_to_string("/proc/stat").await.ok()?;
        let after = parse_cpu_ticks(&second_text)?;
        *prev = Some(after);
        cpu_delta(current, after)
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub(super) async fn memory() -> Option<u8> {
        let text = tokio::fs::read_to_string("/proc/meminfo").await.ok()?;
        parse_linux_memory(&text)
    }

    pub(super) fn parse_cpu_ticks(output: &str) -> Option<[u64; 8]> {
        let mut fields = output.lines().next()?.split_whitespace();
        if fields.next()? != "cpu" {
            return None;
        }
        let mut ticks = [0; 8];
        // Guest counters are already included in user/nice; do not double-count them.
        for tick in &mut ticks {
            *tick = fields.next()?.parse().ok()?;
        }
        Some(ticks)
    }

    pub(super) fn cpu_delta(before: [u64; 8], after: [u64; 8]) -> Option<u8> {
        let mut total = 0_u64;
        let mut idle = 0_u64;
        for (index, (before, after)) in before.into_iter().zip(after).enumerate() {
            let delta = after.checked_sub(before)?;
            total = total.checked_add(delta)?;
            // I/O wait (index 4), like idle (index 3), is not CPU execution time.
            if index == 3 || index == 4 {
                idle = idle.checked_add(delta)?;
            }
        }
        percent(total.checked_sub(idle)?, total)
    }

    pub(super) fn parse_linux_memory(output: &str) -> Option<u8> {
        let kib = |name| {
            let mut fields = output
                .lines()
                .find_map(|line| line.strip_prefix(name))?
                .split_whitespace();
            let value = fields.next()?.parse::<u64>().ok()?;
            if fields.next()? != "kB" || fields.next().is_some() {
                return None;
            }
            Some(value)
        };
        let total = kib("MemTotal:")?;
        let available = kib("MemAvailable:")?;
        percent(total.checked_sub(available)?, total)
    }
}

#[cfg(any(target_os = "macos", test))]
mod macos {
    use super::percent;
    #[cfg(target_os = "macos")]
    use std::{io, process::Stdio, sync::OnceLock, time::Duration};
    #[cfg(target_os = "macos")]
    use tokio::{io::AsyncReadExt, process::Command, time::timeout};

    #[cfg(target_os = "macos")]
    const TIMEOUT: Duration = Duration::from_secs(2);
    #[cfg(target_os = "macos")]
    const MAX_OUTPUT: u64 = 256 * 1024;

    #[cfg(target_os = "macos")]
    #[derive(Clone, Copy)]
    struct Hardware {
        mem_bytes: u64,
        logical_cpus: u32,
    }

    #[cfg(target_os = "macos")]
    static HARDWARE: OnceLock<Hardware> = OnceLock::new();

    #[cfg(target_os = "macos")]
    async fn hardware() -> Option<Hardware> {
        if let Some(hw) = HARDWARE.get().copied() {
            return Some(hw);
        }
        let out = timeout(
            TIMEOUT,
            command("/usr/sbin/sysctl", &["-n", "hw.memsize", "hw.logicalcpu"]),
        )
        .await
        .ok()?
        .ok()?;
        let (mem_bytes, logical_cpus) = parse_sysctl_hardware(&out)?;
        let hw = Hardware {
            mem_bytes,
            logical_cpus,
        };
        let _ = HARDWARE.set(hw);
        Some(hw)
    }

    #[cfg(target_os = "macos")]
    async fn command(program: &str, args: &[&str]) -> io::Result<String> {
        let mut command = Command::new(program);
        command
            .args(args)
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let mut child = command.spawn()?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("missing stats stdout"))?;
        let mut bytes = Vec::new();
        stdout.take(MAX_OUTPUT + 1).read_to_end(&mut bytes).await?;
        if bytes.len() as u64 > MAX_OUTPUT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "system stats output too large",
            ));
        }
        let status = child.wait().await?;
        if !status.success() {
            return Err(io::Error::other("system stats command failed"));
        }
        String::from_utf8(bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }

    #[cfg(target_os = "macos")]
    pub(super) async fn cpu_and_memory() -> (Option<u8>, Option<u8>) {
        let Some(hw) = hardware().await else {
            return (None, None);
        };
        let (ps_out, vm_out) = tokio::join!(
            timeout(TIMEOUT, command("/bin/ps", &["-A", "-o", "%cpu="])),
            timeout(TIMEOUT, command("/usr/bin/vm_stat", &[])),
        );
        let cpu = ps_out
            .ok()
            .and_then(Result::ok)
            .and_then(|out| parse_ps_cpu(&out, hw.logical_cpus));
        let mem = vm_out
            .ok()
            .and_then(Result::ok)
            .and_then(|out| parse_macos_memory(&out, hw.mem_bytes));
        (cpu, mem)
    }

    pub(super) fn parse_sysctl_hardware(output: &str) -> Option<(u64, u32)> {
        let mut lines = output.lines().map(str::trim).filter(|l| !l.is_empty());
        let mem_bytes = lines.next()?.parse::<u64>().ok().filter(|v| *v > 0)?;
        let logical_cpus = lines.next()?.parse::<u32>().ok().filter(|v| *v > 0)?;
        Some((mem_bytes, logical_cpus))
    }

    pub(super) fn parse_ps_cpu(output: &str, logical_cpus: u32) -> Option<u8> {
        if logical_cpus == 0 {
            return None;
        }
        let mut sum = 0.0_f64;
        let mut seen = false;
        for token in output.split_whitespace() {
            let value = token.parse::<f64>().ok()?;
            if !value.is_finite() || value < 0.0 {
                return None;
            }
            sum += value;
            seen = true;
        }
        if !seen {
            return None;
        }
        let pct = (sum / f64::from(logical_cpus)).clamp(0.0, 100.0).round() as u8;
        Some(pct)
    }

    /// Parse macOS `vm_stat` into a RAM usage percentage aligned with Activity
    /// Monitor's Memory Used (`(anonymous - purgeable) + wired + compressed`),
    /// falling back to `total - (free + inactive + speculative)` when needed.
    pub(super) fn parse_macos_memory(pages: &str, total_bytes: u64) -> Option<u8> {
        if total_bytes == 0 {
            return None;
        }
        let page_size = pages
            .lines()
            .next()?
            .strip_prefix("Mach Virtual Memory Statistics: (page size of ")?
            .strip_suffix(" bytes)")?
            .parse::<u64>()
            .ok()?;
        if !page_size.is_power_of_two() || !(1024..=65536).contains(&page_size) {
            return None;
        }
        let count = |name| {
            pages
                .lines()
                .find_map(|line| line.strip_prefix(name))?
                .trim()
                .strip_suffix('.')?
                .parse::<u64>()
                .ok()
        };
        if let (Some(anonymous), Some(wired), Some(compressed)) = (
            count("Anonymous pages:"),
            count("Pages wired down:"),
            count("Pages occupied by compressor:"),
        ) {
            let purgeable = count("Pages purgeable:").unwrap_or(0);
            let app = anonymous.saturating_sub(purgeable);
            let used_bytes = app
                .checked_add(wired)?
                .checked_add(compressed)?
                .checked_mul(page_size)?
                .min(total_bytes);
            return percent(used_bytes, total_bytes);
        }
        // Fallback for older/minimal vm_stat output without anonymous/compressor rows.
        let available = count("Pages free:")?
            .checked_add(count("Pages inactive:")?)?
            .checked_add(count("Pages speculative:")?)?
            .checked_mul(page_size)?;
        percent(total_bytes.checked_sub(available)?, total_bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statvfs_bytes_prefers_frsize_and_rejects_invalid_readings() {
        assert_eq!(
            statvfs_bytes(4096, 8192, 1000, 4000),
            (Some(4_096_000), Some(16_384_000))
        );
        assert_eq!(
            statvfs_bytes(0, 4096, 100, 200),
            (Some(409_600), Some(819_200))
        );
        assert_eq!(statvfs_bytes(0, 0, 100, 200), (None, None));
        assert_eq!(statvfs_bytes(4096, 4096, 300, 200), (None, Some(819_200)));
    }

    #[test]
    fn linux_cpu_and_memory_parsers_handle_intervals_and_boundaries() {
        let before = [100, 10, 30, 400, 10, 5, 5, 0];
        let after = [120, 10, 40, 460, 20, 5, 5, 0];
        assert_eq!(
            linux::parse_cpu_ticks("cpu 100 10 30 400 10 5 5 0 90 0\ncpu0 1 2 3"),
            Some(before)
        );
        assert_eq!(linux::cpu_delta(before, after), Some(30));
        assert_eq!(linux::cpu_delta(before, before), None);
        assert_eq!(linux::cpu_delta(after, before), None);
        assert_eq!(
            linux::parse_linux_memory("MemTotal: 1000 kB\nMemFree: 50 kB\nMemAvailable: 400 kB\n"),
            Some(60)
        );
        assert_eq!(
            linux::parse_linux_memory("MemTotal: 100 kB\nMemAvailable: 200 kB\n"),
            None
        );
    }

    #[test]
    fn macos_parsers_match_activity_monitor_and_ps_cpu() {
        assert_eq!(
            macos::parse_sysctl_hardware("17179869184\n10\n"),
            Some((17_179_869_184, 10))
        );
        assert_eq!(macos::parse_sysctl_hardware("0\n10\n"), None);

        assert_eq!(macos::parse_ps_cpu(" 12.5\n 27.5\n 0.0\n", 4), Some(10));
        assert_eq!(macos::parse_ps_cpu(" 900.0\n", 4), Some(100));
        assert_eq!(macos::parse_ps_cpu("", 4), None);
        assert_eq!(macos::parse_ps_cpu("NaN\n", 4), None);

        // Activity Monitor style: (anonymous - purgeable) + wired + compressed
        let modern = "\
Mach Virtual Memory Statistics: (page size of 16384 bytes)\n\
Pages free:                                100.\n\
Pages active:                              200.\n\
Pages inactive:                            300.\n\
Pages speculative:                          10.\n\
Pages wired down:                          200.\n\
Pages purgeable:                            20.\n\
Anonymous pages:                           320.\n\
Pages occupied by compressor:              100.\n";
        // used = (320 - 20) + 200 + 100 = 600 pages out of 1000 pages = 60%
        assert_eq!(macos::parse_macos_memory(modern, 1000 * 16384), Some(60));

        // Minimal fallback without anonymous/compressor lines:
        let fallback = "\
Mach Virtual Memory Statistics: (page size of 16384 bytes)\n\
Pages free: 10.\n\
Pages inactive: 20.\n\
Pages speculative: 5.\n";
        assert_eq!(macos::parse_macos_memory(fallback, 100 * 16384), Some(65));
        assert_eq!(macos::parse_macos_memory(fallback, 0), None);
    }

    #[cfg(unix)]
    #[test]
    fn disk_reads_real_tempdir_capacity() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let (avail, total) = disk(dir.path());
        assert!(avail.is_some());
        assert!(total.is_some());
        assert!(avail <= total);
        Ok(())
    }
}
