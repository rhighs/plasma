use std::path::PathBuf;

use tokio_util::sync::CancellationToken;

use crate::flags::{split_flag, val};

pub const USAGE: &str = "usage: plasma acp [--dir <path>] [--model <provider>/<model>]";

#[derive(Default)]
struct Opts {
    dir: Option<PathBuf>,
    model: Option<String>,
}

fn parse(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let (k, inline) = split_flag(a, &[]);
        match k {
            "--dir" => o.dir = Some(PathBuf::from(val(k, inline, &mut it, Some(USAGE))?)),
            "--model" => o.model = Some(val(k, inline, &mut it, Some(USAGE))?),
            other => return Err(format!("unknown argument `{other}`\n{USAGE}")),
        }
    }
    Ok(o)
}

pub async fn exec(args: &[String]) -> Result<u8, String> {
    let opts = parse(args)?;
    let mut loaded = match &opts.dir {
        Some(dir) => {
            let abs = std::fs::canonicalize(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            if !abs.is_dir() {
                return Err(format!("{} is not a directory", abs.display()));
            }
            std::env::set_current_dir(&abs)
                .map_err(|e| format!("cannot enter {}: {e}", abs.display()))?;
            crate::load_in(&abs)?
        }
        None => crate::load()?,
    };
    loaded.activity = false;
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
        default_model,
        cancel,
    )
    .await;

    runtime.stop().await;
    res.map(|()| 0)
}

pub(crate) fn validate_model(
    model: &str,
    providers: &[plasma_provider::Provider],
) -> Result<(), String> {
    let slug = crate::parse_model_slug(model)?;
    let Some(provider) = providers.iter().find(|p| p.name == slug.provider) else {
        return Err(format!(
            "unknown provider `{}` in --model `{model}`",
            slug.provider
        ));
    };
    if let Some(raw_effort) = slug.effort {
        let parsed: plasma_provider::Effort = raw_effort
            .parse()
            .map_err(|e| format!("invalid effort in --model `{model}`: {e}"))?;
        let levels = provider.levels(slug.model);
        let listed = provider.models.iter().any(|m| m.id == slug.model);
        if (!levels.efforts.is_empty() || listed) && !levels.efforts.contains(&parsed) {
            return Err(format!(
                "{}/{} does not support effort `{raw_effort}`",
                slug.provider, slug.model
            ));
        }
    }
    Ok(())
}

pub(crate) fn spawn_signal_watcher(cancel: CancellationToken) {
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

#[cfg(test)]
mod tests {
    use super::{parse, validate_model};

    fn a(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn parse_supports_inline_and_separate_flags() -> Result<(), String> {
        let opts = parse(&a(&["--dir=/tmp", "--model", "openai/gpt-5"]))?;
        assert_eq!(opts.dir.as_deref().and_then(|p| p.to_str()), Some("/tmp"));
        assert_eq!(opts.model.as_deref(), Some("openai/gpt-5"));
        assert!(parse(&a(&["--dir="])).is_err());
        assert!(parse(&a(&["--model"])).is_err());
        assert!(parse(&a(&["--bogus"])).is_err());
        Ok(())
    }

    #[test]
    fn validate_model_rejects_trailing_hash_and_bad_slugs() {
        let providers = plasma_provider::builtins();
        assert!(validate_model("openai/gpt-5#", &providers).is_err());
        assert!(validate_model("openai/", &providers).is_err());
        assert!(validate_model("/gpt-5", &providers).is_err());
        assert!(validate_model("no-slash", &providers).is_err());
        assert!(validate_model("unknown/m", &providers).is_err());
        assert!(validate_model("openai/gpt-5", &providers).is_ok());
    }
}
