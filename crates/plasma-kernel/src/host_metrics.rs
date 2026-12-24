use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

#[cfg(any(target_os = "linux", target_os = "android", test))]
const KIB: u64 = 1024;

pub(crate) fn total_memory_bytes() -> Option<u64> {
    static TOTAL_MEM: OnceLock<Option<u64>> = OnceLock::new();
    *TOTAL_MEM.get_or_init(detect_total_memory)
}

fn detect_total_memory() -> Option<u64> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        parse_proc_meminfo_total_bytes(&text)
    }
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("/usr/sbin/sysctl")
            .args(["-n", "hw.memsize"])
            .env("LC_ALL", "C")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|&b| b > 0)
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
    {
        None
    }
}

#[cfg(target_os = "macos")]
async fn run_cmd(bin: &str, args: &[&str], limit: Duration) -> Option<String> {
    let fut = tokio::process::Command::new(bin)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(limit, fut).await.ok()?.ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

pub(crate) async fn sample_load_and_ram(timeout: Duration) -> (Option<f64>, Option<u8>) {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let _ = timeout;
        let load_1m = std::fs::read_to_string("/proc/loadavg")
            .ok()
            .and_then(|s| parse_proc_loadavg(&s));
        let ram_pct = std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|s| parse_proc_meminfo_pct(&s));
        (load_1m, ram_pct)
    }
    #[cfg(target_os = "macos")]
    {
        let (sysctl_out, vm_out) = tokio::join!(
            run_cmd("/usr/sbin/sysctl", &["-n", "vm.loadavg"], timeout),
            run_cmd("/usr/bin/vm_stat", &[], timeout),
        );
        let load_1m = sysctl_out.as_deref().and_then(parse_macos_loadavg);
        let ram_pct = total_memory_bytes()
            .and_then(|total| parse_macos_vm_stat_pct(vm_out.as_deref()?, total));
        (load_1m, ram_pct)
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
    {
        let _ = timeout;
        (None, None)
    }
}

pub(crate) async fn sample_pressure(
    prev_cpu: Arc<Mutex<Option<[u64; 8]>>>,
    total_mem_bytes: u64,
    total_cpus: u32,
) -> (Option<u8>, Option<u8>) {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let _ = (total_mem_bytes, total_cpus);
        let mem_pct = std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|s| parse_proc_meminfo_pct(&s));
        let cpu_pct = sample_cpu(&prev_cpu).await;
        (mem_pct, cpu_pct)
    }
    #[cfg(target_os = "macos")]
    {
        const TIMEOUT: Duration = Duration::from_millis(1500);
        let _ = &prev_cpu;
        let (vm_out, ps_out) = tokio::join!(
            run_cmd("/usr/bin/vm_stat", &[], TIMEOUT),
            run_cmd("/bin/ps", &["-A", "-o", "%cpu="], TIMEOUT),
        );
        let mem_pct = vm_out
            .as_deref()
            .and_then(|s| parse_macos_vm_stat_pct(s, total_mem_bytes));
        let cpu_pct = ps_out
            .as_deref()
            .and_then(|s| parse_macos_cpu_pct(s, total_cpus));
        (mem_pct, cpu_pct)
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
    {
        let _ = (prev_cpu, total_mem_bytes, total_cpus);
        (None, None)
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn read_cpu_ticks() -> Option<[u64; 8]> {
    parse_proc_stat_cpu_ticks(&std::fs::read_to_string("/proc/stat").ok()?)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
async fn sample_cpu(prev: &Mutex<Option<[u64; 8]>>) -> Option<u8> {
    const FIRST_INTERVAL: Duration = Duration::from_millis(120);
    let store = |ticks| {
        prev.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .replace(ticks)
    };
    let now = read_cpu_ticks()?;
    let pct = store(now).and_then(|before| linux_cpu_delta(before, now));
    if pct.is_some() {
        return pct;
    }
    tokio::time::sleep(FIRST_INTERVAL).await;
    let after = read_cpu_ticks()?;
    store(after);
    linux_cpu_delta(now, after)
}

#[cfg(any(target_os = "linux", target_os = "android", test))]
fn parse_proc_loadavg(s: &str) -> Option<f64> {
    s.split_whitespace().next()?.parse::<f64>().ok()
}

#[cfg(any(target_os = "linux", target_os = "android", test))]
fn parse_proc_meminfo_total_bytes(s: &str) -> Option<u64> {
    for line in s.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            let kib = rest.split_whitespace().next()?.parse::<u64>().ok()?;
            return kib.checked_mul(KIB).filter(|&b| b > 0);
        }
    }
    None
}

#[cfg(any(target_os = "linux", target_os = "android", test))]
fn parse_proc_meminfo_pct(s: &str) -> Option<u8> {
    let mut total: Option<u64> = None;
    let mut avail: Option<u64> = None;
    for line in s.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total = rest.split_whitespace().next()?.parse::<u64>().ok();
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail = rest.split_whitespace().next()?.parse::<u64>().ok();
        }
        if total.is_some() && avail.is_some() {
            break;
        }
    }
    let total = total.filter(|&t| t > 0)?;
    let avail = avail?.min(total);
    let pct = (total - avail)
        .saturating_mul(100)
        .saturating_add(total / 2)
        / total;
    u8::try_from(pct.min(100)).ok()
}

