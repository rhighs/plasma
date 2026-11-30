use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use globset::{GlobBuilder, GlobMatcher};
use regex::RegexBuilder;
use serde::Deserialize;
use serde_json::json;

use crate::fs::resolve;
use crate::permission::check;
use crate::scope;
use crate::{Action, Ctx, Error, Output, Rules};

const MAX_HITS: usize = 100;
const MAX_FILE: u64 = 5 * 1024 * 1024;
const LINE_CHARS: usize = 200;

const WALK_WAIT: Duration = Duration::from_secs(20);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn timed_out(out: &mut Output, at: &str) {
    out.text
        .push_str(&format!("\n(walk timed out at {at}; results are partial)"));
    if let Some(m) = out.metadata.as_object_mut() {
        m.insert("timed_out".into(), json!(true));
    }
}

#[derive(Deserialize)]
pub(crate) struct GlobArgs {
    pattern: String,
    path: Option<String>,
}

pub(crate) async fn glob(args: GlobArgs, ctx: &Ctx) -> Result<Output, Error> {
    glob_within(args, ctx, WALK_WAIT, scope::home()).await
}

async fn glob_within(
    args: GlobArgs,
    ctx: &Ctx,
    wait: Duration,
    home: Option<PathBuf>,
) -> Result<Output, Error> {
    let t = resolve(ctx, args.path.as_deref().unwrap_or("."));
    check(ctx, "glob", &t.subject, t.outside).await?;
    let matcher = matcher(&args.pattern, true)?;
    let (cancel, rules) = (ctx.cancel.clone(), ctx.rules.clone());
    let (dir, subject) = (t.path, t.subject);
    log::debug!("glob walk root {}", dir.display());
    let found = Arc::new(Mutex::new((Vec::new(), String::new())));
    let stuck = bounded(&ctx.cancel, wait, Arc::clone(&found), move |found| {
        for entry in walk(&dir, home.as_deref()) {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let Ok(entry) = entry else { continue };
            let rel = entry.path().strip_prefix(&dir).unwrap_or(entry.path());
            let shown = show(&subject, rel);
            lock(found).1.clone_from(&shown);
            if !entry.file_type().is_some_and(|f| f.is_file()) {
                continue;
            }
            if matcher.is_match(rel) && !denied(&rules, &shown) {
                let mtime = entry.metadata().ok().and_then(|m| m.modified().ok());
                lock(found).0.push((mtime, shown));
            }
        }
        Ok(())
    })
    .await?;
    let (mut hits, at): (Vec<(Option<SystemTime>, String)>, String) =
        std::mem::take(&mut *lock(&found));
    hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let lines: Vec<String> = hits.iter().take(MAX_HITS).map(|h| h.1.clone()).collect();
    let mut out = listing(lines, hits.len() > MAX_HITS, "no files match");
    if stuck {
        timed_out(&mut out, &at);
    }
    Ok(out)
}

#[derive(Deserialize)]
pub(crate) struct GrepArgs {
    pattern: String,
    path: Option<String>,
    glob: Option<String>,
    #[serde(default)]
    i: bool,
}

pub(crate) async fn grep(args: GrepArgs, ctx: &Ctx) -> Result<Output, Error> {
    grep_within(args, ctx, WALK_WAIT, scope::home()).await
}

