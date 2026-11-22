use std::path::Path;

use plasma_tui_core::SystemStats;

/// Fresh host-wide CPU and RAM usage, plus available bytes on the workspace filesystem.
/// Failed readings are absent; callers must await each sample before starting another.
pub async fn sample(directory: &Path) -> SystemStats {
    #[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
    {
        supported::sample(directory).await
    }
    #[cfg(windows)]
    {
        SystemStats {
            cpu_percent: None,
            memory_percent: None,
            disk_available: fs4::available_space(directory).ok(),
        }
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        windows
    )))]
    {
        let _ = directory;
        SystemStats {
            cpu_percent: None,
            memory_percent: None,
            disk_available: None,
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
mod supported {
    use std::{io, process::Stdio, time::Duration};

    use tokio::{io::AsyncReadExt, process::Command, time::timeout};

    use super::{Path, SystemStats};

    const TIMEOUT: Duration = Duration::from_secs(3);
    const MAX_OUTPUT: u64 = 64 * 1024;

    pub(super) async fn sample(directory: &Path) -> SystemStats {
        let (cpu, memory, disk) = tokio::join!(
            timeout(TIMEOUT, cpu()),
            timeout(TIMEOUT, memory()),
            timeout(TIMEOUT, disk(directory)),
        );
        SystemStats {
            cpu_percent: cpu.ok().flatten(),
            memory_percent: memory.ok().flatten(),
            disk_available: disk.ok().flatten(),
        }
    }

    async fn read_text(reader: impl tokio::io::AsyncRead + Unpin) -> io::Result<String> {
        let mut bytes = Vec::new();
        reader.take(MAX_OUTPUT + 1).read_to_end(&mut bytes).await?;
        if bytes.len() as u64 > MAX_OUTPUT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "system stats output too large",
            ));
        }
        String::from_utf8(bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }

    async fn command(program: &str, args: &[&str], directory: Option<&Path>) -> io::Result<String> {
        let mut command = Command::new(program);
        command
            .args(args)
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        if let Some(directory) = directory {
            command.current_dir(directory);
        }
        let mut child = command.spawn()?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("missing stats stdout"))?;
        let output = read_text(stdout).await?;
        if !child.wait().await?.success() {
            return Err(io::Error::other("system stats command failed"));
        }
        Ok(output)
    }

    async fn disk(directory: &Path) -> Option<u64> {
        // Termux has no `/bin`; its `df` is on PATH under `$PREFIX/bin`.
        let df = if cfg!(target_os = "android") {
            "df"
        } else {
            "/bin/df"
        };
        let output = command(df, &["-Pk", "."], Some(directory)).await.ok()?;
        parse_disk(&output)
    }

    fn parse_disk(output: &str) -> Option<u64> {
        let mut lines = output.lines();
        lines.next()?.strip_prefix("Filesystem")?;
        let mut columns = lines.next()?.split_whitespace();
        columns.next()?;
        let total = columns.next()?.parse::<u64>().ok()?;
        columns.next()?.parse::<u64>().ok()?;
        let available = columns.next()?.parse::<u64>().ok()?;
        columns.next()?.strip_suffix('%')?.parse::<u64>().ok()?;
        columns.next()?;
        if available > total || lines.any(|line| !line.trim().is_empty()) {
            return None;
        }
        available.checked_mul(1024)
    }

    fn percent(used: u64, total: u64) -> Option<u8> {
        if total == 0 || used > total {
            return None;
        }
        u8::try_from((u128::from(used) * 100 + u128::from(total) / 2) / u128::from(total)).ok()
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    async fn cpu() -> Option<u8> {
        let before = read_text(tokio::fs::File::open("/proc/stat").await.ok()?)
            .await
            .ok()?;
        let before = parse_cpu_ticks(&before)?;
        tokio::time::sleep(Duration::from_secs(1)).await;
        let after = read_text(tokio::fs::File::open("/proc/stat").await.ok()?)
            .await
            .ok()?;
        cpu_delta(before, parse_cpu_ticks(&after)?)
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    async fn memory() -> Option<u8> {
        let output = read_text(tokio::fs::File::open("/proc/meminfo").await.ok()?)
            .await
            .ok()?;
        parse_linux_memory(&output)
    }

    #[cfg(any(target_os = "linux", target_os = "android", test))]
    fn parse_cpu_ticks(output: &str) -> Option<[u64; 8]> {
        let mut fields = output.lines().next()?.split_whitespace();
        if fields.next()? != "cpu" {
            return None;
        }
        let mut ticks = [0; 8];
        // Guest counters are already included in user/nice; do not count them again.
        for tick in &mut ticks {
            *tick = fields.next()?.parse().ok()?;
        }
        Some(ticks)
    }

    #[cfg(any(target_os = "linux", target_os = "android", test))]
    fn cpu_delta(before: [u64; 8], after: [u64; 8]) -> Option<u8> {
        let mut total = 0_u64;
        let mut idle = 0_u64;
        for (index, (before, after)) in before.into_iter().zip(after).enumerate() {
            let delta = after.checked_sub(before)?;
            total = total.checked_add(delta)?;
            // I/O wait, like idle, is not CPU execution time.
            if index == 3 || index == 4 {
                idle = idle.checked_add(delta)?;
            }
        }
        percent(total.checked_sub(idle)?, total)
    }

    #[cfg(any(target_os = "linux", target_os = "android", test))]
    fn parse_linux_memory(output: &str) -> Option<u8> {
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

    #[cfg(target_os = "macos")]
    async fn cpu() -> Option<u8> {
        let output = command(
            "/usr/bin/top",
            &["-l", "2", "-s", "1", "-n", "0", "-F", "-R"],
            None,
        )
        .await
        .ok()?;
        parse_top_cpu(&output)
    }

    #[cfg(target_os = "macos")]
    async fn memory() -> Option<u8> {
        let (pages, total) = tokio::join!(
            command("/usr/bin/vm_stat", &[], None),
            command("/usr/sbin/sysctl", &["-n", "hw.memsize"], None),
        );
        parse_macos_memory(&pages.ok()?, &total.ok()?)
    }

    #[cfg(any(target_os = "macos", test))]
    fn parse_top_cpu(output: &str) -> Option<u8> {
        let mut samples = output
            .lines()
            .filter_map(|line| line.strip_prefix("CPU usage: "));
        samples.next()?;
        // Only the second sample measures the requested interval, not time since boot.
        let mut fields = samples.next()?.trim().split(", ");
        if samples.next().is_some() {
            return None;
        }
        let mut value = |suffix| {
            let value = fields
                .next()?
                .strip_suffix(suffix)?
                .trim()
                .parse::<f64>()
                .ok()?;
            (value.is_finite() && (0.0..=100.0).contains(&value)).then_some(value)
        };
        let user = value("% user")?;
        let system = value("% sys")?;
        let idle = value("% idle")?;
        // top's displayed percentages do not always sum to exactly 100.
        if fields.next().is_some() || (user + system + idle - 100.0).abs() > 2.0 {
            return None;
        }
        Some((100.0 - idle).round() as u8)
    }

    #[cfg(any(target_os = "macos", test))]
    fn parse_macos_memory(pages: &str, total: &str) -> Option<u8> {
        let total = total.trim().parse::<u64>().ok()?;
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
        // vm_stat subtracts speculative pages from "Pages free" before printing it.
        let available = count("Pages free:")?
            .checked_add(count("Pages inactive:")?)?
            .checked_add(count("Pages speculative:")?)?
            .checked_mul(page_size)?;
        percent(total.checked_sub(available)?, total)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn linux_cpu_is_an_interval_without_guest_double_counting() {
            let before = [100, 10, 30, 400, 10, 5, 5, 0];
            let after = [120, 10, 40, 460, 20, 5, 5, 0];
            assert_eq!(
                parse_cpu_ticks("cpu 100 10 30 400 10 5 5 0 90 0\ncpu0 1 2 3"),
                Some(before)
            );
            assert_eq!(
                parse_cpu_ticks("cpu 120 10 40 460 20 5 5 0 100 0"),
                Some(after)
            );
            assert_eq!(cpu_delta(before, after), Some(30));
            assert_eq!(cpu_delta(before, before), None);
            assert_eq!(cpu_delta(after, before), None);
            assert_eq!(cpu_delta([0; 8], [u64::MAX; 8]), None);
            assert_eq!(parse_cpu_ticks("cpu0 1 2 3 4 5 6 7 8"), None);
            assert_eq!(parse_cpu_ticks("cpu 1 2 3 4 5 6 7 bad"), None);
            assert_eq!(parse_cpu_ticks("cpu 1 2 3"), None);
        }

        #[test]
        fn linux_memory_uses_available_not_just_free() {
            assert_eq!(
                parse_linux_memory("MemTotal: 1000 kB\nMemFree: 50 kB\nMemAvailable: 400 kB\n"),
                Some(60)
            );
            for output in [
                "MemTotal: 1000 kB\nMemFree: 400 kB",
                "MemTotal: 0 kB\nMemAvailable: 0 kB",
                "MemTotal: 100 kB\nMemAvailable: 200 kB",
                "MemTotal: 100 MB\nMemAvailable: 20 kB",
                "MemTotal: -1 kB\nMemAvailable: 20 kB",
            ] {
                assert_eq!(parse_linux_memory(output), None, "{output}");
            }
        }

        #[test]
        fn macos_cpu_requires_a_valid_second_sample() {
            let first = "CPU usage: 90.0% user, 5.0% sys, 5.0% idle\n";
            assert_eq!(
                parse_top_cpu(&format!(
                    "{first}CPU usage: 3.47% user, 4.11% sys, 92.40% idle \n"
                )),
                Some(8)
            );
            assert_eq!(parse_top_cpu(first), None);
            assert_eq!(
                parse_top_cpu(&format!(
                    "{first}CPU usage: 5.54% user, 5.8% sys, 89.37% idle"
                )),
                Some(11)
            );
            for second in [
                "NaN% user, 5% sys, 95% idle",
                "-1% user, 5% sys, 96% idle",
                "1% user, 5% sys, 101% idle",
                "1% user, 5% sys, 4% idle",
                "broken",
            ] {
                assert_eq!(parse_top_cpu(&format!("{first}CPU usage: {second}")), None);
            }
        }

        #[test]
        fn macos_memory_counts_each_reclaimable_page_once() {
            let pages = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages free: 10.\nPages inactive: 20.\nPages speculative: 5.\nPages purgeable: 2.\n";
            assert_eq!(parse_macos_memory(pages, "1638400\n"), Some(65));
            assert_eq!(parse_macos_memory(pages, "0"), None);
            assert_eq!(parse_macos_memory(pages, "1"), None);
            assert_eq!(
                parse_macos_memory(&pages.replace("16384", "0"), "1638400"),
                None
            );
            assert_eq!(
                parse_macos_memory(&pages.replace("Pages inactive: 20.\n", ""), "1638400"),
                None
            );
            assert_eq!(
                parse_macos_memory(&pages.replace("10.", "18446744073709551615."), "1638400"),
                None
            );
        }

        #[test]
        fn disk_is_available_kib_converted_to_bytes() {
            let header = "Filesystem 1024-blocks Used Available Capacity Mounted on\n";
            assert_eq!(
                parse_disk(&format!(
                    "{header}/dev/disk3s5 1000 600 300 67% /a path with spaces\n"
                )),
                Some(307200)
            );
            assert_eq!(
                parse_disk(&format!("{header}/dev/root 1000 1001 0 101% /\n")),
                Some(0)
            );
            for row in [
                "/dev/root 1000 600 -1 67% /",
                "/dev/root 1000 600 1001 67% /",
                "/dev/root 18446744073709551615 0 18446744073709551615 0% /",
                "/dev/root 1000 600 300 invalid /",
                "/dev/root 1000 600",
            ] {
                assert_eq!(parse_disk(&format!("{header}{row}\n")), None);
            }
            assert_eq!(parse_disk(""), None);
        }

        #[tokio::test]
        async fn reads_are_bounded_and_validate_utf8() {
            assert!(
                read_text(&b"stats"[..])
                    .await
                    .is_ok_and(|text| text == "stats")
            );
            assert!(
                read_text(&[0xff][..])
                    .await
                    .is_err_and(|error| error.kind() == io::ErrorKind::InvalidData)
            );
            let oversized = vec![b'x'; MAX_OUTPUT as usize + 1];
            assert!(
                read_text(oversized.as_slice())
                    .await
                    .is_err_and(|error| error.kind() == io::ErrorKind::InvalidData)
            );
        }

        #[tokio::test]
        async fn command_failures_are_not_readings() {
            assert!(
                command("/bin/df", &["--not-a-valid-option"], None)
                    .await
                    .is_err()
            );
            assert!(disk(Path::new("/dev/null/not-a-directory")).await.is_none());
            assert!(
                timeout(
                    Duration::from_millis(50),
                    command("/bin/sleep", &["10"], None)
                )
                .await
                .is_err()
            );
        }

        #[tokio::test]
        async fn smoke_sample_on_host() {
            let stats = super::super::sample(Path::new(env!("CARGO_MANIFEST_DIR"))).await;
            assert!(
                stats.cpu_percent.is_some_and(|value| value <= 100),
                "{stats:?}"
            );
            assert!(
                stats.memory_percent.is_some_and(|value| value <= 100),
                "{stats:?}"
            );
            assert!(stats.disk_available.is_some(), "{stats:?}");
        }
    }
}