#[cfg(any(target_os = "linux", target_os = "android", test))]
fn parse_proc_stat_cpu_ticks(output: &str) -> Option<[u64; 8]> {
    let mut fields = output.lines().next()?.split_whitespace();
    if fields.next()? != "cpu" {
        return None;
    }
    let mut ticks = [0; 8];
    for tick in &mut ticks {
        *tick = fields.next()?.parse().ok()?;
    }
    Some(ticks)
}

#[cfg(any(target_os = "linux", target_os = "android", test))]
fn linux_cpu_delta(before: [u64; 8], after: [u64; 8]) -> Option<u8> {
    let mut total = 0_u64;
    let mut idle = 0_u64;
    for (index, (b, a)) in before.into_iter().zip(after).enumerate() {
        let delta = a.checked_sub(b)?;
        total = total.checked_add(delta)?;
        if index == 3 || index == 4 {
            idle = idle.checked_add(delta)?;
        }
    }
    if total == 0 {
        return None;
    }
    let busy = total.checked_sub(idle)?;
    let pct = ((u128::from(busy) * 100 + u128::from(total) / 2) / u128::from(total)).min(100);
    u8::try_from(pct).ok()
}

#[cfg(any(target_os = "macos", test))]
fn parse_macos_loadavg(s: &str) -> Option<f64> {
    s.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())?
        .trim_matches(|c| c == '{' || c == '}' || c == ' ')
        .split_whitespace()
        .next()?
        .parse::<f64>()
        .ok()
}

#[cfg(any(target_os = "macos", test))]
fn parse_macos_vm_stat_pct(s: &str, total_bytes: u64) -> Option<u8> {
    if total_bytes == 0 {
        return None;
    }
    let page_size = s
        .lines()
        .next()?
        .strip_prefix("Mach Virtual Memory Statistics: (page size of ")?
        .strip_suffix(" bytes)")?
        .parse::<u64>()
        .ok()?;
    if !page_size.is_power_of_two() || !(1024..=65536).contains(&page_size) {
        return None;
    }
    let count = |name: &str| {
        s.lines()
            .find_map(|line| line.strip_prefix(name))?
            .trim()
            .strip_suffix('.')?
            .parse::<u64>()
            .ok()
    };
    let to_pct = |used: u128| {
        let pct = ((used.saturating_mul(100) + u128::from(total_bytes) / 2)
            / u128::from(total_bytes))
        .min(100);
        u8::try_from(pct).ok()
    };
    if let (Some(anonymous), Some(wired), Some(compressed)) = (
        count("Anonymous pages:"),
        count("Pages wired down:"),
        count("Pages occupied by compressor:"),
    ) {
        let purgeable = count("Pages purgeable:").unwrap_or(0);
        let app = anonymous.saturating_sub(purgeable);
        let used = u128::from(app.saturating_add(wired).saturating_add(compressed))
            .saturating_mul(u128::from(page_size))
            .min(u128::from(total_bytes));
        return to_pct(used);
    }
    let available = u128::from(
        count("Pages free:")?
            .checked_add(count("Pages inactive:")?)?
            .checked_add(count("Pages speculative:")?)?,
    )
    .saturating_mul(u128::from(page_size));
    to_pct(u128::from(total_bytes).saturating_sub(available))
}

