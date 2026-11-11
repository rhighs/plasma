use std::path::{Path, PathBuf};
use std::process::Command;

use aclp::events::InputSubmittedParams;
use aclp::{Callbacks, Discovery, Server, ServerOptions};
use tokio::net::TcpListener;

type R<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

struct Out {
    ok: bool,
    text: String,
}

fn plasma(home: &Path, cwd: &Path, args: &[&str]) -> R<Out> {
    let out = Command::new(env!("CARGO_BIN_EXE_plasma"))
        .args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("PLASMA_MODEL")
        .output()?;
    Ok(Out {
        ok: out.status.success(),
        text: format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    })
}

async fn run(home: PathBuf, cwd: PathBuf, args: Vec<String>) -> R<Out> {
    tokio::task::spawn_blocking(move || {
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        plasma(&home, &cwd, &a)
    })
    .await?
}

async fn endpoint() -> R<String> {
    let schema = plasma_kernel::result_schema()?;
    let cbs = Callbacks::new().request(&schema, |_: InputSubmittedParams| async {
        Ok::<_, std::convert::Infallible>(serde_json::json!({}))
    });
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    let opts = ServerOptions::new()
        .discovery(Discovery::new(format!("{base}/events")).name("Style Server"));
    tokio::spawn(Server::new(cbs, opts)?.serve(listener, std::future::pending()));
    Ok(format!("{base}/events"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn add_finds_the_server_then_list_toggle_test_and_remove_keep_the_file() -> R {
    let url = endpoint().await?;
    let home = tempfile::tempdir()?;
    let repo = home.path().join("repo");
    std::fs::create_dir_all(repo.join(".plasma"))?;
    let file = repo.join(".plasma/config.toml");
    std::fs::write(&file, "# mine\nmodel = \"a/b\"\n")?;
    let go = |args: &[&str]| {
        run(
            home.path().into(),
            repo.clone(),
            args.iter().map(|a| (*a).to_owned()).collect(),
        )
    };

    let out = go(&["aclp", "add", "style", &url]).await?;
    assert!(out.ok, "{}", out.text);
    assert!(
        out.text
            .contains("found Style Server accepting input.submitted (request)"),
        "{}",
        out.text
    );
    assert!(out.text.contains("added `style`"), "{}", out.text);
    assert!(out.text.contains("not trusted yet"), "{}", out.text);
    assert!(
        out.text.contains("registered with the server"),
        "{}",
        out.text
    );
    let text = std::fs::read_to_string(&file)?;
    assert!(
        text.starts_with("# mine\nmodel = \"a/b\"\n\n[[aclp]]\nname = \"style\""),
        "{text}"
    );
    assert!(text.contains("events = [\"input.submitted\"]"));

    let list = go(&["aclp", "list"]).await?;
    assert!(list.text.contains("untrusted"), "{}", list.text);
    go(&["trust"]).await?;
    let list = go(&["aclp", "list"]).await?;
    assert!(
        list.text.contains("style")
            && list.text.contains("enabled")
            && list.text.contains("request"),
        "{}",
        list.text
    );
    assert!(!list.text.contains("k=secret"));

    assert!(go(&["aclp", "remove", "style"]).await?.ok);
    let text = std::fs::read_to_string(&file)?;
    assert_eq!(text, "# mine\nmodel = \"a/b\"\n", "{text:?}");
    let gone = go(&["aclp", "remove", "style"]).await?;
    assert!(
        !gone.ok && gone.text.contains("no ACLP server named `style`"),
        "{}",
        gone.text
    );
    Ok(())
}
