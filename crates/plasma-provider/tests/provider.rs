use std::path::PathBuf;

use plasma_provider::{
    Auth, AuthSpec, Error, Key, Model, Patch, Patches, Price, Provider, Usage, Wire, builtins,
    catalog, http_client, key, models, read_patches, save_key,
};

type Test = Result<(), Box<dyn std::error::Error>>;

fn tmp(name: &str) -> std::io::Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("plasma-provider-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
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

[providers.acme]
wire = "openai-chat"
base_url = "https://api.acme.example/v1"
auth = { env = "ACME_API_KEY" }

[[providers.acme.models]]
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
    let acme = providers
        .iter()
        .find(|c| c.name == "acme")
        .ok_or("acme missing")?;
    assert!(matches!(&acme.auth, Auth::Key { env, .. } if env == "ACME_API_KEY"));
    assert_eq!(acme.price("llama").map(|p| p.output), Some(0.6));
    Ok(())
}

#[test]
fn current_direct_models_have_a_built_in_price() -> Test {
    let builtin = |name: &str| {
        builtins()
            .into_iter()
            .find(|c| c.name == name)
            .ok_or("missing provider")
    };
    let anthropic = builtin("anthropic")?;
    let openai = builtin("openai")?;
    let google = builtin("google")?;
    for (provider, id, want) in [
        (&anthropic, "claude-fable-5-2", [8.0, 0.2, 10.0, 40.0]),
        (&anthropic, "claude-opus-5-6", [4.0, 0.2, 5.0, 20.0]),
        (&anthropic, "claude-sonnet-5-6", [2.0, 0.1, 2.5, 10.0]),
        (&anthropic, "claude-haiku-5-5", [0.1, 0.01, 0.125, 0.5]),
        (&openai, "gpt-6.3-astra", [8.0, 0.4, 10.0, 40.0]),
        (&openai, "gpt-6.2-sol", [2.0, 0.1, 2.5, 10.0]),
        (&openai, "gpt-6.1-terra", [1.0, 0.05, 1.25, 5.0]),
        (&openai, "gpt-6-luna", [0.1, 0.01, 0.125, 0.5]),
        (&google, "gemini-4-carbon", [4.0, 0.2, 0.0, 20.0]),
        (&google, "gemini-4-neon", [3.0, 0.15, 0.0, 15.0]),
        (&google, "gemini-4-hydrogen", [1.5, 0.075, 0.0, 7.5]),
        (&google, "gemini-helium", [1.5, 0.075, 0.0, 7.5]),
        (&google, "gemini-3.8-flash", [1.5, 0.15, 0.0, 7.5]),
        (&google, "gemini-3.6-flash", [1.5, 0.15, 0.0, 7.5]),
        (&google, "gemini-3.5-flash-lite", [0.3, 0.03, 0.0, 2.5]),
        (
            &google,
            "models/gemini-3.1-pro-preview",
            [2.0, 0.2, 0.0, 12.0],
        ),
    ] {
        let got = provider
            .price(id)
            .map(|p| [p.input, p.cache_read, p.cache_write, p.output]);
        assert_eq!(got, Some(want), "{id}");
    }

    let close = |provider: &Provider, id: &str, usage: Usage, want: f64| {
        let got = provider.cost(id, &usage);
        assert!(
            got.is_some_and(|n| (n - want).abs() < 1e-9),
            "{id}: {got:?}, want {want}"
        );
    };
    let usage = |input, cache_read, output| Usage {
        input,
        cache_read,
        output,
        ..Usage::default()
    };
    close(
        &anthropic,
        "claude-haiku-5-5",
        usage(10_000, 100_000, 1_000),
        0.005 + 0.005 + 0.0025,
    );
    close(
        &openai,
        "gpt-6.2-sol",
        usage(272_000, 0, 1_000),
        0.544 + 0.01,
    );
    close(
        &openai,
        "gpt-6.2-sol",
        usage(272_001, 0, 1_000),
        1.088_004 + 0.015,
    );
    close(
        &google,
        "gemini-3.1-pro-preview",
        usage(200_001, 0, 1_000),
        0.800_004 + 0.018,
    );

    let own = Price {
        input: 1.0,
        output: 2.0,
        ..Price::default()
    };
    let mut configured = openai;
    configured.models.push(Model {
        id: "gpt-6.2-sol".into(),
        price: Some(own),
        ..Model::default()
    });
    assert_eq!(configured.price("gpt-6.2-sol"), Some(own));

    assert_eq!(anthropic.price("claude-opus-4-1"), None);
    assert_eq!(anthropic.price("claude-opus-5"), None);
    assert_eq!(anthropic.price("gpt-6.2-sol"), None);
    let mut gateway = anthropic;
    gateway.base_url = "https://gateway.example/v1".into();
    assert_eq!(gateway.price("claude-opus-5-6"), None);
    Ok(())
}

