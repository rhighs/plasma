//! Per-turn ephemeral runtime stats injected at the tail of `ModelRequest.messages`
//! so the model sees its own model, context fill, host resources, subagents, and
//! available models without ever invalidating the cached prefix or persisting bloat.

use std::fmt::Write as _;
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use plasma_provider::{Message, Part, Role};

use crate::{Kernel, Resolved, history, now, prompt};

const HOST_CACHE_TTL: Duration = Duration::from_secs(5);
const MAX_LISTED_MODELS: usize = 20;

#[derive(Debug, Clone, Copy, Default)]
struct CpuRam {
    load_1m: Option<f64>,
    ram_pct: Option<u8>,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct HostStats {
    pub load_1m: Option<f64>,
    pub ram_pct: Option<u8>,
    pub disk_free_gb: Option<u64>,
}

static HOST_CACHE: Mutex<Option<(Instant, CpuRam)>> = Mutex::new(None);

/// Tracks how `<plasma-state .../>` was ephemerally attached to the last message
/// of a `ModelRequest`, so it can be reverted before `compact_after` inspects `req`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StatePatch {
    None,
    PushedPart,
    AppendedToolOutput(usize),
}

/// Attaches `state_line` ephemerally to the very last message of `messages` when it
/// is a `User` message, preserving prior messages (KV cache) and avoiding adding
/// text to tool-result-only user messages (which OpenAI wires treat as a new user
/// turn boundary and would strip in-turn reasoning).
pub(crate) fn attach(messages: &mut [Message], state_line: &str) -> StatePatch {
    let Some(last) = messages.last_mut().filter(|m| m.role == Role::User) else {
        return StatePatch::None;
    };
    let has_text = last.parts.iter().any(|p| matches!(p, Part::Text(_)));
    if !has_text && let Some(Part::ToolResult { output, .. }) = last.parts.last_mut() {
        let orig = output.len();
        if !output.is_empty() {
            output.push('\n');
        }
        output.push_str(state_line);
        return StatePatch::AppendedToolOutput(orig);
    }
    last.parts.push(Part::Text(state_line.to_owned()));
    StatePatch::PushedPart
}

/// Reverts a previous [`attach`] call on the same `messages` slice.
pub(crate) fn detach(messages: &mut [Message], patch: StatePatch) {
    let Some(last) = messages.last_mut() else {
        return;
    };
    match patch {
        StatePatch::None => {}
        StatePatch::PushedPart => {
            last.parts.pop();
        }
        StatePatch::AppendedToolOutput(orig) => {
            if let Some(Part::ToolResult { output, .. }) = last.parts.last_mut() {
                output.truncate(orig);
            }
        }
    }
}

pub(crate) async fn sample_host(dir: &Path) -> HostStats {
    let cached = {
        let guard = HOST_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        guard.and_then(|(at, stats)| (at.elapsed() < HOST_CACHE_TTL).then_some(stats))
    };
    let cpu_ram = match cached {
        Some(stats) => stats,
        None => {
            let stats = sample_cpu_ram().await;
            let mut guard = HOST_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
            *guard = Some((Instant::now(), stats));
            stats
        }
    };
    HostStats {
        load_1m: cpu_ram.load_1m,
        ram_pct: cpu_ram.ram_pct,
        disk_free_gb: sample_disk_free_gb(dir),
    }
}

#[cfg(unix)]
fn sample_disk_free_gb(dir: &Path) -> Option<u64> {
    let st = rustix::fs::statvfs(dir).ok()?;
    let block = if st.f_frsize > 0 {
        st.f_frsize
    } else {
        st.f_bsize
    };
    let bytes = u128::from(st.f_bavail).checked_mul(u128::from(block))?;
    u64::try_from(bytes / (1024 * 1024 * 1024)).ok()
}

#[cfg(not(unix))]
fn sample_disk_free_gb(_dir: &Path) -> Option<u64> {
    None
}

#[cfg(any(target_os = "linux", target_os = "android"))]
async fn sample_cpu_ram() -> CpuRam {
    let load_1m = std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|s| parse_proc_loadavg(&s));
    let ram_pct = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|s| parse_proc_meminfo(&s));
    CpuRam { load_1m, ram_pct }
}

