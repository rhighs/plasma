use std::fmt::Write as _;
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use plasma_provider::{Message, Part, Role};

use crate::{Kernel, Resolved, history, host_metrics, now, prompt};

const HOST_CACHE_TTL: Duration = Duration::from_secs(5);
const HOST_SAMPLE_TIMEOUT: Duration = Duration::from_millis(150);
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StatePatch {
    None,
    PushedPart,
    PushedMessage,
    AppendedToolOutput(usize),
}

pub(crate) fn attach(
    messages: &mut Vec<Message>,
    state_line: &str,
    own_message: bool,
) -> StatePatch {
    let Some(last) = messages.last_mut().filter(|m| m.role == Role::User) else {
        return StatePatch::None;
    };
    if own_message {
        messages.push(Message {
            role: Role::User,
            parts: vec![Part::Text(format!("{state_line}\n{OWN_MESSAGE_NOTE}"))],
        });
        return StatePatch::PushedMessage;
    }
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

const OWN_MESSAGE_NOTE: &str =
    "(Runtime status from Plasma, not from the user. Never repeat it in your reply.)";

pub(crate) fn strip_echo(text: &mut String) {
    loop {
        let trimmed = text.trim_end();
        let Some(at) = trimmed.rfind("<plasma-state") else {
            return;
        };
        if !trimmed.ends_with("/>") || trimmed[at..].contains('\n') {
            return;
        }
        let keep = trimmed[..at].trim_end().len();
        text.truncate(keep);
    }
}

pub(crate) fn detach(messages: &mut Vec<Message>, patch: StatePatch) {
    if patch == StatePatch::PushedMessage {
        messages.pop();
        return;
    }
    let Some(last) = messages.last_mut() else {
        return;
    };
    match patch {
        StatePatch::None | StatePatch::PushedMessage => {}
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

async fn sample_cpu_ram() -> CpuRam {
    let (load_1m, ram_pct) = host_metrics::sample_load_and_ram(HOST_SAMPLE_TIMEOUT).await;
    CpuRam { load_1m, ram_pct }
}

const STEP_WARNING: u32 = 20;

fn step_field(step: u32, is_subagent: bool) -> String {
    if !is_subagent {
        return step.to_string();
    }
    let max = crate::turn::MAX_SUBAGENT_STEPS;
    let left = max.saturating_sub(step);
    if left > STEP_WARNING {
        return format!("{step}/{max}");
    }
    format!(
        "{step}/{max} step_warning=\"{left} steps left before a hard stop; save findings and finish now\""
    )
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
            "<plasma-state model={} ctx={used}/{window} ({pct}%, auto-compact={at_pct}%) step={}",
            m.full,
            step_field(step, is_subagent)
        );
        if cost > 0.0 {
            let _ = write!(out, " cost=${cost:.4}");
        }

        if self.inner.sandbox.is_some() {
            out.push_str(" sandbox=\"/workspace\"/>");
            return out;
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
        assert_eq!(
            host_metrics::parse_proc_loadavg("1.42 0.98 0.77 2/512 12345"),
            Some(1.42)
        );
        let meminfo = "MemTotal:       16000000 kB\nMemFree:         2000000 kB\nMemAvailable:    4000000 kB\n";
        assert_eq!(host_metrics::parse_proc_meminfo_pct(meminfo), Some(75));
    }

    #[test]
    fn macos_parsers_extract_load_and_ram() {
        assert_eq!(
            host_metrics::parse_macos_loadavg("{ 2.35 1.90 1.50 }\n"),
            Some(2.35)
        );

        let vm = "\
Mach Virtual Memory Statistics: (page size of 16384 bytes)
Pages free:                               10000.
Anonymous pages:                         350000.
Pages purgeable:                          50000.
Pages inactive:                          100000.
Pages wired down:                        150000.
Pages occupied by compressor:            100000.
";
        assert_eq!(
            host_metrics::parse_macos_vm_stat_pct(vm, 17_179_869_184),
            Some(52)
        );
    }

    #[test]
    fn attach_and_detach_preserve_messages_for_both_text_and_tool_result_tails() {
        let mut text_msgs = vec![Message {
            role: Role::User,
            parts: vec![Part::Text("hello".into())],
        }];
        let p1 = attach(&mut text_msgs, "<plasma-state step=1/>", false);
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
        let p2 = attach(&mut tool_msgs, "<plasma-state step=2/>", false);
        assert_eq!(p2, StatePatch::AppendedToolOutput(2));
        assert!(
            matches!(&tool_msgs[0].parts[0], Part::ToolResult { output, .. } if output == "ok\n<plasma-state step=2/>")
        );
        detach(&mut tool_msgs, p2);
        assert!(
            matches!(&tool_msgs[0].parts[0], Part::ToolResult { output, .. } if output == "ok")
        );
    }

    #[test]
    fn subagent_step_field_warns_near_limit() {
        assert_eq!(step_field(5, false), "5");
        assert_eq!(step_field(5, true), "5/200");
        assert_eq!(step_field(179, true), "179/200");
        assert!(step_field(180, true).contains("step_warning=\"20 steps left"));
        assert!(step_field(199, true).contains("1 steps left"));
    }

    #[test]
    fn own_message_state_leaves_history_bytes_untouched() {
        let mut msgs = vec![Message {
            role: Role::User,
            parts: vec![Part::ToolResult {
                id: "c1".into(),
                output: "ok".into(),
                is_error: false,
            }],
        }];
        let before = msgs.clone();
        let patch = attach(&mut msgs, "<plasma-state step=3/>", true);
        assert_eq!(patch, StatePatch::PushedMessage);
        assert_eq!(msgs[..1], before[..]);
        assert!(matches!(
            &msgs[1].parts[..],
            [Part::Text(t)] if t.starts_with("<plasma-state step=3/>\n") && t.contains("Never repeat")
        ));
        detach(&mut msgs, patch);
        assert_eq!(msgs, before);
    }

    #[test]
    fn strip_echo_removes_only_a_trailing_state_tag() {
        let mut s = "OK<plasma-state model=a/b ctx=1/2 (0%) step=1/>\n".to_owned();
        strip_echo(&mut s);
        assert_eq!(s, "OK");
        let mut kept = "use <plasma-state .../> tags\nthen done".to_owned();
        strip_echo(&mut kept);
        assert_eq!(kept, "use <plasma-state .../> tags\nthen done");
    }
}