#[test]
fn old_subscription_config_is_an_error_that_names_the_setting() -> Test {
    let dir = tmp("old-subscriptions")?;
    let file = dir.join("config.toml");
    for (text, want) in [
        (
            "[providers.google]\noauth = { client_id = \"a\", client_secret = \"b\" }\n",
            "unknown field `oauth`",
        ),
        (
            "[providers.ultra]\nwire = \"google-interactions\"\n",
            "unknown variant `google-interactions`",
        ),
        (
            "[providers.chatgpt]\nmodels = [{ id = \"gpt-6-astra\" }]\n",
            "provider `chatgpt`: no `wire` and no preset of that name",
        ),
    ] {
        std::fs::write(&file, text)?;
        let err = read_patches(&file)
            .and_then(|p| catalog(&p, &file))
            .err()
            .ok_or("expected a config error")?
            .to_string();
        assert!(err.contains(want), "{err}");
        assert!(err.contains(&file.display().to_string()), "{err}");
    }
    Ok(())
}

#[test]
fn openai_context_windows_follow_the_models_guide() -> Test {
    let provider = builtins()
        .into_iter()
        .find(|c| c.name == "openai")
        .ok_or("openai")?;
    for (model, context) in [
        ("gpt-5.2", 272_000),
        ("gpt-5.4", 1_050_000),
        ("gpt-5.4-mini", 272_000),
        ("gpt-5.4-nano", 272_000),
        ("gpt-5.5", 1_050_000),
        ("gpt-5.6-sol", 922_000),
        ("gpt-6-sol", 922_000),
        ("gpt-6.2-astra", 922_000),
    ] {
        assert_eq!(provider.spec(model).context, Some(context), "{model}");
    }
    let google = builtins()
        .into_iter()
        .find(|c| c.name == "google")
        .ok_or("google")?;
    assert_eq!(google.wire, Wire::Gemini);
    assert_eq!(
        google.base_url,
        "https://generativelanguage.googleapis.com/v1beta"
    );
    for (model, output, context) in [
        ("gemini-4-carbon", 65_536, 1_048_576),
        ("gemini-4-neon", 65_536, 1_048_576),
        ("gemini-4-hydrogen", 65_536, 1_048_576),
        ("gemini-3.8-flash", 65_536, 1_048_576),
        ("gemini-3.1-pro-preview", 65_536, 1_048_576),
        ("gemini-2.5-pro", 65_536, 1_048_576),
        ("gemini-2.0-flash", 8_192, 1_048_576),
    ] {
        let s = google.spec(model);
        assert_eq!(s.output, Some(output), "{model}");
        assert_eq!(s.context, Some(context), "{model}");
    }
    Ok(())
}

