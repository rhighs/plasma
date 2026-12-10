use std::net::IpAddr;
use std::path::PathBuf;

use plasma_gateway::{Api, Config};
use tokio_util::sync::CancellationToken;

use crate::flags::{split_flag, val};

pub const USAGE: &str = "usage: plasma serve [options]";

const DEFAULT_PORT: u16 = 8787;
const KEY_ENV: &str = "PLASMA_GATEWAY_KEY";

struct Opts {
    api: Api,
    host: IpAddr,
    port: u16,
    key: Option<String>,
    dir: Option<PathBuf>,
    model: Option<String>,
}

fn validate_key(key: &str, source: &str) -> Result<String, String> {
    if key.trim().is_empty() || key.bytes().any(|b| b.is_ascii_control()) {
        return Err(format!(
            "invalid {source}: API key must be non-empty and must not contain control characters"
        ));
    }
    Ok(key.to_owned())
}

fn parse(args: &[String]) -> Result<Opts, String> {
    parse_with(args, std::env::var(KEY_ENV).ok())
}

fn parse_with(args: &[String], env_key: Option<String>) -> Result<Opts, String> {
    let key = match env_key {
        Some(raw) if !raw.trim().is_empty() => Some(validate_key(&raw, KEY_ENV)?),
        _ => None,
    };
    let mut o = Opts {
        api: Api::default(),
        host: IpAddr::from([127, 0, 0, 1]),
        port: DEFAULT_PORT,
        key,
        dir: None,
        model: None,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let (k, inline) = split_flag(a, &[]);
        let mut value = || val(k, inline, &mut it, Some(USAGE));
        match k {
            "--api" => o.api = value()?.parse()?,
            "--host" => {
                let v = value()?;
                o.host = v
                    .parse()
                    .map_err(|_| format!("invalid --host `{v}`: expected an IP address"))?;
            }
            "--port" => {
                let v = value()?;
                o.port = v
                    .parse()
                    .map_err(|_| format!("invalid --port `{v}`: expected 0-65535"))?;
            }
            "--key" => o.key = Some(validate_key(&value()?, "--key")?),
            "--dir" => o.dir = Some(value()?.into()),
            "--model" => o.model = Some(value()?),
            other => return Err(format!("unknown argument `{other}`\n{USAGE}")),
        }
    }
    Ok(o)
}

pub async fn exec(args: &[String]) -> Result<u8, String> {
    let opts = parse(args)?;
    let loaded = match &opts.dir {
        Some(dir) => {
            let abs = std::fs::canonicalize(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            if !abs.is_dir() {
                return Err(format!("{} is not a directory", abs.display()));
            }
            crate::load_in(&abs)?
        }
        None => crate::load()?,
    };
    let discovery_dir = loaded.paths.data.join("discovery");
    for provider in &loaded.providers {
        plasma_provider::saved(&discovery_dir, provider);
    }
    if let Some(model) = &opts.model {
        crate::acp::validate_model(model, &loaded.providers)?;
    }
    let cred_dir = loaded.paths.creds();
    let default_model = opts.model.or(loaded.model);
    let cancel = CancellationToken::new();
    crate::acp::spawn_signal_watcher(cancel.clone());
    plasma_gateway::serve(
        Config {
            api: opts.api,
            host: opts.host,
            port: opts.port,
            key: opts.key,
            providers: loaded.providers,
            cred_dir,
            discovery_dir: Some(discovery_dir),
            default_model,
        },
        cancel,
    )
    .await
    .map(|()| 0)
}

#[cfg(test)]
mod tests {
    use plasma_gateway::Api;

    use super::parse_with;

    fn a(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn defaults_to_openai_chat_on_loopback() -> Result<(), String> {
        let o = parse_with(&[], None)?;
        assert_eq!(o.api, Api::OpenaiChat);
        assert!(o.host.is_loopback());
        assert_eq!(o.port, 8787);
        assert_eq!(o.key, None);
        Ok(())
    }

    #[test]
    fn parses_flags_env_key_and_rejects_bad_values() -> Result<(), String> {
        let o = parse_with(
            &a(&["--api=anthropic", "--port", "9000", "--host", "0.0.0.0"]),
            Some("env-secret".into()),
        )?;
        assert_eq!(o.api, Api::Anthropic);
        assert_eq!(o.port, 9000);
        assert!(!o.host.is_loopback());
        assert_eq!(o.key.as_deref(), Some("env-secret"));

        let overridden = parse_with(&a(&["--key", "cli-secret"]), Some("env-secret".into()))?;
        assert_eq!(overridden.key.as_deref(), Some("cli-secret"));

        let blank_env = parse_with(&[], Some("   ".into()))?;
        assert_eq!(blank_env.key, None);

        assert!(parse_with(&[], Some("bad\nkey".into())).is_err());

        for bad in [
            &["--api", "gemini"][..],
            &["--port", "x"],
            &["--host", "localhost"],
            &["--bogus"],
            &["--key"],
            &["--key", "   "],
            &["--key", "bad\nkey"],
        ] {
            assert!(parse_with(&a(bad), None).is_err(), "{bad:?}");
        }
        Ok(())
    }
}
