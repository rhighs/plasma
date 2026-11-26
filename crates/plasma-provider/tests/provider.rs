use std::path::{Path, PathBuf};

use plasma_provider::{
    Auth, AuthSpec, Discovery, Error, Key, Patch, Patches, Provider, Style, Wire, builtins,
    catalog, delete_provider, http_client, key, migrate_cells, migrated_backups, models,
    read_patches, save_key,
};

type Test = Result<(), Box<dyn std::error::Error>>;

fn tmp(name: &str) -> std::io::Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("plasma-provider-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn write_legacy(dir: &Path, name: &str, body: &str) -> std::io::Result<PathBuf> {
    let p = dir.join(name).join("cell.toml");
    std::fs::create_dir_all(dir.join(name))?;
    std::fs::write(&p, body)?;
    Ok(p)
}

#[test]
fn config_provider_overrides_builtin() -> Test {
    let dir = tmp("override")?;
    let file = dir.join("config.toml");
    let p = patches(
        r#"
[providers.openai-compatible]
wire = "openai-chat"
base_url = "http://gpu:9000/v1/"

[providers.together]
wire = "openai-chat"
base_url = "https://api.together.xyz/v1"
auth = { env = "TOGETHER_API_KEY" }

[[providers.together.models]]
id = "llama"
price = { input = 0.2, output = 0.6 }
"#,
    )?;
    let providers = catalog(&p, &file)?;
    assert_eq!(providers.len(), builtins().len() + 1);
    let compat = providers.iter().find(|c| c.name == "openai-compatible");
    assert_eq!(
        compat.map(|c| c.base_url.as_str()),
        Some("http://gpu:9000/v1")
    );
    let together = providers
        .iter()
        .find(|c| c.name == "together")
        .ok_or("together missing")?;
    assert!(matches!(&together.auth, Auth::Key { env, .. } if env == "TOGETHER_API_KEY"));
    assert_eq!(together.price("llama").map(|p| p.output), Some(0.6));
    Ok(())
}

#[test]
fn openai_context_windows_follow_the_models_guide() -> Test {
    let provider = builtins()
        .into_iter()
        .find(|c| c.name == "openai")
        .ok_or("openai")?;
    for (model, context) in [
        ("gpt-5.2", 400_000),
        ("gpt-5.4", 1_050_000),
        ("gpt-5.4-mini", 400_000),
        ("gpt-5.4-nano", 400_000),
        ("gpt-5.5", 1_050_000),
        ("gpt-5.6-sol", 1_050_000),
        ("gpt-6.2-astra", 1_050_000),
    ] {
        assert_eq!(provider.spec(model).context, Some(context), "{model}");
    }
    Ok(())
}

#[tokio::test]
async fn key_resolution() -> Test {
    let http = http_client()?;
    let dir = tmp("keys")?;
    let mut provider = builtins()
        .into_iter()
        .find(|c| c.name == "groq")
        .ok_or("groq")?;
    provider.auth = Auth::Key {
        env: "PLASMA_TEST_UNSET_GROQ".into(),
        header: None,
    };
    assert!(
        matches!(key(&http, &provider, &dir).await, Err(Error::MissingKey { env, .. }) if env == "PLASMA_TEST_UNSET_GROQ")
    );
    std::fs::write(dir.join("groq"), "gsk-secret\n")?;
    assert_eq!(
        key(&http, &provider, &dir).await?,
        Some(Key::new("gsk-secret"))
    );
    assert_eq!(format!("{:?}", Key::new("gsk-secret")), "Key(<redacted>)");
    provider.auth = Auth::ChatGpt;
    assert!(
        matches!(key(&http, &provider, &dir).await, Err(Error::Auth(m)) if m.contains("not logged in"))
    );
    provider.auth = Auth::None;
    assert_eq!(key(&http, &provider, &dir).await?, None);
    Ok(())
}

