use std::path::{Path, PathBuf};

use plasma_provider::{
    Auth, Error, Key, Price, Subscription, Usage, Wire, builtins, catalog, http_client, key,
    parse_cell,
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
            "claude",
            "chatgpt",
            "anthropic",
            "openai",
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
    assert_eq!(
        auth("claude"),
        Some(Auth::Subscription(Subscription::Claude))
    );
    assert_eq!(
        auth("chatgpt"),
        Some(Auth::Subscription(Subscription::ChatGpt))
    );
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
    cell.auth = Auth::Subscription(Subscription::Claude);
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
