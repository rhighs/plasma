//! Reads that outnumber the process's file descriptors still complete.

#![cfg(unix)]

use plasma_kernel::{Config, Kernel, NewSession};

type Test = Result<(), Box<dyn std::error::Error>>;

const LIMIT: &str = "PLASMA_READER_PRESSURE";
const NAME: &str = "a_burst_of_reads_completes_with_almost_no_descriptors_left";
const READS: usize = 300;

async fn burst() -> Test {
    let tmp = tempfile::tempdir()?;
    let data = tmp.path().join("data");
    let k = Kernel::open(&data, Config::new(Vec::new(), data.join("cred")))?;
    let sid = k
        .create(NewSession {
            title: "reads".into(),
            directory: tmp.path().display().to_string(),
            ..NewSession::default()
        })
        .await?;
    let reads: Vec<_> = (0..READS)
        .map(|_| {
            let (k, sid) = (k.clone(), sid.clone());
            tokio::spawn(async move { k.tasks(&sid).await })
        })
        .collect();
    let mut failed = Vec::new();
    for r in reads {
        if let Err(e) = r.await? {
            failed.push(e.to_string());
        }
    }
    println!(
        "{READS} reads, {} failed: {:?}",
        failed.len(),
        failed.first()
    );
    k.shutdown().await;
    assert!(
        failed.is_empty(),
        "{} of {READS} reads failed",
        failed.len()
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_burst_of_reads_completes_with_almost_no_descriptors_left() -> Test {
    if std::env::var_os(LIMIT).is_some() {
        return tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()?
            .block_on(burst());
    }
    let out = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!(
            "ulimit -n 64 && exec \"$0\" --exact {NAME} --nocapture --test-threads=1"
        ))
        .arg(std::env::current_exe()?)
        .env(LIMIT, "1")
        .output()?;
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(())
}
