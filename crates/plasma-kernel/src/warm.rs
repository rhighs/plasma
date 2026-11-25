use std::time::{Duration, Instant};

use futures_util::StreamExt;
use plasma_provider::{Delta, ModelRequest, Usage, Wire};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::cache::Interval;
use crate::turn::usage_json;
use crate::{Kernel, Resolved, ev, id, kind};

const AUTO_MARGIN: Duration = Duration::from_secs(60);
const AUTO_MIN: Duration = Duration::from_secs(30);

/// The last request of a turn, replayed to keep its cached prefix alive.
pub(crate) struct Warm {
    pub req: ModelRequest,
    pub m: Resolved,
    pub turn_id: String,
}

impl Warm {
    pub(crate) fn of(req: &ModelRequest, m: &Resolved, turn_id: &str, u: &Usage) -> Option<Self> {
        (m.provider.wire == Wire::Anthropic && u.cache_read + u.cache_write > 0).then(|| Self {
            req: req.clone(),
            m: m.clone(),
            turn_id: turn_id.to_owned(),
        })
    }
}

impl Kernel {
    pub(crate) fn stop_warm(&self, sid: &str) {
        if let Some(c) = self.runs().get_mut(sid).and_then(|r| r.warm.take()) {
            c.cancel();
        }
    }

    pub(crate) fn start_warm(&self, sid: &str, w: Warm) {
        let c = self.inner.cfg.cache;
        let Some(ttl) =
            w.m.provider
                .cache_ttl()
                .filter(|t| c.warm && *t < c.duration)
        else {
            return;
        };
        let every = match c.interval {
            Interval::Every(d) => d,
            Interval::Auto => ttl.saturating_sub(AUTO_MARGIN).max(AUTO_MIN),
        };
        let cancel = CancellationToken::new();
        {
            let mut runs = self.runs();
            let run = runs.entry(sid.to_owned()).or_default();
            if run.deleting
                || self
                    .inner
                    .stopping
                    .load(std::sync::atomic::Ordering::Acquire)
            {
                return;
            }
            if let Some(old) = run.warm.replace(cancel.clone()) {
                old.cancel();
            }
        }
        let k = self.clone();
        let sid = sid.to_owned();
        tokio::spawn(async move {
            let end = Instant::now() + c.duration;
            loop {
                tokio::select! {
                    () = cancel.cancelled() => return,
                    () = tokio::time::sleep(every) => {}
                }
                if Instant::now() >= end || !k.ping(&sid, &w, &cancel).await {
                    return;
                }
            }
        });
    }

    /// One replay of the last request, dropped once the provider has counted
    /// the cached input. Its usage is a step of its own, marked `warming`;
    /// nothing reaches the transcript or the history.
    async fn ping(&self, sid: &str, w: &Warm, cancel: &CancellationToken) -> bool {
        let mid = id("msg");
        let step = json!({ "turn_id": w.turn_id, "step": 0, "message_id": mid, "model": w.m.full, "warming": true });
        if self
            .append(vec![ev(sid, kind::STEP_STARTED, step.clone())])
            .await
            .is_err()
        {
            return false;
        }
        let mut usage = None;
        let call = async {
            let mut s = plasma_provider::stream(
                &self.inner.http,
                &w.m.provider,
                w.m.key.as_ref(),
                &w.req,
                self.inner.cfg.idle,
            )
            .await?;
            while let Some(d) = s.next().await {
                if let Delta::Usage(u) = d? {
                    usage = Some(u);
                    break;
                }
            }
            Ok::<_, plasma_provider::Error>(())
        };
        let res = tokio::select! {
            () = cancel.cancelled() => Err("interrupted".to_owned()),
            r = call => r.map_err(|e| e.to_string()),
        };
        let mut data = step;
        data["usage"] = json!(usage.as_ref().map(usage_json));
        let ev = match res {
            Ok(()) => {
                data["cost"] =
                    json!(usage.and_then(|u| w.m.provider.price(&w.m.id).map(|p| u.cost(&p))));
                data["finish"] = json!("stop");
                ev(sid, kind::STEP_FINISHED, data)
            }
            Err(e) => {
                data["error"] = json!(e);
                data["aborted"] = json!(cancel.is_cancelled());
                ev(sid, kind::STEP_FAILED, data)
            }
        };
        let ok = ev.kind == kind::STEP_FINISHED;
        self.append(vec![ev]).await.is_ok() && ok
    }
}