#[cfg(any(target_os = "macos", test))]
fn parse_macos_cpu_pct(s: &str, cpus: u32) -> Option<u8> {
    if cpus == 0 {
        return None;
    }
    let mut sum = 0.0_f64;
    let mut seen = false;
    for token in s.split_whitespace() {
        let v = token.parse::<f64>().ok()?;
        if !v.is_finite() || v < 0.0 {
            return None;
        }
        sum += v;
        seen = true;
    }
    seen.then(|| (sum / f64::from(cpus)).clamp(0.0, 100.0).round() as u8)
}

#[cfg(test)]
mod tests {
    use super::{
        KIB, linux_cpu_delta, parse_macos_cpu_pct, parse_macos_loadavg, parse_macos_vm_stat_pct,
        parse_proc_loadavg, parse_proc_meminfo_pct, parse_proc_meminfo_total_bytes,
        parse_proc_stat_cpu_ticks,
    };

    #[test]
    fn linux_parsers_extract_load_mem_and_cpu() {
        assert_eq!(parse_proc_loadavg("1.42 0.98 0.77 2/512 12345"), Some(1.42));
        let meminfo = "MemTotal:       16000000 kB\nMemFree:         2000000 kB\nMemAvailable:    4000000 kB\n";
        assert_eq!(
            parse_proc_meminfo_total_bytes(meminfo),
            Some(16_000_000 * KIB)
        );
        assert_eq!(parse_proc_meminfo_pct(meminfo), Some(75));
        assert_eq!(
            parse_proc_meminfo_pct("MemTotal: 1000 kB\nMemAvailable: 394 kB\n"),
            Some(61)
        );
        assert_eq!(parse_proc_meminfo_pct("MemTotal: 1000 kB\n"), None);
        let before = [100, 10, 30, 400, 10, 5, 5, 0];
        let after = [120, 10, 40, 460, 20, 5, 5, 0];
        assert_eq!(
            parse_proc_stat_cpu_ticks("cpu 100 10 30 400 10 5 5 0 90 0\ncpu0 1 2 3"),
            Some(before)
        );
        assert_eq!(linux_cpu_delta(before, after), Some(30));
        assert_eq!(linux_cpu_delta(before, before), None);
        assert_eq!(linux_cpu_delta(after, before), None);
    }

    #[test]
    fn macos_parsers_extract_load_vm_and_cpu() {
        assert_eq!(parse_macos_loadavg("{ 2.35 1.90 1.50 }\n"), Some(2.35));
        assert_eq!(parse_macos_cpu_pct("50.0\n150.0\n", 4), Some(50));
        assert_eq!(parse_macos_cpu_pct("900.0\n", 4), Some(100));
        assert_eq!(parse_macos_cpu_pct("", 4), None);
        assert_eq!(parse_macos_cpu_pct("NaN\n", 4), None);
        let activity_monitor = "\
Mach Virtual Memory Statistics: (page size of 16384 bytes)
Anonymous pages:                         250.
Pages purgeable:                          50.
Pages wired down:                        200.
Pages occupied by compressor:            100.
";
        assert_eq!(
            parse_macos_vm_stat_pct(activity_monitor, 1000 * 16384),
            Some(50)
        );
        let fallback = "\
Mach Virtual Memory Statistics: (page size of 16384 bytes)
Pages free:                              200.
Pages inactive:                          200.
Pages speculative:                       100.
";
        assert_eq!(parse_macos_vm_stat_pct(fallback, 1000 * 16384), Some(50));
        assert_eq!(parse_macos_vm_stat_pct(fallback, 0), None);
        assert_eq!(
            parse_macos_vm_stat_pct(
                "Pages wired down: 200.\nAnonymous pages: 200.\nPages occupied by compressor: 100.\n",
                1000 * 16384
            ),
            None
        );
    }
}
