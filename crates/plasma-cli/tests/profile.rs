use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;

type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn profile(home: &Path, tmp: &Path, args: &[&str]) -> Test<Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_plasma"))
        .arg("profile")
        .args(args)
        .current_dir(home)
        .env("HOME", home)
        .env("TMPDIR", tmp)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("XDG_STATE_HOME")
        .output()?)
}

#[test]
fn profile_reports_every_latency_and_leaves_no_files() -> Test {
    let home = tempfile::tempdir()?;
    let tmp = tempfile::tempdir()?;

    let out = profile(home.path(), tmp.path(), &["--samples", "2", "--json"])?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout)?;
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["page_size"], 64);
    let samples = report["samples"].as_array().ok_or("no samples")?;
    assert_eq!(samples.len(), 2);
    for sample in samples {
        for key in [
            "store_open_us",
            "kernel_open_us",
            "server_ready_us",
            "session_list_us",
            "turn_first_event_us",
            "turn_first_text_us",
        ] {
            assert!(sample[key].as_u64().is_some_and(|us| us > 0), "{key}");
        }
        assert!(sample["turn_first_event_us"].as_u64() <= sample["turn_first_text_us"].as_u64());
        let histories = sample["histories"].as_array().ok_or("no histories")?;
        let shape: Vec<_> = histories
            .iter()
            .map(|h| {
                (
                    h["name"].as_str(),
                    h["messages"].as_u64(),
                    h["pages"].as_u64(),
                )
            })
            .collect();
        assert_eq!(
            shape,
            [
                (Some("short"), Some(32), Some(1)),
                (Some("long"), Some(1025), Some(17)),
                (Some("huge"), Some(5000), Some(79))
            ]
        );
        for history in histories {
            assert!(history["first_page_us"].as_u64().is_some_and(|us| us > 0));
            assert!(history["switch_page_us"].as_u64().is_some_and(|us| us > 0));
            assert!(history["first_page_us"].as_u64() <= history["page_walk_us"].as_u64());
        }
    }

    let out = profile(home.path(), tmp.path(), &["--samples", "1"])?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let table = String::from_utf8(out.stdout)?;
    let names: Vec<_> = table
        .lines()
        .skip(2)
        .map(|line| line[..34].trim_end())
        .collect();
    assert_eq!(
        names,
        [
            "store open",
            "kernel open",
            "server ready",
            "session list (3)",
            "short first page (32 of 32)",
            "short switch page (32 of 32)",
            "short full load (1 page)",
            "long first page (64 of 1025)",
            "long switch page (200 of 1025)",
            "long full load (17 pages)",
            "huge first page (64 of 5000)",
            "huge switch page (200 of 5000)",
            "huge full load (79 pages)",
            "turn first event",
            "turn first text",
        ]
    );
    assert!(!table.contains('\x1b'));

    assert!(
        !profile(home.path(), tmp.path(), &["--samples", "0"])?
            .status
            .success()
    );
    assert_eq!(std::fs::read_dir(home.path())?.count(), 0);
    assert_eq!(std::fs::read_dir(tmp.path())?.count(), 0);
    Ok(())
}