#[test]
fn google_preset_checks_gemini_and_google_env_vars_before_saved_key() -> Test {
    const NAME: &str = "google_preset_checks_gemini_and_google_env_vars_before_saved_key";
    const STAGE: &str = "PLASMA_TEST_GOOGLE_KEY_STAGE";
    if std::env::var_os(STAGE).is_none() {
        for (stage, env_pairs, want) in [
            (
                "gemini",
                vec![
                    ("GEMINI_API_KEY", "k-gemini"),
                    ("GOOGLE_GENERATIVE_AI_API_KEY", "k-gai"),
                ],
                "k-gemini",
            ),
            (
                "gai",
                vec![
                    ("GOOGLE_GENERATIVE_AI_API_KEY", "k-gai"),
                    ("GOOGLE_API_KEY", "k-google"),
                ],
                "k-gai",
            ),
            ("google", vec![("GOOGLE_API_KEY", "k-google")], "k-google"),
            ("saved", vec![], "k-saved"),
        ] {
            let mut cmd = std::process::Command::new(std::env::current_exe()?);
            cmd.args(["--exact", NAME])
                .env_remove("GEMINI_API_KEY")
                .env_remove("GOOGLE_GENERATIVE_AI_API_KEY")
                .env_remove("GOOGLE_API_KEY")
                .env(STAGE, format!("{stage}:{want}"));
            for (k, v) in env_pairs {
                cmd.env(k, v);
            }
            let out = cmd.output()?;
            assert!(
                out.status.success(),
                "{stage}: {}",
                String::from_utf8_lossy(&out.stdout)
            );
        }
        return Ok(());
    }
    let stage = std::env::var(STAGE)?;
    let (name, want) = stage.split_once(':').ok_or("stage")?;
    let dir = tmp(&format!("google-{name}"))?;
    std::fs::write(dir.join("google"), "k-saved\n")?;
    let google = builtins()
        .into_iter()
        .find(|c| c.name == "google")
        .ok_or("google")?;
    assert_eq!(key(&google, &dir)?, Some(Key::new(want)));
    Ok(())
}

#[test]
fn key_resolution() -> Test {
    let dir = tmp("keys")?;
    let mut provider = builtins()
        .into_iter()
        .find(|c| c.name == "openrouter")
        .ok_or("openrouter")?;
    provider.auth = Auth::Key {
        env: "PLASMA_TEST_UNSET_OPENROUTER".into(),
        header: None,
    };
    assert!(
        matches!(key(&provider, &dir), Err(Error::MissingKey { env, .. }) if env == "PLASMA_TEST_UNSET_OPENROUTER")
    );
    std::fs::write(dir.join("openrouter"), "sk-or-secret\n")?;
    assert_eq!(key(&provider, &dir)?, Some(Key::new("sk-or-secret")));
    assert_eq!(format!("{:?}", Key::new("sk-or-secret")), "Key(<redacted>)");
    provider.auth = Auth::None;
    assert_eq!(key(&provider, &dir)?, None);
    Ok(())
}

#[test]
fn an_empty_env_var_leaves_the_saved_key_in_use() -> Test {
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
    assert_eq!(key(&provider, &dir)?, Some(Key::new("sk-saved")));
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
    let provider = patch.apply("my-box", None, &cfg)?;
    assert_eq!(provider.wire, Wire::OpenaiChat);
    assert_eq!(provider.base_url, base.trim_end_matches('/'));
    assert!(matches!(&provider.auth, Auth::Key { env, .. } if env == "MY_BOX_API_KEY"));

    let creds = dir.join("creds");
    save_key(&creds, "my-box", " sk-local\n")?;
    let http = http_client()?;
    let k = key(&provider, &creds)?;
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

#[tokio::test]
async fn the_anthropic_model_list_drops_retired_models() -> Test {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}/v1", listener.local_addr()?);
    let server = tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (mut sock, _) = listener.accept().await?;
        let mut buf = vec![0u8; 4096];
        let _ = sock.read(&mut buf).await?;
        let body = r#"{"data":[{"id":"claude-active","lifecycle":"active"},{"id":"claude-old","lifecycle":"deprecated"},{"id":"claude-gone","lifecycle":"retired"},{"id":"claude-bare"}],"has_more":false}"#;
        sock.write_all(
            format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        )
        .await?;
        std::io::Result::Ok(())
    });
    let mut provider = builtins()
        .into_iter()
        .find(|c| c.name == "anthropic")
        .ok_or("anthropic")?;
    provider.base_url = base;
    let ids: Vec<String> = models(&http_client()?, &provider, Some(&Key::new("sk-ant")))
        .await?
        .into_iter()
        .map(|m| m.id)
        .collect();
    server.await??;
    assert_eq!(ids, ["claude-active", "claude-old", "claude-bare"]);
    Ok(())
}