#[cfg(target_os = "macos")]
async fn sample_cpu_ram() -> CpuRam {
    use std::process::Stdio;
    use tokio::process::Command;

    const TIMEOUT: Duration = Duration::from_millis(150);

    let run = async {
        let sysctl = Command::new("sysctl")
            .args(["-n", "vm.loadavg", "hw.memsize"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .output();
        let vm_stat = Command::new("vm_stat")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .output();
        tokio::join!(sysctl, vm_stat)
    };

    let Ok((sysctl_out, vm_out)) = tokio::time::timeout(TIMEOUT, run).await else {
        return CpuRam::default();
    };

    let (load_1m, total_bytes) = sysctl_out
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_macos_sysctl(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or((None, None));

    let ram_pct = total_bytes.and_then(|total| {
        let out = vm_out.ok().filter(|o| o.status.success())?;
        parse_macos_vm_stat(&String::from_utf8_lossy(&out.stdout), total)
    });

    CpuRam { load_1m, ram_pct }
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
async fn sample_cpu_ram() -> CpuRam {
    CpuRam::default()
}

#[cfg_attr(
    not(any(target_os = "linux", target_os = "android", test)),
    expect(
        dead_code,
        reason = "Linux /proc parser also exercised by unit tests on all targets"
    )
)]
fn parse_proc_loadavg(s: &str) -> Option<f64> {
    s.split_whitespace().next()?.parse::<f64>().ok()
}

#[cfg_attr(
    not(any(target_os = "linux", target_os = "android", test)),
    expect(
        dead_code,
        reason = "Linux /proc parser also exercised by unit tests on all targets"
    )
)]
fn parse_proc_meminfo(s: &str) -> Option<u8> {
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
    let pct = ((total - avail).saturating_mul(100)) / total;
    u8::try_from(pct.min(100)).ok()
}

#[cfg_attr(
    not(any(target_os = "macos", test)),
    expect(
        dead_code,
        reason = "macOS sysctl parser also exercised by unit tests on all targets"
    )
)]
fn parse_macos_sysctl(s: &str) -> (Option<f64>, Option<u64>) {
    let mut lines = s.lines().map(str::trim).filter(|l| !l.is_empty());
    let load = lines.next().and_then(|l| {
        l.trim_matches(|c| c == '{' || c == '}' || c == ' ')
            .split_whitespace()
            .next()?
            .parse::<f64>()
            .ok()
    });
    let mem = lines.next().and_then(|l| l.parse::<u64>().ok());
    (load, mem)
}

#[cfg_attr(
    not(any(target_os = "macos", test)),
    expect(
        dead_code,
        reason = "macOS vm_stat parser also exercised by unit tests on all targets"
    )
)]
fn parse_macos_vm_stat(s: &str, total_bytes: u64) -> Option<u8> {
    if total_bytes == 0 {
        return None;
    }
    let mut page_size: u64 = 4096;
    let mut active: u64 = 0;
    let mut wired: u64 = 0;
    let mut compressed: u64 = 0;
    let mut saw_any = false;
    for line in s.lines() {
        if let Some(rest) = line.split("page size of ").nth(1)
            && let Some(n) = rest.split_whitespace().next().and_then(|v| v.parse().ok())
        {
            page_size = n;
            continue;
        }
        let val = |prefix: &str| -> Option<u64> {
            line.strip_prefix(prefix)?
                .trim()
                .trim_end_matches('.')
                .parse::<u64>()
                .ok()
        };
        if let Some(v) = val("Pages active:") {
            active = v;
            saw_any = true;
        } else if let Some(v) = val("Pages wired down:") {
            wired = v;
            saw_any = true;
        } else if let Some(v) = val("Pages occupied by compressor:") {
            compressed = v;
            saw_any = true;
        }
    }
    if !saw_any {
        return None;
    }
    let used = u128::from(active.saturating_add(wired).saturating_add(compressed))
        .saturating_mul(u128::from(page_size));
    let pct = (used.saturating_mul(100) / u128::from(total_bytes)).min(100);
    u8::try_from(pct).ok()
}

fn format_elapsed(ms: i64) -> String {
    let secs = u64::try_from(ms.max(0)).unwrap_or(0) / 1000;
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m{}s", secs / 60, secs % 60)
    } else {
        format!("{}h{}m", secs / 3600, (secs % 3600) / 60)
    }
}