#[tokio::test]
async fn an_empty_env_var_leaves_the_saved_key_in_use() -> Test {
    const NAME: &str = "an_empty_env_var_leaves_the_saved_key_in_use";
    const VAR: &str = "PLASMA_TEST_EMPTY_KEY";
    if std::env::var_os(VAR).is_none() {
        for empty in ["", "  "] {
            let out = std::process::Command::new(std::env::current_exe()?)
                .args(["--exact", NAME])
                .env(VAR, empty)
                .output()?;
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stdout)
            );
        }
        return Ok(());
    }
    let dir = tmp("empty-env")?;
    std::fs::write(dir.join("openai"), "sk-saved\n")?;
    let mut provider = builtins()
        .into_iter()
        .find(|c| c.name == "openai")
        .ok_or("openai")?;
    provider.auth = Auth::Key {
        env: VAR.into(),
        header: None,
    };
    assert_eq!(
        key(&http_client()?, &provider, &dir).await?,
        Some(Key::new("sk-saved"))
    );
    Ok(())
}

#[tokio::test]
async fn a_custom_provider_reads_its_saved_key_and_lists_models() -> Test {
    let dir = tmp("custom")?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}/v1/", listener.local_addr()?);
    let server = tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (mut sock, _) = listener.accept().await?;
        let mut buf = vec![0u8; 4096];
        let n = sock.read(&mut buf).await?;
        let body = r#"{"data":[{"id":"b"},{"id":"a"}]}"#;
        sock.write_all(
            format!(
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        )
        .await?;
        std::io::Result::Ok(String::from_utf8_lossy(&buf[..n]).into_owned())
    });

    let cfg = dir.join("config.toml");
    let bad_name = Patch {
        wire: Some(Wire::OpenaiChat),
        base_url: Some(base.clone()),
        ..Patch::default()
    };
    assert!(bad_name.apply("Bad Name", None, &cfg).is_err());
    let bad_url = Patch {
        wire: Some(Wire::OpenaiChat),
        base_url: Some("ftp://x".into()),
        ..Patch::default()
    };
    assert!(bad_url.apply("box", None, &cfg).is_err());
    let patch = Patch {
        wire: Some(Wire::OpenaiChat),
        base_url: Some(base.trim_end_matches('/').to_owned()),
        auth: Some(AuthSpec {
            env: "MY_BOX_API_KEY".into(),
            header: None,
        }),
        ..Patch::default()
    };
    plasma_provider::write_provider(&cfg, "my-box", &patch)?;
    let provider = catalog(&read_patches(&cfg)?, &cfg)?
        .into_iter()
        .find(|c| c.name == "my-box")
        .ok_or("my-box missing")?;
    assert_eq!(provider.wire, Wire::OpenaiChat);
    assert_eq!(provider.base_url, base.trim_end_matches('/'));
    assert!(matches!(&provider.auth, Auth::Key { env, .. } if env == "MY_BOX_API_KEY"));

    let creds = dir.join("creds");
    save_key(&creds, "my-box", " sk-local\n")?;
    let http = http_client()?;
    let k = key(&http, &provider, &creds).await?;
    assert_eq!(k, Some(Key::new("sk-local")));
    let ids: Vec<String> = models(&http, &provider, k.as_ref())
        .await?
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(ids, ["b", "a"], "in the order the provider lists them");
    let req = server.await??;
    assert!(req.starts_with("GET /v1/models "), "{req}");
    assert!(
        req.to_ascii_lowercase()
            .contains("authorization: bearer sk-local"),
        "{req}"
    );
    Ok(())
}

