use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use plasma_workflow::{EnduranceCall, endurance_command};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

const OUTPUT: u64 = 1 << 20;

pub(super) async fn invoke(
    executable: &Path,
    call: &EnduranceCall,
    cancel: CancellationToken,
) -> Result<Value, String> {
    let words = endurance_command(&call.operation, &call.args)?;
    let input = call.args.to_string();
    if cancel.is_cancelled() {
        return Err("Endurance operation cancelled".into());
    }
    let mut child = Command::new(executable)
        .args(words)
        .args(["--as", "agent", "--input", "-", "--json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("cannot start Endurance CLI: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("Endurance stdin unavailable")?;
    let stdout = child.stdout.take().ok_or("Endurance stdout unavailable")?;
    let stderr = child.stderr.take().ok_or("Endurance stderr unavailable")?;
    let work = async {
        let write = async {
            stdin
                .write_all(input.as_bytes())
                .await
                .map_err(|e| e.to_string())?;
            stdin.shutdown().await.map_err(|e| e.to_string())?;
            drop(stdin);
            Ok::<(), String>(())
        };
        let (_, out, _) = tokio::try_join!(write, bounded(stdout), bounded(stderr))?;
        let status = child.wait().await.map_err(|e| e.to_string())?;
        if !status.success() {
            // CLI output may contain private authentication details; do not journal it on error.
            return Err(format!("Endurance CLI exited with {status}"));
        }
        serde_json::from_slice(&out).map_err(|_| "Endurance CLI returned invalid JSON".into())
    };
    let result = tokio::select! {
        biased;
        () = cancel.cancelled() => Err("Endurance operation cancelled".into()),
        result = tokio::time::timeout(Duration::from_secs(30), work) => {
            result.unwrap_or_else(|_| Err("Endurance CLI timed out".into()))
        }
    };
    if result.is_err() {
        let _ = child.kill().await;
        let _ = child.wait().await;
    }
    result
}

async fn bounded(reader: impl AsyncRead + Unpin) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    reader
        .take(OUTPUT + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > OUTPUT {
        return Err("Endurance CLI output exceeds 1 MiB".into());
    }
    Ok(bytes)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    type Test = Result<(), Box<dyn std::error::Error>>;

    fn cli(body: &str) -> Result<(tempfile::TempDir, std::path::PathBuf), std::io::Error> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("endurance");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n"))?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))?;
        Ok((dir, path))
    }

    fn call() -> EnduranceCall {
        EnduranceCall {
            run_id: "run".into(),
            key: "effect".into(),
            operation: "agent_get_identity".into(),
            args: serde_json::json!({}),
        }
    }

    #[tokio::test]
    async fn fixed_command_stdin_and_json() -> Test {
        let (_dir, path) = cli(
            r#"[ "$*" = 'agent get-identity --as agent --input - --json' ] || exit 2
[ "$(cat)" = '{}' ] || exit 3
printf '{"id":"agent"}'"#,
        )?;
        assert_eq!(
            invoke(&path, &call(), CancellationToken::new()).await?,
            serde_json::json!({"id":"agent"})
        );
        Ok(())
    }

    #[tokio::test]
    async fn malformed_and_failed_output() -> Test {
        for body in [
            "printf not-json",
            "printf '{\"id\":\"agent\"}'; exit 2",
            "head -c 1048577 /dev/zero",
        ] {
            let (_dir, path) = cli(body)?;
            assert!(
                invoke(&path, &call(), CancellationToken::new())
                    .await
                    .is_err()
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn cancellation_kills_and_reaps() -> Test {
        let (_dir, path) = cli("cat >/dev/null\nwhile :; do :; done")?;
        let cancel = CancellationToken::new();
        let call = call();
        let future = invoke(&path, &call, cancel.clone());
        let signal = async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            cancel.cancel();
        };
        let (result, ()) = tokio::join!(future, signal);
        assert!(matches!(result, Err(e) if e.contains("cancelled")));
        Ok(())
    }
}
