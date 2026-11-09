use std::path::{Path, PathBuf};

use plasma_provider::{
    Auth, Error, Key, Price, Usage, Wire, builtins, catalog, http_client, install, key, models,
    parse_cell, save_key,
};

type Test = Result<(), Box<dyn std::error::Error>>;

fn tmp(name: &str) -> std::io::Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("plasma-provider-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn write_cell(dir: &Path, name: &str, body: &str) -> std::io::Result<PathBuf> {
    let p = dir.join(name).join("cell.toml");
    std::fs::create_dir_all(dir.join(name))?;
    std::fs::write(&p, body)?;
    Ok(p)
}

#[test]
fn builtin_cells() {
    let names: Vec<String> = builtins().into_iter().map(|c| c.name).collect();
    assert_eq!(
        names,
        [
            "chatgpt",
            "anthropic",
            "openai",
            "opencode-go",
            "openai-compatible",
            "gemini",
            "openrouter",
            "groq",
            "deepseek",
            "mistral",
            "xai",
            "ollama",
            "lmstudio"
        ]
    );
    let all = builtins();
    let wire = |n: &str| all.iter().find(|c| c.name == n).map(|c| c.wire);
    assert_eq!(wire("anthropic"), Some(Wire::Anthropic));
    assert_eq!(wire("openai"), Some(Wire::OpenaiResponses));
    assert_eq!(wire("gemini"), Some(Wire::OpenaiChat));
    let auth = |n: &str| all.iter().find(|c| c.name == n).map(|c| c.auth.clone());
    assert_eq!(auth("chatgpt"), Some(Auth::ChatGpt));
    assert!(matches!(auth("anthropic"), Some(Auth::Key { .. })));
    assert_eq!(wire("chatgpt"), Some(Wire::OpenaiResponses));
}

#[test]
fn missing_cells_dir_yields_builtins() -> Test {
    let cells = catalog(&std::env::temp_dir().join("plasma-provider-does-not-exist"))?;
    assert_eq!(cells.len(), builtins().len());
    Ok(())
}

#[test]
fn installed_cell_overrides_builtin() -> Test {
    let dir = tmp("override")?;
    write_cell(
        &dir,
        "openai-compatible",
        "kind = \"provider\"\nwire = \"openai-chat\"\nbase_url = \"http://gpu:9000/v1/\"\n",
    )?;
    write_cell(
        &dir,
        "together",
        r#"
kind = "provider"
wire = "openai-chat"
base_url = "https://api.together.xyz/v1"
auth = { env = "TOGETHER_API_KEY" }

[headers]
x-team = "core"

[[models]]
id = "llama"
price = { input = 0.2, output = 0.6 }
"#,
    )?;
    let cells = catalog(&dir)?;
    assert_eq!(cells.len(), builtins().len() + 1);
    let compat: Vec<_> = cells
        .iter()
        .filter(|c| c.name == "openai-compatible")
        .collect();
    assert_eq!(compat.len(), 1);
    assert_eq!(
        compat.first().map(|c| c.base_url.as_str()),
        Some("http://gpu:9000/v1")
    );
    let together = cells
        .iter()
        .find(|c| c.name == "together")
        .ok_or("together missing")?;
    assert_eq!(
        together.auth,
        Auth::Key {
            env: "TOGETHER_API_KEY".into(),
            header: None
        }
    );
    assert_eq!(
        together.headers,
        vec![("x-team".to_owned(), "core".to_owned())]
    );
    assert_eq!(together.price("llama").map(|p| p.output), Some(0.6));
    Ok(())
}

