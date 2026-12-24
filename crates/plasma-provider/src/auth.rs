use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::Error;
use crate::provider::{Auth, Key, Provider};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn save_key(cred_dir: &Path, provider: &str, key: &str) -> Result<(), Error> {
    std::fs::create_dir_all(cred_dir).map_err(|e| io(cred_dir, e))?;
    write_atomic_private(&cred_dir.join(provider), key.trim().as_bytes())
}

pub fn logout_provider(cred_dir: &Path, provider: &str) -> Result<bool, Error> {
    let key = remove_if_exists(&cred_dir.join(provider))?;
    let login = remove_if_exists(&cred_dir.join(format!("{provider}.toml")))?;
    Ok(key || login)
}

pub fn key(provider: &Provider, cred_dir: &Path) -> Result<Option<Key>, Error> {
    let secret = |s: String| Some(s.trim().to_owned()).filter(|s| !s.is_empty());
    let Auth::Key { env, .. } = &provider.auth else {
        return Ok(None);
    };
    let envs: &[&str] = if env == "GEMINI_API_KEY" {
        &[
            "GEMINI_API_KEY",
            "GOOGLE_GENERATIVE_AI_API_KEY",
            "GOOGLE_API_KEY",
        ]
    } else {
        &[env]
    };
    envs.iter()
        .find_map(|name| std::env::var(name).ok().and_then(secret))
        .or_else(|| {
            std::fs::read_to_string(cred_dir.join(&provider.name))
                .ok()
                .and_then(secret)
        })
        .map(|s| Some(Key::new(s)))
        .ok_or_else(|| Error::MissingKey {
            provider: provider.name.clone(),
            env: env.clone(),
        })
}

fn remove_if_exists(p: &Path) -> Result<bool, Error> {
    match std::fs::remove_file(p) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io(p, e)),
    }
}

fn write_atomic_private(p: &Path, body: &[u8]) -> Result<(), Error> {
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("cred");
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = p.with_file_name(format!(".{name}.{}.{seq}.tmp", std::process::id()));
    if let Err(e) = write_private(&tmp, body) {
        let _ = std::fs::remove_file(&tmp);
        return Err(io(&tmp, e));
    }
    if let Err(e) = std::fs::rename(&tmp, p) {
        let _ = std::fs::remove_file(&tmp);
        return Err(io(p, e));
    }
    Ok(())
}

#[cfg(unix)]
fn write_private(p: &Path, body: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(p)?;
    f.write_all(body)
}

#[cfg(not(unix))]
fn write_private(p: &Path, body: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(p)?;
    f.write_all(body)
}

fn io(p: &Path, e: impl fmt::Display) -> Error {
    Error::Auth(format!("{}: {e}", p.display()))
}