async fn grep_within(
    args: GrepArgs,
    ctx: &Ctx,
    wait: Duration,
    home: Option<PathBuf>,
) -> Result<Output, Error> {
    let t = resolve(ctx, args.path.as_deref().unwrap_or("."));
    check(ctx, "grep", &t.subject, t.outside).await?;
    let re = RegexBuilder::new(&args.pattern)
        .case_insensitive(args.i)
        .build()
        .map_err(|err| Error::Args(err.to_string()))?;
    let filter = args
        .glob
        .as_deref()
        .map(|g| matcher(g, false))
        .transpose()?;
    let (cancel, rules) = (ctx.cancel.clone(), ctx.rules.clone());
    let outside = t.outside;
    let (dir, subject) = (t.path, t.subject);
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    log::debug!("grep walk root {}", dir.display());
    let at = Arc::new(Mutex::new(String::new()));
    let walker_at = Arc::clone(&at);
    spawn(move || {
        for entry in walk(&dir, home.as_deref()) {
            if tx.is_closed() || cancel.is_cancelled() {
                return;
            }
            let Ok(entry) = entry else { continue };
            if !entry.file_type().is_some_and(|f| f.is_file()) {
                continue;
            }
            let rel = entry.path().strip_prefix(&dir).unwrap_or(entry.path());
            let name = Path::new(entry.file_name());
            let shown = show(&subject, rel);
            lock(&walker_at).clone_from(&shown);
            if filter
                .as_ref()
                .is_some_and(|f| !f.is_match(rel) && !f.is_match(name))
                || denied(&rules, &shown)
            {
                continue;
            }
            if entry.metadata().is_ok_and(|m| m.len() > MAX_FILE) {
                continue;
            }
            if tx.blocking_send((entry.into_path(), shown)).is_err() {
                return;
            }
        }
    })?;
    let mut lines = Vec::new();
    let mut hits = 0;
    let mut clipped = false;
    let mut capped = false;
    let mut stuck = false;
    'files: loop {
        let next = tokio::select! {
            () = ctx.cancel.cancelled() => return Err(Error::Cancelled),
            next = tokio::time::timeout(wait, rx.recv()) => next,
        };
        let Ok(next) = next else {
            stuck = true;
            break;
        };
        let Some((path, shown)) = next else { break };
        if ctx.cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        if ctx.rules.evaluate("read", &shown) == Some(Action::Ask) {
            check(ctx, "read", &shown, outside).await?;
        }
        let Ok(bytes) = tokio::fs::read(path).await else {
            continue;
        };
        if bytes[..bytes.len().min(8192)].contains(&0) {
            continue;
        }
        let mut head = false;
        for (idx, line) in String::from_utf8_lossy(&bytes).lines().enumerate() {
            let Some(matched) = re.find(line) else {
                continue;
            };
            if hits == MAX_HITS {
                capped = true;
                break 'files;
            }
            hits += 1;
            if !head {
                lines.push(shown.clone());
                head = true;
            }
            let line = if line.chars().nth(LINE_CHARS).is_none() {
                line.to_string()
            } else {
                clipped = true;
                let matched_chars = matched.as_str().chars().take(LINE_CHARS).count();
                let context = (LINE_CHARS - matched_chars).min(50);
                let start = line[..matched.start()]
                    .char_indices()
                    .rev()
                    .take(context)
                    .last()
                    .map_or(matched.start(), |(i, _)| i);
                let end = line[start..]
                    .char_indices()
                    .nth(LINE_CHARS)
                    .map_or(line.len(), |(i, _)| start + i);
                format!(
                    "{}{}{}",
                    if start > 0 { "…" } else { "" },
                    &line[start..end],
                    if end < line.len() { "…" } else { "" },
                )
            };
            lines.push(format!("{}:{line}", idx + 1));
        }
    }
    if ctx.cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    let mut output = listing(lines, capped, "no matches");
    if stuck {
        timed_out(&mut output, &lock(&at));
    }
    if clipped {
        output
            .metadata
            .as_object_mut()
            .map(|metadata| metadata.insert("truncated".into(), json!(true)));
    }
    Ok(output)
}

fn matcher(pattern: &str, literal_separator: bool) -> Result<GlobMatcher, Error> {
    Ok(GlobBuilder::new(pattern)
        .literal_separator(literal_separator)
        .build()
        .map_err(|err| Error::Args(err.to_string()))?
        .compile_matcher())
}

fn walk(dir: &Path, home: Option<&Path>) -> ignore::Walk {
    let allows = scope::walk_allows(dir, home);
    ignore::WalkBuilder::new(dir)
        .require_git(false)
        .hidden(false)
        .sort_by_file_name(|a, b| a.cmp(b))
        .filter_entry(move |e| e.file_name() != ".git" && allows(e.path()))
        .build()
}

/// A search lists only what `read` could show: `subject` is the path a read
/// of the file would check.
fn denied(rules: &Rules, subject: &str) -> bool {
    rules.evaluate("read", subject) == Some(Action::Deny)
}

fn show(subject: &str, rel: &Path) -> String {
    match (subject, rel.as_os_str().is_empty()) {
        (_, true) => subject.to_string(),
        (".", false) => rel.display().to_string(),
        _ => PathBuf::from(subject).join(rel).display().to_string(),
    }
}

fn listing(mut lines: Vec<String>, more: bool, empty: &str) -> Output {
    let metadata = json!({ "no_matches": lines.is_empty(), "truncated": more });
    if lines.is_empty() {
        return Output {
            text: empty.to_string(),
            metadata,
            ..Output::default()
        };
    }
    if more {
        lines.push(format!("(stopped at {MAX_HITS}; narrow the search)"));
    }
    Output {
        text: lines.join("\n"),
        metadata,
        ..Output::default()
    }
}

fn spawn(f: impl FnOnce() + Send + 'static) -> Result<(), Error> {
    std::thread::Builder::new()
        .name("walk".into())
        .spawn(f)
        .map(drop)
        .map_err(|err| Error::Failed(err.to_string()))
}