#[test]
fn a_provider_declares_each_models_reasoning_levels() -> Test {
    let dir = tmp("efforts")?;
    let file = dir.join("config.toml");
    let p = patches(
        r#"
[providers.varco]
wire = "openai-chat"
base_url = "https://gateway.test"
style = "openrouter"
discovery = "litellm"

[[providers.varco.models]]
id = "m1"
efforts = ["none", "low", "xhigh", "ultra"]
default = "low"
"#,
    )?;
    let providers = catalog(&p, &file)?;
    let c = providers
        .iter()
        .find(|c| c.name == "varco")
        .ok_or("varco missing")?;
    assert_eq!(c.reasoning.style, plasma_provider::Style::Openrouter);
    assert_eq!(c.reasoning.discovery, plasma_provider::Discovery::Litellm);
    let l = c.levels("m1");
    let names: Vec<&str> = l.efforts.iter().map(|e| e.as_str()).collect();
    assert_eq!(names, ["none", "low", "xhigh", "ultra"]);
    assert_eq!(l.default.as_ref().map(|e| e.as_str()), Some("low"));
    assert_eq!(l.source, plasma_provider::Source::Config);
    assert_eq!(serde_json::to_value(l.source)?, "config");
    assert_eq!(
        serde_json::from_str::<plasma_provider::Source>(r#""config""#)?,
        l.source
    );
    Ok(())
}

#[test]
fn openai_reasoning_levels_follow_the_models_guide() -> Test {
    let builtin = |name: &str| builtins().into_iter().find(|c| c.name == name);
    let openai = builtin("openai").ok_or("openai")?;
    let gateway = builtin("openai-compatible").ok_or("openai-compatible")?;
    let check = |provider: &Provider, model: &str, want: &[&str], default: &str| {
        let l = provider.levels(model);
        let got: Vec<&str> = l.efforts.iter().map(|e| e.as_str()).collect();
        assert_eq!(got, want, "{model}");
        assert_eq!(
            l.default.as_ref().map(|e| e.as_str()),
            Some(default),
            "{model}"
        );
        assert_eq!(l.source, plasma_provider::Source::Table, "{model}");
    };
    let to_xhigh = ["none", "low", "medium", "high", "xhigh"];
    let to_max = ["none", "low", "medium", "high", "xhigh", "max"];
    let pro = ["medium", "high", "xhigh"];
    for (model, want, default) in [
        ("gpt-5.2", &to_xhigh[..], "none"),
        ("gpt-5.4", &to_xhigh, "none"),
        ("openai/gpt-5.4-mini", &to_xhigh, "none"),
        ("gpt-5.4-nano", &to_xhigh, "none"),
        ("gpt-5.4-pro", &pro, "medium"),
        ("openai/gpt-5.4-pro", &pro, "medium"),
        ("gpt-5.5", &to_xhigh, "medium"),
        ("gpt-5.5-pro", &pro, "high"),
        ("gpt-5.6-sol", &to_max, "medium"),
        ("gpt-5.6-luna", &to_max, "medium"),
        ("openai/gpt-5.6-terra", &to_max, "medium"),
        (
            "gpt-6.2-astra",
            &["low", "medium", "high", "xhigh", "max"],
            "medium",
        ),
    ] {
        check(&openai, model, want, default);
    }
    for (model, want, default) in [
        ("gpt-5.4", &["none", "low", "medium", "high"][..], "none"),
        ("gpt-5.4-pro", &["medium", "high"], "medium"),
        ("gpt-5.5-pro", &["medium", "high"], "high"),
        ("gpt-5.6-sol", &["none", "low", "medium", "high"], "medium"),
    ] {
        check(&gateway, model, want, default);
    }
    Ok(())
}

#[test]
fn a_bad_provider_names_the_file_and_the_problem() -> Test {
    let dir = tmp("bad-provider")?;
    let file = dir.join("config.toml");
    assert!(
        patches("[providers.c]\nwire = \"carrier-pigeon\"\nbase_url = \"http://x/v1\"\n").is_err()
    );
    assert!(
        patches(
            "[providers.c]\nwire = \"openai-chat\"\nbase_url = \"http://x/v1\"\n[[providers.c.models]]\nid = \"m\"\nefforts = [\"very high\"]\n"
        )
        .is_err()
    );
    let model = "[providers.c]\nwire = \"openai-chat\"\nbase_url = \"http://x/v1\"\n[[providers.c.models]]\nid = \"m\"\n";
    for (name, body, want) in [
        (
            "default",
            format!("{model}efforts = [\"low\"]\ndefault = \"high\""),
            "not one of its efforts",
        ),
        (
            "lonely",
            format!("{model}default = \"high\""),
            "`default` needs `efforts`",
        ),
        (
            "anthropic-switch",
            format!("{model}wire = \"anthropic\""),
            "switches only between openai-chat and openai-responses",
        ),
    ] {
        let p = patches(&body)?;
        match catalog(&p, &file) {
            Err(Error::Config { path, msg }) => {
                assert_eq!(path, file);
                assert!(msg.contains(want), "{name}: {msg}");
            }
            other => return Err(format!("expected a config error, got {other:?}").into()),
        }
    }
    Ok(())
}

#[test]
fn a_models_wire_comes_from_its_provider_entry() -> Test {
    let dir = tmp("model-wire")?;
    let file = dir.join("config.toml");
    let p = patches(
        "[providers.gw]\nwire = \"openai-chat\"\nbase_url = \"http://gw/v1\"\n[[providers.gw.models]]\nid = \"gpt-6\"\nwire = \"openai-responses\"\n",
    )?;
    let providers = catalog(&p, &file)?;
    let gw = providers
        .iter()
        .find(|c| c.name == "gw")
        .ok_or("gw missing")?;
    assert_eq!(gw.wire_of("gpt-6"), Wire::OpenaiResponses);
    assert_eq!(gw.wire_of("other"), Wire::OpenaiChat);
    assert!(gw.takes_fast("gpt-6"));
    Ok(())
}

fn patches(toml: &str) -> Result<Patches, Box<dyn std::error::Error>> {
    #[derive(serde::Deserialize)]
    struct Wrapper {
        providers: Patches,
    }
    Ok(toml::from_str::<Wrapper>(toml)?.providers)
}

#[test]
fn a_config_table_overrides_a_preset_field_by_field() -> Test {
    let dir = tmp("patch-preset")?;
    let file = dir.join("config.toml");
    let p = patches(
        r#"
[providers.openai]
base_url = "https://proxy.example/v1/"

[providers.groq]
[[providers.groq.models]]
id = "llama-3.3-70b-versatile"
price = { input = 0.59, output = 0.79 }
[[providers.groq.models]]
id = "local-only"
"#,
    )?;
    let providers = catalog(&p, &file)?;
    let openai = providers
        .iter()
        .find(|c| c.name == "openai")
        .ok_or("openai missing")?;
    assert_eq!(openai.wire, Wire::OpenaiResponses);
    assert_eq!(openai.base_url, "https://proxy.example/v1");
    assert!(matches!(&openai.auth, Auth::Key { env, .. } if env == "OPENAI_API_KEY"));
    let groq = providers
        .iter()
        .find(|c| c.name == "groq")
        .ok_or("groq missing")?;
    assert_eq!(groq.base_url, "https://api.groq.com/openai/v1");
    assert!(matches!(&groq.auth, Auth::Key { env, .. } if env == "GROQ_API_KEY"));
    assert_eq!(
        groq.price("llama-3.3-70b-versatile").map(|p| p.input),
        Some(0.59)
    );
    assert_eq!(groq.price("local-only").map(|p| p.input), None);
    assert_eq!(providers.len(), builtins().len());
    Ok(())
}

#[test]
fn a_config_table_names_a_new_provider() -> Test {
    let dir = tmp("patch-new")?;
    let file = dir.join("config.toml");
    let p = patches(
        r#"
[providers.gateway]
wire = "openai-chat"
base_url = "http://gw:8000/v1/"
auth = { env = "GATEWAY_KEY", header = "x-gw-key" }
headers = { x-team = "core" }
style = "openrouter"
discovery = "litellm"

[[providers.gateway.models]]
id = "m1"
efforts = ["low", "high"]
default = "low"
context = 200000
max_output = 16000
"#,
    )?;
    let providers = catalog(&p, &file)?;
    let gw = providers
        .iter()
        .find(|c| c.name == "gateway")
        .ok_or("gateway missing")?;
    assert_eq!(gw.base_url, "http://gw:8000/v1");
    assert!(
        matches!(&gw.auth, Auth::Key { env, header } if env == "GATEWAY_KEY" && header.as_deref() == Some("x-gw-key"))
    );
    assert_eq!(gw.headers, vec![("x-team".into(), "core".into())]);
    assert_eq!(gw.reasoning.style, plasma_provider::Style::Openrouter);
    assert_eq!(gw.reasoning.discovery, plasma_provider::Discovery::Litellm);
    assert_eq!(gw.spec("m1").context, Some(200_000));
    assert_eq!(gw.spec("m1").output, Some(16_000));
    Ok(())
}

#[test]
fn a_config_provider_validates_fields_at_the_boundary() -> Test {
    let dir = tmp("patch-bad")?;
    let file = dir.join("config.toml");
    assert!(
        patches("[providers.gw]\nwire = \"openai-chat\"\nbase_url = \"http://gw/v1\"\nkind = \"provider\"\n")
            .is_err(),
        "unknown field `kind` must be rejected"
    );
    assert!(
        patches("[providers.gw]\nwire = \"carrier-pigeon\"\nbase_url = \"http://gw/v1\"\n")
            .is_err(),
        "bad wire must be rejected"
    );
    for (body, want) in [
        (
            "[providers.gateway]\nbase_url = \"http://gw/v1\"\n",
            "no `wire`",
        ),
        (
            "[providers.gateway]\nwire = \"openai-chat\"\n",
            "no `base_url`",
        ),
        (
            "[providers.\"Bad Name\"]\nwire = \"openai-chat\"\nbase_url = \"http://gw/v1\"\n",
            "lowercase",
        ),
        (
            "[providers.gateway]\nwire = \"openai-chat\"\nbase_url = \"ftp://gw/v1\"\n",
            "http(s) URL",
        ),
        (
            "[providers.gateway]\nwire = \"openai-chat\"\nbase_url = \"http://gw/v1\"\n[[providers.gateway.models]]\nid = \"m\"\nwire = \"anthropic\"\n",
            "switches only between openai-chat and openai-responses",
        ),
        (
            "[providers.gateway]\nwire = \"openai-chat\"\nbase_url = \"http://gw/v1\"\n[[providers.gateway.models]]\nid = \"m\"\ndefault = \"high\"\n",
            "needs `efforts`",
        ),
    ] {
        let p = patches(body)?;
        match catalog(&p, &file) {
            Err(Error::Config { path, msg }) => {
                assert_eq!(path, file);
                assert!(msg.contains(want), "{msg}");
            }
            other => return Err(format!("expected a config error, got {other:?}").into()),
        }
    }
    Ok(())
}

#[test]
fn migrate_cells_folds_varco_like_provider_preserving_comments_and_is_idempotent() -> Test {
    let dir = tmp("migrate-varco")?;
    let cfg_dir = dir.join("config/plasma");
    let legacy_dir = cfg_dir.join("cells");
    let cfg_file = dir.join("home/.plasma/config.toml");
    std::fs::create_dir_all(cfg_file.parent().ok_or("no parent")?)?;
    let seed = "# user settings\nmodel = \"varco/gpt-6.1-sol\" # keep inline comment\n\n[wording]\nregister = \"casual\"\n";
    std::fs::write(&cfg_file, seed)?;
    write_legacy(
        &legacy_dir,
        "varco",
        r#"
kind = "provider"
wire = "openai-responses"
base_url = "https://varco.example/v1/"
auth = { env = "VARCO_API_KEY", header = "x-varco-key" }
style = "openrouter"
discovery = "litellm"

[headers]
x-org = "acme"

[[models]]
id = "gpt-6.1-sol"
price = { input = 1.25, output = 5.0, cache_read = 0.25 }
max_output = 32000
context = 400000
efforts = ["low", "high", "max"]
default = "high"
mandatory = true
wire = "openai-chat"

[[models]]
id = "no-think"
reasoning = false
"#,
    )?;

    let m1 = migrate_cells(&legacy_dir, &cfg_file)?;
    assert_eq!(m1.moved, vec!["varco".to_owned()]);
    let backup = m1.backup.ok_or("backup missing")?;
    assert!(backup.is_dir());
    assert!(backup.join("varco/cell.toml").is_file());
    assert!(!legacy_dir.exists());
    assert_eq!(migrated_backups(&cfg_dir), vec![backup]);

    let after_text = std::fs::read_to_string(&cfg_file)?;
    assert!(after_text.starts_with(seed), "{after_text}");
    assert!(after_text.contains("[providers.varco]"), "{after_text}");
    assert!(
        after_text.contains("[[providers.varco.models]]"),
        "{after_text}"
    );

    let patches = read_patches(&cfg_file)?;
    let after = catalog(&patches, &cfg_file)?
        .into_iter()
        .find(|p| p.name == "varco")
        .ok_or("varco after")?;
    assert_eq!(after.wire, Wire::OpenaiResponses);
    assert_eq!(after.base_url, "https://varco.example/v1");
    assert!(
        matches!(&after.auth, Auth::Key { env, header } if env == "VARCO_API_KEY" && header.as_deref() == Some("x-varco-key"))
    );
    assert_eq!(after.headers, vec![("x-org".into(), "acme".into())]);
    assert_eq!(after.reasoning.style, Style::Openrouter);
    assert_eq!(after.reasoning.discovery, Discovery::Litellm);
    assert_eq!(after.wire_of("gpt-6.1-sol"), Wire::OpenaiChat);
    assert_eq!(after.spec("gpt-6.1-sol").context, Some(400_000));
    assert_eq!(after.spec("gpt-6.1-sol").output, Some(32_000));
    assert!(after.levels("gpt-6.1-sol").mandatory);
    assert!(after.levels("no-think").efforts.is_empty());

    // Running migration a second time is a no-op.
    let m2 = migrate_cells(&legacy_dir, &cfg_file)?;
    assert!(m2.moved.is_empty());
    assert!(m2.backup.is_none());
    assert_eq!(std::fs::read_to_string(&cfg_file)?, after_text);
    Ok(())
}

#[test]
fn migrate_cells_reports_conflict_and_leaves_both_untouched() -> Test {
    let dir = tmp("migrate-conflict")?;
    let legacy_dir = dir.join("config/plasma/cells");
    let cfg_file = dir.join("home/.plasma/config.toml");
    std::fs::create_dir_all(cfg_file.parent().ok_or("no parent")?)?;
    let seed = "# keep me\n[providers.box]\nwire = \"openai-chat\"\nbase_url = \"http://one/v1\"\n";
    std::fs::write(&cfg_file, seed)?;
    let legacy_file = write_legacy(
        &legacy_dir,
        "box",
        "kind = \"provider\"\nwire = \"openai-chat\"\nbase_url = \"http://two/v1\"\n",
    )?;
    match migrate_cells(&legacy_dir, &cfg_file) {
        Err(Error::Config { msg, .. }) => {
            assert!(msg.contains(&legacy_file.display().to_string()), "{msg}");
            assert!(msg.contains(&cfg_file.display().to_string()), "{msg}");
        }
        other => return Err(format!("expected conflict error, got {other:?}").into()),
    }
    assert!(legacy_file.is_file());
    assert_eq!(std::fs::read_to_string(&cfg_file)?, seed);
    Ok(())
}

#[test]
fn write_and_delete_provider_preserve_comments_and_round_trip() -> Test {
    let dir = tmp("edit-config")?;
    let cfg_file = dir.join("config.toml");
    let seed =
        "# top comment\nmodel = \"openai/gpt-5\" # inline\n\n[wording]\nregister = \"casual\"\n";
    std::fs::write(&cfg_file, seed)?;

    let patch = Patch {
        wire: Some(Wire::OpenaiChat),
        base_url: Some("http://127.0.0.1:8080/v1".into()),
        auth: Some(AuthSpec {
            env: "BOX_KEY".into(),
            header: None,
        }),
        style: Some(Style::Default),
        discovery: Some(Discovery::None),
        ..Patch::default()
    };
    plasma_provider::write_provider(&cfg_file, "box", &patch)?;
    let text = std::fs::read_to_string(&cfg_file)?;
    assert!(text.contains("# top comment"), "{text}");
    assert!(text.contains("# inline"), "{text}");
    assert_eq!(read_patches(&cfg_file)?.get("box"), Some(&patch));

    let updated = Patch {
        base_url: Some("http://127.0.0.1:9090/v1".into()),
        ..patch
    };
    plasma_provider::write_provider(&cfg_file, "box", &updated)?;
    let text = std::fs::read_to_string(&cfg_file)?;
    assert!(text.contains("# top comment"), "{text}");
    assert!(text.contains("9090"), "{text}");
    assert!(!text.contains("8080"), "{text}");
    assert_eq!(read_patches(&cfg_file)?.get("box"), Some(&updated));

    assert!(delete_provider(&cfg_file, "box")?);
    assert!(!delete_provider(&cfg_file, "box")?);
    let text = std::fs::read_to_string(&cfg_file)?;
    assert!(text.contains("# top comment"), "{text}");
    assert!(text.contains("[wording]"), "{text}");
    assert!(!read_patches(&cfg_file)?.contains_key("box"));
    Ok(())
}
