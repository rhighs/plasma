#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use plasma_tools::{Ctx, Reply, Rules, run};
use serde_json::json;
use tokio_util::sync::CancellationToken;

type Test = Result<(), Box<dyn std::error::Error>>;

#[tokio::test]
async fn excerpts_show_the_regex_match_and_mark_unicode_clipping() -> Test {
    let dir = tempfile::tempdir()?;
    let ctx = Ctx {
        root: dir.path().into(),
        cwd: dir.path().into(),
        rules: Rules::default(),
        cancel: CancellationToken::new(),
        ask: Arc::new(|_| Box::pin(async { Reply::Allow })),
        out: None,
        read: None,
        web: Arc::default(),
    };
    for (line, pattern, visible) in [
        (
            format!("{}actual-42{}", "界".repeat(900), "尾".repeat(300)),
            r"actual-\d+",
            "actual-42".to_owned(),
        ),
        (
            format!("{}actual-42", "界".repeat(900)),
            r"actual-\d+$",
            "actual-42".to_owned(),
        ),
        (
            format!("{}actual-42{}", "界".repeat(180), "尾".repeat(300)),
            r"actual-\d+",
            "actual-42".to_owned(),
        ),
        (
            format!("{}{}", "界".repeat(900), "é".repeat(400)),
            "é+",
            "é".repeat(200),
        ),
        (
            "small actual-42".into(),
            r"actual-\d+",
            "small actual-42".into(),
        ),
        ("界".repeat(900), "$", "界".repeat(50)),
    ] {
        std::fs::write(dir.path().join("input.txt"), &line)?;
        let output = run("grep", json!({"pattern": pattern}), &ctx).await?;
        let excerpt = output.text.split_once("\n1:").unwrap().1.trim_end();
        assert!(excerpt.contains(&visible), "{excerpt}");
        assert!(excerpt.chars().count() <= 202);
        if line.chars().count() > 200 {
            assert!(excerpt.starts_with('…') || excerpt.ends_with('…'));
        } else {
            assert_eq!(excerpt, line);
        }
    }
    Ok(())
}
