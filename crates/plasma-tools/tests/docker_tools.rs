use std::time::Duration;

use plasma_tools::docker::Runner;
use plasma_tools::docker_tools::{run, specs, supports};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

#[tokio::test]
async fn allowlist_matches_schema_and_bad_requests_never_touch_docker() {
    let r = Runner {
        context: String::new(),
        daemon: String::new(),
        container: String::new(),
        network: String::new(),
        image: String::new(),
        image_id: String::new(),
    };
    let mut names: Vec<_> = specs().into_iter().map(|s| s.name).collect();
    names.sort();
    assert_eq!(names, ["edit", "read", "shell", "write"]);
    assert!(names.iter().all(|n| supports(n)));
    assert!(!supports("bash"));
    for (name, args) in [
        ("bash", json!({"command":"true"})),
        ("read", json!({"path":"/etc/passwd"})),
        ("write", json!({"path":"/workspace/../out", "content":""})),
        ("edit", json!({"path":"file", "old":"", "new":"x"})),
        ("shell", json!({"command":"true", "cwd":"../out"})),
        ("shell", json!({"command":"true", "timeout":0})),
        ("shell", json!({"wait":1})),
        ("shell", json!({"command":"true", "run_in_background":true})),
    ] {
        assert!(matches!(
            run(&r, name, args, CancellationToken::new()).await,
            Err(plasma_tools::Error::Unknown(_) | plasma_tools::Error::Args(_))
        ));
    }
}

struct Owned(Runner);
impl Drop for Owned {
    fn drop(&mut self) {
        if let Err(e) = self.0.remove() {
            eprintln!("sandbox cleanup: {e}");
        }
    }
}

async fn call(r: &Runner, name: &str, args: Value) -> Result<plasma_tools::Output> {
    Ok(run(r, name, args, CancellationToken::new()).await?)
}

#[tokio::test]
#[ignore = "requires a local Docker context and PLASMA_TEST_SANDBOX_IMAGE"]
async fn docker_files_shell_limits_and_interruption() -> Result {
    let image = std::env::var("PLASMA_TEST_SANDBOX_IMAGE")?;
    let context = std::env::var("PLASMA_TEST_DOCKER_CONTEXT").ok();
    let owned = Owned(Runner::create(context.as_deref(), Some(&image), "none")?);
    let r = &owned.0;
    let path = "sub/-'$(echo literal);`date`";
    let out = call(r, "write", json!({"path":path,"content":"one\ntwo\n"})).await?;
    assert!(out.change.is_none() && out.file.is_none());
    call(r, "edit", json!({"path":path,"old":"two","new":"three"})).await?;
    assert_eq!(
        call(r, "read", json!({"path":path,"offset":-1}))
            .await?
            .text
            .trim(),
        "2\tthree"
    );
    let out = call(r,"shell",json!({"cwd":"/workspace/sub", "command":"printf '%s:%s:%s' \"$PWD\" \"$HOME\" \"${PLASMA_TOOL_SECRET-unset}\"; exit 42"})).await?;
    assert_eq!(out.exit, Some(42));
    assert!(out.text.starts_with("/workspace/sub:/tmp:unset"));
    let out = call(
        r,
        "shell",
        json!({"command":"head -c 100000 /dev/zero | tr '\\000' '.'; echo tail >&2"}),
    )
    .await?;
    assert_eq!(out.metadata["truncated"], true);
    assert!(out.text.len() < 30_100 && out.text.contains("tail"));
    call(
        r,
        "shell",
        json!({"command":"ln -s /tmp link; mkfifo fifo"}),
    )
    .await?;
    assert!(
        call(r, "write", json!({"path":"link/escape","content":"no"}))
            .await
            .is_err()
    );
    assert!(call(r, "read", json!({"path":"fifo"})).await.is_err());
    let started = std::time::Instant::now();
    let out = call(
        r,
        "shell",
        json!({"command":"(sleep 60 &); setsid sleep 60 & echo out; exit 3", "timeout":30000}),
    )
    .await?;
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(out.exit, Some(3));
    assert!(
        out.text.starts_with("out\n(background processes stopped)"),
        "{}",
        out.text
    );
    assert!(r.running()?);
    let out = call(
        r,
        "shell",
        json!({"command":"cat /proc/[0-9]*/cmdline 2>/dev/null | tr '\\0' ' ' | grep -o 'sleep [6]0' | wc -l"}),
    )
    .await?;
    assert_eq!(out.exit, Some(0));
    assert!(out.text.starts_with("0\n"), "{}", out.text);
    let err = call(r, "shell", json!({"command":"sleep 60", "timeout":3000}))
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("timed out; sandbox stopped"),
        "{err}"
    );
    assert!(!r.running()?);
    r.start()?;
    let cancel = CancellationToken::new();
    let (result, ()) = tokio::join!(
        run(r, "shell", json!({"command":"sleep 60"}), cancel.clone()),
        async {
            tokio::time::sleep(Duration::from_secs(3)).await;
            cancel.cancel()
        }
    );
    let err = result.unwrap_err();
    assert!(
        err.to_string().contains("cancelled; sandbox stopped"),
        "{err}"
    );
    assert!(!r.running()?);
    Ok(())
}
