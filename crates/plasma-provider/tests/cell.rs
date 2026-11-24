use std::path::{Path, PathBuf};

use plasma_provider::{
    Auth, Cell, Error, Key, Wire, builtins, catalog, http_client, install, key, models, save_key,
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

[[models]]
id = "llama"
price = { input = 0.2, output = 0.6 }
"#,
    )?;
    let cells = catalog(&dir)?;
    assert_eq!(cells.len(), builtins().len() + 1);
    let compat = cells.iter().find(|c| c.name == "openai-compatible");
    assert_eq!(
        compat.map(|c| c.base_url.as_str()),
        Some("http://gpu:9000/v1")
    );
    let together = cells
        .iter()
        .find(|c| c.name == "together")
        .ok_or("together missing")?;
    assert!(matches!(&together.auth, Auth::Key { env, .. } if env == "TOGETHER_API_KEY"));
    assert_eq!(together.price("llama").map(|p| p.output), Some(0.6));
    Ok(())
}

#[test]
fn openai_context_windows_follow_the_models_guide() -> Test {
    let cell = builtins()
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
        assert_eq!(cell.spec(model).context, Some(context), "{model}");
    }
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
    let mut cell = builtins()
        .into_iter()
        .find(|c| c.name == "openai")
        .ok_or("openai")?;
    cell.auth = Auth::Key {
        env: VAR.into(),
        header: None,
    };
    assert_eq!(
        key(&http_client()?, &cell, &dir).await?,
        Some(Key::new("sk-saved"))
    );
    Ok(())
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
"#,
    )?;
    let cells = catalog(&dir)?;
    let c = cells
        .iter()
        .find(|c| c.name == "varco")
        .ok_or("varco missing")?;
    assert_eq!(c.reasoning.style, plasma_provider::Style::Openrouter);
    assert_eq!(c.reasoning.discovery, plasma_provider::Discovery::Litellm);
    let l = c.levels("m1");
    let names: Vec<&str> = l.efforts.iter().map(|e| e.as_str()).collect();
    assert_eq!(names, ["none", "low", "xhigh", "ultra"]);
    assert_eq!(l.default.as_ref().map(|e| e.as_str()), Some("low"));
    assert_eq!(l.source, plasma_provider::Source::Cell);
    Ok(())
}

#[test]
fn openai_reasoning_levels_follow_the_models_guide() -> Test {
    let builtin = |name: &str| builtins().into_iter().find(|c| c.name == name);
    let openai = builtin("openai").ok_or("openai")?;
    let gateway = builtin("openai-compatible").ok_or("openai-compatible")?;
    let check = |cell: &Cell, model: &str, want: &[&str], default: &str| {
        let l = cell.levels(model);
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
fn a_bad_cell_names_the_file_and_the_problem() -> Test {
    let model = "wire = \"openai-chat\"\nbase_url = \"x\"\n[[models]]\nid = \"m\"\n";
    for (name, body, want) in [
        (
            "wire",
            "wire = \"carrier-pigeon\"\n".to_owned(),
            "carrier-pigeon",
        ),
        (
            "kind",
            "kind = \"tool\"\nwire = \"anthropic\"\nbase_url = \"x\"\n".to_owned(),
            "unknown kind `tool`",
        ),
        (
            "label",
            format!("{model}efforts = [\"very high\"]"),
            "effort label",
        ),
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
        let dir = tmp(&format!("bad-{name}"))?;
        let body = if body.starts_with("kind") {
            body
        } else {
            format!("kind = \"provider\"\n{body}")
        };
        let p = write_cell(&dir, "c", &body)?;
        match catalog(&dir) {
            Err(Error::Cell { path, msg }) => {
                assert_eq!(path, p);
                assert!(msg.contains(want), "{name}: {msg}");
            }
            other => return Err(format!("expected a cell error, got {other:?}").into()),
        }
    }
    Ok(())
}

#[test]
fn a_models_wire_comes_from_its_cell_entry() -> Test {
    let dir = tmp("model-wire")?;
    write_cell(
        &dir,
        "gw",
        "kind = \"provider\"\nwire = \"openai-chat\"\nbase_url = \"http://gw/v1\"\n[[models]]\nid = \"gpt-6\"\nwire = \"openai-responses\"\n",
    )?;
    let cells = catalog(&dir)?;
    let gw = cells.iter().find(|c| c.name == "gw").ok_or("gw missing")?;
    assert_eq!(gw.wire_of("gpt-6"), Wire::OpenaiResponses);
    assert_eq!(gw.wire_of("other"), Wire::OpenaiChat);
    assert!(gw.takes_fast("gpt-6"));
    Ok(())
}