impl Kernel {
    /// Formats one compact, self-explanatory `<plasma-state .../>` line for this step.
    #[expect(
        clippy::too_many_arguments,
        reason = "internal step helper formats ephemeral runtime state from already-resolved step inputs"
    )]
    pub(crate) async fn runtime_state_line(
        &self,
        sid: &str,
        is_subagent: bool,
        step: u32,
        dir: &Path,
        m: &Resolved,
        system: &str,
        messages: &[Message],
        last_ctx: Option<u64>,
        cost: f64,
    ) -> String {
        let window = m.provider.spec(&m.id).context.map_or(200_000, u64::from);
        let est = (prompt::estimate(system) as u64).saturating_add(history::retained(messages));
        let used = last_ctx.map_or(est, |last| last.max(est));
        let pct = (used.saturating_mul(100) / window.max(1)).min(100);
        let at_pct = self.compaction_buffer().auto_compact_pct(window);

        let mut out = format!(
            "<plasma-state model={} ctx={used}/{window} ({pct}%, auto-compact={at_pct}%) step={step}",
            m.full
        );
        if cost > 0.0 {
            let _ = write!(out, " cost=${cost:.4}");
        }

        let host = sample_host(dir).await;
        let mut hparts = Vec::new();
        if let Some(load) = host.load_1m {
            hparts.push(format!("load:{load:.2}"));
        }
        if let Some(ram) = host.ram_pct {
            hparts.push(format!("ram:{ram}%"));
        }
        if let Some(disk) = host.disk_free_gb {
            hparts.push(format!("disk:{disk}G"));
        }
        if !hparts.is_empty() {
            let _ = write!(out, " host=\"{}\"", hparts.join(" "));
        }
        if let Some(wt) = self.worktree_root(dir) {
            let _ = write!(
                out,
                " worktree=\"{}\" writes=\"confined to worktree\"",
                wt.display()
            );
        }

        if !is_subagent {
            let now_ms = now();
            let mut subs: Vec<String> = self
                .live_tasks()
                .values()
                .filter(|l| l.task.parent_id == sid && l.task.kind != "shell" && !l.task.done())
                .map(|l| {
                    let t = &l.task;
                    let name = t.slug.as_deref().unwrap_or(&t.title);
                    let model = t.model.as_deref().unwrap_or(&m.full);
                    let elapsed = format_elapsed(now_ms - t.started.unwrap_or(t.created));
                    format!("{name}:{}:{model}:{elapsed}", t.status)
                })
                .collect();
            subs.sort();
            if !subs.is_empty() {
                let _ = write!(out, " subagents=[{}]", subs.join(", "));
            }

            if step == 1 {
                let models = self.configured_models();
                if !models.is_empty() {
                    let shown: Vec<&str> = models
                        .iter()
                        .take(MAX_LISTED_MODELS)
                        .map(String::as_str)
                        .collect();
                    let extra = models.len().saturating_sub(MAX_LISTED_MODELS);
                    if extra > 0 {
                        let _ = write!(
                            out,
                            " available_models=[{}, +{extra} more]",
                            shown.join(", ")
                        );
                    } else {
                        let _ = write!(out, " available_models=[{}]", shown.join(", "));
                    }
                }
            }

            if pct >= 60 {
                out.push_str(" hint=\"context high; call agent(action=compact) if ready\"");
            }
        }

        out.push_str("/>");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proc_parsers_extract_load_and_ram() {
        assert_eq!(parse_proc_loadavg("1.42 0.98 0.77 2/512 12345"), Some(1.42));
        let meminfo = "MemTotal:       16000000 kB\nMemFree:         2000000 kB\nMemAvailable:    4000000 kB\n";
        assert_eq!(parse_proc_meminfo(meminfo), Some(75));
    }

    #[test]
    fn macos_parsers_extract_load_and_ram() {
        let sysctl = "{ 2.35 1.90 1.50 }\n17179869184\n";
        let (load, mem) = parse_macos_sysctl(sysctl);
        assert_eq!(load, Some(2.35));
        assert_eq!(mem, Some(17_179_869_184));

        let vm = "\
Mach Virtual Memory Statistics: (page size of 16384 bytes)
Pages free:                               10000.
Pages active:                            300000.
Pages inactive:                          100000.
Pages wired down:                        150000.
Pages occupied by compressor:            100000.
";
        // (300000 + 150000 + 100000) * 16384 = 9_011_200_000 / 17_179_869_184 = 52%
        assert_eq!(parse_macos_vm_stat(vm, 17_179_869_184), Some(52));
    }

    #[test]
    fn attach_and_detach_preserve_messages_for_both_text_and_tool_result_tails() {
        let mut text_msgs = vec![Message {
            role: Role::User,
            parts: vec![Part::Text("hello".into())],
        }];
        let p1 = attach(&mut text_msgs, "<plasma-state step=1/>");
        assert_eq!(p1, StatePatch::PushedPart);
        assert_eq!(text_msgs[0].parts.len(), 2);
        detach(&mut text_msgs, p1);
        assert_eq!(text_msgs[0].parts, vec![Part::Text("hello".into())]);

        let mut tool_msgs = vec![Message {
            role: Role::User,
            parts: vec![Part::ToolResult {
                id: "c1".into(),
                output: "ok".into(),
                is_error: false,
            }],
        }];
        let p2 = attach(&mut tool_msgs, "<plasma-state step=2/>");
        assert_eq!(p2, StatePatch::AppendedToolOutput(2));
        assert!(
            matches!(&tool_msgs[0].parts[0], Part::ToolResult { output, .. } if output == "ok\n<plasma-state step=2/>")
        );
        detach(&mut tool_msgs, p2);
        assert!(
            matches!(&tool_msgs[0].parts[0], Part::ToolResult { output, .. } if output == "ok")
        );
    }
}
