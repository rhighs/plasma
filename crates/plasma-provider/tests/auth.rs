use std::path::PathBuf;
use std::time::Duration;

use futures_util::StreamExt;
use plasma_provider::{
    Error, Key, Message, ModelRequest, Part, Provider, Role, builtins, http_client, key,
    logout_provider, save_key, stream,
};

mod common;
use common::serve;

type Test = Result<(), Box<dyn std::error::Error>>;

fn tmp(name: &str) -> std::io::Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("plasma-auth-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn preset(name: &str) -> Result<Provider, String> {
    builtins()
        .into_iter()
        .find(|p| p.name == name)
        .ok_or_else(|| format!("no preset {name}"))
}

#[tokio::test]
async fn the_anthropic_and_google_presets_send_the_api_key_in_the_provider_header() -> Test {
    for (name, model, file, header) in [
        (
            "anthropic",
            "claude-sonnet-4-6",
            "anthropic.sse",
            "x-api-key: sk-test",
        ),
        (
            "google",
            "gemini-4-neon",
            "gemini.sse",
            "x-goog-api-key: sk-test",
        ),
    ] {
        let sse = std::fs::read(format!(
            "{}/tests/fixtures/{file}",
            env!("CARGO_MANIFEST_DIR")
        ))?;
        let (url, server) = serve(
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n",
            vec![sse],
            Duration::ZERO,
        )
        .await?;
        let mut provider = preset(name)?;
        provider.base_url = url;
        let req = ModelRequest {
            model: model.into(),
            system: None,
            messages: vec![Message {
                role: Role::User,
                parts: vec![Part::Text("hi".into())],
            }],
            tools: Vec::new(),
            max_tokens: Some(1000),
            effort: None,
            budget: None,
            clear: None,
            cache_key: None,
        };
        let key = Key::new("sk-test");
        let out: Vec<_> = stream(
            &http_client()?,
            &provider,
            Some(&key),
            &req,
            Duration::from_secs(5),
        )
        .await?
        .collect()
        .await;
        assert!(out.iter().all(Result::is_ok), "{name}: {out:?}");
        let raw = server.await??.to_lowercase();
        let head = raw.split("\r\n\r\n").next().unwrap_or_default();
        assert!(head.lines().any(|l| l == header), "{name}: {head}");
        assert!(!head.contains("authorization:"), "{name}: {head}");
        assert!(!head.contains("anthropic-beta:"), "{name}: {head}");
    }
    Ok(())
}

#[test]
fn an_old_login_file_is_ignored_until_logout_removes_it() -> Test {
    let dir = tmp("old-login")?;
    let old = "access = \"at\"\nrefresh = \"rt\"\nexpires = 99999999999999\n";
    let mut provider = preset("anthropic")?;
    provider.auth = plasma_provider::Auth::Key {
        env: "PLASMA_TEST_UNSET_ANTHROPIC".into(),
        header: None,
    };
    std::fs::write(dir.join("anthropic.toml"), old)?;
    std::fs::write(dir.join("chatgpt.toml"), old)?;
    assert!(matches!(
        key(&provider, &dir),
        Err(Error::MissingKey { .. })
    ));
    assert!(!provider.has_credentials(&dir));

    save_key(&dir, "anthropic", "sk-ant-test")?;
    assert_eq!(key(&provider, &dir)?, Some(Key::new("sk-ant-test")));
    assert_eq!(std::fs::read_to_string(dir.join("anthropic.toml"))?, old);

    logout_provider(&dir, "anthropic")?;
    assert!(!dir.join("anthropic").exists());
    assert!(!dir.join("anthropic.toml").exists());
    assert!(dir.join("chatgpt.toml").exists());
    logout_provider(&dir, "chatgpt")?;
    assert!(!dir.join("chatgpt.toml").exists());
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn builtin_presets_include_anthropic_opencode_and_popular_endpoints() {
    let names: Vec<String> = builtins().into_iter().map(|p| p.name).collect();
    for expected in [
        "anthropic",
        "openai",
        "google",
        "openrouter",
        "opencode",
        "opencode-go",
        "deepseek",
        "groq",
        "mistral",
        "xai",
        "together",
        "cerebras",
        "fireworks",
        "ollama",
        "lmstudio",
        "openai-compatible",
    ] {
        assert!(
            names.iter().any(|n| n == expected),
            "missing builtin preset {expected} in {names:?}"
        );
    }
}

#[test]
fn public_provider_types_preserve_send_and_sync_contracts() {
    fn assert_send<T: Send>() {}
    fn assert_send_sync<T: Send + Sync>() {}

    assert_send::<plasma_provider::DeltaStream>();
    assert_send_sync::<plasma_provider::Provider>();
    assert_send_sync::<plasma_provider::ModelRequest>();
    assert_send_sync::<plasma_provider::Key>();
    assert_send_sync::<plasma_provider::Error>();
}

#[test]
fn concurrent_save_key_uses_unique_private_temp_files() -> Test {
    let dir = tmp("save-key-race")?;
    let handles: Vec<_> = (0..8)
        .map(|i| {
            let dir = dir.clone();
            std::thread::spawn(move || {
                for j in 0..10 {
                    save_key(&dir, "openai", &format!("sk-{i}-{j}"))?;
                }
                Ok::<(), Error>(())
            })
        })
        .collect();
    for h in handles {
        h.join().map_err(|_| "thread panicked")??;
    }
    let saved = std::fs::read_to_string(dir.join("openai"))?;
    assert!(saved.starts_with("sk-"), "{saved}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(dir.join("openai"))?.permissions().mode() & 0o777,
            0o600
        );
    }
    for entry in std::fs::read_dir(&dir)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        assert!(!name.ends_with(".tmp"), "leftover temp file: {name}");
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