#[test]
fn malformed_cell_names_the_file() -> Test {
    let dir = tmp("malformed")?;
    let p = write_cell(
        &dir,
        "broken",
        "kind = \"provider\"\nwire = \"carrier-pigeon\"\n",
    )?;
    match catalog(&dir) {
        Err(Error::Cell { path, .. }) => assert_eq!(path, p),
        other => return Err(format!("expected a cell error, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn unknown_kind_is_rejected() -> Test {
    let dir = tmp("kind")?;
    let p = write_cell(
        &dir,
        "tool",
        "kind = \"tool\"\nwire = \"anthropic\"\nbase_url = \"x\"\n",
    )?;
    let err = parse_cell(&p).err().ok_or("expected an error")?;
    assert!(err.to_string().contains("unknown kind `tool`"), "{err}");
    assert!(err.to_string().contains("cell.toml"), "{err}");
    Ok(())
}

#[tokio::test]
async fn key_resolution() -> Test {
    let http = http_client()?;
    let dir = tmp("keys")?;
    let mut cell = builtins()
        .into_iter()
        .find(|c| c.name == "groq")
        .ok_or("groq")?;
    cell.auth = Auth::Key {
        env: "PLASMA_TEST_UNSET_GROQ".into(),
        header: None,
    };
    assert!(
        matches!(key(&http, &cell, &dir).await, Err(Error::MissingKey { env, .. }) if env == "PLASMA_TEST_UNSET_GROQ")
    );
    std::fs::write(dir.join("groq"), "gsk-secret\n")?;
    assert_eq!(key(&http, &cell, &dir).await?, Some(Key::new("gsk-secret")));
    assert_eq!(format!("{:?}", Key::new("gsk-secret")), "Key(<redacted>)");
    cell.auth = Auth::ChatGpt;
    assert!(
        matches!(key(&http, &cell, &dir).await, Err(Error::Auth(m)) if m.contains("not logged in"))
    );
    cell.auth = Auth::None;
    assert_eq!(key(&http, &cell, &dir).await?, None);
    Ok(())
}

#[test]
fn usage_cost() {
    let u = Usage {
        input: 1_000_000,
        output: 500_000,
        cache_read: 2_000_000,
        cache_write: 0,
        reasoning: 0,
    };
    let p = Price {
        input: 3.0,
        output: 15.0,
        cache_read: 0.3,
        cache_write: 3.75,
    };
    assert!((u.cost(&p) - 11.1).abs() < 1e-9);
}

#[tokio::test]
async fn a_custom_cell_reads_its_saved_key_and_lists_models() -> Test {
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

    assert!(install(&dir.join("cells"), "Bad Name", &base, true).is_err());
    assert!(install(&dir.join("cells"), "box", "ftp://x", true).is_err());
    let cell = install(&dir.join("cells"), "my-box", &base, true)?;
    assert_eq!(cell.wire, Wire::OpenaiChat);
    assert_eq!(cell.base_url, base.trim_end_matches('/'));
    assert!(matches!(&cell.auth, Auth::Key { env, .. } if env == "MY_BOX_API_KEY"));
    assert!(
        catalog(&dir.join("cells"))?
            .iter()
            .any(|c| c.name == "my-box")
    );

    let creds = dir.join("creds");
    save_key(&creds, "my-box", " sk-local\n")?;
    let http = http_client()?;
    let k = key(&http, &cell, &creds).await?;
    assert_eq!(k, Some(Key::new("sk-local")));
    let ids: Vec<String> = models(&http, &cell, k.as_ref())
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
fn a_cell_declares_each_models_reasoning_levels() -> Test {
    let dir = tmp("efforts")?;
    write_cell(
        &dir,
        "varco",
        r#"
kind = "provider"
wire = "openai-chat"
base_url = "https://gateway.test"
style = "openrouter"
discovery = "litellm"

[[models]]
id = "m1"
efforts = ["none", "low", "xhigh", "ultra"]
default = "low"

[[models]]
id = "m2"
reasoning = false

[[models]]
id = "m3"
effort = "high"
"#,
    )?;
    let cells = catalog(&dir)?;
    let c = cells
        .iter()
        .find(|c| c.name == "varco")
        .ok_or("varco missing")?;
    assert_eq!(c.reasoning.style, plasma_provider::Style::Openrouter);
    assert_eq!(c.reasoning.discovery, plasma_provider::Discovery::Litellm);
    let names = |m: &str| -> Vec<String> {
        c.levels(m)
            .efforts
            .iter()
            .map(|e| e.as_str().to_owned())
            .collect()
    };
    assert_eq!(names("m1"), ["none", "low", "xhigh", "ultra"]);
    assert_eq!(
        c.levels("m1")
            .default
            .as_ref()
            .map(|e| e.as_str().to_owned()),
        Some("low".to_owned())
    );
    assert!(names("m2").is_empty());
    assert_eq!(names("m3"), ["low", "medium", "high"]);
    assert_eq!(c.levels("m1").source, plasma_provider::Source::Cell);
    let by_name = |n: &str| {
        cells
            .iter()
            .find(|c| c.name == n)
            .map(|c| c.reasoning.style)
    };
    assert_eq!(
        by_name("openrouter"),
        Some(plasma_provider::Style::Openrouter)
    );
    assert_eq!(by_name("deepseek"), Some(plasma_provider::Style::Deepseek));
    assert_eq!(by_name("openai"), Some(plasma_provider::Style::Default));
    Ok(())
}

#[test]
fn bad_declared_levels_name_the_file_and_model() -> Test {
    for (name, body, want) in [
        ("label", "efforts = [\"very high\"]", "effort label"),
        (
            "default",
            "efforts = [\"low\"]\ndefault = \"high\"",
            "not one of its efforts",
        ),
        ("lonely", "default = \"high\"", "`default` needs `efforts`"),
    ] {
        let dir = tmp(&format!("bad-{name}"))?;
        let p = write_cell(
            &dir,
            "c",
            &format!(
                "kind = \"provider\"\nwire = \"openai-chat\"\nbase_url = \"x\"\n[[models]]\nid = \"m\"\n{body}\n"
            ),
        )?;
        match catalog(&dir) {
            Err(Error::Cell { path, msg }) => {
                assert_eq!(path, p);
                assert!(msg.contains(want), "{msg}");
            }
            other => return Err(format!("expected a cell error, got {other:?}").into()),
        }
    }
    Ok(())
}
