//! Foreground ACP v2 server (`plasma acp`).
//!
//! Speaks newline-delimited JSON-RPC 2.0 on stdin/stdout; diagnostics and errors
//! go only to stderr so stdout remains a valid ACP v2 stream.

use std::path::PathBuf;

use tokio_util::sync::CancellationToken;

pub const USAGE: &str = "usage: plasma acp [--dir <path>] [--model <provider>/<model>]";

#[derive(Default)]
struct Opts {
    dir: Option<PathBuf>,
    model: Option<String>,
}

fn val(
    key: &str,
    inline: Option<String>,
    it: &mut std::slice::Iter<'_, String>,
) -> Result<String, String> {
    let v = inline
        .or_else(|| it.next().cloned())
        .ok_or_else(|| format!("{key} needs a value\n{USAGE}"))?;
    if v.is_empty() {
        return Err(format!("{key} needs a non-empty value\n{USAGE}"));
    }
    Ok(v)
}

fn parse(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let (k, inline) = match a.split_once('=') {
            Some((k, v)) if k.starts_with("--") && k.len() > 2 => (k, Some(v.to_owned())),
            _ => (a.as_str(), None),
        };
        match k {
            "--dir" => o.dir = Some(PathBuf::from(val(k, inline, &mut it)?)),
            "--model" => o.model = Some(val(k, inline, &mut it)?),
            other => return Err(format!("unknown argument `{other}`\n{USAGE}")),
        }
    }
    Ok(o)
}

pub async fn exec(args: &[String]) -> Result<u8, String> {
    let opts = parse(args)?;
    let mut loaded = match &opts.dir {
        Some(dir) => {
            let abs = std::fs::canonicalize(dir)
                .map_err(|e| format!("{}: {e}", dir.display()))?;
            if !abs.is_dir() {
                return Err(format!("{} is not a directory", abs.display()));
            }
            crate::load_in(&abs)?
        }
        None => crate::load()?,
    };
    let default_model = if let Some(model) = opts.model {
        validate_model(&model, &loaded.providers)?;
        loaded.model = Some(model.clone());
        Some(model)
    } else {
        None
    };

    let runtime = crate::start(&loaded)?;
    let cancel = CancellationToken::new();
    spawn_signal_watcher(cancel.clone());

    let res = plasma_acp::serve(
        runtime.kernel.clone(),
        crate::VERSION.to_owned(),
        loaded.mcp.clone(),
        default_model,
        cancel,
    )
    .await;

    runtime.stop().await;
    res.map(|()| 0)
}

fn validate_model(
    model: &str,
    providers: &[plasma_provider::Provider],
) -> Result<(), String> {
    let (base, effort) = match model.split_once('#') {
        Some((b, e)) => (b, Some(e)),
        None => (model, None),
    };
    let Some((provider_name, model_id)) = base.split_once('/') else {
        return Err(format!(
            "invalid --model `{model}`: expected <provider>/<model>[#<effort>]"
        ));
    };
    if provider_name.is_empty() || model_id.is_empty() {
        return Err(format!(
            "invalid --model `{model}`: expected <provider>/<model>[#<effort>]"
        ));
    }
    let Some(provider) = providers.iter().find(|p| p.name == provider_name) else {
        return Err(format!("unknown provider `{provider_name}` in --model `{model}`"));
    };
    if let Some(raw_effort) = effort {
        let parsed: plasma_provider::Effort = raw_effort
            .parse()
            .map_err(|e| format!("invalid effort in --model `{model}`: {e}"))?;
        let levels = provider.levels(model_id);
        let listed = provider.models.iter().any(|m| m.id == model_id);
        if (!levels.efforts.is_empty() || listed) && !levels.efforts.contains(&parsed) {
            return Err(format!(
                "{provider_name}/{model_id} does not support effort `{raw_effort}`"
            ));
        }
    }
    Ok(())
}

fn spawn_signal_watcher(cancel: CancellationToken) {
    tokio::spawn(async move {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            let mut sigterm = signal(SignalKind::terminate()).ok();
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = async {
                    if let Some(s) = sigterm.as_mut() {
                        let _ = s.recv().await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => {}
                () = cancel.cancelled() => return,
            }
        }
        #[cfg(not(unix))]
        {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                () = cancel.cancelled() => return,
            }
        }
        cancel.cancel();
    });
}
