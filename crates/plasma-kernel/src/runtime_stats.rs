use std::fmt::Write as _;
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use plasma_provider::{Message, Part, Role, Wire};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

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

const OWN_MESSAGE_NOTE: &str = "(Runtime status from Plasma, not from the user. Only the newest one is current. Never repeat it in your reply.)";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct State {
    pub key: Value,
    text: String,
    own_message: bool,
}

impl State {
    pub(crate) fn of(msg: &plasma_store::Message) -> Option<Self> {
        Self::deserialize(msg.data.get("state")?).ok()
    }
}

pub(crate) fn attach(messages: &mut Vec<Message>, state: &State) {
    if messages.last().is_some_and(|m| m.role == Role::Assistant) {
        messages.push(history::bridge());
    }
    let Some(last) = messages.last_mut() else {
        return;
    };
    if state.own_message {
        messages.push(Message {
            role: Role::User,
            parts: vec![Part::Text(state.text.clone())],
        });
        return;
    }
    let has_text = last.parts.iter().any(|p| matches!(p, Part::Text(_)));
    let output = last.parts.iter_mut().rev().find_map(|p| match p {
        Part::ToolResult { output, .. } if !has_text => Some(output),
        _ => None,
    });
    let Some(output) = output else {
        last.parts.push(Part::Text(state.text.clone()));
        return;
    };
    if !output.is_empty() {
        output.push('\n');
    }
    output.push_str(&state.text);
}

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
const STEP_WARNING_BAND: u32 = 5;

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