#[test]
fn a_provider_declares_each_models_reasoning_levels() -> Test {
    let dir = tmp("efforts")?;
    let file = dir.join("config.toml");
    let p = patches(
        r#"
[providers.gateway]
wire = "openai-chat"
base_url = "https://gateway.test"
style = "openrouter"
discovery = "litellm"

[[providers.gateway.models]]
id = "m1"
efforts = ["none", "low", "xhigh", "ultra"]
default = "low"
"#,
    )?;
    let providers = catalog(&p, &file)?;
    let c = providers
        .iter()
        .find(|c| c.name == "gateway")
        .ok_or("gateway missing")?;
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
        ("gpt-6-sol", &to_max, "medium"),
        ("gpt-6-luna", &to_max, "medium"),
        ("openai/gpt-6.1-terra", &to_max, "medium"),
        ("gpt-6.1-sol", &to_max[1..], "medium"),
        ("gpt-6-astra", &to_max[1..], "medium"),
        ("gpt-6.2-astra", &to_max[1..], "medium"),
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
    for bad_wire in ["carrier-pigeon", "bedrock"] {
        assert!(
            patches(&format!(
                "[providers.c]\nwire = \"{bad_wire}\"\nbase_url = \"http://x/v1\"\n"
            ))
            .is_err(),
            "{bad_wire}"
        );
    }
    assert!(patches("[providers.c]\nwire = \"gemini\"\nbase_url = \"http://x/v1beta\"\n").is_ok());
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

[providers.openrouter]
[[providers.openrouter.models]]
id = "meta-llama/llama-3.3-70b-instruct"
price = { input = 0.59, output = 0.79 }
[[providers.openrouter.models]]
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
    let openrouter = providers
        .iter()
        .find(|c| c.name == "openrouter")
        .ok_or("openrouter missing")?;
    assert_eq!(openrouter.base_url, "https://openrouter.ai/api/v1");
    assert!(matches!(&openrouter.auth, Auth::Key { env, .. } if env == "OPENROUTER_API_KEY"));
    assert_eq!(
        openrouter
            .price("meta-llama/llama-3.3-70b-instruct")
            .map(|p| p.input),
        Some(0.59)
    );
    assert_eq!(openrouter.price("local-only").map(|p| p.input), None);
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
fn configured_efforts_on_budget_anthropic_model_preserve_budget_think_mode() -> Test {
    let dir = tmp("anthropic-think-inherit")?;
    let file = dir.join("config.toml");
    let p = patches(
        r#"
[providers.anthropic]
[[providers.anthropic.models]]
id = "claude-sonnet-4-5"
efforts = ["low", "high"]
"#,
    )?;
    let providers = catalog(&p, &file)?;
    let ant = providers
        .iter()
        .find(|c| c.name == "anthropic")
        .ok_or("anthropic missing")?;
    let levels = ant.levels("claude-sonnet-4-5");
    assert_eq!(levels.source, plasma_provider::Source::Config);
    assert_eq!(levels.think, Some(plasma_provider::Think::Budget));
    let mut req = plasma_provider::ModelRequest {
        model: "claude-sonnet-4-5".into(),
        system: None,
        messages: Vec::new(),
        tools: Vec::new(),
        max_tokens: None,
        effort: None,
        budget: None,
        clear: None,
        cache_key: None,
    };
    ant.tune(&mut req, &plasma_provider::Effort::HIGH);
    assert_eq!(req.effort, None);
    assert_eq!(req.budget, Some(16_384));
    Ok(())
}