/// Runs `work` on a thread of its own, which a stuck `open()` can hold
/// forever: after the deadline the thread is left behind and `state` holds
/// what it had found. True when the deadline passed.
async fn bounded<S: Send + 'static>(
    cancel: &tokio_util::sync::CancellationToken,
    wait: Duration,
    state: Arc<Mutex<S>>,
    work: impl FnOnce(&Mutex<S>) -> Result<(), Error> + Send + 'static,
) -> Result<bool, Error> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    spawn(move || {
        let _ = tx.send(work(&state));
    })?;
    tokio::select! {
        () = cancel.cancelled() => Err(Error::Cancelled),
        res = tokio::time::timeout(wait, rx) => match res {
            Ok(Ok(res)) => res.map(|()| false),
            Ok(Err(err)) => Err(Error::Failed(err.to_string())),
            Err(_) => Ok(true),
        },
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::Reply;

    type R = Result<(), Box<dyn std::error::Error>>;

    #[tokio::test]
    async fn glob_and_grep_return_partial_results_when_the_walk_blocks() -> R {
        let dir = tempfile::tempdir()?;
        std::fs::write(dir.path().join("a.txt"), "marker\n")?;
        std::fs::create_dir(dir.path().join("z"))?;
        let pipe = dir.path().join("z/.gitignore");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&pipe)
                .status()?
                .success()
        );
        let ctx = Ctx {
            root: dir.path().to_path_buf(),
            cwd: dir.path().to_path_buf(),
            rules: Rules::default(),
            cancel: tokio_util::sync::CancellationToken::new(),
            ask: Arc::new(|_| Box::pin(async { Reply::Deny(None) })),
            out: None,
            read: None,
            web: Arc::default(),
        };
        let wait = Duration::from_millis(500);
        let limit = Duration::from_secs(10);
        let start = Instant::now();
        let globbed = tokio::time::timeout(
            limit,
            glob_within(
                serde_json::from_value(json!({ "pattern": "*.txt" }))?,
                &ctx,
                wait,
                None,
            ),
        )
        .await;
        let grepped = tokio::time::timeout(
            limit,
            grep_within(
                serde_json::from_value(json!({ "pattern": "marker" }))?,
                &ctx,
                wait,
                None,
            ),
        )
        .await;
        let took = start.elapsed();
        drop(
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&pipe)?,
        );
        for (tool, res) in [("glob", globbed), ("grep", grepped)] {
            let output = res.map_err(|_| format!("{tool} never returned"))??;
            assert!(output.text.contains("a.txt"), "{}", output.text);
            assert!(output.text.contains("walk timed out at"), "{}", output.text);
            assert_eq!(output.metadata["timed_out"], true);
        }
        assert!(took < Duration::from_secs(5), "took {took:?}");
        Ok(())
    }

    fn home_ctx(home: &Path) -> Ctx {
        Ctx {
            root: home.to_path_buf(),
            cwd: home.to_path_buf(),
            rules: Rules::default(),
            cancel: tokio_util::sync::CancellationToken::new(),
            ask: Arc::new(|_| Box::pin(async { Reply::Allow })),
            out: None,
            read: None,
            web: Arc::default(),
        }
    }

    fn fake_home() -> Result<tempfile::TempDir, Box<dyn std::error::Error>> {
        let home = tempfile::tempdir()?;
        std::fs::create_dir_all(home.path().join("Library/Containers/x"))?;
        std::fs::write(home.path().join("Library/Containers/x/file"), "marker\n")?;
        std::fs::write(home.path().join("normal"), "marker\n")?;
        Ok(home)
    }

    #[tokio::test]
    async fn glob_and_grep_skip_library_from_home_but_not_inside_it() -> R {
        let home = fake_home()?;
        let ctx = home_ctx(home.path());
        let wait = Duration::from_secs(10);
        let h = Some(home.path().to_path_buf());
        let globbed = glob_within(
            serde_json::from_value(json!({ "pattern": "**/*" }))?,
            &ctx,
            wait,
            h.clone(),
        )
        .await?;
        assert!(globbed.text.contains("normal"), "{}", globbed.text);
        assert!(!globbed.text.contains("Library"), "{}", globbed.text);
        let grepped = grep_within(
            serde_json::from_value(json!({ "pattern": "marker" }))?,
            &ctx,
            wait,
            h.clone(),
        )
        .await?;
        assert!(grepped.text.contains("normal"), "{}", grepped.text);
        assert!(!grepped.text.contains("Library"), "{}", grepped.text);
        let lib = home.path().join("Library").display().to_string();
        let globbed = glob_within(
            serde_json::from_value(json!({ "pattern": "**/*", "path": lib }))?,
            &ctx,
            wait,
            h.clone(),
        )
        .await?;
        assert!(globbed.text.contains("file"), "{}", globbed.text);
        let grepped = grep_within(
            serde_json::from_value(json!({ "pattern": "marker", "path": lib }))?,
            &ctx,
            wait,
            h,
        )
        .await?;
        assert!(grepped.text.contains("file"), "{}", grepped.text);
        Ok(())
    }
}