fn warning_band(step: u32, is_subagent: bool) -> Option<u32> {
    let left = crate::turn::MAX_SUBAGENT_STEPS.saturating_sub(step);
    (is_subagent && left <= STEP_WARNING).then(|| left.div_ceil(STEP_WARNING_BAND))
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

fn listed_models(models: &[String]) -> String {
    let shown = models[..models.len().min(MAX_LISTED_MODELS)].join(", ");
    match models.len().saturating_sub(MAX_LISTED_MODELS) {
        0 => shown,
        extra => format!("{shown}, +{extra} more"),
    }
}

impl Kernel {
    #[expect(
        clippy::too_many_arguments,
        reason = "internal step helper formats runtime state from already-resolved step inputs"
    )]
    pub(crate) async fn runtime_state(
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
        prev: Option<&Value>,
    ) -> Option<State> {
        let window = m.provider.spec(&m.id).context.map_or(200_000, u64::from);
        let est = (prompt::estimate(system) as u64).saturating_add(history::retained(messages));
        let used = last_ctx.map_or(est, |last| last.max(est));
        let pct = (used.saturating_mul(100) / window.max(1)).min(100);
        let sandboxed = self.inner.sandbox.is_some();
        let is_lead = !is_subagent && !sandboxed;
        let place = if sandboxed {
            Some("/workspace".to_owned())
        } else {
            self.worktree_root(dir).map(|wt| wt.display().to_string())
        };
        let subs = if is_lead {
            self.running_subagents(sid, &m.full)
        } else {
            Vec::new()
        };
        let models = if is_lead {
            listed_models(&self.configured_models())
        } else {
            String::new()
        };
        let key = json!({
            "model": m.full,
            "ctx": pct / 10,
            "place": place,
            "subagents": subs.iter().map(|(sub, _)| sub).collect::<Vec<_>>(),
            "models": models,
            "steps_left": warning_band(step, is_subagent),
        });
        if step > 1 && prev == Some(&key) {
            return None;
        }

        let at_pct = self.compaction_buffer().auto_compact_pct(window);
        let mut out = format!(
            "<plasma-state model={} ctx={used}/{window} ({pct}%, auto-compact={at_pct}%) step={}",
            m.full,
            step_field(step, is_subagent)
        );
        if cost > 0.0 {
            let _ = write!(out, " cost=${cost:.4}");
        }
        if sandboxed {
            out.push_str(" sandbox=\"/workspace\"");
        } else {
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
            if let Some(wt) = &place {
                let _ = write!(out, " worktree=\"{wt}\" writes=\"confined to worktree\"");
            }
        }
        if !subs.is_empty() {
            let subs: Vec<_> = subs
                .iter()
                .map(|(sub, ran)| format!("{sub}:{ran}"))
                .collect();
            let _ = write!(out, " subagents=[{}]", subs.join(", "));
        }
        if !models.is_empty() && prev.is_none_or(|p| p["models"] != key["models"]) {
            let _ = write!(out, " available_models=[{models}]");
        }
        if is_lead && pct >= 60 {
            out.push_str(" hint=\"context high; call agent(action=compact) if ready\"");
        }
        out.push_str("/>");

        let own_message = m.provider.wire_of(&m.id) == Wire::Anthropic;
        if own_message {
            let _ = write!(out, "\n{OWN_MESSAGE_NOTE}");
        }
        Some(State {
            key,
            text: out,
            own_message,
        })
    }

    fn running_subagents(&self, sid: &str, lead_model: &str) -> Vec<(String, String)> {
        let now_ms = now();
        let mut subs: Vec<_> = self
            .live_tasks()
            .values()
            .map(|l| &l.task)
            .filter(|t| t.parent_id == sid && t.kind != "shell" && !t.done())
            .map(|t| {
                let name = t.slug.as_deref().unwrap_or(&t.title);
                let model = t.model.as_deref().unwrap_or(lead_model);
                let ran = format_elapsed(now_ms - t.started.unwrap_or(t.created));
                (format!("{name}:{}:{model}", t.status), ran)
            })
            .collect();
        subs.sort();
        subs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(own_message: bool) -> State {
        State {
            key: Value::Null,
            text: "<plasma-state step=1/>".into(),
            own_message,
        }
    }

    fn user(parts: Vec<Part>) -> Message {
        Message {
            role: Role::User,
            parts,
        }
    }

    fn result(output: &str) -> Part {
        Part::ToolResult {
            id: "c1".into(),
            output: output.into(),
            is_error: false,
        }
    }

    fn text(t: &str) -> Part {
        Part::Text(t.into())
    }

    #[test]
    fn attach_adds_to_the_last_user_text_or_tool_output() {
        let image = || Part::Image {
            media_type: "image/png".into(),
            data: "iVBORw0K".into(),
        };
        let line = "<plasma-state step=1/>";
        for (before, after) in [
            (vec![text("hello")], vec![text("hello"), text(line)]),
            (vec![result("ok")], vec![result(&format!("ok\n{line}"))]),
            (vec![result("")], vec![result(line)]),
            (
                vec![result("ok"), image()],
                vec![result(&format!("ok\n{line}")), image()],
            ),
            (
                vec![result("ok"), text("also")],
                vec![result("ok"), text("also"), text(line)],
            ),
        ] {
            let mut msgs = vec![user(before)];
            attach(&mut msgs, &state(false));
            assert_eq!(msgs, [user(after)]);
        }
    }

    #[test]
    fn attach_as_its_own_message_leaves_earlier_messages_untouched() {
        let mut msgs = vec![user(vec![result("ok")])];
        attach(&mut msgs, &state(true));
        assert_eq!(
            msgs,
            [
                user(vec![result("ok")]),
                user(vec![text("<plasma-state step=1/>")])
            ]
        );
    }

    #[test]
    fn attach_after_an_assistant_message_bridges_first() {
        let reply = Message {
            role: Role::Assistant,
            parts: vec![text("done")],
        };
        let line = text("<plasma-state step=1/>");
        let mut own = vec![reply.clone()];
        attach(&mut own, &state(true));
        assert_eq!(
            own,
            [
                reply.clone(),
                user(vec![text("Continue.")]),
                user(vec![line.clone()])
            ]
        );
        let mut joined = vec![reply.clone()];
        attach(&mut joined, &state(false));
        assert_eq!(joined, [reply, user(vec![text("Continue."), line])]);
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
    fn a_subagent_near_its_limit_gets_a_new_band_every_five_steps() {
        assert_eq!(warning_band(199, false), None);
        let bands = [179, 180, 184, 185, 195, 199, 200].map(|step| warning_band(step, true));
        assert_eq!(
            bands,
            [None, Some(4), Some(4), Some(3), Some(1), Some(1), Some(0)]
        );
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
